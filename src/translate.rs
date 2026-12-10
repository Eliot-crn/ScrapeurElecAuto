//! Traduction automatique avec cache SQLite et plusieurs fournisseurs :
//! Google (point d'accès public « gtx »), MyMemory, LibreTranslate (instance au choix), DeepL (clé API).
//! En cas d'échec d'un fournisseur, le suivant est essayé ; un fournisseur en erreur est mis en pause.

use std::collections::HashMap;
use std::sync::{mpsc, Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};

use crate::db::{Db, RowExt};
use crate::langdetect::detect;
use crate::textnorm::{char_len, take_chars};

const GOOGLE_URL: &str = "https://translate.googleapis.com/translate_a/single";
const MYMEMORY_URL: &str = "https://api.mymemory.translated.net/get";
const DEEPL_TARGETS: [&str; 30] = [
    "ar", "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hu", "id", "it", "ja", "ko", "lt", "lv", "nb",
    "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "zh",
];

type PResult<T> = Result<T, String>;

pub fn cache_key(text: &str, src: &str, tgt: &str) -> String {
    let src = if src.is_empty() { "auto" } else { src };
    sha1_smol::Sha1::from(format!("{src}|{tgt}|{text}").as_bytes()).digest().to_string()
}

static SENT_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\n.!?؟。]\s+").unwrap());

