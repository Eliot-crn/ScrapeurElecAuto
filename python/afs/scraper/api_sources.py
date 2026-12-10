"""Sources accessibles par API publique : Discourse (JSON), Stack Exchange (API officielle), Reddit (JSON).
Plus fiable et plus léger pour les serveurs que l'analyse HTML."""
import re
import time
from datetime import datetime, timezone
from urllib.parse import quote, urlparse

from bs4 import BeautifulSoup

from ..dates import iso, now_iso
from ..ingest import prepare_post, thread_vehicle
from .engines import el_text
from .fetcher import FetchError, page_canon

SE_API = "https://api.stackexchange.com/2.3"


def api_kind(site, engine):
    host = urlparse(site["url"]).netloc.lower()
    if engine == "reddit" or host.endswith("reddit.com"):
        return "reddit"
    if engine == "stackexchange" or host.endswith(".stackexchange.com") or host in (
            "stackoverflow.com", "superuser.com", "serverfault.com", "askubuntu.com"):
        return "stackexchange"
    if engine == "discourse":
        return "discourse"
    return None


def crawl(c, kind):
    {"discourse": crawl_discourse, "reddit": crawl_reddit, "stackexchange": crawl_stackexchange}[kind](c)


def _html_text(html):
    if not html:
        return ""
    soup = BeautifulSoup(html, "lxml")
    return el_text(soup.body or soup)


def _ts(v):
    try:
        return datetime.fromtimestamp(float(v), tz=timezone.utc).astimezone().replace(tzinfo=None)
    except (TypeError, ValueError, OverflowError, OSError):
        return None


def _iso_dt(v):
    if not v:
        return None
    try:
        return datetime.fromisoformat(str(v).replace("Z", "+00:00")).astimezone().replace(tzinfo=None)
    except ValueError:
        return None


def store_posts(c, url, title, forum, raw_posts, meta, replies=None):
    """Enregistre un sujet et ses messages (liste de dict content/author/date/ext_id/url)."""
    canon = page_canon(url)
    ex = c.db.get_thread(c.sid, canon)
    tv = None
    if ex and ex.get("vehicle_label"):
        tv = {"label": ex["vehicle_label"], "make": ex["vehicle_make"], "model": ex["vehicle_model"],
              "year": ex["vehicle_year"]}
    if tv is None:
        tv = thread_vehicle(title, raw_posts[0]["content"] if raw_posts else "", forum)
    position = c.db.thread_post_count(ex["id"]) if ex else 0
    prepared = []
    for p in raw_posts:
        position += 1
        prepared.append(prepare_post(p["content"], title, c.lang, author=p.get("author"), date=p.get("date"),
                                     ext_id=p.get("ext_id"), url=p.get("url"), position=p.get("position", position),
                                     tvehicle=tv))
    dates = [x["posted_at"] for x in prepared if x["posted_at"]]
    langs = [x["lang"] for x in prepared if x["lang"]]
    fields = {"url": url, "title": title, "forum_name": forum or "", "title_only": 0, "fetched_at": now_iso(),
              "listing_sig": meta.get("sig"), "replies": replies,
              "lang": max(set(langs), key=langs.count) if langs else c.lang,
              "vehicle_label": (tv or {}).get("label"), "vehicle_make": (tv or {}).get("make"),
              "vehicle_model": (tv or {}).get("model"), "vehicle_year": (tv or {}).get("year"),
              "pages_fetched": ((ex or {}).get("pages_fetched") or 0) + 1}
    if dates:
        fields["last_post_at"] = max(dates + [(ex or {}).get("last_post_at") or ""])
        if not ex:
            fields["created_at"] = min(dates)
    tid = c.db.upsert_thread(c.sid, canon, fields)
    new = c.db.insert_posts(tid, c.sid, prepared, title, forum or "")
    c.stats["new_posts"] += new
    c.stats["threads"] += 1
    return tid


def _known_ext_ids(c, url):
    ex = c.db.get_thread(c.sid, page_canon(url))
    if not ex:
        return set()
    return {r["ext_id"] for r in c.db.query("SELECT ext_id FROM posts WHERE thread_id=? AND ext_id IS NOT NULL",
                                            (ex["id"],))}


def _changed(c, url, sig):
    ex = c.db.get_thread(c.sid, page_canon(url))
    if ex and ex.get("listing_sig") == sig and ex.get("pages_fetched"):
        c.stats["skipped"] += 1
        return False
    return True


# ------------------------------------------------------------------------------ Discourse
def _discourse_base(site_url):
    u = urlparse(site_url)
    path = re.split(r"/(?:c|t|latest|top|categories|tag|tags)(?:/|$|\.json)", u.path)[0].rstrip("/")
    return f"{u.scheme}://{u.netloc}{path}"


