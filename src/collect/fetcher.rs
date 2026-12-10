//! Téléchargement poli : robots.txt, délai entre requêtes, reprises, cookies de session, connexion.
//!
//! Les protections anti-robots (Cloudflare, DDoS-Guard...) ne sont PAS contournées : si un site présente
//! un défi, il est marqué « protégé » et sa collecte s'arrête. Les cookies de session ne servent qu'à lire,
//! avec le compte de l'utilisateur, les rubriques réservées aux membres.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::Value;

use super::pyurl::{parse_qsl, urlencode, urljoin, urlparse, urlunparse, Parsed};
use crate::db::{Row, RowExt};
use crate::textnorm::fold;

// ------------------------------------------------------------------------------ erreurs
#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
#[derive(Debug, Clone)]
pub enum FetchError {
    /// Erreur réseau ou HTTP (FetchError de la version Python).
    Net { msg: String, status: Option<u16> },
    /// Défi anti-robot (Cloudflare, DDoS-Guard, captcha...).
    Protected { msg: String, status: Option<u16> },
    /// Contenu réservé aux membres.
    Login { msg: String, status: Option<u16> },
    Robots { msg: String },
    /// Arrêt demandé par l'utilisateur (n'est pas une erreur de téléchargement).
    Stop,
}

impl FetchError {
    pub fn net(msg: impl Into<String>) -> Self {
        FetchError::Net { msg: msg.into(), status: None }
    }
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Net { msg, .. } | FetchError::Protected { msg, .. } | FetchError::Login { msg, .. } => {
                write!(f, "{msg}")
            }
            FetchError::Robots { msg } => write!(f, "{msg}"),
            FetchError::Stop => write!(f, "Arrêt demandé"),
        }
    }
}

/// Message d'erreur complet (avec les causes) d'une erreur.
pub fn error_chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut s = e.to_string();
    let mut cur = e.source();
    while let Some(c) = cur {
        let t = c.to_string();
        if !s.contains(&t) {
            s.push_str(" : ");
            s.push_str(&t);
        }
        cur = c.source();
    }
    s
}

static DNS_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)dns error|failed to lookup address|name or service not known|nodename nor servname|no address associated|getaddrinfo|no such host is known|name resolution|11001",
    )
    .unwrap()
});
static REFUSED_RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)connection refused|econnrefused|10061|actively refused").unwrap());
static RESET_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)connection reset|econnreset|10054|forcibly closed|connection closed|aborted|unexpected eof|broken pipe|incomplete message")
        .unwrap()
});
static TLS_RX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)certificate|invalid peer|\btls\b|\bssl\b|handshake|unknownissuer|badsignature").unwrap()
});
static PROXY_RX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)tunnel|proxy authentication|proxy connect|\bproxy\b").unwrap());

/// (raison lisible, erreur définitive ?) pour une erreur réseau.
pub fn net_reason(e: &reqwest::Error) -> (String, bool) {
    let s = error_chain(e);
    if PROXY_RX.is_match(&s) {
        let extra = if s.to_lowercase().contains("authentication") { " (authentification du proxy requise)" } else { "" };
        return (format!("connexion bloquée par le proxy / pare-feu du réseau{extra}"), true);
    }
    if DNS_RX.is_match(&s) {
        return ("nom de domaine introuvable (site fermé ou adresse erronée)".into(), true);
    }
    if TLS_RX.is_match(&s) {
        return ("certificat SSL/TLS invalide ou connexion sécurisée impossible".into(), true);
    }
    if e.is_timeout() || s.to_lowercase().contains("timed out") {
        return ("délai dépassé (site lent ou injoignable)".into(), false);
    }
    if REFUSED_RX.is_match(&s) {
        return ("connexion refusée par le serveur".into(), false);
    }
    if RESET_RX.is_match(&s) {
        return ("connexion interrompue par le serveur".into(), false);
    }
    if e.is_redirect() {
        return ("trop de redirections".into(), true);
    }
    if e.is_connect() {
        return ("connexion impossible".into(), false);
    }
    if e.is_body() || e.is_decode() {
        return ("réponse incomplète ou illisible".into(), false);
    }
    ("erreur réseau".into(), false)
}

// ------------------------------------------------------------------------------ motifs
static CHALLENGE_STRONG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)cf_chl_|challenge-platform|cdn-cgi/challenge|cf-turnstile|<title>\s*Just a moment|Attention Required! \| Cloudflare|DDoS-Guard|ddos-guard\.net|sucuri_cloudproxy|Sucuri WebSite Firewall|_Incapsula_Resource|Pardon Our Interruption|px-captcha|Verifying you are human|Checking your browser before accessing|Vérification que vous êtes humain|Enable JavaScript and cookies to continue|aws-waf-token|awswaf",
    )
    .unwrap()
});

