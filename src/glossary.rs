//! Glossaire multilingue de l'électronique et de la réparation automobile.
//!
//! Sert à trouver les « traductions proches » sans connexion : une recherche sur « démarreur »
//! trouve aussi « starter motor », « motor de arranque », « Anlasser », « стартер », « مارش »...
//! Chaque ligne du fichier = un concept ; colonnes : fr | en | es | it | pt | de | nl | ar | ru | tr | pl.

use std::collections::{BTreeSet, HashMap};
use std::sync::{LazyLock, Mutex};

use regex::Regex;

use crate::stem::stem;
use crate::textnorm::{char_len, index_text, is_stopword, split_words};

pub const LANG_ORDER: [&str; 11] = ["fr", "en", "es", "it", "pt", "de", "nl", "ar", "ru", "tr", "pl"];

static RAW: &str = include_str!("../assets/data/glossary.txt");

/// Un concept : liste ordonnée (langue, termes).
pub type Concept = Vec<(&'static str, Vec<String>)>;

pub static CONCEPTS: LazyLock<Vec<Concept>> = LazyLock::new(|| {
    let mut concepts = Vec::new();
    for line in RAW.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut terms: Concept = Vec::new();
        for (lang, col) in LANG_ORDER.iter().zip(line.split('|')) {
            let vals: Vec<String> =
                col.split(',').map(|v| v.trim()).filter(|v| !v.is_empty()).map(str::to_string).collect();
            if !vals.is_empty() {
                terms.push((lang, vals));
            }
        }
        concepts.push(terms);
    }
    concepts
});

struct Index {
    exact: HashMap<String, BTreeSet<usize>>,
    stems: HashMap<(&'static str, String), BTreeSet<usize>>,
    /// (regex de l'expression multi-mots, concept), plus longues d'abord
    phrase_rx: Vec<(Regex, usize)>,
}

static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let mut exact: HashMap<String, BTreeSet<usize>> = HashMap::new();
    let mut stems: HashMap<(&'static str, String), BTreeSet<usize>> = HashMap::new();
    let mut phrases: Vec<(String, usize)> = Vec::new();
    for (ci, c) in CONCEPTS.iter().enumerate() {
        for (lang, vals) in c {
            for v in vals {
                let it = index_text(v);
                let toks = split_words(&it);
                if toks.is_empty() {
                    continue;
                }
                let f = toks.join(" ");
                exact.entry(f.clone()).or_default().insert(ci);
                if toks.len() > 1 {
                    phrases.push((f, ci));
                } else {
                    let s = stem(&f, lang);
                    if char_len(&s) >= 4 {
                        stems.entry((*lang, s)).or_default().insert(ci);
                    }
                }
            }
        }
    }
    phrases.sort_by(|a, b| char_len(&b.0).cmp(&char_len(&a.0)));
    let phrase_rx = phrases
        .into_iter()
        .map(|(p, ci)| {
            let pat = p.split(' ').map(regex::escape).collect::<Vec<_>>().join(r"[\W_]+");
            (Regex::new(&pat).unwrap(), ci)
        })
        .collect();
    Index { exact, stems, phrase_rx }
});

static LOOKUP_CACHE: LazyLock<Mutex<HashMap<(String, String), Vec<usize>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn has_cyrillic(w: &str) -> bool {
    w.chars().any(|c| ('а'..='я').contains(&c) || c == 'ё')
}

fn has_arabic(w: &str) -> bool {
    w.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c))
}

/// Concepts associés à un mot (déjà replié). Correspondance exacte, puis par racine
/// dans la langue de la requête, le français et l'anglais.
pub fn lookup_word(word: &str, lang: Option<&str>) -> Vec<usize> {
    let key = (word.to_string(), lang.unwrap_or("").to_string());
    if let Some(v) = LOOKUP_CACHE.lock().unwrap().get(&key) {
        return v.clone();
    }
    let res = lookup_word_uncached(word, lang);
    let mut cache = LOOKUP_CACHE.lock().unwrap();
    if cache.len() > 4096 {
        cache.clear();
    }
    cache.insert(key, res.clone());
    res
}

