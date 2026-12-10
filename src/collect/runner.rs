//! Exécution des MAJ en arrière-plan (plusieurs sites en parallèle) et test d'accès d'un site.
//!
//! La base pouvant être partagée par plusieurs postes (dossier data sur un disque réseau), une MAJ prend
//! un verrou dans la base : un seul poste à la fois met à jour les sites.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::types::Value as SqlValue;
use serde_json::{json, Map, Value};

use super::api_sources::{api_kind, discourse_base, subreddit, SE_API};
use super::crawler::{CrawlError, Progress, ProgressFn, SiteCrawler, Stats};
use super::engines::{analyze, detect_engine, html_unescape};
use super::fetcher::{py_str, FetchError, Fetcher};
use super::pyurl::urlparse;
use crate::dates::now_iso;
use crate::db::{Db, Row, RowExt};
use crate::textnorm::take_chars;

pub const STATUS_LABELS: [(&str, &str); 11] = [
    ("jamais", "Jamais mis à jour"),
    ("en attente", "En attente"),
    ("en cours", "En cours"),
    ("ok", "À jour"),
    ("partiel", "Partiel (erreurs)"),
    ("vide", "Aucun contenu reconnu"),
    ("protégé", "Protégé anti-robot"),
    ("connexion requise", "Connexion requise"),
    ("robots", "Refusé par robots.txt"),
    ("erreur", "Erreur"),
    ("interrompu", "Interrompu"),
];

pub fn status_label(s: &str) -> &str {
    STATUS_LABELS.iter().find(|(k, _)| *k == s).map(|(_, v)| *v).unwrap_or(s)
}

/// Nom de ce poste (affiché aux autres postes quand il met à jour la base).
pub fn host_name() -> String {
    for k in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(k) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "ce poste".into())
}

fn clock() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

#[derive(Default)]
struct UpdateState {
    running: bool,
    started_at: Option<String>,
    finished_at: Option<String>,
    sites: HashMap<i64, Map<String, Value>>,
    order: Vec<i64>,
    log: VecDeque<String>,
    total_new: i64,
    done: i64,
    total: i64,
    pages: i64,
}

impl UpdateState {
    fn push_log(&mut self, line: String) {
        self.log.push_back(line);
        while self.log.len() > 400 {
            self.log.pop_front();
        }
    }
}

pub struct UpdateManager {
    db: Arc<Db>,
    state: Arc<Mutex<UpdateState>>,
    stop: Mutex<Arc<AtomicBool>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    /// identifiant de cette instance pour le verrou de MAJ partagé entre postes
    pub holder: String,
    pub host: String,
}

impl UpdateManager {
    pub fn new(db: Arc<Db>) -> UpdateManager {
        let host = host_name();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        UpdateManager {
            db,
            state: Arc::new(Mutex::new(UpdateState::default())),
            stop: Mutex::new(Arc::new(AtomicBool::new(false))),
            handle: Mutex::new(None),
            holder: format!("{host}-{}-{nonce:x}", std::process::id()),
            host,
        }
    }

