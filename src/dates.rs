//! Analyse de dates de forums en plusieurs langues (absolues, relatives, horodatages).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use fancy_regex::Regex as FRegex;
use regex::Regex;

use crate::textnorm::fold;

const EN_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(serde::Deserialize)]
struct LangData {
    months_raw: HashMap<String, String>,
    weekdays_raw: String,
}

static LANG: LazyLock<LangData> =
    LazyLock::new(|| serde_json::from_str(crate::textnorm::LANG_JSON).expect("lang.json"));

pub static MONTHS: LazyLock<HashMap<String, u32>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    for num in 1..=12u32 {
        if let Some(names) = LANG.months_raw.get(&num.to_string()) {
            for n in fold(names).split_whitespace() {
                m.entry(n.to_string()).or_insert(num);
            }
        }
    }
    for (n, num) in [("фев", 2), ("мар", 3), ("апр", 4), ("июн", 6), ("июл", 7), ("авг", 8), ("сен", 9), ("окт", 10)] {
        m.entry(fold(n)).or_insert(num);
    }
    m
});

static WEEKDAYS: LazyLock<HashSet<String>> =
    LazyLock::new(|| fold(&LANG.weekdays_raw).split_whitespace().map(str::to_string).collect());

// noms de mois arabes en deux mots (Levant / Irak)
const AR_MULTI: [(&str, u32); 4] = [
    ("\u{0643}\u{0627}\u{0646}\u{0648}\u{0646} \u{0627}\u{0644}\u{062B}\u{0627}\u{0646}\u{064A}", 1),
    ("\u{062A}\u{0634}\u{0631}\u{064A}\u{0646} \u{0627}\u{0644}\u{0627}\u{0648}\u{0644}", 10),
    ("\u{062A}\u{0634}\u{0631}\u{064A}\u{0646} \u{0627}\u{0644}\u{062B}\u{0627}\u{0646}\u{064A}", 11),
    ("\u{0643}\u{0627}\u{0646}\u{0648}\u{0646} \u{0627}\u{0644}\u{0627}\u{0648}\u{0644}", 12),
];

static POST_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#\s?\d+").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:posted|posts?|written|on|at|le|a|el|il|em|um|op|om|publie|poste|envoye|ecrit|message|reponse|reply|replied|date|du|de|del|den|vom|von|alle|ore|в)\b",
    )
    .unwrap()
});
static TODAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\btoday\b|aujourd'?hui|\bhoy\b|\boggi\b|\bhoje\b|\bheute\b|\bvandaag\b|сегодня|\bbugun\b|\bdzisiaj\b|\bdzis\b|\bastazi\b|\bdnes\b|اليوم)").unwrap()
});
static YESTERDAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\byesterday\b|\bhier\b|\bayer\b|\bieri\b|\bontem\b|\bgestern\b|\bgisteren\b|вчера|\bwczoraj\b|\btegnap\b|\bvcera\b|امس)").unwrap()
});
static BEFORE_YESTERDAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:avant-?hier|day before yesterday|позавчера|anteayer|vorgestern|l'altro ieri|anteontem|przedwczoraj|اول امس)").unwrap()
});
static TIME: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(r"(?<![0-9.:])([0-9]{1,2})\s?(?::|h)\s?([0-9]{2})(?::([0-9]{2}))?(?![0-9.])\s*(am|pm|a\.m\.|p\.m\.|ص|م)?").unwrap()
});
static ISO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([0-9]{4})-([0-9]{2})-([0-9]{2})(?:[t ]([0-9]{2}):([0-9]{2})(?::([0-9]{2})(?:\.[0-9]+)?)?(z|[+-][0-9]{2}:?[0-9]{2})?)?").unwrap()
});
static TIMESTAMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[0-9]{10}(?:\.[0-9]+)?|[0-9]{13})$").unwrap());

const UNITS: [(&str, &str); 7] = [
    ("seconds", r"sec|second|seconde|segundo|secondo|sekunde|секунд|saniye|sekund|ثانيه|ثواني"),
    ("minutes", r"min|minute|minuto|minuta|минут|dakika|دقيقه|دقائق"),
    ("hours", r"h|hr|hour|heure|hora|ora|ore|stunde|час|saat|godzin|ساعه|ساعات"),
    ("days", r"j|d|day|jour|dia|giorn|tag|дн|день|дня|gun|dni|dzien|يوم|ايام"),
    ("weeks", r"w|wk|week|semaine|sem|semana|settiman|woche|недел|hafta|tydzien|tygodni|اسبوع|اسابيع"),
    ("months", r"mo|month|mois|mes|mese|mesi|monat|месяц|ay|miesiac|miesiecy|شهر|اشهر|شهور"),
    ("years", r"y|yr|year|an|annee|ano|anno|anni|jahr|год|лет|yil|rok|lat|سنه|سنوات"),
];

