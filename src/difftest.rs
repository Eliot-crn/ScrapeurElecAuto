//! Comparaison avec la version Python (cas générés par un script) : `AFS_FIXTURE=... cargo test difftest -- --nocapture`
use serde_json::Value;

use crate::{dates, extract, glossary, langdetect, stem, textnorm};

fn show(cat: &str, n: &mut usize, msg: String) {
    *n += 1;
    if *n <= 6 {
        println!("[{cat}] {msg}");
    }
}

#[test]
fn difftest() {
    let Ok(path) = std::env::var("AFS_FIXTURE") else { return };
    let fx: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut stats: Vec<(String, usize, usize)> = Vec::new();
    let cases = fx["cases"].as_array().unwrap();
    let (mut nf, mut ni, mut nl, mut nl2, mut nv, mut ntv, mut nt, mut ns, mut nvs) = (0, 0, 0, 0, 0, 0, 0, 0, 0);
    for c in cases {
        let content = c["content"].as_str().unwrap();
        let title = c["title"].as_str().unwrap();
        if textnorm::fold(content) != c["fold"].as_str().unwrap() {
            show("fold", &mut nf, format!("{:?}", textnorm::take_chars(content, 80)));
        }
        if textnorm::index_text(content) != c["index"].as_str().unwrap() {
            show("index", &mut ni, format!("{:?}", textnorm::take_chars(content, 80)));
        }
        let l = langdetect::detect(content, None);
        if l.as_deref() != c["lang"].as_str() {
            show("lang", &mut nl, format!("py={:?} rs={:?} {:?}", c["lang"], l, textnorm::take_chars(content, 100)));
        }
        let l2 = langdetect::detect(content, Some("fr"));
        if l2.as_deref() != c["lang_fr"].as_str() {
            show("lang_fr", &mut nl2, format!("py={:?} rs={:?}", c["lang_fr"], l2));
        }
        let v = extract::find_vehicle(content, title);
        let vj = serde_json::to_value(&v).unwrap();
        if vj != c["vehicle"] {
            show("vehicle", &mut nv, format!("py={} rs={} | {:?} | {:?}", c["vehicle"], vj, title, textnorm::take_chars(content, 160)));
        }
        let tv = extract::find_vehicle(&format!("{}\n{}", title, textnorm::take_chars(content, 3000)), "");
        let tvj = serde_json::to_value(&tv).unwrap();
        if tvj != c["tvehicle"] {
            show("tvehicle", &mut ntv, format!("py={} rs={} | {:?}", c["tvehicle"], tvj, title));
        }
        let tags = extract::find_tags(content);
        let mut tj = serde_json::Map::new();
        for (k, vals) in tags {
            tj.insert(k, Value::from(vals));
        }
        if Value::Object(tj.clone()) != c["tags"] {
            show("tags", &mut nt, format!("py={} rs={}", c["tags"], Value::Object(tj)));
        }
        let spans: Vec<Value> = extract::find_spans(content)
            .into_iter()
            .map(|(s, e, cat)| serde_json::json!([&content[s..e], cat]))
            .collect();
        if Value::from(spans.clone()) != c["spans"] {
            show("spans", &mut ns, format!("py={} rs={}", c["spans"], Value::from(spans)));
        }
        if let Some(v) = &v {
            let vs: Vec<&str> = extract::vehicle_spans(content, Some(&v.make), v.model.as_deref())
                .into_iter()
                .map(|(s, e, _)| &content[s..e])
                .collect();
            if Value::from(vs.clone()) != c["vspans"] && vj == c["vehicle"] {
                show("vspans", &mut nvs, format!("py={} rs={:?}", c["vspans"], vs));
            }
        }
    }
    let n = cases.len();
    for (k, v) in [("fold", nf), ("index", ni), ("lang", nl), ("lang_fr", nl2), ("vehicle", nv), ("tvehicle", ntv), ("tags", nt), ("spans", ns), ("vspans", nvs)] {
        stats.push((k.into(), v, n));
    }
    let mut nlk = 0;
    let lookups = fx["lookups"].as_array().unwrap();
    for l in lookups {
        let w = l[0].as_str().unwrap();
        let fr: Vec<usize> = glossary::lookup_word(w, Some("fr"));
        let en: Vec<usize> = glossary::lookup_word(w, Some("en"));
        let pfr: Vec<usize> = l[1].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as usize).collect();
        let pen: Vec<usize> = l[2].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as usize).collect();
        if fr != pfr || en != pen {
            show("lookup", &mut nlk, format!("{w}: py={pfr:?}/{pen:?} rs={fr:?}/{en:?}"));
        }
    }
    stats.push(("lookup".into(), nlk, lookups.len()));
    let mut nph = 0;
    let phrases = fx["phrases"].as_array().unwrap();
    for p in phrases {
        let q = p[0].as_str().unwrap();
        let r: Vec<&str> = glossary::find_phrases(q).into_iter().map(|(a, b, _)| &q[a..b]).collect();
        if Value::from(r.clone()) != p[1] {
            show("phrases", &mut nph, format!("{q:?}: py={} rs={r:?}", p[1]));
        }
    }
    stats.push(("phrases".into(), nph, phrases.len()));
    let now = chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap().and_hms_opt(12, 0, 0).unwrap();
    let mut nd = 0;
    let ds = fx["dates"].as_array().unwrap();
    for d in ds {
        let raw = d[0].as_str().unwrap();
        let lang = d[1].as_str().unwrap();
        let r = dates::parse_date(raw, Some(lang), Some(now)).map(|x| x.format("%Y-%m-%d %H:%M").to_string());
        if Value::from(r.clone()) != d[2] {
            show("dates", &mut nd, format!("{raw:?} [{lang}] py={} rs={r:?}", d[2]));
        }
    }
    stats.push(("dates".into(), nd, ds.len()));
    let mut nst = 0;
    let st = fx["stems"].as_array().unwrap();
    for s in st {
        let r = stem::stem(s[0].as_str().unwrap(), s[1].as_str().unwrap());
        if r != s[2].as_str().unwrap() {
            show("stems", &mut nst, format!("{} [{}] py={} rs={}", s[0], s[1], s[2], r));
        }
    }
    stats.push(("stems".into(), nst, st.len()));
    println!("\n=== écarts Python/Rust ===");
    for (k, bad, n) in &stats {
        println!("{k:10} {bad:5} / {n}");
    }
}