pub static LOGIN_MARKERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)not logged in|must be logged|must be registered|need to (?:log ?in|register|be logged)|",
        r"requires you to be registered|do not have permission|don't have permission|you have no permission|",
        r"no permission to|members only|only registered members|log ?in or register|login or register|",
        r"réservé aux membres|vous devez (?:être|vous) (?:connecté|enregistré|inscrit|identifié|connecter|inscrire)|",
        r"vous n'(?:avez|êtes) pas (?:la permission|les droits|l'autorisation|autorisé|connecté)|veuillez vous (?:connecter|identifier)|",
        r"nicht eingeloggt|keine berechtigung|musst (?:dich )?(?:angemeldet|registriert)|",
        r"debe(?:s|rá)? (?:iniciar sesión|registrarse|estar registrado)|no tienes permiso|",
        r"devi (?:essere registrato|effettuare il login|essere loggato)|non hai il permesso|",
        r"(?:precisa|deve) (?:estar logado|se registrar|fazer login)|",
        r"يجب عليك (?:التسجيل|تسجيل الدخول)|ليس لديك صلاحي|عفوا، ليس لديك|",
        r"необходимо (?:войти|авторизоваться|зарегистрироваться)|у вас нет (?:прав|доступа)|",
        r"giriş yapmalısınız|üye olmalısınız|musisz (?:się zalogować|być zalogowany)"
    ))
    .unwrap()
});

static PASSWORD_INPUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)type=["']?password"#).unwrap());

const SESSION_PARAMS: [&str; 25] = [
    "s", "sid", "phpsessid", "sessionid", "session", "jsessionid", "oscsid", "zenid", "utm_source", "utm_medium",
    "utm_campaign", "utm_content", "utm_term", "fbclid", "gclid", "ref", "referrer", "highlight", "hilit", "hl",
    "nojs", "styleid", "langid", "language", "theme",
];

/// Préfixe en caractères (équivalent de `s[:n]` en Python).
pub fn head(s: &str, n: usize) -> &str {
    crate::textnorm::take_chars(s, n)
}

// ------------------------------------------------------------------------------ URL
static JSESSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i);(?:jsessionid|sid)=[^/?#]*").unwrap());

/// URL absolue, sans fragment ni paramètres de session.
pub fn clean_url(url: &str, base: Option<&str>) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    let url = url.trim();
    if ["javascript:", "mailto:", "tel:", "data:", "#"].iter().any(|p| url.starts_with(p)) {
        return None;
    }
    let url = match base {
        Some(b) if !b.is_empty() => urljoin(b, url).ok()?,
        _ => url.to_string(),
    };
    let p = urlparse(&url, "").ok()?;
    if p.scheme != "http" && p.scheme != "https" {
        return None;
    }
    let mut path = JSESSION.replace_all(&p.path, "").to_string();
    if path.is_empty() {
        path = "/".into();
    }
    let q: Vec<(String, String)> =
        parse_qsl(&p.query).into_iter().filter(|(k, _)| !SESSION_PARAMS.contains(&k.to_lowercase().as_str())).collect();
    Some(urlunparse(&Parsed {
        scheme: p.scheme,
        netloc: p.netloc.to_lowercase(),
        path,
        params: String::new(),
        query: urlencode(&q),
        fragment: String::new(),
    }))
}

static PAGE_PATH: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        (Regex::new(r"(?i)/page[-/]?\d+/?$").unwrap(), "/"),
        (Regex::new(r"(?i)(-[tf]\d+)-\d+(\.html?)$").unwrap(), "${1}${2}"),
        (Regex::new(r"(?i)/([tf]\d+)p\d+(-[^/]*)?$").unwrap(), "/${1}${2}"),
        (Regex::new(r"(?i)(/discussion/\d+(?:/[^/]+)?)/p\d+$").unwrap(), "${1}"),
        (Regex::new(r"(?i)/(?:latest|unread|post-\d+|page-\d+)/?$").unwrap(), "/"),
        (Regex::new(r"(?i)(/thread-\d+)-\d+(\.html?)$").unwrap(), "${1}${2}"),
    ]
});
const PAGE_PARAMS: [&str; 15] =
    ["page", "start", "pageno", "pagenumber", "pg", "pp", "sort", "order", "direction", "view", "pid", "p_id", "comment", "do", "action"];
const SKIP_ACTIONS: [&str; 8] =
    ["findcomment", "getnewcomment", "getlastcomment", "lastpost", "newpost", "showpost", "getlastpost", "getnewpost"];
static TOPIC_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)\..*$").unwrap());

/// Identifiant d'un sujet ou d'un forum indépendant de la page (pagination supprimée).
pub fn page_canon(url: &str) -> Option<String> {
    let u = clean_url(url, None)?;
    let p = urlparse(&u, "").ok()?;
    let mut path = p.path.clone();
    for (rx, rep) in PAGE_PATH.iter() {
        path = rx.replace_all(&path, *rep).to_string();
    }
    let params = parse_qsl(&p.query);
    let keys: HashSet<String> = params.iter().map(|(k, _)| k.to_lowercase()).collect();
    let mut out = Vec::new();
    for (k, v) in params {
        let kl = k.to_lowercase();
        if PAGE_PARAMS.contains(&kl.as_str()) && kl != "do" && kl != "action" {
            continue;
        }
        if (kl == "do" || kl == "action") && SKIP_ACTIONS.contains(&v.to_lowercase().as_str()) {
            continue;
        }
        if kl == "p" && ["t", "tid", "topic", "threadid"].iter().any(|x| keys.contains(*x)) {
            continue;
        }
        if kl == "f" && keys.contains("t") && path.contains("viewtopic") {
            continue;
        }
        let v = if kl == "topic" || kl == "board" { TOPIC_NUM.replace(&v, "${1}.0").to_string() } else { v };
        out.push((k, v));
    }
    if path.chars().count() > 1 {
        let t = path.trim_end_matches('/');
        path = if t.is_empty() { "/".into() } else { t.to_string() };
    }
    Some(urlunparse(&Parsed {
        scheme: p.scheme,
        netloc: p.netloc,
        path,
        params: String::new(),
        query: urlencode(&out),
        fragment: String::new(),
    }))
}