/// « a », « une », « einem »… valent 1 (comme tout mot inconnu).
fn numword(_w: &str) -> i64 {
    1
}

static AGO: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let unit_rx = UNITS
        .iter()
        .map(|(name, rx)| format!(r"(?P<{name}>(?:{rx})\w*)"))
        .collect::<Vec<_>>()
        .join("|");
    let pats = [
        format!(r"(?P<n>[0-9]+|an?|one)\s*(?:{unit_rx})\s+ago\b"),
        format!(r"il y a\s+(?P<n>[0-9]+|une?)\s*(?:{unit_rx})"),
        format!(r"\bhace\s+(?P<n>[0-9]+|una?)\s*(?:{unit_rx})"),
        format!(r"\bha\s+(?P<n>[0-9]+|uma?)\s*(?:{unit_rx})"),
        format!(r"(?P<n>[0-9]+|una?)\s*(?:{unit_rx})\s+fa\b"),
        format!(r"\bvor\s+(?P<n>[0-9]+|einem|einer)\s*(?:{unit_rx})"),
        format!(r"(?P<n>[0-9]+)\s*(?:{unit_rx})\s+(?:назад|once|temu)"),
        format!(r"منذ\s+(?P<n>[0-9]+)?\s*(?:{unit_rx})"),
    ];
    pats.iter().map(|p| Regex::new(p).unwrap()).collect()
});

static PUNCT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[«»|•,;()\[\]]").unwrap());
static WS_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static H_TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9])\s*h\s*([0-9]{2})").unwrap());
static ORDINAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([0-9])(?:er|e|st|nd|rd|th)\b").unwrap());
static FULL_NUMERIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[0-9]{1,2}[/.\-][0-9]{1,2}[/.\-][0-9]{2,4}|[0-9]{4}[/.\-][0-9]{1,2}[/.\-][0-9]{1,2}").unwrap()
});
// heure dans une date absolue (après pré-traitement)
static ABS_TIME: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(r"(?<![0-9.:])([0-9]{1,2}):([0-9]{2})(?::([0-9]{2})(?:[.,][0-9]+)?)?(?![0-9])\s*(am|pm|a\.m\.|p\.m\.|ص|م)?").unwrap()
});
static ABS_HOUR_AMPM: LazyLock<FRegex> = LazyLock::new(|| {
    FRegex::new(r"(?<![0-9.:])([0-9]{1,2})\s*(am|pm|a\.m\.|p\.m\.)(?![\w])").unwrap()
});
static TZ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:utc|gmt)\s*(?:([+-])([0-9]{1,2})(?::?([0-9]{2}))?)?").unwrap()
});
static YMD_TOKENS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[0-9]+|Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec").unwrap());

pub fn now_local() -> NaiveDateTime {
    let n = Local::now().naive_local();
    n.with_nanosecond(0).unwrap_or(n)
}

fn to_local_naive_from_offset(naive: NaiveDateTime, offset_secs: i32) -> Option<NaiveDateTime> {
    let off = chrono::FixedOffset::east_opt(offset_secs)?;
    let dt = off.from_local_datetime(&naive).single()?;
    Some(dt.with_timezone(&Local).naive_local())
}

fn from_timestamp(mut v: f64) -> Option<NaiveDateTime> {
    if v > 1e12 {
        v /= 1000.0;
    }
    if !v.is_finite() {
        return None;
    }
    let secs = v.trunc() as i64;
    let dt: DateTime<Utc> = DateTime::from_timestamp(secs, 0)?;
    Some(dt.with_timezone(&Local).naive_local())
}

fn sane(dt: Option<NaiveDateTime>, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let mut dt = dt?;
    let limit = now + Duration::days(1);
    if dt > limit {
        dt = dt.with_year(dt.year() - 1)?;
        if dt > limit {
            return None;
        }
    }
    if dt.year() < 1990 {
        return None;
    }
    Some(dt)
}

