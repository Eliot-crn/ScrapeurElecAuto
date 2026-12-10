//! Normalisation de texte : casse, accents, arabe, ligatures ; mots vides multilingues.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex as FRegex;
use regex::Regex;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::UnicodeNormalization;

fn special(c: char) -> Option<&'static str> {
    Some(match c {
        'œ' | 'Œ' => "oe",
        'æ' | 'Æ' => "ae",
        'ß' => "ss",
        'ø' | 'Ø' => "o",
        'ł' | 'Ł' => "l",
        'đ' | 'Đ' => "d",
        'ı' => "i",
        '\u{2019}' | '\u{2018}' | '\u{00B4}' | '`' => "'",
        'ё' | 'Ё' => "е",
        '\u{00A0}' => " ",
        _ => return None,
    })
}

#[inline]
fn is_ar_diacritic(c: char) -> bool {
    matches!(c, '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06ED}' | '\u{0640}')
}

#[inline]
fn ar_map(c: char) -> char {
    match c {
        '\u{0623}' | '\u{0625}' | '\u{0622}' | '\u{0671}' => '\u{0627}',
        '\u{0629}' => '\u{0647}',
        '\u{0649}' | '\u{0626}' | '\u{06CC}' => '\u{064A}',
        '\u{0624}' => '\u{0648}',
        '\u{06A9}' => '\u{0643}',
        _ => c,
    }
}

#[inline]
fn push_folded_basic(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for d in std::iter::once(c).nfkd() {
        if canonical_combining_class(d) != 0 {
            continue;
        }
        for l in d.to_lowercase() {
            match l {
                'ß' => out.push_str("ss"),
                'ς' => out.push('σ'),
                _ if is_ar_diacritic(l) => {}
                _ => out.push(ar_map(l)),
            }
        }
    }
}

/// Ajoute à `out` la forme normalisée d'un caractère.
#[inline]
pub fn push_folded(c: char, out: &mut String) {
    match special(c) {
        Some(s) => {
            for ch in s.chars() {
                push_folded_basic(ch, out);
            }
        }
        None => push_folded_basic(c, out),
    }
}

/// Minuscules + suppression des accents/diacritiques (latin, arabe, cyrillique).
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_folded(c, &mut out);
    }
    out
}

/// Texte normalisé + correspondance vers le texte d'origine (pour surligner).
pub struct FoldMap {
    pub folded: String,
    /// Pour chaque octet de `folded` : (début, fin) en octets du caractère d'origine.
    pub map: Vec<(u32, u32)>,
}

impl FoldMap {
    /// Position d'origine (octets) correspondant au début de l'octet `pos` du texte normalisé.
    pub fn orig_start(&self, pos: usize) -> usize {
        if pos < self.map.len() {
            self.map[pos].0 as usize
        } else {
            self.map.last().map(|m| m.1 as usize).unwrap_or(0)
        }
    }
    /// Fin d'origine (octets) du caractère qui contient l'octet `pos - 1` du texte normalisé.
    pub fn orig_end(&self, end: usize) -> usize {
        if end == 0 {
            return 0;
        }
        let i = (end - 1).min(self.map.len().saturating_sub(1));
        self.map.get(i).map(|m| m.1 as usize).unwrap_or(0)
    }
}

pub fn fold_with_map(text: &str) -> FoldMap {
    let mut folded = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len());
    let mut tmp = String::new();
    for (i, c) in text.char_indices() {
        tmp.clear();
        push_folded(c, &mut tmp);
        let e = i + c.len_utf8();
        for _ in 0..tmp.len() {
            map.push((i as u32, e as u32));
        }
        folded.push_str(&tmp);
    }
    FoldMap { folded, map }
}

pub static WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]+").unwrap());

/// Mots normalisés (lettres/chiffres).
#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
pub fn words(text: &str) -> Vec<String> {
    let f = fold(text);
    WORD_RE.find_iter(&f).map(|m| m.as_str().to_string()).collect()
}

/// Mots d'un texte déjà normalisé.
pub fn split_words(folded: &str) -> Vec<&str> {
    WORD_RE.find_iter(folded).map(|m| m.as_str()).collect()
}

// Texte UTF-8 décodé par erreur en Windows-1252 par le site lui-même (« oubliÃ© » -> « oublié »)
static MOJIBAKE: LazyLock<Regex> = LazyLock::new(|| {
    let mut cont = String::new();
    for b in 0x80u8..0xC0 {
        if matches!(b, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D) {
            continue;
        }
        let bytes = [b];
        let (s, _, _) = encoding_rs::WINDOWS_1252.decode(&bytes);
        cont.push_str(&regex::escape(&s));
    }
    Regex::new(&format!("(?:[ÂÃÄÅ][{cont}])|(?:â€[{cont}])|â‚¬")).unwrap()
});

pub fn fix_mojibake(text: &str) -> String {
    if text.is_empty()
        || !(text.contains('Ã')
            || text.contains('Â')
            || text.contains("â€")
            || text.contains('Å')
            || text.contains('Ä')
            || text.contains("â‚"))
    {
        return text.to_string();
    }
    MOJIBAKE
        .replace_all(text, |caps: &regex::Captures| {
            let m = caps.get(0).unwrap().as_str();
            let (bytes, _, bad) = encoding_rs::WINDOWS_1252.encode(m);
            if bad {
                return m.to_string();
            }
            match std::str::from_utf8(&bytes) {
                Ok(s) => s.to_string(),
                Err(_) => m.to_string(),
            }
        })
        .into_owned()
}

static SPACES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\r\x0C\x0B\u{00A0}]+").unwrap());
static BLANK_LINES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n\s*\n+").unwrap());

