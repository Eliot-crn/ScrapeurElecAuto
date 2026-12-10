//! État de l'application : dossier des données (local ou disque réseau), services ouverts sur sa base, et
//! présence des fenêtres de l'interface (l'application se ferme quand plus aucune n'est ouverte).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use crate::applog;
use crate::collect::runner::{host_name, UpdateManager};
use crate::config::{self, DB_FILE};
use crate::db::Db;
use crate::search::SearchEngine;
use crate::translate::Translator;

/// Fenêtre considérée comme fermée sans signe de vie depuis ce délai (les onglets en arrière-plan sont ralentis).
const CLIENT_TIMEOUT: Duration = Duration::from_secs(150);
/// Délai avant fermeture quand la dernière fenêtre est fermée (laisse le temps d'un rechargement de la page).
const EXIT_GRACE: Duration = Duration::from_secs(20);
/// Fermeture si aucune fenêtre ne s'est jamais connectée (navigateur introuvable…).
const NEVER_CONNECTED: Duration = Duration::from_secs(600);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read<T: Clone>(m: &RwLock<T>) -> T {
    m.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn write<T>(m: &RwLock<T>, v: T) {
    *m.write().unwrap_or_else(|e| e.into_inner()) = v;
}

pub fn display(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// Message d'erreur système lisible (sans le code numérique).
pub fn io_msg(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        NotFound => "chemin introuvable".into(),
        PermissionDenied => "accès refusé (droits insuffisants)".into(),
        AlreadyExists => "existe déjà".into(),
        _ => e.to_string(),
    }
}

/// Services ouverts sur la base d'un dossier des données.
pub struct Services {
    pub dir: PathBuf,
    pub db: Arc<Db>,
    pub translator: Arc<Translator>,
    pub engine: SearchEngine,
    pub updates: UpdateManager,
    pub filters_cache: Mutex<Option<(String, Value)>>,
}

impl Services {
    /// Ouvre la base du dossier `dir`. Avec `create`, le dossier et une base neuve (liste des forums préchargée)
    /// sont créés si besoin ; sinon la base doit déjà exister.
    pub fn open(dir: &Path, create: bool) -> Result<Services, String> {
        let file = dir.join(DB_FILE);
        let existed = file.is_file();
        if !existed && !create {
            if !dir.is_dir() {
                return Err(format!(
                    "Dossier introuvable : {} (disque réseau déconnecté ou chemin modifié ?)",
                    dir.display()
                ));
            }
            return Err(format!("La base {DB_FILE} est introuvable dans le dossier {}.", dir.display()));
        }
        if !existed {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("Impossible de créer le dossier {} : {}", dir.display(), io_msg(&e)))?;
        }
        let db = Arc::new(Db::open(&file).map_err(|e| e.to_string())?);
        db.ping().map_err(|e| e.to_string())?;
        if !existed {
            db.import_seed().map_err(|e| e.to_string())?;
        }
        let translator = Arc::new(Translator::new(db.clone()));
        let engine = SearchEngine::new(db.clone(), Some(translator.clone()));
        let updates = UpdateManager::new(db.clone());
        Ok(Services { dir: dir.to_path_buf(), db, translator, engine, updates, filters_cache: Mutex::new(None) })
    }
}

/// Origine du dossier des données utilisé.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DirSource {
    /// option --data-dir
    Cli,
    /// variable d'environnement AFS_DATA_DIR
    Env,
    /// choisi dans l'application (config.json)
    Config,
    /// dossier local par défaut
    Default,
}

impl DirSource {
    fn as_str(self) -> &'static str {
        match self {
            DirSource::Cli => "cli",
            DirSource::Env => "env",
            DirSource::Config => "config",
            DirSource::Default => "default",
        }
    }
    /// Base créée automatiquement si absente (pas pour un dossier choisi, qui peut être un disque déconnecté).
    fn creates(self) -> bool {
        matches!(self, DirSource::Cli | DirSource::Default)
    }
}

/// Dossier des données à utiliser au démarrage.
pub fn startup_dir(cli: Option<PathBuf>) -> (PathBuf, DirSource) {
    if let Some(d) = cli {
        return (d, DirSource::Cli);
    }
    if let Some(d) = std::env::var_os("AFS_DATA_DIR").filter(|v| !v.is_empty()) {
        return (PathBuf::from(d), DirSource::Env);
    }
    match config::read_config().get("data_dir").and_then(|v| v.as_str()).map(str::trim) {
        Some(s) if !s.is_empty() => (PathBuf::from(s), DirSource::Config),
        _ => (config::default_data_dir(), DirSource::Default),
    }
}

