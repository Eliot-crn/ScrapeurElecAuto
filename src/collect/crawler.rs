//! Crawl incrémental d'un site : index -> forums -> sujets -> messages.
//!
//! Chaque MAJ dispose d'un budget de pages par site. Priorité aux nouveautés (page 1 des forums, sujets
//! nouveaux ou modifiés), puis remontée progressive dans l'historique (pages anciennes des forums).
//! La file d'attente est conservée en base : la MAJ suivante reprend là où la précédente s'est arrêtée.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use chrono::{Local, NaiveDateTime, TimeZone};
use serde_json::{json, Map, Value};

use super::api_sources;
use super::engines::{analyze, detect_engine, single_page_text, PostData, ThreadLink, EXCLUDE_URL};
use super::fetcher::{head, page_canon, same_site, FetchError, Fetcher, Logger, Response, LOGIN_MARKERS};
use super::pyurl::urlparse;
use crate::dates::{iso, iso_opt, now_iso, parse_iso};
use crate::db::{Db, DbError, QueueItem, Row, RowExt};
use crate::extract::Vehicle;
use crate::ingest::{most_common, prepare_post, py_strip, stored_vehicle, thread_vehicle, PostSrc};
use crate::textnorm::{char_len, take_chars};

pub const MAX_DEPTH: i64 = 5;

// ------------------------------------------------------------------------------ erreurs
#[derive(Debug)]
pub enum CrawlError {
    /// Budget de pages épuisé : fin normale de la MAJ du site.
    Budget,
    Fetch(FetchError),
    Db(DbError),
}

impl From<FetchError> for CrawlError {
    fn from(e: FetchError) -> Self {
        CrawlError::Fetch(e)
    }
}

impl From<DbError> for CrawlError {
    fn from(e: DbError) -> Self {
        CrawlError::Db(e)
    }
}

impl std::fmt::Display for CrawlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CrawlError::Budget => write!(f, "Budget de pages épuisé"),
            CrawlError::Fetch(e) => write!(f, "{e}"),
            CrawlError::Db(e) => write!(f, "Base de données : {e}"),
        }
    }
}

pub type CrawlResult<T> = Result<T, CrawlError>;

// ------------------------------------------------------------------------------ progression
#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub pages: i64,
    pub new_posts: i64,
    pub threads: i64,
    pub title_only: i64,
    pub errors: i64,
    pub skipped: i64,
}

pub enum Progress<'a> {
    Message(&'a str),
    Counts { pages: i64, new_posts: i64, threads: i64, budget: i64 },
}

pub type ProgressFn = Arc<dyn Fn(Progress<'_>) + Send + Sync>;

/// Résultat d'une MAJ de site (`_result` de la version Python).
#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
#[derive(Debug, Clone)]
pub struct CrawlOutcome {
    pub status: String,
    pub detail: String,
    pub engine: Option<String>,
    pub seconds: f64,
    pub stats: Stats,
}

enum Done {
    Yes,
    No,
    Requeued,
}

/// Expression régulière saisie par l'utilisateur (syntaxe Python, insensible à la casse).
pub fn user_regex(pattern: &str) -> Result<fancy_regex::Regex, String> {
    fancy_regex::Regex::new(&format!("(?i){pattern}")).map_err(|e| format!("Expression régulière invalide : {e}"))
}

fn rx_search(rx: &fancy_regex::Regex, text: &str) -> bool {
    rx.is_match(text).unwrap_or(false)
}

/// `str.splitlines()` de Python.
pub fn py_splitlines(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c| {
        matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}')
    })
}

fn unix_f64() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `datetime.timestamp()` d'une date locale naïve.
pub fn local_timestamp(d: &NaiveDateTime) -> f64 {
    match Local.from_local_datetime(d) {
        chrono::LocalResult::Single(x) | chrono::LocalResult::Ambiguous(x, _) => x.timestamp() as f64,
        chrono::LocalResult::None => d.and_utc().timestamp() as f64,
    }
}

