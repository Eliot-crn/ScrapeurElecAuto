//! Sources accessibles par API publique : Discourse (JSON), Stack Exchange (API officielle), Reddit (JSON).
//! Plus fiable et plus léger pour les serveurs que l'analyse HTML.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use regex::Regex;
use serde_json::{Map, Value};

use super::crawler::{vehicle_fields, CrawlResult, SiteCrawler};
use super::engines::{html_text, html_unescape, local_from_ts};
use super::fetcher::{page_canon, py_str, FetchError};
use super::pyurl::urlparse;
use crate::db::{i, Row, RowExt};
use crate::dates::now_iso;
use crate::ingest::{most_common, prepare_post, py_strip, stored_vehicle, thread_vehicle, PostSrc};

pub const SE_API: &str = "https://api.stackexchange.com/2.3";

pub fn api_kind(site: &Row, engine: Option<&str>) -> Option<&'static str> {
    let host = urlparse(site.str_of("url"), "").map(|p| p.netloc.to_lowercase()).unwrap_or_default();
    if engine == Some("reddit") || host.ends_with("reddit.com") {
        return Some("reddit");
    }
    if engine == Some("stackexchange")
        || host.ends_with(".stackexchange.com")
        || ["stackoverflow.com", "superuser.com", "serverfault.com", "askubuntu.com"].contains(&host.as_str())
    {
        return Some("stackexchange");
    }
    if engine == Some("discourse") {
        return Some("discourse");
    }
    None
}

pub fn crawl(c: &mut SiteCrawler, kind: &str) -> CrawlResult<()> {
    match kind {
        "discourse" => crawl_discourse(c),
        "reddit" => crawl_reddit(c),
        _ => crawl_stackexchange(c),
    }
}

// ------------------------------------------------------------------------------ outils JSON
fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or(&Value::Null)
}

fn arr(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

fn opt_string(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        other => Some(py_str(other)),
    }
}

fn truthy(v: &Value) -> bool {
    super::engines::truthy(v)
}

/// Horodatage Unix -> date locale.
fn ts(v: &Value) -> Option<NaiveDateTime> {
    let f = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    local_from_ts(f)
}

/// ISO 8601 (« Z » accepté) -> date locale naïve.
pub fn iso_dt(v: &Value) -> Option<NaiveDateTime> {
    let s = match v {
        Value::String(s) if !s.is_empty() => s.replace('Z', "+00:00"),
        _ => return None,
    };
    if let Ok(d) = DateTime::parse_from_rfc3339(&s) {
        return Some(d.with_timezone(&Local).naive_local());
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f%:z", "%Y-%m-%d %H:%M:%S%.f%:z", "%Y-%m-%dT%H:%M%:z"] {
        if let Ok(d) = DateTime::parse_from_str(&s, f) {
            return Some(d.with_timezone(&Local).naive_local());
        }
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M"] {
        if let Ok(d) = NaiveDateTime::parse_from_str(&s, f) {
            // date sans fuseau : déjà locale
            return Local.from_local_datetime(&d).earliest().map(|x| x.naive_local()).or(Some(d));
        }
    }
    chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0))
}

/// Message brut d'une API.
#[derive(Debug, Clone, Default)]
pub struct ApiPost {
    pub content: String,
    pub author: Option<String>,
    pub date: Option<NaiveDateTime>,
    pub ext_id: Option<String>,
    pub url: Option<String>,
    pub position: Option<i64>,
}