pub fn netloc_of(url: &str) -> String {
    urlparse(url, "").map(|p| p.netloc.to_lowercase()).unwrap_or_default()
}

pub fn same_site(url: &str, host: &str) -> bool {
    let h = netloc_of(url);
    let h = h.strip_prefix("www.").unwrap_or(&h);
    let host = host.strip_prefix("www.").unwrap_or(host);
    h == host || h.ends_with(&format!(".{host}"))
}

// ------------------------------------------------------------------------------ cookies
/// Cookies au format en-tête (« a=b; c=d »), Netscape (cookies.txt) ou JSON (extensions navigateur) :
/// (nom, valeur, domaine, chemin).
pub fn parse_cookies(text: &str, default_domain: &str) -> Vec<(String, String, String, String)> {
    let text = text.trim();
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    if text.starts_with('[') || text.starts_with('{') {
        if let Ok(data) = serde_json::from_str::<Value>(text) {
            let list: Vec<Value> = match data {
                Value::Object(ref o) => match o.get("cookies") {
                    Some(Value::Array(a)) => a.clone(),
                    Some(v) => vec![v.clone()],
                    None => vec![data.clone()],
                },
                Value::Array(a) => a,
                _ => vec![],
            };
            for c in list {
                let Some(o) = c.as_object() else { continue };
                let name = match o.get("name") {
                    Some(Value::String(s)) if !s.is_empty() => s.clone(),
                    Some(v) if crate::collect::engines::truthy(v) => py_str(v),
                    _ => continue,
                };
                let value = o.get("value").map(py_str).unwrap_or_default();
                let domain = o
                    .get("domain")
                    .filter(|v| crate::collect::engines::truthy(v))
                    .map(py_str)
                    .unwrap_or_else(|| default_domain.to_string());
                let path =
                    o.get("path").filter(|v| crate::collect::engines::truthy(v)).map(py_str).unwrap_or_else(|| "/".into());
                out.push((name, value, domain, path));
            }
            return out;
        }
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.iter().any(|l| l.matches('\t').count() >= 6) {
        for l in lines {
            if l.starts_with('#') && !l.starts_with("#HttpOnly_") {
                continue;
            }
            let parts: Vec<&str> = l.split('\t').collect();
            if parts.len() >= 7 {
                let dom = parts[0].replace("#HttpOnly_", "");
                let path = if parts[2].is_empty() { "/" } else { parts[2] };
                out.push((parts[5].to_string(), parts[6].trim().to_string(), dom, path.to_string()));
            }
        }
        return out;
    }
    static HDR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*cookie\s*:\s*").unwrap());
    static SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";\s*|\n").unwrap());
    let text = HDR.replace(text, "").to_string();
    for part in SPLIT.split(&text) {
        if let Some((k, v)) = part.split_once('=') {
            if !k.trim().is_empty() {
                out.push((k.trim().to_string(), v.trim().to_string(), default_domain.to_string(), "/".into()));
            }
        }
    }
    out
}

/// `str(v)` de Python pour une valeur JSON.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                let f = n.as_f64().unwrap_or(0.0);
                if f.fract() == 0.0 && f.abs() < 1e16 {
                    format!("{f:.1}")
                } else {
                    f.to_string()
                }
            }
        }
        other => other.to_string(),
    }
}

// ------------------------------------------------------------------------------ robots.txt
/// Analyseur robots.txt avec jokers (* et $), règle la plus longue gagnante.
#[derive(Debug, Clone, Default)]
pub struct Robots {
    rules: Vec<(bool, usize, Regex)>,
    pub crawl_delay: Option<f64>,
    pub sitemaps: Vec<String>,
}

type Group = (Vec<String>, Vec<(bool, String)>, Option<f64>);

impl Robots {
    pub fn new(text: &str) -> Robots {
        Self::with_agent(text, "autoforumsearch")
    }

