//! Commandes utilisées par l'installateur (utilisables aussi en ligne de commande) :
//!
//! ```text
//! --check-system            vérifie que ce poste a tout ce qu'il faut pour faire tourner l'application
//! --check-data-dir CHEMIN   vérifie un dossier des données, sans rien modifier
//! --get-data-dir            dossier des données actuellement enregistré
//! --set-data-dir CHEMIN     enregistre le dossier des données (« local » : dossier de ce poste) et y crée la base
//!                           si le dossier est accessible et n'en contient pas encore
//! --quit                    ferme l'application si elle est ouverte (et attend la fin du processus)
//! ```
//!
//! Avec `--out FICHIER`, le résultat est écrit dans ce fichier en UTF-16LE (lu par l'installateur), sinon il est
//! affiché. Une ligne par résultat : `ÉTAT|texte`, où ÉTAT vaut OK, WARN (à vérifier), ERR (bloquant), INFO, ou
//! désigne une donnée (PATH, UNC, DATA, SOURCE). Code de sortie : 0 sans ERR, 1 avec, 2 pour une commande invalide.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::config::{self, APP_NAME};
use crate::instance;
use crate::state::{self, display, DirSource, Services};

struct Report {
    lines: Vec<(String, String)>,
    out: Option<PathBuf>,
}

impl Report {
    fn push(&mut self, tag: &str, text: impl AsRef<str>) {
        let clean = text.as_ref().replace(['\r', '\n'], " ");
        self.lines.push((tag.to_string(), clean.trim().to_string()));
    }

    fn has_error(&self) -> bool {
        self.lines.iter().any(|(t, _)| t == "ERR")
    }

    /// Écrit le résultat ; renvoie le code de sortie.
    fn finish(self, invalid: bool) -> i32 {
        let text: String = self.lines.iter().map(|(t, l)| format!("{t}|{l}\r\n")).collect();
        match &self.out {
            Some(path) => {
                let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                if std::fs::write(path, bytes).is_err() {
                    return 2;
                }
            }
            None => {
                #[cfg(windows)]
                crate::winapi::attach_parent_console();
                print!("{}", text.replace("\r\n", "\n"));
                let _ = std::io::stdout().flush();
            }
        }
        if invalid {
            2
        } else if self.has_error() {
            1
        } else {
            0
        }
    }
}

/// Exécute la commande d'installation présente sur la ligne de commande, s'il y en a une (code de sortie).
pub fn run_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().to_string()).collect();
    let commands = ["--check-system", "--check-data-dir", "--get-data-dir", "--set-data-dir", "--quit"];
    let pos = args.iter().position(|a| commands.contains(&a.split('=').next().unwrap_or("")))?;
    let (cmd, inline) = match args[pos].split_once('=') {
        Some((c, v)) => (c.to_string(), Some(v.to_string())),
        None => (args[pos].clone(), None),
    };
    let mut out = None;
    let mut operand = inline;
    let mut i = 0;
    while i < args.len() {
        if i != pos {
            if let Some(v) = args[i].strip_prefix("--out=") {
                out = Some(PathBuf::from(v));
            } else if args[i] == "--out" {
                out = args.get(i + 1).map(PathBuf::from);
                i += 1;
            } else if operand.is_none() && i == pos + 1 {
                operand = Some(args[i].clone());
            }
        }
        i += 1;
    }
    let mut r = Report { lines: Vec::new(), out };
    let needs_path = matches!(cmd.as_str(), "--check-data-dir" | "--set-data-dir");
    if needs_path && operand.as_deref().map(str::trim).unwrap_or("").is_empty() {
        r.push("ERR", format!("Chemin manquant après {cmd}."));
        return Some(r.finish(true));
    }
    let path = operand.unwrap_or_default();
    let invalid = match cmd.as_str() {
        "--check-system" => {
            check_system(&mut r);
            false
        }
        "--check-data-dir" => check_data_dir(&mut r, &path),
        "--get-data-dir" => {
            get_data_dir(&mut r);
            false
        }
        "--set-data-dir" => set_data_dir(&mut r, &path),
        _ => {
            quit(&mut r);
            false
        }
    };
    Some(r.finish(invalid))
}

// ------------------------------------------------------------------------------ vérification du poste

