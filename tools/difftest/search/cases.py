"""Cas de recherche comparés Python / Rust."""
import json, sys
Q = ["DEMARREUR", "démarreur", "starter motor", "demareur", '"capteur PMH"', "airbag -mégane", "golf 4 immo",
     "P0335", "injecteur", "renault scenic", "Mégane III moteur", "edc17c42", "egr off", "heater core", "dpf egr",
     "crash clear", "boite de vitesse", "voyant moteur allumé", "ne démarre pas", "clio 3 1.5 dci", "مشكلة كمبيوتر",
     "стартер", "Ford Focus 2", "safety nuts", "sonde lambda", "marche arrière", "bmw g31 scr", "vitz", "1.6 hdi",
     "P15AD87", "", "check engine light", "Scénic III support moteur", "kangoo chauffage", "laguna 3 sonde",
     "front brakes", "mechanic life", "immobilizer", "calculateur airbag", "golf IV", "megane 2", "punto",
     "arranque", "zündung", "the", "le la les", "nuts -safety", "\"heater core\" replacing", "ecu", "airbag",
     "renault", "dacia sandero crash", "toyota 89661", "cyber tire", "plaquettes de frein", "moteur cale"]
cases = []
for q in Q:
    cases.append({"q": q, "page": 1, "per_page": 25, "sort": "pertinence", "fuzzy": True, "filters": {},
                  "languages": ["fr", "en", "ar"]})
for q in ["renault", "moteur", "", "the"]:
    for sort in ("recent", "ancien"):
        cases.append({"q": q, "page": 1, "per_page": 10, "sort": sort, "fuzzy": True, "filters": {},
                      "languages": ["fr", "en"]})
    cases.append({"q": q, "page": 2, "per_page": 5, "sort": "pertinence", "fuzzy": False, "filters": {},
                  "languages": []})
for f in ({"lang": "fr"}, {"lang": "en"}, {"site": "1,2,3"}, {"make": "Renault"}, {"date_from": "2024-01-01"},
          {"date_to": "2023-12-31"}, {"date_from": "2020-01-01", "date_to": "2025-06-30T12:00:00"}):
    for q in ("renault", "moteur", ""):
        cases.append({"q": q, "page": 1, "per_page": 25, "sort": "pertinence", "fuzzy": True, "filters": f,
                      "languages": ["fr", "en"]})
json.dump(cases, open(sys.argv[1], "w"), ensure_ascii=False, indent=1)
for pid, q in ((1, "renault"), (5, "moteur"), (50, "safety nuts"), (100, "démarreur"), (150, ""), (7, "golf 4")):
    cases.append({"q": q, "page": 1, "per_page": 25, "sort": "pertinence", "fuzzy": True, "filters": {},
                  "languages": ["fr", "en"], "detail": pid,
                  "highlight": ["Le démarreur de ma Renault Clio 3 1.5 dCi tourne, code P0335, calculateur EDC16C34.",
                                "Voyant moteur allumé sur Golf IV 1.9 TDI, 800 ohms au capteur PMH.", ""]})
json.dump(cases, open(sys.argv[1], "w"), ensure_ascii=False, indent=1)