    fn st(&self) -> std::sync::MutexGuard<'_, UpdateState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log(&self, msg: &str, site: Option<&str>) {
        let line = format!("{} {}{msg}", clock(), site.map(|s| format!("[{s}] ")).unwrap_or_default());
        self.st().push_log(line);
    }

    pub fn status(&self) -> Value {
        let st = self.st();
        let sites: Vec<Value> =
            st.order.iter().filter_map(|k| st.sites.get(k)).map(|m| Value::Object(m.clone())).collect();
        let log: Vec<&String> = st.log.iter().skip(st.log.len().saturating_sub(150)).collect();
        let running = st.running;
        let mut out = json!({
            "running": running, "started_at": st.started_at, "finished_at": st.finished_at, "sites": sites,
            "log": log, "total_new": st.total_new, "done": st.done, "total": st.total, "pages": st.pages,
        });
        drop(st);
        if !running {
            // MAJ lancée depuis un autre poste sur la même base
            out["remote"] = self.remote_message().map(Value::String).unwrap_or(Value::Null);
        }
        out
    }

    /// MAJ en cours sur un autre poste partageant la base : message à afficher.
    pub fn remote_message(&self) -> Option<String> {
        self.db
            .remote_update(&self.holder)
            .map(|h| format!("Mise à jour en cours sur le poste « {h} » (base partagée)."))
    }

    pub fn running(&self) -> bool {
        self.handle.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|h| !h.is_finished())
    }

    // -------------------------------------------------------------- commandes
    pub fn start(&self, site_ids: Option<Vec<i64>>) -> (bool, String) {
        let mut handle = self.handle.lock().unwrap_or_else(|e| e.into_inner());
        if handle.as_ref().is_some_and(|h| !h.is_finished()) {
            return (false, "Une mise à jour est déjà en cours.".into());
        }
        let mut sites = match self.db.list_sites() {
            Ok(s) => s,
            Err(e) => return (false, format!("Base de données inaccessible : {e}")),
        };
        match &site_ids {
            Some(ids) if !ids.is_empty() => sites.retain(|s| ids.contains(&s.i64_of("id"))),
            _ => sites.retain(|s| s.bool_of("enabled")),
        }
        if sites.is_empty() {
            return (false, "Aucun site actif à mettre à jour.".into());
        }
        match self.db.acquire_update_lock(&self.holder, &self.host) {
            Ok(Ok(())) => {}
            Ok(Err(msg)) => return (false, msg),
            Err(e) => return (false, format!("Base de données inaccessible : {e}")),
        }
        let stop = Arc::new(AtomicBool::new(false));
        *self.stop.lock().unwrap_or_else(|e| e.into_inner()) = stop.clone();
        {
            let mut st = self.st();
            st.running = true;
            st.started_at = Some(now_iso());
            st.finished_at = None;
            st.total_new = 0;
            st.done = 0;
            st.total = sites.len() as i64;
            st.pages = 0;
            st.order = sites.iter().map(|s| s.i64_of("id")).collect();
            st.sites = sites
                .iter()
                .map(|s| {
                    let m = json!({"id": s.i64_of("id"), "name": s.str_of("name"), "state": "en attente", "pages": 0,
                                   "new_posts": 0, "threads": 0, "message": "",
                                   "budget": s.get("max_pages").cloned().unwrap_or(Value::Null)});
                    (s.i64_of("id"), m.as_object().cloned().unwrap_or_default())
                })
                .collect();
            st.log.clear();
        }
        let n = sites.len();
        let job = Job {
            db: self.db.clone(),
            state: self.state.clone(),
            stop,
            holder: self.holder.clone(),
        };
        *handle = Some(
            std::thread::Builder::new()
                .name("afs-update".into())
                .spawn(move || job.run_all(sites))
                .expect("thread de mise à jour"),
        );
        (true, format!("Mise à jour lancée pour {n} site(s)."))
    }

    pub fn stop(&self) {
        self.stop.lock().unwrap_or_else(|e| e.into_inner()).store(true, Ordering::SeqCst);
        self.log("Arrêt demandé : fin des requêtes en cours…", None);
    }

    /// Attend la fin de la MAJ en cours (fermeture de l'application, changement de dossier data).
    pub fn stop_and_wait(&self, timeout: Duration) {
        if !self.running() {
            return;
        }
        self.stop();
        let t0 = Instant::now();
        while self.running() && t0.elapsed() < timeout {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Partie de la MAJ exécutée dans son propre fil.
#[derive(Clone)]
struct Job {
    db: Arc<Db>,
    state: Arc<Mutex<UpdateState>>,
    stop: Arc<AtomicBool>,
    holder: String,
}

impl Job {
    fn st(&self) -> std::sync::MutexGuard<'_, UpdateState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn log(&self, msg: &str, site: Option<&str>) {
        let line = format!("{} {}{msg}", clock(), site.map(|s| format!("[{s}] ")).unwrap_or_default());
        self.st().push_log(line);
    }

    fn set(&self, sid: i64, state: &str, message: &str) {
        let mut st = self.st();
        if let Some(s) = st.sites.get_mut(&sid) {
            s.insert("state".into(), Value::from(state));
            s.insert("message".into(), Value::from(take_chars(message, 400)));
        }
    }

    fn run_all(self, sites: Vec<Row>) {
        let settings = self.db.get_settings();
        let workers = settings.opt_i64("concurrency").unwrap_or(4).clamp(1, 12) as usize;
        self.log(&format!("MAJ de {} site(s), {workers} en parallèle", sites.len()), None);
        let sites = Arc::new(sites);
        let next = Arc::new(AtomicUsize::new(0));
        let mut pool = Vec::new();
        for k in 0..workers.min(sites.len()) {
            let job = self.clone();
            let (sites, next, settings) = (sites.clone(), next.clone(), settings.clone());
            let h = std::thread::Builder::new().name(format!("afs-site-{k}")).spawn(move || loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some(site) = sites.get(i) else { break };
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run_site(site, &settings)));
                if let Err(p) = r {
                    let msg = p
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                        .unwrap_or_default();
                    job.log(&format!("Erreur interne : {msg}"), Some(site.str_of("name")));
                    job.set(site.i64_of("id"), "erreur", &format!("Erreur interne : {msg}"));
                    let _ = job.db.set_site_status(site.i64_of("id"), "erreur", &format!("Erreur interne : {msg}"), &[]);
                    job.st().done += 1;
                }
            });
            match h {
                Ok(h) => pool.push(h),
                Err(e) => self.log(&format!("Erreur interne : {e}"), None),
            }
        }
        // battement du verrou partagé tant que la MAJ tourne
        let mut last_beat = Instant::now();
        while pool.iter().any(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(250));
            if last_beat.elapsed() >= Duration::from_secs(30) {
                self.db.heartbeat_update_lock(&self.holder);
                last_beat = Instant::now();
            }
        }
        for h in pool {
            let _ = h.join();
        }
        self.log("Mise à jour du vocabulaire (recherche approchée)…", None);
        if let Err(e) = self.db.refresh_vocab(1) {
            self.log(&format!("Vocabulaire non mis à jour : {e}"), None);
        }
        let _ = self.db.refresh_site_counts(None);
        let total_new = {
            let mut st = self.st();
            st.running = false;
            st.finished_at = Some(now_iso());
            st.total_new
        };
        self.db.release_update_lock(&self.holder);
        self.log(&format!("Terminé : {total_new} nouveaux messages."), None);
    }

    fn progress_fn(&self, sid: i64, name: &str) -> ProgressFn {
        let state = self.state.clone();
        let name = name.to_string();
        let last = Mutex::new((0i64, 0i64)); // pages, nouveaux messages déjà comptés
        Arc::new(move |p: Progress<'_>| {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.sites.contains_key(&sid) {
                return;
            }
            match p {
                Progress::Message(m) => {
                    let m = take_chars(m, 300).to_string();
                    st.push_log(format!("{} [{name}] {m}", clock()));
                    if let Some(s) = st.sites.get_mut(&sid) {
                        s.insert("message".into(), Value::from(m));
                    }
                }
                Progress::Counts { pages, new_posts, threads, budget } => {
                    let mut l = last.lock().unwrap_or_else(|e| e.into_inner());
                    st.pages += pages - l.0;
                    st.total_new += new_posts - l.1;
                    *l = (pages, new_posts);
                    if let Some(s) = st.sites.get_mut(&sid) {
                        s.insert("pages".into(), Value::from(pages));
                        s.insert("new_posts".into(), Value::from(new_posts));
                        s.insert("threads".into(), Value::from(threads));
                        s.insert("budget".into(), Value::from(budget));
                    }
                }
            }
        })
    }

    fn run_site(&self, site: &Row, settings: &Row) {
        let sid = site.i64_of("id");
        let name = site.str_of("name").to_string();
        if self.stop.load(Ordering::SeqCst) {
            self.set(sid, "interrompu", "");
            self.st().done += 1;
            return;
        }
        self.set(sid, "en cours", "Démarrage…");
        let _ = self.db.set_site_status(sid, "en cours", "", &[]);
        let t0 = Instant::now();
        let progress = self.progress_fn(sid, &name);
        let (status, detail, engine, stats): (String, String, Option<String>, Option<Stats>) =
            match SiteCrawler::new(self.db.clone(), site.clone(), settings, Some(self.stop.clone()), Some(progress)) {
                Err(msg) => ("erreur".into(), msg, None, None),
                Ok(mut crawler) => {
                    let (status, detail) = match crawler.run() {
                        Ok(res) => (res.status, res.detail),
                        Err(e) => crawl_error_status(&e, &crawler.stats),
                    };
                    (status, detail, crawler.engine.clone(), Some(crawler.stats))
                }
            };
        let dur = (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        if let Some(stats) = stats {
            // chiffres définitifs du site (la progression n'est envoyée que par étapes)
            let mut st = self.st();
            let prev = st.sites.get(&sid).map(|s| {
                (s.get("new_posts").and_then(Value::as_i64).unwrap_or(0), s.get("pages").and_then(Value::as_i64).unwrap_or(0))
            });
            if let Some((pn, pp)) = prev {
                st.total_new += stats.new_posts - pn;
                st.pages += stats.pages - pp;
                if let Some(s) = st.sites.get_mut(&sid) {
                    s.insert("new_posts".into(), Value::from(stats.new_posts));
                    s.insert("pages".into(), Value::from(stats.pages));
                    s.insert("threads".into(), Value::from(stats.threads));
                }
            }
        }
        let _ = self.db.set_site_status(
            sid,
            &status,
            &detail,
            &[
                ("last_update", SqlValue::Text(now_iso())),
                ("last_duration", SqlValue::Real(dur)),
                ("detected_engine", SqlValue::Text(engine.unwrap_or_default())),
            ],
        );
        let _ = self.db.refresh_site_counts(Some(sid));
        self.set(sid, &status, &detail);
        self.log(&format!("{} — {detail}", status_label(&status)), Some(&name));
        self.st().done += 1;
    }
}

