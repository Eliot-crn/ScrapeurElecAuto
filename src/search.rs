//! Moteur de recherche : expansion de la requête (racines, glossaire multilingue, traduction
//! automatique, fautes de frappe), recherche FTS5, classement, regroupement par sujet, extraits colorés.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration, Instant};

use chrono::NaiveDateTime;
use regex::Regex;
use rusqlite::types::Value as SqlValue;
use serde_json::{json, Map, Value};

use crate::bregex::BRegex;
use crate::db::{i, s, Db, Row, RowExt};
use crate::extract::{find_spans, find_vehicle, render, vehicle_index, vehicle_spans, Span};
use crate::glossary;
use crate::langdetect::detect;
use crate::stem::stem;
use crate::textnorm::{char_len, fold, fold_with_map, index_text, is_stopword, split_words, CharIndex, ALL_STOPWORDS};
use crate::translate::Translator;

pub const CANDIDATES: i64 = 3000;
const ARTICLE_OPT: &str = "(?:[\u{0648}\u{0641}\u{0628}\u{0643}]?\u{0627}\u{0644}|\u{0644}\u{0644})?";

fn has_ar(s: &str) -> bool {
    s.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c))
}

fn has_cyr(s: &str) -> bool {
    s.chars().any(|c| ('а'..='я').contains(&c) || c == 'ё')
}

/// Valeur « vraie » au sens de Python (ni null, ni "", ni 0, ni vide).
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn is_letters(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_alphabetic() && !c.is_numeric())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Exact,
    Prefix,
    Phrase,
}

#[derive(Debug, Clone)]
pub struct Alt {
    /// forme indexée, mots séparés par des espaces
    pub text: String,
    pub lang: String,
    /// original | glossaire | traduction | approchant | alias
    pub source: &'static str,
    pub mode: Mode,
}

impl Alt {
    fn new(text: &str, lang: &str, source: &'static str, mode: Mode) -> Alt {
        Alt { text: text.to_string(), lang: lang.to_string(), source, mode }
    }

    pub fn fts(&self) -> String {
        match self.mode {
            Mode::Prefix => format!("\"{}\"*", self.text.replace('"', " ")),
            _ => format!("\"{}\"", self.text.replace('"', " ")),
        }
    }

    /// Motif (sans bornes de mot) et longueur du motif Python équivalent (pour l'ordre de priorité).
    fn pattern(&self, for_original: bool) -> (String, usize) {
        let pre = if for_original && has_ar(&self.text) { ARTICLE_OPT } else { "" };
        let toks: Vec<&str> = self.text.split_whitespace().collect();
        let pre_len = if pre.is_empty() { 0 } else { 17 };
        match self.mode {
            Mode::Phrase => {
                let body = toks.iter().map(|t| format!("{pre}{}", regex::escape(t))).collect::<Vec<_>>().join(r"[\W_]+");
                let len = toks.iter().map(|t| pre_len + char_len(t)).sum::<usize>() + 6 * toks.len().saturating_sub(1);
                (body, 11 + len + 10)
            }
            Mode::Prefix => (format!("{pre}{}[^\\W_]*", regex::escape(&self.text)), 11 + pre_len + char_len(&self.text) + 7),
            Mode::Exact => (format!("{pre}{}", regex::escape(&self.text)), 11 + pre_len + char_len(&self.text) + 10),
        }
    }
}

fn compile_alts<'a>(alts: impl Iterator<Item = &'a Alt>, for_original: bool) -> BRegex {
    let mut pats: Vec<(String, usize)> = alts.map(|a| a.pattern(for_original)).collect();
    pats.sort();
    pats.dedup();
    // plus longues d'abord (ordre stable sinon)
    pats.sort_by(|a, b| b.1.cmp(&a.1));
    let first = vec![None; pats.len()];
    BRegex::new(pats.into_iter().map(|p| p.0).collect(), first, crate::bregex::is_alnum)
}

#[derive(Debug)]
pub struct Concept {
    pub label: String,
    /// word | phrase | code | vehicle
    pub kind: &'static str,
    pub weight: f64,
    pub alts: Vec<Alt>,
    pub fuzzy: Vec<String>,
    pub glossary: Vec<String>,
    rx_i: OnceLock<BRegex>,
    rx_o: OnceLock<BRegex>,
    rx_orig: OnceLock<BRegex>,
}

impl std::fmt::Debug for BRegex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BRegex")
    }
}

impl Concept {
    fn new(label: &str, kind: &'static str, weight: f64) -> Concept {
        Concept {
            label: label.to_string(),
            kind,
            weight,
            alts: Vec::new(),
            fuzzy: Vec::new(),
            glossary: Vec::new(),
            rx_i: OnceLock::new(),
            rx_o: OnceLock::new(),
            rx_orig: OnceLock::new(),
        }
    }

    fn add(&mut self, alt: Alt) {
        if alt.text.is_empty() {
            return;
        }
        for a in &self.alts {
            if a.text == alt.text && (a.mode == alt.mode || a.mode == Mode::Prefix) {
                return;
            }
        }
        self.alts.push(alt);
    }

    pub fn fts(&self) -> String {
        let mut seen = Vec::new();
        for a in &self.alts {
            let f = a.fts();
            if !seen.contains(&f) {
                seen.push(f);
            }
        }
        format!("({})", seen.join(" OR "))
    }

    pub fn compiled(&self, for_original: bool) -> &BRegex {
        let cell = if for_original { &self.rx_o } else { &self.rx_i };
        cell.get_or_init(|| compile_alts(self.alts.iter(), for_original))
    }

    pub fn compiled_original(&self) -> &BRegex {
        self.rx_orig.get_or_init(|| {
            compile_alts(self.alts.iter().filter(|a| a.source == "original" || a.source == "alias"), false)
        })
    }
}

fn tokens(text: &str) -> Vec<String> {
    split_words(&index_text(text)).into_iter().map(str::to_string).collect()
}

/// Alternatives FTS pour un mot normalisé.
fn word_alts(word: &str, lang: &str, source: &'static str) -> Vec<Alt> {
    let mut alts = Vec::new();
    if word.is_empty() {
        return alts;
    }
    alts.push(Alt::new(word, lang, source, Mode::Exact));
    if word.chars().all(|c| c.is_numeric()) || !is_letters(word) {
        return alts;
    }
    let n = char_len(word);
    if has_ar(word) {
        if n >= 4 {
            alts.push(Alt::new(word, lang, source, Mode::Prefix));
        }
        return alts;
    }
    if n >= 4 {
        let st = stem(word, if lang.is_empty() { "fr" } else { lang });
        let sl = char_len(&st);
        // une racine courte tirée d'un mot long (« partida » -> « part ») attraperait trop de mots
        if sl >= 5 || (sl == 4 && n - sl <= 1) {
            alts.push(Alt::new(&st, lang, source, Mode::Prefix));
        } else {
            alts.push(Alt::new(word, lang, source, Mode::Prefix));
        }
    } else if n == 3 && !has_cyr(word) {
        alts.push(Alt::new(&format!("{word}s"), lang, source, Mode::Exact));
    }
    alts
}