/// Enregistre un sujet et ses messages.
pub fn store_posts(
    c: &mut SiteCrawler,
    url: &str,
    title: &str,
    forum: &str,
    raw_posts: Vec<ApiPost>,
    sig: &str,
    replies: Value,
) -> CrawlResult<i64> {
    let canon = page_canon(url).unwrap_or_else(|| url.to_string());
    let ex = c.db.get_thread(c.sid, &canon)?;
    let mut tv = ex.as_ref().and_then(stored_vehicle);
    if tv.is_none() {
        tv = thread_vehicle(title, raw_posts.first().map(|p| p.content.as_str()).unwrap_or(""), forum);
    }
    let mut position = match &ex {
        Some(e) => c.db.thread_post_count(e.i64_of("id"))?,
        None => 0,
    };
    let mut prepared = Vec::with_capacity(raw_posts.len());
    for p in raw_posts {
        position += 1;
        let _ = position;
        let src = PostSrc {
            content: p.content,
            author: p.author,
            date: p.date,
            ext_id: p.ext_id,
            url: p.url,
            position: p.position,
            ..Default::default()
        };
        prepared.push(prepare_post(src, title, c.lang.as_deref(), tv.as_ref()));
    }
    let dates: Vec<String> = prepared.iter().filter_map(|x| x.posted_at.clone()).collect();
    let langs: Vec<String> = prepared.iter().filter_map(|x| x.lang.clone()).collect();
    let mut fields = Row::new();
    fields.insert("url".into(), Value::from(url));
    fields.insert("title".into(), Value::from(title));
    fields.insert("forum_name".into(), Value::from(forum));
    fields.insert("title_only".into(), Value::from(0));
    fields.insert("fetched_at".into(), Value::from(now_iso()));
    fields.insert("listing_sig".into(), Value::from(sig));
    fields.insert("replies".into(), replies);
    fields.insert(
        "lang".into(),
        most_common(&langs).or_else(|| c.lang.clone()).map(Value::String).unwrap_or(Value::Null),
    );
    vehicle_fields(&mut fields, tv.as_ref());
    fields.insert(
        "pages_fetched".into(),
        Value::from(ex.as_ref().map(|e| e.i64_of("pages_fetched")).unwrap_or(0) + 1),
    );
    if !dates.is_empty() {
        let prev = ex.as_ref().map(|e| e.str_of("last_post_at").to_string()).unwrap_or_default();
        let last = dates.iter().cloned().chain(std::iter::once(prev)).max().unwrap_or_default();
        fields.insert("last_post_at".into(), Value::from(last));
        if ex.is_none() {
            fields.insert("created_at".into(), Value::from(dates.iter().min().cloned().unwrap_or_default()));
        }
    }
    let tid = c.db.upsert_thread(c.sid, &canon, &fields)?;
    let new = c.db.insert_posts(tid, c.sid, &prepared, title)?;
    c.stats.new_posts += new as i64;
    c.stats.threads += 1;
    Ok(tid)
}

fn known_ext_ids(c: &SiteCrawler, url: &str) -> CrawlResult<HashSet<String>> {
    let canon = page_canon(url).unwrap_or_else(|| url.to_string());
    let Some(ex) = c.db.get_thread(c.sid, &canon)? else { return Ok(HashSet::new()) };
    let rows = c.db.query("SELECT ext_id FROM posts WHERE thread_id=? AND ext_id IS NOT NULL", &[i(ex.i64_of("id"))])?;
    Ok(rows.iter().map(|r| r.str_of("ext_id").to_string()).collect())
}

fn changed(c: &mut SiteCrawler, url: &str, sig: &str) -> CrawlResult<bool> {
    let canon = page_canon(url).unwrap_or_else(|| url.to_string());
    if let Some(ex) = c.db.get_thread(c.sid, &canon)? {
        if ex.get("listing_sig").and_then(|v| v.as_str()) == Some(sig) && ex.i64_of("pages_fetched") != 0 {
            c.stats.skipped += 1;
            return Ok(false);
        }
    }
    Ok(true)
}

/// Exécute `f` puis enregistre l'état du site, même en cas d'erreur (`try/finally`).
fn with_state(c: &mut SiteCrawler, f: impl FnOnce(&mut SiteCrawler, &mut Map<String, Value>) -> CrawlResult<()>) -> CrawlResult<()> {
    let mut state = c.db.get_state(c.sid);
    let res = f(c, &mut state);
    let saved = c.db.set_state(c.sid, &state);
    res?;
    saved?;
    Ok(())
}

fn state_i64(state: &Map<String, Value>, k: &str, default: i64) -> i64 {
    match state.get(k) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(default),
        _ => default,
    }
}

// ------------------------------------------------------------------------------ Discourse
static DISCOURSE_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/(?:c|t|latest|top|categories|tag|tags)(?:/|$|\.json)").unwrap());