/// Découpe un texte en morceaux d'au plus `limit` caractères, aux fins de phrase si possible.
pub fn chunks(text: &str, limit: usize) -> Vec<String> {
    if char_len(text) <= limit {
        return vec![text.to_string()];
    }
    // découpe après la ponctuation (le blanc qui suit est retiré)
    let mut pieces: Vec<&str> = Vec::new();
    let mut last = 0;
    for m in SENT_END.find_iter(text) {
        let cut = m.start() + text[m.start()..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        pieces.push(&text[last..cut]);
        last = m.end();
    }
    pieces.push(&text[last..]);
    let mut parts: Vec<String> = Vec::new();
    let mut cur = String::new();
    for piece in pieces {
        let mut piece = piece.to_string();
        while char_len(&piece) > limit {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            let head = take_chars(&piece, limit).to_string();
            piece = piece[head.len()..].to_string();
            parts.push(head);
        }
        if char_len(&cur) + char_len(&piece) + 1 > limit {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            cur = piece;
        } else if cur.is_empty() {
            cur = piece;
        } else {
            cur = format!("{cur} {piece}");
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts
}

pub struct Translator {
    db: Arc<Db>,
    client: reqwest::blocking::Client,
    paused: Mutex<HashMap<String, Instant>>,
    last_error: Mutex<String>,
}

impl Translator {
    pub fn new(db: Arc<Db>) -> Translator {
        let ua = db.get_settings().str_of("user_agent").to_string();
        let client = reqwest::blocking::Client::builder()
            .user_agent(if ua.is_empty() { "Mozilla/5.0 AutoForumSearch".to_string() } else { ua })
            .connect_timeout(Duration::from_secs(8))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Translator { db, client, paused: Mutex::new(HashMap::new()), last_error: Mutex::new(String::new()) }
    }

    pub fn last_error(&self) -> String {
        self.last_error.lock().map(|e| e.clone()).unwrap_or_default()
    }

    // -------------------------------------------------------------- fournisseurs
    pub fn providers(&self) -> Vec<&'static str> {
        let s = self.db.get_settings();
        let choice = s.str_of("translation_provider");
        let lib = s.str_of("libretranslate_url").trim().to_string();
        let deepl = s.str_of("deepl_key").trim().to_string();
        let chain: Vec<&'static str> = match choice {
            "none" => vec![],
            "google" => vec!["google"],
            "mymemory" => vec!["mymemory"],
            "libretranslate" => {
                if lib.is_empty() {
                    vec![]
                } else {
                    vec!["libretranslate"]
                }
            }
            "deepl" => {
                if deepl.is_empty() {
                    vec![]
                } else {
                    vec!["deepl"]
                }
            }
            _ => {
                let mut v = Vec::new();
                if !deepl.is_empty() {
                    v.push("deepl");
                }
                if !lib.is_empty() {
                    v.push("libretranslate");
                }
                v.push("google");
                v.push("mymemory");
                v
            }
        };
        let now = Instant::now();
        let paused = self.paused.lock().unwrap_or_else(|e| e.into_inner());
        chain.into_iter().filter(|p| paused.get(*p).is_none_or(|t| *t < now)).collect()
    }

    fn pause(&self, provider: &str, secs: u64, err: &str) {
        self.paused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(provider.to_string(), Instant::now() + Duration::from_secs(secs));
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = format!("{provider} : {err}");
    }

    #[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
    pub fn available(&self) -> bool {
        !self.providers().is_empty()
    }

    fn google(&self, texts: &[String], src: &str, tgt: &str, timeout: Duration) -> PResult<Vec<String>> {
        let mut out = Vec::new();
        // plusieurs textes courts envoyés en une requête, séparés par des retours à la ligne
        let mut groups: Vec<Vec<&String>> = Vec::new();
        let mut cur: Vec<&String> = Vec::new();
        let mut size = 0usize;
        for t in texts {
            if !cur.is_empty() && (size + char_len(t) > 1500 || cur.len() >= 40) {
                groups.push(std::mem::take(&mut cur));
                size = 0;
            }
            cur.push(t);
            size += char_len(t) + 1;
        }
        if !cur.is_empty() {
            groups.push(cur);
        }
        for g in groups {
            if g.len() == 1 {
                let mut res = Vec::new();
                for ch in chunks(g[0], 1500) {
                    res.push(self.google_one(&ch, src, tgt, timeout)?);
                }
                out.push(if res.len() == 1 { res.remove(0) } else { res.join(" ") });
                continue;
            }
            let joined = g.iter().map(|t| t.replace('\n', " ")).collect::<Vec<_>>().join("\n");
            let res = self.google_one(&joined, src, tgt, timeout)?;
            let lines: Vec<&str> = res.split('\n').collect();
            if lines.len() == g.len() {
                out.extend(lines.iter().map(|x| x.trim().to_string()));
            } else {
                for t in g {
                    out.push(self.google_one(&t.replace('\n', " "), src, tgt, timeout)?);
                }
            }
        }
        Ok(out)
    }

    fn google_one(&self, text: &str, src: &str, tgt: &str, timeout: Duration) -> PResult<String> {
        let sl = if src.is_empty() { "auto" } else { src };
        let r = self
            .client
            .get(GOOGLE_URL)
            .query(&[("client", "gtx"), ("sl", sl), ("tl", tgt), ("dt", "t"), ("q", text)])
            .timeout(timeout)
            .send()
            .map_err(|e| crate::collect::fetcher::net_reason(&e).0)?;
        if r.status().as_u16() != 200 {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        let data: Value = r.json().map_err(|_| "réponse illisible".to_string())?;
        let segs = data.get(0).and_then(|v| v.as_array()).ok_or("réponse illisible")?;
        Ok(segs.iter().filter_map(|seg| seg.get(0).and_then(|x| x.as_str())).collect::<Vec<_>>().join(""))
    }

    fn mymemory(&self, texts: &[String], src: &str, tgt: &str, timeout: Duration) -> PResult<Vec<String>> {
        let mut out = Vec::new();
        for t in texts {
            let s = if !src.is_empty() && src != "auto" {
                src.to_string()
            } else {
                detect(t, Some("en")).unwrap_or_else(|| "en".into())
            };
            if s == tgt {
                out.push(t.clone());
                continue;
            }
            let mut res = Vec::new();
            for ch in chunks(t, 450) {
                let r = self
                    .client
                    .get(MYMEMORY_URL)
                    .query(&[("q", ch.as_str()), ("langpair", &format!("{s}|{tgt}"))])
                    .timeout(timeout)
                    .send()
                    .map_err(|e| crate::collect::fetcher::net_reason(&e).0)?;
                if r.status().as_u16() != 200 {
                    return Err(format!("HTTP {}", r.status().as_u16()));
                }
                let data: Value = r.json().map_err(|_| "réponse illisible".to_string())?;
                let status = match data.get("responseStatus") {
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                let txt = data
                    .get("responseData")
                    .and_then(|d| d.get("translatedText"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                if status != "200" || txt.contains("MYMEMORY WARNING") || txt.contains("QUERY LENGTH LIMIT") {
                    let msg: String = txt.chars().take(120).collect();
                    return Err(if msg.is_empty() { format!("statut {status}") } else { msg });
                }
                res.push(txt);
            }
            out.push(res.join(" "));
        }
        Ok(out)
    }

    fn libretranslate(&self, texts: &[String], src: &str, tgt: &str, timeout: Duration) -> PResult<Vec<String>> {
        let s = self.db.get_settings();
        let url = format!("{}/translate", s.str_of("libretranslate_url").trim_end_matches('/'));
        let mut payload = json!({"q": texts, "source": if src.is_empty() { "auto" } else { src }, "target": tgt, "format": "text"});
        let key = s.str_of("libretranslate_key");
        if !key.is_empty() {
            payload["api_key"] = Value::from(key);
        }
        let r = self
            .client
            .post(&url)
            .json(&payload)
            .timeout(timeout)
            .send()
            .map_err(|e| crate::collect::fetcher::net_reason(&e).0)?;
        if r.status().as_u16() != 200 {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        let data: Value = r.json().map_err(|_| "réponse illisible".to_string())?;
        match data.get("translatedText") {
            Some(Value::Array(a)) if a.len() == texts.len() => {
                Ok(a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
            }
            Some(Value::String(s)) if texts.len() == 1 => Ok(vec![s.clone()]),
            _ => Err("format de réponse inattendu".into()),
        }
    }

    fn deepl(&self, texts: &[String], src: &str, tgt: &str, timeout: Duration) -> PResult<Vec<String>> {
        let key = self.db.get_settings().str_of("deepl_key").trim().to_string();
        if !DEEPL_TARGETS.contains(&tgt) {
            return Err(format!("langue {tgt} non gérée par DeepL"));
        }
        let host = if key.ends_with(":fx") { "https://api-free.deepl.com" } else { "https://api.deepl.com" };
        let target = match tgt {
            "en" => "EN-GB".to_string(),
            "pt" => "PT-PT".to_string(),
            t => t.to_uppercase(),
        };
        let mut form: Vec<(String, String)> = texts.iter().map(|t| ("text".to_string(), t.clone())).collect();
        form.push(("target_lang".into(), target));
        if !src.is_empty() && src != "auto" && DEEPL_TARGETS.contains(&src) {
            form.push(("source_lang".into(), src.to_uppercase()));
        }
        let r = self
            .client
            .post(format!("{host}/v2/translate"))
            .header("Authorization", format!("DeepL-Auth-Key {key}"))
            .form(&form)
            .timeout(timeout)
            .send()
            .map_err(|e| crate::collect::fetcher::net_reason(&e).0)?;
        if r.status().as_u16() != 200 {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        let data: Value = r.json().map_err(|_| "réponse illisible".to_string())?;
        let tr = data.get("translations").and_then(|v| v.as_array()).ok_or("réponse illisible")?;
        Ok(tr.iter().map(|x| x.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string()).collect())
    }

    // -------------------------------------------------------------- API publique
    /// Traduit une liste de textes : (traductions, None si indisponible ; fournisseur).
    pub fn translate_many(&self, texts: &[String], tgt: &str, src: &str, timeout: Duration) -> (Vec<Option<String>>, String) {
        let mut results: Vec<Option<String>> = vec![None; texts.len()];
        let mut todo = Vec::new();
        let mut provider_used = "cache".to_string();
        for (k, t) in texts.iter().enumerate() {
            let t = t.trim();
            if t.is_empty() {
                results[k] = Some(String::new());
                continue;
            }
            if !src.is_empty() && src != "auto" && src == tgt {
                results[k] = Some(t.to_string());
                continue;
            }
            if let Some((cached, _)) = self.db.get_translation(&cache_key(t, src, tgt)) {
                results[k] = Some(cached);
                continue;
            }
            todo.push(k);
        }
        if todo.is_empty() {
            return (results, provider_used);
        }
        let batch: Vec<String> = todo.iter().map(|&k| texts[k].trim().to_string()).collect();
        for prov in self.providers() {
            let res = match prov {
                "google" => self.google(&batch, src, tgt, timeout),
                "mymemory" => self.mymemory(&batch, src, tgt, timeout),
                "libretranslate" => self.libretranslate(&batch, src, tgt, timeout),
                _ => self.deepl(&batch, src, tgt, timeout),
            };
            match res {
                Err(e) => {
                    self.pause(prov, 300, &e);
                    continue;
                }
                Ok(out) => {
                    for (&k, tr) in todo.iter().zip(out.into_iter()) {
                        if !tr.is_empty() {
                            self.db.put_translation(&cache_key(texts[k].trim(), src, tgt), src, tgt, prov, &tr);
                        }
                        results[k] = Some(tr);
                    }
                    provider_used = prov.to_string();
                    break;
                }
            }
        }
        (results, provider_used)
    }

    /// Traduit en parallèle (requête entière + éléments) vers plusieurs langues.
    pub fn translate_query(
        self: &Arc<Self>,
        items: &[String],
        targets: &[String],
        src: &str,
        timeout: Duration,
    ) -> Vec<(String, Option<Vec<Option<String>>>)> {
        let targets: Vec<String> = targets.iter().filter(|t| !t.is_empty() && *t != src).cloned().collect();
        if targets.is_empty() || items.is_empty() {
            return Vec::new();
        }
        let (tx, rx) = mpsc::channel();
        for lang in &targets {
            let me = Arc::clone(self);
            let tx = tx.clone();
            let items = items.to_vec();
            let lang = lang.clone();
            let src = src.to_string();
            std::thread::spawn(move || {
                let (res, _p) = me.translate_many(&items, &lang, &src, timeout);
                let _ = tx.send((lang, res));
            });
        }
        drop(tx);
        let deadline = Instant::now() + timeout * 3;
        let mut got: HashMap<String, Vec<Option<String>>> = HashMap::new();
        while got.len() < targets.len() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match rx.recv_timeout(left) {
                Ok((lang, res)) => {
                    got.insert(lang, res);
                }
                Err(_) => break,
            }
        }
        targets
            .into_iter()
            .map(|l| {
                let r = got.remove(&l);
                (l, r)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunking() {
        let t = "Phrase un. Phrase deux! Phrase trois? ".repeat(30);
        let c = chunks(&t, 100);
        assert!(c.iter().all(|x| char_len(x) <= 100));
        assert!(c.len() > 5);
        assert_eq!(chunks("court", 10), vec!["court"]);
        assert_eq!(cache_key("a", "", "fr"), cache_key("a", "auto", "fr"));
        // clés identiques à la version Python (cache de traduction repris)
        assert_eq!(cache_key("Bonjour le monde", "auto", "en"), "1fcf3cd90dae66fd641fd7687cd8c72cd5251c42");
        assert_eq!(cache_key("démarreur", "fr", "ar"), "ed0a633671db8e7ef567ead9f74b5ddd4f7d6e96");
    }
}