/// Alternatives pour un terme (mot ou expression) quelconque.
fn term_alts(term: &str, lang: &str, source: &'static str) -> Vec<Alt> {
    let toks = tokens(term);
    match toks.len() {
        0 => vec![],
        1 => word_alts(&toks[0], lang, source),
        _ => vec![Alt::new(&toks.join(" "), lang, source, Mode::Phrase)],
    }
}

/// Distance d'édition (avec transpositions).
pub fn osa_distance(a: &str, b: &str, maxd: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > maxd {
        return maxd + 1;
    }
    let mut prev2: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for x in 1..=a.len() {
        let mut cur = vec![0usize; b.len() + 1];
        cur[0] = x;
        let mut best = cur[0];
        for y in 1..=b.len() {
            let cost = usize::from(a[x - 1] != b[y - 1]);
            cur[y] = (prev[y] + 1).min(cur[y - 1] + 1).min(prev[y - 1] + cost);
            if x > 1 && y > 1 && a[x - 1] == b[y - 2] && a[x - 2] == b[y - 1] {
                cur[y] = cur[y].min(prev2[y - 2] + 1);
            }
            best = best.min(cur[y]);
        }
        if best > maxd {
            return maxd + 1;
        }
        prev2 = std::mem::replace(&mut prev, cur);
    }
    prev[b.len()]
}

/// Motif « mots séparés par espaces/tirets » (équivalent de re.escape(x).replace("\\ ", "[\\s\\-]?")).
fn spaced(x: &str) -> String {
    x.split(' ').map(regex::escape).collect::<Vec<_>>().join(r"[\s\-]?")
}

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]+)""#).unwrap());
static QUOTED_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""[^"]*""#).unwrap());
static GEN_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*\S)\s+((?:MK)?[1-9]|[IVX]{1,4}|[A-F])$").unwrap());
static RAW_TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[^\s,;!?()\[\]{}«»"]+"#).unwrap());

pub struct Analysis {
    pub concepts: Vec<Concept>,
    pub excluded: Vec<String>,
    pub info: Map<String, Value>,
}

pub struct SearchEngine {
    pub db: Arc<Db>,
    pub translator: Option<Arc<Translator>>,
}

#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub site: Option<String>,
    pub lang: Option<String>,
    pub make: Option<String>,
    pub date_from: Option<String>,
    pub date_to: Option<String>,
}

#[derive(Debug, Clone)]
struct Scored {
    id: i64,
    thread_id: i64,
    site_id: i64,
    posted_at: Option<String>,
    last_post_at: Option<String>,
    lang: Option<String>,
    is_title: bool,
    make: Option<String>,
    rank: f64,
    score: f64,
    coverage: f64,
    matched: Vec<usize>,
}

impl Scored {
    fn from_row(r: &Row) -> Scored {
        Scored {
            id: r.i64_of("id"),
            thread_id: r.i64_of("thread_id"),
            site_id: r.i64_of("site_id"),
            posted_at: r.opt_str("posted_at").map(str::to_string),
            last_post_at: r.opt_str("last_post_at").map(str::to_string),
            lang: r.opt_str("lang").map(str::to_string),
            is_title: r.i64_of("is_title") != 0,
            make: r.opt_str("make").map(str::to_string),
            rank: r.f64_of("rank").unwrap_or(0.0),
            score: 0.0,
            coverage: 1.0,
            matched: Vec::new(),
        }
    }
    fn date(&self) -> Option<&str> {
        self.posted_at.as_deref().or(self.last_post_at.as_deref())
    }
}

struct ThreadGroup {
    thread_id: i64,
    score: f64,
    posts: Vec<Scored>,
    date: String,
    full: bool,
}

impl SearchEngine {
    pub fn new(db: Arc<Db>, translator: Option<Arc<Translator>>) -> Self {
        SearchEngine { db, translator }
    }

