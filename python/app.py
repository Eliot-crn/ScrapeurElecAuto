"""AutoForum Search — application web locale.

Lancement :  python app.py            (ouvre http://127.0.0.1:5000 dans le navigateur)
Options   :  python app.py --port 5050 --no-browser
"""
import argparse
import json
import logging
import os
import sys
import threading
import webbrowser

from flask import Flask, Response, abort, jsonify, render_template, request

BASE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, BASE)

from afs import APP_NAME, __version__  # noqa: E402
from afs.config import ACCESS_TYPES, DEFAULT_SETTINGS, ENGINES, LANGUAGES  # noqa: E402
from afs.db import Database  # noqa: E402
from afs.extract import CATEGORY_LABELS  # noqa: E402
from afs.scraper.fetcher import parse_cookies  # noqa: E402
from afs.scraper.runner import STATUS_LABELS, UpdateManager, test_site  # noqa: E402
from afs.search import SearchEngine  # noqa: E402
from afs.translate import Translator  # noqa: E402

LOCAL_HOSTS = {"127.0.0.1", "localhost", "::1", "[::1]"}


def _site_public(s):
    """Fiche site renvoyée à l'interface : jamais le mot de passe ni la valeur des cookies."""
    s = dict(s)
    s["has_password"] = bool(s.pop("password", ""))
    cookies = s.pop("cookies", "") or ""
    s["has_cookies"] = bool(cookies.strip())
    try:
        s["cookies_count"] = len(parse_cookies(cookies, ""))
    except Exception:
        s["cookies_count"] = 0
    s["status_label"] = STATUS_LABELS.get(s.get("status") or "jamais", s.get("status"))
    s["access_label"] = ACCESS_TYPES.get(s.get("access"), s.get("access"))
    return s