/// Statut et message d'un site dont la MAJ s'est arrêtée sur une erreur.
fn crawl_error_status(e: &CrawlError, stats: &Stats) -> (String, String) {
    match e {
        CrawlError::Fetch(FetchError::Stop) => (
            "interrompu".into(),
            format!("Interrompu après {} pages ({} nouveaux messages).", stats.pages, stats.new_posts),
        ),
        CrawlError::Fetch(FetchError::Protected { msg, .. }) => ("protégé".into(), msg.clone()),
        CrawlError::Fetch(FetchError::Login { msg, .. }) => (
            "connexion requise".into(),
            format!("{msg} Renseignez un identifiant/mot de passe ou vos cookies."),
        ),
        CrawlError::Fetch(FetchError::Robots { msg }) => (
            "robots".into(),
            format!("{msg} (le site interdit l'exploration automatique de cette page)"),
        ),
        CrawlError::Fetch(FetchError::Net { msg, .. }) => ("erreur".into(), msg.clone()),
        CrawlError::Budget => ("erreur".into(), "Budget de pages épuisé avant le début de la collecte.".into()),
        CrawlError::Db(e) => ("erreur".into(), format!("Base de données : {e}")),
    }
}

// ------------------------------------------------------------------------------ test d'accès
fn test_api(f: &mut Fetcher, site: &Row, kind: &str, out: &mut Map<String, Value>) -> Result<(), FetchError> {
    let mut steps: Vec<String> = Vec::new();
    let sample: Vec<String>;
    match kind {
        "discourse" => {
            let base = discourse_base(site.str_of("url"));
            let data = f.get_json(&format!("{base}/latest.json?no_definitions=true"), true)?;
            let topics = data.pointer("/topic_list/topics").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            steps.push(format!("API Discourse : {} sujets récents lisibles.", topics.len()));
            sample = topics
                .iter()
                .take(8)
                .map(|t| {
                    let title = t.get("title").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
                    let fancy = t.get("fancy_title").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
                    title.or(fancy).unwrap_or("").to_string()
                })
                .collect();
        }
        "stackexchange" => {
            let host = urlparse(site.str_of("url"), "").map(|p| p.netloc.to_lowercase()).unwrap_or_default();
            let sp = host.replace(".stackexchange.com", "").replace(".com", "");
            let data =
                f.get_json(&format!("{SE_API}/questions?order=desc&sort=activity&site={sp}&pagesize=8"), false)?;
            let items = data.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let quota = data.get("quota_remaining").map(py_str).unwrap_or_else(|| "?".into());
            steps.push(format!(
                "API Stack Exchange : {} questions récentes lisibles (quota restant aujourd'hui : {quota} requêtes).",
                items.len()
            ));
            sample = items
                .iter()
                .map(|q| html_unescape(q.get("title").and_then(|v| v.as_str()).unwrap_or("")))
                .collect();
        }
        _ => {
            let sub = subreddit(site.str_of("url"))?;
            let data = f.get_json(&format!("https://www.reddit.com/r/{sub}/new.json?limit=8&raw_json=1"), true)?;
            let children = data.pointer("/data/children").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            steps.push(format!("API Reddit : {} sujets récents lisibles.", children.len()));
            sample = children
                .iter()
                .map(|c| c.pointer("/data/title").and_then(|v| v.as_str()).unwrap_or("").to_string())
                .collect();
        }
    }
    if let Some(Value::Array(a)) = out.get_mut("steps") {
        a.extend(steps.into_iter().map(Value::String));
    }
    out.insert("sample".into(), json!(sample));
    out.insert("engine".into(), Value::from(kind));
    out.insert("ok".into(), Value::Bool(true));
    out.insert("status".into(), Value::from("ok"));
    Ok(())
}

