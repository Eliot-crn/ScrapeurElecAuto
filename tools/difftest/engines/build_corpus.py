"""Construit un corpus de pages (vraies pages téléchargées + faux forums) pour comparer Python et Rust.
Usage : python -I build_corpus.py <dl_dir> <dl2_dir> <out_dir>"""
import json
import os
import re
import sys
from urllib.parse import urljoin, urlsplit

sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parents[3] / "python"))
from tests.fake_forums import app  # noqa: E402

dl, dl2, out = sys.argv[1], sys.argv[2], sys.argv[3]
cases = []

DEFAULT_URLS = {
    "dk": "https://www.digital-kaos.co.uk/forums/",
    "dk_forum": "https://www.digital-kaos.co.uk/forums/forumdisplay.php?f=1",
    "dk_thread": "https://www.digital-kaos.co.uk/forums/showthread.php?t=1",
    "fpeugeot": "https://www.forum-peugeot.com/",
    "mhh": "https://mhhauto.com/",
    "pr_forum": "https://www.planete-renault.com/forum/",
    "pr_thread": "https://www.planete-renault.com/forum/scenic-ii-surpression-turbo-t58603.html",
    "prenault": "https://www.planete-renault.com/",
    "tlemcen": "https://www.tlemcen-electronic.com/forum/",
    "espace": "https://www.espace-renault.com/forum/",
}


def decode(raw, hdr):
    cs = None
    if hdr and os.path.exists(hdr):
        m = re.search(r"charset=([\w-]+)", open(hdr, encoding="latin-1").read(), re.I)
        cs = m.group(1) if m else None
    for enc in ([cs] if cs else []) + ["utf-8", "cp1252"]:
        try:
            return raw.decode(enc)
        except (UnicodeDecodeError, LookupError):
            continue
    return raw.decode("utf-8", "replace")


def canonical(html):
    m = re.search(r'<link[^>]+rel=["\']canonical["\'][^>]+href=["\']([^"\']+)', html, re.I) or \
        re.search(r'<meta[^>]+property=["\']og:url["\'][^>]+content=["\']([^"\']+)', html, re.I)
    return m.group(1) if m and m.group(1).startswith("http") else None


for d in (dl, dl2):
    for fn in sorted(os.listdir(d)):
        if not fn.endswith(".html") or fn == "cartalk.html":
            continue
        name = fn[:-5]
        raw = open(os.path.join(d, fn), "rb").read()
        html = decode(raw, os.path.join(d, name + ".hdr"))
        url = canonical(html) or DEFAULT_URLS.get(name, "https://example.org/forum/")
        path = os.path.join(out, f"real_{name}.html")
        open(path, "w", encoding="utf-8").write(html)
        cases.append({"id": f"real_{name}", "file": path, "url": url})

# faux forums : exploration en largeur avec le client de test Flask
client = app.test_client()
base = "http://127.0.0.1:5055"
starts = ["/phpbb/", "/xf/", "/vb4/forum.php", "/mybb/index.php", "/smf/index.php", "/discourse/", "/private/"]
seen, queue, n = set(), list(starts), 0
while queue and n < 90:
    path = queue.pop(0)
    if path in seen:
        continue
    seen.add(path)
    r = client.get(path)
    if r.status_code != 200 or "html" not in (r.content_type or ""):
        continue
    html = r.get_data(as_text=True)
    n += 1
    fid = "fake_" + re.sub(r"[^\w]+", "_", path).strip("_")
    fpath = os.path.join(out, fid + ".html")
    open(fpath, "w", encoding="utf-8").write(html)
    cases.append({"id": fid, "file": fpath, "url": base + path})
    for href in re.findall(r'href=["\']([^"\']+)', html):
        u = urljoin(base + path, href.replace("&amp;", "&"))
        sp = urlsplit(u)
        if sp.netloc != "127.0.0.1:5055" or "logout" in u or "login" in u:
            continue
        p = sp.path + ("?" + sp.query if sp.query else "")
        if p not in seen:
            queue.append(p)

json.dump(cases, open(os.path.join(out, "manifest.json"), "w"), indent=1)
print(len(cases), "pages")