def create_app(db_path=None, seed=True):
    app = Flask(__name__, template_folder=os.path.join(BASE, "templates"),
                static_folder=os.path.join(BASE, "static"))
    app.config["JSON_AS_ASCII"] = False
    app.json.ensure_ascii = False
    db = Database(db_path)
    if seed and not db.list_sites():
        try:
            db.import_seed()
        except FileNotFoundError:
            pass
    translator = Translator(db, db.get_settings, user_agent=db.get_settings().get("user_agent"))
    engine = SearchEngine(db, translator)
    updates = UpdateManager(db)
    app.config.update(DB=db, ENGINE=engine, UPDATES=updates, TRANSLATOR=translator)

    @app.before_request
    def _guard():
        # Application locale : refuse les autres noms d'hôte (protection « DNS rebinding ») et exige un
        # en-tête personnalisé pour toute modification (protection CSRF depuis un autre site web).
        host = (request.host or "").rsplit(":", 1)[0] if not request.host.startswith("[") else "[::1]"
        if host not in LOCAL_HOSTS and not app.config.get("ALLOW_REMOTE"):
            abort(403)
        if request.method in ("POST", "PUT", "DELETE") and request.headers.get("X-AFS") != "1":
            abort(403)

    @app.after_request
    def _headers(resp):
        resp.headers["X-Content-Type-Options"] = "nosniff"
        resp.headers["Referrer-Policy"] = "no-referrer"
        resp.headers["X-Frame-Options"] = "DENY"
        return resp

    def body():
        return request.get_json(silent=True) or {}

    # ------------------------------------------------------------------ pages
    @app.route("/")
    def index():
        return render_template("index.html", app_name=APP_NAME, version=__version__)

    @app.route("/api/meta")
    def meta():
        return jsonify({"version": __version__, "app": APP_NAME, "access_types": ACCESS_TYPES,
                        "languages": LANGUAGES, "engines": ENGINES, "categories": CATEGORY_LABELS,
                        "status_labels": STATUS_LABELS, "default_settings": DEFAULT_SETTINGS})

    @app.route("/api/stats")
    def stats():
        st = db.stats()
        st["update_running"] = updates.running()
        return jsonify(st)

    filters_cache = {}

    @app.route("/api/filters")
    def filters_list():
        """Valeurs proposées dans les filtres : sites ayant du contenu, langues, marques."""
        st = db.stats()
        key = (st["posts"], st["last_update"])
        if filters_cache.get("key") != key:
            makes = db.query(
                "SELECT make, SUM(n) n FROM ("
                " SELECT vehicle_make make, COUNT(*) n FROM threads WHERE vehicle_make IS NOT NULL GROUP BY 1"
                " UNION ALL SELECT vehicle_make, COUNT(*) FROM posts WHERE vehicle_make IS NOT NULL GROUP BY 1)"
                " WHERE make<>'' GROUP BY make ORDER BY n DESC")
            sites_ = db.query("SELECT id, name, posts_count FROM sites WHERE posts_count>0 "
                              "ORDER BY name COLLATE NOCASE")
            filters_cache.update(key=key, data={
                "makes": [{"id": r["make"], "n": r["n"]} for r in makes],
                "sites": [{"id": r["id"], "name": r["name"], "n": r["posts_count"]} for r in sites_],
                "langs": [{"id": r["lang"], "n": r["n"]} for r in st["languages"]],
            })
        return jsonify(filters_cache["data"])

    # ------------------------------------------------------------------ recherche
    def _languages(settings):
        ql = settings.get("query_languages") or "auto"
        n = max(1, int(settings.get("max_query_languages", 6)))
        if ql == "auto":
            langs = db.content_languages(n + 1)
        else:
            langs = [x.strip() for x in str(ql).split(",") if x.strip()]
        return [l for l in langs if l in LANGUAGES and l != "auto"][:n + 1]

    @app.route("/api/search")
    def search():
        a = request.args
        settings = db.get_settings()
        filters = {k: a.get(k) for k in ("site", "lang", "make", "date_from", "date_to") if a.get(k)}
        try:
            page = max(1, int(a.get("page", 1)))
        except ValueError:
            page = 1
        res = engine.search(a.get("q", ""), page=page, per_page=int(settings.get("results_per_page", 25)),
                            filters=filters, sort=a.get("sort", "pertinence"),
                            translate=a.get("translate", "1") != "0", fuzzy=a.get("fuzzy", "1") != "0",
                            languages=_languages(settings))
        res["auto_translate"] = bool(settings.get("auto_translate_results", True))
        return jsonify(res)

    @app.route("/api/post/<int:post_id>")
    def post(post_id):
        langs = _languages(db.get_settings()) if request.args.get("translate", "1") != "0" else []
        p = engine.post_detail(post_id, request.args.get("q", ""), languages=langs)
        if p is None:
            abort(404)
        return jsonify(p)

    @app.route("/api/translate", methods=["POST"])
    def translate():
        b = body()
        items = b.get("items") or []
        q = b.get("q", "")
        tgt = b.get("target", "fr")
        out = {}
        by_lang = {}
        for it in items[:60]:
            text = (it.get("text") or "")[:5000]
            if not text.strip():
                continue
            by_lang.setdefault(it.get("lang") or "auto", []).append((str(it.get("key")), text))
        provider = None
        done = []
        for lang, lst in by_lang.items():
            res, prov = translator.translate_many([t for _, t in lst], tgt, src=lang if lang != "auto" else "auto")
            provider = provider or (prov if any(res) else None)
            for (key, orig), tr in zip(lst, res):
                if tr and tr.strip() and tr.strip() != orig.strip():
                    done.append((key, tr))
        for (key, tr), html_ in zip(done, engine.highlight_many([t for _, t in done], q)):
            out[key] = {"text": tr, "html": html_}
        return jsonify({"translations": out, "provider": provider,
                        "error": "" if out or not items else (translator.last_error or
                                                              "Traduction indisponible (aucun service joignable).")})

    # ------------------------------------------------------------------ sites
    @app.route("/api/sites")
    def sites():
        return jsonify([_site_public(s) for s in db.list_sites()])

    @app.route("/api/sites/<int:sid>")
    def site_get(sid):
        s = db.get_site(sid)
        if not s:
            abort(404)
        return jsonify(_site_public(s))

    @app.route("/api/sites", methods=["POST"])
    def site_add():
        try:
            sid = db.add_site(body())
        except ValueError as e:
            return jsonify({"error": str(e)}), 400
        return jsonify(_site_public(db.get_site(sid)))

    @app.route("/api/sites/<int:sid>", methods=["PUT"])
    def site_update(sid):
        if not db.get_site(sid):
            abort(404)
        try:
            db.update_site(sid, body())
        except ValueError as e:
            return jsonify({"error": str(e)}), 400
        return jsonify(_site_public(db.get_site(sid)))

    @app.route("/api/sites/<int:sid>", methods=["DELETE"])
    def site_delete(sid):
        if updates.running():
            return jsonify({"error": "Impossible pendant une mise à jour."}), 409
        db.delete_site(sid)
        return jsonify({"ok": True})

    @app.route("/api/sites/<int:sid>/clear", methods=["POST"])
    def site_clear(sid):
        if updates.running():
            return jsonify({"error": "Impossible pendant une mise à jour."}), 409
        db.clear_site_data(sid)
        return jsonify({"ok": True})

    @app.route("/api/sites/<int:sid>/test", methods=["POST"])
    def site_test(sid):
        s = db.get_site(sid)
        if not s:
            abort(404)
        return jsonify(test_site(db, s, db.get_settings()))

    @app.route("/api/sites/bulk", methods=["POST"])
    def site_bulk():
        b = body()
        ids = [int(i) for i in b.get("ids", [])]
        if "enabled" in b:
            for i in ids:
                db.update_site(i, {"enabled": 1 if b["enabled"] else 0})
        return jsonify({"ok": True, "count": len(ids)})

    @app.route("/api/sites/import-seed", methods=["POST"])
    def site_import():
        n = db.import_seed()
        return jsonify({"added": n})

    @app.route("/api/sites/export")
    def site_export():
        data = [{k: s.get(k) for k in ("name", "url", "lang", "category", "engine", "access", "access_notes",
                                       "include_rx", "exclude_rx", "start_urls", "max_pages", "delay",
                                       "respect_robots", "enabled")} for s in db.list_sites()]
        return Response(json.dumps({"sites": data}, ensure_ascii=False, indent=1), mimetype="application/json",
                        headers={"Content-Disposition": "attachment; filename=autoforum-sites.json"})

    @app.route("/api/sites/import", methods=["POST"])
    def site_import_file():
        b = body()
        added, errors = 0, []
        for s in (b.get("sites") or []):
            try:
                db.add_site(s)
                added += 1
            except ValueError as e:
                errors.append(f"{s.get('url')}: {e}")
        return jsonify({"added": added, "errors": errors[:20]})

    # ------------------------------------------------------------------ MAJ
    @app.route("/api/update", methods=["POST"])
    def update_start():
        ok, msg = updates.start(body().get("site_ids"))
        return jsonify({"ok": ok, "message": msg}), (200 if ok else 409)

    @app.route("/api/update/stop", methods=["POST"])
    def update_stop():
        updates.stop()
        return jsonify({"ok": True})

    @app.route("/api/update/status")
    def update_status():
        return jsonify(updates.status())

    # ------------------------------------------------------------------ réglages
    @app.route("/api/settings")
    def settings_get():
        s = db.get_settings()
        s["deepl_key"] = "•••" if s.get("deepl_key") else ""
        s["libretranslate_key"] = "•••" if s.get("libretranslate_key") else ""
        return jsonify(s)

    @app.route("/api/settings", methods=["PUT"])
    def settings_put():
        b = body()
        for k in ("deepl_key", "libretranslate_key"):
            if b.get(k) == "•••":
                b.pop(k)
        db.set_settings(b)
        return settings_get()

    return app


