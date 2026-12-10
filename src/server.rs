//! Serveur HTTP local : interface HTML (fichiers embarqués) et API JSON utilisée par l'interface.
//!
//! Le serveur n'écoute que sur 127.0.0.1. Il refuse les autres noms d'hôte (protection « DNS rebinding ») et
//! exige l'en-tête `X-AFS: 1` pour toute modification (un autre site web ne peut pas l'envoyer).

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use rusqlite::ErrorCode;
use serde_json::{json, Map, Value};
use tiny_http::{Header, Method, Request, Response};

use crate::applog;
use crate::collect::engines::truthy;
use crate::collect::fetcher::parse_cookies;
use crate::collect::runner::{status_label, test_site, STATUS_LABELS};
use crate::config::{self, access_types, default_settings, engines, is_language, languages, APP_NAME, VERSION};
use crate::db::{Db, DbError, Row, RowExt};
use crate::extract::{category_label, CATEGORY_KEYS};
use crate::ingest::py_strip;
use crate::search::Filters;
use crate::state::{display, App, Services};
use crate::textnorm::take_chars;

const MAX_BODY: u64 = 32 * 1024 * 1024;
const MASK: &str = "•••";

// ------------------------------------------------------------------------------ interface embarquée

static INDEX: LazyLock<String> = LazyLock::new(|| {
    include_str!("../ui/index.html").replace("__APP_NAME__", APP_NAME).replace("__VERSION__", VERSION)
});

fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match name {
        "app.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/app.js")),
        "style.css" => ("text/css; charset=utf-8", include_bytes!("../ui/style.css")),
        "icon.png" => ("image/png", include_bytes!("../ui/icon.png")),
        "merci.png" => ("image/png", include_bytes!("../ui/merci.png")),
        _ => return None,
    })
}

const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self'; script-src 'self'; connect-src 'self'; \
                   object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

// ------------------------------------------------------------------------------ réponses

pub struct Reply {
    status: u16,
    ctype: &'static str,
    body: Vec<u8>,
    cache: &'static str,
    extra: Vec<(&'static str, String)>,
}

impl Reply {
    fn json_status(status: u16, v: &Value) -> Reply {
        Reply {
            status,
            ctype: "application/json; charset=utf-8",
            body: serde_json::to_vec(v).unwrap_or_default(),
            cache: "no-store",
            extra: Vec::new(),
        }
    }
    fn json(v: Value) -> Reply {
        Reply::json_status(200, &v)
    }
}

/// Erreur renvoyée à l'interface : `{"error": message}` (+ `datadir_error` si le dossier des données est en cause).
pub struct HttpError {
    status: u16,
    msg: String,
    datadir: bool,
}

impl HttpError {
    fn new(status: u16, msg: impl Into<String>) -> HttpError {
        HttpError { status, msg: msg.into(), datadir: false }
    }
    fn not_found() -> HttpError {
        HttpError::new(404, "Introuvable.")
    }
}

/// Erreur SQLite due au dossier des données (disque réseau déconnecté, droits, fichier endommagé…) ?
fn is_datadir_failure(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _) if matches!(f.code,
        ErrorCode::CannotOpen | ErrorCode::SystemIoFailure | ErrorCode::ReadOnly | ErrorCode::DiskFull
        | ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt))
}

impl From<DbError> for HttpError {
    fn from(e: DbError) -> HttpError {
        match &e {
            DbError::Invalid(m) => HttpError::new(400, m.clone()),
            DbError::Sql(se) => {
                let busy = matches!(se, rusqlite::Error::SqliteFailure(f, _)
                    if matches!(f.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked));
                let datadir = is_datadir_failure(se);
                HttpError { status: if busy || datadir { 503 } else { 500 }, msg: e.to_string(), datadir }
            }
        }
    }
}

type Res = Result<Reply, HttpError>;

// ------------------------------------------------------------------------------ requête

struct Ctx<'a> {
    app: &'a App,
    method: Method,
    path: String,
    query: HashMap<String, String>,
    body: Vec<u8>,
}

