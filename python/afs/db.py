"""Base SQLite : sites, sujets, messages, index plein texte FTS5, file d'attente du crawl,
vocabulaire (recherche approchée) et cache de traduction."""
import hashlib
import json
import os
import re
import sqlite3
import threading
import time

from .config import DB_PATH, DEFAULT_SETTINGS, SEED_PATH
from .dates import now_iso
from .textnorm import index_text

SCHEMA_VERSION = 1

SCHEMA = """
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT
);

CREATE TABLE IF NOT EXISTS sites (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    url TEXT NOT NULL UNIQUE,
    lang TEXT DEFAULT 'auto',
    category TEXT DEFAULT '',
    engine TEXT DEFAULT 'auto',
    access TEXT DEFAULT 'libre',
    access_notes TEXT DEFAULT '',
    username TEXT DEFAULT '',
    password TEXT DEFAULT '',
    cookies TEXT DEFAULT '',
    user_agent TEXT DEFAULT '',
    login_url TEXT DEFAULT '',
    include_rx TEXT DEFAULT '',
    exclude_rx TEXT DEFAULT '',
    start_urls TEXT DEFAULT '',
    max_pages INTEGER,
    delay REAL,
    respect_robots INTEGER DEFAULT 1,
    enabled INTEGER DEFAULT 1,
    verified TEXT DEFAULT '',
    status TEXT DEFAULT 'jamais',
    status_detail TEXT DEFAULT '',
    detected_engine TEXT DEFAULT '',
    last_update TEXT,
    last_duration REAL,
    posts_count INTEGER DEFAULT 0,
    threads_count INTEGER DEFAULT 0,
    created_at TEXT
);

CREATE TABLE IF NOT EXISTS site_state (
    site_id INTEGER PRIMARY KEY REFERENCES sites(id) ON DELETE CASCADE,
    data TEXT
);

CREATE TABLE IF NOT EXISTS forums (
    id INTEGER PRIMARY KEY,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    canon TEXT NOT NULL,
    title TEXT DEFAULT '',
    depth INTEGER DEFAULT 0,
    last_crawled TEXT,
    backfill_url TEXT,
    backfill_done INTEGER DEFAULT 0,
    UNIQUE(site_id, canon)
);

CREATE TABLE IF NOT EXISTS threads (
    id INTEGER PRIMARY KEY,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    canon TEXT NOT NULL,
    title TEXT DEFAULT '',
    forum_name TEXT DEFAULT '',
    created_at TEXT,
    last_post_at TEXT,
    replies INTEGER,
    lang TEXT,
    vehicle_label TEXT,
    vehicle_make TEXT,
    vehicle_model TEXT,
    vehicle_year INTEGER,
    pages_fetched INTEGER DEFAULT 0,
    last_page_url TEXT,
    title_only INTEGER DEFAULT 0,
    listing_sig TEXT,
    fetched_at TEXT,
    UNIQUE(site_id, canon)
);
CREATE INDEX IF NOT EXISTS idx_threads_site ON threads(site_id);

CREATE TABLE IF NOT EXISTS posts (
    id INTEGER PRIMARY KEY,
    thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    site_id INTEGER NOT NULL,
    ext_id TEXT,
    url TEXT,
    position INTEGER,
    author TEXT,
    posted_at TEXT,
    date_raw TEXT,
    content TEXT,
    lang TEXT,
    vehicle_label TEXT,
    vehicle_make TEXT,
    vehicle_model TEXT,
    vehicle_year INTEGER,
    tags TEXT,
    hash TEXT NOT NULL,
    is_title INTEGER DEFAULT 0,
    fetched_at TEXT,
    UNIQUE(thread_id, hash)
);
CREATE INDEX IF NOT EXISTS idx_posts_thread ON posts(thread_id);
CREATE INDEX IF NOT EXISTS idx_posts_site ON posts(site_id);
CREATE INDEX IF NOT EXISTS idx_posts_date ON posts(posted_at);
CREATE INDEX IF NOT EXISTS idx_posts_make ON posts(vehicle_make);

CREATE TABLE IF NOT EXISTS queue (
    id INTEGER PRIMARY KEY,
    site_id INTEGER NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    canon TEXT NOT NULL,
    kind TEXT NOT NULL,
    meta TEXT,
    priority REAL DEFAULT 0,
    tries INTEGER DEFAULT 0,
    added_at TEXT,
    UNIQUE(site_id, canon, kind)
);

CREATE TABLE IF NOT EXISTS vocab (
    term TEXT PRIMARY KEY,
    df INTEGER DEFAULT 0
);
CREATE TABLE IF NOT EXISTS vocab_tri (
    tri TEXT NOT NULL,
    term TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_vocab_tri ON vocab_tri(tri);

CREATE TABLE IF NOT EXISTS translations (
    key TEXT PRIMARY KEY,
    src TEXT,
    tgt TEXT,
    provider TEXT,
    text TEXT,
    created_at TEXT
);
"""