def crawl_discourse(c):
    base = _discourse_base(c.site["url"])
    state = c.db.get_state(c.sid)
    cats = {}
    try:
        data = c.fetch_json(f"{base}/categories.json?include_subcategories=true")
        for cat in data.get("category_list", {}).get("categories", []):
            cats[cat["id"]] = cat.get("name", "")
            for sub in cat.get("subcategory_list") or []:
                cats[sub["id"]] = f"{cat.get('name', '')} › {sub.get('name', '')}"
    except FetchError as e:
        c.log(f"Catégories indisponibles : {e}")

    def topics_page(page):
        data = c.fetch_json(f"{base}/latest.json?page={page}&no_definitions=true")
        return data.get("topic_list", {}).get("topics", []), bool(data.get("topic_list", {}).get("more_topics_url"))

    def handle(topics, recent):
        todo = []
        for t in topics:
            cat = cats.get(t.get("category_id"), "")
            url = f"{base}/t/{t.get('slug') or 'topic'}/{t['id']}"
            if c.include and not (c.include.search(url) or c.include.search(cat or "")):
                continue
            sig = f"{t.get('posts_count')}|{t.get('last_posted_at')}"
            if not _changed(c, url, sig):
                continue
            todo.append((t, url, cat, sig))
        for t, url, cat, sig in todo:
            if c.budget_left() <= 0:
                return len(todo)
            _discourse_topic(c, base, t, url, cat, sig)
        return len(todo)

    page = 0
    try:
        while c.budget_left() > 0 and page < 3:
            topics, more = topics_page(page)
            if not topics:
                break
            changed = handle(topics, True)
            page += 1
            if changed < len(topics) * 0.5 or not more:
                break
        bpage = max(state.get("backfill_page", page), page)
        while c.budget_left() > 0 and not state.get("backfill_done"):
            topics, more = topics_page(bpage)
            if not topics:
                state["backfill_done"] = True
                break
            handle(topics, False)
            bpage += 1
            state["backfill_page"] = bpage
            if not more:
                state["backfill_done"] = True
    finally:
        c.db.set_state(c.sid, state)


def _discourse_topic(c, base, t, url, cat, sig):
    try:
        data = c.fetch_json(f"{base}/t/{t['id']}.json")
    except FetchError as e:
        c._error(url, e)
        return
    known = _known_ext_ids(c, url)
    posts = list(data.get("post_stream", {}).get("posts", []))
    stream = data.get("post_stream", {}).get("stream", [])
    have = {p["id"] for p in posts}
    missing = [pid for pid in stream if pid not in have and str(pid) not in known]
    for i in range(0, len(missing), 20):
        if c.budget_left() <= 0 or i >= 20 * 5:
            break
        ids = "&".join(f"post_ids[]={pid}" for pid in missing[i:i + 20])
        try:
            more = c.fetch_json(f"{base}/t/{t['id']}/posts.json?{ids}")
            posts += more.get("post_stream", {}).get("posts", [])
        except FetchError as e:
            c._error(url, e)
            break
    raw = []
    for p in posts:
        if str(p.get("id")) in known:
            continue
        raw.append({"content": _html_text(p.get("cooked", "")), "author": p.get("username"),
                    "date": _iso_dt(p.get("created_at")), "ext_id": str(p.get("id")),
                    "url": f"{url}/{p.get('post_number', 1)}", "position": p.get("post_number")})
    raw = [r for r in raw if r["content"]]
    title = data.get("title") or t.get("title") or ""
    if raw or not c.db.get_thread(c.sid, page_canon(url)):
        store_posts(c, url, title, cat, raw, {"sig": sig}, replies=max(0, (t.get("posts_count") or 1) - 1))
    else:
        c.db.upsert_thread(c.sid, page_canon(url), {"listing_sig": sig, "fetched_at": now_iso()})