    // ------------------------------------------------------------------ analyse de la requête
    fn fuzzy_terms(&self, word: &str, limit: usize) -> Vec<String> {
        let n = char_len(word);
        if n < 4 || !is_letters(word) {
            return vec![];
        }
        let row = self.db.query_one("SELECT df FROM vocab WHERE term=?", &[s(word)]).ok().flatten();
        // mot présent dans la base : on ne propose que des formes nettement plus fréquentes
        let min_df = match &row {
            Some(r) => (r.i64_of("df") * 5).max(2),
            None => 1,
        };
        let maxd = if n <= 6 { 1 } else { 2 };
        let chars: Vec<char> = format!("^{word}$").chars().collect();
        let mut tris: Vec<String> = (0..n).map(|k| chars[k..k + 3].iter().collect()).collect();
        tris.sort();
        tris.dedup();
        let need = (tris.len() as i64 - 3 * maxd as i64).max(1);
        let mut params: Vec<SqlValue> = tris.iter().map(|t| s(t)).collect();
        params.push(i(need));
        let sql = format!(
            "SELECT term, COUNT(*) c FROM vocab_tri WHERE tri IN ({}) GROUP BY term HAVING c>=? ORDER BY c DESC LIMIT 300",
            vec!["?"; tris.len()].join(",")
        );
        let rows = self.db.query(&sql, &params).unwrap_or_default();
        let mut cands: Vec<(usize, String)> = Vec::new();
        for r in rows {
            let t = r.str_of("term");
            if t == word || char_len(t).abs_diff(n) > maxd {
                continue;
            }
            let d = osa_distance(word, t, maxd);
            if d <= maxd {
                cands.push((d, t.to_string()));
            }
        }
        if cands.is_empty() {
            return vec![];
        }
        let sql = format!("SELECT term, df FROM vocab WHERE term IN ({})", vec!["?"; cands.len()].join(","));
        let p: Vec<SqlValue> = cands.iter().map(|(_, t)| s(t)).collect();
        let dfs: HashMap<String, i64> = self
            .db
            .query(&sql, &p)
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.str_of("term").to_string(), r.i64_of("df")))
            .collect();
        cands.retain(|(_, t)| dfs.get(t).copied().unwrap_or(0) >= min_df);
        cands.sort_by(|a, b| a.0.cmp(&b.0).then(dfs.get(&b.1).cmp(&dfs.get(&a.1))));
        cands.into_iter().take(limit).map(|(_, t)| t).collect()
    }

    fn add_glossary(c: &mut Concept, ci: usize) {
        c.glossary.push(glossary::concept_label(ci));
        for (term, lang) in glossary::concept_terms(ci) {
            for a in term_alts(&term, lang, "glossaire") {
                c.add(a);
            }
        }
    }

    /// Transforme la requête en concepts (chacun = ensemble d'alternatives multilingues).
    pub fn analyze(&self, q_in: &str, translate: bool, fuzzy: bool, languages: &[String]) -> Analysis {
        let mut info = Map::new();
        info.insert("query".into(), Value::from(q_in));
        info.insert("translations".into(), json!({}));
        info.insert("languages".into(), json!([]));
        info.insert("mt_provider".into(), Value::Null);
        info.insert("mt_error".into(), Value::from(""));
        info.insert("vehicle".into(), Value::Null);
        let q = q_in.trim();
        let phrases: Vec<String> = QUOTED.captures_iter(q).map(|c| c[1].to_string()).collect();
        let rest_raw = QUOTED_ANY.replace_all(q, " ").to_string();
        let excluded: Vec<String> = rest_raw
            .split_whitespace()
            .filter(|w| w.starts_with('-') && w.chars().count() > 1)
            .map(|w| w[1..].to_string())
            .collect();
        let rest: String = rest_raw
            .split_whitespace()
            .filter(|w| !(w.starts_with('-') && w.chars().count() > 1))
            .collect::<Vec<_>>()
            .join(" ");
        let mut src = detect(q, None).or_else(|| glossary_lang(&rest)).unwrap_or_else(|| "fr".into());
        if !glossary::LANG_ORDER.contains(&src.as_str()) && src != "uk" {
            src = "fr".into();
        }
        info.insert("lang".into(), Value::from(src.clone()));
        let mut concepts: Vec<Concept> = Vec::new();
        let mut units: Vec<(usize, String)> = Vec::new(); // (concept, texte à traduire)

        // 1) expressions exactes entre guillemets
        for ph in &phrases {
            let mut c = Concept::new(ph, "phrase", 1.5);
            for a in term_alts(ph, &src, "original") {
                c.add(a);
            }
            if !c.alts.is_empty() {
                units.push((concepts.len(), ph.clone()));
                concepts.push(c);
            }
        }

        // 2) véhicule (marque / modèle : jamais traduits, alias multilingues ajoutés)
        let mut folded_rest = fold(&rest);
        let veh = if rest.is_empty() { None } else { find_vehicle(&rest, "") };
        let mut consumed: Vec<String> = Vec::new();
        if let Some(veh) = &veh {
            info.insert("vehicle".into(), Value::from(veh.label.clone()));
            let vi = vehicle_index();
            let aliases: Vec<&String> = if veh.make.is_empty() {
                vec![]
            } else {
                vi.alias_list.iter().filter(|(_, mk)| *mk == veh.make).map(|(a, _)| a).collect()
            };
            let hit: Vec<String> = aliases
                .iter()
                .filter(|a| BRegex::single(spaced(a)).is_match(&folded_rest))
                .map(|a| (*a).clone())
                .collect();
            if !hit.is_empty() {
                let mut c = Concept::new(&veh.make, "vehicle", 1.0);
                for a in &aliases {
                    for alt in term_alts(a, "", "alias") {
                        if alt.mode == Mode::Prefix {
                            continue;
                        }
                        c.add(alt);
                    }
                }
                concepts.push(c);
                consumed.extend(hit);
            }
            if let Some(model) = &veh.model {
                let (mut m, mut gen) = (model.clone(), None::<String>);
                if let Some(g) = GEN_SPLIT.captures(model) {
                    m = g[1].to_string();
                    gen = Some(g[2].to_string());
                }
                let fm = fold(&m);
                if let Some(gen) = &gen {
                    // la génération (« Golf 4 », « Clio III ») est un bonus de classement, pas une obligation
                    info.insert("vehicle_gen".into(), Value::from(gen_variants(&fm, gen)));
                    let pat = format!("{}[\\s\\-]?{}", spaced(&fm), regex::escape(&fold(gen)));
                    if let Some((a, b)) = BRegex::single(pat).find(&folded_rest) {
                        folded_rest = format!("{} {} {}", &folded_rest[..a], fm, &folded_rest[b..]);
                    }
                }
                if BRegex::single(spaced(&fm)).is_match(&folded_rest) {
                    let mut c = Concept::new(model, "vehicle", 1.2);
                    let toks = split_words(&index_text(&fm)).into_iter().map(str::to_string).collect::<Vec<_>>();
                    if !toks.is_empty() {
                        c.add(Alt::new(&toks.join(" "), "", "original", if toks.len() > 1 { Mode::Phrase } else { Mode::Exact }));
                        if toks.len() > 1 {
                            c.add(Alt::new(&toks.concat(), "", "original", Mode::Exact));
                        }
                        concepts.push(c);
                        consumed.push(fm.clone());
                    }
                }
            }
        }
        let mut cons: Vec<String> = consumed.into_iter().collect::<HashSet<_>>().into_iter().collect();
        cons.sort_by(|a, b| char_len(b).cmp(&char_len(a)).then(a.cmp(b)));
        for c in cons {
            folded_rest = BRegex::single(spaced(&c)).replace_first(&folded_rest, " ");
        }

        // 3) expressions du glossaire (« ne démarre pas », « filtre à particules »...)
        let mut found = glossary::find_phrases(&folded_rest);
        found.sort_by_key(|x| x.0);
        for (a, b, ci) in &found {
            let label = folded_rest[*a..*b].to_string();
            let mut c = Concept::new(&label, "phrase", 1.3);
            for al in term_alts(&label, &src, "original") {
                c.add(al);
            }
            Self::add_glossary(&mut c, *ci);
            units.push((concepts.len(), label));
            concepts.push(c);
        }
        let mut found_desc = found.clone();
        found_desc.sort_by(|x, y| y.0.cmp(&x.0));
        for (a, b, _) in found_desc {
            folded_rest = format!("{} {}", &folded_rest[..a], &folded_rest[b..]);
        }

        // 4) mots restants
        let mut words: Vec<String> = Vec::new();
        for rt in RAW_TOKEN.find_iter(&folded_rest.clone()) {
            let rt = rt.as_str();
            let toks = tokens(rt);
            if toks.is_empty() {
                continue;
            }
            if toks.len() > 1 || rt.chars().any(|c| c.is_ascii_digit() || c.is_numeric()) {
                // code / référence / cylindrée : « p0300 », « 1.6 », « edc16c34 »
                let mut c = Concept::new(rt.trim_matches(|c| c == '.' || c == ':'), "code", 1.4);
                c.add(Alt::new(&toks.join(" "), "", "original", if toks.len() > 1 { Mode::Phrase } else { Mode::Exact }));
                if toks.len() > 1 && toks.iter().all(|t| char_len(t) <= 4) {
                    c.add(Alt::new(&toks.concat(), "", "original", Mode::Exact));
                }
                concepts.push(c);
                continue;
            }
            words.push(toks[0].clone());
        }
        let mut content_words: Vec<String> = words.iter().filter(|w| !is_stopword(w, None)).cloned().collect();
        if content_words.is_empty() {
            content_words = words.clone();
        }
        for w in &content_words {
            let mut c = Concept::new(w, "word", 1.0);
            for a in word_alts(w, &src, "original") {
                c.add(a);
            }
            for ci in glossary::lookup_word(w, Some(&src)) {
                Self::add_glossary(&mut c, ci);
            }
            if fuzzy {
                for t in self.fuzzy_terms(&index_text(w), 3) {
                    c.fuzzy.push(t.clone());
                    c.add(Alt::new(&t, &src, "approchant", Mode::Exact));
                }
            }
            units.push((concepts.len(), w.clone()));
            concepts.push(c);
        }

        // 5) traduction automatique (requête entière + chaque élément) vers les langues de la base
        let langs: Vec<String> = languages.iter().filter(|l| **l != src).cloned().collect();
        info.insert("languages".into(), Value::from(langs.clone()));
        if translate && !langs.is_empty() && !units.is_empty() {
            if let Some(tr) = &self.translator {
                let mut items = vec![q.to_string()];
                items.extend(units.iter().map(|(_, u)| u.clone()));
                let t0 = Instant::now();
                let res = tr.translate_query(&items, &langs, &src, Duration::from_secs(8));
                let mut ok = false;
                let mut translations = Map::new();
                for (lang, tr) in res {
                    let Some(tr) = tr else { continue };
                    if tr.is_empty() {
                        continue;
                    }
                    ok = true;
                    if let Some(Some(t0s)) = tr.first() {
                        if !t0s.is_empty() && fold(t0s) != fold(q) {
                            translations.insert(lang.clone(), Value::from(t0s.clone()));
                        }
                    }
                    for ((ci, u), t) in units.iter().zip(tr.iter().skip(1)) {
                        let Some(t) = t else { continue };
                        if t.is_empty() {
                            continue;
                        }
                        let toks = tokens(t);
                        let mut content: Vec<String> = toks.iter().filter(|x| !ALL_STOPWORDS.contains(*x)).cloned().collect();
                        if content.is_empty() {
                            content = toks.clone();
                        }
                        if content.is_empty() || (toks.len() == 1 && toks[0] == index_text(u)) {
                            continue;
                        }
                        let c = &mut concepts[*ci];
                        if toks.len() == 1 || content.len() == 1 {
                            for a in word_alts(&content[0], &lang, "traduction") {
                                c.add(a);
                            }
                        }
                        if toks.len() > 1 {
                            c.add(Alt::new(&toks.join(" "), &lang, "traduction", Mode::Phrase));
                        }
                    }
                }
                info.insert("translations".into(), Value::Object(translations));
                info.insert("mt_provider".into(), if ok { Value::from("ok") } else { Value::Null });
                if !ok {
                    let e = tr.last_error();
                    info.insert(
                        "mt_error".into(),
                        Value::from(if e.is_empty() { "traduction automatique indisponible".to_string() } else { e }),
                    );
                }
                info.insert("mt_ms".into(), Value::from(t0.elapsed().as_millis() as u64));
            }
        }
        for c in concepts.iter_mut() {
            if matches!(c.kind, "word" | "phrase" | "code") && !phrases.contains(&c.label) {
                c.label = orig_label(q, &c.label);
            }
        }
        Analysis { concepts, excluded, info }
    }

    // ------------------------------------------------------------------ recherche
    fn where_clause(filters: &Filters) -> (Vec<String>, Vec<SqlValue>) {
        let mut sql = Vec::new();
        let mut params = Vec::new();
        if let Some(site) = &filters.site {
            let ids: Vec<i64> = site.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if !ids.is_empty() {
                sql.push(format!("p.site_id IN ({})", vec!["?"; ids.len()].join(",")));
                params.extend(ids.into_iter().map(i));
            }
        }
        if let Some(l) = &filters.lang {
            sql.push("p.lang=?".into());
            params.push(s(l));
        }
        if let Some(m) = &filters.make {
            sql.push("COALESCE(p.vehicle_make, t.vehicle_make)=?".into());
            params.push(s(m));
        }
        if let Some(d) = &filters.date_from {
            sql.push("COALESCE(p.posted_at, t.last_post_at)>=?".into());
            params.push(s(d));
        }
        if let Some(d) = &filters.date_to {
            sql.push("COALESCE(p.posted_at, t.last_post_at)<=?".into());
            params.push(s(&if d.len() == 10 { format!("{d}T23:59:59") } else { d.clone() }));
        }
        (sql, params)
    }

    fn fts_rows(&self, m: &str, filters: &Filters, limit: i64, exclude: Option<&HashSet<i64>>) -> Result<Vec<Scored>, String> {
        let (wh, params) = Self::where_clause(filters);
        let mut sql = String::from(
            "SELECT p.id, p.thread_id, p.site_id, p.posted_at, p.lang, p.is_title, \
             COALESCE(p.vehicle_make, t.vehicle_make) make, t.last_post_at, \
             bm25(posts_fts, 5.0, 1.0, 2.0, 1.5) AS rank \
             FROM posts_fts JOIN posts p ON p.id=posts_fts.rowid JOIN threads t ON t.id=p.thread_id \
             WHERE posts_fts MATCH ?",
        );
        if !wh.is_empty() {
            sql.push_str(" AND ");
            sql.push_str(&wh.join(" AND "));
        }
        sql.push_str(" ORDER BY rank LIMIT ?");
        let mut p = vec![s(m)];
        p.extend(params);
        p.push(i(limit));
        let rows = self.db.query(&sql, &p).map_err(|e| e.to_string())?;
        Ok(rows
            .iter()
            .map(Scored::from_row)
            .filter(|r| exclude.is_none_or(|ex| !ex.contains(&r.id)))
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn search(
        &self,
        q: &str,
        page: i64,
        per_page: i64,
        filters: &Filters,
        sort: &str,
        translate: bool,
        fuzzy: bool,
        languages: &[String],
    ) -> Value {
        let t0 = Instant::now();
        let q = q.trim();
        if q.is_empty() {
            return self.browse(page, per_page, filters, t0);
        }
        let an = self.analyze(q, translate, fuzzy, languages);
        let mut info = an.info;
        let concepts: Vec<Concept> = an.concepts.into_iter().filter(|c| !c.alts.is_empty()).collect();
        if concepts.is_empty() {
            return json!({"info": info, "results": [], "total_threads": 0, "total_posts": 0, "facets": {},
                          "page": page, "pages": 0, "elapsed_ms": t0.elapsed().as_millis() as u64});
        }
        let qlang = info.get("lang").and_then(|v| v.as_str()).unwrap_or("fr").to_string();
        let mut excl = String::new();
        if !an.excluded.is_empty() {
            let mut ex_alts = Vec::new();
            for w in &an.excluded {
                if let Some(a) = term_alts(w, &qlang, "original").first() {
                    ex_alts.push(a.fts());
                }
            }
            if !ex_alts.is_empty() {
                excl = format!(" NOT ({})", ex_alts.join(" OR "));
            }
        }
        let and_expr = concepts.iter().map(|c| c.fts()).collect::<Vec<_>>().join(" AND ") + &excl;
        let mut rows = match self.fts_rows(&and_expr, filters, CANDIDATES, None) {
            Ok(r) => r,
            Err(e) => {
                info.insert("error".into(), Value::from(format!("Requête non comprise : {e}")));
                vec![]
            }
        };
        let full_ids: HashSet<i64> = rows.iter().map(|r| r.id).collect();
        let capped = rows.len() as i64 >= CANDIDATES;
        if concepts.len() >= 2 && rows.len() < 300 {
            let or_expr = format!("({}){}", concepts.iter().map(|c| c.fts()).collect::<Vec<_>>().join(" OR "), excl);
            if let Ok(more) = self.fts_rows(&or_expr, filters, CANDIDATES, Some(&full_ids)) {
                rows.extend(more);
            }
        }
        // couverture / classement
        let mut texts: HashMap<i64, (String, String)> = HashMap::new();
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        for chunk in ids.chunks(500) {
            let sql = format!(
                "SELECT rowid, title, content FROM posts_fts WHERE rowid IN ({})",
                vec!["?"; chunk.len()].join(",")
            );
            let p: Vec<SqlValue> = chunk.iter().map(|x| i(*x)).collect();
            for r in self.db.query(&sql, &p).unwrap_or_default() {
                texts.insert(r.i64_of("rowid"), (r.str_of("title").to_string(), r.str_of("content").to_string()));
            }
        }
        let total_w: f64 = concepts.iter().map(|c| c.weight).sum();
        let q_phrase = tokens(&q.replace('"', " "));
        let mut phrase_rx: Vec<BRegex> = Vec::new();
        if q_phrase.len() >= 2 {
            phrase_rx.push(BRegex::single(q_phrase.iter().map(|t| regex::escape(t)).collect::<Vec<_>>().join(r"[\W_]+")));
        }
        if let Some(Value::Array(gv)) = info.get("vehicle_gen") {
            for g in gv.iter().filter_map(|x| x.as_str()) {
                phrase_rx.push(BRegex::single(
                    g.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"[\W_]*"),
                ));
            }
        }
        if let Some(Value::Object(trs)) = info.get("translations") {
            for tr in trs.values().filter_map(|x| x.as_str()) {
                let tt = tokens(tr);
                if tt.len() >= 2 {
                    phrase_rx.push(BRegex::single(tt.iter().map(|t| regex::escape(t)).collect::<Vec<_>>().join(r"[\W_]+")));
                }
            }
        }
        let max_r = rows.iter().map(|r| -r.rank).fold(1e-9f64, f64::max);
        let now = crate::dates::now_local();
        let qmake: Option<String> = if truthy(info.get("vehicle")) {
            concepts.iter().find(|c| c.kind == "vehicle").map(|c| c.label.clone())
        } else {
            None
        };
        let mut scored: Vec<Scored> = Vec::new();
        let empty = (String::new(), String::new());
        for mut r in rows {
            let (title, content) = texts.get(&r.id).unwrap_or(&empty);
            let mut matched = Vec::new();
            let (mut tmatched, mut omatched) = (0.0f64, 0.0f64);
            for (ci, c) in concepts.iter().enumerate() {
                let rx = c.compiled(false);
                let in_t = rx.is_match(title);
                if in_t || rx.is_match(content) {
                    matched.push(ci);
                    if in_t {
                        tmatched += c.weight;
                    }
                    // bonus quand le mot exact saisi (dans la langue de la requête) est présent
                    let orx = c.compiled_original();
                    if orx.is_match(title) || orx.is_match(content) {
                        omatched += c.weight;
                    }
                }
            }
            let mut cov: f64 = matched.iter().map(|&k| concepts[k].weight).sum::<f64>() / total_w;
            let in_full = full_ids.contains(&r.id);
            if !in_full && (cov < 0.5 || matched.is_empty()) {
                continue;
            }
            if in_full && matched.len() < concepts.len() {
                // correspondance via racine FTS plus large que la regex : on garde mais sans bonus
                cov = cov.max(0.75);
            }
            let mut bonus = 0.0;
            let hay = format!("{title}\n{content}");
            if phrase_rx.iter().any(|p| p.is_match(&hay)) {
                bonus += 12.0;
            }
            let mut score = 100.0 * cov + bonus + 6.0 * (tmatched / total_w) + 12.0 * (omatched / total_w)
                + 10.0 * ((-r.rank) / max_r);
            if let Some(d) = r.date() {
                if let Some(dt) = parse_iso_prefix(d) {
                    let age_days = (now - dt).num_seconds().div_euclid(86400) as f64;
                    score += (3.0 - age_days / 365.0).max(0.0);
                }
            }
            if qmake.is_some() && r.make.as_deref() == qmake.as_deref() {
                score += 4.0;
            }
            if r.is_title {
                score -= 3.0;
            }
            r.score = score;
            r.coverage = cov;
            r.matched = matched;
            scored.push(r);
        }
        self.assemble(scored, &concepts, info, page, per_page, sort, t0, capped, &full_ids)
    }

    fn browse(&self, page: i64, per_page: i64, filters: &Filters, t0: Instant) -> Value {
        let (wh, mut params) = Self::where_clause(filters);
        let mut sql = String::from(
            "SELECT p.id, p.thread_id, p.site_id, p.posted_at, p.lang, p.is_title, \
             COALESCE(p.vehicle_make, t.vehicle_make) make, t.last_post_at FROM posts p \
             JOIN threads t ON t.id=p.thread_id",
        );
        if !wh.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&wh.join(" AND "));
        }
        sql.push_str(" ORDER BY COALESCE(p.posted_at, t.last_post_at) DESC LIMIT ?");
        params.push(i(CANDIDATES));
        let rows: Vec<Scored> = self.db.query(&sql, &params).unwrap_or_default().iter().map(Scored::from_row).collect();
        let capped = rows.len() as i64 >= CANDIDATES;
        let mut info = Map::new();
        info.insert("query".into(), Value::from(""));
        info.insert("translations".into(), json!({}));
        info.insert("languages".into(), json!([]));
        info.insert("browse".into(), Value::Bool(true));
        self.assemble(rows, &[], info, page, per_page, "recent", t0, capped, &HashSet::new())
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(
        &self,
        scored: Vec<Scored>,
        concepts: &[Concept],
        mut info: Map<String, Value>,
        page: i64,
        per_page: i64,
        sort: &str,
        t0: Instant,
        capped: bool,
        full_ids: &HashSet<i64>,
    ) -> Value {
        let mut order: Vec<i64> = Vec::new();
        let mut groups: HashMap<i64, Vec<Scored>> = HashMap::new();
        for r in &scored {
            if !groups.contains_key(&r.thread_id) {
                order.push(r.thread_id);
            }
            groups.entry(r.thread_id).or_default().push(r.clone());
        }
        let mut threads: Vec<ThreadGroup> = Vec::new();
        for tid in order {
            let mut posts = groups.remove(&tid).unwrap_or_default();
            posts.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
            let best_score = posts[0].score;
            let date = posts.iter().filter_map(|p| p.date()).max().unwrap_or("").to_string();
            let full = posts.iter().any(|p| full_ids.contains(&p.id));
            let n = posts.len() as f64;
            threads.push(ThreadGroup { thread_id: tid, score: best_score + 2.0 * (n - 1.0).ln_1p(), posts, date, full });
        }
        match sort {
            "recent" => threads.sort_by(|a, b| b.date.cmp(&a.date)),
            "ancien" => threads.sort_by(|a, b| {
                let da = if a.date.is_empty() { "9999" } else { a.date.as_str() };
                let db = if b.date.is_empty() { "9999" } else { b.date.as_str() };
                da.cmp(db)
            }),
            _ => threads.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal)),
        }
        let facets = self.facets(&scored);
        let total = threads.len() as i64;
        let per_page = per_page.max(1);
        let pages = if total > 0 { ((total + per_page - 1) / per_page).max(1) } else { 0 };
        let page = page.clamp(1, pages.max(1));
        let start = ((page - 1) * per_page) as usize;
        let sel: Vec<&ThreadGroup> = threads.iter().skip(start).take(per_page as usize).collect();
        let results = self.hydrate(&sel, concepts);
        info.insert("concepts".into(), Value::Array(concepts.iter().map(concept_info).collect()));
        json!({"info": info, "results": results, "total_threads": total, "total_posts": scored.len(),
               "capped": capped, "facets": facets, "page": page, "pages": pages,
               "elapsed_ms": t0.elapsed().as_millis() as u64})
    }

    fn facets(&self, scored: &[Scored]) -> Value {
        let mut site_c: Vec<(i64, i64)> = Vec::new();
        let mut lang_c: Vec<(String, i64)> = Vec::new();
        let mut make_c: Vec<(String, i64)> = Vec::new();
        let mut year_c: Vec<(String, i64)> = Vec::new();
        fn bump<K: PartialEq + Clone>(v: &mut Vec<(K, i64)>, k: &K) {
            match v.iter_mut().find(|(x, _)| x == k) {
                Some(e) => e.1 += 1,
                None => v.push((k.clone(), 1)),
            }
        }
        let mut seen = HashSet::new();
        for r in scored {
            if !seen.insert(r.thread_id) {
                continue;
            }
            bump(&mut site_c, &r.site_id);
            if let Some(l) = &r.lang {
                bump(&mut lang_c, l);
            }
            if let Some(m) = &r.make {
                bump(&mut make_c, m);
            }
            if let Some(d) = r.date() {
                let y: String = d.chars().take(4).collect();
                bump(&mut year_c, &y);
            }
        }
        let mut names: HashMap<i64, String> = HashMap::new();
        if !site_c.is_empty() {
            let sql = format!("SELECT id, name FROM sites WHERE id IN ({})", vec!["?"; site_c.len()].join(","));
            let p: Vec<SqlValue> = site_c.iter().map(|(k, _)| i(*k)).collect();
            for r in self.db.query(&sql, &p).unwrap_or_default() {
                names.insert(r.i64_of("id"), r.str_of("name").to_string());
            }
        }
        fn most_common<K: Clone>(mut v: Vec<(K, i64)>, n: usize) -> Vec<(K, i64)> {
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v.truncate(n);
            v
        }
        year_c.sort_by(|a, b| b.cmp(a));
        year_c.truncate(30);
        json!({
            "sites": most_common(site_c, 40).into_iter().map(|(k, n)| json!({"id": k, "name": names.get(&k).cloned().unwrap_or_else(|| k.to_string()), "n": n})).collect::<Vec<_>>(),
            "langs": most_common(lang_c, 20).into_iter().map(|(k, n)| json!({"id": k, "n": n})).collect::<Vec<_>>(),
            "makes": most_common(make_c, 30).into_iter().map(|(k, n)| json!({"id": k, "n": n})).collect::<Vec<_>>(),
            "years": year_c.into_iter().map(|(k, n)| json!({"id": k, "n": n})).collect::<Vec<_>>(),
        })
    }

    fn hydrate(&self, sel: &[&ThreadGroup], concepts: &[Concept]) -> Vec<Value> {
        if sel.is_empty() {
            return vec![];
        }
        let tids: Vec<SqlValue> = sel.iter().map(|t| i(t.thread_id)).collect();
        let trows: HashMap<i64, Row> = self
            .db
            .query(
                &format!(
                    "SELECT t.*, s.name site_name, s.url site_url FROM threads t JOIN sites s ON s.id=t.site_id WHERE t.id IN ({})",
                    vec!["?"; tids.len()].join(",")
                ),
                &tids,
            )
            .unwrap_or_default()
            .into_iter()
            .map(|r| (r.i64_of("id"), r))
            .collect();
        let pids: Vec<SqlValue> = sel.iter().flat_map(|t| t.posts.iter().take(3).map(|p| i(p.id))).collect();
        let prows: HashMap<i64, Row> = if pids.is_empty() {
            HashMap::new()
        } else {
            self.db
                .query(&format!("SELECT * FROM posts WHERE id IN ({})", vec!["?"; pids.len()].join(",")), &pids)
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.i64_of("id"), r))
                .collect()
        };
        let mut out = Vec::new();
        for t in sel {
            let Some(th) = trows.get(&t.thread_id) else { continue };
            let mut posts_out: Vec<Value> = Vec::new();
            for p in t.posts.iter().take(3) {
                if let Some(pr) = prows.get(&p.id) {
                    posts_out.push(self.post_view(pr, th, concepts, Some(p), false));
                }
            }
            let title = th.str_of("title").to_string();
            let mut tspans = query_spans(&title, concepts);
            tspans.extend(find_spans(&title));
            let mut veh: Option<Value> = None;
            for pv in &posts_out {
                if truthy(pv.get("vehicle")) {
                    let v = &pv["vehicle"];
                    let cur_has_model = veh.as_ref().is_some_and(|c| truthy(c.get("model")));
                    if veh.is_none() || (truthy(v.get("model")) && !cur_has_model) {
                        veh = Some(v.clone());
                    }
                }
            }
            if th.opt_str("vehicle_label").is_some() && veh.as_ref().is_none_or(|v| !truthy(v.get("model"))) {
                veh = Some(json!({"label": th.get("vehicle_label"), "make": th.get("vehicle_make"),
                                  "model": th.get("vehicle_model"), "year": th.get("vehicle_year")}));
            }
            if let Some(v) = &veh {
                tspans.extend(vehicle_spans(
                    &title,
                    v.get("make").and_then(|x| x.as_str()),
                    v.get("model").and_then(|x| x.as_str()),
                ));
            }
            let lang = if truthy(th.get("lang")) {
                th["lang"].clone()
            } else {
                posts_out.first().and_then(|p| p.get("lang").cloned()).unwrap_or(Value::Null)
            };
            let date = if !t.date.is_empty() {
                Value::from(t.date.clone())
            } else if truthy(th.get("last_post_at")) {
                th["last_post_at"].clone()
            } else {
                th.get("created_at").cloned().unwrap_or(Value::Null)
            };
            out.push(json!({
                "thread_id": th.i64_of("id"), "title": title, "title_html": render(&title, &tspans, None),
                "title_lang": detect(&title, None).map(Value::from).unwrap_or_else(|| th.get("lang").cloned().unwrap_or(Value::Null)),
                "url": th.get("url"), "forum": th.get("forum_name"), "replies": th.get("replies"),
                "site": {"id": th.get("site_id"), "name": th.get("site_name"), "url": th.get("site_url")},
                "date": date, "lang": lang, "vehicle": veh, "title_only": th.i64_of("title_only") != 0,
                "posts": posts_out, "more_posts": (t.posts.len() as i64 - 3).max(0), "match_full": t.full,
                "score": (t.score * 10.0).round() / 10.0,
            }));
        }
        out
    }

    fn post_view(&self, pr: &Row, th: &Row, concepts: &[Concept], scored: Option<&Scored>, full: bool) -> Value {
        let mut content = pr.str_of("content").to_string();
        if pr.i64_of("is_title") != 0 {
            let t = th.str_of("title");
            if !t.is_empty() {
                content = t.to_string();
            }
        }
        let qspans = query_spans(&content, concepts);
        let (a, b) = if full || char_len(&content) <= 600 { (0, content.len()) } else { best_window(&content, &qspans, 520) };
        let excerpt = &content[a..b];
        let mut spans: Vec<Span> = qspans.iter().filter(|(s0, e0, _)| *s0 >= a && *e0 <= b).map(|(s0, e0, c)| (s0 - a, e0 - a, *c)).collect();
        spans.extend(find_spans(excerpt));
        let veh: Option<Value> = pr.opt_str("vehicle_label").map(|_| {
            json!({"label": pr.get("vehicle_label"), "make": pr.get("vehicle_make"), "model": pr.get("vehicle_model"),
                   "year": pr.get("vehicle_year")})
        });
        if veh.is_some() || th.opt_str("vehicle_label").is_some() {
            let (mk, md) = match &veh {
                Some(v) => (v.get("make").and_then(|x| x.as_str()), v.get("model").and_then(|x| x.as_str())),
                None => (th.opt_str("vehicle_make"), th.opt_str("vehicle_model")),
            };
            spans.extend(vehicle_spans(excerpt, mk, md));
        }
        let tags: Value = serde_json::from_str(pr.opt_str("tags").unwrap_or("{}")).unwrap_or(json!({}));
        let html = format!(
            "{}{}{}",
            if a > 0 { "… " } else { "" },
            render(excerpt, &spans, None),
            if b < content.len() { " …" } else { "" }
        );
        let url = pr.get("url").filter(|v| v.as_str().is_some_and(|s| !s.is_empty())).cloned().unwrap_or_else(|| th.get("url").cloned().unwrap_or(Value::Null));
        json!({
            "id": pr.i64_of("id"), "url": url, "author": pr.get("author"), "date": pr.get("posted_at"),
            "date_raw": pr.get("date_raw"), "lang": pr.get("lang"), "excerpt": excerpt, "excerpt_html": html,
            "truncated": a > 0 || b < content.len(), "vehicle": veh, "tags": tags, "is_title": pr.i64_of("is_title") != 0,
            "coverage": scored.map(|s| Value::from((s.coverage * 100.0).round() / 100.0)).unwrap_or(Value::Null),
            "matched": if concepts.is_empty() { vec![] } else { scored.map(|s| s.matched.iter().map(|&k| concepts[k].label.clone()).collect::<Vec<_>>()).unwrap_or_default() },
        })
    }

    /// Message complet, coloré (traductions de la requête prises dans le cache).
    pub fn post_detail(&self, post_id: i64, q: &str, languages: &[String]) -> Option<Value> {
        let pr = self.db.query_one("SELECT * FROM posts WHERE id=?", &[i(post_id)]).ok()??;
        let th = self
            .db
            .query_one(
                "SELECT t.*, s.name site_name, s.url site_url FROM threads t JOIN sites s ON s.id=t.site_id WHERE t.id=?",
                &[i(pr.i64_of("thread_id"))],
            )
            .ok()??;
        let concepts = if q.is_empty() { vec![] } else { self.analyze(q, !languages.is_empty(), true, languages).concepts };
        let mut view = self.post_view(&pr, &th, &concepts, None, true);
        view["thread"] = json!({"id": th.get("id"), "title": th.get("title"), "url": th.get("url"), "forum": th.get("forum_name"),
                                "site": {"id": th.get("site_id"), "name": th.get("site_name"), "url": th.get("site_url")}});
        Some(view)
    }

    /// HTML coloré de textes écrits en `lang` (traductions d'extraits) : termes de la requête + infos.
    pub fn highlight_many(&self, texts: &[String], q: &str, lang: &str) -> Vec<String> {
        let mut rxs: Vec<BRegex> = Vec::new();
        if !q.is_empty() {
            let an = self.analyze(q, true, false, &[lang.to_string()]);
            for c in &an.concepts {
                let alts: Vec<&Alt> = c.alts.iter().filter(|a| a.lang == lang || a.lang.is_empty()).collect();
                if !alts.is_empty() {
                    rxs.push(compile_alts(alts.into_iter(), true));
                }
            }
        }
        texts
            .iter()
            .map(|text| {
                let mut spans: Vec<Span> = Vec::new();
                if !rxs.is_empty() {
                    let fm = fold_with_map(text);
                    for rx in &rxs {
                        for (a, b) in rx.find_iter(&fm.folded) {
                            if b > a {
                                spans.push((fm.orig_start(a), fm.orig_end(b), "q"));
                            }
                        }
                    }
                }
                spans.extend(find_spans(text));
                if let Some(v) = find_vehicle(text, "") {
                    spans.extend(vehicle_spans(text, Some(&v.make), v.model.as_deref()));
                }
                render(text, &spans, None)
            })
            .collect()
    }
}

