"""Tests unitaires : langue, dates, véhicules, recherche multilingue, routes de l'application.
Lancement :  python -m pytest tests/"""
import os
import sys

import pytest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from afs.dates import parse_date  # noqa: E402
from afs.db import Database  # noqa: E402
from afs.extract import find_spans, find_vehicle  # noqa: E402
from afs.ingest import prepare_post, thread_vehicle  # noqa: E402
from afs.langdetect import detect  # noqa: E402
from afs.search import SearchEngine  # noqa: E402

# ----------------------------------------------------------------------------- données de test
DATA = [
    ("fr", "Peugeot 307 1.6 HDi ne démarre plus", [
        ("Bonjour, ma 307 HDi de 2006 ne démarre plus depuis hier. Le démarreur tourne mais rien. "
         "Code P0335 capteur PMH. Calculateur EDC16C34.", "Jeu 24 Sep, 2025 01:09"),
        ("Vérifie le capteur PMH et le faisceau, mesure 800 ohms. Fusible F12 aussi.", "25/09/2025 10:00")]),
    ("en", "VW Golf 4 1.9 TDI no start after rain", [
        ("My Golf IV 1.9 TDI won't start, cranks but no start. Immobilizer light flashing. VCDS shows 01176 key.",
         "08-15-2023, 10:12 AM"),
        ("Check the immo, read the 24C02 eeprom in the cluster with a CH341A.", "08-16-2023, 09:00 AM")]),
    ("en", "Starter motor replacement Clio 3", [
        ("Replaced the starter motor on my Renault Clio III 1.5 dCi K9K, now it cranks fine.", "2024-01-05T10:00:00")]),
    ("fr", "Problème airbag Mégane 2", [
        ("Voyant airbag allumé sur ma Mégane II, défaut DF025 calculateur airbag, crash data à effacer.",
         "12 mars 2024")]),
    ("ar", "مشكلة في كمبيوتر هيونداي اكسنت 2012", [
        ("السيارة لا تشتغل، المارش يدور ولكن المحرك لا يعمل. فحصت البطارية", "2024-02-01")]),
]


@pytest.fixture(scope="module")
def db(tmp_path_factory):
    d = Database(str(tmp_path_factory.mktemp("afs") / "t.db"))
    fr = d.add_site({"name": "Forum FR", "url": "https://forum-fr.test/", "lang": "fr"})
    en = d.add_site({"name": "Forum EN", "url": "https://forum-en.test/", "lang": "en"})
    for i, (lang, title, posts) in enumerate(DATA):
        site = fr if lang == "fr" else en
        tv = thread_vehicle(title, posts[0][0])
        tid = d.upsert_thread(site, f"t{i}", {
            "url": f"https://forum.test/t{i}", "title": title, "lang": lang,
            "vehicle_label": (tv or {}).get("label"), "vehicle_make": (tv or {}).get("make"),
            "vehicle_model": (tv or {}).get("model")})
        pp = [prepare_post(c, title, lang, author="u", date_raw=dr, position=k, tvehicle=tv)
              for k, (c, dr) in enumerate(posts)]
        d.insert_posts(tid, site, pp, title)
    d.refresh_vocab()
    d.refresh_site_counts()
    return d


@pytest.fixture(scope="module")
def se(db):
    return SearchEngine(db, None)


def titles(res):
    return [r["title"] for r in res["results"]]


# ----------------------------------------------------------------------------- langue / dates / véhicules
@pytest.mark.parametrize("text,lang", [
    ("Airbag Mégane II : voyant airbag allumé, calculateur airbag à réinitialiser.", "fr"),
    ("Fiat Punto 1.3 Multijet non parte, spia avaria motore accesa, centralina Marelli.", "it"),
    ("My VW Golf 4 won't start, cranks but no start. The immobilizer light is flashing.", "en"),
    ("Mein BMW springt nicht an, Fehlercode 2AAF, Batterie ist neu.", "de"),
    ("Mi Seat Ibiza no arranca, el motor de arranque gira pero no arranca.", "es"),
    ("Форд Фокус 2 не заводится, стартер крутит.", "ru"),
    ("السيارة لا تشتغل، المارش يدور ولكن المحرك لا يعمل.", "ar"),
    ("Aracım çalışmıyor, marş motoru dönüyor ama motor çalışmıyor.", "tr"),
])
def test_langdetect(text, lang):
    assert detect(text) == lang


@pytest.mark.parametrize("raw,expected", [
    ("Lun 31 Aoû, 2026 14:08", "2026-08-31 14:08"),
    ("Ven 12 Fév, 2021 18:02", "2021-02-12 18:02"),
    ("12 mars 2024", "2024-03-12 00:00"),
    ("08-15-2023, 10:12 AM", "2023-08-15 10:12"),
    ("2024-01-05T10:00:00", "2024-01-05 10:00"),
])
def test_dates(raw, expected):
    d = parse_date(raw, lang="fr")
    assert d is not None and d.strftime("%Y-%m-%d %H:%M") == expected