# ------------------------------------------------------------------------------ Stack Exchange
def crawl_stackexchange(c):
    host = urlparse(c.site["url"]).netloc.lower()
    sp = host.replace(".stackexchange.com", "").replace(".com", "")
    state = c.db.get_state(c.sid)
    page = 1
    started_backfill = False
    try:
        while c.budget_left() > 0:
            if page > 3 and not started_backfill:
                page = max(page, state.get("backfill_page", page))
                started_backfill = True
                if state.get("backfill_done"):
                    break
            data = c.fetch_json(f"{SE_API}/questions?order=desc&sort=activity&site={sp}&filter=withbody"
                                f"&pagesize=50&page={page}", api=True)
            if data.get("backoff"):
                c.fetcher.sleep(min(int(data["backoff"]), 60))
            items = data.get("items", [])
            changed = []
            for q in items:
                sig = f"{q.get('answer_count')}|{q.get('last_activity_date')}"
                if _changed(c, q["link"], sig):
                    changed.append((q, sig))
            if changed:
                ids = ";".join(str(q["question_id"]) for q, _ in changed)
                answers = {}
                try:
                    ad = c.fetch_json(f"{SE_API}/questions/{ids}/answers?order=desc&sort=votes&site={sp}"
                                      f"&filter=withbody&pagesize=100", api=True)
                    for a in ad.get("items", []):
                        answers.setdefault(a["question_id"], []).append(a)
                    if ad.get("backoff"):
                        c.fetcher.sleep(min(int(ad["backoff"]), 60))
                except FetchError as e:
                    c._error("answers", e)
                for q, sig in changed:
                    raw = [{"content": _html_text(q.get("body")), "author": (q.get("owner") or {}).get("display_name"),
                            "date": _ts(q.get("creation_date")), "ext_id": f"q{q['question_id']}", "url": q["link"],
                            "position": 1}]
                    for i, a in enumerate(answers.get(q["question_id"], []), start=2):
                        raw.append({"content": _html_text(a.get("body")),
                                    "author": (a.get("owner") or {}).get("display_name"),
                                    "date": _ts(a.get("creation_date")), "ext_id": f"a{a['answer_id']}",
                                    "url": f"https://{host}/a/{a['answer_id']}", "position": i})
                    store_posts(c, q["link"], _unescape(q.get("title", "")), ", ".join(q.get("tags", [])[:4]),
                                [r for r in raw if r["content"]], {"sig": sig}, replies=q.get("answer_count"))
            if data.get("quota_remaining", 100) < 5:
                c.log("Quota de l'API Stack Exchange presque épuisé, arrêt.")
                break
            if not data.get("has_more"):
                if started_backfill:
                    state["backfill_done"] = True
                break
            if page <= 3 and len(changed) < len(items) * 0.5 and not started_backfill:
                page = max(4, state.get("backfill_page", 4))
                started_backfill = True
                if state.get("backfill_done"):
                    break
                continue
            page += 1
            if started_backfill:
                state["backfill_page"] = page
    finally:
        c.db.set_state(c.sid, state)


def _unescape(s):
    import html
    return html.unescape(s or "")


# ------------------------------------------------------------------------------ Reddit
def crawl_reddit(c):
    m = re.search(r"/r/([A-Za-z0-9_]+)", c.site["url"])
    if not m:
        raise FetchError("Adresse Reddit attendue : https://www.reddit.com/r/<nom>/")
    sub = m.group(1)
    c.fetcher.delay = max(c.fetcher.delay, 6.0)   # limite des accès non authentifiés
    state = c.db.get_state(c.sid)
    after = None
    rounds = 0
    try:
        while c.budget_left() > 0:
            url = f"https://www.reddit.com/r/{sub}/new.json?limit=100&raw_json=1" + (f"&after={after}" if after else "")
            data = c.fetch_json(url)
            children = data.get("data", {}).get("children", [])
            if not children:
                break
            changed = 0
            for ch in children:
                d = ch.get("data", {})
                purl = "https://www.reddit.com" + d.get("permalink", "")
                sig = str(d.get("num_comments"))
                if not _changed(c, purl, sig):
                    continue
                changed += 1
                if c.budget_left() <= 0:
                    break
                raw = [{"content": (d.get("title", "") + "\n\n" + (d.get("selftext") or "")).strip(),
                        "author": d.get("author"), "date": _ts(d.get("created_utc")), "ext_id": d.get("id"),
                        "url": purl, "position": 1}]
                if d.get("num_comments"):
                    try:
                        cm = c.fetch_json(f"https://www.reddit.com/comments/{d['id']}.json?limit=200&depth=5"
                                          f"&raw_json=1&sort=top")
                        if isinstance(cm, list) and len(cm) > 1:
                            _reddit_flatten(cm[1].get("data", {}).get("children", []), raw)
                    except FetchError as e:
                        c._error(purl, e)
                store_posts(c, purl, d.get("title", ""), d.get("link_flair_text") or f"r/{sub}",
                            [r for r in raw if r["content"]], {"sig": sig}, replies=d.get("num_comments"))
            after = data.get("data", {}).get("after")
            rounds += 1
            if not after:
                break
            if rounds >= 3 and changed < len(children) * 0.5:
                after = state.get("after") or after
            state["after"] = after
    finally:
        c.db.set_state(c.sid, state)


def _reddit_flatten(children, out, depth=0):
    for ch in children:
        if ch.get("kind") != "t1":
            continue
        d = ch.get("data", {})
        body = d.get("body") or ""
        if body and body not in ("[deleted]", "[removed]"):
            out.append({"content": body, "author": d.get("author"), "date": _ts(d.get("created_utc")),
                        "ext_id": d.get("id"), "url": "https://www.reddit.com" + d.get("permalink", ""),
                        "position": len(out) + 1})
        rep = d.get("replies")
        if isinstance(rep, dict) and depth < 6:
            _reddit_flatten(rep.get("data", {}).get("children", []), out, depth + 1)
