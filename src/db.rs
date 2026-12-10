//! Base SQLite : sites, sujets, messages, index plein texte FTS5, file d'attente de la collecte,
//! vocabulaire (recherche approchée) et cache de traduction.
//!
//! Schéma identique à la version Python (une base existante est reprise telle quelle).
//! La base peut être sur un disque réseau : journal classique (pas de WAL), attente des verrous,
//! transactions courtes et verrou « mise à jour en cours » partagé entre les postes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection, ErrorCode, OpenFlags, OptionalExtension};
use serde_json::{json, Map, Value};

use crate::config::default_settings;
use crate::dates::now_iso;
use crate::extract::Vehicle;
use crate::textnorm::index_text;

pub type Row = Map<String, Value>;

pub const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT
);

CREATE TABLE IF NOT EXISTS sites (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL UNIQUE,
    lang TEXT DEFAULT 'auto',
    category TEXT DEFAULT '',
    engine TEXT DEFAULT 'auto',
    access TEXT DEFAULT 'libre',
    access_notes TEXT DEFAULT '',
    username TEXT DEFAULT '',
    password TEXT DEFAULT '',
    cookies TEXT DEFAULT '',
    user_agent TEXT DEFAULT '',
    login_url TEXT DEFAULT '',
    include_rx TEXT DEFAULT '',
    exclude_rx TEXT DEFAULT '',
    start_urls TEXT DEFAULT '',
    max_pages INTEGER,
    delay REAL,
    respect_robots INTEGER DEFAULT 1,
    enabled INTEGER DEFAULT 1,
    verified TEXT DEFAULT '',
    status TEXT DEFAULT 'jamais',
    status_detail TEXT DEFAULT '',
    detected_engine TEXT DEFAULT '',
    last_update TEXT,
    last_duration REAL,
    posts_count INTEGER DEFAULT 0,
    threads_count INTEGER DEFAULT 0,
    created_at TEXT
);

CREATE TABLE IF NOT EXISTS site_state (
    site_id INTEGER PRIMARY KEY REFERENCES sites(id) ON DELETE CASCADE,
    data TEXT
);

CREATE TABLE IF NOT EXISTS forums (
    id INTEGER PRIMARY KEY,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    canon TEXT NOT NULL,
    title TEXT DEFAULT '',
    depth INTEGER DEFAULT 0,
    last_crawled TEXT,
    backfill_url TEXT,
    backfill_done INTEGER DEFAULT 0,
    UNIQUE(site_id, canon)
);

CREATE TABLE IF NOT EXISTS threads (
    id INTEGER PRIMARY KEY,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    canon TEXT NOT NULL,
    title TEXT DEFAULT '',
    forum_name TEXT DEFAULT '',
    created_at TEXT,
    last_post_at TEXT,
    replies INTEGER,
    lang TEXT,
    vehicle_label TEXT,
    vehicle_make TEXT,
    vehicle_model TEXT,
    vehicle_year INTEGER,
    pages_fetched INTEGER DEFAULT 0,
    last_page_url TEXT,
    title_only INTEGER DEFAULT 0,
    listing_sig TEXT,
    fetched_at TEXT,
    UNIQUE(site_id, canon)
);
CREATE INDEX IF NOT EXISTS idx_threads_site ON threads(site_id);

CREATE TABLE IF NOT EXISTS posts (
    id INTEGER PRIMARY KEY,
    thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    site_id INTEGER NOT NULL,
    ext_id TEXT,
    url TEXT,
    position INTEGER,
    author TEXT,
    posted_at TEXT,
    date_raw TEXT,
    content TEXT,
    lang TEXT,
    vehicle_label TEXT,
    vehicle_make TEXT,
    vehicle_model TEXT,
    vehicle_year INTEGER,
    tags TEXT,
    hash TEXT NOT NULL,
    is_title INTEGER DEFAULT 0,
    fetched_at TEXT,
    UNIQUE(thread_id, hash)
);
CREATE INDEX IF NOT EXISTS idx_posts_thread ON posts(thread_id);
CREATE INDEX IF NOT EXISTS idx_posts_site ON posts(site_id);
CREATE INDEX IF NOT EXISTS idx_posts_date ON posts(posted_at);
CREATE INDEX IF NOT EXISTS idx_posts_make ON posts(vehicle_make);

CREATE TABLE IF NOT EXISTS queue (
    id INTEGER PRIMARY KEY,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    canon TEXT NOT NULL,
    kind TEXT NOT NULL,
    meta TEXT,
    priority REAL DEFAULT 0,
    tries INTEGER DEFAULT 0,
    added_at TEXT,
    UNIQUE(site_id, canon, kind)
);