    pub fn with_agent(text: &str, agent: &str) -> Robots {
        let mut rb = Robots::default();
        let mut groups: Vec<Group> = Vec::new();
        let (mut cur_agents, mut cur_rules, mut cur_delay, mut last_was_agent): (Vec<String>, Vec<(bool, String)>, Option<f64>, bool) =
            (vec![], vec![], None, false);
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            let Some((k, v)) = line.split_once(':') else { continue };
            let (k, v) = (k.trim().to_lowercase(), v.trim());
            if k == "sitemap" {
                rb.sitemaps.push(v.to_string());
                continue;
            }
            if k == "user-agent" {
                if !last_was_agent && (!cur_agents.is_empty() || !cur_rules.is_empty()) {
                    groups.push((std::mem::take(&mut cur_agents), std::mem::take(&mut cur_rules), cur_delay.take()));
                }
                cur_agents.push(v.to_lowercase());
                last_was_agent = true;
                continue;
            }
            last_was_agent = false;
            if k == "allow" || k == "disallow" {
                cur_rules.push((k == "allow", v.to_string()));
            } else if k == "crawl-delay" {
                if let Ok(d) = v.parse::<f64>() {
                    cur_delay = Some(d);
                }
            }
        }
        if !cur_agents.is_empty() || !cur_rules.is_empty() {
            groups.push((cur_agents, cur_rules, cur_delay));
        }
        let mut chosen: Option<(Vec<(bool, String)>, Option<f64>)> = None;
        for (agents, rules, delay) in &groups {
            if agents.iter().any(|a| a != "*" && agent.contains(a.as_str())) {
                chosen = Some((rules.clone(), *delay));
                break;
            }
        }
        if chosen.is_none() {
            for (agents, rules, delay) in &groups {
                if agents.iter().any(|a| a == "*") {
                    chosen = Some((rules.clone(), *delay));
                    break;
                }
            }
        }
        if let Some((rules, delay)) = chosen {
            rb.crawl_delay = delay;
            for (allow, path) in rules {
                if path.is_empty() && !allow {
                    continue; // « Disallow: » vide = tout autoriser
                }
                let mut rx = regex::escape(&path).replace(r"\*", ".*");
                if rx.ends_with(r"\$") {
                    rx.truncate(rx.len() - 2);
                    rx.push('$');
                }
                if let Ok(re) = Regex::new(&format!("^(?:{rx})")) {
                    rb.rules.push((allow, path.chars().count(), re));
                }
            }
        }
        rb
    }

    pub fn allowed(&self, url: &str) -> bool {
        let Ok(p) = urlparse(url, "") else { return true };
        let mut path = if p.path.is_empty() { "/".to_string() } else { p.path.clone() };
        if !p.query.is_empty() {
            path.push('?');
            path.push_str(&p.query);
        }
        let mut best: Option<(bool, usize)> = None;
        for (allow, ln, rx) in &self.rules {
            if rx.is_match(&path) && best.is_none_or(|b| *ln > b.1 || (*ln == b.1 && *allow)) {
                best = Some((*allow, *ln));
            }
        }
        best.is_none_or(|b| b.0)
    }
}

// ------------------------------------------------------------------------------ décodage
static CHARSET_HDR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)charset=["']?([\w\-]+)"#).unwrap());
static CHARSET_META: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<meta[^>]+charset=["']?([\w\-]+)"#).unwrap());

pub fn decode_body(content: &[u8], content_type: &str) -> String {
    let mut enc: Option<String> = CHARSET_HDR.captures(content_type).map(|m| m[1].to_string());
    if enc.is_none() {
        let headb = &content[..content.len().min(6000)];
        let head: String = headb.iter().filter(|b| b.is_ascii()).map(|&b| b as char).collect();
        enc = CHARSET_META.captures(&head).map(|m| m[1].to_string());
    }
    let mut encoding = None;
    if let Some(e) = enc {
        let mut e = e.to_lowercase();
        if ["iso-8859-1", "latin-1", "latin1", "us-ascii", "ascii"].contains(&e.as_str()) {
            e = "windows-1252".into();
        }
        if e == "utf8" {
            e = "utf-8".into();
        }
        encoding = encoding_rs::Encoding::for_label(e.as_bytes());
    }
    let encoding = match encoding {
        Some(e) => e,
        None => match std::str::from_utf8(content) {
            Ok(s) => return s.to_string(),
            Err(_) => encoding_rs::WINDOWS_1252,
        },
    };
    encoding.decode_without_bom_handling(content).0.into_owned()
}

#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
#[derive(Debug, Clone)]
pub struct Response {
    pub url: String,
    pub status: u16,
    pub text: String,
    /// en-têtes (noms en minuscules)
    pub headers: HashMap<String, String>,
}

impl Response {
    pub fn json(&self) -> Result<Value, FetchError> {
        serde_json::from_str(&self.text).map_err(|_| FetchError::net("Réponse JSON invalide"))
    }
    #[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
    pub fn header(&self, k: &str) -> &str {
        self.headers.get(k).map(String::as_str).unwrap_or("")
    }
}

pub fn is_challenge(status: u16, text: &str, headers: &HashMap<String, String>) -> bool {
    let h = |k: &str| headers.get(k).map(|v| v.to_lowercase()).unwrap_or_default();
    if h("cf-mitigated") == "challenge" {
        return true;
    }
    let blocking = matches!(status, 403 | 429 | 503);
    if h("server").contains("ddos-guard") && matches!(status, 403 | 503) {
        return true;
    }
    let small = text.chars().count() < 60000;
    if (blocking || small) && CHALLENGE_STRONG.is_match(head(text, 60000)) {
        // une page de forum normale contient beaucoup plus de liens
        return blocking || text.matches("<a ").count() < 25;
    }
    false
}

fn headers_map(h: &reqwest::header::HeaderMap) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    for (k, v) in h {
        let v = String::from_utf8_lossy(v.as_bytes()).to_string();
        out.entry(k.as_str().to_lowercase()).and_modify(|e| {
            e.push_str(", ");
            e.push_str(&v);
        }).or_insert(v);
    }
    out
}

// ------------------------------------------------------------------------------ Fetcher
pub type Logger = Arc<dyn Fn(&str) + Send + Sync>;

pub struct Fetcher {
    pub site: Row,
    client: reqwest::blocking::Client,
    pub host: String,
    pub delay: f64,
    timeout: f64,
    pub respect_robots: bool,
    robots: HashMap<String, Robots>,
    last: Option<Instant>,
    pub requests: u64,
    pub logged_in: bool,
    stop: Option<Arc<AtomicBool>>,
    log: Logger,
    rng: u64,
}

pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

fn accept_language(lang: &str) -> &'static str {
    match lang {
        "fr" => "fr-FR,fr;q=0.9,en;q=0.7",
        "ar" => "ar,fr;q=0.8,en;q=0.7",
        "es" => "es-ES,es;q=0.9,en;q=0.7",
        "de" => "de-DE,de;q=0.9,en;q=0.7",
        "it" => "it-IT,it;q=0.9,en;q=0.7",
        "pt" => "pt-PT,pt;q=0.9,en;q=0.7",
        "ru" => "ru-RU,ru;q=0.9,en;q=0.7",
        _ => "en-US,en;q=0.9,fr;q=0.8",
    }
}