/// Recherches comparées à Python : `AFS_SEARCH_DB=base.db AFS_SEARCH_CASES=cas.json AFS_SEARCH_OUT=sortie.json`.
#[test]
fn search_diff() {
    let (Ok(db), Ok(cases), Ok(out)) =
        (std::env::var("AFS_SEARCH_DB"), std::env::var("AFS_SEARCH_CASES"), std::env::var("AFS_SEARCH_OUT"))
    else {
        return;
    };
    let db = std::sync::Arc::new(crate::db::Db::open(std::path::Path::new(&db)).unwrap());
    let se = crate::search::SearchEngine::new(db, None);
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(cases).unwrap()).unwrap();
    let mut res = Vec::new();
    for c in cases.as_array().unwrap() {
        let f = &c["filters"];
        let get = |k: &str| f.get(k).and_then(|v| v.as_str()).map(str::to_string);
        let filters = crate::search::Filters {
            site: get("site"),
            lang: get("lang"),
            make: get("make"),
            date_from: get("date_from"),
            date_to: get("date_to"),
        };
        let langs: Vec<String> =
            c["languages"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
        let t0 = std::time::Instant::now();
        let r = se.search(
            c["q"].as_str().unwrap(),
            c["page"].as_i64().unwrap(),
            c["per_page"].as_i64().unwrap(),
            &filters,
            c["sort"].as_str().unwrap(),
            false,
            c["fuzzy"].as_bool().unwrap(),
            &langs,
        );
        println!("{:>6} ms  {:?}", t0.elapsed().as_millis(), c["q"]);
        let mut d = None;
        if let Some(pid) = c.get("detail").and_then(|v| v.as_i64()) {
            d = se.post_detail(pid, c["q"].as_str().unwrap(), &[]);
        }
        let hl = c.get("highlight").and_then(|v| v.as_array()).map(|a| {
            let texts: Vec<String> = a.iter().map(|x| x.as_str().unwrap().to_string()).collect();
            se.highlight_many(&texts, c["q"].as_str().unwrap(), "fr")
        });
        res.push(serde_json::json!({"search": r, "detail": d, "highlight": hl}));
    }
    std::fs::write(out, serde_json::to_string_pretty(&res).unwrap()).unwrap();
}