impl Ctx<'_> {
    fn arg(&self, k: &str) -> Option<&str> {
        self.query.get(k).map(String::as_str).filter(|v| !v.is_empty())
    }
    fn flag(&self, k: &str) -> bool {
        self.query.get(k).map(|v| v != "0").unwrap_or(true)
    }
    /// Corps JSON (objet) ; vide ou invalide → objet vide.
    fn json(&self) -> Map<String, Value> {
        serde_json::from_slice::<Value>(&self.body).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
    }
    fn svc(&self) -> Result<Arc<Services>, HttpError> {
        self.app.services().map_err(|msg| HttpError { status: 503, msg, datadir: true })
    }
}

fn header<'r>(rq: &'r Request, name: &'static str) -> Option<&'r str> {
    rq.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// Nom d'hôte de la requête limité à cet ordinateur.
fn host_allowed(host: &str) -> bool {
    let h = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map(|(a, _)| a).unwrap_or(host)
    };
    matches!(h.to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1")
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        out.entry(k.into_owned()).or_insert_with(|| v.into_owned());
    }
    out
}

/// Traite une requête (appelé par les fils du serveur).
pub fn handle(app: &App, mut rq: Request) {
    let method = rq.method().clone();
    let url = rq.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
    let reply = if !header(&rq, "Host").is_some_and(host_allowed) {
        Err(HttpError::new(403, "Accès refusé."))
    } else if !matches!(method, Method::Get | Method::Head) && header(&rq, "X-AFS") != Some("1") {
        Err(HttpError::new(403, "Requête refusée."))
    } else {
        let mut body = Vec::new();
        if matches!(method, Method::Post | Method::Put | Method::Patch | Method::Delete) {
            let _ = rq.as_reader().take(MAX_BODY).read_to_end(&mut body);
        }
        let ctx = Ctx { app, method: method.clone(), path: path.to_string(), query: parse_query(query), body };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| route(&ctx))) {
            Ok(r) => r,
            Err(p) => {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                applog::error(&format!("Erreur interne sur {method} {path} : {msg}"));
                Err(HttpError::new(500, format!("Erreur interne : {msg}")))
            }
        }
    };
    let reply = match reply {
        Ok(r) => r,
        Err(e) => {
            if e.datadir {
                app.note_data_error(&e.msg);
            }
            if e.status >= 500 && e.status != 501 && !e.datadir {
                applog::warn(&format!("{method} {path} → {} : {}", e.status, e.msg));
            }
            let mut v = json!({"error": e.msg});
            if e.datadir {
                v["datadir_error"] = Value::Bool(true);
            }
            Reply::json_status(e.status, &v)
        }
    };
    respond(rq, reply, method == Method::Head);
}

fn respond(rq: Request, r: Reply, head: bool) {
    let html = r.ctype.starts_with("text/html");
    let body = if head { Vec::new() } else { r.body };
    let mut resp = Response::from_data(body).with_status_code(r.status);
    let mut headers = vec![
        ("Content-Type", r.ctype.to_string()),
        ("Cache-Control", r.cache.to_string()),
        ("X-Content-Type-Options", "nosniff".into()),
        ("Referrer-Policy", "no-referrer".into()),
        ("X-Frame-Options", "DENY".into()),
    ];
    if html {
        headers.push(("Content-Security-Policy", CSP.into()));
    }
    headers.extend(r.extra);
    for (k, v) in headers {
        if let Ok(h) = Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            resp.add_header(h);
        }
    }
    let _ = rq.respond(resp);
}

// ------------------------------------------------------------------------------ routes