fn apply_time(date: NaiveDate, s: &str) -> Option<NaiveDateTime> {
    let (mut h, mut mi, mut sec) = (0u32, 0u32, 0u32);
    if let Ok(Some(c)) = TIME.captures(s) {
        h = c.get(1).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        mi = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        sec = c.get(3).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
        let ap = c.get(4).map(|m| m.as_str().replace('.', "")).unwrap_or_default();
        if (ap == "pm" || ap == "م") && h < 12 {
            h += 12;
        } else if (ap == "am" || ap == "ص") && h == 12 {
            h = 0;
        }
        if h > 23 || mi > 59 {
            h = 0;
            mi = 0;
        }
        if sec > 59 {
            sec = 0;
        }
    }
    date.and_hms_opt(h, mi, sec)
}

fn normalize_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{0660}'..='\u{0669}' => char::from(b'0' + (c as u32 - 0x0660) as u8),
            '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (c as u32 - 0x06F0) as u8),
            _ => c,
        })
        .collect()
}

/// Convertit un texte de date de forum en date locale (sans fuseau) ou None.
pub fn parse_date(raw: &str, lang: Option<&str>, now: Option<NaiveDateTime>) -> Option<NaiveDateTime> {
    let now = now.unwrap_or_else(now_local);
    let s = normalize_digits(fold(raw).trim());
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if TIMESTAMP.is_match(s) {
        return sane(s.parse::<f64>().ok().and_then(from_timestamp), now);
    }
    if let Some(c) = ISO.captures(s) {
        if let Some(dt) = parse_iso_caps(&c) {
            return sane(Some(dt), now);
        }
    }
    // Relatif : aujourd'hui / hier / avant-hier
    if BEFORE_YESTERDAY.is_match(s) {
        return apply_time((now - Duration::days(2)).date(), s);
    }
    if TODAY.is_match(s) {
        return apply_time(now.date(), s);
    }
    if YESTERDAY.is_match(s) {
        return apply_time((now - Duration::days(1)).date(), s);
    }
    // Relatif : « il y a 3 jours », « 2 hours ago », « hace 5 días »…
    for rx in AGO.iter() {
        if let Some(c) = rx.captures(s) {
            let n_raw = c.name("n").map(|m| m.as_str()).unwrap_or("1");
            let n: i64 = if !n_raw.is_empty() && n_raw.bytes().all(|b| b.is_ascii_digit()) {
                n_raw.parse().unwrap_or(1)
            } else {
                numword(n_raw)
            };
            let n = n.min(100_000);
            for (unit, _) in UNITS {
                if c.name(unit).is_some() {
                    let d = match unit {
                        "seconds" => Duration::seconds(n),
                        "minutes" => Duration::minutes(n),
                        "hours" => Duration::hours(n),
                        "days" => Duration::days(n),
                        "weeks" => Duration::weeks(n),
                        "months" => Duration::days(30 * n),
                        _ => Duration::days(365 * n),
                    };
                    return now.checked_sub_signed(d);
                }
            }
        }
    }
    parse_absolute(s, lang, now)
}

fn parse_iso_caps(c: &regex::Captures) -> Option<NaiveDateTime> {
    let g = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
    let date = NaiveDate::from_ymd_opt(c.get(1)?.as_str().parse().ok()?, g(2)?, g(3)?)?;
    let naive = date.and_hms_opt(g(4).unwrap_or(0), g(5).unwrap_or(0), g(6).unwrap_or(0))?;
    match c.get(7).map(|m| m.as_str()) {
        None => Some(naive),
        Some("z") => to_local_naive_from_offset(naive, 0),
        Some(off) => {
            let sign = if off.starts_with('-') { -1 } else { 1 };
            let digits: String = off.chars().filter(|ch| ch.is_ascii_digit()).collect();
            let hh: i32 = digits.get(0..2)?.parse().ok()?;
            let mm: i32 = digits.get(2..4)?.parse().ok()?;
            to_local_naive_from_offset(naive, sign * (hh * 3600 + mm * 60))
        }
    }
}

#[derive(Default)]
struct Ymd {
    vals: Vec<i64>,
    ystridx: Option<usize>,
    mstridx: Option<usize>,
    century: bool,
}

