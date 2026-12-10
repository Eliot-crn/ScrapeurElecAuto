"""Génère des cas de comparaison Python -> Rust à partir de bases de démonstration.
Usage : python -I make_fixture.py base1.db [base2.db ...] fixture.json"""
import json, sqlite3, sys
sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parents[2] / "python"))
from datetime import datetime
from afs.textnorm import fold, index_text, words
from afs.langdetect import detect
from afs.extract import find_vehicle, find_tags, find_spans, vehicle_spans
from afs.glossary import lookup_word, find_phrases
from afs.dates import parse_date
from afs.stem import stem

texts = []
for dbp in sys.argv[1:-1]:
    c = sqlite3.connect(dbp)
    for title, content in c.execute("SELECT t.title, p.content FROM posts p JOIN threads t ON t.id=p.thread_id"):
        texts.append((title or "", content or ""))
seen = set(); uniq = []
for t in texts:
    if t not in seen:
        seen.add(t); uniq.append(t)
texts = uniq
cases = []
for title, content in texts:
    v = find_vehicle(content, context=title)
    spans = [(content[s:e], c) for s, e, c in find_spans(content)]
    vs = [content[s:e] for s, e, _ in vehicle_spans(content, v)] if v else []
    cases.append({"title": title, "content": content, "fold": fold(content), "index": index_text(content),
                  "lang": detect(content), "lang_fr": detect(content, "fr"), "vehicle": v,
                  "tvehicle": find_vehicle(title + "\n" + content[:3000], context=""),
                  "tags": find_tags(content), "spans": spans, "vspans": vs})
vocab = {}
for _, content in texts:
    for w in words(content):
        vocab[w] = vocab.get(w, 0) + 1
wl = sorted(vocab, key=lambda w: -vocab[w])[:4000]
lookups = [[w, list(lookup_word(w, "fr")), list(lookup_word(w, "en"))] for w in wl]
phrases = []
for title, _ in texts[:300]:
    q = fold(title)
    phrases.append([q, [q[a:b] for a, b, _ in find_phrases(q)], [ci for _, _, ci in find_phrases(q)]])
now = datetime(2026, 12, 9, 12, 0, 0)
date_inputs = """Lun 31 Aoû, 2026 14:08|Ven 12 Fév, 2021 18:02|12 mars 2024|08-15-2023, 10:12 AM|2024-01-05T10:00:00
|Mar 12 24|March 12, 2024, 10:15 PM|15 août|14:08|il y a 3 jours|2 hours ago|Aujourd'hui, 10:12|hier à 22h15|12/25/2023
|1700000000|2024-01-05T10:00:00Z|mar 12 mars 2024|Posted on 3rd January 2024 at 5pm|12 de marzo de 2024|vor 2 Tagen|منذ 3 ايام
|5 сентября 2023 в 14:20|25/09/2025 10:00|Jeu 24 Sep, 2025 01:09|2024-02-01|31/02/2024|bonjour|Today at 10:15 AM|Yesterday, 08:00 PM
|Sat Mar 02, 2024 9:15 pm|2 Mar 2024|Mar 2, 2024|02.03.2024|02.03.2024, 21:15|2.3.2024|Le 02/03/2024 à 21h15|Posté le 02/03/2024 à 21:15
|il y a une heure|il y a 2 semaines|hace 3 días|3 giorni fa|há 2 dias|2 дня назад|5 minutes ago|a week ago|1 month ago|2 years ago
|21 Juin 2019|juin 21, 2019|1er janvier 2020|Dimanche 1er janvier 2020, 10:00|Sunday, January 1st, 2020|Jan 1st 2020, 10:00 am
|1 Ocak 2020|1 stycznia 2020|1. Januar 2020|1 gennaio 2020|1 de janeiro de 2020|1 januari 2020|1 января 2020|١ يناير ٢٠٢٠|1 يناير 2020
|2020-01-01 10:00|20/12/2019 - 10:00|December 20, 2019 at 10:00 PM|Dec 20th, 2019|12-20-2019|20-12-2019|2019/12/20|10:00 20/12/2019
|Thu Jan 09, 2025 6:44 am|09 Jan 2025, 06:44|9 janv. 2025|9 janv. 2025 à 06:44|janv. 9, 2025|Jeudi 9 Janvier 2025 - 06:44""".replace("\n", "").split("|")
dates = []
for d in date_inputs:
    for lang in ("fr", "en"):
        try:
            r = parse_date(d, lang=lang, now=now)
        except Exception as e:
            r = "EXC"
        dates.append([d, lang, r.strftime("%Y-%m-%d %H:%M") if hasattr(r, "strftime") else r])
stems = [[w, l, stem(w, l)] for w in wl[:1500] for l in ("fr", "en", "es", "de", "ru", "ar")]
json.dump({"cases": cases, "lookups": lookups, "phrases": phrases, "dates": dates, "stems": stems},
          open(sys.argv[-1], "w", encoding="utf-8"), ensure_ascii=False)
print(len(cases), "cases", len(lookups), "lookups", len(dates), "dates")