pub fn discourse_base(site_url: &str) -> String {
    let u = urlparse(site_url, "").unwrap_or_default();
    let first = DISCOURSE_SPLIT.split(&u.path).next().unwrap_or("").trim_end_matches('/').to_string();
    format!("{}://{}{}", u.scheme, u.netloc, first)
}

fn crawl_discourse(c: &mut SiteCrawler) -> CrawlResult<()> {
    let base = discourse_base(c.site.str_of("url"));
    let mut cats: HashMap<String, String> = HashMap::new();
    with_state(c, |c, state| {
        match c.fetch_json(&format!("{base}/categories.json?include_subcategories=true"), false) {
            Ok(data) => {
                for cat in arr(get(get(&data, "category_list"), "categories")) {
                    let name = get(&cat, "name").as_str().unwrap_or("").to_string();
                    cats.insert(py_str(get(&cat, "id")), name.clone());
                    for sub in arr(get(&cat, "subcategory_list")) {
                        let sname = get(&sub, "name").as_str().unwrap_or("");
                        cats.insert(py_str(get(&sub, "id")), format!("{name} › {sname}"));
                    }
                }
            }
            Err(super::crawler::CrawlError::Fetch(e)) if !matches!(e, FetchError::Stop) => {
                c.log(&format!("Catégories indisponibles : {e}"));
            }
            Err(e) => return Err(e),
        }
        let topics_page = |c: &mut SiteCrawler, page: i64| -> CrawlResult<(Vec<Value>, bool)> {
            let data = c.fetch_json(&format!("{base}/latest.json?page={page}&no_definitions=true"), false)?;
            let tl = get(&data, "topic_list");
            Ok((arr(get(tl, "topics")), truthy(get(tl, "more_topics_url"))))
        };
        let handle = |c: &mut SiteCrawler, topics: &[Value]| -> CrawlResult<usize> {
            let mut todo = Vec::new();
            for t in topics {
                let cat = cats.get(&py_str(get(t, "category_id"))).cloned().unwrap_or_default();
                let slug = get(t, "slug").as_str().filter(|s| !s.is_empty()).unwrap_or("topic");
                let url = format!("{base}/t/{slug}/{}", py_str(get(t, "id")));
                if let Some(rx) = &c.include {
                    if !(rx.is_match(&url).unwrap_or(false) || rx.is_match(&cat).unwrap_or(false)) {
                        continue;
                    }
                }
                let sig = format!("{}|{}", py_str(get(t, "posts_count")), py_str(get(t, "last_posted_at")));
                if !changed(c, &url, &sig)? {
                    continue;
                }
                todo.push((t.clone(), url, cat, sig));
            }
            let n = todo.len();
            for (t, url, cat, sig) in todo {
                if c.budget_left() <= 0 {
                    return Ok(n);
                }
                discourse_topic(c, &base, &t, &url, &cat, &sig)?;
            }
            Ok(n)
        };
        let mut page = 0i64;
        while c.budget_left() > 0 && page < 3 {
            let (topics, more) = topics_page(c, page)?;
            if topics.is_empty() {
                break;
            }
            let ch = handle(c, &topics)?;
            page += 1;
            if (ch as f64) < topics.len() as f64 * 0.5 || !more {
                break;
            }
        }
        let mut bpage = state_i64(state, "backfill_page", page).max(page);
        while c.budget_left() > 0 && !state.get("backfill_done").is_some_and(truthy) {
            let (topics, more) = topics_page(c, bpage)?;
            if topics.is_empty() {
                state.insert("backfill_done".into(), Value::Bool(true));
                break;
            }
            handle(c, &topics)?;
            bpage += 1;
            state.insert("backfill_page".into(), Value::from(bpage));
            if !more {
                state.insert("backfill_done".into(), Value::Bool(true));
            }
        }
        Ok(())
    })
}