impl Ymd {
    fn push_num(&mut self, digits: &str) -> Option<()> {
        let v: i64 = digits.parse().ok()?;
        if digits.len() > 2 {
            self.century = true;
            self.ystridx = Some(self.vals.len());
        }
        self.vals.push(v);
        Some(())
    }
    fn push_month(&mut self, m: i64) -> Option<()> {
        if self.mstridx.is_some() {
            return None;
        }
        self.mstridx = Some(self.vals.len());
        self.vals.push(m);
        Some(())
    }

    /// Même logique que dateutil (resolve_ymd), sauf AAAA/MM/JJ toujours lu année-mois-jour.
    fn resolve(&self, dayfirst: bool) -> Option<(Option<i64>, Option<i64>, Option<i64>)> {
        let v = &self.vals;
        let n = v.len();
        let mut strids: Vec<(char, usize)> = Vec::new();
        if let Some(i) = self.ystridx {
            strids.push(('y', i));
        }
        if let Some(i) = self.mstridx {
            strids.push(('m', i));
        }
        let (mut y, mut m, mut d) = (None, None, None);
        if n > 0 && (n == strids.len() || (n == 3 && strids.len() == 2)) {
            if n == 3 && strids.len() == 2 {
                let missing = (0..3).find(|i| !strids.iter().any(|(_, j)| j == i))?;
                let key = ['y', 'm', 'd'].into_iter().find(|k| !strids.iter().any(|(kk, _)| kk == k))?;
                strids.push((key, missing));
            }
            for (k, i) in strids {
                match k {
                    'y' => y = Some(v[i]),
                    'm' => m = Some(v[i]),
                    _ => d = Some(v[i]),
                }
            }
            return Some((y, m, d));
        }
        if n > 3 {
            return None;
        }
        if n == 1 || (self.mstridx.is_some() && n == 2) {
            let other;
            if let Some(mi) = self.mstridx {
                m = Some(v[mi]);
                other = if mi == 0 { v[n - 1] } else { v[mi - 1] };
            } else {
                other = v[0];
            }
            if n > 1 || self.mstridx.is_none() {
                if other > 31 {
                    y = Some(other);
                } else {
                    d = Some(other);
                }
            }
        } else if n == 2 {
            if v[0] > 31 {
                y = Some(v[0]);
                m = Some(v[1]);
            } else if v[1] > 31 {
                m = Some(v[0]);
                y = Some(v[1]);
            } else if dayfirst && v[1] <= 12 {
                d = Some(v[0]);
                m = Some(v[1]);
            } else {
                m = Some(v[0]);
                d = Some(v[1]);
            }
        } else if n == 3 {
            match self.mstridx {
                Some(0) => {
                    if v[1] > 31 {
                        (m, y, d) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    } else {
                        (m, d, y) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    }
                }
                Some(1) => {
                    if v[0] > 31 {
                        (y, m, d) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    } else {
                        (d, m, y) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    }
                }
                Some(_) => {
                    if v[1] > 31 {
                        (d, y, m) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    } else {
                        (y, d, m) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    }
                }
                None => {
                    if v[0] > 31 || self.ystridx == Some(0) {
                        if v[1] > 12 && v[2] <= 12 {
                            (y, d, m) = (Some(v[0]), Some(v[1]), Some(v[2]));
                        } else {
                            (y, m, d) = (Some(v[0]), Some(v[1]), Some(v[2]));
                        }
                    } else if v[0] > 12 || (dayfirst && v[1] <= 12) {
                        (d, m, y) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    } else {
                        (m, d, y) = (Some(v[0]), Some(v[1]), Some(v[2]));
                    }
                }
            }
        }
        Some((y, m, d))
    }
}

fn convert_year(year: i64, century_specified: bool, now_year: i64) -> i64 {
    if year < 100 && !century_specified {
        let mut y = year + (now_year / 100) * 100;
        if y >= now_year + 50 {
            y -= 100;
        } else if y < now_year - 50 {
            y += 100;
        }
        y
    } else {
        year
    }
}