fn setting_f64(r: &Row, k: &str, default: f64) -> f64 {
    r.f64_of(k).unwrap_or(default)
}

impl Fetcher {
    pub fn new(site: &Row, settings: &Row, stop: Option<Arc<AtomicBool>>, log: Option<Logger>) -> Fetcher {
        let ua = {
            let s = site.str_of("user_agent").trim();
            if !s.is_empty() { s.to_string() } else { settings.str_of("user_agent").trim().to_string() }
        };
        let lang = site.opt_str("lang").unwrap_or("fr");
        let host = netloc_of(site.str_of("url"));
        let jar = Arc::new(reqwest::cookie::Jar::default());
        for (name, value, domain, path) in parse_cookies(site.str_of("cookies"), &host) {
            let dom = if domain.is_empty() { host.clone() } else { domain.trim_start_matches('.').to_string() };
            let bare = dom.split(':').next().unwrap_or(&dom).to_string();
            let Ok(u) = format!("https://{bare}{}", if path.starts_with('/') { path.clone() } else { "/".into() }).parse::<url::Url>()
            else {
                continue;
            };
            let is_ip = bare.parse::<std::net::IpAddr>().is_ok() || !bare.contains('.');
            let cookie = if is_ip {
                format!("{name}={value}; Path={path}")
            } else {
                format!("{name}={value}; Domain={bare}; Path={path}")
            };
            jar.add_cookie_str(&cookie, &u);
        }
        let timeout = setting_f64(settings, "timeout", 25.0).max(1.0);
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::ACCEPT,
            reqwest::header::HeaderValue::from_static(
                "text/html,application/xhtml+xml,application/xml;q=0.9,application/json;q=0.8,*/*;q=0.7",
            ),
        );
        headers.insert(reqwest::header::ACCEPT_LANGUAGE, reqwest::header::HeaderValue::from_static(accept_language(lang)));
        let client = reqwest::blocking::Client::builder()
            .user_agent(ua)
            .default_headers(headers)
            .cookie_provider(jar)
            .connect_timeout(Duration::from_secs_f64(timeout))
            .timeout(Duration::from_secs_f64(timeout * 3.0))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        let min_delay: f64 = std::env::var("AFS_MIN_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(0.5);
        let d = match site.get("delay") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.trim().is_empty() => None,
            Some(_) => site.f64_of("delay"),
        };
        let delay = min_delay.max(d.unwrap_or_else(|| setting_f64(settings, "delay", 2.0)));
        let respect = settings.get("respect_robots").is_none_or(crate::collect::engines::truthy)
            && site.get("respect_robots").is_none_or(crate::collect::engines::truthy);
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(42) | 1;
        Fetcher {
            site: site.clone(),
            client,
            host,
            delay,
            timeout,
            respect_robots: respect,
            robots: HashMap::new(),
            last: None,
            requests: 0,
            logged_in: false,
            stop,
            log: log.unwrap_or_else(|| Arc::new(|_: &str| {})),
            rng: seed,
        }
    }

    fn rand01(&mut self) -> f64 {
        // xorshift64*
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545F4914F6CDD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    // -------------------------------------------------------------- pauses
    pub fn check_stop(&self) -> Result<(), FetchError> {
        if self.stop.as_ref().is_some_and(|s| s.load(Ordering::SeqCst)) {
            return Err(FetchError::Stop);
        }
        Ok(())
    }

    pub fn sleep(&self, seconds: f64) -> Result<(), FetchError> {
        let end = Instant::now() + Duration::from_secs_f64(seconds.max(0.0));
        loop {
            self.check_stop()?;
            let now = Instant::now();
            if now >= end {
                return Ok(());
            }
            std::thread::sleep((end - now).min(Duration::from_millis(250)));
        }
    }

    fn wait_turn(&mut self) -> Result<(), FetchError> {
        let mut delay = self.delay;
        if let Some(cd) = self.robots.get(&self.host).and_then(|r| r.crawl_delay) {
            if cd != 0.0 {
                delay = delay.max(cd.min(60.0));
            }
        }
        let jitter = if delay > 0.0 { self.rand01() * delay * 0.3 } else { 0.0 };
        if let Some(last) = self.last {
            let wait = delay + jitter - last.elapsed().as_secs_f64();
            if wait > 0.0 {
                self.sleep(wait)?;
            }
        }
        self.check_stop()
    }

    // -------------------------------------------------------------- robots
    pub fn robots(&mut self, url: &str) -> &Robots {
        let host = netloc_of(url);
        if !self.robots.contains_key(&host) {
            let mut rb = Robots::new("");
            let scheme = urlparse(url, "").map(|p| p.scheme).unwrap_or_else(|_| "https".into());
            if let Ok(r) = self.client.get(format!("{scheme}://{host}/robots.txt")).timeout(Duration::from_secs_f64(self.timeout)).send() {
                let status = r.status().as_u16();
                let headers = headers_map(r.headers());
                let ct = headers.get("content-type").cloned().unwrap_or_default();
                let mut buf = Vec::new();
                let _ = r.take(500_000).read_to_end(&mut buf);
                if status == 200 && !ct.to_lowercase().contains("html") {
                    rb = Robots::new(&decode_body(&buf, &ct));
                } else if (status == 401 || status == 403) && !is_challenge(status, head(&decode_body(&buf, &ct), 20000), &headers) {
                    rb = Robots::new("User-agent: *\nDisallow: /"); // convention : accès refusé => tout interdit
                }
            }
            self.robots.insert(host.clone(), rb);
        }
        &self.robots[&host]
    }

    pub fn allowed(&mut self, url: &str) -> bool {
        if !self.respect_robots {
            return true;
        }
        self.robots(url).allowed(url)
    }

    // -------------------------------------------------------------- requêtes
    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &mut self,
        url: &str,
        method: &str,
        form: Option<&[(String, String)]>,
        headers: &[(&str, &str)],
        check_robots: bool,
        accept_json: bool,
        allow_status: &[u16],
    ) -> Result<Response, FetchError> {
        if check_robots && !self.allowed(url) {
            return Err(FetchError::Robots { msg: format!("Interdit par robots.txt : {url}") });
        }
        let mut last_exc = String::new();
        for attempt in 0..3u32 {
            self.wait_turn()?;
            self.last = Some(Instant::now());
            self.requests += 1;
            let mut rq = if method == "POST" { self.client.post(url) } else { self.client.get(url) };
            let mut has_accept = false;
            for (k, v) in headers {
                if k.eq_ignore_ascii_case("accept") {
                    has_accept = true;
                }
                rq = rq.header(*k, *v);
            }
            if accept_json && !has_accept {
                rq = rq.header("Accept", "application/json");
            }
            if let Some(f) = form {
                rq = rq.form(f);
            }
            let resp = match rq.send() {
                Ok(r) => r,
                Err(e) => {
                    let (reason, permanent) = net_reason(&e);
                    if e.is_timeout() || e.is_connect() || e.is_request() {
                        if permanent {
                            // inutile d'insister (proxy qui refuse, domaine inconnu, certificat invalide)
                            return Err(FetchError::net(format!("Erreur réseau : {reason}")));
                        }
                        (self.log)(&format!("Erreur réseau ({reason}), nouvel essai…"));
                        last_exc = reason;
                        self.sleep(3.0 * (attempt + 1) as f64)?;
                        continue;
                    }
                    return Err(FetchError::net(format!("Erreur réseau : {reason}")));
                }
            };
            let status = resp.status().as_u16();
            let final_url = resp.url().to_string();
            let hdrs = headers_map(resp.headers());
            let mut buf = Vec::new();
            if let Err(e) = resp.take(MAX_BYTES).read_to_end(&mut buf) {
                if e.kind() == std::io::ErrorKind::TimedOut || e.to_string().to_lowercase().contains("timed out") {
                    let reason = "délai dépassé (site lent ou injoignable)".to_string();
                    (self.log)(&format!("Erreur réseau ({reason}), nouvel essai…"));
                    last_exc = reason;
                    self.sleep(3.0 * (attempt + 1) as f64)?;
                    continue;
                }
                return Err(FetchError::net("Erreur réseau : réponse incomplète ou illisible"));
            }
            let text = decode_body(&buf, hdrs.get("content-type").map(String::as_str).unwrap_or(""));
            if is_challenge(status, &text, &hdrs) {
                return Err(FetchError::Protected {
                    msg: "Protection anti-robot détectée (Cloudflare / DDoS-Guard / captcha) : ce site refuse la collecte \
                          automatique, il n'est donc pas collecté. Consultez-le directement dans votre navigateur."
                        .into(),
                    status: Some(status),
                });
            }
            if (status == 429 || status == 503) && attempt < 2 {
                let ra = hdrs.get("retry-after").map(|s| s.trim().to_string()).unwrap_or_default();
                let wait: u64 = if !ra.is_empty() && ra.chars().all(|c| c.is_ascii_digit()) {
                    ra.parse().unwrap_or(120)
                } else {
                    20 * (attempt as u64 + 1)
                };
                (self.log)(&format!("Le site demande de ralentir (HTTP {status}), pause de {} s", wait.min(120)));
                self.sleep(wait.min(120) as f64)?;
                continue;
            }
            let r = Response { url: final_url, status, text, headers: hdrs };
            if allow_status.contains(&status) {
                return Ok(r);
            }
            if status == 401 || status == 403 {
                let h = head(&r.text, 200000);
                if LOGIN_MARKERS.is_match(h) || PASSWORD_INPUT.is_match(h) {
                    return Err(FetchError::Login {
                        msg: "Contenu réservé aux membres (connexion requise).".into(),
                        status: Some(status),
                    });
                }
                return Err(FetchError::Net { msg: format!("Accès refusé (HTTP {status})"), status: Some(status) });
            }
            if status >= 400 {
                return Err(FetchError::Net { msg: format!("HTTP {status}"), status: Some(status) });
            }
            return Ok(r);
        }
        Err(FetchError::net(format!("Erreur réseau persistante : {last_exc}")))
    }

    pub fn get(&mut self, url: &str) -> Result<Response, FetchError> {
        self.request(url, "GET", None, &[], true, false, &[])
    }

    pub fn get_opts(&mut self, url: &str, check_robots: bool, allow_status: &[u16]) -> Result<Response, FetchError> {
        self.request(url, "GET", None, &[], check_robots, false, allow_status)
    }

    pub fn get_json(&mut self, url: &str, check_robots: bool) -> Result<Value, FetchError> {
        self.request(url, "GET", None, &[], check_robots, true, &[])?.json()
    }

    // -------------------------------------------------------------- connexion
    /// Connexion générique : trouve le formulaire contenant un mot de passe, le remplit et l'envoie.
    pub fn login(&mut self, login_url: Option<&str>) -> Result<(bool, String), FetchError> {
        let user = self.site.str_of("username").trim().to_string();
        let pwd = self.site.str_of("password").to_string();
        if user.is_empty() || pwd.is_empty() {
            return Ok((false, "Aucun identifiant renseigné.".into()));
        }
        let base = self.site.str_of("url").to_string();
        let mut candidates: Vec<String> = Vec::new();
        if let Some(l) = login_url.filter(|l| !l.is_empty()) {
            candidates.push(l.to_string());
        }
        let bp = urlparse(&base, "").unwrap_or_default();
        let root = format!("{}://{}", bp.scheme, bp.netloc);
        let prefix = if base.ends_with('/') {
            base.clone()
        } else {
            format!("{}/", base.rsplit_once('/').map(|x| x.0).unwrap_or(&base))
        };
        for p in [
            "login/", "login.php", "ucp.php?mode=login", "member.php?action=login", "index.php?action=login", "login",
            "index.php?login/", "account/login", "user/login",
        ] {
            if let Ok(u) = urljoin(&prefix, p) {
                candidates.push(u);
            }
        }
        candidates.push(base.clone());
        candidates.push(format!("{root}/login/"));
        let mut seen = HashSet::new();
        for url in candidates {
            if url.is_empty() || !seen.insert(url.clone()) {
                continue;
            }
            let r = match self.get_opts(&url, false, &[401, 403, 404]) {
                Ok(r) => r,
                Err(FetchError::Stop) => return Err(FetchError::Stop),
                Err(_) => continue,
            };
            if r.status >= 400 && r.status != 403 {
                continue;
            }
            let Some((fields, action)) = login_form(&r.text, &r.url, &user, &pwd) else { continue };
            let resp = match self.request(&action, "POST", Some(&fields), &[("Referer", r.url.as_str())], false, false, &[400, 401, 403]) {
                Ok(x) => x,
                Err(FetchError::Stop) => return Err(FetchError::Stop),
                Err(e) => return Ok((false, format!("Échec de la connexion : {e}"))),
            };
            static OK_RX: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"(?i)logout|log-out|log out|sign out|déconnexion|se déconnecter|abmelden|cerrar sesión|esci|sair|выход|خروج|do=logout|action=logout|mode=logout").unwrap()
            });
            static CAPTCHA_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)captcha|recaptcha|hcaptcha").unwrap());
            let txt = &resp.text;
            if OK_RX.is_match(txt) || fold(head(txt, 300000)).contains(&fold(&user)) {
                self.logged_in = true;
                return Ok((true, "Connexion réussie.".into()));
            }
            if CAPTCHA_RX.is_match(txt) {
                return Ok((false, "Le formulaire de connexion demande un captcha : utilisez plutôt vos cookies de session.".into()));
            }
            return Ok((false, "Connexion refusée (identifiants incorrects ou formulaire non reconnu).".into()));
        }
        Ok((false, "Formulaire de connexion introuvable : renseignez l'URL de connexion ou utilisez vos cookies.".into()))
    }
}

