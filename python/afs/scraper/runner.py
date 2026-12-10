"""Exécution des MAJ en arrière-plan (plusieurs sites en parallèle) et test d'accès d'un site."""
import html
import re
import threading
import time
import traceback
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from urllib.parse import urlparse

from ..dates import now_iso
from . import api_sources
from .crawler import SiteCrawler
from .engines import analyze, detect_engine
from .fetcher import (FetchError, Fetcher, LoginRequired, ProtectedError, RobotsDisallowed, StopRequested)

STATUS_LABELS = {
    "jamais": "Jamais mis à jour", "en attente": "En attente", "en cours": "En cours", "ok": "À jour",
    "partiel": "Partiel (erreurs)", "vide": "Aucun contenu reconnu", "protégé": "Protégé anti-robot",
    "connexion requise": "Connexion requise", "robots": "Refusé par robots.txt", "erreur": "Erreur",
    "interrompu": "Interrompu",
}


class UpdateManager:
    def __init__(self, db):
        self.db = db
        self.lock = threading.Lock()
        self.stop_event = threading.Event()
        self.thread = None
        self.state = {"running": False, "started_at": None, "finished_at": None, "sites": {}, "order": [],
                      "log": deque(maxlen=400), "total_new": 0, "done": 0, "total": 0, "pages": 0}

    # -------------------------------------------------------------- état
    def _log(self, msg, site=None):
        line = time.strftime("%H:%M:%S") + " " + (f"[{site}] " if site else "") + msg
        with self.lock:
            self.state["log"].append(line)

    def status(self):
        with self.lock:
            st = dict(self.state)
            st["log"] = list(self.state["log"])[-150:]
            st["sites"] = [dict(self.state["sites"][k]) for k in self.state["order"] if k in self.state["sites"]]
            st.pop("order", None)
            return st

    def running(self):
        return bool(self.thread and self.thread.is_alive())

    # -------------------------------------------------------------- commandes
    def start(self, site_ids=None):
        with self.lock:
            if self.thread and self.thread.is_alive():
                return False, "Une mise à jour est déjà en cours."
            sites = self.db.list_sites()
            if site_ids:
                ids = {int(i) for i in site_ids}
                sites = [s for s in sites if s["id"] in ids]
            else:
                sites = [s for s in sites if s["enabled"]]
            if not sites:
                return False, "Aucun site actif à mettre à jour."
            self.stop_event = threading.Event()
            self.state.update({"running": True, "started_at": now_iso(), "finished_at": None, "total_new": 0,
                               "done": 0, "total": len(sites), "pages": 0, "order": [s["id"] for s in sites],
                               "sites": {s["id"]: {"id": s["id"], "name": s["name"], "state": "en attente",
                                                   "pages": 0, "new_posts": 0, "threads": 0, "message": "",
                                                   "budget": s.get("max_pages")} for s in sites}})
            self.state["log"].clear()
            self.thread = threading.Thread(target=self._run_all, args=(sites,), daemon=True, name="afs-update")
            self.thread.start()
            return True, f"Mise à jour lancée pour {len(sites)} site(s)."

    def stop(self):
        self.stop_event.set()
        self._log("Arrêt demandé : fin des requêtes en cours…")

    # -------------------------------------------------------------- exécution
    def _run_all(self, sites):
        settings = self.db.get_settings()
        workers = max(1, min(int(settings.get("concurrency", 4)), 12))
        self._log(f"MAJ de {len(sites)} site(s), {workers} en parallèle")
        try:
            with ThreadPoolExecutor(max_workers=workers, thread_name_prefix="afs-site") as ex:
                futs = [ex.submit(self._run_site, s, settings) for s in sites]
                for f in futs:
                    try:
                        f.result()
                    except Exception:  # pragma: no cover
                        self._log("Erreur interne : " + traceback.format_exc(limit=2))
            self._log("Mise à jour du vocabulaire (recherche approchée)…")
            try:
                self.db.refresh_vocab()
            except Exception as e:  # pragma: no cover
                self._log(f"Vocabulaire non mis à jour : {e}")
            self.db.refresh_site_counts()
        finally:
            with self.lock:
                self.state["running"] = False
                self.state["finished_at"] = now_iso()
            self._log(f"Terminé : {self.state['total_new']} nouveaux messages.")
            self.db.close()

    def _progress_fn(self, sid, name):
        last = {"pages": 0, "new_posts": 0}

        def progress(**kw):
            with self.lock:
                st = self.state["sites"].get(sid)
                if st is None:
                    return
                if "message" in kw:
                    st["message"] = kw["message"][:300]
                    self.state["log"].append(time.strftime("%H:%M:%S") + f" [{name}] " + kw["message"][:300])
                for k in ("pages", "new_posts", "threads", "budget"):
                    if k in kw:
                        if k in last:
                            delta = kw[k] - last[k]
                            last[k] = kw[k]
                            if k == "new_posts":
                                self.state["total_new"] += delta
                            else:
                                self.state["pages"] += delta
                        st[k] = kw[k]
        return progress

    def _run_site(self, site, settings):
        sid, name = site["id"], site["name"]
        if self.stop_event.is_set():
            self._set(sid, "interrompu", "")
            return
        self._set(sid, "en cours", "Démarrage…")
        self.db.set_site_status(sid, "en cours", "")
        t0 = time.time()
        crawler = SiteCrawler(self.db, site, settings, self.stop_event, self._progress_fn(sid, name))
        status, detail = "erreur", ""
        try:
            res = crawler.run()
            status, detail = res["status"], res["detail"]
        except StopRequested:
            status, detail = "interrompu", f"Interrompu après {crawler.stats['pages']} pages " \
                                           f"({crawler.stats['new_posts']} nouveaux messages)."
        except ProtectedError as e:
            status, detail = "protégé", str(e)
        except LoginRequired as e:
            status, detail = "connexion requise", str(e) + " Renseignez un identifiant/mot de passe ou vos cookies."
        except RobotsDisallowed as e:
            status, detail = "robots", str(e) + " (le site interdit l'exploration automatique de cette page)"
        except FetchError as e:
            status, detail = "erreur", str(e)
        except Exception as e:  # pragma: no cover - sécurité
            status, detail = "erreur", f"{e.__class__.__name__} : {e}"
            self._log(traceback.format_exc(limit=3), name)
        dur = round(time.time() - t0, 1)
        with self.lock:   # chiffres définitifs du site (la progression n'est envoyée que par étapes)
            st = self.state["sites"].get(sid)
            if st is not None:
                for k, total_key in (("new_posts", "total_new"), ("pages", "pages")):
                    final = crawler.stats.get(k, st.get(k, 0)) or 0
                    self.state[total_key] += final - (st.get(k) or 0)
                    st[k] = final
        self.db.set_site_status(sid, status, detail, last_update=now_iso(), last_duration=dur,
                                detected_engine=crawler.engine or "")
        self.db.refresh_site_counts(sid)
        self._set(sid, status, detail)
        self._log(f"{STATUS_LABELS.get(status, status)} — {detail}", name)
        with self.lock:
            self.state["done"] += 1
        self.db.close()

    def _set(self, sid, state, message):
        with self.lock:
            st = self.state["sites"].get(sid)
            if st:
                st["state"] = state
                st["message"] = message[:400]