fn route(c: &Ctx) -> Res {
    let segs: Vec<&str> = c.path.trim_start_matches('/').split('/').collect();
    let m = &c.method;
    let get = matches!(m, Method::Get | Method::Head);
    let post = *m == Method::Post;
    let put = *m == Method::Put;
    let delete = *m == Method::Delete;
    match segs.as_slice() {
        [""] if get => Ok(Reply {
            status: 200,
            ctype: "text/html; charset=utf-8",
            body: INDEX.as_bytes().to_vec(),
            cache: "no-store",
            extra: Vec::new(),
        }),
        ["static", name] | [name @ "favicon.ico"] if get => {
            let name = if *name == "favicon.ico" { "icon.png" } else { name };
            let (ctype, data) = asset(name).ok_or_else(HttpError::not_found)?;
            Ok(Reply { status: 200, ctype, body: data.to_vec(), cache: "public, max-age=604800", extra: Vec::new() })
        }
        ["api", "ping"] if get => ping(c),
        ["api", "bye"] if post => {
            c.app.bye(c.json().get("c").and_then(|v| v.as_str()).unwrap_or(""));
            Ok(Reply::json(json!({"ok": true})))
        }
        ["api", "quit"] if post => {
            applog::info("Fermeture demandée depuis l'interface.");
            c.app.request_quit();
            Ok(Reply::json(json!({"ok": true})))
        }
        ["api", "meta"] if get => Ok(Reply::json(meta(c.app))),
        ["api", "stats"] if get => stats(c),
        ["api", "filters"] if get => filters(c),
        ["api", "search"] if get => search(c),
        ["api", "post", id] if get => post_detail(c, id),
        ["api", "translate"] if post => translate(c),
        ["api", "sites"] if get => {
            let s = c.svc()?;
            Ok(Reply::json(Value::Array(s.db.list_sites()?.into_iter().map(site_public).collect())))
        }
        ["api", "sites"] if post => {
            let s = c.svc()?;
            let sid = s.db.add_site(&c.json())?;
            site_reply(&s.db, sid)
        }
        ["api", "sites", "export"] if get => export_sites(c),
        ["api", "sites", "import"] if post => import_sites(c),
        ["api", "sites", "import-seed"] if post => {
            let s = c.svc()?;
            Ok(Reply::json(json!({"added": s.db.import_seed()?})))
        }
        ["api", "sites", "bulk"] if post => bulk(c),
        ["api", "sites", id] if get => {
            let s = c.svc()?;
            site_reply(&s.db, parse_id(id)?)
        }
        ["api", "sites", id] if put => {
            let s = c.svc()?;
            let sid = parse_id(id)?;
            s.db.get_site(sid)?.ok_or_else(HttpError::not_found)?;
            s.db.update_site(sid, &c.json())?;
            site_reply(&s.db, sid)
        }
        ["api", "sites", id] if delete => {
            let s = c.svc()?;
            let sid = parse_id(id)?;
            not_during_update(&s)?;
            s.db.delete_site(sid)?;
            Ok(Reply::json(json!({"ok": true})))
        }
        ["api", "sites", id, "clear"] if post => {
            let s = c.svc()?;
            let sid = parse_id(id)?;
            not_during_update(&s)?;
            s.db.clear_site_data(sid)?;
            Ok(Reply::json(json!({"ok": true})))
        }
        ["api", "sites", id, "test"] if post => {
            let s = c.svc()?;
            let site = s.db.get_site(parse_id(id)?)?.ok_or_else(HttpError::not_found)?;
            Ok(Reply::json(test_site(&site, &s.db.get_settings())))
        }
        ["api", "update"] if post => {
            let s = c.svc()?;
            let ids = c.json().get("site_ids").and_then(|v| v.as_array()).map(|a| {
                a.iter()
                    .filter_map(|x| x.as_i64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok())))
                    .collect::<Vec<i64>>()
            });
            let (ok, msg) = s.updates.start(ids);
            Ok(Reply::json_status(if ok { 200 } else { 409 }, &json!({"ok": ok, "message": msg})))
        }
        ["api", "update", "stop"] if post => {
            let s = c.svc()?;
            s.updates.stop();
            Ok(Reply::json(json!({"ok": true})))
        }
        ["api", "update", "status"] if get => {
            let s = c.svc()?;
            Ok(Reply::json(s.updates.status()))
        }
        ["api", "settings"] if get => {
            let s = c.svc()?;
            Ok(Reply::json(public_settings(s.db.get_settings())))
        }
        ["api", "settings"] if put => {
            let s = c.svc()?;
            let mut b = c.json();
            for k in ["deepl_key", "libretranslate_key"] {
                if b.get(k).and_then(|v| v.as_str()) == Some(MASK) {
                    b.remove(k);
                }
            }
            Ok(Reply::json(public_settings(s.db.set_settings(&b)?)))
        }
        ["api", "datadir"] if get => Ok(Reply::json(c.app.info())),
        ["api", "datadir"] if post => {
            let b = c.json();
            let path = b.get("path").and_then(|v| v.as_str()).unwrap_or("");
            let mode = b.get("mode").and_then(|v| v.as_str()).unwrap_or("use");
            c.app.switch(path, mode).map(Reply::json).map_err(|(st, msg)| HttpError::new(st, msg))
        }
        ["api", "datadir", "check"] if post => {
            let b = c.json();
            Ok(Reply::json(c.app.check(b.get("path").and_then(|v| v.as_str()).unwrap_or(""))))
        }
        ["api", "datadir", "retry"] if post => Ok(Reply::json(c.app.retry())),
        ["api", "datadir", "browse"] if post => browse(c),
        ["api", "datadir", "open"] if post => {
            let dir = c.app.current_dir();
            if !dir.is_dir() {
                return Err(HttpError::new(404, "Dossier introuvable."));
            }
            if !open_path(&display(&dir)) {
                return Err(HttpError::new(500, "Impossible d'ouvrir le dossier."));
            }
            Ok(Reply::json(json!({"ok": true})))
        }
        _ => {
            if c.path.starts_with("/api/") || c.path.starts_with("/static/") {
                Err(HttpError::not_found())
            } else {
                Err(HttpError::new(404, "Page introuvable."))
            }
        }
    }
}

