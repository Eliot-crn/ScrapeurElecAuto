"""Test de bout en bout : faux forums locaux -> crawl -> base -> recherche.
Lancement :  python -m pytest tests/   (ou  python tests/test_crawl.py)"""
import logging
import os
import sys
import tempfile
import threading

os.environ["AFS_MIN_DELAY"] = "0"
os.environ["NO_PROXY"] = os.environ["no_proxy"] = "127.0.0.1,localhost"
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from werkzeug.serving import make_server  # noqa: E402

from afs.db import Database  # noqa: E402
from afs.scraper.crawler import SiteCrawler  # noqa: E402
from afs.scraper.fetcher import ProtectedError, RobotsDisallowed  # noqa: E402
from afs.search import SearchEngine  # noqa: E402
from tests.fake_forums import app  # noqa: E402

SETTINGS = {"delay": 0, "max_pages": 120, "max_thread_pages": 8, "timeout": 10, "respect_robots": True,
            "user_agent": "AutoForumSearch-test"}


def _server():
    logging.getLogger("werkzeug").setLevel(logging.ERROR)
    srv = make_server("127.0.0.1", 0, app, threaded=True)
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    return srv, f"http://127.0.0.1:{srv.server_port}"


def run_all():
    srv, base = _server()
    tmp = tempfile.mkdtemp()
    db = Database(os.path.join(tmp, "t.db"))
    sites = {
        "phpbb": base + "/phpbb/", "xenforo": base + "/xf/", "vbulletin": base + "/vb4/forum.php",
        "mybb": base + "/mybb/index.php", "smf": base + "/smf/index.php", "discourse": base + "/discourse/",
    }
    results = {}
    for name, url in sites.items():
        sid = db.add_site({"name": name, "url": url, "lang": "auto"})
        res = SiteCrawler(db, db.get_site(sid), SETTINGS).run()
        results[name] = res
        print(f"{name:10} {res['status']:6} moteur={res['engine']:10} pages={res['pages']:3} "
              f"messages={res['new_posts']:3} sujets={res['threads']:3} titre_seul={res['title_only']} "
              f"erreurs={res['errors']}")
    # protégé
    sid = db.add_site({"name": "cf", "url": base + "/cf/"})
    try:
        SiteCrawler(db, db.get_site(sid), SETTINGS).run()
        results["cf"] = "non détecté"
    except ProtectedError:
        results["cf"] = "protégé"
    # robots.txt
    sid = db.add_site({"name": "private", "url": base + "/private/"})
    try:
        SiteCrawler(db, db.get_site(sid), SETTINGS).run()
        results["private"] = "autorisé"
    except RobotsDisallowed:
        results["private"] = "robots"
    print("cf:", results["cf"], "| private:", results["private"])
    # seconde MAJ : rien de nouveau ne doit être relu
    sid_php = db.query_one("SELECT id FROM sites WHERE name='phpbb'")["id"]
    res2 = SiteCrawler(db, db.get_site(sid_php), SETTINGS).run()
    print("phpbb 2e MAJ:", res2["pages"], "pages,", res2["new_posts"], "nouveaux messages,", res2["skipped"], "ignorés")
    results["phpbb_second"] = res2
    db.refresh_vocab()
    db.refresh_site_counts()
    se = SearchEngine(db, None)
    searches = {}
    for q in ["démarreur", "ne démarre pas", "P0335", "voyant moteur", "golf 4 immo", "clé perdue", "مارش",
              "springt nicht an", "vane EGR"]:
        r = se.search(q, translate=False)
        searches[q] = r
        print(f"  {q!r:22} -> {r['total_threads']:3} sujets ; 1er : "
              f"{(r['results'][0]['title'][:50] + ' | ' + r['results'][0]['site']['name']) if r['results'] else '-'}")
    srv.shutdown()
    return db, results, searches


def test_end_to_end():
    db, results, searches = run_all()
    for name in ("phpbb", "xenforo", "vbulletin", "mybb", "smf", "discourse"):
        assert results[name]["new_posts"] > 0, name
    assert results["phpbb"]["title_only"] >= 1        # sujet réservé aux membres -> titre seul
    assert results["cf"] == "protégé"
    assert results["private"] == "robots"
    assert results["phpbb_second"]["new_posts"] == 0
    assert searches["P0335"]["total_threads"] > 0
    assert searches["ne démarre pas"]["total_threads"] > 0
    # les citations ne doivent pas être indexées
    assert db.query_one("SELECT COUNT(*) n FROM posts WHERE content LIKE '%texte cité à ignorer%'")["n"] == 0


if __name__ == "__main__":
    run_all()