fn discourse_topic(c: &mut SiteCrawler, base: &str, t: &Value, url: &str, cat: &str, sig: &str) -> CrawlResult<()> {
    let tid = py_str(get(t, "id"));
    let data = match c.fetch_json(&format!("{base}/t/{tid}.json"), false) {
        Ok(d) => d,
        Err(super::crawler::CrawlError::Fetch(e)) if !matches!(e, FetchError::Stop) => {
            return c.error(url, &e);
        }
        Err(e) => return Err(e),
    };
    let known = known_ext_ids(c, url)?;
    let stream_obj = get(&data, "post_stream");
    let mut posts = arr(get(stream_obj, "posts"));
    let stream = arr(get(stream_obj, "stream"));
    let have: HashSet<String> = posts.iter().map(|p| py_str(get(p, "id"))).collect();
    let missing: Vec<String> =
        stream.iter().map(py_str).filter(|pid| !have.contains(pid) && !known.contains(pid)).collect();
    let mut i = 0;
    while i < missing.len() {
        if c.budget_left() <= 0 || i >= 20 * 5 {
            break;
        }
        let ids = missing[i..(i + 20).min(missing.len())]
            .iter()
            .map(|pid| format!("post_ids[]={pid}"))
            .collect::<Vec<_>>()
            .join("&");
        match c.fetch_json(&format!("{base}/t/{tid}/posts.json?{ids}"), false) {
            Ok(more) => posts.extend(arr(get(get(&more, "post_stream"), "posts"))),
            Err(super::crawler::CrawlError::Fetch(e)) if !matches!(e, FetchError::Stop) => {
                c.error(url, &e)?;
                break;
            }
            Err(e) => return Err(e),
        }
        i += 20;
    }
    let mut raw = Vec::new();
    for p in &posts {
        let pid = py_str(get(p, "id"));
        if known.contains(&pid) {
            continue;
        }
        let cooked = get(p, "cooked").as_str().unwrap_or("");
        let number = match p.get("post_number") {
            Some(v) => py_str(v),
            None => "1".into(),
        };
        raw.push(ApiPost {
            content: html_text(cooked),
            author: opt_string(get(p, "username")),
            date: iso_dt(get(p, "created_at")),
            ext_id: Some(pid),
            url: Some(format!("{url}/{number}")),
            position: get(p, "post_number").as_i64(),
        });
    }
    raw.retain(|r| !r.content.is_empty());
    let title = get(&data, "title")
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| get(t, "title").as_str())
        .unwrap_or("")
        .to_string();
    let canon = page_canon(url).unwrap_or_else(|| url.to_string());
    if !raw.is_empty() || c.db.get_thread(c.sid, &canon)?.is_none() {
        let count = match get(t, "posts_count") {
            Value::Number(n) if n.as_f64().unwrap_or(0.0) != 0.0 => n.as_i64().unwrap_or(1),
            _ => 1,
        };
        store_posts(c, url, &title, cat, raw, sig, Value::from((count - 1).max(0)))?;
    } else {
        let mut f = Row::new();
        f.insert("listing_sig".into(), Value::from(sig));
        f.insert("fetched_at".into(), Value::from(now_iso()));
        c.db.upsert_thread(c.sid, &canon, &f)?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ Stack Exchange
fn se_site(site_url: &str) -> (String, String) {
    let host = urlparse(site_url, "").map(|p| p.netloc.to_lowercase()).unwrap_or_default();
    let sp = host.replace(".stackexchange.com", "").replace(".com", "");
    (host, sp)
}

fn backoff(c: &mut SiteCrawler, data: &Value) -> CrawlResult<()> {
    if truthy(get(data, "backoff")) {
        let secs = get(data, "backoff").as_f64().unwrap_or(0.0).trunc().min(60.0);
        c.fetcher.sleep(secs)?;
    }
    Ok(())
}

fn crawl_stackexchange(c: &mut SiteCrawler) -> CrawlResult<()> {
    let (host, sp) = se_site(c.site.str_of("url"));
    with_state(c, |c, state| {
        let mut page = 1i64;
        let mut started_backfill = false;
        while c.budget_left() > 0 {
            if page > 3 && !started_backfill {
                page = page.max(state_i64(state, "backfill_page", page));
                started_backfill = true;
                if state.get("backfill_done").is_some_and(truthy) {
                    break;
                }
            }
            let data = c.fetch_json(
                &format!(
                    "{SE_API}/questions?order=desc&sort=activity&site={sp}&filter=withbody&pagesize=50&page={page}"
                ),
                true,
            )?;
            backoff(c, &data)?;
            let items = arr(get(&data, "items"));
            let mut changed_q: Vec<(Value, String)> = Vec::new();
            for q in &items {
                let sig = format!("{}|{}", py_str(get(q, "answer_count")), py_str(get(q, "last_activity_date")));
                let link = get(q, "link").as_str().unwrap_or("").to_string();
                if changed(c, &link, &sig)? {
                    changed_q.push((q.clone(), sig));
                }
            }
            if !changed_q.is_empty() {
                let ids = changed_q.iter().map(|(q, _)| py_str(get(q, "question_id"))).collect::<Vec<_>>().join(";");
                let mut answers: HashMap<String, Vec<Value>> = HashMap::new();
                match c.fetch_json(
                    &format!(
                        "{SE_API}/questions/{ids}/answers?order=desc&sort=votes&site={sp}&filter=withbody&pagesize=100"
                    ),
                    true,
                ) {
                    Ok(ad) => {
                        for a in arr(get(&ad, "items")) {
                            answers.entry(py_str(get(&a, "question_id"))).or_default().push(a);
                        }
                        backoff(c, &ad)?;
                    }
                    Err(super::crawler::CrawlError::Fetch(e)) if !matches!(e, FetchError::Stop) => {
                        c.error("answers", &e)?;
                    }
                    Err(e) => return Err(e),
                }
                for (q, sig) in &changed_q {
                    let qid = py_str(get(q, "question_id"));
                    let link = get(q, "link").as_str().unwrap_or("").to_string();
                    let owner = |x: &Value| opt_string(get(get(x, "owner"), "display_name"));
                    let mut raw = vec![ApiPost {
                        content: html_text(get(q, "body").as_str().unwrap_or("")),
                        author: owner(q),
                        date: ts(get(q, "creation_date")),
                        ext_id: Some(format!("q{qid}")),
                        url: Some(link.clone()),
                        position: Some(1),
                    }];
                    for (k, a) in answers.get(&qid).map(|v| v.as_slice()).unwrap_or(&[]).iter().enumerate() {
                        let aid = py_str(get(a, "answer_id"));
                        raw.push(ApiPost {
                            content: html_text(get(a, "body").as_str().unwrap_or("")),
                            author: owner(a),
                            date: ts(get(a, "creation_date")),
                            ext_id: Some(format!("a{aid}")),
                            url: Some(format!("https://{host}/a/{aid}")),
                            position: Some(k as i64 + 2),
                        });
                    }
                    raw.retain(|r| !r.content.is_empty());
                    let tags: Vec<String> =
                        arr(get(q, "tags")).iter().take(4).map(|t| t.as_str().unwrap_or("").to_string()).collect();
                    let title = html_unescape(get(q, "title").as_str().unwrap_or(""));
                    store_posts(c, &link, &title, &tags.join(", "), raw, sig, get(q, "answer_count").clone())?;
                }
            }
            let quota = match get(&data, "quota_remaining") {
                Value::Number(n) => n.as_f64().unwrap_or(100.0),
                _ => 100.0,
            };
            if quota < 5.0 {
                c.log("Quota de l'API Stack Exchange presque épuisé, arrêt.");
                break;
            }
            if !truthy(get(&data, "has_more")) {
                if started_backfill {
                    state.insert("backfill_done".into(), Value::Bool(true));
                }
                break;
            }
            if page <= 3 && (changed_q.len() as f64) < items.len() as f64 * 0.5 && !started_backfill {
                page = 4.max(state_i64(state, "backfill_page", 4));
                started_backfill = true;
                if state.get("backfill_done").is_some_and(truthy) {
                    break;
                }
                continue;
            }
            page += 1;
            if started_backfill {
                state.insert("backfill_page".into(), Value::from(page));
            }
        }
        Ok(())
    })
}

// ------------------------------------------------------------------------------ Reddit
static SUBREDDIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/r/([A-Za-z0-9_]+)").unwrap());

pub fn subreddit(url: &str) -> Result<String, FetchError> {
    SUBREDDIT
        .captures(url)
        .map(|m| m[1].to_string())
        .ok_or_else(|| FetchError::net("Adresse Reddit attendue : https://www.reddit.com/r/<nom>/"))
}

fn crawl_reddit(c: &mut SiteCrawler) -> CrawlResult<()> {
    let sub = subreddit(c.site.str_of("url"))?;
    c.fetcher.delay = c.fetcher.delay.max(6.0); // limite des accès non authentifiés
    with_state(c, |c, state| {
        let mut after: Option<String> = None;
        let mut rounds = 0;
        while c.budget_left() > 0 {
            let url = format!(
                "https://www.reddit.com/r/{sub}/new.json?limit=100&raw_json=1{}",
                after.as_ref().map(|a| format!("&after={a}")).unwrap_or_default()
            );
            let data = c.fetch_json(&url, false)?;
            let children = arr(get(get(&data, "data"), "children"));
            if children.is_empty() {
                break;
            }
            let mut n_changed = 0;
            for ch in &children {
                let d = get(ch, "data");
                let purl = format!("https://www.reddit.com{}", get(d, "permalink").as_str().unwrap_or(""));
                let sig = py_str(get(d, "num_comments"));
                if !changed(c, &purl, &sig)? {
                    continue;
                }
                n_changed += 1;
                if c.budget_left() <= 0 {
                    break;
                }
                let title = get(d, "title").as_str().unwrap_or("").to_string();
                let body = get(d, "selftext").as_str().unwrap_or("");
                let mut raw = vec![ApiPost {
                    content: py_strip(&format!("{title}\n\n{body}")).to_string(),
                    author: opt_string(get(d, "author")),
                    date: ts(get(d, "created_utc")),
                    ext_id: opt_string(get(d, "id")),
                    url: Some(purl.clone()),
                    position: Some(1),
                }];
                if truthy(get(d, "num_comments")) {
                    let id = py_str(get(d, "id"));
                    match c.fetch_json(
                        &format!("https://www.reddit.com/comments/{id}.json?limit=200&depth=5&raw_json=1&sort=top"),
                        false,
                    ) {
                        Ok(cm) => {
                            if let Some(list) = cm.as_array().filter(|l| l.len() > 1) {
                                reddit_flatten(&arr(get(get(&list[1], "data"), "children")), &mut raw, 0);
                            }
                        }
                        Err(super::crawler::CrawlError::Fetch(e)) if !matches!(e, FetchError::Stop) => {
                            c.error(&purl, &e)?;
                        }
                        Err(e) => return Err(e),
                    }
                }
                let flair = get(d, "link_flair_text").as_str().filter(|s| !s.is_empty()).map(str::to_string);
                let forum = flair.unwrap_or_else(|| format!("r/{sub}"));
                raw.retain(|r| !r.content.is_empty());
                store_posts(c, &purl, &title, &forum, raw, &sig, get(d, "num_comments").clone())?;
            }
            after = get(get(&data, "data"), "after").as_str().filter(|s| !s.is_empty()).map(str::to_string);
            rounds += 1;
            if after.is_none() {
                break;
            }
            if rounds >= 3 && (n_changed as f64) < children.len() as f64 * 0.5 {
                after = state.get("after").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(str::to_string).or(after);
            }
            state.insert("after".into(), after.clone().map(Value::String).unwrap_or(Value::Null));
        }
        Ok(())
    })
}

fn reddit_flatten(children: &[Value], out: &mut Vec<ApiPost>, depth: usize) {
    for ch in children {
        if get(ch, "kind").as_str() != Some("t1") {
            continue;
        }
        let d = get(ch, "data");
        let body = get(d, "body").as_str().unwrap_or("");
        if !body.is_empty() && body != "[deleted]" && body != "[removed]" {
            out.push(ApiPost {
                content: body.to_string(),
                author: opt_string(get(d, "author")),
                date: ts(get(d, "created_utc")),
                ext_id: opt_string(get(d, "id")),
                url: Some(format!("https://www.reddit.com{}", get(d, "permalink").as_str().unwrap_or(""))),
                position: Some(out.len() as i64 + 1),
            });
        }
        if let Some(rep) = get(d, "replies").as_object() {
            if depth < 6 {
                let kids = rep.get("data").map(|x| arr(get(x, "children"))).unwrap_or_default();
                reddit_flatten(&kids, out, depth + 1);
            }
        }
    }
}