fn parse_id(s: &str) -> Result<i64, HttpError> {
    s.parse::<i64>().map_err(|_| HttpError::not_found())
}

fn not_during_update(s: &Services) -> Result<(), HttpError> {
    if s.updates.running() {
        Err(HttpError::new(409, "Impossible pendant une mise à jour."))
    } else {
        Ok(())
    }
}

// ------------------------------------------------------------------------------ présence / méta

fn ping(c: &Ctx) -> Res {
    if let Some(cid) = c.arg("c") {
        c.app.touch(cid);
    }
    // aucun accès au disque ici : la réponse doit rester immédiate même si le disque réseau ne répond plus
    Ok(Reply::json(json!({
        "app": APP_NAME, "version": VERSION, "ok": true, "data_ok": c.app.data_ok(),
        "running": c.app.update_running(), "remote": c.app.remote(),
    })))
}

fn meta(app: &App) -> Value {
    let mut cats = Map::new();
    for k in CATEGORY_KEYS {
        cats.insert(k.into(), Value::from(category_label(k)));
    }
    let mut labels = Map::new();
    for (k, v) in STATUS_LABELS {
        labels.insert(k.into(), Value::from(v));
    }
    json!({
        "version": VERSION, "app": APP_NAME, "access_types": access_types(), "languages": languages(),
        "engines": engines(), "categories": cats, "status_labels": labels, "default_settings": default_settings(),
        "data_ok": app.data_ok(),
    })
}

fn stats(c: &Ctx) -> Res {
    let s = c.svc()?;
    let mut st = s.db.stats()?;
    st.insert("update_running".into(), Value::Bool(s.updates.running()));
    st.insert("data_dir".into(), Value::from(display(&s.dir)));
    st.insert("data_network".into(), Value::Bool(config::is_network_path(&s.dir)));
    Ok(Reply::json(Value::Object(st)))
}