fn meta_str(meta: &Map<String, Value>, k: &str) -> Option<String> {
    meta.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string)
}

fn opt_value(v: Option<String>) -> Value {
    v.map(Value::String).unwrap_or(Value::Null)
}

/// Colonnes vehicle_* d'un sujet.
pub fn vehicle_fields(fields: &mut Row, tv: Option<&Vehicle>) {
    let nz = |s: &str| if s.is_empty() { Value::Null } else { Value::from(s) };
    fields.insert("vehicle_label".into(), tv.map(|v| nz(&v.label)).unwrap_or(Value::Null));
    fields.insert("vehicle_make".into(), tv.map(|v| nz(&v.make)).unwrap_or(Value::Null));
    fields.insert("vehicle_model".into(), opt_value(tv.and_then(|v| v.model.clone())));
    fields.insert("vehicle_year".into(), opt_value(tv.and_then(|v| v.year.clone())));
}

// ------------------------------------------------------------------------------ crawler
#[allow(dead_code)] // conservé pour les tests et la parité avec la version Python
pub struct SiteCrawler {
    pub db: Arc<Db>,
    pub site: Row,
    pub settings: Row,
    pub sid: i64,
    progress: ProgressFn,
    pub fetcher: Fetcher,
    pub budget: i64,
    pub max_thread_pages: i64,
    pub forced_engine: bool,
    pub engine: Option<String>,
    pub lang: Option<String>,
    pub host: String,
    pub include: Option<fancy_regex::Regex>,
    pub exclude: Option<fancy_regex::Regex>,
    pub prefix: String,
    pub stats: Stats,
    consecutive_errors: i64,
    prefetched: HashMap<String, Response>,
    seen_queue: HashSet<i64>,
}

