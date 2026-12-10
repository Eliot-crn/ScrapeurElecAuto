//! Préparation des messages avant indexation : langue, date, véhicule, informations clés.

use chrono::NaiveDateTime;

use crate::dates::{iso, parse_date};
use crate::db::{PostIn, Row, RowExt};
use crate::extract::{find_tags, find_vehicle, Vehicle};
use crate::langdetect::detect;
use crate::textnorm::{char_len, take_chars};

/// Véhicule d'un sujet : titre + début du premier message, rubrique comme contexte.
pub fn thread_vehicle(title: &str, first_text: &str, forum_name: &str) -> Option<Vehicle> {
    find_vehicle(&format!("{}\n{}", title, take_chars(first_text, 3000)), forum_name)
}

/// Véhicule déjà enregistré pour un sujet (colonnes vehicle_* de la table threads).
pub fn stored_vehicle(thread: &Row) -> Option<Vehicle> {
    let label = thread.opt_str("vehicle_label")?;
    Some(Vehicle {
        make: thread.str_of("vehicle_make").to_string(),
        model: thread.opt_str("vehicle_model").map(str::to_string),
        engine: None,
        year: thread.opt_str("vehicle_year").map(str::to_string),
        label: label.to_string(),
    })
}

/// Message brut issu d'une page ou d'une API.
#[derive(Debug, Clone, Default)]
pub struct PostSrc {
    pub content: String,
    pub author: Option<String>,
    pub date_raw: Option<String>,
    pub date: Option<NaiveDateTime>,
    pub ext_id: Option<String>,
    pub url: Option<String>,
    pub position: Option<i64>,
    pub is_title: bool,
}

/// `str.strip()` de Python (espaces Unicode + séparateurs \x1c-\x1f).
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

pub fn prepare_post(src: PostSrc, title: &str, site_lang: Option<&str>, tvehicle: Option<&Vehicle>) -> PostIn {
    let content = src.content;
    let default_lang = site_lang.filter(|l| !l.is_empty() && *l != "auto");
    let lang = if char_len(&content) >= 20 {
        detect(&content, default_lang)
    } else {
        detect(&format!("{title} {content}"), default_lang)
    };
    let posted_at = match (src.date, src.date_raw.as_deref().filter(|r| !r.is_empty())) {
        (Some(d), _) => Some(iso(&d)),
        (None, Some(raw)) => parse_date(raw, lang.as_deref().or(default_lang), None).map(|d| iso(&d)),
        _ => None,
    };
    let mut vehicle = if !content.is_empty() && !src.is_title { find_vehicle(&content, title) } else { None };
    if let Some(tv) = tvehicle {
        let weak = vehicle.as_ref().is_none_or(|v| v.model.as_deref().is_none_or(str::is_empty));
        if weak && vehicle.as_ref().is_none_or(|v| v.make == tv.make) {
            vehicle = Some(tv.clone());
        }
    }
    let tags = if src.is_title { find_tags(&format!("{title}\n{content}")) } else { find_tags(&content) };
    let author = src.author.as_deref().map(|a| take_chars(py_strip(a), 120).to_string()).filter(|a| !a.is_empty());
    let date_raw = src.date_raw.as_deref().map(|d| take_chars(d, 120).to_string()).filter(|d| !d.is_empty());
    PostIn {
        ext_id: src.ext_id,
        url: src.url,
        position: src.position,
        author,
        posted_at,
        date_raw,
        content,
        lang,
        vehicle,
        tags,
        is_title: src.is_title,
        hash: None,
    }
}

/// Langue la plus fréquente (à égalité : la première rencontrée).
pub fn most_common(items: &[String]) -> Option<String> {
    let mut best: Option<(&String, usize)> = None;
    for x in items {
        let n = items.iter().filter(|y| *y == x).count();
        if best.is_none_or(|(_, bn)| n > bn) {
            best = Some((x, n));
        }
    }
    best.map(|(x, _)| x.clone())
}