#[derive(Default)]
struct Presence {
    clients: HashMap<String, Instant>,
    empty_since: Option<Instant>,
    ever: bool,
}

pub struct App {
    services: RwLock<Option<Arc<Services>>>,
    dir: RwLock<PathBuf>,
    source: RwLock<DirSource>,
    error: RwLock<String>,
    switching: Mutex<()>,
    presence: Mutex<Presence>,
    remote: RwLock<Option<String>>,
    started: Instant,
    pub quit: AtomicBool,
}

impl App {
    pub fn new(dir: PathBuf, source: DirSource) -> App {
        let app = App {
            services: RwLock::new(None),
            dir: RwLock::new(dir.clone()),
            source: RwLock::new(source),
            error: RwLock::new(String::new()),
            switching: Mutex::new(()),
            presence: Mutex::new(Presence::default()),
            remote: RwLock::new(None),
            started: Instant::now(),
            quit: AtomicBool::new(false),
        };
        match Services::open(&dir, source.creates()) {
            Ok(s) => {
                applog::info(&format!("Dossier des données : {}", dir.display()));
                write(&app.services, Some(Arc::new(s)));
            }
            Err(e) => {
                applog::error(&format!("Dossier des données inaccessible : {e}"));
                write(&app.error, e);
            }
        }
        app
    }

    /// Services de la base courante, ou message expliquant pourquoi elle est inaccessible.
    pub fn services(&self) -> Result<Arc<Services>, String> {
        read(&self.services).ok_or_else(|| {
            let e = read(&self.error);
            if e.is_empty() {
                "Base de données inaccessible.".into()
            } else {
                e
            }
        })
    }

    pub fn data_ok(&self) -> bool {
        read(&self.services).is_some() && read(&self.error).is_empty()
    }

    /// Erreur d'accès à la base constatée pendant une requête (disque réseau perdu…).
    pub fn note_data_error(&self, msg: &str) {
        write(&self.error, msg.to_string());
    }

    pub fn update_running(&self) -> bool {
        read(&self.services).is_some_and(|s| s.updates.running())
    }

    // ------------------------------------------------------------------ MAJ sur un autre poste
    /// Relit dans la base partagée si un autre poste met à jour (appelé régulièrement par un fil dédié, pour que
    /// les signes de vie de l'interface ne touchent jamais au disque réseau).
    pub fn refresh_remote(&self) {
        let v = read(&self.services).filter(|s| !s.updates.running()).and_then(|s| s.updates.remote_message());
        write(&self.remote, v);
    }

    pub fn remote(&self) -> Option<String> {
        read(&self.remote)
    }

    // ------------------------------------------------------------------ dossier des données
    pub fn info(&self) -> Value {
        let dir = read(&self.dir);
        let source = *self.source.read().unwrap_or_else(|e| e.into_inner());
        let svc = read(&self.services);
        let default = config::default_data_dir();
        let file = dir.join(DB_FILE);
        let mut v = json!({
            "path": display(&dir),
            "source": source.as_str(),
            "default_path": display(&default),
            "is_default": same_path(&dir, &default),
            "network": config::is_network_path(&dir),
            "unc": unc_of(&dir),
            "exists": dir.is_dir(),
            "ok": svc.is_some() && read(&self.error).is_empty(),
            "error": read(&self.error),
            "db_file": display(&file),
            "db_size": file.metadata().map(|m| m.len()).unwrap_or(0),
            "env_override": std::env::var_os("AFS_DATA_DIR").is_some_and(|v| !v.is_empty()),
            "host": host_name(),
            "log_file": crate::applog::path().map(|p| display(&p)).unwrap_or_default(),
            "stats": Value::Null,
            "remote": self.remote(),
            "warnings": [],
        });
        if let Some(s) = svc {
            if let Ok(st) = s.db.stats() {
                v["stats"] = json!({"sites": st.get("sites"), "sites_enabled": st.get("sites_enabled"),
                                    "threads": st.get("threads"), "posts": st.get("posts"),
                                    "last_update": st.get("last_update")});
            }
        }
        v
    }