def _test_api(f, site, kind, out):
    step = out["steps"].append
    if kind == "discourse":
        base = api_sources._discourse_base(site["url"])
        data = f.get_json(f"{base}/latest.json?no_definitions=true")
        topics = data.get("topic_list", {}).get("topics", [])
        step(f"API Discourse : {len(topics)} sujets récents lisibles.")
        out["sample"] = [t.get("title") or t.get("fancy_title") or "" for t in topics[:8]]
    elif kind == "stackexchange":
        host = urlparse(site["url"]).netloc.lower()
        sp = host.replace(".stackexchange.com", "").replace(".com", "")
        data = f.get_json(f"{api_sources.SE_API}/questions?order=desc&sort=activity&site={sp}&pagesize=8",
                          check_robots=False)
        items = data.get("items", [])
        step(f"API Stack Exchange : {len(items)} questions récentes lisibles "
             f"(quota restant aujourd'hui : {data.get('quota_remaining', '?')} requêtes).")
        out["sample"] = [html.unescape(q.get("title", "")) for q in items]
    elif kind == "reddit":
        m = re.search(r"/r/([A-Za-z0-9_]+)", site["url"])
        if not m:
            raise FetchError("Adresse Reddit attendue : https://www.reddit.com/r/<nom>/")
        data = f.get_json(f"https://www.reddit.com/r/{m.group(1)}/new.json?limit=8&raw_json=1")
        children = data.get("data", {}).get("children", [])
        step(f"API Reddit : {len(children)} sujets récents lisibles.")
        out["sample"] = [c.get("data", {}).get("title", "") for c in children]
    out["engine"] = kind
    out["ok"] = True
    out["status"] = "ok"