/// Champs du formulaire de connexion remplis et adresse d'envoi.
fn login_form(html: &str, page_url: &str, user: &str, pwd: &str) -> Option<(Vec<(String, String)>, String)> {
    use ::scraper::{Html, Selector};
    static FORM: LazyLock<Selector> = LazyLock::new(|| Selector::parse("form").unwrap());
    static PASS: LazyLock<Selector> = LazyLock::new(|| Selector::parse("input[type]").unwrap());
    static FIELDS: LazyLock<Selector> = LazyLock::new(|| Selector::parse("input, select, textarea").unwrap());
    static REMEMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)remember|cookieuser|autologin|keep").unwrap());
    static SUBMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)login|submit|connex").unwrap());
    static USERF: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)user|login|email|mail|ident|auth|pseudo|name|member").unwrap());
    let doc = Html::parse_document(html);
    let form = doc
        .select(&FORM)
        .find(|f| f.select(&PASS).any(|i| i.value().attr("type").is_some_and(|t| t.eq_ignore_ascii_case("password"))))?;
    let mut fields: Vec<(String, String)> = Vec::new();
    let set = |fields: &mut Vec<(String, String)>, k: &str, v: String| match fields.iter_mut().find(|(x, _)| x == k) {
        Some(e) => e.1 = v,
        None => fields.push((k.to_string(), v)),
    };
    let (mut user_field, mut pass_field): (Option<String>, Option<String>) = (None, None);
    for inp in form.select(&FIELDS) {
        let Some(name) = inp.value().attr("name").filter(|n| !n.is_empty()) else { continue };
        let typ = inp.value().attr("type").filter(|t| !t.is_empty()).unwrap_or("text").to_lowercase();
        let value = inp.value().attr("value").filter(|v| !v.is_empty());
        if typ == "password" {
            if pass_field.is_none() {
                pass_field = Some(name.to_string());
            }
            continue;
        }
        if typ == "checkbox" || typ == "radio" {
            if inp.value().attr("checked").is_some() || REMEMBER.is_match(name) {
                set(&mut fields, name, value.unwrap_or("1").to_string());
            }
            continue;
        }
        if typ == "submit" || typ == "button" || typ == "image" {
            if !fields.iter().any(|(k, _)| k == name) && SUBMIT.is_match(name) {
                set(&mut fields, name, value.unwrap_or("1").to_string());
            }
            continue;
        }
        set(&mut fields, name, value.unwrap_or("").to_string());
        if user_field.is_none() && (typ == "text" || typ == "email") && USERF.is_match(name) {
            user_field = Some(name.to_string());
        }
    }
    let (uf, pf) = (user_field?, pass_field?);
    set(&mut fields, &uf, user.to_string());
    set(&mut fields, &pf, pwd.to_string());
    if fields.iter().any(|(k, _)| k == "vb_login_md5password") {
        // vBulletin 3/4
        let md5 = format!("{:x}", md5::compute(pwd.as_bytes()));
        set(&mut fields, "vb_login_md5password", md5.clone());
        set(&mut fields, "vb_login_md5password_utf", md5);
        set(&mut fields, &pf, String::new());
    }
    let action_attr = form.value().attr("action").filter(|a| !a.is_empty()).unwrap_or(page_url);
    let action = urljoin(page_url, action_attr).ok()?;
    Some((fields, action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canon_and_robots() {
        assert_eq!(
            page_canon("https://Forum.test/threads/abc.123/page-3?s=xyz#post-5").as_deref(),
            Some("https://forum.test/threads/abc.123")
        );
        assert_eq!(
            page_canon("https://f.test/viewtopic.php?f=2&t=55&start=15").as_deref(),
            Some("https://f.test/viewtopic.php?t=55")
        );
        assert_eq!(page_canon("https://f.test/index.php?topic=123.45").as_deref(), Some("https://f.test/index.php?topic=123.0"));
        assert_eq!(clean_url("../t/x;jsessionid=1?sid=2&a=b c", Some("https://f.test/a/b/")).as_deref(), Some("https://f.test/a/t/x?a=b+c"));
        let rb = Robots::new("User-agent: *\nDisallow: /private\nAllow: /private/ok$\nCrawl-delay: 5\n\nUser-agent: Googlebot\nDisallow: /");
        assert!(rb.allowed("https://f.test/forum"));
        assert!(!rb.allowed("https://f.test/private/x"));
        assert!(rb.allowed("https://f.test/private/ok"));
        assert_eq!(rb.crawl_delay, Some(5.0));
        let c = parse_cookies("Cookie: a=1; b=2", "f.test");
        assert_eq!(c.len(), 2);
        assert_eq!(c[1], ("b".into(), "2".into(), "f.test".into(), "/".into()));
    }

    #[test]
    fn login_form_fields() {
        let html = r#"<form action="/login.php?do=login"><input name="vb_login_username" type="text">
            <input type="password" name="vb_login_password"><input type="hidden" name="s" value="">
            <input type="checkbox" name="cookieuser"><input type="hidden" name="vb_login_md5password">
            <input type="submit" name="login" value="Connexion"></form>"#;
        let (f, a) = login_form(html, "https://f.test/forum/index.php", "bob", "pw").unwrap();
        assert_eq!(a, "https://f.test/login.php?do=login");
        assert!(f.contains(&("vb_login_username".into(), "bob".into())));
        assert!(f.contains(&("vb_login_password".into(), "".into())));
        assert!(f.iter().any(|(k, v)| k == "vb_login_md5password" && v.len() == 32));
        assert!(f.contains(&("cookieuser".into(), "1".into())));
        assert!(f.contains(&("login".into(), "Connexion".into())));
    }
}