    /// Vérifie un dossier proposé par l'utilisateur (sans rien modifier).
    pub fn check(&self, raw: &str) -> Value {
        let mut out = check_dir(raw);
        if let Some(p) = out.get("exists").and(out["path"].as_str()).map(PathBuf::from) {
            out["same"] = json!(same_path(&p, &read(&self.dir)) && read(&self.services).is_some());
        }
        out
    }
}

/// Vérifie un dossier des données proposé, sans rien modifier : chemin complet, dossier accessible (ou à créer
/// sous un dossier existant), droit d'écriture, base existante lisible, lecteur réseau.
pub fn check_dir(raw: &str) -> Value {
    let p = match clean_path(raw) {
        Ok(p) => p,
        Err(e) => return json!({"ok": false, "path": raw.trim(), "error": e, "warnings": []}),
    };
    let mut out = json!({
        "ok": false, "path": display(&p), "exists": false, "db_exists": false, "db": Value::Null,
        "writable": false, "network": config::is_network_path(&p), "unc": unc_of(&p), "same": false,
        "error": Value::Null, "warnings": [],
    });
    let mut warnings: Vec<String> = Vec::new();
    let exists = p.is_dir();
    out["exists"] = json!(exists);
    let err = if !exists && p.exists() {
        Some("Ce chemin désigne un fichier et non un dossier.".to_string())
    } else if !exists && existing_ancestor(&p).is_none() {
        Some("Dossier introuvable : vérifiez le chemin et que le disque réseau est bien connecté sur ce poste.".into())
    } else {
        match test_writable(&p) {
            Ok(()) => {
                out["writable"] = json!(true);
                None
            }
            Err(e) => Some(format!(
                "Impossible d'écrire dans ce dossier ({e}) : la base doit pouvoir y être modifiée par ce poste."
            )),
        }
    };
    let file = p.join(DB_FILE);
    if exists && file.is_file() {
        out["db_exists"] = json!(true);
        match peek_db(&file) {
            Ok(info) => out["db"] = info,
            Err(e) => {
                out["error"] = json!(format!("Le fichier {DB_FILE} de ce dossier n'est pas une base AutoForum lisible : {e}"));
                out["warnings"] = json!(warnings);
                return out;
            }
        }
    }
    if let Some(e) = err {
        out["error"] = json!(e);
    } else {
        out["ok"] = json!(true);
    }
    let letter_drive = !display(&p).starts_with("\\\\");
    if out["unc"].is_string() {
        warnings.push(
            "Ce dossier est sur une lettre de lecteur réseau : sur les autres postes, la lettre peut être \
             différente. Le chemin réseau complet est conseillé."
                .into(),
        );
    } else if config::is_network_path(&p) && letter_drive {
        warnings.push(
            "Ce dossier est sur une lettre de lecteur réseau : vérifiez que les autres postes utilisent la même \
             lettre, ou saisissez le chemin réseau complet (\\\\serveur\\partage\\…)."
                .into(),
        );
    } else if !config::is_network_path(&p) && out["ok"] == json!(true) {
        warnings.push(
            "Ce dossier est sur un disque de ce poste : les autres postes n'y auront pas accès (sauf s'il est \
             partagé sur le réseau)."
                .into(),
        );
    }
    out["warnings"] = json!(warnings);
    out
}