/// Vérifie l'accès à un site (sans rien enregistrer) et renvoie un diagnostic lisible.
pub fn test_site(site: &Row, settings: &Row) -> Value {
    let mut out = Map::new();
    out.insert("ok".into(), Value::Bool(false));
    out.insert("steps".into(), json!([]));
    let mut s2 = settings.clone();
    s2.insert("delay".into(), json!(0.5));
    let mut f = Fetcher::new(site, &s2, None, None);
    let r = test_site_inner(&mut f, site, &mut out);
    if let Err(e) = r {
        let status = match e {
            FetchError::Protected { .. } => "protégé",
            FetchError::Login { .. } => "connexion requise",
            FetchError::Robots { .. } => "robots",
            _ => "erreur",
        };
        out.insert("status".into(), Value::from(status));
        step(&mut out, e.to_string());
    }
    Value::Object(out)
}

fn step(out: &mut Map<String, Value>, msg: impl Into<String>) {
    if let Some(Value::Array(a)) = out.get_mut("steps") {
        a.push(Value::String(msg.into()));
    }
}

fn test_site_inner(f: &mut Fetcher, site: &Row, out: &mut Map<String, Value>) -> Result<(), FetchError> {
    let hint = site.opt_str("engine").filter(|e| *e != "auto").map(str::to_string);
    let kind = api_kind(site, hint.as_deref());
    if matches!(kind, Some("stackexchange") | Some("reddit")) {
        return test_api(f, site, kind.unwrap_or_default(), out);
    }
    let url = site.str_of("url").to_string();
    if f.respect_robots {
        if !f.allowed(&url) {
            step(out, "robots.txt interdit l'accès à cette adresse.");
            out.insert("status".into(), Value::from("robots"));
            return Ok(());
        }
        step(out, "robots.txt : accès autorisé.");
    }
    if site.opt_str("username").is_some() && site.opt_str("password").is_some() {
        let (_, msg) = f.login(site.opt_str("login_url"))?;
        step(out, msg);
    }
    let r = f.get(&url)?;
    step(out, format!("Page chargée (HTTP {}, {} Ko).", r.status, (r.text.chars().count() / 1024).max(1)));
    let eng = hint.clone().unwrap_or_else(|| detect_engine(&r.text, &r.url));
    out.insert("engine".into(), Value::from(eng.clone()));
    if eng == "discourse" {
        step(out, "Moteur détecté : Discourse (lecture par son API).");
        return test_api(f, site, "discourse", out);
    }
    let data = analyze(&r.text, &r.url, hint.as_deref(), site.opt_str("lang"));
    step(
        out,
        format!(
            "Moteur détecté : {eng}. {} forums, {} sujets, {} messages trouvés sur cette page.",
            data.forums.len(),
            data.threads.len(),
            data.posts.len()
        ),
    );
    if data.has_login_form && !f.logged_in && site.str_of("cookies").trim().is_empty() {
        step(out, "Un formulaire de connexion est présent : certaines sections peuvent être réservées aux membres.");
    }
    if data.forums.is_empty() && data.threads.is_empty() && data.posts.is_empty() {
        step(
            out,
            "Aucun forum, sujet ni message reconnu sur cette page : indiquez l'adresse de l'index du forum ou \
             d'une rubrique, ou choisissez le logiciel de forum dans le formulaire.",
        );
        out.insert("status".into(), Value::from("vide"));
        return Ok(());
    }
    out.insert("ok".into(), Value::Bool(true));
    out.insert("status".into(), Value::from("ok"));
    let sample: Vec<String> = if data.threads.is_empty() {
        data.forums.iter().take(8).map(|x| x.1.clone()).collect()
    } else {
        data.threads.iter().take(8).map(|t| t.title.clone()).collect()
    };
    out.insert("sample".into(), json!(sample));
    Ok(())
}