def test_vehicle_and_tags():
    v = find_vehicle("Ma Golf 4 1.9 TDI ne démarre plus")
    assert v and v["make"] == "Volkswagen" and v["model"].startswith("Golf")
    cats = {c for _, _, c in find_spans("Code P0335, calculateur EDC16C34, eeprom 24C02, 800 ohms")}
    assert {"dtc", "ecu", "chip", "measure"} <= cats


# ----------------------------------------------------------------------------- recherche
def test_case_and_accents_insensitive(se):
    a = titles(se.search("DEMARREUR", translate=False))
    b = titles(se.search("démarreur", translate=False))
    assert a == b and a


def test_multilingual_glossary(se):
    # « démarreur » retrouve aussi « starter motor » (anglais) et « المارش » (arabe)
    t = titles(se.search("démarreur", translate=False))
    assert "Starter motor replacement Clio 3" in t
    assert any("هيونداي" in x for x in t)
    # et dans l'autre sens
    t = titles(se.search("starter motor", translate=False))
    assert "Peugeot 307 1.6 HDi ne démarre plus" in t


def test_fuzzy_typo(se):
    r = se.search("demareur", translate=False)
    assert "Peugeot 307 1.6 HDi ne démarre plus" in titles(r)
    assert r["info"]["concepts"][0]["fuzzy"]


def test_phrase_exclusion_and_vehicle(se):
    assert titles(se.search('"capteur PMH"', translate=False)) == ["Peugeot 307 1.6 HDi ne démarre plus"]
    assert titles(se.search("airbag -mégane", translate=False)) == []
    r = se.search("golf 4 immo", translate=False)
    assert titles(r)[0] == "VW Golf 4 1.9 TDI no start after rain"
    assert r["results"][0]["vehicle"]["make"] == "Volkswagen"


def test_highlight_and_result_fields(se):
    r = se.search("P0335", translate=False)
    res = r["results"][0]
    assert res["site"]["name"] == "Forum FR" and res["url"].startswith("https://")
    assert res["date"].startswith("2025-09")
    html = res["posts"][0]["excerpt_html"]
    assert "hl-q" in html and "hl-dtc" in html and "<script" not in html


def test_html_is_escaped(db, se):
    site = db.add_site({"name": "XSS", "url": "https://xss.test/"})
    tid = db.upsert_thread(site, "x", {"url": "https://xss.test/x", "title": "<img src=x onerror=alert(1)> injecteur"})
    db.insert_posts(tid, site, [prepare_post("<script>alert(1)</script> injecteur HS", "t", "fr", position=0)], "t")
    r = se.search("injecteur", translate=False)
    res = next(x for x in r["results"] if x["site"]["name"] == "XSS")
    # les champs *_html sont insérés tels quels dans la page : ils doivent être échappés
    html = res["title_html"] + res["posts"][0]["excerpt_html"]
    assert "<script>" not in html and "<img" not in html and "&lt;script&gt;" in html


# ----------------------------------------------------------------------------- application web
def test_app_routes(db):
    from app import create_app
    app = create_app(db.path, seed=False)
    c = app.test_client()
    h = {"X-AFS": "1"}
    assert c.get("/").status_code == 200
    assert c.get("/api/stats").get_json()["posts"] >= 7
    # modification sans en-tête X-AFS : refusée (protection CSRF)
    assert c.post("/api/sites", json={"url": "https://a.test/"}).status_code == 403
    # autre nom d'hôte : refusé (protection DNS rebinding)
    assert c.get("/api/stats", headers={"Host": "evil.example"}).status_code == 403
    s = c.post("/api/sites", json={"url": "a.test/forum", "access": "compte", "username": "moi",
                                   "password": "secret", "cookies": "a=1; b=2"}, headers=h).get_json()
    assert s["url"] == "https://a.test/forum" and s["has_password"] and s["cookies_count"] == 2
    assert "password" not in s and "cookies" not in s
    c.put(f"/api/sites/{s['id']}", json={"password": ""}, headers=h)
    assert db.get_site(s["id"])["password"] == "secret"          # vide = inchangé
    assert c.put(f"/api/sites/{s['id']}", json={"include_rx": "("}, headers=h).status_code == 400
    assert c.post("/api/sites", json={"url": "https://a.test/forum"}, headers=h).status_code == 400  # doublon
    r = c.get("/api/search?q=d%C3%A9marreur&translate=0").get_json()
    assert r["total_threads"] >= 2
    pid = r["results"][0]["posts"][0]["id"]
    assert c.get(f"/api/post/{pid}?q=d%C3%A9marreur&translate=0").status_code == 200
    assert c.get("/api/post/99999999").status_code == 404
    c.put("/api/settings", json={"deepl_key": "k:fx"}, headers=h)
    assert c.get("/api/settings").get_json()["deepl_key"] == "•••"
    assert c.delete(f"/api/sites/{s['id']}", headers=h).get_json()["ok"]