fn parse_absolute(s: &str, lang: Option<&str>, now: NaiveDateTime) -> Option<NaiveDateTime> {
    // Remplacer les mois étrangers par l'anglais, retirer les jours de la semaine
    let mut s = s.to_string();
    for (ar_name, num) in AR_MULTI {
        if s.contains(ar_name) {
            s = s.replace(ar_name, &format!(" {} ", EN_MONTHS[num as usize - 1].to_lowercase()));
        }
    }
    // « Réponse #12 le : 03 mars 2022 » : le numéro de message n'est pas une partie de la date
    // (la version Python lisait « #0 … 2022 » comme l'an 2000 à 20 h 22).
    let s = POST_NUM.replace_all(&s, " ");
    let s = PUNCT.replace_all(&s, " ").into_owned();
    // découpe en conservant les séparateurs (comme re.split(r"(\s+)"))
    let mut toks: Vec<&str> = Vec::new();
    let mut last = 0;
    for m in WS_SPLIT.find_iter(&s) {
        toks.push(&s[last..m.start()]);
        toks.push(m.as_str());
        last = m.end();
    }
    toks.push(&s[last..]);
    let words_only: Vec<&str> = toks.iter().copied().filter(|t| !t.trim().is_empty()).collect();
    let mut out = String::with_capacity(s.len());
    let mut month_seen = false;
    for t in &toks {
        let w = t.trim().trim_end_matches('.');
        if w.is_empty() {
            out.push_str(t);
            continue;
        }
        if !month_seen {
            if let Some(&num) = MONTHS.get(w) {
                // « mar » en tête suivi d'un autre mois = mardi
                let others = words_only.iter().any(|x| {
                    let x = x.trim_end_matches('.');
                    x != w && MONTHS.contains_key(x)
                });
                if WEEKDAYS.contains(w) && others {
                    continue;
                }
                out.push_str(EN_MONTHS[num as usize - 1]);
                month_seen = true;
                continue;
            }
        }
        if WEEKDAYS.contains(w) {
            continue;
        }
        out.push_str(t);
    }
    let s2 = NOISE.replace_all(&out, " ");
    let s2 = H_TIME.replace_all(&s2, "$1:$2");
    let s2 = ORDINAL.replace_all(&s2, "$1");
    let s2 = WS_SPLIT.replace_all(&s2, " ");
    let s2 = s2.trim_matches(|c| c == ' ' || c == '-' || c == '/' || c == '.').to_string();
    if !s2.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    if !month_seen && !FULL_NUMERIC.is_match(&s2) {
        return None;
    }
    let dayfirst = lang != Some("en");

    // Heure
    let mut rest = s2.clone();
    let (mut h, mut mi, mut sec) = (0u32, 0u32, 0u32);
    let mut found_time = None;
    if let Ok(Some(c)) = ABS_TIME.captures(&s2) {
        let m0 = c.get(0).unwrap();
        h = c.get(1).unwrap().as_str().parse().ok()?;
        mi = c.get(2).unwrap().as_str().parse().ok()?;
        sec = c.get(3).and_then(|x| x.as_str().parse().ok()).unwrap_or(0);
        let ap = c.get(4).map(|x| x.as_str().replace('.', "")).unwrap_or_default();
        found_time = Some((m0.start(), m0.end(), ap));
    } else if let Ok(Some(c)) = ABS_HOUR_AMPM.captures(&s2) {
        let m0 = c.get(0).unwrap();
        h = c.get(1).unwrap().as_str().parse().ok()?;
        let ap = c.get(2).map(|x| x.as_str().replace('.', "")).unwrap_or_default();
        found_time = Some((m0.start(), m0.end(), ap));
    }
    if let Some((a, b, ap)) = found_time {
        if (ap == "pm" || ap == "م") && h < 12 {
            h += 12;
        } else if (ap == "am" || ap == "ص") && h == 12 {
            h = 0;
        }
        if h > 23 || mi > 59 || sec > 59 {
            return None;
        }
        rest.replace_range(a..b, " ");
    }
    // Fuseau éventuel (UTC / GMT ± décalage)
    let mut offset: Option<i32> = None;
    if let Some(c) = TZ.captures(&rest.clone()) {
        let mut off = 0i32;
        if let (Some(sign), Some(hh)) = (c.get(1), c.get(2)) {
            let hh: i32 = hh.as_str().parse().ok()?;
            let mm: i32 = c.get(3).and_then(|x| x.as_str().parse().ok()).unwrap_or(0);
            off = (hh * 3600 + mm * 60) * if sign.as_str() == "-" { -1 } else { 1 };
        }
        offset = Some(off);
        let m0 = c.get(0).unwrap();
        rest.replace_range(m0.start()..m0.end(), " ");
    }

    // Jour / mois / année
    let mut ymd = Ymd::default();
    for m in YMD_TOKENS.find_iter(&rest) {
        let t = m.as_str();
        if t.as_bytes()[0].is_ascii_digit() {
            if t.len() == 8 && ymd.vals.is_empty() {
                // AAAAMMJJ
                ymd.push_num(&t[0..4])?;
                ymd.push_num(&t[4..6])?;
                ymd.push_num(&t[6..8])?;
                continue;
            }
            if t.len() > 4 {
                return None;
            }
            ymd.push_num(t)?;
        } else {
            let num = EN_MONTHS.iter().position(|x| *x == t)? as i64 + 1;
            ymd.push_month(num)?;
        }
    }
    let (y, m, d) = ymd.resolve(dayfirst)?;
    let now_year = now.year() as i64;
    let year = y.map(|y| convert_year(y, ymd.century, now_year)).unwrap_or(now_year);
    let month = m.unwrap_or(1);
    let day = d.unwrap_or(1);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !(1..=9999).contains(&year) {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(year as i32, month as u32, day as u32)?;
    let mut dt = date.and_hms_opt(h, mi, sec)?;
    if let Some(off) = offset {
        dt = to_local_naive_from_offset(dt, off)?;
    }
    sane(Some(dt), now)
}

pub fn iso(dt: &NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn iso_opt(dt: Option<NaiveDateTime>) -> Option<String> {
    dt.map(|d| iso(&d))
}

pub fn now_iso() -> String {
    iso(&now_local())
}

/// Date ISO -> NaiveDateTime (formats produits par l'application).
pub fn parse_iso(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f").ok())
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok())
        .or_else(|| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<String> {
        let now = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap().and_hms_opt(12, 0, 0).unwrap();
        parse_date(s, Some("fr"), Some(now)).map(|d| d.format("%Y-%m-%d %H:%M").to_string())
    }

    #[test]
    fn future_dates_roll_back() {
        assert_eq!(p("Lun 31 Aoû, 2026 14:08").as_deref(), Some("2026-08-31 14:08"));
        // 20 décembre sans année : futur de plus d'un jour -> année précédente
        assert_eq!(p("20 décembre").as_deref(), Some("2025-12-20 00:00"));
        assert_eq!(p("1700000000").is_some(), true);
    }

    #[test]
    fn python_cases() {
        let cases = [
            ("Lun 31 Aoû, 2025 14:08", Some("2025-08-31 14:08")),
            ("Ven 12 Fév, 2021 18:02", Some("2021-02-12 18:02")),
            ("12 mars 2024", Some("2024-03-12 00:00")),
            ("08-15-2023, 10:12 AM", Some("2023-08-15 10:12")),
            ("2024-01-05T10:00:00", Some("2024-01-05 10:00")),
            ("2024/03/12 10:15", Some("2024-03-12 10:15")),
            ("12.03.24", Some("2024-03-12 00:00")),
            ("Mar 12 24", Some("2024-03-12 00:00")),
            ("March 12, 2024, 10:15 PM", Some("2024-03-12 22:15")),
            ("15 août", Some("2026-08-15 00:00")),
            ("14:08", None),
            ("il y a 3 jours", Some("2026-12-06 12:00")),
            ("2 hours ago", Some("2026-12-09 10:00")),
            ("Aujourd'hui, 10:12", Some("2026-12-09 10:12")),
            ("hier à 22h15", Some("2026-12-08 22:15")),
            ("12/25/2023", Some("2023-12-25 00:00")),
            ("mar 12 mars 2024", Some("2024-03-12 00:00")),
            ("Posted on 3rd January 2024 at 5pm", Some("2024-01-03 17:00")),
            ("12 de marzo de 2024", Some("2024-03-12 00:00")),
            ("vor 2 Tagen", Some("2026-12-07 12:00")),
            ("منذ 3 ايام", Some("2026-12-06 12:00")),
            ("12 كانون الثاني 2024", Some("2024-01-12 00:00")),
            ("5 сентября 2023 в 14:20", Some("2023-09-05 14:20")),
            ("25/09/2025 10:00", Some("2025-09-25 10:00")),
            ("Jeu 24 Sep, 2025 01:09", Some("2025-09-24 01:09")),
            ("2024-02-01", Some("2024-02-01 00:00")),
            ("31/02/2024", None),
            ("bonjour", None),
        ];
        for (raw, exp) in cases {
            assert_eq!(p(raw).as_deref(), exp, "{raw}");
        }
    }
}