fn filters(c: &Ctx) -> Res {
    let s = c.svc()?;
    let st = s.db.stats()?;
    let key = format!("{}|{}", st.get("posts").cloned().unwrap_or_default(), st.get("last_update").cloned().unwrap_or_default());
    if let Some((k, v)) = s.filters_cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if *k == key {
            return Ok(Reply::json(v.clone()));
        }
    }
    let makes = s.db.query(
        "SELECT make, SUM(n) n FROM ( \
         SELECT vehicle_make make, COUNT(*) n FROM threads WHERE vehicle_make IS NOT NULL GROUP BY 1 \
         UNION ALL SELECT vehicle_make, COUNT(*) FROM posts WHERE vehicle_make IS NOT NULL GROUP BY 1) \
         WHERE make<>'' GROUP BY make ORDER BY n DESC",
        &[],
    )?;
    let sites = s.db.query("SELECT id, name, posts_count FROM sites WHERE posts_count>0 ORDER BY name COLLATE NOCASE", &[])?;
    let langs = st.get("languages").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let data = json!({
        "makes": makes.iter().map(|r| json!({"id": r.get("make"), "n": r.get("n")})).collect::<Vec<_>>(),
        "sites": sites.iter().map(|r| json!({"id": r.get("id"), "name": r.get("name"), "n": r.get("posts_count")})).collect::<Vec<_>>(),
        "langs": langs.iter().map(|r| json!({"id": r.get("lang"), "n": r.get("n")})).collect::<Vec<_>>(),
    });
    *s.filters_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((key, data.clone()));
    Ok(Reply::json(data))
}

// ------------------------------------------------------------------------------ recherche

/// Langues dans lesquelles la requête est traduite (réglage, ou langues présentes dans la base).
fn query_languages(db: &Db, settings: &Row) -> Vec<String> {
    let ql = settings.get("query_languages").filter(|v| truthy(v)).map(|v| match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    });
    let ql = ql.unwrap_or_else(|| "auto".into());
    let n = settings.opt_i64("max_query_languages").unwrap_or(6).max(1);
    let langs: Vec<String> = if ql == "auto" {
        db.content_languages(n + 1)
    } else {
        ql.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
    };
    langs.into_iter().filter(|l| is_language(l) && l != "auto").take((n + 1) as usize).collect()
}

fn search(c: &Ctx) -> Res {
    let s = c.svc()?;
    let settings = s.db.get_settings();
    let filters = Filters {
        site: c.arg("site").map(str::to_string),
        lang: c.arg("lang").map(str::to_string),
        make: c.arg("make").map(str::to_string),
        date_from: c.arg("date_from").map(str::to_string),
        date_to: c.arg("date_to").map(str::to_string),
    };
    let page = c.query.get("page").and_then(|p| p.trim().parse::<i64>().ok()).unwrap_or(1).max(1);
    let per_page = settings.opt_i64("results_per_page").unwrap_or(25).clamp(1, 200);
    let langs = query_languages(&s.db, &settings);
    let mut res = s.engine.search(
        c.query.get("q").map(String::as_str).unwrap_or(""),
        page,
        per_page,
        &filters,
        c.arg("sort").unwrap_or("pertinence"),
        c.flag("translate"),
        c.flag("fuzzy"),
        &langs,
    );
    res["auto_translate"] = Value::Bool(settings.get("auto_translate_results").map(truthy).unwrap_or(true));
    Ok(Reply::json(res))
}

fn post_detail(c: &Ctx, id: &str) -> Res {
    let s = c.svc()?;
    let id = parse_id(id)?;
    let langs = if c.flag("translate") { query_languages(&s.db, &s.db.get_settings()) } else { Vec::new() };
    let q = c.query.get("q").map(String::as_str).unwrap_or("");
    s.engine.post_detail(id, q, &langs).map(Reply::json).ok_or_else(HttpError::not_found)
}