fn check_system(r: &mut Report) {
    os_check(r);
    browser_check(r);
    match loopback_check() {
        Ok(()) => r.push("OK", "Connexions locales (127.0.0.1) autorisées : l'interface pourra joindre le programme."),
        Err(e) => r.push(
            "ERR",
            format!(
                "Connexions locales (127.0.0.1) bloquées ({e}) : l'interface ne pourrait pas joindre le programme. \
                 Vérifiez l'antivirus ou le pare-feu."
            ),
        ),
    }
    let mut dirs_ok = true;
    for (what, dir) in [
        ("Dossier des réglages", config::config_dir()),
        ("Dossier local (journal, base locale)", config::local_dir()),
    ] {
        if let Err(e) = state::test_writable(&dir) {
            dirs_ok = false;
            r.push("ERR", format!("{what} impossible à créer ou à modifier : {} ({e}).", display(&dir)));
        }
    }
    if dirs_ok {
        r.push(
            "OK",
            format!(
                "Dossiers de l'utilisateur accessibles en écriture : {} et {}.",
                display(&config::config_dir()),
                display(&config::local_dir())
            ),
        );
    }
    match sqlite_check() {
        Ok(v) => r.push(
            "OK",
            format!("Base de données SQLite {v} avec recherche plein texte : intégrée au programme."),
        ),
        Err(e) => r.push("ERR", format!("Moteur de base de données inutilisable : {e}.")),
    }
    match instance::running_instance_port() {
        Some(port) if instance::update_running(port) => r.push(
            "WARN",
            format!(
                "{APP_NAME} est ouvert et une mise à jour (MAJ) est en cours : elle sera interrompue, car \
                 l'application sera fermée pendant l'installation."
            ),
        ),
        Some(_) => r.push("WARN", format!("{APP_NAME} est ouvert : il sera fermé pendant l'installation.")),
        None => {
            if std::net::TcpListener::bind(("127.0.0.1", 5180)).is_err() {
                r.push(
                    "INFO",
                    "Le port 5180 est utilisé par un autre programme : l'application prendra le suivant libre.",
                );
            }
        }
    }
    data_dir_check(r);
    r.push(
        "OK",
        "Aucun composant supplémentaire à installer : le programme est autonome (ni Python, ni bibliothèque \
         d'exécution).",
    );
}

#[cfg(windows)]
fn os_check(r: &mut Report) {
    let (name, build) = crate::winapi::os_description();
    if build != 0 && build < 10240 {
        r.push("ERR", format!("Système : {name}. Windows 10 ou plus récent est nécessaire."));
    } else {
        r.push("OK", format!("Système : {name}, 64 bits."));
    }
}

#[cfg(not(windows))]
fn os_check(r: &mut Report) {
    r.push("OK", format!("Système : {} ({}).", std::env::consts::OS, std::env::consts::ARCH));
}

#[cfg(windows)]
fn browser_check(r: &mut Report) {
    if let Some(p) = crate::winapi::app_browser() {
        let file = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        let name = if file == "msedge.exe" { "Microsoft Edge" } else { "Google Chrome" };
        r.push("OK", format!("Navigateur : {name}. L'interface s'ouvrira dans sa propre fenêtre."));
        return;
    }
    match crate::winapi::default_browser() {
        Some(name) => r.push(
            "WARN",
            format!(
                "Microsoft Edge et Google Chrome sont introuvables : l'interface s'ouvrira dans le navigateur par \
                 défaut{}.",
                if name.is_empty() { String::new() } else { format!(" ({name})") }
            ),
        ),
        None => r.push(
            "WARN",
            "Aucun navigateur détecté : installez Microsoft Edge (gratuit) pour afficher l'interface de l'application.",
        ),
    }
}

#[cfg(not(windows))]
fn browser_check(r: &mut Report) {
    r.push("INFO", "Navigateur : l'interface s'ouvre avec xdg-open (navigateur par défaut).");
}

/// Le programme peut-il ouvrir un port local et s'y connecter (antivirus, pare-feu) ?
fn loopback_check() -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut client = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    let (mut server, _) = listener.accept().map_err(|e| e.to_string())?;
    for s in [&client, &server] {
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    }
    client.write_all(b"ping").map_err(|e| e.to_string())?;
    let mut buf = [0u8; 4];
    server.read_exact(&mut buf).map_err(|e| e.to_string())?;
    server.write_all(b"pong").map_err(|e| e.to_string())?;
    client.read_exact(&mut buf).map_err(|e| e.to_string())?;
    if &buf == b"pong" {
        Ok(())
    } else {
        Err("réponse inattendue".into())
    }
}

