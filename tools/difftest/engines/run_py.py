"""Analyse le corpus avec la version Python. Usage : python -I run_py.py <manifest> <out.json>"""
import json
import sys
import time

sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parents[3] / "python"))
from afs.scraper.engines import analyze, detect_engine, single_page_text, P  # noqa: E402

ENGINES = [None] + list(P.keys())


def iso(d):
    return d.isoformat() if d else None


def dump(pd):
    return {
        "engine": pd.engine, "title": pd.title, "breadcrumb": pd.breadcrumb,
        "forums": [list(f) for f in pd.forums],
        "threads": [{"url": t.url, "title": t.title, "replies": t.replies, "last_raw": t.last_raw,
                     "last_date": iso(t.last_date), "sticky": t.sticky} for t in pd.threads],
        "posts": [{"content": p.content, "author": p.author, "date_raw": p.date_raw, "date": iso(p.date),
                   "ext_id": p.ext_id, "url": p.url} for p in pd.posts],
        "next_url": pd.next_url, "has_login_form": pd.has_login_form,
    }


cases = json.load(open(sys.argv[1]))
out = {}
t0 = time.time()
for c in cases:
    html = open(c["file"], encoding="utf-8").read()
    res = {"detect": detect_engine(html, c["url"]), "single": single_page_text(html), "runs": {}}
    for eng in ENGINES:
        if eng is not None and not c["id"].startswith("real_") and eng not in ("phpbb", "xenforo", "generic"):
            # faux forums : moteur détecté + quelques moteurs forcés suffisent
            continue
        res["runs"][str(eng)] = dump(analyze(html, c["url"], engine=eng))
    out[c["id"]] = res
json.dump({"elapsed": time.time() - t0, "cases": out}, open(sys.argv[2], "w"), ensure_ascii=False, indent=0)
print("ok", round(time.time() - t0, 1), "s")
