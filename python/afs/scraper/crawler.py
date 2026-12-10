"""Crawl incrémental d'un site : index -> forums -> sujets -> messages.

Chaque MAJ dispose d'un budget de pages par site. Priorité aux nouveautés (page 1 des forums, sujets
nouveaux ou modifiés), puis remontée progressive dans l'historique (pages anciennes des forums).
La file d'attente est conservée en base : la MAJ suivante reprend là où la précédente s'est arrêtée.
"""
import re
import time
from datetime import datetime
from urllib.parse import urlparse

from ..dates import iso, now_iso
from ..ingest import prepare_post, thread_vehicle
from . import api_sources
from .engines import EXCLUDE_URL, PostData, analyze, single_page_text
from .fetcher import (FetchError, Fetcher, LOGIN_MARKERS, LoginRequired, ProtectedError, RobotsDisallowed,
                      page_canon, same_site)


class BudgetExhausted(Exception):
    pass


class SiteCrawler:
    MAX_DEPTH = 5

    def __init__(self, db, site, settings, stop_event=None, progress=None):
        self.db = db
        self.site = site
        self.settings = settings
        self.sid = site["id"]
        self.progress = progress or (lambda **kw: None)
        self.fetcher = Fetcher(site, settings, stop_event, log=self.log)
        self.budget = int(site.get("max_pages") or settings.get("max_pages", 150))
        self.max_thread_pages = max(1, int(settings.get("max_thread_pages", 8)))
        eng = site.get("engine") or "auto"
        self.forced_engine = eng not in ("auto", "")
        self.engine = eng if self.forced_engine else (site.get("detected_engine") or None)
        lang = site.get("lang") or "auto"
        self.lang = None if lang == "auto" else lang
        u = urlparse(site["url"])
        self.host = u.netloc.lower()
        self.include = re.compile(site["include_rx"], re.I) if site.get("include_rx") else None
        self.exclude = re.compile(site["exclude_rx"], re.I) if site.get("exclude_rx") else None
        path = u.path or "/"
        if not path.endswith("/"):
            path = path.rsplit("/", 1)[0] + "/"
        self.prefix = path if not self.include else "/"
        self.stats = {"pages": 0, "new_posts": 0, "threads": 0, "title_only": 0, "errors": 0, "skipped": 0}
        self.messages = []
        self.consecutive_errors = 0

    # ------------------------------------------------------------------ utilitaires
    def log(self, msg):
        self.messages.append(msg)
        self.messages = self.messages[-50:]
        self.progress(message=msg)

    def _report(self):
        self.progress(pages=self.stats["pages"], new_posts=self.stats["new_posts"], threads=self.stats["threads"],
                      budget=self.budget)

    def allowed(self, url):
        if not url or not same_site(url, self.host):
            return False
        p = urlparse(url)
        rel = p.path + ("?" + p.query if p.query else "")
        if EXCLUDE_URL.search(rel):
            return False
        if self.exclude and self.exclude.search(url):
            return False
        if self.include:
            return bool(self.include.search(url))
        return p.path.startswith(self.prefix) or self.prefix == "/"

    def budget_left(self):
        return self.budget - self.stats["pages"]

    def fetch(self, url):
        cached = getattr(self, "_prefetched", {}).pop(url, None)
        if cached is not None:
            return cached
        if self.stats["pages"] >= self.budget:
            raise BudgetExhausted()
        self.stats["pages"] += 1
        try:
            r = self.fetcher.get(url)
            self.consecutive_errors = 0
            return r
        finally:
            self._report()

    def fetch_json(self, url, api=False):
        """JSON d'une API. api=True : hôte d'API officielle (robots.txt non applicable)."""
        if self.stats["pages"] >= self.budget:
            raise BudgetExhausted()
        self.stats["pages"] += 1
        try:
            data = self.fetcher.get_json(url, check_robots=not api)
            self.consecutive_errors = 0
            return data
        finally:
            self._report()

    def _error(self, url, e):
        self.stats["errors"] += 1
        self.consecutive_errors += 1
        self.log(f"Erreur sur {url} : {e}")
        if self.consecutive_errors >= 8:
            raise FetchError("Trop d'erreurs consécutives, site interrompu.")

    # ------------------------------------------------------------------ point d'entrée
    def run(self):
        t0 = time.time()
        kind = api_sources.api_kind(self.site, self.engine)
        if not kind and self.site.get("username") and self.site.get("password"):
            ok, msg = self.fetcher.login(self.site.get("login_url") or None)
            self.log(msg)
        if not kind and not self.engine:
            # première visite : détection du moteur (une Discourse se lit par son API JSON)
            r = self.fetch(self.site["url"])
            self._prefetched = {self.site["url"]: r}
            from .engines import detect_engine
            self.engine = detect_engine(r.text, r.url)
            kind = api_sources.api_kind(self.site, self.engine)
        if kind:
            self.engine = kind
            return self.run_api(kind, t0)
        starts = [self.site["url"]] + [u.strip() for u in (self.site.get("start_urls") or "").splitlines() if u.strip()]
        for s in starts:
            self.db.upsert_forum(self.sid, s, page_canon(s), "", 0)
        try:
            # A. nouveautés : page 1 des forums (40 % du budget au maximum)
            listing_budget = max(3, int(self.budget * 0.4))
            crawled = set()
            stop = False
            while not stop:
                # la liste est relue à chaque tour : les sous-forums découverts sont visités dans la même MAJ
                forums = [f for f in self.db.forums_to_crawl(self.sid, 5000) if f["id"] not in crawled]
                if not forums:
                    break
                for f in forums:
                    if crawled and self.stats["pages"] >= listing_budget:
                        stop = True
                        break
                    is_start = not crawled and f["depth"] == 0
                    crawled.add(f["id"])
                    self.crawl_forum(f, f["url"], recent=True, is_start=is_start)
                    if f["depth"] == 0 and len(crawled) == 1:
                        break   # relire la liste après la page d'accueil (sous-forums à visiter en priorité)
            # B. sujets en attente
            self.crawl_threads()
            # C. historique : pages anciennes des forums, puis leurs sujets
            while self.budget_left() > 0:
                pending = [f for f in self.db.forums_to_crawl(self.sid, 5000)
                           if f["backfill_url"] and not f["backfill_done"]]
                if not pending:
                    break
                for f in pending:
                    if self.budget_left() <= 0:
                        break
                    self.crawl_forum(f, f["backfill_url"], recent=False)
                    self.crawl_threads()
        except BudgetExhausted:
            pass
        return self._result(t0)

    def run_api(self, kind, t0):
        try:
            api_sources.crawl(self, kind)
        except BudgetExhausted:
            pass
        return self._result(t0)

    def _result(self, t0):
        q = self.db.queue_size(self.sid)
        s = self.stats
        detail = (f"{s['pages']} pages lues, {s['new_posts']} nouveaux messages, {s['threads']} sujets mis à jour"
                  + (f", {s['title_only']} sujets réservés aux membres (titre seul)" if s["title_only"] else "")
                  + (f", {s['errors']} erreurs" if s["errors"] else "")
                  + (f" — {q} sujets en attente pour la prochaine MAJ" if q else ""))
        status = "ok" if s["errors"] == 0 or s["new_posts"] > 0 else "partiel"
        if s["pages"] > 0 and s["new_posts"] == 0 and s["threads"] == 0 and s["title_only"] == 0 and not q:
            status = "vide"
            detail += " — aucun sujet reconnu : vérifiez l'adresse (page d'accueil du forum) ou le moteur."
        return {"status": status, "detail": detail, "engine": self.engine, "seconds": round(time.time() - t0, 1),
                **s}

    # ------------------------------------------------------------------ forums
    def crawl_forum(self, forum, url, recent=True, is_start=False):
        pages = 0
        while url:
            if self.stats["pages"] >= self.budget:
                raise BudgetExhausted()
            try:
                r = self.fetch(url)
            except (ProtectedError, LoginRequired):
                if is_start:
                    raise
                self.log(f"Accès refusé à {url}")
                self.db.mark_forum(forum["id"], backfill_done=True)
                return
            except RobotsDisallowed as e:
                if is_start:
                    raise
                self.log(str(e))
                self.db.mark_forum(forum["id"], backfill_done=True)
                return
            except FetchError as e:
                if is_start:
                    raise
                self._error(url, e)
                self.db.mark_forum(forum["id"])
                return
            data = analyze(r.text, r.url, self.engine, self.lang)
            if not self.forced_engine and data.engine != "generic":
                self.engine = data.engine
            if is_start and LOGIN_MARKERS.search(r.text[:100000]) and not data.threads and not data.forums:
                raise LoginRequired("La page d'accueil du forum demande une connexion.")
            for fu, ft in data.forums:
                if self.allowed(fu) and forum["depth"] < self.MAX_DEPTH:
                    self.db.upsert_forum(self.sid, fu, page_canon(fu), ft, forum["depth"] + 1)
            forum_name = data.title or forum.get("title") or ""
            changed = self.enqueue_threads(data.threads, forum_name, recent)
            pages += 1
            nxt = data.next_url if data.next_url and self.allowed(data.next_url) else None
            if recent:
                self.db.mark_forum(forum["id"], backfill_url=(nxt or "") if not forum.get("backfill_url") and
                                   not forum.get("backfill_done") else None,
                                   backfill_done=True if (not nxt and not forum.get("backfill_url")) else None)
                # forum très actif : on continue tant que la majorité des sujets a changé (3 pages max)
                if nxt and data.threads and changed >= len(data.threads) * 0.5 and pages < 3:
                    url = nxt
                    continue
                return
            # remontée dans l'historique : une page par appel
            self.db.mark_forum(forum["id"], backfill_url=nxt or "", backfill_done=not nxt)
            return

    def enqueue_threads(self, threads, forum_name, recent):
        items, changed = [], 0
        now_ts = time.time()
        for t in threads:
            if not self.allowed(t.url):
                continue
            canon = page_canon(t.url)
            sig = f"{t.replies if t.replies is not None else ''}|{iso(t.last_date) or t.last_raw}"
            ex = self.db.get_thread(self.sid, canon)
            if ex and ex.get("listing_sig") == sig and (ex.get("pages_fetched") or ex.get("title_only")) \
                    and sig != "|":
                self.stats["skipped"] += 1
                continue
            if ex and sig == "|" and ex.get("pages_fetched") and not recent:
                continue
            changed += 1
            ts = t.last_date.timestamp() if t.last_date else (now_ts if recent else now_ts - 86400 * 365 * 5)
            prio = ts / 1e9 + (0.5 if recent else 0) - (0.3 if t.sticky else 0)
            items.append((t.url, canon, "thread", {
                "title": t.title, "replies": t.replies, "last": iso(t.last_date), "last_raw": t.last_raw,
                "sig": sig, "forum": forum_name, "changed": bool(ex)}, prio))
        self.db.enqueue(self.sid, items)
        return changed

    # ------------------------------------------------------------------ sujets
    def crawl_threads(self):
        seen = getattr(self, "_seen_queue", None)
        if seen is None:
            seen = self._seen_queue = set()
        while self.budget_left() > 0:
            batch = [b for b in self.db.dequeue(self.sid, "thread", 30 + len(seen)) if b["id"] not in seen][:30]
            if not batch:
                return
            for item in batch:
                seen.add(item["id"])
                if self.budget_left() <= 0:
                    raise BudgetExhausted()
                try:
                    done = self.crawl_thread(item)
                except BudgetExhausted:
                    raise
                except (ProtectedError, LoginRequired):
                    self.store_title_only(item)
                    done = True
                except RobotsDisallowed as e:
                    self.log(str(e))
                    self.store_title_only(item)
                    done = True
                except FetchError as e:
                    self._error(item["url"], e)
                    done = False
                if done == "requeued":
                    continue
                if done:
                    self.db.queue_done(item["id"])
                else:
                    self.db.queue_failed(item["id"])

    def store_title_only(self, item):
        meta = item.get("meta") or {}
        title = meta.get("title") or ""
        if not title:
            return
        canon = item["canon"]
        ex = self.db.get_thread(self.sid, canon)
        tv = thread_vehicle(title, "", meta.get("forum", ""))
        tid = self.db.upsert_thread(self.sid, canon, {
            "url": item["url"], "title": title, "forum_name": meta.get("forum", ""), "last_post_at": meta.get("last"),
            "replies": meta.get("replies"), "title_only": 0 if (ex and ex.get("pages_fetched")) else 1,
            "listing_sig": meta.get("sig"), "fetched_at": now_iso(), "lang": self.lang,
            "vehicle_label": (tv or {}).get("label"), "vehicle_make": (tv or {}).get("make"),
            "vehicle_model": (tv or {}).get("model"), "vehicle_year": (tv or {}).get("year")})
        if ex and ex.get("pages_fetched"):
            return
        last = None
        if meta.get("last"):
            try:
                last = datetime.fromisoformat(meta["last"])
            except ValueError:
                last = None
        p = prepare_post("", title, self.lang, date=last, date_raw=meta.get("last_raw"), url=item["url"],
                         is_title=True, tvehicle=tv)
        n = self.db.insert_posts(tid, self.sid, [p], title, meta.get("forum", ""))
        if n:
            self.stats["title_only"] += 1

    def crawl_thread(self, item):
        meta = item.get("meta") or {}
        canon = item["canon"]
        ex = self.db.get_thread(self.sid, canon)
        url = meta.get("resume_url") or item["url"]
        if ex and ex.get("pages_fetched") and ex.get("last_page_url") and not meta.get("resume_url"):
            url = ex["last_page_url"]   # sujet déjà lu : on reprend à la dernière page connue
        title = meta.get("title") or (ex or {}).get("title") or ""
        forum = meta.get("forum") or (ex or {}).get("forum_name") or ""
        tv = None
        if ex and ex.get("vehicle_label"):
            tv = {"label": ex["vehicle_label"], "make": ex["vehicle_make"], "model": ex["vehicle_model"],
                  "year": ex["vehicle_year"]}
        pages, new_total, last_url, tid = 0, 0, None, (ex or {}).get("id")
        position = self.db.thread_post_count(tid) if tid else 0
        while url and pages < self.max_thread_pages:
            r = self.fetch(url)
            data = analyze(r.text, r.url, self.engine, self.lang)
            posts = data.posts
            if not posts:
                if pages == 0 and (LOGIN_MARKERS.search(r.text[:200000]) and data.has_login_form):
                    self.store_title_only(item)
                    return True
                if pages == 0 and not ex:
                    txt = single_page_text(r.text)
                    if len(txt) >= 200:
                        posts = [PostData(content=txt[:20000], url=r.url)]
                if not posts:
                    if pages == 0 and not ex:
                        self.store_title_only(item)
                    break
            if data.title and (not title or pages == 0):
                title = data.title
            crumbs = [c for c in data.breadcrumb if c and c != title]
            if crumbs:
                forum = crumbs[-1]
            if tv is None:
                tv = thread_vehicle(title, posts[0].content if posts else "", forum)
            prepared = []
            for p in posts:
                position += 1
                prepared.append(prepare_post(p.content, title, self.lang, author=p.author, date_raw=p.date_raw,
                                             date=p.date, ext_id=p.ext_id, url=p.url, position=position,
                                             tvehicle=tv))
            first_date = next((x["posted_at"] for x in prepared if x["posted_at"]), None)
            last_date = max((x["posted_at"] for x in prepared if x["posted_at"]), default=None)
            langs = [x["lang"] for x in prepared if x["lang"]]
            fields = {"url": item["url"], "title": title, "forum_name": forum, "title_only": 0,
                      "lang": max(set(langs), key=langs.count) if langs else self.lang,
                      "vehicle_label": (tv or {}).get("label"), "vehicle_make": (tv or {}).get("make"),
                      "vehicle_model": (tv or {}).get("model"), "vehicle_year": (tv or {}).get("year")}
            if not ex and pages == 0 and first_date:
                fields["created_at"] = first_date
            if last_date:
                fields["last_post_at"] = max(last_date, (ex or {}).get("last_post_at") or "")
            if meta.get("replies") is not None:
                fields["replies"] = meta["replies"]
            old_title = (ex or {}).get("title")
            tid = self.db.upsert_thread(self.sid, canon, fields)
            if ex and old_title and old_title != title:
                self.db.update_thread_title_fts(tid, title)
            new = self.db.insert_posts(tid, self.sid, prepared, title, forum)
            new_total += new
            self.stats["new_posts"] += new
            pages += 1
            last_url = r.url
            nxt = data.next_url
            url = nxt if nxt and page_canon(nxt) == page_canon(r.url) and self.allowed(nxt) else None
        if tid:
            done_pages = ((ex or {}).get("pages_fetched") or 0) + pages
            upd = {"pages_fetched": done_pages, "fetched_at": now_iso(), "listing_sig": meta.get("sig")}
            if last_url:
                upd["last_page_url"] = last_url
            self.db.upsert_thread(self.sid, canon, upd)
            self.stats["threads"] += 1
        if url:
            # sujet très long : la suite sera lue plus tard (même MAJ s'il reste du budget, sinon la suivante)
            self.db.requeue(item["id"], dict(meta, resume_url=url), -1.0)
            return "requeued"
        return True
