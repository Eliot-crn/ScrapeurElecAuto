"""Exécute les cas avec le moteur Python : run_py.py base.db cas.json sortie.json"""
import json, sys, time
sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parents[3] / "python"))
from afs.db import Database
from afs.search import SearchEngine
db = Database(sys.argv[1])
se = SearchEngine(db, None)
cases = json.load(open(sys.argv[2]))
out = []
for c in cases:
    t0 = time.time()
    r = se.search(c["q"], page=c["page"], per_page=c["per_page"], filters=c["filters"], sort=c["sort"],
                  translate=False, fuzzy=c["fuzzy"], languages=c["languages"])
    print("%6d ms  %r" % ((time.time() - t0) * 1000, c["q"]))
    d = se.post_detail(c["detail"], c["q"], []) if c.get("detail") else None
    hl = se.highlight_many(c["highlight"], c["q"], "fr") if c.get("highlight") else None
    out.append({"search": r, "detail": d, "highlight": hl})
json.dump(out, open(sys.argv[3], "w"), ensure_ascii=False, indent=1, default=str)