pub fn clean_spaces(text: &str) -> String {
    let t = fix_mojibake(text);
    let t = SPACES_RE.replace_all(&t, " ");
    let t = BLANK_LINES_RE.replace_all(&t, "\n\n");
    t.trim().to_string()
}

#[derive(serde::Deserialize)]
struct LangData {
    stopwords: HashMap<String, String>,
}

pub static LANG_JSON: &str = include_str!("../assets/data/lang.json");

pub static STOPWORDS: LazyLock<HashMap<String, HashSet<String>>> = LazyLock::new(|| {
    let d: LangData = serde_json::from_str(LANG_JSON).expect("lang.json");
    d.stopwords
        .into_iter()
        .map(|(k, v)| (k, fold(&v).split_whitespace().map(str::to_string).collect()))
        .collect()
});

pub static ALL_STOPWORDS: LazyLock<HashSet<String>> =
    LazyLock::new(|| STOPWORDS.values().flat_map(|s| s.iter().cloned()).collect());

pub fn is_stopword(word: &str, lang: Option<&str>) -> bool {
    let w = fold(word);
    if let Some(l) = lang {
        if let Some(sw) = STOPWORDS.get(l) {
            return sw.contains(&w);
        }
    }
    ALL_STOPWORDS.contains(&w)
}

/// Mot déjà normalisé : mot vide ?
#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
pub fn is_stopword_folded(w: &str) -> bool {
    ALL_STOPWORDS.contains(w)
}

// Article défini et prépositions collées en arabe : « البطارية », « بالكمبيوتر », « للسيارة »
static AR_ARTICLE: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(r"(?<![^\W_])(?:[\x{0648}\x{0641}\x{0628}\x{0643}]?\x{0627}\x{0644}|\x{0644}\x{0644})(?=[\x{0621}-\x{064A}]{3,})")
        .unwrap()
});

/// Forme indexée d'un texte : fold() + suppression de l'article arabe collé.
pub fn index_text(text: &str) -> String {
    let f = fold(text);
    let arabic = f.chars().take(2000).any(|c| ('\u{0600}'..='\u{06FF}').contains(&c)) || f.contains("\u{0627}\u{0644}");
    if arabic {
        match AR_ARTICLE.replace_all(&f, "") {
            std::borrow::Cow::Owned(s) => s,
            std::borrow::Cow::Borrowed(_) => f,
        }
    } else {
        f
    }
}

/// Nombre de caractères (et non d'octets).
#[inline]
pub fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Les `n` premiers caractères de `s`.
pub fn take_chars(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Indice d'octet du `n`-ième caractère (ou longueur si au-delà).
pub fn byte_at_char(s: &str, n: usize) -> usize {
    match s.char_indices().nth(n) {
        Some((i, _)) => i,
        None => s.len(),
    }
}

/// Conversion octets -> rang de caractère pour un texte donné.
pub struct CharIndex {
    starts: Vec<usize>,
    len: usize,
}

impl CharIndex {
    pub fn new(s: &str) -> Self {
        CharIndex { starts: s.char_indices().map(|(i, _)| i).collect(), len: s.len() }
    }
    /// Rang du caractère qui commence à (ou contient) l'octet `b`.
    pub fn char_of(&self, b: usize) -> usize {
        if b >= self.len {
            return self.starts.len();
        }
        match self.starts.binary_search(&b) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }
    /// Octet de début du caractère de rang `c`.
    pub fn byte_of(&self, c: usize) -> usize {
        self.starts.get(c).copied().unwrap_or(self.len)
    }
    pub fn chars(&self) -> usize {
        self.starts.len()
    }
}

/// Coupe une chaîne à au plus `max` caractères en ajoutant « … ».
#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
pub fn ellipsize(s: &str, max: usize) -> String {
    if char_len(s) <= max {
        s.to_string()
    } else {
        format!("{}…", take_chars(s, max.saturating_sub(1)).trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_basic() {
        assert_eq!(fold("Démarreur ÉLECTRIQUE"), "demarreur electrique");
        assert_eq!(fold("Œuvre Straße"), "oeuvre strasse");
        assert_eq!(fold("ΣΟΦΟΣ"), "σοφοσ");
        assert_eq!(fold("Ёлка"), "елка");
        assert_eq!(fold("ﬁ"), "fi");
        assert_eq!(fold("İstanbul"), "istanbul");
        assert_eq!(fold("أَحْمَد"), "احمد");
        assert_eq!(fold("سيارةٌ"), "سياره");
        assert_eq!(fold("l’huile"), "l'huile");
        assert_eq!(fold("a\u{00A0}b"), "a b");
    }

    #[test]
    fn fold_map_positions() {
        let fm = fold_with_map("Éa");
        assert_eq!(fm.folded, "ea");
        assert_eq!(fm.orig_start(0), 0);
        assert_eq!(fm.orig_start(1), 2);
        assert_eq!(fm.orig_end(1), 2);
        assert_eq!(fm.orig_end(2), 3);
    }

    #[test]
    fn mojibake() {
        assert_eq!(fix_mojibake("oubliÃ© le cÃ¢ble"), "oublié le câble");
        assert_eq!(fix_mojibake("prix 10 â‚¬"), "prix 10 €");
        assert_eq!(fix_mojibake("Ã la"), "Ã la");
        assert_eq!(clean_spaces("  a \t b\n\n\n\nc  "), "a b\n\nc");
    }

    #[test]
    fn stopwords_and_index() {
        assert!(is_stopword("Les", Some("fr")));
        assert!(is_stopword("the", None));
        assert!(!is_stopword("démarreur", None));
        assert_eq!(index_text("البطارية"), "بطاريه");
        assert_eq!(index_text("بالكمبيوتر"), "كمبيوتر");
        assert_eq!(words("Le démarreur, c'est HS!"), vec!["le", "demarreur", "c", "est", "hs"]);
    }
}