fn parse_iso_prefix(d: &str) -> Option<NaiveDateTime> {
    let d: String = d.chars().take(19).collect();
    crate::dates::parse_iso(&d).or_else(|| NaiveDateTime::parse_from_str(&d, "%Y-%m-%dT%H:%M").ok())
}

fn concept_info(c: &Concept) -> Value {
    let mut by_lang: Vec<(String, Vec<String>)> = Vec::new();
    for a in &c.alts {
        if matches!(a.source, "traduction" | "glossaire" | "alias") && !a.lang.is_empty() {
            let txt = format!("{}{}", a.text, if a.mode == Mode::Prefix { "…" } else { "" });
            let idx = match by_lang.iter().position(|(l, _)| *l == a.lang) {
                Some(k) => k,
                None => {
                    by_lang.push((a.lang.clone(), vec![]));
                    by_lang.len() - 1
                }
            };
            let lst = &mut by_lang[idx].1;
            if !lst.contains(&txt) && lst.len() < 6 {
                lst.push(txt);
            }
        }
    }
    let mut alts = Map::new();
    for (l, v) in by_lang {
        alts.insert(l, Value::from(v));
    }
    json!({"label": c.label, "kind": c.kind, "fuzzy": c.fuzzy, "glossary": c.glossary, "alts": alts, "count": c.alts.len()})
}