fn translate(c: &Ctx) -> Res {
    let s = c.svc()?;
    let b = c.json();
    let items = b.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let q = b.get("q").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let tgt = b.get("target").and_then(|v| v.as_str()).filter(|t| !t.is_empty()).unwrap_or("fr").to_string();
    // regroupement par langue d'origine (ordre d'apparition conservé)
    let mut by_lang: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for it in items.iter().take(60) {
        let Some(it) = it.as_object() else { continue };
        let text = take_chars(it.get("text").and_then(|v| v.as_str()).unwrap_or(""), 5000).to_string();
        if py_strip(&text).is_empty() {
            continue;
        }
        let lang = it.get("lang").and_then(|v| v.as_str()).filter(|l| !l.is_empty()).unwrap_or("auto").to_string();
        let key = match it.get("key") {
            Some(Value::String(k)) => k.clone(),
            Some(Value::Null) | None => "None".into(),
            Some(other) => other.to_string(),
        };
        match by_lang.iter_mut().find(|(l, _)| *l == lang) {
            Some((_, lst)) => lst.push((key, text)),
            None => by_lang.push((lang, vec![(key, text)])),
        }
    }
    let mut provider: Option<String> = None;
    let mut done: Vec<(String, String)> = Vec::new();
    for (lang, lst) in &by_lang {
        let texts: Vec<String> = lst.iter().map(|(_, t)| t.clone()).collect();
        let (res, prov) = s.translator.translate_many(&texts, &tgt, lang, Duration::from_secs(12));
        if provider.is_none() && res.iter().any(|r| r.as_deref().is_some_and(|t| !t.is_empty())) {
            provider = Some(prov);
        }
        for ((key, orig), tr) in lst.iter().zip(res) {
            if let Some(tr) = tr {
                let t = py_strip(&tr);
                if !t.is_empty() && t != py_strip(orig) {
                    done.push((key.clone(), tr.clone()));
                }
            }
        }
    }
    let texts: Vec<String> = done.iter().map(|(_, t)| t.clone()).collect();
    let html = s.engine.highlight_many(&texts, &q, &tgt);
    let mut out = Map::new();
    for ((key, tr), h) in done.into_iter().zip(html) {
        out.insert(key, json!({"text": tr, "html": h}));
    }
    let error = if !out.is_empty() || items.is_empty() {
        String::new()
    } else {
        let e = s.translator.last_error();
        if e.is_empty() {
            "Traduction indisponible (aucun service joignable).".into()
        } else {
            e
        }
    };
    Ok(Reply::json(json!({"translations": out, "provider": provider, "error": error})))
}

// ------------------------------------------------------------------------------ sites

/// Fiche site renvoyée à l'interface : jamais le mot de passe ni la valeur des cookies.
fn site_public(mut s: Row) -> Value {
    let pw = s.remove("password").is_some_and(|v| truthy(&v));
    s.insert("has_password".into(), Value::Bool(pw));
    let cookies = match s.remove("cookies") {
        Some(Value::String(c)) => c,
        _ => String::new(),
    };
    s.insert("has_cookies".into(), Value::Bool(!py_strip(&cookies).is_empty()));
    s.insert("cookies_count".into(), Value::from(parse_cookies(&cookies, "").len()));
    let status = s.opt_str("status").unwrap_or("jamais").to_string();
    let label = if STATUS_LABELS.iter().any(|(k, _)| *k == status) {
        Value::from(status_label(&status))
    } else {
        s.get("status").cloned().unwrap_or(Value::Null)
    };
    s.insert("status_label".into(), label);
    let access = s.get("access").cloned().unwrap_or(Value::Null);
    let alabel = access.as_str().and_then(|a| access_types().get(a).cloned()).unwrap_or(access);
    s.insert("access_label".into(), alabel);
    Value::Object(s)
}

fn site_reply(db: &Db, sid: i64) -> Res {
    let site = db.get_site(sid)?.ok_or_else(HttpError::not_found)?;
    Ok(Reply::json(site_public(site)))
}

fn bulk(c: &Ctx) -> Res {
    let s = c.svc()?;
    let b = c.json();
    let ids: Vec<i64> = b
        .get("ids")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_i64().or_else(|| x.as_str().and_then(|t| t.trim().parse().ok()))).collect())
        .unwrap_or_default();
    if let Some(en) = b.get("enabled") {
        let mut d = Map::new();
        d.insert("enabled".into(), Value::from(if truthy(en) { 1 } else { 0 }));
        for id in &ids {
            s.db.update_site(*id, &d)?;
        }
    }
    Ok(Reply::json(json!({"ok": true, "count": ids.len()})))
}