fn sqlite_check() -> Result<String, String> {
    let c = rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?;
    c.execute_batch("CREATE VIRTUAL TABLE t USING fts5(x); INSERT INTO t VALUES ('démarreur');")
        .map_err(|e| e.to_string())?;
    let n: i64 =
        c.query_row("SELECT COUNT(*) FROM t WHERE t MATCH 'démarreur'", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if n != 1 {
        return Err("recherche plein texte défaillante".into());
    }
    c.query_row("SELECT sqlite_version()", [], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())
}

/// Dossier des données enregistré : accessible depuis ce poste ?
fn data_dir_check(r: &mut Report) {
    let (dir, source) = state::startup_dir(None);
    if source == DirSource::Default {
        r.push("INFO", format!("Dossier des données : dossier local de ce poste ({}).", display(&dir)));
        return;
    }
    let v = state::check_dir(&display(&dir));
    if v["ok"].as_bool() == Some(true) && v["db_exists"].as_bool() == Some(true) {
        r.push("OK", format!("Dossier des données : {} ({}).", display(&dir), db_summary(&v["db"])));
    } else if v["ok"].as_bool() == Some(true) {
        r.push("WARN", format!("Dossier des données : {} (accessible, mais sans base pour l'instant).", display(&dir)));
    } else {
        r.push(
            "WARN",
            format!(
                "Dossier des données enregistré inaccessible depuis ce poste : {} ({}).",
                display(&dir),
                v["error"].as_str().unwrap_or("")
            ),
        );
    }
}

fn db_summary(db: &Value) -> String {
    let n = |k: &str| db.get(k).and_then(Value::as_i64).unwrap_or(0);
    let plural = |v: i64, one: &str, many: &str| format!("{v} {}", if v > 1 { many } else { one });
    format!(
        "{}, {}, {}",
        plural(n("sites"), "site", "sites"),
        plural(n("threads"), "sujet", "sujets"),
        plural(n("posts"), "message", "messages")
    )
}

// ------------------------------------------------------------------------------ dossier des données

/// Renvoie vrai si le chemin est invalide.
fn check_data_dir(r: &mut Report, raw: &str) -> bool {
    let v = state::check_dir(raw);
    report_check(r, &v);
    v.get("exists").is_none()
}

fn report_check(r: &mut Report, v: &Value) {
    if let Some(p) = v["path"].as_str() {
        r.push("PATH", p);
    }
    if let Some(u) = v["unc"].as_str() {
        r.push("UNC", u);
    }
    if v["ok"].as_bool() == Some(true) {
        if v["db_exists"].as_bool() == Some(true) {
            r.push("OK", format!("Base existante : {}.", db_summary(&v["db"])));
        } else if v["exists"].as_bool() == Some(true) {
            r.push("OK", "Dossier accessible, sans base : une base neuve (liste des forums préremplie) y sera créée.");
        } else {
            r.push("OK", "Ce dossier n'existe pas encore : il sera créé, avec une base neuve.");
        }
    } else {
        r.push("ERR", v["error"].as_str().unwrap_or("Dossier inutilisable."));
    }
    for w in v["warnings"].as_array().into_iter().flatten() {
        if let Some(w) = w.as_str() {
            r.push("WARN", w);
        }
    }
}

fn get_data_dir(r: &mut Report) {
    let (dir, source) = state::startup_dir(None);
    let src = match source {
        DirSource::Config => "config",
        DirSource::Env => "env",
        _ => "default",
    };
    r.push("SOURCE", src);
    r.push("DATA", display(&dir));
}

fn is_local_keyword(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "local" | "default" | "défaut" | "defaut")
}

/// Renvoie vrai si le chemin est invalide (rien n'est alors enregistré).
fn set_data_dir(r: &mut Report, raw: &str) -> bool {
    if is_local_keyword(raw) {
        match config::clear_data_dir() {
            Ok(()) => {
                let d = config::default_data_dir();
                r.push("OK", format!("Dossier des données : dossier local de ce poste ({}).", display(&d)));
                r.push("DATA", display(&d));
            }
            Err(e) => r.push("ERR", format!("Impossible d'enregistrer le réglage : {}.", state::io_msg(&e))),
        }
        return false;
    }
    let v = state::check_dir(raw);
    if v.get("exists").is_none() {
        r.push("ERR", v["error"].as_str().unwrap_or("Chemin invalide."));
        return true;
    }
    let dir = PathBuf::from(v["path"].as_str().unwrap_or_default());
    if v["ok"].as_bool() == Some(true) {
        if v["db_exists"].as_bool() == Some(true) {
            r.push("OK", format!("Base existante utilisée : {}.", db_summary(&v["db"])));
        } else {
            create_db(r, &dir);
        }
    } else {
        r.push(
            "WARN",
            format!(
                "Chemin enregistré, mais le dossier est inaccessible depuis ce poste pour l'instant ({}). \
                 L'application proposera de le corriger au démarrage.",
                v["error"].as_str().unwrap_or("")
            ),
        );
    }
    match config::save_data_dir(&dir) {
        Ok(()) => {
            r.push("OK", format!("Dossier des données enregistré : {}.", display(&dir)));
            r.push("DATA", display(&dir));
        }
        Err(e) => r.push("ERR", format!("Impossible d'enregistrer le réglage : {}.", state::io_msg(&e))),
    }
    false
}

fn create_db(r: &mut Report, dir: &Path) {
    match Services::open(dir, true) {
        Ok(s) => {
            let sites = s.db.stats().ok().and_then(|st| st.get("sites").and_then(Value::as_i64)).unwrap_or(0);
            r.push("OK", format!("Base neuve créée ({sites} forums préenregistrés)."));
        }
        Err(e) => r.push("ERR", format!("Création de la base impossible : {e}.")),
    }
}

// ------------------------------------------------------------------------------ fermeture

fn quit(r: &mut Report) {
    if instance::running_instance_port().is_none() {
        r.push("OK", format!("{APP_NAME} n'est pas ouvert."));
        return;
    }
    if instance::quit_running_instance(Duration::from_secs(60)) {
        r.push("OK", format!("{APP_NAME} a été fermé."));
    } else {
        r.push(
            "ERR",
            format!("{APP_NAME} ne s'est pas fermé : fermez-le (bouton « Quitter ») puis réessayez."),
        );
    }
}
