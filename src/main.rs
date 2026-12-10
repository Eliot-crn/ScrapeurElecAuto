//! AutoForum Search — moteur de recherche local pour forums d'électronique et de réparation automobile.
//!
//! L'application est un petit serveur local (127.0.0.1) dont l'interface HTML s'ouvre dans le navigateur
//! (Edge en mode « application » sous Windows). Elle se ferme d'elle-même quand plus aucune fenêtre n'est ouverte.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod applog;
mod bregex;
mod collect;
mod config;
mod dates;
mod db;
mod extract;
mod glossary;
mod ingest;
mod instance;
mod langdetect;
mod search;
mod server;
mod setup;
mod state;
mod stem;
mod textnorm;
mod translate;
#[cfg(windows)]
mod winapi;
#[cfg(test)]
mod difftest;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use config::{APP_NAME, VERSION};
use state::App;

const DEFAULT_PORT: u16 = 5180;
const WORKERS: usize = 16;

struct Args {
    port: Option<u16>,
    no_browser: bool,
    no_idle_exit: bool,
    data_dir: Option<PathBuf>,
}

const USAGE: &str = "AutoForum Search — options :
  --data-dir CHEMIN   dossier des données à utiliser (autoforum.db)
  --port N            port d'écoute local (par défaut 5180, ou le suivant libre)
  --no-browser        ne pas ouvrir l'interface dans le navigateur
  --no-idle-exit      ne pas se fermer quand plus aucune fenêtre n'est ouverte
  --version           afficher la version

Commandes d'installation (résultat affiché, ou écrit avec --out FICHIER) :
  --check-system            vérifier que ce poste peut faire tourner l'application
  --check-data-dir CHEMIN   vérifier un dossier des données
  --get-data-dir            afficher le dossier des données enregistré
  --set-data-dir CHEMIN     enregistrer le dossier des données (« local » : dossier de ce poste)
  --quit                    fermer l'application ouverte";

fn parse_args() -> Result<Args, String> {
    let mut a = Args { port: None, no_browser: false, no_idle_exit: false, data_dir: None };
    let mut it = std::env::args_os().skip(1);
    while let Some(arg) = it.next() {
        let s = arg.to_string_lossy().to_string();
        let (key, inline) = match s.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (s.clone(), None),
        };
        let mut value = |name: &str| -> Result<String, String> {
            inline
                .clone()
                .or_else(|| it.next().map(|v| v.to_string_lossy().to_string()))
                .ok_or_else(|| format!("valeur manquante pour {name}"))
        };
        match key.as_str() {
            "--port" => a.port = Some(value("--port")?.parse().map_err(|_| "port invalide".to_string())?),
            "--data-dir" => a.data_dir = Some(PathBuf::from(value("--data-dir")?)),
            "--no-browser" => a.no_browser = true,
            "--no-idle-exit" => a.no_idle_exit = true,
            "--version" | "-V" => {
                #[cfg(windows)]
                winapi::attach_parent_console();
                println!("{APP_NAME} {VERSION}");
                std::process::exit(0);
            }
            "--help" | "-h" | "/?" => {
                #[cfg(windows)]
                winapi::attach_parent_console();
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("option inconnue : {other}\n\n{USAGE}")),
        }
    }
    Ok(a)
}

/// Erreur bloquante au démarrage : message visible (boîte de dialogue sous Windows), journal, sortie.
fn fatal(msg: &str) -> ! {
    applog::error(msg);
    #[cfg(windows)]
    winapi::message_box(APP_NAME, msg, true);
    #[cfg(not(windows))]
    eprintln!("{APP_NAME} : {msg}");
    std::process::exit(1);
}

// ------------------------------------------------------------------------------ instance unique

/// Si l'application tourne déjà, ouvre simplement une fenêtre sur elle et termine ce processus.
fn hand_over_to_running_instance(open_browser: bool) {
    #[cfg(windows)]
    let first = winapi::first_instance("Local\\AutoForumSearch-Instance");
    #[cfg(not(windows))]
    let first = true;
    let mut port = instance::running_instance_port();
    if port.is_none() && !first {
        // l'autre instance est en train de démarrer : on lui laisse quelques secondes
        let t0 = Instant::now();
        while port.is_none() && t0.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(300));
            port = instance::running_instance_port();
        }
        if port.is_none() {
            fatal(
                "AutoForum Search est déjà en cours d'exécution mais ne répond pas.\n\
                 Fermez-le depuis le Gestionnaire des tâches, puis relancez-le.",
            );
        }
    }
    if let Some(p) = port {
        applog::info(&format!("Application déjà ouverte (port {p}) : nouvelle fenêtre."));
        if open_browser {
            open_ui(&format!("http://127.0.0.1:{p}/"));
        }
        std::process::exit(0);
    }
}