/// Positions (octets du texte d'origine) des termes de la requête.
fn query_spans(text: &str, concepts: &[Concept]) -> Vec<Span> {
    if text.is_empty() || concepts.is_empty() {
        return vec![];
    }
    let fm = fold_with_map(text);
    let mut spans = Vec::new();
    for c in concepts {
        for (a, b) in c.compiled(true).find_iter(&fm.folded) {
            if b > a {
                spans.push((fm.orig_start(a), fm.orig_end(b), "q"));
            }
        }
    }
    spans
}

/// Langue probable d'une requête courte d'après les termes du glossaire (à égalité : français).
fn glossary_lang(text: &str) -> Option<String> {
    let f = fold(text);
    let mut votes: Vec<(&'static str, i64)> = Vec::new();
    let mut vote = |l: &'static str, n: i64| match votes.iter_mut().find(|(x, _)| *x == l) {
        Some(e) => e.1 += n,
        None => votes.push((l, n)),
    };
    for (a, b, ci) in glossary::find_phrases(&f) {
        let m = &f[a..b];
        for (term, lang) in glossary::concept_terms(ci) {
            if fold(&term) == m {
                vote(lang, 2);
            }
        }
    }
    for w in split_words(&index_text(&f)) {
        for ci in glossary::lookup_word(w, Some("fr")) {
            for (term, lang) in glossary::concept_terms(ci) {
                if index_text(&fold(&term)) == w {
                    vote(lang, 1);
                }
            }
        }
    }
    if votes.is_empty() {
        return None;
    }
    let top = votes.iter().map(|v| v.1).max().unwrap_or(0);
    if votes.iter().any(|(l, n)| *l == "fr" && *n == top) {
        return Some("fr".into());
    }
    // max(votes, key=(votes, k == "en")) : premier maximum, l'anglais l'emporte à égalité
    let mut best: Option<(&str, i64, bool)> = None;
    for (l, n) in &votes {
        let key = (*n, *l == "en");
        if best.is_none_or(|b| key > (b.1, b.2)) {
            best = Some((l, *n, *l == "en"));
        }
    }
    best.map(|b| b.0.to_string())
}