FTS_SCHEMA = """
CREATE VIRTUAL TABLE IF NOT EXISTS posts_fts USING fts5(
    title, content, vehicle, tags,
    tokenize = 'unicode61 remove_diacritics 2'
);
CREATE VIRTUAL TABLE IF NOT EXISTS posts_vocab USING fts5vocab(posts_fts, 'row');
"""

SITE_FIELDS = ["name", "url", "lang", "category", "engine", "access", "access_notes", "username", "password",
               "cookies", "user_agent", "login_url", "include_rx", "exclude_rx", "start_urls", "max_pages",
               "delay", "respect_robots", "enabled", "verified"]

_tls = threading.local()


class Database:
    def __init__(self, path=None):
        self.path = path or DB_PATH
        d = os.path.dirname(self.path)
        if d:
            os.makedirs(d, exist_ok=True)
        self.write_lock = threading.RLock()
        self._init()

    # ------------------------------------------------------------------ connexion
    def conn(self):
        cache = getattr(_tls, "conns", None)
        if cache is None:
            cache = _tls.conns = {}
        c = cache.get(self.path)
        if c is None:
            c = sqlite3.connect(self.path, timeout=60, check_same_thread=False)
            c.row_factory = sqlite3.Row
            c.execute("PRAGMA journal_mode=WAL")
            c.execute("PRAGMA synchronous=NORMAL")
            c.execute("PRAGMA foreign_keys=ON")
            c.execute("PRAGMA busy_timeout=60000")
            cache[self.path] = c
        return c

    def close(self):
        cache = getattr(_tls, "conns", None) or {}
        c = cache.pop(self.path, None)
        if c is not None:
            c.close()

    def _init(self):
        c = self.conn()
        with self.write_lock:
            c.executescript(SCHEMA)
            try:
                c.executescript(FTS_SCHEMA)
            except sqlite3.OperationalError as e:  # SQLite compilé sans FTS5 (très rare)
                raise RuntimeError(
                    "Votre version de SQLite ne gère pas FTS5. Installez Python 3.10 ou plus récent "
                    "(python.org) : il embarque une version de SQLite compatible.") from e
            c.execute(f"PRAGMA user_version={SCHEMA_VERSION}")
            c.commit()

    def execute(self, sql, params=()):
        with self.write_lock:
            c = self.conn()
            cur = c.execute(sql, params)
            c.commit()
            return cur

    def query(self, sql, params=()):
        return self.conn().execute(sql, params).fetchall()

    def query_one(self, sql, params=()):
        return self.conn().execute(sql, params).fetchone()

    # ------------------------------------------------------------------ réglages
    def get_settings(self):
        s = dict(DEFAULT_SETTINGS)
        for row in self.query("SELECT key, value FROM settings"):
            try:
                s[row["key"]] = json.loads(row["value"])
            except (TypeError, ValueError):
                pass
        return s

    def set_settings(self, values):
        with self.write_lock:
            c = self.conn()
            for k, v in values.items():
                if k not in DEFAULT_SETTINGS:
                    continue
                default = DEFAULT_SETTINGS[k]
                try:
                    if isinstance(default, bool):
                        v = v if isinstance(v, bool) else str(v).lower() in ("1", "true", "on", "oui", "yes")
                    elif isinstance(default, int):
                        v = int(v)
                    elif isinstance(default, float):
                        v = float(v)
                    else:
                        v = "" if v is None else str(v)
                except (TypeError, ValueError):
                    continue
                c.execute("INSERT INTO settings(key, value) VALUES(?, ?) "
                          "ON CONFLICT(key) DO UPDATE SET value=excluded.value", (k, json.dumps(v)))
            c.commit()
        return self.get_settings()

    # ------------------------------------------------------------------ sites
    def list_sites(self):
        return [dict(r) for r in self.query("SELECT * FROM sites ORDER BY category, name COLLATE NOCASE")]

    def get_site(self, site_id):
        r = self.query_one("SELECT * FROM sites WHERE id=?", (site_id,))
        return dict(r) if r else None

    @staticmethod
    def _clean_site(data, partial=False):
        out = {}
        for k in SITE_FIELDS:
            if k not in data:
                continue
            v = data[k]
            if k in ("max_pages",):
                v = int(v) if v not in (None, "", "null") else None
            elif k == "delay":
                v = float(v) if v not in (None, "", "null") else None
            elif k in ("respect_robots", "enabled"):
                v = 1 if (v is True or str(v).lower() in ("1", "true", "on", "oui", "yes")) else 0
            elif k == "start_urls" and isinstance(v, (list, tuple)):
                v = "\n".join(x.strip() for x in v if x and x.strip())
            else:
                v = "" if v is None else str(v).strip() if k not in ("cookies",) else str(v)
            out[k] = v
        if "url" in out:
            out["url"] = normalize_site_url(out["url"])
        for rx_field in ("include_rx", "exclude_rx"):
            if out.get(rx_field):
                try:
                    re.compile(out[rx_field])
                except re.error as e:
                    raise ValueError(f"Expression régulière invalide ({rx_field}) : {e}")
        if not partial:
            if not out.get("url"):
                raise ValueError("L'adresse (URL) du site est obligatoire.")
            if not out.get("name"):
                out["name"] = re.sub(r"^www\.", "", re.sub(r"^https?://", "", out["url"]).split("/")[0])
        return out

    def add_site(self, data):
        d = self._clean_site(data)
        d.setdefault("created_at", now_iso())
        cols = list(d.keys()) + (["created_at"] if "created_at" not in d else [])
        cols = list(dict.fromkeys(cols))
        with self.write_lock:
            c = self.conn()
            if c.execute("SELECT 1 FROM sites WHERE url=?", (d["url"],)).fetchone():
                raise ValueError("Ce site est déjà dans la liste.")
            cur = c.execute(f"INSERT INTO sites({', '.join(cols)}) VALUES({', '.join('?' * len(cols))})",
                            [d[k] for k in cols])
            c.commit()
            return cur.lastrowid

    def update_site(self, site_id, data):
        d = self._clean_site(data, partial=True)
        # mot de passe / cookies : une valeur vide envoyée par l'interface signifie « ne pas changer »,
        # sauf demande explicite d'effacement.
        for secret in ("password", "cookies"):
            if secret in d and d[secret] == "" and not data.get("clear_" + secret):
                d.pop(secret)
        if not d:
            return
        with self.write_lock:
            c = self.conn()
            if "url" in d:
                other = c.execute("SELECT id FROM sites WHERE url=? AND id<>?", (d["url"], site_id)).fetchone()
                if other:
                    raise ValueError("Un autre site utilise déjà cette adresse.")
            c.execute(f"UPDATE sites SET {', '.join(k + '=?' for k in d)} WHERE id=?", list(d.values()) + [site_id])
            c.commit()

    def delete_site(self, site_id):
        with self.write_lock:
            c = self.conn()
            c.execute("DELETE FROM posts_fts WHERE rowid IN (SELECT id FROM posts WHERE site_id=?)", (site_id,))
            c.execute("DELETE FROM posts WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM threads WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM forums WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM queue WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM site_state WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM sites WHERE id=?", (site_id,))
            c.commit()

    def clear_site_data(self, site_id):
        with self.write_lock:
            c = self.conn()
            c.execute("DELETE FROM posts_fts WHERE rowid IN (SELECT id FROM posts WHERE site_id=?)", (site_id,))
            c.execute("DELETE FROM posts WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM threads WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM forums WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM queue WHERE site_id=?", (site_id,))
            c.execute("DELETE FROM site_state WHERE site_id=?", (site_id,))
            c.execute("UPDATE sites SET posts_count=0, threads_count=0, status='jamais', status_detail='', "
                      "last_update=NULL WHERE id=?", (site_id,))
            c.commit()

    def import_seed(self, path=None):
        path = path or SEED_PATH
        with open(path, encoding="utf-8") as f:
            seed = json.load(f)
        added = 0
        existing = {r["url"] for r in self.query("SELECT url FROM sites")}
        with self.write_lock:
            c = self.conn()
            for s in (seed if isinstance(seed, list) else seed.get("sites", [])):
                data = {
                    "name": s.get("name"), "url": s.get("url"), "lang": s.get("lang", "auto"),
                    "category": s.get("category", ""), "engine": s.get("engine", "auto"),
                    "access": s.get("access", "libre"), "access_notes": s.get("access_notes", ""),
                    "verified": s.get("verified", ""), "include_rx": s.get("include", ""),
                    "start_urls": s.get("start_urls", []),
                    # « compte » : actif (la partie publique est indexée, le reste une fois vos identifiants
                    # renseignés). Anti-robot (non collectable) et réservé aux pros : importés désactivés.
                    "enabled": 1 if s.get("access", "libre") in ("libre", "api", "compte") else 0,
                }
                d = self._clean_site(data)
                if d["url"] in existing:
                    continue
                d["created_at"] = now_iso()
                cols = list(d.keys())
                c.execute(f"INSERT INTO sites({', '.join(cols)}) VALUES({', '.join('?' * len(cols))})",
                          [d[k] for k in cols])
                existing.add(d["url"])
                added += 1
            c.commit()
        return added

    def set_site_status(self, site_id, status, detail="", **extra):
        fields = {"status": status, "status_detail": detail[:500] if detail else ""}
        fields.update(extra)
        with self.write_lock:
            c = self.conn()
            c.execute(f"UPDATE sites SET {', '.join(k + '=?' for k in fields)} WHERE id=?",
                      list(fields.values()) + [site_id])
            c.commit()

    def refresh_site_counts(self, site_id=None):
        with self.write_lock:
            c = self.conn()
            where = "WHERE id=?" if site_id else ""
            params = (site_id,) if site_id else ()
            c.execute(f"""UPDATE sites SET
                posts_count=(SELECT COUNT(*) FROM posts p WHERE p.site_id=sites.id),
                threads_count=(SELECT COUNT(*) FROM threads t WHERE t.site_id=sites.id) {where}""", params)
            c.commit()

    def get_state(self, site_id):
        r = self.query_one("SELECT data FROM site_state WHERE site_id=?", (site_id,))
        try:
            return json.loads(r["data"]) if r else {}
        except ValueError:
            return {}

    def set_state(self, site_id, data):
        self.execute("INSERT INTO site_state(site_id, data) VALUES(?, ?) "
                     "ON CONFLICT(site_id) DO UPDATE SET data=excluded.data", (site_id, json.dumps(data)))

    # ------------------------------------------------------------------ forums / file d'attente
    def upsert_forum(self, site_id, url, canon, title="", depth=0):
        with self.write_lock:
            c = self.conn()
            c.execute("INSERT INTO forums(site_id, url, canon, title, depth) VALUES(?,?,?,?,?) "
                      "ON CONFLICT(site_id, canon) DO UPDATE SET title=CASE WHEN excluded.title<>'' "
                      "THEN excluded.title ELSE forums.title END, depth=MIN(forums.depth, excluded.depth)",
                      (site_id, url, canon, title or "", depth))
            c.commit()

    def forums_to_crawl(self, site_id, limit=500):
        return [dict(r) for r in self.query(
            "SELECT * FROM forums WHERE site_id=? ORDER BY (last_crawled IS NOT NULL), last_crawled, depth "
            "LIMIT ?", (site_id, limit))]

    def mark_forum(self, forum_id, backfill_url=None, backfill_done=None):
        fields = {"last_crawled": now_iso()}
        if backfill_url is not None:
            fields["backfill_url"] = backfill_url
        if backfill_done is not None:
            fields["backfill_done"] = 1 if backfill_done else 0
        self.execute(f"UPDATE forums SET {', '.join(k + '=?' for k in fields)} WHERE id=?",
                     list(fields.values()) + [forum_id])

    def enqueue(self, site_id, items):
        """items : liste de (url, canon, kind, meta(dict), priority)."""
        if not items:
            return
        now = now_iso()
        with self.write_lock:
            c = self.conn()
            c.executemany(
                "INSERT INTO queue(site_id, url, canon, kind, meta, priority, added_at) VALUES(?,?,?,?,?,?,?) "
                "ON CONFLICT(site_id, canon, kind) DO UPDATE SET meta=excluded.meta, url=excluded.url, "
                "priority=MAX(queue.priority, excluded.priority)",
                [(site_id, u, cn, k, json.dumps(m or {}), p, now) for u, cn, k, m, p in items])
            c.commit()

    def dequeue(self, site_id, kind, limit):
        rows = self.query("SELECT * FROM queue WHERE site_id=? AND kind=? AND tries<3 "
                          "ORDER BY priority DESC, id LIMIT ?", (site_id, kind, limit))
        out = []
        for r in rows:
            d = dict(r)
            try:
                d["meta"] = json.loads(d["meta"] or "{}")
            except ValueError:
                d["meta"] = {}
            out.append(d)
        return out

    def queue_done(self, queue_id):
        self.execute("DELETE FROM queue WHERE id=?", (queue_id,))

    def queue_failed(self, queue_id):
        self.execute("UPDATE queue SET tries=tries+1 WHERE id=?", (queue_id,))

    def requeue(self, queue_id, meta, priority):
        self.execute("UPDATE queue SET meta=?, priority=?, tries=0 WHERE id=?",
                     (json.dumps(meta or {}), priority, queue_id))

    def queue_size(self, site_id):
        r = self.query_one("SELECT COUNT(*) n FROM queue WHERE site_id=? AND tries<3", (site_id,))
        return r["n"] if r else 0

    # ------------------------------------------------------------------ sujets / messages
    def get_thread(self, site_id, canon):
        r = self.query_one("SELECT * FROM threads WHERE site_id=? AND canon=?", (site_id, canon))
        return dict(r) if r else None

    def upsert_thread(self, site_id, canon, data):
        cols = ["url", "title", "forum_name", "created_at", "last_post_at", "replies", "lang", "vehicle_label",
                "vehicle_make", "vehicle_model", "vehicle_year", "pages_fetched", "last_page_url", "title_only",
                "listing_sig", "fetched_at"]
        d = {k: data[k] for k in cols if k in data}
        with self.write_lock:
            c = self.conn()
            row = c.execute("SELECT id FROM threads WHERE site_id=? AND canon=?", (site_id, canon)).fetchone()
            if row:
                if d:
                    c.execute(f"UPDATE threads SET {', '.join(k + '=?' for k in d)} WHERE id=?",
                              list(d.values()) + [row["id"]])
                tid = row["id"]
            else:
                d.setdefault("url", canon)
                keys = ["site_id", "canon"] + list(d.keys())
                cur = c.execute(f"INSERT INTO threads({', '.join(keys)}) VALUES({', '.join('?' * len(keys))})",
                                [site_id, canon] + list(d.values()))
                tid = cur.lastrowid
            c.commit()
            return tid

    def thread_post_count(self, thread_id):
        r = self.query_one("SELECT COUNT(*) n FROM posts WHERE thread_id=? AND is_title=0", (thread_id,))
        return r["n"] if r else 0

    def insert_posts(self, thread_id, site_id, posts, title, forum_name=""):
        """posts : liste de dict (ext_id, url, position, author, posted_at, date_raw, content, lang,
        vehicle(dict|None), tags(dict), is_title). Renvoie le nombre de nouveaux messages."""
        new = 0
        now = now_iso()
        with self.write_lock:
            c = self.conn()
            if any(not p.get("is_title") for p in posts):
                # un vrai contenu remplace l'éventuel enregistrement « titre seul »
                old = c.execute("SELECT id FROM posts WHERE thread_id=? AND is_title=1", (thread_id,)).fetchall()
                for o in old:
                    c.execute("DELETE FROM posts_fts WHERE rowid=?", (o["id"],))
                    c.execute("DELETE FROM posts WHERE id=?", (o["id"],))
            for p in posts:
                content = p.get("content") or ""
                h = p.get("hash") or post_hash(p.get("ext_id"), p.get("author"), content, p.get("is_title"))
                v = p.get("vehicle") or {}
                tags = p.get("tags") or {}
                try:
                    cur = c.execute(
                        "INSERT INTO posts(thread_id, site_id, ext_id, url, position, author, posted_at, date_raw, "
                        "content, lang, vehicle_label, vehicle_make, vehicle_model, vehicle_year, tags, hash, "
                        "is_title, fetched_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                        (thread_id, site_id, p.get("ext_id"), p.get("url"), p.get("position"), p.get("author"),
                         p.get("posted_at"), p.get("date_raw"), content, p.get("lang"), v.get("label"),
                         v.get("make"), v.get("model"), v.get("year"), json.dumps(tags, ensure_ascii=False),
                         h, 1 if p.get("is_title") else 0, now))
                except sqlite3.IntegrityError:
                    continue
                pid = cur.lastrowid
                tag_text = " ".join(x for vals in tags.values() for x in vals)
                vehicle_text = " ".join(x for x in (v.get("label"), v.get("make"), v.get("model"),
                                                     v.get("engine")) if x)
                c.execute("INSERT INTO posts_fts(rowid, title, content, vehicle, tags) VALUES(?,?,?,?,?)",
                          (pid, index_text(title or ""), index_text(content), index_text(vehicle_text),
                           index_text(tag_text)))
                new += 1
            c.commit()
        return new

    def update_thread_title_fts(self, thread_id, title):
        """Si le titre d'un sujet change, réindexe la colonne titre de ses messages."""
        with self.write_lock:
            c = self.conn()
            rows = c.execute("SELECT p.id, f.content, f.vehicle, f.tags FROM posts p JOIN posts_fts f "
                             "ON f.rowid=p.id WHERE p.thread_id=?", (thread_id,)).fetchall()
            for r in rows:
                c.execute("DELETE FROM posts_fts WHERE rowid=?", (r["id"],))
                c.execute("INSERT INTO posts_fts(rowid, title, content, vehicle, tags) VALUES(?,?,?,?,?)",
                          (r["id"], index_text(title), r["content"], r["vehicle"], r["tags"]))
            c.commit()

    # ------------------------------------------------------------------ statistiques
    def stats(self):
        r = self.query_one("""SELECT
            (SELECT COUNT(*) FROM sites) sites,
            (SELECT COUNT(*) FROM sites WHERE enabled=1) sites_enabled,
            (SELECT COUNT(*) FROM threads) threads,
            (SELECT COUNT(*) FROM posts) posts,
            (SELECT MAX(last_update) FROM sites) last_update""")
        out = dict(r)
        out["languages"] = [dict(x) for x in self.query(
            "SELECT lang, COUNT(*) n FROM posts WHERE lang IS NOT NULL GROUP BY lang ORDER BY n DESC")]
        return out

    def content_languages(self, limit=10):
        rows = self.query("SELECT lang, COUNT(*) n FROM posts WHERE lang IS NOT NULL AND lang<>'' "
                          "GROUP BY lang ORDER BY n DESC LIMIT ?", (limit,))
        langs = [r["lang"] for r in rows]
        if not langs:
            # base vide : langues déclarées pour les sites actifs
            rows = self.query("SELECT lang, COUNT(*) n FROM sites WHERE enabled=1 AND lang NOT IN ('', 'auto') "
                              "GROUP BY lang ORDER BY n DESC LIMIT ?", (limit,))
            langs = [r["lang"] for r in rows]
        return langs

    # ------------------------------------------------------------------ vocabulaire (fautes de frappe)
    def refresh_vocab(self, min_df=1):
        """Met à jour le vocabulaire (mots de 4 à 24 lettres) et l'index de trigrammes."""
        t0 = time.time()
        with self.write_lock:
            c = self.conn()
            rows = c.execute("SELECT term, doc FROM posts_vocab WHERE doc>=? AND length(term) BETWEEN 4 AND 24",
                             (min_df,)).fetchall()
            known = {r["term"]: r["df"] for r in c.execute("SELECT term, df FROM vocab")}
            new_terms, upd = [], []
            for r in rows:
                t = r["term"]
                if not _VOCAB_OK.match(t):
                    continue
                if t in known:
                    if known[t] != r["doc"]:
                        upd.append((r["doc"], t))
                else:
                    new_terms.append((t, r["doc"]))
            c.executemany("INSERT OR IGNORE INTO vocab(term, df) VALUES(?, ?)", new_terms)
            c.executemany("UPDATE vocab SET df=? WHERE term=?", upd)
            tri_rows = []
            for t, _ in new_terms:
                for g in trigrams(t):
                    tri_rows.append((g, t))
            c.executemany("INSERT INTO vocab_tri(tri, term) VALUES(?, ?)", tri_rows)
            c.commit()
        return {"new": len(new_terms), "updated": len(upd), "seconds": round(time.time() - t0, 2)}

    # ------------------------------------------------------------------ cache de traduction
    def get_translation(self, key):
        r = self.query_one("SELECT text, provider FROM translations WHERE key=?", (key,))
        return (r["text"], r["provider"]) if r else (None, None)

    def put_translation(self, key, src, tgt, provider, text):
        self.execute("INSERT OR REPLACE INTO translations(key, src, tgt, provider, text, created_at) "
                     "VALUES(?,?,?,?,?,?)", (key, src, tgt, provider, text, now_iso()))


_VOCAB_OK = re.compile(r"^[^\W\d_]+$")


def trigrams(term):
    t = f"^{term}$"
    return {t[i:i + 3] for i in range(len(t) - 2)}


def post_hash(ext_id, author, content, is_title=False):
    base = ("T|" if is_title else "") + (str(ext_id) if ext_id else "") + "|" + (author or "") + "|" + \
        re.sub(r"\s+", " ", content or "")[:4000]
    return hashlib.sha1(base.encode("utf-8", "replace")).hexdigest()


def normalize_site_url(url):
    url = (url or "").strip()
    if url and not re.match(r"^https?://", url, re.I):
        url = "https://" + url
    return url
