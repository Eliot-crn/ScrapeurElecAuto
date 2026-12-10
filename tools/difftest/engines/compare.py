"""Compare py_out.json et rs_out.json. Usage : python -I compare.py py.json rs.json [max_examples]"""
import json
import sys
from collections import Counter
from datetime import datetime

py = json.load(open(sys.argv[1]))["cases"]
rs = json.load(open(sys.argv[2]))["cases"]
maxex = int(sys.argv[3]) if len(sys.argv) > 3 else 6
stats, examples = Counter(), {}


def dt_eq(a, b):
    if a is None or b is None:
        return a == b
    da, db = datetime.fromisoformat(a), datetime.fromisoformat(b)
    return abs((da - db).total_seconds()) <= 120


def note(key, msg):
    stats[key] += 1
    examples.setdefault(key, [])
    if len(examples[key]) < maxex:
        examples[key].append(msg)


def short(v, n=300):
    s = json.dumps(v, ensure_ascii=False)
    return s if len(s) <= n else s[:n] + "…"


total = 0
for cid, p in py.items():
    r = rs.get(cid)
    if r is None:
        note("missing", cid)
        continue
    if p["detect"] != r["detect"]:
        note("detect", f"{cid}: {p['detect']} != {r['detect']}")
    if p["single"] != r["single"]:
        note("single", f"{cid}: py={short(p['single'])}\n      rs={short(r['single'])}")
    for eng, pr in p["runs"].items():
        rr = r["runs"].get(eng)
        total += 1
        tag = f"{cid}[{eng}]"
        if rr is None:
            note("run-missing", tag)
            continue
        for k in ("engine", "title", "breadcrumb", "forums", "next_url", "has_login_form"):
            if pr[k] != rr[k]:
                note(k, f"{tag}: py={short(pr[k])}\n      rs={short(rr[k])}")
        for k, keys in (("threads", ("url", "title", "replies", "last_raw", "sticky")),
                        ("posts", ("content", "author", "date_raw", "ext_id", "url"))):
            a, b = pr[k], rr[k]
            if len(a) != len(b):
                note(k + ".count", f"{tag}: py={len(a)} rs={len(b)}")
            for i, (x, y) in enumerate(zip(a, b)):
                for kk in keys:
                    if x[kk] != y[kk]:
                        note(f"{k}.{kk}", f"{tag}#{i}: py={short(x[kk])}\n      rs={short(y[kk])}")
                dk = "last_date" if k == "threads" else "date"
                if not dt_eq(x[dk], y[dk]):
                    note(f"{k}.{dk}", f"{tag}#{i}: py={x[dk]} rs={y[dk]} raw={short(x.get('last_raw') or x.get('date_raw'))}")
print("runs compared:", total)
for k, n in stats.most_common():
    print(f"\n== {k}: {n}")
    for e in examples[k]:
        print("   ", e)
if not stats:
    print("IDENTICAL")