impl SiteCrawler {
    pub fn new(
        db: Arc<Db>,
        site: Row,
        settings: &Row,
        stop: Option<Arc<AtomicBool>>,
        progress: Option<ProgressFn>,
    ) -> Result<SiteCrawler, String> {
        let progress: ProgressFn = progress.unwrap_or_else(|| Arc::new(|_: Progress<'_>| {}));
        let p = progress.clone();
        let logger: Logger = Arc::new(move |m: &str| p(Progress::Message(m)));
        let fetcher = Fetcher::new(&site, settings, stop, Some(logger));
        let budget = site
            .opt_i64("max_pages")
            .filter(|n| *n != 0)
            .unwrap_or_else(|| settings.opt_i64("max_pages").unwrap_or(150));
        let max_thread_pages = settings.opt_i64("max_thread_pages").unwrap_or(8).max(1);
        let eng = site.opt_str("engine").unwrap_or("auto").to_string();
        let forced_engine = eng != "auto";
        let engine = if forced_engine { Some(eng) } else { site.opt_str("detected_engine").map(str::to_string) };
        let lang = site.opt_str("lang").filter(|l| *l != "auto").map(str::to_string);
        let u = urlparse(site.str_of("url"), "").unwrap_or_default();
        let host = u.netloc.to_lowercase();
        let include = match site.opt_str("include_rx") {
            Some(rx) => Some(user_regex(rx)?),
            None => None,
        };
        let exclude = match site.opt_str("exclude_rx") {
            Some(rx) => Some(user_regex(rx)?),
            None => None,
        };
        let mut path = if u.path.is_empty() { "/".to_string() } else { u.path.clone() };
        if !path.ends_with('/') {
            path = match path.rfind('/') {
                Some(i) => format!("{}/", &path[..i]),
                None => format!("{path}/"),
            };
        }
        let prefix = if include.is_none() { path } else { "/".to_string() };
        Ok(SiteCrawler {
            sid: site.i64_of("id"),
            db,
            site,
            settings: settings.clone(),
            progress,
            fetcher,
            budget,
            max_thread_pages,
            forced_engine,
            engine,
            lang,
            host,
            include,
            exclude,
            prefix,
            stats: Stats::default(),
            consecutive_errors: 0,
            prefetched: HashMap::new(),
            seen_queue: HashSet::new(),
        })
    }

    // ------------------------------------------------------------------ utilitaires
    pub fn log(&self, msg: &str) {
        (self.progress)(Progress::Message(msg));
    }

    fn report(&self) {
        (self.progress)(Progress::Counts {
            pages: self.stats.pages,
            new_posts: self.stats.new_posts,
            threads: self.stats.threads,
            budget: self.budget,
        });
    }

    pub fn allowed(&self, url: &str) -> bool {
        if url.is_empty() || !same_site(url, &self.host) {
            return false;
        }
        let Ok(p) = urlparse(url, "") else { return false };
        let rel = if p.query.is_empty() { p.path.clone() } else { format!("{}?{}", p.path, p.query) };
        if EXCLUDE_URL.is_match(&rel) {
            return false;
        }
        if self.exclude.as_ref().is_some_and(|rx| rx_search(rx, url)) {
            return false;
        }
        if let Some(rx) = &self.include {
            return rx_search(rx, url);
        }
        p.path.starts_with(&self.prefix) || self.prefix == "/"
    }

    pub fn budget_left(&self) -> i64 {
        self.budget - self.stats.pages
    }

    pub fn fetch(&mut self, url: &str) -> CrawlResult<Response> {
        if let Some(r) = self.prefetched.remove(url) {
            return Ok(r);
        }
        if self.stats.pages >= self.budget {
            return Err(CrawlError::Budget);
        }
        self.stats.pages += 1;
        let r = self.fetcher.get(url);
        if r.is_ok() {
            self.consecutive_errors = 0;
        }
        self.report();
        Ok(r?)
    }

    /// JSON d'une API. `api` : hôte d'API officielle (robots.txt non applicable).
    pub fn fetch_json(&mut self, url: &str, api: bool) -> CrawlResult<Value> {
        if self.stats.pages >= self.budget {
            return Err(CrawlError::Budget);
        }
        self.stats.pages += 1;
        let r = self.fetcher.get_json(url, !api);
        if r.is_ok() {
            self.consecutive_errors = 0;
        }
        self.report();
        Ok(r?)
    }

    pub fn error(&mut self, url: &str, e: &FetchError) -> CrawlResult<()> {
        self.stats.errors += 1;
        self.consecutive_errors += 1;
        self.log(&format!("Erreur sur {url} : {e}"));
        if self.consecutive_errors >= 8 {
            return Err(FetchError::net("Trop d'erreurs consécutives, site interrompu.").into());
        }
        Ok(())
    }

    // ------------------------------------------------------------------ point d'entrée
    pub fn run(&mut self) -> CrawlResult<CrawlOutcome> {
        let t0 = Instant::now();
        let mut kind = api_sources::api_kind(&self.site, self.engine.as_deref());
        if kind.is_none() && self.site.opt_str("username").is_some() && self.site.opt_str("password").is_some() {
            let login_url = self.site.opt_str("login_url").map(str::to_string);
            let (_, msg) = self.fetcher.login(login_url.as_deref())?;
            self.log(&msg);
        }
        if kind.is_none() && self.engine.is_none() {
            // première visite : détection du moteur (une Discourse se lit par son API JSON)
            let url = self.site.str_of("url").to_string();
            let r = self.fetch(&url)?;
            let detected = detect_engine(&r.text, &r.url);
            self.prefetched.insert(url, r);
            self.engine = Some(detected);
            kind = api_sources::api_kind(&self.site, self.engine.as_deref());
        }
        if let Some(k) = kind {
            self.engine = Some(k.to_string());
            return self.run_api(k, t0);
        }
        let mut starts = vec![self.site.str_of("url").to_string()];
        let extra = self.site.str_of("start_urls").to_string();
        starts.extend(py_splitlines(&extra).map(py_strip).filter(|u| !u.is_empty()).map(str::to_string));
        for s in &starts {
            let canon = page_canon(s).unwrap_or_else(|| s.clone());
            self.db.upsert_forum(self.sid, s, &canon, "", 0)?;
        }
        match self.crawl_all() {
            Ok(()) | Err(CrawlError::Budget) => {}
            Err(e) => return Err(e),
        }
        Ok(self.result(t0))
    }

    fn crawl_all(&mut self) -> CrawlResult<()> {
        // A. nouveautés : page 1 des forums (40 % du budget au maximum)
        let listing_budget = 3.max((self.budget as f64 * 0.4) as i64);
        let mut crawled: HashSet<i64> = HashSet::new();
        let mut stop = false;
        while !stop {
            // la liste est relue à chaque tour : les sous-forums découverts sont visités dans la même MAJ
            let forums: Vec<Row> = self
                .db
                .forums_to_crawl(self.sid, 5000)?
                .into_iter()
                .filter(|f| !crawled.contains(&f.i64_of("id")))
                .collect();
            if forums.is_empty() {
                break;
            }
            for f in &forums {
                if !crawled.is_empty() && self.stats.pages >= listing_budget {
                    stop = true;
                    break;
                }
                let is_start = crawled.is_empty() && f.i64_of("depth") == 0;
                crawled.insert(f.i64_of("id"));
                let url = f.str_of("url").to_string();
                self.crawl_forum(f, &url, true, is_start)?;
                if f.i64_of("depth") == 0 && crawled.len() == 1 {
                    break; // relire la liste après la page d'accueil (sous-forums à visiter en priorité)
                }
            }
        }
        // B. sujets en attente
        self.crawl_threads()?;
        // C. historique : pages anciennes des forums, puis leurs sujets
        while self.budget_left() > 0 {
            let pending: Vec<Row> = self
                .db
                .forums_to_crawl(self.sid, 5000)?
                .into_iter()
                .filter(|f| f.opt_str("backfill_url").is_some() && f.i64_of("backfill_done") == 0)
                .collect();
            if pending.is_empty() {
                break;
            }
            for f in &pending {
                if self.budget_left() <= 0 {
                    break;
                }
                let url = f.str_of("backfill_url").to_string();
                self.crawl_forum(f, &url, false, false)?;
                self.crawl_threads()?;
            }
        }
        Ok(())
    }

    fn run_api(&mut self, kind: &str, t0: Instant) -> CrawlResult<CrawlOutcome> {
        match api_sources::crawl(self, kind) {
            Ok(()) | Err(CrawlError::Budget) => {}
            Err(e) => return Err(e),
        }
        Ok(self.result(t0))
    }

    fn result(&self, t0: Instant) -> CrawlOutcome {
        let q = self.db.queue_size(self.sid).unwrap_or(0);
        let s = self.stats;
        let mut detail =
            format!("{} pages lues, {} nouveaux messages, {} sujets mis à jour", s.pages, s.new_posts, s.threads);
        if s.title_only != 0 {
            detail += &format!(", {} sujets réservés aux membres (titre seul)", s.title_only);
        }
        if s.errors != 0 {
            detail += &format!(", {} erreurs", s.errors);
        }
        if q != 0 {
            detail += &format!(" — {q} sujets en attente pour la prochaine MAJ");
        }
        let mut status = if s.errors == 0 || s.new_posts > 0 { "ok" } else { "partiel" };
        // (correction : des sujets connus et inchangés ne signifient pas « aucun contenu reconnu »)
        if s.pages > 0 && s.new_posts == 0 && s.threads == 0 && s.title_only == 0 && s.skipped == 0 && q == 0 {
            status = "vide";
            detail += " — aucun sujet reconnu : vérifiez l'adresse (page d'accueil du forum) ou le moteur.";
        }
        CrawlOutcome {
            status: status.to_string(),
            detail,
            engine: self.engine.clone(),
            seconds: (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0,
            stats: s,
        }
    }

    // ------------------------------------------------------------------ forums
    fn crawl_forum(&mut self, forum: &Row, start: &str, recent: bool, is_start: bool) -> CrawlResult<()> {
        let fid = forum.i64_of("id");
        let depth = forum.i64_of("depth");
        let mut url = Some(start.to_string()).filter(|u| !u.is_empty());
        let mut pages = 0;
        while let Some(u) = url.take() {
            if self.stats.pages >= self.budget {
                return Err(CrawlError::Budget);
            }
            let r = match self.fetch(&u) {
                Ok(r) => r,
                Err(CrawlError::Fetch(e)) => {
                    if is_start || matches!(e, FetchError::Stop) {
                        return Err(e.into());
                    }
                    match &e {
                        FetchError::Protected { .. } | FetchError::Login { .. } => {
                            self.log(&format!("Accès refusé à {u}"));
                            self.db.mark_forum(fid, None, Some(true))?;
                        }
                        FetchError::Robots { .. } => {
                            self.log(&e.to_string());
                            self.db.mark_forum(fid, None, Some(true))?;
                        }
                        _ => {
                            self.error(&u, &e)?;
                            self.db.mark_forum(fid, None, None)?;
                        }
                    }
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            let data = analyze(&r.text, &r.url, self.engine.as_deref(), self.lang.as_deref());
            if !self.forced_engine && data.engine != "generic" {
                self.engine = Some(data.engine.clone());
            }
            if is_start && LOGIN_MARKERS.is_match(head(&r.text, 100000)) && data.threads.is_empty() && data.forums.is_empty()
            {
                return Err(FetchError::Login {
                    msg: "La page d'accueil du forum demande une connexion.".into(),
                    status: None,
                }
                .into());
            }
            for (fu, ft) in &data.forums {
                if self.allowed(fu) && depth < MAX_DEPTH {
                    let canon = page_canon(fu).unwrap_or_else(|| fu.clone());
                    self.db.upsert_forum(self.sid, fu, &canon, ft, depth + 1)?;
                }
            }
            let forum_name = if data.title.is_empty() { forum.str_of("title").to_string() } else { data.title.clone() };
            let changed = self.enqueue_threads(&data.threads, &forum_name, recent)?;
            pages += 1;
            let nxt = data.next_url.clone().filter(|n| !n.is_empty() && self.allowed(n));
            if recent {
                let has_backfill = forum.opt_str("backfill_url").is_some();
                let backfill_done = forum.i64_of("backfill_done") != 0;
                let bf_url = (!has_backfill && !backfill_done).then_some(Some(nxt.as_deref().unwrap_or("")));
                let bf_done = (nxt.is_none() && !has_backfill).then_some(true);
                self.db.mark_forum(fid, bf_url, bf_done)?;
                // forum très actif : on continue tant que la majorité des sujets a changé (3 pages max)
                if nxt.is_some()
                    && !data.threads.is_empty()
                    && changed as f64 >= data.threads.len() as f64 * 0.5
                    && pages < 3
                {
                    url = nxt;
                    continue;
                }
                return Ok(());
            }
            // remontée dans l'historique : une page par appel
            self.db.mark_forum(fid, Some(Some(nxt.as_deref().unwrap_or(""))), Some(nxt.is_none()))?;
            return Ok(());
        }
        Ok(())
    }

    fn enqueue_threads(&mut self, threads: &[ThreadLink], forum_name: &str, recent: bool) -> CrawlResult<i64> {
        let mut items: Vec<(String, String, String, Value, f64)> = Vec::new();
        let mut changed = 0;
        let now_ts = unix_f64();
        for t in threads {
            if !self.allowed(&t.url) {
                continue;
            }
            let canon = page_canon(&t.url).unwrap_or_else(|| t.url.clone());
            let sig = format!(
                "{}|{}",
                t.replies.map(|r| r.to_string()).unwrap_or_default(),
                match &t.last_date {
                    Some(d) => iso(d),
                    None => t.last_raw.clone(),
                }
            );
            let ex = self.db.get_thread(self.sid, &canon)?;
            if let Some(ex) = &ex {
                let same_sig = ex.get("listing_sig").and_then(|v| v.as_str()) == Some(sig.as_str());
                let fetched = ex.i64_of("pages_fetched") != 0;
                if same_sig && (fetched || ex.i64_of("title_only") != 0) && sig != "|" {
                    self.stats.skipped += 1;
                    continue;
                }
                if sig == "|" && fetched && !recent {
                    continue;
                }
            }
            changed += 1;
            let ts = match &t.last_date {
                Some(d) => local_timestamp(d),
                None if recent => now_ts,
                None => now_ts - 86400.0 * 365.0 * 5.0,
            };
            let prio = ts / 1e9 + if recent { 0.5 } else { 0.0 } - if t.sticky { 0.3 } else { 0.0 };
            items.push((
                t.url.clone(),
                canon,
                "thread".into(),
                json!({"title": t.title, "replies": t.replies, "last": iso_opt(t.last_date), "last_raw": t.last_raw,
                       "sig": sig, "forum": forum_name, "changed": ex.is_some()}),
                prio,
            ));
        }
        self.db.enqueue(self.sid, &items)?;
        Ok(changed)
    }

    // ------------------------------------------------------------------ sujets
    fn crawl_threads(&mut self) -> CrawlResult<()> {
        while self.budget_left() > 0 {
            let limit = 30 + self.seen_queue.len() as i64;
            let batch: Vec<QueueItem> = self
                .db
                .dequeue(self.sid, "thread", limit)?
                .into_iter()
                .filter(|b| !self.seen_queue.contains(&b.id))
                .take(30)
                .collect();
            if batch.is_empty() {
                return Ok(());
            }
            for item in batch {
                self.seen_queue.insert(item.id);
                if self.budget_left() <= 0 {
                    return Err(CrawlError::Budget);
                }
                let done = match self.crawl_thread(&item) {
                    Ok(d) => d,
                    Err(CrawlError::Fetch(e)) => match e {
                        FetchError::Stop => return Err(e.into()),
                        FetchError::Protected { .. } | FetchError::Login { .. } => {
                            self.store_title_only(&item)?;
                            Done::Yes
                        }
                        FetchError::Robots { .. } => {
                            self.log(&e.to_string());
                            self.store_title_only(&item)?;
                            Done::Yes
                        }
                        FetchError::Net { .. } => {
                            self.error(&item.url, &e)?;
                            Done::No
                        }
                    },
                    Err(e) => return Err(e),
                };
                match done {
                    Done::Requeued => continue,
                    Done::Yes => self.db.queue_done(item.id)?,
                    Done::No => self.db.queue_failed(item.id)?,
                }
            }
        }
        Ok(())
    }

    fn store_title_only(&mut self, item: &QueueItem) -> CrawlResult<()> {
        let meta = item.meta.as_object().cloned().unwrap_or_default();
        let Some(title) = meta_str(&meta, "title") else { return Ok(()) };
        let canon = item.canon.clone();
        let ex = self.db.get_thread(self.sid, &canon)?;
        let forum = meta.get("forum").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let tv = thread_vehicle(&title, "", &forum);
        let fetched = ex.as_ref().is_some_and(|e| e.i64_of("pages_fetched") != 0);
        let mut f = Row::new();
        f.insert("url".into(), Value::from(item.url.clone()));
        f.insert("title".into(), Value::from(title.clone()));
        f.insert("forum_name".into(), Value::from(forum.clone()));
        f.insert("last_post_at".into(), meta.get("last").cloned().unwrap_or(Value::Null));
        f.insert("replies".into(), meta.get("replies").cloned().unwrap_or(Value::Null));
        f.insert("title_only".into(), Value::from(if fetched { 0 } else { 1 }));
        f.insert("listing_sig".into(), meta.get("sig").cloned().unwrap_or(Value::Null));
        f.insert("fetched_at".into(), Value::from(now_iso()));
        f.insert("lang".into(), opt_value(self.lang.clone()));
        vehicle_fields(&mut f, tv.as_ref());
        let tid = self.db.upsert_thread(self.sid, &canon, &f)?;
        if fetched {
            return Ok(());
        }
        let last = meta_str(&meta, "last").and_then(|s| parse_iso(&s));
        let src = PostSrc {
            date: last,
            date_raw: meta.get("last_raw").and_then(|v| v.as_str()).map(str::to_string),
            url: Some(item.url.clone()),
            is_title: true,
            ..Default::default()
        };
        let p = prepare_post(src, &title, self.lang.as_deref(), tv.as_ref());
        let n = self.db.insert_posts(tid, self.sid, &[p], &title)?;
        if n > 0 {
            self.stats.title_only += 1;
        }
        Ok(())
    }

    fn crawl_thread(&mut self, item: &QueueItem) -> CrawlResult<Done> {
        let meta = item.meta.as_object().cloned().unwrap_or_default();
        let canon = item.canon.clone();
        let ex = self.db.get_thread(self.sid, &canon)?;
        let resume = meta_str(&meta, "resume_url");
        let mut url = Some(resume.clone().unwrap_or_else(|| item.url.clone()));
        if let Some(e) = &ex {
            if e.i64_of("pages_fetched") != 0 && e.opt_str("last_page_url").is_some() && resume.is_none() {
                url = Some(e.str_of("last_page_url").to_string()); // sujet déjà lu : reprise à la dernière page connue
            }
        }
        let mut title = meta_str(&meta, "title")
            .or_else(|| ex.as_ref().and_then(|e| e.opt_str("title").map(str::to_string)))
            .unwrap_or_default();
        let mut forum = meta_str(&meta, "forum")
            .or_else(|| ex.as_ref().and_then(|e| e.opt_str("forum_name").map(str::to_string)))
            .unwrap_or_default();
        let mut tv: Option<Vehicle> = ex.as_ref().and_then(stored_vehicle);
        let mut pages = 0i64;
        let mut last_url: Option<String> = None;
        let mut tid: Option<i64> = ex.as_ref().map(|e| e.i64_of("id"));
        let mut position = match tid {
            Some(t) => self.db.thread_post_count(t)?,
            None => 0,
        };
        while let Some(u) = url.clone().filter(|u| !u.is_empty()) {
            if pages >= self.max_thread_pages {
                break;
            }
            let r = self.fetch(&u)?;
            let data = analyze(&r.text, &r.url, self.engine.as_deref(), self.lang.as_deref());
            let mut posts: Vec<PostData> = data.posts.clone();
            if posts.is_empty() {
                if pages == 0 && LOGIN_MARKERS.is_match(head(&r.text, 200000)) && data.has_login_form {
                    self.store_title_only(item)?;
                    return Ok(Done::Yes);
                }
                if pages == 0 && ex.is_none() {
                    let txt = single_page_text(&r.text);
                    if char_len(&txt) >= 200 {
                        posts = vec![PostData {
                            content: take_chars(&txt, 20000).to_string(),
                            url: r.url.clone(),
                            ..Default::default()
                        }];
                    }
                }
                if posts.is_empty() {
                    if pages == 0 && ex.is_none() {
                        self.store_title_only(item)?;
                    }
                    // Correction par rapport à la version Python : une page sans message ne remet pas le
                    // sujet en file d'attente (il était sinon relu à chaque MAJ sans fin).
                    url = None;
                    break;
                }
            }
            if !data.title.is_empty() && (title.is_empty() || pages == 0) {
                title = data.title.clone();
            }
            if let Some(c) = data.breadcrumb.iter().filter(|c| !c.is_empty() && **c != title).last() {
                forum = c.clone();
            }
            if tv.is_none() {
                tv = thread_vehicle(&title, posts.first().map(|p| p.content.as_str()).unwrap_or(""), &forum);
            }
            let mut prepared = Vec::with_capacity(posts.len());
            for p in posts {
                position += 1;
                let src = PostSrc {
                    content: p.content,
                    author: Some(p.author),
                    date_raw: Some(p.date_raw),
                    date: p.date,
                    ext_id: Some(p.ext_id),
                    url: Some(p.url),
                    position: Some(position),
                    is_title: false,
                };
                prepared.push(prepare_post(src, &title, self.lang.as_deref(), tv.as_ref()));
            }
            let first_date = prepared.iter().find_map(|x| x.posted_at.clone());
            let last_date = prepared.iter().filter_map(|x| x.posted_at.clone()).max();
            let langs: Vec<String> = prepared.iter().filter_map(|x| x.lang.clone()).collect();
            let mut fields = Row::new();
            fields.insert("url".into(), Value::from(item.url.clone()));
            fields.insert("title".into(), Value::from(title.clone()));
            fields.insert("forum_name".into(), Value::from(forum.clone()));
            fields.insert("title_only".into(), Value::from(0));
            fields.insert("lang".into(), opt_value(most_common(&langs).or_else(|| self.lang.clone())));
            vehicle_fields(&mut fields, tv.as_ref());
            if ex.is_none() && pages == 0 {
                if let Some(fd) = &first_date {
                    fields.insert("created_at".into(), Value::from(fd.clone()));
                }
            }
            if let Some(ld) = &last_date {
                let prev = ex.as_ref().map(|e| e.str_of("last_post_at").to_string()).unwrap_or_default();
                fields.insert("last_post_at".into(), Value::from(if *ld >= prev { ld.clone() } else { prev }));
            }
            if let Some(rp) = meta.get("replies").filter(|v| !v.is_null()) {
                fields.insert("replies".into(), rp.clone());
            }
            let old_title = ex.as_ref().and_then(|e| e.opt_str("title").map(str::to_string));
            let t = self.db.upsert_thread(self.sid, &canon, &fields)?;
            tid = Some(t);
            if ex.is_some() && old_title.as_ref().is_some_and(|o| *o != title) {
                self.db.update_thread_title_fts(t, &title)?;
            }
            let new = self.db.insert_posts(t, self.sid, &prepared, &title)? as i64;
            self.stats.new_posts += new;
            pages += 1;
            last_url = Some(r.url.clone());
            url = data
                .next_url
                .clone()
                .filter(|n| !n.is_empty() && page_canon(n) == page_canon(&r.url) && self.allowed(n));
        }
        if let Some(t) = tid {
            let done_pages = ex.as_ref().map(|e| e.i64_of("pages_fetched")).unwrap_or(0) + pages;
            let mut upd = Row::new();
            upd.insert("pages_fetched".into(), Value::from(done_pages));
            upd.insert("fetched_at".into(), Value::from(now_iso()));
            upd.insert("listing_sig".into(), meta.get("sig").cloned().unwrap_or(Value::Null));
            if let Some(lu) = &last_url {
                upd.insert("last_page_url".into(), Value::from(lu.clone()));
            }
            let _ = t;
            self.db.upsert_thread(self.sid, &canon, &upd)?;
            self.stats.threads += 1;
        }
        if let Some(u) = url.filter(|u| !u.is_empty()) {
            // sujet très long : la suite sera lue plus tard (même MAJ s'il reste du budget, sinon la suivante)
            let mut m = meta.clone();
            m.insert("resume_url".into(), Value::from(u));
            self.db.requeue(item.id, &Value::Object(m), -1.0)?;
            return Ok(Done::Requeued);
        }
        Ok(Done::Yes)
    }
}