const EXPORT_FIELDS: [&str; 14] = [
    "name", "url", "lang", "category", "engine", "access", "access_notes", "include_rx", "exclude_rx", "start_urls",
    "max_pages", "delay", "respect_robots", "enabled",
];

fn export_sites(c: &Ctx) -> Res {
    let s = c.svc()?;
    let data: Vec<Value> = s
        .db
        .list_sites()?
        .iter()
        .map(|site| {
            let mut m = Map::new();
            for k in EXPORT_FIELDS {
                m.insert(k.into(), site.get(k).cloned().unwrap_or(Value::Null));
            }
            Value::Object(m)
        })
        .collect();
    let body = serde_json::to_string_pretty(&json!({"sites": data})).unwrap_or_default();
    Ok(Reply {
        status: 200,
        ctype: "application/json; charset=utf-8",
        body: body.into_bytes(),
        cache: "no-store",
        extra: vec![("Content-Disposition", "attachment; filename=autoforum-sites.json".into())],
    })
}

fn import_sites(c: &Ctx) -> Res {
    let s = c.svc()?;
    let b = c.json();
    let mut added = 0;
    let mut errors: Vec<String> = Vec::new();
    for site in b.get("sites").and_then(|v| v.as_array()).cloned().unwrap_or_default() {
        let Some(obj) = site.as_object() else { continue };
        match s.db.add_site(obj) {
            Ok(_) => added += 1,
            Err(e) => {
                let url = match obj.get("url") {
                    Some(Value::String(u)) => u.clone(),
                    Some(other) => other.to_string(),
                    None => "None".into(),
                };
                errors.push(format!("{url}: {e}"));
            }
        }
    }
    errors.truncate(20);
    Ok(Reply::json(json!({"added": added, "errors": errors})))
}

/// Réglages renvoyés à l'interface : clés d'API masquées.
fn public_settings(mut s: Row) -> Value {
    for k in ["deepl_key", "libretranslate_key"] {
        let set = s.get(k).is_some_and(truthy);
        s.insert(k.into(), Value::from(if set { MASK } else { "" }));
    }
    Value::Object(s)
}

// ------------------------------------------------------------------------------ dossier des données

static BROWSING: Mutex<()> = Mutex::new(());

fn browse(c: &Ctx) -> Res {
    let Ok(_g) = BROWSING.try_lock() else {
        return Err(HttpError::new(409, "Une fenêtre de choix de dossier est déjà ouverte."));
    };
    #[cfg(windows)]
    {
        let typed = c.json().get("path").and_then(|v| v.as_str()).map(|s| crate::state::clean_path(s));
        let initial = match typed {
            Some(Ok(p)) if p.is_dir() => p,
            _ => c.app.current_dir(),
        };
        let picked = crate::winapi::pick_folder(Some(&initial));
        Ok(Reply::json(json!({"path": picked.map(|p| display(&p))})))
    }
    #[cfg(not(windows))]
    {
        let _ = c;
        Err(HttpError::new(501, "Le sélecteur de dossier n'est disponible que sous Windows : saisissez le chemin."))
    }
}

/// Ouvre un dossier dans l'explorateur de fichiers.
pub fn open_path(target: &str) -> bool {
    #[cfg(windows)]
    {
        crate::winapi::shell_open(target)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open")
            .arg(target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::host_allowed;

    #[test]
    fn hosts() {
        for h in ["127.0.0.1:5180", "localhost:5180", "[::1]:5180", "127.0.0.1", "LOCALHOST:1"] {
            assert!(host_allowed(h), "{h}");
        }
        for h in ["evil.com", "evil.com:5180", "127.0.0.1.evil.com:5180", "[fe80::1]:5180", ""] {
            assert!(!host_allowed(h), "{h}");
        }
    }
}