def test_site(db, site, settings):
    """Vérifie l'accès à un site (sans rien enregistrer) et renvoie un diagnostic lisible."""
    out = {"ok": False, "steps": []}
    f = Fetcher(site, dict(settings, delay=0.5), None)
    step = out["steps"].append
    hint = site.get("engine") if site.get("engine") not in ("auto", "", None) else None
    try:
        kind = api_sources.api_kind(site, hint)
        if kind in ("stackexchange", "reddit"):
            _test_api(f, site, kind, out)
            return out
        if f.respect_robots:
            if not f.allowed(site["url"]):
                step("robots.txt interdit l'accès à cette adresse.")
                out["status"] = "robots"
                return out
            step("robots.txt : accès autorisé.")
        if site.get("username") and site.get("password"):
            ok, msg = f.login(site.get("login_url") or None)
            step(msg)
        r = f.get(site["url"])
        step(f"Page chargée (HTTP {r.status}, {max(1, len(r.text) // 1024)} Ko).")
        eng = hint or detect_engine(r.text, r.url)
        out["engine"] = eng
        if eng == "discourse":
            step("Moteur détecté : Discourse (lecture par son API).")
            _test_api(f, site, "discourse", out)
            return out
        data = analyze(r.text, r.url, hint, site.get("lang"))
        step(f"Moteur détecté : {eng}. {len(data.forums)} forums, {len(data.threads)} sujets, "
             f"{len(data.posts)} messages trouvés sur cette page.")
        if data.has_login_form and not f.logged_in and not (site.get("cookies") or "").strip():
            step("Un formulaire de connexion est présent : certaines sections peuvent être réservées aux membres.")
        if not (data.forums or data.threads or data.posts):
            step("Aucun forum, sujet ni message reconnu sur cette page : indiquez l'adresse de l'index du forum "
                 "ou d'une rubrique, ou choisissez le logiciel de forum dans le formulaire.")
            out["status"] = "vide"
            return out
        out["ok"] = True
        out["status"] = "ok"
        out["sample"] = [t.title for t in data.threads[:8]] or [x[1] for x in data.forums[:8]]
    except ProtectedError as e:
        out["status"] = "protégé"
        step(str(e))
    except LoginRequired as e:
        out["status"] = "connexion requise"
        step(str(e))
    except RobotsDisallowed as e:
        out["status"] = "robots"
        step(str(e))
    except FetchError as e:
        out["status"] = "erreur"
        step(str(e))
    except Exception as e:  # pragma: no cover
        out["status"] = "erreur"
        step(f"{e.__class__.__name__} : {e}")
    return out