// ------------------------------------------------------------------------------ navigateur

fn open_ui(url: &str) {
    applog::info(&format!("Ouverture de l'interface : {url}"));
    #[cfg(windows)]
    {
        if std::env::var("AFS_BROWSER").map(|v| v != "default").unwrap_or(true) {
            if let Some(b) = winapi::app_browser() {
                let ok = std::process::Command::new(&b)
                    .arg(format!("--app={url}"))
                    .arg("--window-size=1400,900")
                    .spawn()
                    .is_ok();
                if ok {
                    return;
                }
            }
        }
        if !winapi::shell_open(url) {
            winapi::message_box(APP_NAME, &format!("Ouvrez cette adresse dans votre navigateur : {url}"), false);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

// ------------------------------------------------------------------------------ démarrage

fn bind(port: u16, fixed: bool) -> Option<(tiny_http::Server, u16)> {
    let tries = if fixed { 1 } else { 20 };
    (port..port.saturating_add(tries)).find_map(|p| tiny_http::Server::http(("127.0.0.1", p)).ok().map(|s| (s, p)))
}

fn main() {
    // commandes utilisées par l'installateur (vérification du poste, dossier des données, fermeture)
    if let Some(code) = setup::run_from_args() {
        std::process::exit(code);
    }
    let args = parse_args().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(2);
    });
    applog::init(&config::local_dir());
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        applog::error(&format!("Panique : {info}"));
        default_hook(info);
    }));
    applog::info(&format!("Démarrage de {APP_NAME} {VERSION}"));

    hand_over_to_running_instance(!args.no_browser);

    let (dir, source) = state::startup_dir(args.data_dir.clone());
    let app = Arc::new(App::new(dir, source));

    let Some((server, port)) = bind(args.port.unwrap_or(DEFAULT_PORT), args.port.is_some()) else {
        fatal("Impossible d'ouvrir le serveur local : aucun port disponible (5180 à 5199).");
    };
    let url = format!("http://127.0.0.1:{port}/");
    instance::write_instance(port, &url);
    applog::info(&format!("Serveur local : {url}"));
    println!("{APP_NAME} {VERSION} — {url}");

    let server = Arc::new(server);
    for k in 0..WORKERS {
        let (srv, app) = (server.clone(), app.clone());
        let _ = std::thread::Builder::new().name(format!("http-{k}")).spawn(move || {
            while let Ok(rq) = srv.recv() {
                server::handle(&app, rq);
            }
        });
    }

    // MAJ éventuellement lancée par un autre poste sur la base partagée (relu en arrière-plan)
    {
        let app = app.clone();
        let _ = std::thread::Builder::new().name("remote".into()).spawn(move || loop {
            app.refresh_remote();
            std::thread::sleep(Duration::from_secs(15));
        });
    }
    // préchargement des tables (glossaire, véhicules, racines) pour une première recherche rapide
    {
        let app = app.clone();
        let _ = std::thread::Builder::new().name("warmup".into()).spawn(move || {
            if let Ok(s) = app.services() {
                let _ = s.engine.analyze("démarreur ne tourne pas golf", false, true, &[]);
            }
        });
    }

    if !args.no_browser {
        open_ui(&url);
    }

    let idle_exit = !args.no_idle_exit && std::env::var_os("AFS_NO_IDLE_EXIT").is_none();
    loop {
        std::thread::sleep(Duration::from_millis(250));
        if app.quit.load(Ordering::SeqCst) {
            break;
        }
        if idle_exit && app.idle_exit_due() {
            applog::info("Plus aucune fenêtre ouverte : fermeture.");
            break;
        }
    }
    app.shutdown();
    instance::remove_instance_if_ours(port);
    applog::info("Application fermée.");
    std::process::exit(0);
}