def _free_port(host, port, tries=20):
    import socket
    for p in range(port, port + tries):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
            try:
                sock.bind((host if host not in ("localhost",) else "127.0.0.1", p))
                return p
            except OSError:
                continue
    return port


def main():
    ap = argparse.ArgumentParser(description=APP_NAME)
    ap.add_argument("--port", type=int, default=int(os.environ.get("AFS_PORT", 5000)))
    ap.add_argument("--host", default="127.0.0.1",
                    help="Adresse d'écoute (127.0.0.1 = accessible uniquement depuis cet ordinateur)")
    ap.add_argument("--no-browser", action="store_true", help="Ne pas ouvrir le navigateur")
    ap.add_argument("--db", default=None, help="Chemin de la base SQLite")
    args = ap.parse_args()
    app = create_app(args.db)
    if args.host not in ("127.0.0.1", "localhost"):
        app.config["ALLOW_REMOTE"] = True
        print("ATTENTION : l'application est accessible depuis le réseau, sans mot de passe.")
    port = _free_port(args.host, args.port)
    if port != args.port:
        print(f"Le port {args.port} est occupé : utilisation du port {port}.")
    args.port = port
    url = f"http://127.0.0.1:{args.port}/"
    print(f"{APP_NAME} {__version__} — ouvrez {url} (Ctrl+C pour arrêter)")
    if not args.no_browser:
        threading.Timer(1.2, lambda: webbrowser.open(url)).start()
    # serveur local : console silencieuse (pas de journal de chaque requête)
    from werkzeug.serving import make_server
    logging.getLogger("werkzeug").setLevel(logging.WARNING)
    srv = make_server(args.host, args.port, app, threaded=True)
    try:
        srv.serve_forever()   # Ctrl+C : werkzeug interrompt la boucle et ferme le serveur
    except KeyboardInterrupt:
        pass
    print("Application arrêtée.")


if __name__ == "__main__":
    main()
