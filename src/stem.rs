//! Racinisation (stemming) multilingue Snowball, avec repli simple pour les autres langues.

use std::collections::HashMap;
use std::sync::LazyLock;

use rust_stemmers::{Algorithm, Stemmer};

static STEMMERS: LazyLock<HashMap<&'static str, Stemmer>> = LazyLock::new(|| {
    use Algorithm::*;
    let table: [(&str, Algorithm); 18] = [
        ("fr", French),
        ("en", English),
        ("es", Spanish),
        ("it", Italian),
        ("pt", Portuguese),
        ("de", German),
        ("nl", Dutch),
        ("ru", Russian),
        ("ar", Arabic),
        ("tr", Turkish),
        ("ro", Romanian),
        ("hu", Hungarian),
        ("el", Greek),
        ("sv", Swedish),
        ("da", Danish),
        ("no", Norwegian),
        ("fi", Finnish),
        ("uk", Russian),
    ];
    table.into_iter().map(|(l, a)| (l, Stemmer::create(a))).collect()
});

static FALLBACK_SUFFIXES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut v: Vec<&str> = "s es x aux eaux ment ements ement ation ations ions ion age ages eur eurs euse euses er ers ée ées é és \
         ing ings ed ers ly ies ción ciones mente zione zioni ção ções ung ungen en e a o i"
        .split_whitespace()
        .collect();
    // tri stable par longueur (en caractères) décroissante, comme sorted(key=len, reverse=True)
    v.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
    v
});

fn is_letters(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_alphabetic() && !c.is_numeric())
}

/// Racine d'un mot déjà normalisé (minuscules, sans accents).
pub fn stem(word: &str, lang: &str) -> String {
    if !is_letters(word) {
        return word.to_string();
    }
    if let Some(st) = STEMMERS.get(lang) {
        return st.stem(word).into_owned();
    }
    let n = word.chars().count();
    for suf in FALLBACK_SUFFIXES.iter() {
        let sl = suf.chars().count();
        if word.ends_with(suf) && n >= sl + 4 {
            return word[..word.len() - suf.len()].to_string();
        }
    }
    word.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems() {
        assert_eq!(stem("demarreur", "fr"), "demarreur");
        assert_eq!(stem("batteries", "en"), "batteri");
        assert_eq!(stem("injecteurs", "fr"), "injecteur");
        assert_eq!(stem("p0300", "fr"), "p0300");
        assert_eq!(stem("vozidla", "cs"), "vozidl");
    }
}
