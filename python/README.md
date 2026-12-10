# AutoForum Search

Petite application locale de **recherche dans les forums d'électronique et de réparation automobile**.

* Un menu **Sites** pour ajouter des forums (lien) avec leurs **prérequis d'accès** (compte, cookies de session, abonnement…).
  102 forums sont préchargés : voir [FORUMS.md](FORUMS.md).
* Un bouton **MAJ** qui relance la collecte (« scraping ») de tous les sites actifs pour mettre la base à jour.
* Une **barre de recherche** insensible à la casse et aux accents, **multilingue** : la requête est traduite
  automatiquement dans les langues des forums, les traductions approchantes et les fautes de frappe sont trouvées.
* Une page de **résultats colorés** : site d'origine avec lien, date, véhicule, codes défaut, calculateurs, références…
  et traduction automatique en français des extraits écrits dans une autre langue.

Tout fonctionne sur votre ordinateur : la base (SQLite) est dans `data/autoforum.db`.

---

## 1. Installation et lancement

Il faut **Python 3.9 ou plus récent** ([python.org](https://www.python.org/downloads/) ; sous Windows, cochez
*Add python.exe to PATH* pendant l'installation).

| Système | Lancement |
|---|---|
| Windows | double-cliquez sur **`start.bat`** |
| Linux / macOS | `./start.sh` (ou `bash start.sh`) |

Au premier lancement, le script crée un environnement Python (`.venv`) et installe les dépendances (connexion
internet nécessaire), puis ouvre l'application dans le navigateur : <http://127.0.0.1:5000/>
(si ce port est pris, le suivant libre est utilisé et affiché dans la console). Fermez la fenêtre (ou Ctrl+C) pour arrêter.

Lancement manuel :

```bash
python -m venv .venv
.venv/bin/pip install -r requirements.txt        # Windows : .venv\Scripts\pip install -r requirements.txt
.venv/bin/python app.py                          # options : --port 5050  --no-browser  --db chemin/base.db
```

L'application n'écoute que sur `127.0.0.1` : elle n'est pas accessible depuis le réseau (option `--host` pour changer
cela, à vos risques : il n'y a pas de mot de passe).

## 2. Les sites (menu « Sites »)

* **Ajouter un site** : collez l'adresse du forum, ou directement celle d'une rubrique (ex. la section
  « électronique »). Le logiciel du forum est détecté automatiquement (phpBB, vBulletin, XenForo, MyBB, Invision,
  SMF, Discourse, Forumactif, Vanilla, WoltLab ; détection générique sinon).
* **Prérequis pour y entrer** : type d'accès (libre, compte, cookies, abonnement, professionnel, invitation, API,
  anti-robot) et notes libres. Pour un forum à compte :
  * soit **identifiant + mot de passe** : l'application remplit le formulaire de connexion du forum ;
  * soit **cookies de session** : connectez-vous au forum dans votre navigateur, puis copiez vos cookies
    (format `nom=valeur; nom2=valeur2`, fichier `cookies.txt` ou export JSON d'une extension).

  Mots de passe et cookies restent dans la base locale et ne sont envoyés qu'au site concerné ; l'interface ne les
  réaffiche jamais.
* **Tester l'accès** (menu « ⋯ » d'une ligne) : vérifie, sans rien enregistrer, que le site est lisible
  (robots.txt, connexion, logiciel détecté, exemples de sujets).
* Interrupteur **Actif** : seuls les sites actifs sont mis à jour par le bouton MAJ. Dans la liste fournie, les
  forums « Compte » sont actifs (leur partie publique est indexée ; renseignez votre compte pour le reste) ; les
  forums protégés par un anti-robot et ceux réservés aux professionnels sont importés désactivés.
* **Importer / exporter** : réimporter la liste fournie, importer ou exporter une liste au format JSON.
* **Options avancées** : pages de départ supplémentaires, filtres d'adresses (expressions régulières), nombre de
  pages par MAJ, délai entre requêtes, User-Agent, robots.txt.

## 3. La mise à jour (bouton « MAJ »)

Le bouton **MAJ** relance la collecte de tous les sites actifs (plusieurs en parallèle) ; un panneau affiche
l'avancement, site par site, et un journal. Le bouton **Arrêter** interrompt proprement.

La collecte est **incrémentale et polie** :

* chaque MAJ lit d'abord les **nouveautés** (sujets nouveaux ou ayant de nouvelles réponses), puis continue à
  **remonter l'historique** des forums : un grand forum est donc indexé au fil des MAJ successives (réglage
  *Pages max par site et par MAJ*, 150 par défaut) ;
* les sujets inchangés ne sont pas relus ; les longs sujets sont lus par morceaux ;
* délai entre deux requêtes sur un même site (2 s par défaut), respect de `robots.txt` et des demandes de
  ralentissement des serveurs (HTTP 429/503) ;
* Discourse, Stack Exchange et Reddit sont lus par leurs API publiques.

**Aucune protection n'est contournée** : si un site affiche une page anti-robot (Cloudflare, captcha…), interdit
l'exploration dans `robots.txt` ou réserve ses messages aux membres, la collecte de ce site s'arrête et son statut
l'indique (« Protégé anti-robot », « Refusé par robots.txt », « Connexion requise ») ; pour un sujet réservé aux
membres, seul le titre est indexé. Respectez les conditions d'utilisation de chaque forum : usage personnel, pas de
republication des contenus.