fn lookup_word_uncached(word: &str, lang: Option<&str>) -> Vec<usize> {
    let idx = &*INDEX;
    let w = index_text(word);
    if let Some(found) = idx.exact.get(&w) {
        if !found.is_empty() {
            return found.iter().copied().collect();
        }
    }
    if char_len(&w) < 4 || is_stopword(&w, None) {
        return Vec::new();
    }
    let langs: Vec<&str> = if has_cyrillic(&w) {
        vec!["ru"]
    } else if has_arabic(&w) {
        vec!["ar"]
    } else {
        let mut v: Vec<&str> = Vec::new();
        for l in [lang.filter(|l| !l.is_empty()).unwrap_or("fr"), "fr", "en"].into_iter().chain(LANG_ORDER) {
            if !v.contains(&l) {
                v.push(l);
            }
        }
        v
    };
    let mut found: BTreeSet<usize> = BTreeSet::new();
    for lg in langs {
        if !found.is_empty() {
            break;
        }
        let s = stem(&w, lg);
        let sl = char_len(&s);
        if sl < 4 {
            continue;
        }
        let lg_static = LANG_ORDER.iter().copied().find(|x| *x == lg).unwrap_or("fr");
        if let Some(cs) = idx.stems.get(&(lg_static, s.clone())) {
            found.extend(cs.iter().copied());
        }
        if found.is_empty() {
            // racine plus courte que celle du glossaire (« démarr » / « démarrag »)
            for ((l2, s2), cs) in idx.stems.iter() {
                if *l2 == lg {
                    let s2l = char_len(s2);
                    if s2l > sl && s2.starts_with(s.as_str()) && (sl as f64) / (s2l as f64) >= 0.7 {
                        found.extend(cs.iter().copied());
                    }
                }
            }
        }
    }
    found.into_iter().collect()
}

#[inline]
fn is_wc(c: char) -> bool {
    c.is_alphanumeric()
}

/// Cherche `rx` à partir de `from` avec des bornes de mot de part et d'autre.
pub fn find_bounded(rx: &Regex, hay: &str, mut from: usize) -> Option<(usize, usize)> {
    while from <= hay.len() {
        let m = rx.find_at(hay, from)?;
        let before_ok = hay[..m.start()].chars().next_back().is_none_or(|c| !is_wc(c));
        let after_ok = hay[m.end()..].chars().next().is_none_or(|c| !is_wc(c));
        if before_ok && after_ok && m.end() > m.start() {
            return Some((m.start(), m.end()));
        }
        // avancer d'un caractère
        let step = hay[m.start()..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        from = m.start() + step;
    }
    None
}

/// Expressions multi-mots du glossaire présentes dans la requête : [(début, fin, concept)]
/// (positions en octets dans `folded_query`).
pub fn find_phrases(folded_query: &str) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    let mut taken = vec![false; folded_query.len()];
    for (rx, ci) in INDEX.phrase_rx.iter() {
        let mut from = 0;
        while let Some((s, e)) = find_bounded(rx, folded_query, from) {
            from = e;
            if taken[s..e].iter().any(|t| *t) {
                continue;
            }
            for t in taken[s..e].iter_mut() {
                *t = true;
            }
            out.push((s, e, *ci));
        }
    }
    out
}

/// Liste de (terme, langue) d'un concept.
pub fn concept_terms(ci: usize) -> Vec<(String, &'static str)> {
    CONCEPTS[ci].iter().flat_map(|(lang, vals)| vals.iter().map(move |v| (v.clone(), *lang))).collect()
}

pub fn concept_label(ci: usize) -> String {
    let c = &CONCEPTS[ci];
    let get = |l: &str| c.iter().find(|(lg, _)| *lg == l).map(|(_, v)| v);
    get("fr").or_else(|| get("en")).or_else(|| c.first().map(|(_, v)| v)).and_then(|v| v.first()).cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textnorm::fold;

    #[test]
    fn glossary_lookup() {
        assert_eq!(CONCEPTS.len(), 185);
        let d = lookup_word("demarreur", Some("fr"));
        assert!(!d.is_empty());
        assert!(concept_terms(d[0]).iter().any(|(t, l)| t == "starter motor" && *l == "en"));
        assert_eq!(concept_label(d[0]), "démarreur");
        // racine
        assert!(!lookup_word("demarreurs", Some("fr")).is_empty());
        assert!(lookup_word("les", Some("fr")).is_empty());
        let q = fold("mon moteur ne démarre pas depuis hier");
        let ph = find_phrases(&q);
        assert!(!ph.is_empty());
        assert_eq!(&q[ph[0].0..ph[0].1], "ne demarre pas");
    }
}