/// Analyse des pages de forum : même corpus que `run_py.py` (AFS_ENG_MANIFEST -> AFS_ENG_OUT).
#[test]
fn engines_diff() {
    use crate::collect::engines::{analyze, detect_engine, single_page_text, PageData};
    let (Ok(manifest), Ok(out)) = (std::env::var("AFS_ENG_MANIFEST"), std::env::var("AFS_ENG_OUT")) else {
        return;
    };
    let iso = |d: &Option<chrono::NaiveDateTime>| -> Value {
        match d {
            Some(d) => Value::String(d.format("%Y-%m-%dT%H:%M:%S%.f").to_string()),
            None => Value::Null,
        }
    };
    let dump = |pd: &PageData| -> Value {
        serde_json::json!({
            "engine": pd.engine, "title": pd.title, "breadcrumb": pd.breadcrumb,
            "forums": pd.forums.iter().map(|(u, t)| vec![u.clone(), t.clone()]).collect::<Vec<_>>(),
            "threads": pd.threads.iter().map(|t| serde_json::json!({"url": t.url, "title": t.title,
                "replies": t.replies, "last_raw": t.last_raw, "last_date": iso(&t.last_date), "sticky": t.sticky}))
                .collect::<Vec<_>>(),
            "posts": pd.posts.iter().map(|p| serde_json::json!({"content": p.content, "author": p.author,
                "date_raw": p.date_raw, "date": iso(&p.date), "ext_id": p.ext_id, "url": p.url}))
                .collect::<Vec<_>>(),
            "next_url": pd.next_url, "has_login_form": pd.has_login_form,
        })
    };
    let engines = [
        "None", "xenforo", "vbulletin", "vbulletin5", "phpbb", "mybb", "ips", "smf", "forumotion", "vanilla",
        "woltlab", "discourse",
    ];
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(manifest).unwrap()).unwrap();
    let mut res = serde_json::Map::new();
    let t0 = std::time::Instant::now();
    for c in &cases {
        let id = c["id"].as_str().unwrap();
        let url = c["url"].as_str().unwrap();
        let html = std::fs::read_to_string(c["file"].as_str().unwrap()).unwrap();
        let mut runs = serde_json::Map::new();
        for e in engines {
            if e != "None" && !id.starts_with("real_") && !["phpbb", "xenforo", "generic"].contains(&e) {
                continue;
            }
            let eng = (e != "None").then_some(e);
            runs.insert(e.to_string(), dump(&analyze(&html, url, eng, None)));
        }
        res.insert(
            id.to_string(),
            serde_json::json!({"detect": detect_engine(&html, url), "single": single_page_text(&html), "runs": runs}),
        );
    }
    println!("analyse : {:.1} s", t0.elapsed().as_secs_f64());
    std::fs::write(out, serde_json::to_string_pretty(&serde_json::json!({"cases": res})).unwrap()).unwrap();
}

/// Sonde : AFS_PROBE_DATES="texte1\ntexte2" -> dates analysées (débogage).
#[test]
fn probe_dates() {
    let Ok(v) = std::env::var("AFS_PROBE_DATES") else { return };
    for s in v.split('\n') {
        println!("{s:?} -> {:?}", dates::parse_date(s, None, None));
    }
}