/// Libellé tel que saisi (« Démarreur » plutôt que la forme repliée « demarreur »).
fn orig_label(q: &str, folded_label: &str) -> String {
    let toks: Vec<&str> = folded_label.split_whitespace().collect();
    if toks.is_empty() {
        return folded_label.to_string();
    }
    let fm = fold_with_map(q);
    let rx = BRegex::single(toks.iter().map(|t| regex::escape(t)).collect::<Vec<_>>().join(r"[\W_]*"));
    if let Some((a, b)) = rx.find(&fm.folded) {
        if b > a {
            return q[fm.orig_start(a)..fm.orig_end(b)].to_string();
        }
    }
    folded_label.to_string()
}

const ROMAN: [(&str, &str); 9] =
    [("1", "i"), ("2", "ii"), ("3", "iii"), ("4", "iv"), ("5", "v"), ("6", "vi"), ("7", "vii"), ("8", "viii"), ("9", "ix")];

fn gen_variants(model_folded: &str, gen: &str) -> Vec<String> {
    let fg = fold(gen);
    let g = fg.replace("mk", "");
    let arabic: Option<&str> = if !g.is_empty() && g.chars().all(|c| c.is_ascii_digit()) {
        ROMAN.iter().find(|(k, _)| *k == g).map(|(k, _)| *k).or(Some(""))
    } else {
        ROMAN.iter().find(|(_, v)| *v == g).map(|(k, _)| *k)
    };
    let mut out: HashSet<String> = HashSet::new();
    out.insert(format!("{model_folded} {fg}"));
    if let Some(ar) = arabic.filter(|a| !a.is_empty()) {
        let roman = ROMAN.iter().find(|(k, _)| *k == ar).map(|(_, v)| *v).unwrap_or("");
        out.insert(format!("{model_folded} {ar}"));
        out.insert(format!("{model_folded} {roman}"));
        out.insert(format!("{model_folded} mk{ar}"));
        out.insert(format!("{model_folded} mk {ar}"));
    }
    let mut v: Vec<String> = out.into_iter().collect();
    v.sort();
    v
}