impl App {
    /// Change de dossier des données. `mode` : use (base existante), create (base neuve), copy (copie de la base
    /// actuelle), default (dossier local par défaut).
    pub fn switch(&self, raw: &str, mode: &str) -> Result<Value, (u16, String)> {
        let _g = lock(&self.switching);
        let current = read(&self.services);
        if current.as_ref().is_some_and(|s| s.updates.running()) {
            return Err((409, "Impossible pendant une mise à jour : arrêtez-la d'abord.".into()));
        }
        let (target, source) = if mode == "default" {
            (config::default_data_dir(), DirSource::Default)
        } else {
            (clean_path(raw).map_err(|e| (400, e))?, DirSource::Config)
        };
        let file = target.join(DB_FILE);
        let bad = |m: &str| Err((400, m.to_string()));
        let already = "Ce dossier contient déjà une base AutoForum : choisissez « Utiliser cette base ».";
        let opened = match mode {
            "use" => {
                if !file.is_file() {
                    return bad("Ce dossier ne contient pas de base AutoForum (fichier autoforum.db).");
                }
                Services::open(&target, false)
            }
            "create" => {
                if file.exists() {
                    return bad(already);
                }
                if let Err(e) = test_writable(&target) {
                    return Err((400, format!("Impossible d'écrire dans ce dossier : {e}")));
                }
                Services::open(&target, true)
            }
            "copy" => {
                let Some(cur) = current.as_ref() else {
                    return bad("La base actuelle est inaccessible : impossible de la copier.");
                };
                if same_path(&target, &cur.dir) {
                    return bad("C'est déjà le dossier utilisé.");
                }
                if file.exists() {
                    return bad(already);
                }
                std::fs::create_dir_all(&target)
                    .map_err(|e| (400, format!("Impossible de créer le dossier : {}", io_msg(&e))))?;
                copy_db(&cur.db, &file).map_err(|e| (500, e))?;
                Services::open(&target, false)
            }
            "default" => Services::open(&target, true),
            _ => return bad("Action inconnue."),
        };
        let svc = opened.map_err(|e| (400, e))?;
        applog::info(&format!("Nouveau dossier des données ({mode}) : {}", target.display()));
        write(&self.services, Some(Arc::new(svc)));
        write(&self.dir, target.clone());
        *self.source.write().unwrap_or_else(|e| e.into_inner()) = source;
        write(&self.error, String::new());
        write(&self.remote, None);
        let mut warnings: Vec<String> = Vec::new();
        let saved = if source == DirSource::Default { config::clear_data_dir() } else { config::save_data_dir(&target) };
        if let Err(e) = saved {
            warnings.push(format!(
                "Le choix du dossier n'a pas pu être enregistré ({}) : il faudra le refaire au prochain démarrage.",
                io_msg(&e)
            ));
        }
        if std::env::var_os("AFS_DATA_DIR").is_some_and(|v| !v.is_empty()) {
            warnings.push("La variable d'environnement AFS_DATA_DIR imposera un autre dossier au prochain démarrage.".into());
        }
        let mut info = self.info();
        info["warnings"] = json!(warnings);
        Ok(info)
    }

    /// Nouvelle tentative d'accès au dossier des données (disque réseau reconnecté…).
    pub fn retry(&self) -> Value {
        let _g = lock(&self.switching);
        match read(&self.services) {
            Some(s) => match s.db.ping() {
                Ok(()) => write(&self.error, String::new()),
                Err(e) => write(&self.error, e.to_string()),
            },
            None => {
                let dir = read(&self.dir);
                let source = *self.source.read().unwrap_or_else(|e| e.into_inner());
                match Services::open(&dir, source.creates()) {
                    Ok(s) => {
                        applog::info(&format!("Dossier des données de nouveau accessible : {}", dir.display()));
                        write(&self.services, Some(Arc::new(s)));
                        write(&self.error, String::new());
                    }
                    Err(e) => write(&self.error, e),
                }
            }
        }
        self.info()
    }

    pub fn current_dir(&self) -> PathBuf {
        read(&self.dir)
    }

    // ------------------------------------------------------------------ présence des fenêtres
    pub fn touch(&self, client: &str) {
        if client.is_empty() || client.len() > 80 {
            return;
        }
        let mut p = lock(&self.presence);
        p.clients.insert(client.to_string(), Instant::now());
        p.ever = true;
        p.empty_since = None;
    }

    pub fn bye(&self, client: &str) {
        let mut p = lock(&self.presence);
        if p.clients.remove(client).is_some() && p.clients.is_empty() {
            p.empty_since = Some(Instant::now());
        }
    }

    /// Plus aucune fenêtre ouverte depuis assez longtemps (et pas de MAJ en cours) ?
    pub fn idle_exit_due(&self) -> bool {
        let running = self.update_running();
        let mut p = lock(&self.presence);
        let now = Instant::now();
        p.clients.retain(|_, t| now.duration_since(*t) < CLIENT_TIMEOUT);
        if !p.clients.is_empty() || running {
            p.empty_since = None;
            return false;
        }
        if !p.ever {
            return now.duration_since(self.started) >= NEVER_CONNECTED;
        }
        let since = *p.empty_since.get_or_insert(now);
        now.duration_since(since) >= EXIT_GRACE
    }

    /// Fermeture propre : arrêt de la MAJ en cours (le verrou partagé est libéré).
    pub fn shutdown(&self) {
        if let Some(s) = read(&self.services) {
            if s.updates.running() {
                applog::info("Arrêt de la mise à jour en cours avant fermeture…");
                s.updates.stop_and_wait(Duration::from_secs(40));
            }
        }
    }