/// Collecte des faux forums (même scénario que port/crawl/run_py.py) : AFS_CRAWL_BASE, AFS_CRAWL_DB.
#[test]
fn crawl_diff() {
    use crate::collect::crawler::{CrawlError, SiteCrawler};
    use std::sync::Arc;
    let (Ok(base), Ok(path)) = (std::env::var("AFS_CRAWL_BASE"), std::env::var("AFS_CRAWL_DB")) else { return };
    std::env::set_var("AFS_MIN_DELAY", "0");
    let db = Arc::new(crate::db::Db::open(std::path::Path::new(&path)).unwrap());
    let settings = |max_pages: i64| -> crate::db::Row {
        serde_json::json!({"delay": 0, "max_pages": max_pages, "max_thread_pages": 8, "timeout": 10,
                           "respect_robots": true, "user_agent": "AutoForumSearch-test"})
        .as_object()
        .unwrap()
        .clone()
    };
    let sites = [
        ("phpbb", "/phpbb/"),
        ("xenforo", "/xf/"),
        ("vbulletin", "/vb4/forum.php"),
        ("mybb", "/mybb/index.php"),
        ("smf", "/smf/index.php"),
        ("discourse", "/discourse/"),
        ("cf", "/cf/"),
        ("private", "/private/"),
    ];
    let ids: Vec<i64> = sites
        .iter()
        .map(|(n, p)| {
            let d = serde_json::json!({"name": n, "url": format!("{base}{p}"), "lang": "auto"});
            db.add_site(d.as_object().unwrap()).unwrap()
        })
        .collect();
    let mut out = Vec::new();
    for rnd in [1, 2] {
        for sid in &ids {
            let site = db.get_site(*sid).unwrap().unwrap();
            let name = site.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let st = settings(if rnd == 1 { 40 } else { 120 });
            let mut c = SiteCrawler::new(db.clone(), site, &st, None, None).unwrap();
            let v = match c.run() {
                Ok(r) => serde_json::json!({"status": r.status, "detail": r.detail, "engine": r.engine,
                    "pages": r.stats.pages, "new_posts": r.stats.new_posts, "threads": r.stats.threads,
                    "title_only": r.stats.title_only, "errors": r.stats.errors, "skipped": r.stats.skipped}),
                Err(CrawlError::Fetch(e)) => serde_json::json!({"error": format!("{e:?}").split([' ', '{']).next().unwrap_or(""), "msg": e.to_string()}),
                Err(e) => serde_json::json!({"error": "other", "msg": e.to_string()}),
            };
            println!("{rnd} {name} {v}");
            out.push(v);
        }
    }
    std::fs::write(format!("{path}.json"), serde_json::to_string_pretty(&out).unwrap()).unwrap();
}

/// MAJ complète via UpdateManager (fils parallèles, verrou partagé, arrêt) : AFS_CRAWL_BASE, AFS_UPD_DB.
#[test]
fn update_manager_smoke() {
    use crate::collect::runner::UpdateManager;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let (Ok(base), Ok(path)) = (std::env::var("AFS_CRAWL_BASE"), std::env::var("AFS_UPD_DB")) else { return };
    std::env::set_var("AFS_MIN_DELAY", "0");
    let db = Arc::new(crate::db::Db::open(std::path::Path::new(&path)).unwrap());
    for (n, p) in [("phpbb", "/phpbb/"), ("xenforo", "/xf/"), ("smf", "/smf/index.php"), ("discourse", "/discourse/"),
                   ("cf", "/cf/"), ("private", "/private/")] {
        let d = serde_json::json!({"name": n, "url": format!("{base}{p}"), "lang": "auto", "delay": 0});
        db.add_site(d.as_object().unwrap()).unwrap();
    }
    let mgr = UpdateManager::new(db.clone());
    let (ok, msg) = mgr.start(None);
    println!("start: {ok} {msg}");
    assert!(ok);
    let (ok2, msg2) = mgr.start(None);
    assert!(!ok2, "{msg2}");
    // un autre poste voit la MAJ en cours
    assert!(db.remote_update("autre-poste").is_some());
    let other = UpdateManager::new(db.clone());
    let (ok3, msg3) = other.start(None);
    println!("autre poste: {ok3} {msg3}");
    assert!(!ok3);
    let t0 = Instant::now();
    while mgr.running() && t0.elapsed() < Duration::from_secs(300) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let st = mgr.status();
    println!("{}", serde_json::to_string_pretty(&st["sites"]).unwrap());
    for l in st["log"].as_array().unwrap().iter().rev().take(6).collect::<Vec<_>>().into_iter().rev() {
        println!("log: {}", l.as_str().unwrap());
    }
    assert_eq!(st["running"], false);
    assert_eq!(st["done"], st["total"]);
    assert!(st["total_new"].as_i64().unwrap() > 0);
    assert!(db.remote_update("autre-poste").is_none(), "verrou libéré");
    for s in db.list_sites().unwrap() {
        println!("db: {} {} posts={} threads={} engine={:?}", s["name"], s["status"], s["posts_count"], s["threads_count"], s.get("detected_engine"));
    }
    // arrêt demandé tout de suite
    let (ok, _) = mgr.start(None);
    assert!(ok);
    mgr.stop_and_wait(Duration::from_secs(60));
    assert!(!mgr.running());
    let st = mgr.status();
    println!("après arrêt: done={} total={}", st["done"], st["total"]);
    assert_eq!(st["done"], st["total"]);
    assert!(db.remote_update("autre-poste").is_none());
}