/// Fenêtre de texte (octets) couvrant le plus de correspondances distinctes ; calculs en caractères.
fn best_window(content: &str, spans: &[Span], width: usize) -> (usize, usize) {
    let ci = CharIndex::new(content);
    let n = ci.chars();
    let chars: Vec<char> = content.chars().collect();
    let rfind_space = |from: usize, to: usize| -> Option<usize> { (from..to.min(n)).rev().find(|&k| chars[k] == ' ') };
    let find_space = |from: usize, to: usize| -> Option<usize> { (from..to.min(n)).find(|&k| chars[k] == ' ') };
    if spans.is_empty() {
        let end = n.min(width);
        let cut = rfind_space((width as f64 * 0.8) as usize, end);
        let b = match cut {
            Some(c) if c > 0 && end < n => c,
            _ => end,
        };
        return (0, ci.byte_of(b));
    }
    let mut sp: Vec<(usize, usize)> = spans.iter().map(|(a, b, _)| (ci.char_of(*a), ci.char_of(*b))).collect();
    sp.sort();
    let mut best = (sp[0].0, sp[0].1);
    let mut best_score: i64 = -1;
    for (k, (s0, _)) in sp.iter().enumerate() {
        let start = s0.saturating_sub(90);
        let end = start + width;
        let inside: HashSet<(usize, usize)> = sp[k..].iter().filter(|(_, ee)| *ee <= end).copied().collect();
        let distinct: HashSet<String> =
            inside.iter().map(|(ss, ee)| chars[*ss..(*ee).min(n)].iter().collect::<String>().to_lowercase()).collect();
        let score = distinct.len() as i64 * 10 + inside.len() as i64;
        if score > best_score {
            best = (start, end);
            best_score = score;
        }
    }
    let (mut a, mut b) = best;
    b = b.min(n);
    if a > 0 {
        if let Some(sp0) = find_space(a, a + 30) {
            if sp0 > 0 {
                a = sp0 + 1;
            }
        }
    }
    if b < n {
        if let Some(sp1) = rfind_space(b.saturating_sub(40), b) {
            if sp1 > a {
                b = sp1;
            }
        }
    }
    (ci.byte_of(a), ci.byte_of(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osa() {
        assert_eq!(osa_distance("demareur", "demarreur", 2), 1);
        assert_eq!(osa_distance("ab", "ba", 2), 1);
        assert_eq!(osa_distance("abc", "xyzabc", 2), 3);
    }

    #[test]
    fn gens() {
        assert_eq!(gen_variants("golf", "4"), vec!["golf 4", "golf iv", "golf mk 4", "golf mk4"]);
        assert_eq!(gen_variants("clio", "III"), vec!["clio 3", "clio iii", "clio mk 3", "clio mk3"]);
    }
}