## 4. La recherche

* Insensible à la casse et aux accents : `DEMARREUR` = `démarreur`.
* **Multilingue** : la requête est traduite automatiquement dans les langues présentes dans la base (réglable), et
  complétée par un **glossaire technique intégré** (≈ 185 notions en 11 langues : démarreur, antidémarrage,
  calculateur, vanne EGR, FAP, injecteur, boîte de vitesses…), qui fonctionne même sans traduction en ligne.
* **Traductions approchantes** : pluriels, conjugaisons et dérivés (recherche par racine des mots), synonymes du
  glossaire, expressions (« ne démarre pas » ≈ « won't start » ≈ « no arranca » ≈ « springt nicht an »…).
* **Mots approchants** : fautes de frappe tolérées (`demareur` → `démarreur`, `vane EGR` → `vanne EGR`).
* Syntaxe : `"phrase exacte"` entre guillemets, `-mot` pour exclure un mot.
* Les codes défaut (`P0401`, `DF025`), calculateurs (`EDC16C34`, `MED17`), mémoires (`24C02`, `95080`), références,
  outils (`VCDS`, `CH341A`) et véhicules (`Golf 4`, `Clio III 1.5 dCi`, `307 HDi`) sont reconnus.
* Filtres : site, langue, marque, période ; tri par pertinence ou par date ; facettes cliquables au-dessus des
  résultats. L'adresse de la page contient la recherche : on peut la mettre en favori.

### Les résultats

Chaque résultat est un sujet de forum : **site d'origine** (lien), rubrique, **date**, **véhicule**, titre (lien vers
le sujet) puis jusqu'à 3 messages correspondants (auteur, date, lien vers le message, extrait coloré, bouton
« Lire le message complet »). Les extraits dans une autre langue sont **traduits en français** automatiquement.

| Couleur | Signification |
|---|---|
| jaune | terme recherché (ou sa traduction / variante) |
| bleu | véhicule (marque, modèle, motorisation) |
| rouge | code défaut (OBD, constructeur) |
| violet | calculateur |
| orange | puce / mémoire (EEPROM, MCU) |
| vert | référence de pièce |
| rose | clé / antidémarrage |
| turquoise | outil / logiciel de diagnostic |
| gris | mesure (ohms, volts, bars…) |

## 5. Traduction automatique (menu « Réglages »)

Par défaut l'application utilise les services gratuits sans clé (Google Traduction, puis MyMemory). Ils limitent le
nombre de requêtes : en cas de refus, le service est mis en pause quelques minutes et la recherche continue avec le
glossaire intégré (un message l'indique). Pour plus de fiabilité :

* **DeepL** : créez une clé API gratuite (500 000 caractères/mois) et collez-la dans *Réglages* ;
* **LibreTranslate** : indiquez l'adresse d'un serveur LibreTranslate (par exemple installé sur votre ordinateur).

Les traductions sont mises en cache dans la base : une même phrase n'est traduite qu'une fois.

## 6. Données, sauvegarde

* `data/autoforum.db` : toute la base (sites, messages, cache de traduction). Pour sauvegarder : copiez ce fichier
  (application arrêtée). Pour repartir de zéro : supprimez-le.
* `data/sites_seed.json` : la liste des forums fournie.
* *Sites → Vider les données collectées* efface les messages d'un site (le site reste dans la liste).

## 7. Organisation du code

```
app.py                  serveur web local (Flask) et API JSON
templates/, static/     interface (HTML, CSS, JavaScript sans dépendance) ; images : static/merci.png (portrait), static/icon.png (icône)
afs/db.py               base SQLite : sites, sujets, messages, index plein texte FTS5, cache de traduction
afs/search.py           analyse de la requête, traduction, glossaire, mots approchants, classement, extraits colorés
afs/glossary.py         glossaire technique multilingue
afs/translate.py        services de traduction (DeepL, LibreTranslate, Google, MyMemory) + cache
afs/extract.py          reconnaissance véhicule / codes défaut / calculateurs / références…
afs/dates.py, langdetect.py, textnorm.py, stem.py   dates multilingues, langue, normalisation, racines
afs/scraper/            collecte : téléchargement poli, robots.txt, connexion, moteurs de forum, API, MAJ
tests/                  tests (faux forums locaux, recherche, routes)
```

Tests : `pip install pytest` puis `python -m pytest tests/` (aucun accès internet nécessaire).

## 8. Limites connues

* Les forums protégés par un anti-robot, ou dont le contenu est généré en JavaScript, ne peuvent pas être collectés.
* Un forum au gabarit très personnalisé peut être mal découpé (messages, dates) : essayez de choisir le logiciel du
  forum dans le formulaire, ou d'indiquer l'adresse d'une rubrique ; *Tester l'accès* montre ce qui est reconnu.
* Certains forums affichent des heures erronées (configuration du forum) : la date du jour reste juste.
* Les services de traduction gratuits peuvent être indisponibles ponctuellement (quotas).
* « Erreur réseau : connexion bloquée par le proxy / pare-feu du réseau » : votre réseau (entreprise, antivirus,
  VPN) empêche l'accès à ce site ; ce n'est pas le forum qui refuse. Essayez depuis une autre connexion.
