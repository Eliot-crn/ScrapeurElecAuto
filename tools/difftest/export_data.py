"""Exporte les données du projet Python vers des fichiers JSON/texte embarqués par le binaire Rust."""
import json, sys, shutil
sys.path.insert(0, str(__import__("pathlib").Path(__file__).resolve().parents[2] / "python"))
from afs import glossary, vehicles_data, textnorm, dates, config

REPO = __import__("pathlib").Path(__file__).resolve().parents[2]
out = str(REPO / "assets" / "data")
import os
os.makedirs(out, exist_ok=True)

with open(f"{out}/glossary.txt", "w", encoding="utf-8") as fh:
    fh.write(glossary._RAW.strip() + "\n")

veh = {
    "makes": [[mk, aliases, models] for mk, (aliases, models) in vehicles_data.MAKES_RAW.items()],
    "engine_codes": vehicles_data.ENGINE_CODES,
    "engine_tech": vehicles_data.ENGINE_TECH,
}
with open(f"{out}/vehicles.json", "w", encoding="utf-8") as fh:
    json.dump(veh, fh, ensure_ascii=False, indent=1)

lang = {
    "stopwords": {k: " ".join(v.split()) for k, v in textnorm._SW.items()},
    "months_raw": {str(k): v for k, v in dates._MONTHS_RAW.items()},
    "weekdays_raw": " ".join(sorted(dates._WEEKDAYS)),
}
with open(f"{out}/lang.json", "w", encoding="utf-8") as fh:
    json.dump(lang, fh, ensure_ascii=False, indent=1)

shutil.copy(REPO / "python" / "data" / "sites_seed.json", f"{out}/sites_seed.json")

cfg = {
    "access_types": config.ACCESS_TYPES if hasattr(config, "ACCESS_TYPES") else None,
    "languages": config.LANGUAGES if hasattr(config, "LANGUAGES") else None,
    "engines": config.ENGINES if hasattr(config, "ENGINES") else None,
}
print(json.dumps(cfg, ensure_ascii=False)[:3000])
print("concepts", len(glossary.CONCEPTS), "makes", len(vehicles_data.MAKES_RAW))
