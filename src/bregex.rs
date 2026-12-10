//! Alternatives d'expressions bornées par des limites de mot, rapides :
//! équivalent de `(?<!\w)(alt1|alt2|…)(?!\w)` (priorité à la première alternative qui convient),
//! sans moteur à retour arrière (le moteur `regex` ne gère pas les assertions arrière/avant).

use std::sync::OnceLock;

use regex::Regex;

/// Caractère de mot au sens de Python `\w` (lettre, chiffre, souligné).
#[inline]
pub fn is_py_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Lettre ou chiffre (Python `[^\W_]`).
#[inline]
pub fn is_alnum(c: char) -> bool {
    c.is_alphanumeric()
}

pub struct BRegex {
    all: Option<Regex>,
    alts: Vec<String>,
    first: Vec<Option<char>>,
    anchored: Vec<OnceLock<Option<Regex>>>,
    word: fn(char) -> bool,
}

static SEP: OnceLock<Regex> = OnceLock::new();

/// « c4 picasso » -> motif tolérant espaces/tirets entre les mots.
pub fn flex(name: &str) -> String {
    SEP.get_or_init(|| Regex::new(r"[\s\-]+").unwrap())
        .split(name.trim())
        .filter(|p| !p.is_empty())
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join(r"[\s\-]?")
}

impl BRegex {
    /// `alts` : motifs sans bornes, dans l'ordre de priorité ; `first` : premier caractère littéral
    /// de chaque motif (None si inconnu) ; `word` : définition d'un caractère de mot.
    pub fn new(alts: Vec<String>, first: Vec<Option<char>>, word: fn(char) -> bool) -> Self {
        let all = if alts.is_empty() {
            None
        } else {
            regex::RegexBuilder::new(&format!("(?:{})", alts.join("|")))
                .size_limit(128 << 20)
                .dfa_size_limit(64 << 20)
                .build()
                .ok()
        };
        let anchored = (0..alts.len()).map(|_| OnceLock::new()).collect();
        BRegex { all, alts, first, anchored, word }
    }

    /// Noms (marques, modèles…) : espaces/tirets souples, bornes `\w` de Python.
    pub fn names(names: &[String]) -> Self {
        let mut alts = Vec::new();
        let mut first = Vec::new();
        for n in names {
            let p = flex(n);
            if p.is_empty() {
                continue;
            }
            alts.push(p);
            first.push(n.trim().chars().next());
        }
        Self::new(alts, first, is_py_word)
    }

    /// Motif unique borné par `[^\W_]` (lettres/chiffres).
    pub fn single(pattern: String) -> Self {
        Self::new(vec![pattern], vec![None], is_alnum)
    }

    fn before_ok(&self, hay: &str, p: usize) -> bool {
        hay[..p].chars().next_back().is_none_or(|c| !(self.word)(c))
    }

    fn after_ok(&self, hay: &str, e: usize) -> bool {
        hay[e..].chars().next().is_none_or(|c| !(self.word)(c))
    }

    /// Première correspondance à partir de `pos` (octets).
    pub fn find_at(&self, hay: &str, mut pos: usize) -> Option<(usize, usize)> {
        let all = self.all.as_ref()?;
        while pos <= hay.len() {
            let m = all.find_at(hay, pos)?;
            let p = m.start();
            let next = p + hay[p..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            if !self.before_ok(hay, p) {
                pos = next;
                continue;
            }
            if m.end() > p && self.after_ok(hay, m.end()) {
                return Some((p, m.end()));
            }
            // retour arrière : une autre alternative peut convenir à la même position
            let c0 = hay[p..].chars().next();
            for (k, alt) in self.alts.iter().enumerate() {
                if self.first[k].is_some() && self.first[k] != c0 {
                    continue;
                }
                let rx = self.anchored[k].get_or_init(|| Regex::new(&format!("^(?:{alt})")).ok());
                if let Some(rx) = rx {
                    if let Some(mm) = rx.find(&hay[p..]) {
                        let e = p + mm.end();
                        if e > p && self.after_ok(hay, e) {
                            return Some((p, e));
                        }
                    }
                }
            }
            pos = next;
        }
        None
    }

    pub fn find(&self, hay: &str) -> Option<(usize, usize)> {
        self.find_at(hay, 0)
    }

    pub fn is_match(&self, hay: &str) -> bool {
        match &self.all {
            Some(a) if a.is_match(hay) => self.find_at(hay, 0).is_some(),
            _ => false,
        }
    }

    /// Correspondances (début, fin) en octets, sans chevauchement.
    pub fn find_iter(&self, hay: &str) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut pos = 0;
        while let Some((s, e)) = self.find_at(hay, pos) {
            out.push((s, e));
            pos = if e > s { e } else { e + 1 };
            if pos > hay.len() {
                break;
            }
        }
        out
    }

    /// Remplace la première correspondance.
    pub fn replace_first(&self, hay: &str, rep: &str) -> String {
        match self.find(hay) {
            Some((s, e)) => format!("{}{}{}", &hay[..s], rep, &hay[e..]),
            None => hay.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_alt_backtracks() {
        let ba = BRegex::names(&["c4 picasso".to_string(), "c4".to_string()]);
        let t = "ma c4 picassox et c4-picasso puis c4";
        let r: Vec<&str> = ba.find_iter(t).into_iter().map(|(s, e)| &t[s..e]).collect();
        assert_eq!(r, vec!["c4", "c4-picasso", "c4"]);
        let p = BRegex::single(format!("{}[^\\W_]*", regex::escape("demarr")));
        assert_eq!(p.find_iter("le demarreur, demarrage x_demarr"), vec![(3, 12), (14, 23), (26, 32)]);
    }
}
