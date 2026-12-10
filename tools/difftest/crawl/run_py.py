"""Collecte des faux forums avec la version Python. Usage : python -I run_py.py <base_url> <db_path>"""
import json
import os
import sys

os.environ["AFS_MIN_DELAY"] = "0"
sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parents[3] / "python"))
from afs.db import Database  # noqa: E402
from afs.scraper.crawler import SiteCrawler  # noqa: E402
from afs.scraper.fetcher import FetchError  # noqa: E402

base, path = sys.argv[1], sys.argv[2]
SETTINGS = {"delay": 0, "max_pages": 120, "max_thread_pages": 8, "timeout": 10, "respect_robots": True,
            "user_agent": "AutoForumSearch-test"}
SITES = [("phpbb", "/phpbb/"), ("xenforo", "/xf/"), ("vbulletin", "/vb4/forum.php"), ("mybb", "/mybb/index.php"),
         ("smf", "/smf/index.php"), ("discourse", "/discourse/"), ("cf", "/cf/"), ("private", "/private/")]
db = Database(path)
ids = [db.add_site({"name": n, "url": base + p, "lang": "auto"}) for n, p in SITES]
out = []
for rnd in (1, 2):
    for sid in ids:
        site = db.get_site(sid)
        try:
            res = SiteCrawler(db, site, dict(SETTINGS, max_pages=40 if rnd == 1 else 120)).run()
            out.append({k: res[k] for k in ("status", "detail", "engine", "pages", "new_posts", "threads",
                                            "title_only", "errors", "skipped")})
        except FetchError as e:
            out.append({"error": type(e).__name__, "msg": str(e)})
        print(rnd, site["name"], out[-1])
json.dump(out, open(path + ".json", "w"), ensure_ascii=False, indent=1)
