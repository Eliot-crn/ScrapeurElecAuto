//! Réglages par défaut, listes de référence et emplacement des fichiers de l'application.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

pub const APP_NAME: &str = "AutoForum Search";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DB_FILE: &str = "autoforum.db";

/// User-Agent de navigateur courant + nom de l'outil (transparence vis-à-vis des sites).
pub fn default_ua() -> String {
    format!(
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 AutoForumSearch/{VERSION}"
    )
}

pub fn default_settings() -> Map<String, Value> {
    let v = json!({
        // Traduction : auto (DeepL/LibreTranslate si configurés, puis Google, puis MyMemory), google, mymemory, libretranslate, deepl, none
        "translation_provider": "auto",
        "libretranslate_url": "",
        "libretranslate_key": "",
        "deepl_key": "",
        // Langues dans lesquelles la requête est traduite : "auto" = langues présentes dans la base
        "query_languages": "auto",
        "max_query_languages": 6,
        "auto_translate_results": true,
        // Collecte
        "delay": 2.0,
        "max_pages": 150,
        "max_thread_pages": 8,
        "concurrency": 4,
        "timeout": 25,
        "user_agent": default_ua(),
        "respect_robots": true,
        "results_per_page": 25,
    });
    match v {
        Value::Object(m) => m,
        _ => unreachable!(),
    }
}

pub fn access_types() -> Map<String, Value> {
    ordered(&[
        ("libre", "Libre (aucun compte)"),
        ("compte", "Compte requis (identifiant / mot de passe)"),
        ("cookies", "Session navigateur (cookies)"),
        ("cloudflare", "Protégé anti-robot (Cloudflare…)"),
        ("abonnement", "Abonnement payant / VIP"),
        ("pro", "Réservé aux professionnels"),
        ("invitation", "Sur invitation / parrainage"),
        ("api", "API publique (Reddit, Stack Exchange…)"),
        ("autre", "Autre (voir notes)"),
    ])
}

pub const LANGUAGE_LIST: [(&str, &str); 20] = [
    ("auto", "Automatique"),
    ("fr", "Français"),
    ("en", "Anglais"),
    ("ar", "Arabe"),
    ("es", "Espagnol"),
    ("pt", "Portugais"),
    ("it", "Italien"),
    ("de", "Allemand"),
    ("nl", "Néerlandais"),
    ("ru", "Russe"),
    ("uk", "Ukrainien"),
    ("pl", "Polonais"),
    ("tr", "Turc"),
    ("ro", "Roumain"),
    ("hu", "Hongrois"),
    ("cs", "Tchèque"),
    ("el", "Grec"),
    ("bg", "Bulgare"),
    ("fa", "Persan"),
    ("zh", "Chinois"),
];

pub fn languages() -> Map<String, Value> {
    ordered(&LANGUAGE_LIST)
}

pub fn is_language(code: &str) -> bool {
    LANGUAGE_LIST.iter().any(|(c, _)| *c == code)
}

pub fn engines() -> Map<String, Value> {
    ordered(&[
        ("auto", "Détection automatique"),
        ("xenforo", "XenForo"),
        ("vbulletin", "vBulletin"),
        ("phpbb", "phpBB"),
        ("mybb", "MyBB"),
        ("ips", "Invision (IPS)"),
        ("smf", "SMF"),
        ("discourse", "Discourse (API)"),
        ("forumotion", "Forumactif / Forumotion"),
        ("vanilla", "Vanilla"),
        ("woltlab", "WoltLab"),
        ("reddit", "Reddit (API)"),
        ("stackexchange", "Stack Exchange (API)"),
        ("generic", "Générique"),
    ])
}

fn ordered(items: &[(&str, &str)]) -> Map<String, Value> {
    let mut m = Map::new();
    for (k, v) in items {
        m.insert((*k).to_string(), Value::from(*v));
    }
    m
}

// ------------------------------------------------------------------ emplacements

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Dossier des réglages de l'utilisateur (config.json) : %APPDATA%\AutoForumSearch.
pub fn config_dir() -> PathBuf {
    if let Some(d) = env_dir("AFS_CONFIG_DIR") {
        return d;
    }
    #[cfg(windows)]
    {
        if let Some(d) = env_dir("APPDATA") {
            return d.join("AutoForumSearch");
        }
    }
    if let Some(d) = env_dir("XDG_CONFIG_HOME") {
        return d.join("autoforum-search");
    }
    if let Some(h) = env_dir("HOME") {
        return h.join(".config").join("autoforum-search");
    }
    PathBuf::from(".")
}

/// Dossier local (journal, instance, données par défaut) : %LOCALAPPDATA%\AutoForumSearch.
pub fn local_dir() -> PathBuf {
    if let Some(d) = env_dir("AFS_LOCAL_DIR") {
        return d;
    }
    #[cfg(windows)]
    {
        if let Some(d) = env_dir("LOCALAPPDATA") {
            return d.join("AutoForumSearch");
        }
    }
    if let Some(d) = env_dir("XDG_DATA_HOME") {
        return d.join("autoforum-search");
    }
    if let Some(h) = env_dir("HOME") {
        return h.join(".local").join("share").join("autoforum-search");
    }
    PathBuf::from(".")
}

pub fn default_data_dir() -> PathBuf {
    local_dir().join("data")
}

fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

pub fn read_config() -> Map<String, Value> {
    std::fs::read_to_string(config_file())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

pub fn write_config(cfg: &Map<String, Value>) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("config.json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(cfg).unwrap_or_default())?;
    std::fs::rename(&tmp, config_file())
}

/// Dossier des données choisi (variable AFS_DATA_DIR, sinon config.json, sinon dossier par défaut).
pub fn configured_data_dir() -> PathBuf {
    if let Some(d) = env_dir("AFS_DATA_DIR") {
        return d;
    }
    match read_config().get("data_dir").and_then(|v| v.as_str()) {
        Some(s) if !s.trim().is_empty() => PathBuf::from(s.trim()),
        _ => default_data_dir(),
    }
}

pub fn save_data_dir(path: &Path) -> std::io::Result<()> {
    let mut cfg = read_config();
    cfg.insert("data_dir".into(), Value::from(path.to_string_lossy().to_string()));
    write_config(&cfg)
}

/// Chemin réseau (UNC « \\serveur\partage » ou lecteur réseau mappé) ?
pub fn is_network_path(p: &Path) -> bool {
    let s = p.to_string_lossy();
    if s.starts_with("\\\\") || s.starts_with("//") {
        return true;
    }
    #[cfg(windows)]
    {
        crate::winapi::is_network_drive(p)
    }
    #[cfg(not(windows))]
    {
        false
    }
}
