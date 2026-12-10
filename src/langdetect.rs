//! Détection de langue légère (scripts Unicode + mots vides), sans dépendance externe.

use std::sync::LazyLock;

use regex::Regex;

use crate::textnorm::{fold, split_words, STOPWORDS};

fn script_of(c: char) -> Option<usize> {
    let cp = c as u32;
    Some(match cp {
        0x0600..=0x06FF | 0x0750..=0x077F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => 0, // ar
        0x0400..=0x04FF => 1,                                                     // ru
        0x0370..=0x03FF => 2,                                                     // el
        0x0590..=0x05FF => 3,                                                     // he
        0x4E00..=0x9FFF => 4,                                                     // zh
        0x3040..=0x30FF => 5,                                                     // ja
        0xAC00..=0xD7AF => 6,                                                     // ko
        0x0E00..=0x0E7F => 7,                                                     // th
        0x0900..=0x097F => 8,                                                     // hi
        _ => return None,
    })
}

const SCRIPT_CODES: [&str; 9] = ["ar", "ru", "el", "he", "zh", "ja", "ko", "th", "hi"];
const LATIN_LANGS: [&str; 12] = ["fr", "en", "es", "it", "pt", "de", "nl", "pl", "tr", "ro", "hu", "cs"];

fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic() || ('\u{00C0}'..='\u{024F}').contains(&c)
}

static HINTS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    let raw: [(&str, &str); 11] = [
        ("fr", r"(?i)[àâçèéêëîïôûùœ]|\b(?:est|les|des|une|pas|avec|pour|sur|j'ai|c'est|qu'il)\b"),
        ("es", r"(?i)[ñ¿¡]|\b(?:el|los|las|una|pero|tengo|está)\b"),
        ("pt", r"(?i)[ãõ]|\b(?:não|você|está|uma|com)\b"),
        ("de", r"(?i)[äöüß]|\b(?:und|nicht|ist|ich|das|der|die)\b"),
        ("it", r"(?i)\b(?:il|che|non|della|sono|questo)\b"),
        ("pl", r"(?i)[ąćęłńśźż]"),
        // sans (?i) : « İ » et « ı » correspondraient aussi à « i » et « I »
        ("tr", r"[ğışĞŞİ]"),
        ("ro", r"(?i)[ăâîșțşţ]"),
        ("hu", r"(?i)[őű]"),
        ("cs", r"(?i)[ěřůčšž]"),
        ("en", r"(?i)\b(?:the|and|with|this|have|is|it's|i'm|don't)\b"),
    ];
    raw.into_iter().map(|(l, r)| (l, Regex::new(r).unwrap())).collect()
});

/// Renvoie un code langue ISO 639-1 ('fr', 'en', 'ar'…) ou `default` si incertain.
pub fn detect(text: &str, default: Option<&str>) -> Option<String> {
    let dflt = || default.map(str::to_string);
    if text.is_empty() {
        return dflt();
    }
    let end = crate::textnorm::byte_at_char(text, 4000);
    let sample = &text[..end];
    let mut letters = 0usize;
    let mut counts = [0usize; 9];
    let mut uk = false;
    let mut fa = 0usize;
    for c in sample.chars() {
        if is_latin(c) {
            letters += 1;
        }
        if let Some(i) = script_of(c) {
            counts[i] += 1;
        }
        if matches!(c, 'ї' | 'є' | 'і' | 'ґ' | 'Ї' | 'Є' | 'І' | 'Ґ') {
            uk = true;
        }
        if matches!(c, '\u{067E}' | '\u{0686}' | '\u{0698}' | '\u{06AF}') {
            fa += 1;
        }
    }
    let mut best: Option<usize> = None;
    let mut best_count = 0usize;
    for (i, &n) in counts.iter().enumerate() {
        if n > best_count {
            best = Some(i);
            best_count = n;
        }
    }
    if let Some(b) = best {
        let threshold = (3f64).max(letters as f64 * 0.6);
        if best_count as f64 >= threshold {
            let code = SCRIPT_CODES[b];
            if code == "ru" && uk {
                return Some("uk".into());
            }
            if code == "ar" && fa > 3 {
                return Some("fa".into());
            }
            return Some(code.into());
        }
    }
    let folded = fold(sample);
    let toks = split_words(&folded);
    if toks.is_empty() {
        return dflt();
    }
    let mut scores: Vec<(&str, f64)> = Vec::with_capacity(LATIN_LANGS.len());
    for lang in LATIN_LANGS {
        let mut s = match STOPWORDS.get(lang) {
            Some(sw) => toks.iter().filter(|t| sw.contains(**t)).count() as f64,
            None => 0.0,
        };
        if let Some((_, rx)) = HINTS.iter().find(|(l, _)| *l == lang) {
            s += 0.5 * (rx.find_iter(sample).count().min(10) as f64);
        }
        scores.push((lang, s));
    }
    scores.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let (top, second) = (scores[0], scores[1]);
    if top.1 < 1.5 || (top.1 - second.1) < 0.75 {
        return match default {
            Some(d) => Some(d.to_string()),
            None => {
                if top.1 >= 1.5 {
                    Some(top.0.to_string())
                } else {
                    None
                }
            }
        };
    }
    Some(top.0.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_languages() {
        let cases = [
            ("Bonjour, ma voiture ne démarre pas depuis hier, le démarreur tourne mais rien", "fr"),
            ("Ciao a tutti, la mia auto non parte e il motorino di avviamento non gira", "it"),
            ("Hi, my car won't start and the starter motor is making a clicking noise", "en"),
            ("Hallo, mein Auto springt nicht an und der Anlasser dreht nicht", "de"),
            ("Hola, mi coche no arranca y el motor de arranque no gira", "es"),
            ("Привет, машина не заводится, стартер не крутит", "ru"),
            ("السلام عليكم السيارة لا تشتغل والمارش لا يدور", "ar"),
            ("Merhaba arabam çalışmıyor marş basmıyor yardım", "tr"),
        ];
        for (t, l) in cases {
            assert_eq!(detect(t, None).as_deref(), Some(l), "{t}");
        }
        assert_eq!(detect("", Some("fr")).as_deref(), Some("fr"));
        assert_eq!(detect("12345", Some("fr")).as_deref(), Some("fr"));
    }
}