CREATE TABLE IF NOT EXISTS vocab (
    term TEXT PRIMARY KEY,
    df INTEGER DEFAULT 0
);
CREATE TABLE IF NOT EXISTS vocab_tri (
    tri TEXT NOT NULL,
    term TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vocab_tri ON vocab_tri(tri);

CREATE TABLE IF NOT EXISTS translations (
    key TEXT PRIMARY KEY,
    src TEXT,
    tgt TEXT,
    provider TEXT,
    text TEXT,
    created_at TEXT
);

CREATE TABLE IF NOT EXISTS app_lock (
    name TEXT PRIMARY KEY,
    holder TEXT,
    host TEXT,
    started_at TEXT,
    heartbeat INTEGER
);
"#;

const FTS_SCHEMA: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS posts_fts USING fts5(
    title, content, vehicle, tags,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS posts_vocab USING fts5vocab(posts_fts, 'row');
"#;

pub const SITE_FIELDS: [&str; 20] = [
    "name", "url", "lang", "category", "engine", "access", "access_notes", "username", "password", "cookies",
    "user_agent", "login_url", "include_rx", "exclude_rx", "start_urls", "max_pages", "delay", "respect_robots",
    "enabled", "verified",
];

pub static SEED_JSON: &str = include_str!("../assets/data/sites_seed.json");

#[derive(Debug)]
pub enum DbError {
    Sql(rusqlite::Error),
    Invalid(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::Sql(e) => write!(f, "{}", sql_message(e)),
            DbError::Invalid(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for DbError {}

impl From<rusqlite::Error> for DbError {
    fn from(e: rusqlite::Error) -> Self {
        DbError::Sql(e)
    }
}

pub type DbResult<T> = Result<T, DbError>;

fn sql_message(e: &rusqlite::Error) -> String {
    if let rusqlite::Error::SqliteFailure(f, msg) = e {
        match f.code {
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => {
                return "La base de données est occupée (utilisée par un autre poste ?). Réessayez dans un instant."
                    .into()
            }
            ErrorCode::CannotOpen => return "Impossible d'ouvrir la base de données (dossier inaccessible ?).".into(),
            ErrorCode::ReadOnly => return "La base de données est en lecture seule (droits du dossier ?).".into(),
            ErrorCode::DiskFull => return "Disque plein : impossible d'écrire dans la base.".into(),
            ErrorCode::SystemIoFailure => {
                return "Erreur d'accès au fichier de la base (connexion au disque réseau perdue ?).".into()
            }
            ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt => {
                return "Le fichier autoforum.db est endommagé ou n'est pas une base AutoForum.".into()
            }
            _ => {
                if let Some(m) = msg {
                    return m.clone();
                }
            }
        }
    }
    e.to_string()
}

pub fn is_constraint(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if f.code == ErrorCode::ConstraintViolation)
}

/// Valeur JSON -> valeur SQL.
pub fn sql_value(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(*b as i64),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else {
                SqlValue::Real(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

fn json_value(v: rusqlite::types::ValueRef) -> Value {
    use rusqlite::types::ValueRef::*;
    match v {
        Null => Value::Null,
        Integer(i) => Value::from(i),
        Real(f) => serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null),
        Text(t) => Value::from(String::from_utf8_lossy(t).into_owned()),
        Blob(_) => Value::Null,
    }
}

/// Exécute une requête et renvoie les lignes sous forme d'objets JSON (comme dict(row) en Python).
pub fn query_rows(c: &Connection, sql: &str, params: &[SqlValue]) -> rusqlite::Result<Vec<Row>> {
    let mut st = c.prepare_cached(sql)?;
    let names: Vec<String> = st.column_names().into_iter().map(str::to_string).collect();
    let mut rows = st.query(params_from_iter(params.iter()))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let mut m = Map::new();
        for (i, n) in names.iter().enumerate() {
            m.insert(n.clone(), json_value(r.get_ref(i)?));
        }
        out.push(m);
    }
    Ok(out)
}

pub fn s(v: &str) -> SqlValue {
    SqlValue::Text(v.to_string())
}

pub fn i(v: i64) -> SqlValue {
    SqlValue::Integer(v)
}

pub fn opt_s(v: Option<&str>) -> SqlValue {
    match v {
        Some(x) => SqlValue::Text(x.to_string()),
        None => SqlValue::Null,
    }
}

/// Lecture tolérante d'un champ d'une ligne JSON.
pub trait RowExt {
    fn str_of(&self, k: &str) -> &str;
    fn opt_str(&self, k: &str) -> Option<&str>;
    fn i64_of(&self, k: &str) -> i64;
    fn opt_i64(&self, k: &str) -> Option<i64>;
    fn f64_of(&self, k: &str) -> Option<f64>;
    fn bool_of(&self, k: &str) -> bool;
}

impl RowExt for Row {
    fn str_of(&self, k: &str) -> &str {
        self.get(k).and_then(|v| v.as_str()).unwrap_or("")
    }
    fn opt_str(&self, k: &str) -> Option<&str> {
        self.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty())
    }
    fn i64_of(&self, k: &str) -> i64 {
        self.opt_i64(k).unwrap_or(0)
    }
    fn opt_i64(&self, k: &str) -> Option<i64> {
        match self.get(k)? {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
            Value::String(s) => s.trim().parse().ok(),
            Value::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }
    fn f64_of(&self, k: &str) -> Option<f64> {
        match self.get(k)? {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    fn bool_of(&self, k: &str) -> bool {
        match self.get(k) {
            Some(Value::Bool(b)) => *b,
            Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
            Some(Value::String(s)) => matches!(s.to_lowercase().as_str(), "1" | "true" | "on" | "oui" | "yes"),
            _ => false,
        }
    }
}

// ------------------------------------------------------------------ connexions par fil d'exécution

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static LIVE: LazyLock<Mutex<HashSet<u64>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

thread_local! {
    static CONNS: RefCell<HashMap<u64, Rc<Connection>>> = RefCell::new(HashMap::new());
}

fn open_conn(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_URI,
    )?;
    c.busy_timeout(Duration::from_secs(60))?;
    // Disque réseau : pas de WAL (mémoire partagée impossible entre postes), écriture sûre.
    let _: String = c.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0)).unwrap_or_default();
    c.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;")?;
    c.set_prepared_statement_cache_capacity(64);
    Ok(c)
}

pub struct Db {
    pub path: PathBuf,
    id: u64,
    write_lock: Mutex<()>,
}

impl Drop for Db {
    fn drop(&mut self) {
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.id);
        CONNS.with(|c| {
            c.borrow_mut().remove(&self.id);
        });
    }
}

#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
#[derive(Debug, Clone)]
pub struct QueueItem {
    pub id: i64,
    pub url: String,
    pub canon: String,
    pub kind: String,
    pub meta: Value,
    pub priority: f64,
}

/// Message prêt à être indexé.
#[derive(Debug, Clone, Default)]
pub struct PostIn {
    pub ext_id: Option<String>,
    pub url: Option<String>,
    pub position: Option<i64>,
    pub author: Option<String>,
    pub posted_at: Option<String>,
    pub date_raw: Option<String>,
    pub content: String,
    pub lang: Option<String>,
    pub vehicle: Option<Vehicle>,
    pub tags: Vec<(String, Vec<String>)>,
    pub is_title: bool,
    pub hash: Option<String>,
}

impl Db {
    /// Ouvre (ou crée) la base ; le dossier est créé si besoin.
    pub fn open(path: &Path) -> DbResult<Db> {
        if let Some(d) = path.parent() {
            if !d.as_os_str().is_empty() {
                std::fs::create_dir_all(d)
                    .map_err(|e| DbError::Invalid(format!("Impossible de créer le dossier {} : {e}", d.display())))?;
            }
        }
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        LIVE.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
        let db = Db { path: path.to_path_buf(), id, write_lock: Mutex::new(()) };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> DbResult<()> {
        let _g = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.with_conn(|c| {
            c.execute_batch(SCHEMA)?;
            c.execute_batch(FTS_SCHEMA)?;
            c.execute_batch(&format!("PRAGMA user_version={SCHEMA_VERSION}"))?;
            Ok(())
        })
    }

    /// Connexion du fil courant (créée à la demande).
    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> DbResult<T> {
        let conn = CONNS.with(|cell| -> rusqlite::Result<Rc<Connection>> {
            let mut map = cell.borrow_mut();
            {
                let live = LIVE.lock().unwrap_or_else(|e| e.into_inner());
                map.retain(|k, _| live.contains(k));
            }
            if let Some(c) = map.get(&self.id) {
                return Ok(c.clone());
            }
            let c = Rc::new(open_conn(&self.path)?);
            map.insert(self.id, c.clone());
            Ok(c)
        })?;
        Ok(f(&conn)?)
    }

    /// Transaction d'écriture (verrou du processus + BEGIN IMMEDIATE pour les autres postes).
    pub fn write<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> DbResult<T> {
        let _g = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.with_conn(|c| {
            c.execute_batch("BEGIN IMMEDIATE")?;
            match f(c) {
                Ok(v) => match c.execute_batch("COMMIT") {
                    Ok(()) => Ok(v),
                    Err(e) => {
                        let _ = c.execute_batch("ROLLBACK");
                        Err(e)
                    }
                },
                Err(e) => {
                    let _ = c.execute_batch("ROLLBACK");
                    Err(e)
                }
            }
        })
    }

    pub fn query(&self, sql: &str, params: &[SqlValue]) -> DbResult<Vec<Row>> {
        self.with_conn(|c| query_rows(c, sql, params))
    }

    pub fn query_one(&self, sql: &str, params: &[SqlValue]) -> DbResult<Option<Row>> {
        Ok(self.query(sql, params)?.into_iter().next())
    }

    pub fn execute(&self, sql: &str, params: &[SqlValue]) -> DbResult<usize> {
        self.write(|c| c.execute(sql, params_from_iter(params.iter())))
    }

    /// Vérifie que le fichier est lisible (fichier supprimé, disque réseau déconnecté…).
    pub fn ping(&self) -> DbResult<()> {
        self.with_conn(|c| c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(())))
    }

    // ------------------------------------------------------------------ réglages
    pub fn get_settings(&self) -> Row {
        let mut s = default_settings();
        if let Ok(rows) = self.query("SELECT key, value FROM settings", &[]) {
            for r in rows {
                if let (Some(k), Some(v)) = (r.get("key").and_then(|x| x.as_str()), r.get("value").and_then(|x| x.as_str()))
                {
                    if let Ok(j) = serde_json::from_str::<Value>(v) {
                        s.insert(k.to_string(), j);
                    }
                }
            }
        }
        s
    }

    pub fn set_settings(&self, values: &Row) -> DbResult<Row> {
        let defaults = default_settings();
        let mut todo: Vec<(String, String)> = Vec::new();
        for (k, v) in values {
            let Some(default) = defaults.get(k) else { continue };
            let nv: Option<Value> = match default {
                Value::Bool(_) => Some(Value::Bool(match v {
                    Value::Bool(b) => *b,
                    Value::String(s) => matches!(s.to_lowercase().as_str(), "1" | "true" | "on" | "oui" | "yes"),
                    Value::Number(n) => matches!(n.to_string().as_str(), "1"),
                    _ => false,
                })),
                Value::Number(n) if n.is_i64() || n.is_u64() => match v {
                    Value::Number(x) => x.as_i64().or_else(|| x.as_f64().map(|f| f.trunc() as i64)).map(Value::from),
                    Value::String(s) => s.trim().parse::<i64>().ok().map(Value::from),
                    Value::Bool(b) => Some(Value::from(*b as i64)),
                    _ => None,
                },
                Value::Number(_) => match v {
                    Value::Number(x) => x.as_f64().map(Value::from),
                    Value::String(s) => s.trim().replace(',', ".").parse::<f64>().ok().map(Value::from),
                    _ => None,
                },
                _ => Some(Value::from(match v {
                    Value::Null => String::new(),
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })),
            };
            if let Some(nv) = nv {
                todo.push((k.clone(), nv.to_string()));
            }
        }
        self.write(|c| {
            for (k, v) in &todo {
                c.execute(
                    "INSERT INTO settings(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![k, v],
                )?;
            }
            Ok(())
        })?;
        Ok(self.get_settings())
    }

    // ------------------------------------------------------------------ sites
    pub fn list_sites(&self) -> DbResult<Vec<Row>> {
        self.query("SELECT * FROM sites ORDER BY category, name COLLATE NOCASE", &[])
    }

    pub fn get_site(&self, site_id: i64) -> DbResult<Option<Row>> {
        self.query_one("SELECT * FROM sites WHERE id=?", &[i(site_id)])
    }

    pub fn clean_site(data: &Row, partial: bool) -> Result<Row, String> {
        let mut out = Row::new();
        for k in SITE_FIELDS {
            let Some(v) = data.get(k) else { continue };
            let nv = match k {
                "max_pages" => match v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() || s.trim() == "null" => Value::Null,
                    Value::String(s) => Value::from(
                        s.trim().parse::<i64>().map_err(|_| format!("Valeur invalide pour « pages max » : {s}"))?,
                    ),
                    Value::Number(n) => Value::from(n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0)),
                    _ => return Err("Valeur invalide pour « pages max ».".into()),
                },
                "delay" => match v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() || s.trim() == "null" => Value::Null,
                    Value::String(s) => Value::from(
                        s.trim()
                            .replace(',', ".")
                            .parse::<f64>()
                            .map_err(|_| format!("Valeur invalide pour « délai » : {s}"))?,
                    ),
                    Value::Number(n) => Value::from(n.as_f64().unwrap_or(0.0)),
                    _ => return Err("Valeur invalide pour « délai ».".into()),
                },
                "respect_robots" | "enabled" => {
                    let on = match v {
                        Value::Bool(b) => *b,
                        Value::Number(n) => n.to_string() == "1",
                        Value::String(s) => matches!(s.to_lowercase().as_str(), "1" | "true" | "on" | "oui" | "yes"),
                        _ => false,
                    };
                    Value::from(on as i64)
                }
                "start_urls" if v.is_array() => Value::from(
                    v.as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|x| x.as_str())
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n"),
                ),
                "cookies" => Value::from(match v {
                    Value::Null => String::new(),
                    Value::String(s) => s.clone(),
                    o => o.to_string(),
                }),
                _ => Value::from(match v {
                    Value::Null => String::new(),
                    Value::String(s) => s.trim().to_string(),
                    Value::Bool(b) => if *b { "True".into() } else { "False".into() },
                    o => o.to_string(),
                }),
            };
            out.insert(k.to_string(), nv);
        }
        if let Some(u) = out.get("url").and_then(|v| v.as_str()).map(str::to_string) {
            out.insert("url".into(), Value::from(normalize_site_url(&u)));
        }
        for f in ["include_rx", "exclude_rx"] {
            if let Some(rx) = out.get(f).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                if let Err(e) = fancy_regex::Regex::new(rx) {
                    return Err(format!("Expression régulière invalide ({f}) : {e}"));
                }
            }
        }
        if !partial {
            let url = out.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if url.is_empty() {
                return Err("L'adresse (URL) du site est obligatoire.".into());
            }
            if out.get("name").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                let host = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or("");
                let host = host.strip_prefix("www.").unwrap_or(host);
                out.insert("name".into(), Value::from(host));
            }
        }
        Ok(out)
    }

    fn insert_site(c: &Connection, d: &Row) -> rusqlite::Result<i64> {
        let cols: Vec<&String> = d.keys().collect();
        let sql = format!(
            "INSERT INTO sites({}) VALUES({})",
            cols.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(", "),
            vec!["?"; cols.len()].join(", ")
        );
        let vals: Vec<SqlValue> = d.values().map(sql_value).collect();
        c.execute(&sql, params_from_iter(vals.iter()))?;
        Ok(c.last_insert_rowid())
    }

    pub fn add_site(&self, data: &Row) -> DbResult<i64> {
        let mut d = Self::clean_site(data, false).map_err(DbError::Invalid)?;
        d.entry("created_at".to_string()).or_insert_with(|| Value::from(now_iso()));
        let url = d["url"].as_str().unwrap_or("").to_string();
        let r = self.write(|c| {
            let exists: Option<i64> =
                c.query_row("SELECT 1 FROM sites WHERE url=?", [&url], |r| r.get(0)).optional()?;
            if exists.is_some() {
                return Ok(None);
            }
            Ok(Some(Self::insert_site(c, &d)?))
        })?;
        r.ok_or_else(|| DbError::Invalid("Ce site est déjà dans la liste.".into()))
    }

    pub fn update_site(&self, site_id: i64, data: &Row) -> DbResult<()> {
        let mut d = Self::clean_site(data, true).map_err(DbError::Invalid)?;
        // mot de passe / cookies : une valeur vide signifie « ne pas changer », sauf effacement demandé
        for secret in ["password", "cookies"] {
            if d.get(secret).and_then(|v| v.as_str()) == Some("") {
                let clear = data.get(&format!("clear_{secret}")).map(|v| match v {
                    Value::Bool(b) => *b,
                    Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
                    Value::String(s) => !s.is_empty(),
                    _ => false,
                });
                if !clear.unwrap_or(false) {
                    d.remove(secret);
                }
            }
        }
        if d.is_empty() {
            return Ok(());
        }
        let conflict = self.write(|c| {
            if let Some(u) = d.get("url").and_then(|v| v.as_str()) {
                let other: Option<i64> = c
                    .query_row("SELECT id FROM sites WHERE url=? AND id<>?", params![u, site_id], |r| r.get(0))
                    .optional()?;
                if other.is_some() {
                    return Ok(true);
                }
            }
            let sql = format!(
                "UPDATE sites SET {} WHERE id=?",
                d.keys().map(|k| format!("{k}=?")).collect::<Vec<_>>().join(", ")
            );
            let mut vals: Vec<SqlValue> = d.values().map(sql_value).collect();
            vals.push(i(site_id));
            c.execute(&sql, params_from_iter(vals.iter()))?;
            Ok(false)
        })?;
        if conflict {
            return Err(DbError::Invalid("Un autre site utilise déjà cette adresse.".into()));
        }
        Ok(())
    }

    fn purge_site(c: &Connection, site_id: i64) -> rusqlite::Result<()> {
        c.execute("DELETE FROM posts_fts WHERE rowid IN (SELECT id FROM posts WHERE site_id=?)", [site_id])?;
        c.execute("DELETE FROM posts WHERE site_id=?", [site_id])?;
        c.execute("DELETE FROM threads WHERE site_id=?", [site_id])?;
        c.execute("DELETE FROM forums WHERE site_id=?", [site_id])?;
        c.execute("DELETE FROM queue WHERE site_id=?", [site_id])?;
        c.execute("DELETE FROM site_state WHERE site_id=?", [site_id])?;
        Ok(())
    }

    pub fn delete_site(&self, site_id: i64) -> DbResult<()> {
        self.write(|c| {
            Self::purge_site(c, site_id)?;
            c.execute("DELETE FROM sites WHERE id=?", [site_id])?;
            Ok(())
        })
    }

    pub fn clear_site_data(&self, site_id: i64) -> DbResult<()> {
        self.write(|c| {
            Self::purge_site(c, site_id)?;
            c.execute(
                "UPDATE sites SET posts_count=0, threads_count=0, status='jamais', status_detail='', last_update=NULL WHERE id=?",
                [site_id],
            )?;
            Ok(())
        })
    }

    /// Ajoute les sites de la liste fournie avec l'application (ceux déjà présents sont ignorés).
    pub fn import_seed(&self) -> DbResult<usize> {
        let seed: Value = serde_json::from_str(SEED_JSON).unwrap_or(Value::Null);
        let list = match &seed {
            Value::Array(a) => a.clone(),
            Value::Object(o) => o.get("sites").and_then(|v| v.as_array()).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        let existing: HashSet<String> = self
            .query("SELECT url FROM sites", &[])?
            .into_iter()
            .filter_map(|r| r.get("url").and_then(|v| v.as_str()).map(str::to_string))
            .collect();
        let mut rows = Vec::new();
        let mut seen = existing;
        for sv in list {
            let Some(so) = sv.as_object() else { continue };
            let g = |k: &str, d: &str| so.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string();
            let access = g("access", "libre");
            let mut data = Row::new();
            data.insert("name".into(), so.get("name").cloned().unwrap_or(Value::Null));
            data.insert("url".into(), so.get("url").cloned().unwrap_or(Value::Null));
            data.insert("lang".into(), Value::from(g("lang", "auto")));
            data.insert("category".into(), Value::from(g("category", "")));
            data.insert("engine".into(), Value::from(g("engine", "auto")));
            data.insert("access".into(), Value::from(access.clone()));
            data.insert("access_notes".into(), Value::from(g("access_notes", "")));
            data.insert("verified".into(), Value::from(g("verified", "")));
            data.insert("include_rx".into(), Value::from(g("include", "")));
            data.insert("start_urls".into(), so.get("start_urls").cloned().unwrap_or(json!([])));
            // « compte » : actif (partie publique indexée) ; anti-robot et réservé aux pros : désactivés
            data.insert(
                "enabled".into(),
                Value::from(matches!(access.as_str(), "libre" | "api" | "compte") as i64),
            );
            let Ok(mut d) = Self::clean_site(&data, false) else { continue };
            let url = d["url"].as_str().unwrap_or("").to_string();
            if seen.contains(&url) {
                continue;
            }
            d.insert("created_at".into(), Value::from(now_iso()));
            seen.insert(url);
            rows.push(d);
        }
        let n = rows.len();
        self.write(|c| {
            for d in &rows {
                Self::insert_site(c, d)?;
            }
            Ok(())
        })?;
        Ok(n)
    }

    pub fn set_site_status(&self, site_id: i64, status: &str, detail: &str, extra: &[(&str, SqlValue)]) -> DbResult<()> {
        let detail: String = detail.chars().take(500).collect();
        let mut cols = vec!["status".to_string(), "status_detail".to_string()];
        let mut vals = vec![s(status), SqlValue::Text(detail)];
        for (k, v) in extra {
            cols.push(k.to_string());
            vals.push(v.clone());
        }
        vals.push(i(site_id));
        let sql = format!(
            "UPDATE sites SET {} WHERE id=?",
            cols.iter().map(|k| format!("{k}=?")).collect::<Vec<_>>().join(", ")
        );
        self.write(|c| c.execute(&sql, params_from_iter(vals.iter())).map(|_| ()))
    }

    pub fn refresh_site_counts(&self, site_id: Option<i64>) -> DbResult<()> {
        let base = "UPDATE sites SET posts_count=(SELECT COUNT(*) FROM posts p WHERE p.site_id=sites.id), \
                    threads_count=(SELECT COUNT(*) FROM threads t WHERE t.site_id=sites.id)";
        self.write(|c| {
            match site_id {
                Some(id) => c.execute(&format!("{base} WHERE id=?"), [id])?,
                None => c.execute(base, [])?,
            };
            Ok(())
        })
    }

    pub fn get_state(&self, site_id: i64) -> Row {
        self.query_one("SELECT data FROM site_state WHERE site_id=?", &[i(site_id)])
            .ok()
            .flatten()
            .and_then(|r| r.get("data").and_then(|v| v.as_str()).and_then(|s| serde_json::from_str::<Value>(s).ok()))
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    pub fn set_state(&self, site_id: i64, data: &Row) -> DbResult<()> {
        let j = Value::Object(data.clone()).to_string();
        self.execute(
            "INSERT INTO site_state(site_id, data) VALUES(?, ?) ON CONFLICT(site_id) DO UPDATE SET data=excluded.data",
            &[i(site_id), SqlValue::Text(j)],
        )
        .map(|_| ())
    }

    // ------------------------------------------------------------------ forums / file d'attente
    pub fn upsert_forum(&self, site_id: i64, url: &str, canon: &str, title: &str, depth: i64) -> DbResult<()> {
        self.execute(
            "INSERT INTO forums(site_id, url, canon, title, depth) VALUES(?,?,?,?,?) \
             ON CONFLICT(site_id, canon) DO UPDATE SET title=CASE WHEN excluded.title<>'' \
             THEN excluded.title ELSE forums.title END, depth=MIN(forums.depth, excluded.depth)",
            &[i(site_id), s(url), s(canon), s(title), i(depth)],
        )
        .map(|_| ())
    }

    pub fn forums_to_crawl(&self, site_id: i64, limit: i64) -> DbResult<Vec<Row>> {
        self.query(
            "SELECT * FROM forums WHERE site_id=? ORDER BY (last_crawled IS NOT NULL), last_crawled, depth LIMIT ?",
            &[i(site_id), i(limit)],
        )
    }

    pub fn mark_forum(&self, forum_id: i64, backfill_url: Option<Option<&str>>, backfill_done: Option<bool>) -> DbResult<()> {
        let mut cols = vec!["last_crawled"];
        let mut vals = vec![SqlValue::Text(now_iso())];
        if let Some(b) = backfill_url {
            cols.push("backfill_url");
            vals.push(opt_s(b));
        }
        if let Some(d) = backfill_done {
            cols.push("backfill_done");
            vals.push(i(d as i64));
        }
        vals.push(i(forum_id));
        let sql = format!(
            "UPDATE forums SET {} WHERE id=?",
            cols.iter().map(|k| format!("{k}=?")).collect::<Vec<_>>().join(", ")
        );
        self.execute(&sql, &vals).map(|_| ())
    }

    /// items : (url, canon, kind, meta, priority)
    pub fn enqueue(&self, site_id: i64, items: &[(String, String, String, Value, f64)]) -> DbResult<()> {
        if items.is_empty() {
            return Ok(());
        }
        let now = now_iso();
        self.write(|c| {
            let mut st = c.prepare_cached(
                "INSERT INTO queue(site_id, url, canon, kind, meta, priority, added_at) VALUES(?,?,?,?,?,?,?) \
                 ON CONFLICT(site_id, canon, kind) DO UPDATE SET meta=excluded.meta, url=excluded.url, \
                 priority=MAX(queue.priority, excluded.priority)",
            )?;
            for (u, cn, k, m, p) in items {
                let meta = if m.is_null() { "{}".to_string() } else { m.to_string() };
                st.execute(params![site_id, u, cn, k, meta, p, now])?;
            }
            Ok(())
        })
    }

    pub fn dequeue(&self, site_id: i64, kind: &str, limit: i64) -> DbResult<Vec<QueueItem>> {
        let rows = self.query(
            "SELECT * FROM queue WHERE site_id=? AND kind=? AND tries<3 ORDER BY priority DESC, id LIMIT ?",
            &[i(site_id), s(kind), i(limit)],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| QueueItem {
                id: r.i64_of("id"),
                url: r.str_of("url").to_string(),
                canon: r.str_of("canon").to_string(),
                kind: r.str_of("kind").to_string(),
                meta: serde_json::from_str(r.str_of("meta")).unwrap_or(json!({})),
                priority: r.f64_of("priority").unwrap_or(0.0),
            })
            .collect())
    }

    pub fn queue_done(&self, queue_id: i64) -> DbResult<()> {
        self.execute("DELETE FROM queue WHERE id=?", &[i(queue_id)]).map(|_| ())
    }

    pub fn queue_failed(&self, queue_id: i64) -> DbResult<()> {
        self.execute("UPDATE queue SET tries=tries+1 WHERE id=?", &[i(queue_id)]).map(|_| ())
    }

    pub fn requeue(&self, queue_id: i64, meta: &Value, priority: f64) -> DbResult<()> {
        self.execute(
            "UPDATE queue SET meta=?, priority=?, tries=0 WHERE id=?",
            &[SqlValue::Text(meta.to_string()), SqlValue::Real(priority), i(queue_id)],
        )
        .map(|_| ())
    }

    pub fn queue_size(&self, site_id: i64) -> DbResult<i64> {
        Ok(self
            .query_one("SELECT COUNT(*) n FROM queue WHERE site_id=? AND tries<3", &[i(site_id)])?
            .map(|r| r.i64_of("n"))
            .unwrap_or(0))
    }

    // ------------------------------------------------------------------ sujets / messages
    pub fn get_thread(&self, site_id: i64, canon: &str) -> DbResult<Option<Row>> {
        self.query_one("SELECT * FROM threads WHERE site_id=? AND canon=?", &[i(site_id), s(canon)])
    }

    pub fn upsert_thread(&self, site_id: i64, canon: &str, data: &Row) -> DbResult<i64> {
        const COLS: [&str; 16] = [
            "url", "title", "forum_name", "created_at", "last_post_at", "replies", "lang", "vehicle_label",
            "vehicle_make", "vehicle_model", "vehicle_year", "pages_fetched", "last_page_url", "title_only",
            "listing_sig", "fetched_at",
        ];
        let mut d: Vec<(&str, SqlValue)> = Vec::new();
        for k in COLS {
            if let Some(v) = data.get(k) {
                d.push((k, sql_value(v)));
            }
        }
        self.write(|c| {
            let row: Option<i64> = c
                .query_row("SELECT id FROM threads WHERE site_id=? AND canon=?", params![site_id, canon], |r| r.get(0))
                .optional()?;
            if let Some(tid) = row {
                if !d.is_empty() {
                    let sql = format!(
                        "UPDATE threads SET {} WHERE id=?",
                        d.iter().map(|(k, _)| format!("{k}=?")).collect::<Vec<_>>().join(", ")
                    );
                    let mut vals: Vec<SqlValue> = d.iter().map(|(_, v)| v.clone()).collect();
                    vals.push(i(tid));
                    c.execute(&sql, params_from_iter(vals.iter()))?;
                }
                Ok(tid)
            } else {
                if !d.iter().any(|(k, _)| *k == "url") {
                    d.insert(0, ("url", s(canon)));
                }
                let mut keys = vec!["site_id", "canon"];
                keys.extend(d.iter().map(|(k, _)| *k));
                let mut vals = vec![i(site_id), s(canon)];
                vals.extend(d.iter().map(|(_, v)| v.clone()));
                let sql = format!(
                    "INSERT INTO threads({}) VALUES({})",
                    keys.join(", "),
                    vec!["?"; keys.len()].join(", ")
                );
                c.execute(&sql, params_from_iter(vals.iter()))?;
                Ok(c.last_insert_rowid())
            }
        })
    }

    pub fn thread_post_count(&self, thread_id: i64) -> DbResult<i64> {
        Ok(self
            .query_one("SELECT COUNT(*) n FROM posts WHERE thread_id=? AND is_title=0", &[i(thread_id)])?
            .map(|r| r.i64_of("n"))
            .unwrap_or(0))
    }

    /// Enregistre et indexe des messages ; renvoie le nombre de nouveaux messages.
    pub fn insert_posts(&self, thread_id: i64, site_id: i64, posts: &[PostIn], title: &str) -> DbResult<usize> {
        let now = now_iso();
        let title_idx = index_text(title);
        // préparation hors verrou (normalisation coûteuse)
        let prepared: Vec<(String, String, String, String, String)> = posts
            .iter()
            .map(|p| {
                let h = p.hash.clone().unwrap_or_else(|| {
                    post_hash(p.ext_id.as_deref(), p.author.as_deref(), &p.content, p.is_title)
                });
                let mut tags = Map::new();
                for (k, v) in &p.tags {
                    tags.insert(k.clone(), Value::from(v.clone()));
                }
                let tag_text = p.tags.iter().flat_map(|(_, v)| v.iter().cloned()).collect::<Vec<_>>().join(" ");
                let vehicle_text = match &p.vehicle {
                    Some(v) => [Some(v.label.as_str()), Some(v.make.as_str()), v.model.as_deref(), v.engine.as_deref()]
                        .into_iter()
                        .flatten()
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                    None => String::new(),
                };
                (h, Value::Object(tags).to_string(), index_text(&p.content), index_text(&vehicle_text), index_text(&tag_text))
            })
            .collect();
        self.write(|c| {
            let mut new = 0usize;
            if posts.iter().any(|p| !p.is_title) {
                // un vrai contenu remplace l'éventuel enregistrement « titre seul »
                let old: Vec<i64> = {
                    let mut st = c.prepare_cached("SELECT id FROM posts WHERE thread_id=? AND is_title=1")?;
                    let r = st.query_map([thread_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
                    r
                };
                for o in old {
                    c.execute("DELETE FROM posts_fts WHERE rowid=?", [o])?;
                    c.execute("DELETE FROM posts WHERE id=?", [o])?;
                }
            }
            for (p, (h, tags_json, content_idx, veh_idx, tags_idx)) in posts.iter().zip(prepared.iter()) {
                let v = p.vehicle.as_ref();
                let res = c.execute(
                    "INSERT INTO posts(thread_id, site_id, ext_id, url, position, author, posted_at, date_raw, \
                     content, lang, vehicle_label, vehicle_make, vehicle_model, vehicle_year, tags, hash, \
                     is_title, fetched_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    params![
                        thread_id,
                        site_id,
                        p.ext_id,
                        p.url,
                        p.position,
                        p.author,
                        p.posted_at,
                        p.date_raw,
                        p.content,
                        p.lang,
                        v.map(|x| x.label.clone()),
                        v.map(|x| x.make.clone()),
                        v.and_then(|x| x.model.clone()),
                        v.and_then(|x| x.year.clone()),
                        tags_json,
                        h,
                        p.is_title as i64,
                        now
                    ],
                );
                match res {
                    Ok(_) => {}
                    Err(e) if is_constraint(&e) => continue,
                    Err(e) => return Err(e),
                }
                let pid = c.last_insert_rowid();
                c.execute(
                    "INSERT INTO posts_fts(rowid, title, content, vehicle, tags) VALUES(?,?,?,?,?)",
                    params![pid, title_idx, content_idx, veh_idx, tags_idx],
                )?;
                new += 1;
            }
            Ok(new)
        })
    }

    /// Si le titre d'un sujet change, réindexe la colonne titre de ses messages.
    pub fn update_thread_title_fts(&self, thread_id: i64, title: &str) -> DbResult<()> {
        let t = index_text(title);
        self.write(|c| {
            let rows: Vec<(i64, Option<String>, Option<String>, Option<String>)> = {
                let mut st = c.prepare(
                    "SELECT p.id, f.content, f.vehicle, f.tags FROM posts p JOIN posts_fts f ON f.rowid=p.id WHERE p.thread_id=?",
                )?;
                let r = st
                    .query_map([thread_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                r
            };
            for (id, content, vehicle, tags) in rows {
                c.execute("DELETE FROM posts_fts WHERE rowid=?", [id])?;
                c.execute(
                    "INSERT INTO posts_fts(rowid, title, content, vehicle, tags) VALUES(?,?,?,?,?)",
                    params![id, t, content, vehicle, tags],
                )?;
            }
            Ok(())
        })
    }

    // ------------------------------------------------------------------ statistiques
    pub fn stats(&self) -> DbResult<Row> {
        let mut out = self
            .query_one(
                "SELECT (SELECT COUNT(*) FROM sites) sites, (SELECT COUNT(*) FROM sites WHERE enabled=1) sites_enabled, \
                 (SELECT COUNT(*) FROM threads) threads, (SELECT COUNT(*) FROM posts) posts, \
                 (SELECT MAX(last_update) FROM sites) last_update",
                &[],
            )?
            .unwrap_or_default();
        let langs = self.query(
            "SELECT lang, COUNT(*) n FROM posts WHERE lang IS NOT NULL GROUP BY lang ORDER BY n DESC",
            &[],
        )?;
        out.insert("languages".into(), Value::Array(langs.into_iter().map(Value::Object).collect()));
        Ok(out)
    }

    pub fn content_languages(&self, limit: i64) -> Vec<String> {
        let get = |sql: &str| -> Vec<String> {
            self.query(sql, &[i(limit)])
                .unwrap_or_default()
                .into_iter()
                .filter_map(|r| r.get("lang").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        };
        let langs = get(
            "SELECT lang, COUNT(*) n FROM posts WHERE lang IS NOT NULL AND lang<>'' GROUP BY lang ORDER BY n DESC LIMIT ?",
        );
        if !langs.is_empty() {
            return langs;
        }
        // base vide : langues déclarées pour les sites actifs
        get("SELECT lang, COUNT(*) n FROM sites WHERE enabled=1 AND lang NOT IN ('', 'auto') GROUP BY lang ORDER BY n DESC LIMIT ?")
    }

    // ------------------------------------------------------------------ vocabulaire (fautes de frappe)
    /// Met à jour le vocabulaire (mots de 4 à 24 lettres) et l'index de trigrammes.
    pub fn refresh_vocab(&self, min_df: i64) -> DbResult<Value> {
        let t0 = Instant::now();
        let (new_n, upd_n) = self.write(|c| {
            let rows: Vec<(String, i64)> = {
                let mut st = c.prepare("SELECT term, doc FROM posts_vocab WHERE doc>=? AND length(term) BETWEEN 4 AND 24")?;
                let r = st.query_map([min_df], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
                r
            };
            let known: HashMap<String, i64> = {
                let mut st = c.prepare("SELECT term, df FROM vocab")?;
                let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<HashMap<_, _>>>()?;
                r
            };
            let mut new_terms = Vec::new();
            let mut upd = Vec::new();
            for (t, doc) in rows {
                if !t.chars().all(|ch| ch.is_alphabetic()) || t.is_empty() {
                    continue;
                }
                match known.get(&t) {
                    Some(&df) => {
                        if df != doc {
                            upd.push((doc, t));
                        }
                    }
                    None => new_terms.push((t, doc)),
                }
            }
            {
                let mut ins = c.prepare("INSERT OR IGNORE INTO vocab(term, df) VALUES(?, ?)")?;
                for (t, d) in &new_terms {
                    ins.execute(params![t, d])?;
                }
                let mut up = c.prepare("UPDATE vocab SET df=? WHERE term=?")?;
                for (d, t) in &upd {
                    up.execute(params![d, t])?;
                }
                let mut tri = c.prepare("INSERT INTO vocab_tri(tri, term) VALUES(?, ?)")?;
                for (t, _) in &new_terms {
                    for g in trigrams(t) {
                        tri.execute(params![g, t])?;
                    }
                }
            }
            Ok((new_terms.len(), upd.len()))
        })?;
        Ok(json!({"new": new_n, "updated": upd_n, "seconds": (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0}))
    }

    // ------------------------------------------------------------------ cache de traduction
    pub fn get_translation(&self, key: &str) -> Option<(String, String)> {
        self.query_one("SELECT text, provider FROM translations WHERE key=?", &[s(key)])
            .ok()
            .flatten()
            .map(|r| (r.str_of("text").to_string(), r.str_of("provider").to_string()))
    }

    pub fn put_translation(&self, key: &str, src: &str, tgt: &str, provider: &str, text: &str) {
        let _ = self.execute(
            "INSERT OR REPLACE INTO translations(key, src, tgt, provider, text, created_at) VALUES(?,?,?,?,?,?)",
            &[s(key), s(src), s(tgt), s(provider), s(text), SqlValue::Text(now_iso())],
        );
    }

    // ------------------------------------------------------------------ verrou « MAJ en cours » (multi-postes)
    /// Prend le verrou de mise à jour ; échoue si un autre poste le détient (battement < 3 min).
    pub fn acquire_update_lock(&self, holder: &str, host: &str) -> DbResult<Result<(), String>> {
        let now = unix_now();
        self.write(|c| {
            let cur: Option<(String, String, i64)> = c
                .query_row("SELECT holder, host, heartbeat FROM app_lock WHERE name='update'", [], |r| {
                    Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, Option<i64>>(2)?.unwrap_or(0)))
                })
                .optional()?;
            if let Some((h, hostname, hb)) = cur {
                if h != holder && now - hb < 180 {
                    return Ok(Err(format!(
                        "Une mise à jour est déjà en cours sur le poste « {hostname} ». Attendez qu'elle se termine."
                    )));
                }
            }
            c.execute(
                "INSERT INTO app_lock(name, holder, host, started_at, heartbeat) VALUES('update', ?, ?, ?, ?) \
                 ON CONFLICT(name) DO UPDATE SET holder=excluded.holder, host=excluded.host, \
                 started_at=excluded.started_at, heartbeat=excluded.heartbeat",
                params![holder, host, now_iso(), now],
            )?;
            Ok(Ok(()))
        })
    }

    pub fn heartbeat_update_lock(&self, holder: &str) {
        let _ = self.execute(
            "UPDATE app_lock SET heartbeat=? WHERE name='update' AND holder=?",
            &[i(unix_now()), s(holder)],
        );
    }

    pub fn release_update_lock(&self, holder: &str) {
        let _ = self.execute("DELETE FROM app_lock WHERE name='update' AND holder=?", &[s(holder)]);
    }

    /// Mise à jour en cours sur un autre poste : nom du poste.
    pub fn remote_update(&self, holder: &str) -> Option<String> {
        let r = self
            .query_one("SELECT holder, host, heartbeat FROM app_lock WHERE name='update'", &[])
            .ok()
            .flatten()?;
        if r.str_of("holder") != holder && unix_now() - r.i64_of("heartbeat") < 180 {
            Some(r.str_of("host").to_string())
        } else {
            None
        }
    }
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn trigrams(term: &str) -> HashSet<String> {
    let t: Vec<char> = format!("^{term}$").chars().collect();
    (0..t.len().saturating_sub(2)).map(|k| t[k..k + 3].iter().collect()).collect()
}

// `\s` de Python inclut aussi les séparateurs \x1c-\x1f : même empreinte que la version Python.
static WS_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[\s\x1c-\x1f]+").unwrap());

pub fn post_hash(ext_id: Option<&str>, author: Option<&str>, content: &str, is_title: bool) -> String {
    let norm = WS_RE.replace_all(content, " ");
    let norm = crate::textnorm::take_chars(&norm, 4000);
    let base = format!(
        "{}{}|{}|{}",
        if is_title { "T|" } else { "" },
        ext_id.unwrap_or(""),
        author.unwrap_or(""),
        norm
    );
    sha1_smol::Sha1::from(base.as_bytes()).digest().to_string()
}

pub fn normalize_site_url(url: &str) -> String {
    let u = url.trim();
    let lower = u.to_ascii_lowercase();
    if !u.is_empty() && !(lower.starts_with("http://") || lower.starts_with("https://")) {
        format!("https://{u}")
    } else {
        u.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_matches_python() {
        // valeurs calculées avec la version Python (compatibilité des bases existantes)
        assert_eq!(post_hash(Some("12"), Some("bob"), "Bonjour  le\n monde", false), "d4373e438b92479a64010c61022654d1c05eb848");
        assert_eq!(post_hash(None, None, "Message é à ü 😀", true), "d697385c900a8f14bd7f98e1fff50394d9345946");
        let mut t: Vec<String> = trigrams("demarreur").into_iter().collect();
        t.sort();
        assert_eq!(t, vec!["^de", "arr", "dem", "ema", "eur", "mar", "reu", "rre", "ur$"]);
        assert_eq!(normalize_site_url("forum.test/x"), "https://forum.test/x");
    }
}