    pub fn request_quit(&self) {
        self.quit.store(true, Ordering::SeqCst);
    }
}

// ------------------------------------------------------------------------------ chemins

/// Chemin saisi ou collé par l'utilisateur → chemin absolu propre.
pub fn clean_path(raw: &str) -> Result<PathBuf, String> {
    let mut s = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    if s.is_empty() {
        return Err("Indiquez le chemin du dossier.".into());
    }
    if cfg!(windows) {
        s = s.replace('/', "\\");
        while s.len() > 3 && s.ends_with('\\') && !s.ends_with(":\\") {
            s.pop();
        }
    } else {
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
    }
    let mut p = PathBuf::from(&s);
    // fichier autoforum.db désigné directement : on prend son dossier
    if p.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(DB_FILE)) && p.is_file() {
        if let Some(parent) = p.parent() {
            p = parent.to_path_buf();
        }
    }
    if !p.is_absolute() {
        return Err(if cfg!(windows) {
            "Indiquez un chemin complet, par exemple \\\\serveur\\partage\\AutoForum ou Z:\\AutoForum.".into()
        } else {
            "Indiquez un chemin complet (commençant par /).".into()
        });
    }
    Ok(p)
}

fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.trim_end_matches('\\');
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.to_string()
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    if norm(a) == norm(b) {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

#[cfg(windows)]
fn unc_of(p: &Path) -> Value {
    crate::winapi::to_unc(p).map(|u| Value::String(display(&u))).unwrap_or(Value::Null)
}

#[cfg(not(windows))]
fn unc_of(_p: &Path) -> Value {
    Value::Null
}

/// Premier dossier existant en remontant le chemin (aucun : lecteur ou partage réseau absent).
fn existing_ancestor(p: &Path) -> Option<&Path> {
    p.ancestors().find(|a| !a.as_os_str().is_empty() && a.is_dir())
}

/// Le dossier (existant, ou à créer sous un dossier existant) accepte-t-il l'écriture ? Ne laisse aucune trace.
pub fn test_writable(dir: &Path) -> Result<(), String> {
    // dossiers à créer pour le test, du plus profond au moins profond
    let missing: Vec<PathBuf> = dir.ancestors().take_while(|a| !a.is_dir()).map(Path::to_path_buf).collect();
    if !missing.is_empty() {
        if existing_ancestor(dir).is_none() {
            return Err("chemin introuvable".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| io_msg(&e))?;
    }
    let probe = dir.join(format!(".afs-test-{}-{}.tmp", std::process::id(), crate::db::unix_now()));
    let r = std::fs::write(&probe, b"test").map_err(|e| io_msg(&e));
    let _ = std::fs::remove_file(&probe);
    for m in &missing {
        let _ = std::fs::remove_dir(m);
    }
    r
}

/// Contenu d'une base existante (lecture seule).
fn peek_db(file: &Path) -> Result<Value, String> {
    let c = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(|e| e.to_string())?;
    let _ = c.busy_timeout(Duration::from_secs(10));
    let one = |sql: &str| -> Result<Value, String> {
        c.query_row(sql, [], |r| r.get::<_, rusqlite::types::Value>(0))
            .map(|v| match v {
                rusqlite::types::Value::Integer(i) => json!(i),
                rusqlite::types::Value::Text(t) => json!(t),
                _ => Value::Null,
            })
            .map_err(|e| e.to_string())
    };
    Ok(json!({
        "sites": one("SELECT COUNT(*) FROM sites")?,
        "threads": one("SELECT COUNT(*) FROM threads")?,
        "posts": one("SELECT COUNT(*) FROM posts")?,
        "last_update": one("SELECT MAX(last_update) FROM sites")?,
    }))
}

/// Copie cohérente de la base (même pendant une lecture par d'autres postes), puis renommage.
fn copy_db(db: &Db, dest: &Path) -> Result<(), String> {
    let tmp = dest.with_file_name(format!("{DB_FILE}.copie-{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let lit = display(&tmp).replace('\'', "''");
    db.with_conn(|c| c.execute_batch(&format!("VACUUM INTO '{lit}'")))
        .map_err(|e| format!("Copie de la base impossible : {e}"))?;
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Copie de la base impossible : {}", io_msg(&e))
    })
}
