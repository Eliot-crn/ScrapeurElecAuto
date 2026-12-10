# Tests différentiels Python → Rust

Ces scripts comparent la version Rust au prototype Python (`python/`), qui sert de référence : mêmes entrées,
mêmes sorties attendues. Lancez-les avec l'interpréteur Python du prototype (`pip install -r python/requirements.txt`)
et l'option `-I`.

| Script | Rôle |
|---|---|
| `export_data.py` | Régénère `assets/data/*` (glossaire, véhicules, mots vides, mois, liste des sites) depuis le prototype. |
| `make_fixture.py base.db [...] fixture.json` | Cas de test des briques de texte (normalisation, langue, dates, véhicules, racines). Test Rust : `AFS_FIXTURE=fixture.json cargo test --release difftest`. |
| `search/cases.py`, `search/run_py.py`, `search/compare.py` | Recherche : mêmes requêtes sur la même base. Test Rust : `AFS_SEARCH_DB`, `AFS_SEARCH_CASES`, `AFS_SEARCH_OUT`. |
| `engines/build_corpus.py`, `engines/run_py.py`, `engines/compare.py` | Analyse des pages de forum (11 logiciels). Test Rust : `AFS_ENG_MANIFEST`, `AFS_ENG_OUT`. |
| `crawl/run_py.py`, `crawl/compare.py` | Collecte complète des faux forums (`python/tests/fake_forums.py`), puis comparaison des deux bases. Tests Rust : `AFS_CRAWL_BASE`, `AFS_CRAWL_DB` (`crawl_diff`) et `AFS_UPD_DB` (`update_manager_smoke`). |

Exemple (collecte) :

```bash
python -I python/tests/fake_forums.py 5055 &
python -I tools/difftest/crawl/run_py.py http://127.0.0.1:5055 /tmp/py.db
AFS_CRAWL_BASE=http://127.0.0.1:5055 AFS_CRAWL_DB=/tmp/rs.db cargo test --release crawl_diff -- --nocapture
python -I tools/difftest/crawl/compare.py /tmp/py.db /tmp/rs.db
```

Écarts volontaires de la version Rust : dates SMF « Réponse #N le … » correctement lues (Python les datait de
2000-2002), langue d'un sujet déterministe en cas d'égalité (Python la tire au hasard), statut « ok » au lieu de
« vide » quand les sujets connus sont simplement inchangés, page de sujet sans message non remise en file indéfiniment.
