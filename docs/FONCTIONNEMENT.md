# AutoForum Search : comment fonctionne le programme

*Document technique de la version 2.0.0 (Rust). Il décrit le programme tel qu'il est dans le code source. Les chiffres
(taille du code, valeurs par défaut, tests) ont été relevés sur cette version le 10 décembre 2026. Quand une chose n'a
pas pu être vérifiée, le document le dit.*

**Sommaire** :
[1. En bref](#1-en-bref) ·
[2. Langages et technologies](#2-langages-et-technologies) ·
[3. Le scraping](#3-le-scraping) ·
[4. La base de données](#4-la-base-de-données) ·
[5. La recherche](#5-la-recherche) ·
[6. La sécurité](#6-la-sécurité) ·
[7. Installation et fichiers](#7-installation-et-fichiers) ·
[8. Tests réalisés](#8-tests-réalisés) ·
[9. Limites connues](#9-limites-connues) ·
[Lexique](#lexique)

---

## 1. En bref

AutoForum Search est un moteur de recherche **local** pour les forums d'électronique et de réparation automobile.
Il fait trois choses.

1. **Collecter** (bouton **MAJ**). Il lit les forums de la liste (une centaine fournie, modifiable dans le menu
   **Sites**), page par page, avec la politesse d'un lecteur humain : `robots.txt`, pauses, aucune protection
   anti-robot contournée.
2. **Ranger.** Sites, sujets et messages sont stockés dans **un seul fichier SQLite** (`autoforum.db`) muni d'un
   index plein texte. Ce fichier est dans le « dossier des données », en local ou sur un disque réseau partagé entre
   plusieurs postes.
3. **Chercher.** La barre de recherche ignore la casse et les accents, traduit la requête dans les langues des
   forums, tolère les fautes de frappe et affiche les résultats en couleur (code défaut, calculateur, référence,
   véhicule…) avec le site d'origine, le lien et la date.

```text
   Edge / Chrome (fenêtre « application »)
        │  HTML + JavaScript            ▲
        ▼  http://127.0.0.1:5180        │  JSON
 ┌──────────────────────────────────────────────────────┐
 │  AutoForumSearch.exe  (Rust, un seul fichier)        │
 │  serveur local · recherche · traduction · collecte   │
 └───────┬───────────────────────────────────┬──────────┘
         │ lit / écrit                       │ HTTPS (sortant)
         ▼                                   ▼
   autoforum.db (SQLite)             forums, API publiques,
   dossier des données               services de traduction
   (local ou disque réseau)
```

Le programme ne s'installe pas comme un service : il se lance, ouvre sa fenêtre, et se ferme tout seul quand on ferme
la fenêtre (voir [section 7](#7-installation-et-fichiers)). Il n'a besoin d'aucun droit d'administrateur.

---

## 2. Langages et technologies

### 2.1 Langages utilisés

| Langage | Rôle | Où | Volume |
|---|---|---|---|
| **Rust** (édition 2021) | Toute la logique : serveur local, collecte, base de données, recherche, traduction, commandes d'installation | `src/` | ≈ 13 250 lignes, 27 fichiers |
| **HTML, CSS, JavaScript** | L'interface uniquement. JavaScript « pur » : ni framework, ni bibliothèque, aucune ressource chargée depuis Internet | `ui/` | 415 + 428 + 1 426 lignes |
| **SQL** (dialecte SQLite, FTS5) | Schéma, requêtes, recherche plein texte | `src/db.rs`, `src/search.rs` | intégré au Rust |
| **NSIS** (script) | Installateur Windows | `installer/AutoForumSearch.nsi` | 610 lignes |
| **C** (non écrit par nous) | Le moteur SQLite et la bibliothèque de chiffrement `ring` (C et assembleur) sont des bibliothèques tierces compilées dans l'exécutable | dépendances | — |
| **Python** | Prototype d'origine (Flask) et scripts de test comparatifs. **Le programme final n'en a pas besoin** | `python/`, `tools/difftest/` | ≈ 6 540 + 490 lignes |

**Pourquoi Rust ?** Un seul exécutable autonome (l'installateur pèse environ 4 Mo), rapide, sûr vis-à-vis de la
mémoire, et rien à installer à côté : ni Python, ni bibliothèque d'exécution Visual C++. SQLite et le chiffrement TLS
sont intégrés au programme.

### 2.2 Principales bibliothèques Rust

Au total, 277 paquets (dépendances indirectes comprises), versions figées dans `Cargo.lock`.

| Bibliothèque | Usage |
|---|---|
| `tiny_http` | Serveur HTTP local (interface et API JSON) |
| `reqwest` (mode bloquant, `rustls`) | Téléchargement des pages : cookies, gzip, brotli, certificats lus dans le magasin de Windows |
| `rusqlite` (SQLite 3 embarqué, FTS5) | Base de données |
| `scraper`, `ego-tree` | Analyse du HTML avec des sélecteurs CSS |
| `regex`, `fancy-regex` | Expressions régulières (`fancy-regex` pour celles saisies par l'utilisateur) |
| `serde`, `serde_json` | JSON |
| `encoding_rs` | Décodage des pages (UTF-8, Windows-1252, ISO-8859…) |
| `unicode-normalization` | Suppression des accents, normalisation |
| `rust-stemmers` | Racinisation Snowball (jusqu'à 18 langues) |
| `chrono`, `url` | Dates, adresses |
| `md5`, `sha1_smol` | SHA-1 pour les empreintes et le cache de traduction ; MD5 seulement pour la connexion à vBulletin 3/4 |
| `rfd`, `windows-sys`, `raw-window-handle` (Windows) | Sélecteur de dossier, instance unique, lecteurs réseau, registre |
| `embed-resource` (à la compilation) | Icône, manifeste et version dans l'exécutable |

### 2.3 Organisation du code (`src/`)

| Fichier | Lignes | Rôle |
|---|---:|---|
| `main.rs` | 259 | Démarrage, instance unique, ouverture de la fenêtre |
| `server.rs` | 737 | Serveur local et API JSON, en-têtes de sécurité |
| `state.rs` | 610 | État de l'application, dossier des données, fermeture automatique |
| `config.rs` | 216 | Réglages par défaut, emplacement des fichiers |
| `db.rs` | 1 319 | Base SQLite : schéma, écritures, verrou partagé |
| `search.rs` | 1 340 | Moteur de recherche |
| `translate.rs` | 434 | Traduction automatique et son cache |
| `glossary.rs`, `stem.rs`, `textnorm.rs`, `langdetect.rs`, `dates.rs` | 238 · 77 · 353 · 152 · 628 | Linguistique : glossaire, racines, normalisation, langue, dates |
| `extract.rs`, `ingest.rs` | 698 · 95 | Véhicule et informations importantes ; préparation des messages |
| `collect/fetcher.rs` | 1 006 | Téléchargement poli, `robots.txt`, anti-robot, connexion |
| `collect/engines.rs` | 1 440 | Reconnaissance du logiciel de forum et extraction des pages |
| `collect/crawler.rs` | 787 | Parcours d'un site (incrémental, reprenable) |
| `collect/api_sources.rs` | 618 | Sources par API : Discourse, Stack Exchange, Reddit |
| `collect/runner.rs` | 569 | Mise à jour de plusieurs sites, test d'accès |
| `setup.rs`, `instance.rs`, `winapi.rs`, `applog.rs` | 420 · 99 · 238 · 50 | Commandes de l'installateur, instance unique, API Windows, journal |

### 2.4 Données embarquées dans l'exécutable (`assets/data/`)

- `glossary.txt` : **185 concepts** de l'électronique et de la réparation automobile, chacun dans **11 langues**
  (fr, en, es, it, pt, de, nl, ar, ru, tr, pl). C'est ce qui permet de trouver « démarreur » quand le forum écrit
  « starter motor » ou « Anlasser », même sans connexion Internet.
- `sites_seed.json` : la liste de départ, **102 forums** (voir 3.2).
- `vehicles.json` : marques, alias, modèles et codes moteur.
- `lang.json` : mots vides et noms de mois pour la détection de langue et des dates.

---

## 3. Le scraping

*Scraping : lecture automatique de pages web pour en extraire le texte.*

### 3.1 Déroulement d'une mise à jour

```text
 clic sur MAJ
  └─ verrou « update » pris dans la base (un seul poste à la fois)
      └─ jusqu'à 4 sites en parallèle (réglable de 1 à 12)
          └─ pour chaque site :
              1. connexion, si un identifiant et un mot de passe sont renseignés
              2. première visite : reconnaissance du logiciel de forum
              3. A. nouveautés : page 1 de chaque forum (au plus 40 % du budget)
              4. B. sujets     : lecture des sujets nouveaux ou modifiés
              5. C. historique : pages anciennes des forums, tant qu'il reste du budget
              6. enregistrement des messages, calcul du statut du site
  └─ fin : vocabulaire (mots approchants) recalculé, compteurs mis à jour, verrou libéré
```

Chaque site est traité par son propre fil d'exécution et son propre client HTTP, avec une seule requête à la fois :
paralléliser plusieurs sites ne multiplie donc pas la pression sur un même serveur. Le bouton d'arrêt interrompt les
pauses en moins d'une seconde et laisse finir la requête en cours.

**La base se remplit au fil des MAJ.** Chaque MAJ lit au plus **150 pages par site** (réglable). La file d'attente est
conservée dans la base : la MAJ suivante reprend là où la précédente s'est arrêtée, puis remonte progressivement
l'historique. Ordre de grandeur : 150 pages × environ 2,5 s ≈ 6 à 7 minutes par site, soit **2 h 30 à 3 h** pour une
première MAJ complète des 97 sites actifs avec 4 sites en parallèle. C'est une estimation, non mesurée sur les vrais
sites.

### 3.2 Les sites à collecter

Le menu **Sites** gère une fiche par site : nom, adresse, langue, catégorie, logiciel de forum (ou « détection
automatique »), **type d'accès** (les prérequis), notes, identifiant et mot de passe, cookies, adresse de connexion,
dossiers de départ, filtres d'adresses (expressions régulières « inclure » et « exclure »), budget de pages, délai,
respect de `robots.txt`, activé ou non.

Types d'accès : *libre*, *compte requis*, *session navigateur (cookies)*, *protégé anti-robot*, *abonnement payant*,
*réservé aux professionnels*, *sur invitation*, *API publique*, *autre*.

La liste fournie compte **102 sites** : 85 en accès libre, 6 avec compte, 6 par API, 3 protégés par Cloudflare et 2
réservés aux professionnels. **97 sont activés** : les sites protégés, réservés aux professionnels ou sur abonnement
sont fournis désactivés. La liste n'est importée que lors de la **création** d'une base neuve ; le bouton d'import
du menu Sites permet de la recharger (les adresses déjà présentes sont ignorées).

### 3.3 Politesse envers les sites

| Règle | Valeur par défaut |
|---|---|
| `robots.txt` | Lu une fois par site. Règles `Allow` / `Disallow` avec jokers (`*`, `$`), la règle la plus précise l'emporte. `Crawl-delay` respecté (jusqu'à 60 s). Si le fichier répond « accès refusé » (401/403, hors défi anti-robot), tout est considéré comme interdit. Option désactivable par site ou globalement, **activée par défaut** |
| Délai entre deux requêtes d'un même site | 2 s (réglable par site), jamais moins de 0,5 s, plus un aléa de 0 à 30 % |
| Requêtes simultanées vers un même site | 1 |
| Site qui demande de ralentir (HTTP 429 ou 503) | Pause égale à `Retry-After` (sinon 20 s, puis 40 s), au plus 120 s |
| Erreur réseau passagère | 3 essais, avec une attente croissante (3 s, 6 s…). Erreur définitive (domaine inconnu, certificat invalide, proxy qui refuse) : pas d'insistance |
| Taille maximale d'une page | 8 Mo, **après décompression** |
| Délais | 25 s pour se connecter, 75 s au total |
| Budget | 150 pages par site et par MAJ ; 8 pages au plus par sujet et par passage |
| Erreurs d'affilée | Le site est abandonné après 8 erreurs consécutives |
| Périmètre | Même site uniquement (sous-domaines compris) et sous le dossier de départ du forum. Sont ignorés : connexion, inscription, profils, messages privés, recherche, calendrier, flux RSS, images, PDF, archives, pages d'administration… |
| En-tête `User-Agent` | Celui d'un navigateur courant, avec le nom et la version de l'outil à la fin (`… Safari/537.36 AutoForumSearch/2.0.0`). Modifiable par site et dans les réglages |
| En-tête `Accept-Language` | Adapté à la langue déclarée du site |

Le programme **n'écrit rien sur les forums** : la seule requête `POST` qu'il envoie à un forum est le formulaire de
connexion, quand l'utilisateur a renseigné un compte. Il ne répond à aucun message, ne vote pas, ne signale rien.

> Certains sites interdisent la collecte automatique dans leurs conditions d'utilisation, indépendamment de
> `robots.txt`. Il appartient à l'utilisateur de vérifier qu'il en a le droit. La base est destinée à un usage
> interne et ne doit pas être republiée.

### 3.4 Protections anti-robot : détectées, jamais contournées

À chaque réponse, le programme recherche les signes d'une page de défi : en-tête `cf-mitigated: challenge`, serveur
DDoS-Guard avec réponse 403 ou 503, ou, dans une page courte ou refusée (403, 429, 503), des marqueurs connus
(Cloudflare, Turnstile, « Just a moment », DDoS-Guard, Sucuri, Incapsula, PerimeterX, AWS WAF, « Verifying you are
human »…). Une page normale de forum contient beaucoup de liens, ce qui évite les faux positifs.

Quand un défi est détecté :

- si c'est la **page d'accueil** du site : la collecte du site s'arrête, son statut devient **« Protégé anti-robot »**
  et un message invite à le consulter directement dans un navigateur ;
- si c'est un sous-forum : il est ignoré pour cette MAJ ;
- si c'est un sujet : seul son **titre** est enregistré (voir 3.7).

Le programme **ne résout aucun captcha, n'exécute aucun JavaScript et ne change pas d'adresse IP pour échapper à un
blocage.** Il n'y a aucune option pour le faire. (Le serveur mandataire de l'entreprise, s'il en existe un sur le
poste, est utilisé normalement pour sortir sur Internet.)

### 3.5 Sites avec compte ou cookies

- **Identifiant et mot de passe** : le programme cherche le formulaire de connexion (adresse indiquée, ou adresses
  usuelles : `login/`, `ucp.php?mode=login`, `member.php?action=login`…), le remplit et l'envoie. Il gère le cas
  particulier de vBulletin 3/4 (mot de passe haché en MD5 côté formulaire). La réussite est reconnue à la présence
  d'un lien de déconnexion ou du nom de l'utilisateur dans la réponse. Si le formulaire demande un captcha, le
  programme l'indique et propose d'utiliser les cookies.
- **Cookies de session** : l'utilisateur colle les cookies de sa propre session (format `a=b; c=d`, fichier
  `cookies.txt` Netscape, ou export JSON d'une extension de navigateur).
- Dans les deux cas, le compte sert uniquement à **lire, avec les droits de l'utilisateur**, les rubriques réservées
  aux membres. Si un sujet reste inaccessible, seul son titre est enregistré.

### 3.6 Reconnaître le logiciel du forum

Au premier passage, le programme examine la page d'accueil (balise `generator`, classes et identifiants typiques,
forme des adresses) et choisit un **profil d'extraction**. Chaque profil est une liste de sélecteurs CSS pour
retrouver les sous-forums, les sujets (avec le nombre de réponses et la date de dernière activité), les messages
(auteur, date, texte, lien) et la page suivante. Si aucun profil ne convient, le mode **générique** applique des
heuristiques.

| Profil | Reconnu notamment à | Pages de test |
|---|---|---|
| XenForo 1 et 2 | `data-xf-init`, `xenforo.css` | oui (simulées) |
| vBulletin 3 et 4 | `showthread.php` + `forumdisplay.php`, `vbmenu_` | oui (simulées) |
| vBulletin 5 et 6 | `js-topic-item`, `vb5` | oui (réelles : digital-kaos, vBulletin 6) |
| phpBB 2 et 3 | `viewtopic.php`, `class="topictitle"`, adresses `-t123.html` | oui (simulées et réelles) |
| MyBB | `my_post_key`, `showthread.php?tid=` | oui (simulées) |
| Invision (IPS) | `ipsLayout`, `data-ipsQuote` | non |
| SMF | `smf_scripturl`, `index.php?topic=` | oui (simulées) |
| Forumactif / Forumotion | `forumactif`, `forumotion` | non |
| Vanilla | `gdn.meta` | non |
| WoltLab | `woltlab-core`, `wbbThreadList` | non |
| Discourse | `data-discourse-setup` (lu par son API, voir 3.8) | oui (simulées) |

Les profils Invision, Forumactif, Vanilla et WoltLab sont écrits d'après le balisage habituel de ces logiciels, sans
page de test : à valider site par site avec le bouton **Tester l'accès** du menu Sites (voir
[section 8](#8-tests-réalisés)).

### 3.7 Parcourir un site : incrémental et reprenable

- **Nouveautés d'abord.** Pour chaque forum, la page 1 est lue. Si la majorité des sujets a changé, la page 2 puis 3
  sont lues aussi (forum très actif).
- **Détection des changements.** Chaque sujet reçoit une « signature » : nombre de réponses et date de dernière activité
  affichés dans la liste. Un sujet dont la signature n'a pas changé n'est pas relu. Un sujet modifié est relu à
  partir de la **dernière page déjà connue**, pas depuis le début.
- **File d'attente en base.** Les sujets à lire sont rangés par priorité : les plus récents d'abord, les sujets
  épinglés passent après les autres. Un sujet très long (plus de 8 pages) est lu en plusieurs fois.
- **Historique.** Quand les nouveautés sont traitées, le programme remonte les pages anciennes de chaque forum, une
  page à la fois, tant qu'il reste du budget.
- **Sujets réservés aux membres.** Si le contenu est inaccessible (connexion requise, protection anti-robot,
  `robots.txt`), le **titre seul** est enregistré avec une marque « titre seul » ; il sera remplacé par le vrai
  contenu si l'accès devient possible.

### 3.8 Sources par API

| Source | Mode de lecture |
|---|---|
| **Discourse** | API JSON du forum : `categories.json`, `latest.json`, `t/<id>.json`. `robots.txt` appliqué |
| **Stack Exchange** | API officielle v2.3 : questions et réponses. Quota surveillé (arrêt sous 5 requêtes restantes). C'est une API faite pour les programmes : `robots.txt` n'est pas consulté |
| **Reddit** | JSON public d'un sous-forum (`/r/<nom>/new.json`), au plus un accès toutes les 6 s. `robots.txt` appliqué |

Les API sont plus fiables et plus légères pour les serveurs que l'analyse du HTML. **Reddit** : le programme applique
le `robots.txt` du site ; si celui-ci refuse les robots, la source apparaîtra « Refusé par robots.txt ». Je n'ai pas
pu le vérifier depuis mon environnement de développement (accès réseau limité) : à contrôler avec **Tester l'accès**.

### 3.9 Du HTML à la base

1. **Décodage** : jeu de caractères lu dans l'en-tête HTTP ou la balise `meta` ; à défaut UTF-8, puis Windows-1252.
   Les textes « mal encodés » (`Ã©` au lieu de `é`) sont réparés.
2. **Analyse du HTML** avec un analyseur conforme au standard HTML5. **Aucun JavaScript n'est exécuté** : un site
   dont le contenu n'apparaît que par JavaScript n'est pas lisible.
3. **Extraction** selon le profil : sujets, messages, auteur, date, lien de chaque message, page suivante.
4. **Nettoyage du texte** : citations, signatures, scripts, smileys et images décoratives sont retirés ; les retours
   à la ligne sont conservés.
5. **Date** : formats absolus et relatifs dans de nombreuses langues (« il y a 3 heures », « hier », « 12 mars
   2019 », horodatages Unix, ISO 8601). Stockée au format `AAAA-MM-JJThh:mm:ss`, en heure locale du poste.
6. **Langue du message** : détection par alphabet (arabe, cyrillique, grec, chinois…) et par mots vides pour les
   langues latines ; à défaut, la langue déclarée du site.
7. **Véhicule** : marque, modèle, génération, moteur et année, repérés dans le titre, le texte et le nom de la
   rubrique (liste `vehicles.json`). Un message sans véhicule hérite de celui du sujet.
8. **Informations importantes**, repérées par expressions régulières, en 8 catégories (les couleurs de
   l'interface) : *code défaut*, *calculateur*, *référence*, *puce / mémoire*, *clé / antidémarrage*, *outil /
   logiciel*, *mesure*, *véhicule*.
9. **Empreinte anti-doublon** : SHA-1 de l'identifiant du message, de l'auteur et des 4 000 premiers caractères
   normalisés. Un message déjà connu est ignoré (voir section 4).
10. **Insertion** dans la base et dans l'index de recherche, dans une même transaction.

### 3.10 Statuts d'un site

| Statut | Signification |
|---|---|
| Jamais mis à jour · En attente · En cours | Cycle normal |
| **À jour** | Collecte terminée sans problème (ou des erreurs, mais de nouveaux messages obtenus) |
| **Partiel (erreurs)** | Des erreurs et aucun nouveau message |
| **Aucun contenu reconnu** | Pages lues mais rien reconnu : vérifier l'adresse ou choisir le logiciel de forum |
| **Protégé anti-robot** | Défi Cloudflare ou équivalent : site non collecté (3.4) |
| **Connexion requise** | La page d'accueil exige un compte : renseigner identifiant ou cookies |
| **Refusé par robots.txt** | Le site interdit l'exploration automatique de cette adresse |
| **Erreur** | Réseau, certificat, domaine introuvable, trop d'erreurs d'affilée, base inaccessible |
| **Interrompu** | Arrêt demandé par l'utilisateur |

Le bouton **Tester l'accès** d'un site fait un diagnostic sans rien enregistrer : `robots.txt`, connexion, page
chargée, logiciel reconnu, nombre de forums, sujets et messages trouvés, et un échantillon de titres.

### 3.11 Ce que le scraping ne fait pas

- Il ne lance pas de navigateur et n'exécute pas de JavaScript.
- Il ne contourne ni captcha, ni Cloudflare, ni authentification.
- Il ne télécharge ni pièces jointes, ni images, ni fichiers.
- Il ne suit pas les liens vers d'autres sites.
- Il n'écrit rien sur les forums (hors connexion).

---

## 4. La base de données

### 4.1 Principe

- **Un seul fichier** : `autoforum.db`, dans le **dossier des données** (local, ou sur un disque réseau). Il n'y a
  pas de serveur de base de données à installer.
- Moteur : **SQLite 3**, embarqué dans l'exécutable, avec l'extension de recherche plein texte **FTS5**.
- Pour transférer ou sauvegarder la base, il suffit de copier ce fichier **quand aucune MAJ n'est en cours**. Le
  mode de journal étant « classique », il n'y a pas de fichiers `-wal` ni `-shm` ; un fichier `autoforum.db-journal`
  n'existe que pendant une écriture.
- Le schéma est **identique à celui du prototype Python** : une base existante est reprise telle quelle
  (`PRAGMA user_version = 1`).
- À la création d'une base neuve, la liste des 102 sites est importée.

### 4.2 Les tables

| Table | Contenu |
|---|---|
| `settings` | Réglages (clé, valeur en JSON) : traduction, délais, budget, clés d'API… |
| `sites` | Une ligne par site : adresse, accès, identifiants, cookies, statut, compteurs, dates |
| `site_state` | État de reprise propre à chaque site (par exemple page d'historique des API) |
| `forums` | Forums et sous-forums découverts, avec la page d'historique restant à lire |
| `threads` | Sujets : titre, forum, dates, nombre de réponses, langue, véhicule, signature, page de reprise |
| `posts` | Messages : texte d'origine, auteur, date, lien, langue, véhicule, informations repérées, empreinte |
| `queue` | File d'attente des sujets à lire (conservée entre deux MAJ) |
| `vocab`, `vocab_tri` | Vocabulaire de la base et index de trigrammes (mots approchants) |
| `translations` | Cache de traduction (clé = SHA-1 de langue source, langue cible et texte) |
| `app_lock` | Verrou « mise à jour en cours », partagé entre les postes |
| `posts_fts`, `posts_vocab` | Index plein texte FTS5 et vue de son vocabulaire |

Les liens entre tables sont déclarés avec suppression en cascade : supprimer un site supprime ses forums, sujets,
messages, sa file d'attente et son état, dans une seule transaction. Index sur les messages : par sujet, par site,
par date et par marque de véhicule.

### 4.3 Le chemin d'un message

Un message est enregistré deux fois, pour deux usages :

- dans `posts`, avec son **texte d'origine**, pour l'affichage ;
- dans `posts_fts`, avec un texte **normalisé** (minuscules, sans accents, ligatures et variantes arabes
  uniformisées), pour la recherche. L'index a quatre colonnes : titre du sujet, contenu, véhicule, informations
  repérées. L'analyseur FTS5 est `unicode61 remove_diacritics 2`.

Le classement de FTS5 (`bm25`) pondère le titre ×5, le véhicule ×2, les informations repérées ×1,5 et le contenu ×1.
Conséquence : la base occupe **plus du double du volume du texte collecté** (texte d'origine, texte indexé et index).

Un message déjà présent (même empreinte dans le même sujet) est ignoré grâce à la contrainte `UNIQUE(thread_id, hash)`.

### 4.4 Mots approchants et fautes de frappe

Après chaque MAJ, le vocabulaire de l'index (mots de 4 à 24 lettres, avec le nombre de messages qui les contiennent)
est copié dans `vocab`, et chaque mot est découpé en **trigrammes** dans `vocab_tri`. À la recherche, un mot saisi est
comparé aux mots de la base qui partagent assez de trigrammes, puis la distance d'édition est calculée (1 faute pour
les mots de 6 lettres ou moins, 2 au-delà). Un mot déjà présent dans la base n'est complété que par des formes
nettement plus fréquentes que lui.

### 4.5 Le cache de traduction

Chaque traduction obtenue d'un service est rangée dans `translations`. La même requête ne repart pas sur Internet : la
recherche suivante est instantanée et fonctionne hors connexion pour les termes déjà traduits.

### 4.6 Plusieurs postes sur un disque réseau

| Mesure | Pourquoi |
|---|---|
| `journal_mode = DELETE` (pas de WAL) | Le mode WAL repose sur de la mémoire partagée, impossible entre deux ordinateurs |
| `synchronous = FULL` | Écriture sûre même en cas de coupure |
| `busy_timeout = 60 s` | Un poste qui trouve la base occupée attend au lieu d'échouer |
| `foreign_keys = ON` | Intégrité des liens entre tables |
| Transactions courtes, `BEGIN IMMEDIATE` | Le verrou d'écriture est pris d'emblée et gardé le moins longtemps possible ; un verrou interne au processus évite que deux fils du programme se disputent |
| Une connexion par fil d'exécution | Pas de connexion partagée entre fils |
| Verrou applicatif « MAJ en cours » (`app_lock`) | **Une seule MAJ à la fois sur toute la base**, quel que soit le poste |

**Le verrou de MAJ.** Quand on clique sur MAJ, le poste inscrit dans `app_lock` son identifiant et son nom. Il le
rafraîchit toutes les 30 secondes. Si un autre poste tente une MAJ pendant ce temps, il est refusé avec le message
« Une mise à jour est déjà en cours sur le poste « X » ». Un verrou sans battement depuis **180 secondes** (poste
planté ou réseau coupé) est considéré comme périmé et peut être repris. Le verrou est libéré à la fin de la MAJ et à
la fermeture du programme.

**Lecture.** Tous les postes peuvent chercher en même temps, y compris pendant la MAJ d'un autre poste, avec de
brèves attentes au moment où l'écrivain valide ses écritures (le mode WAL, qui les évite, est impossible sur un
réseau).

**Disque indisponible.** Si le dossier réseau ne répond plus, l'interface affiche un bandeau avec un bouton
**Réessayer** ; le programme ne plante pas.

**Précaution.** SQLite sur un partage réseau dépend du verrouillage de fichiers du serveur. Cela fonctionne en usage
normal (beaucoup de lecteurs, un seul écrivain). À éviter : un dossier synchronisé par un service d'hébergement de
fichiers (OneDrive, Dropbox…), et un partage dont le verrouillage est mal configuré.

### 4.7 Choisir, déplacer, copier le dossier des données

Le bouton **Données** de l'application propose quatre actions :

| Action | Effet |
|---|---|
| Utiliser une base existante | Le dossier doit contenir `autoforum.db` |
| Créer une base neuve | Le dossier doit accepter l'écriture ; la liste des sites est importée |
| Copier la base actuelle | Copie cohérente (`VACUUM INTO` dans un fichier temporaire, puis renommage), même si d'autres postes lisent en même temps |
| Revenir au dossier local | Dossier par défaut du poste |

Ces actions sont refusées pendant une MAJ. Le dossier est vérifié **sans laisser de trace** (existence, droit
d'écriture, base présente) ; pour une lettre de lecteur réseau, l'application propose le chemin complet
`\\serveur\partage\…`, plus fiable. Le choix est mémorisé dans `config.json`.

### 4.8 Intégrité, sauvegarde

- Toute écriture est une **transaction** : tout est enregistré, ou rien (annulation en cas d'erreur).
- Le dédoublonnage (empreinte) rend la collecte **répétable** sans créer de doublons.
- Il n'y a **pas de sauvegarde automatique** ni de contrôle d'intégrité automatique (`PRAGMA integrity_check`).
  Recommandation : copier `autoforum.db` régulièrement, hors MAJ.

### 4.9 Consulter la base à la main

Avec un outil comme *DB Browser for SQLite*, ouvrir le fichier **en lecture seule** (et pas pendant une MAJ).

```sql
SELECT name, status, posts_count, last_update FROM sites ORDER BY posts_count DESC LIMIT 10;
SELECT COUNT(*) FROM posts;
```

> La base contient en clair les mots de passe, cookies et clés d'API enregistrés (voir
> [section 6](#6-la-sécurité)) : ne la partagez pas.

### 4.10 Fichiers sur un poste

| Emplacement | Contenu |
|---|---|
| `<dossier des données>\autoforum.db` | **La base** : le seul fichier à sauvegarder |
| `%APPDATA%\AutoForumSearch\config.json` | Chemin du dossier des données choisi |
| `%LOCALAPPDATA%\AutoForumSearch\autoforum.log` | Journal (devient `autoforum.old.log` au-delà de 2 Mo) |
| `%LOCALAPPDATA%\AutoForumSearch\instance.json` | Port et processus de l'instance en cours |
| `%LOCALAPPDATA%\AutoForumSearch\data\` | Dossier des données par défaut, tant qu'on n'en choisit pas un autre |
| `%LOCALAPPDATA%\Programs\AutoForumSearch\` | Programme et désinstallateur |

---

## 5. La recherche

1. **Analyse de la requête.** Les mots entre guillemets sont une expression exacte ; un mot précédé de `-` est exclu.
   La langue de la requête est détectée.
2. **Découpage en « concepts »**, chacun étant un ensemble d'alternatives :
   - un **véhicule** (marque, modèle, génération comme « Golf 4 »), jamais traduit ;
   - une **expression du glossaire** (« ne démarre pas », « filtre à particules »…) avec ses équivalents dans
     11 langues ;
   - un **code ou une référence** (`P0300`, `1.6`, `EDC16C34`), cherché tel quel ;
   - chaque **mot**, avec sa racine, ses équivalents du glossaire et ses variantes approchées (4.4).
3. **Traduction automatique** de la requête entière et de chaque élément vers les langues les plus présentes dans la
   base (réglage « Nombre max de langues », 6 par défaut), en parallèle, avec un délai de 8 s. En cas d'échec, la
   recherche continue avec le glossaire et la requête d'origine.
4. **Recherche FTS5** : tous les concepts (ET), chaque concept étant l'ensemble de ses alternatives (OU). S'il y a
   plusieurs concepts et peu de résultats, une recherche élargie (OU) ajoute les messages qui en couvrent au moins la
   moitié. 3 000 candidats au plus.
5. **Classement** : couverture des concepts (le plus important), expression exacte, présence dans le titre, mot saisi
   tel quel, score `bm25`, récence (bonus pendant environ 3 ans), même marque, malus pour les « titres seuls ».
6. **Regroupement par sujet**, pagination (25 résultats par page par défaut), extrait le plus pertinent de chaque
   message.
7. **Couleurs** : les informations repérées (3.9) et les mots cherchés sont mis en évidence. Le texte est échappé
   avant d'être coloré (voir section 6).
8. **Traduction des extraits en français** (réglage « Traduire automatiquement les extraits en français », activé
   par défaut ; sinon bouton « Traduire en français » par résultat) : le texte des extraits est envoyé au service de
   traduction, puis mis en cache.

Les filtres de l'interface (site, langue, marque, dates) s'ajoutent à la requête SQL.

---

## 6. La sécurité

### 6.1 Niveau global

Le programme est conçu pour **un usage interne, sur le poste de l'utilisateur ou dans une petite équipe qui partage un
dossier réseau de confiance**. Il n'est **pas** conçu pour être exposé sur Internet ni sur un réseau non maîtrisé : il
n'a pas de système de comptes. Pour cet usage, la protection est bonne côté poste et interface ; **le point faible est
le stockage en clair des secrets dans la base** (6.3).

| Domaine | Niveau | En deux mots |
|---|---|---|
| Exposition réseau de l'application | Bon | Écoute uniquement sur `127.0.0.1` |
| Interface web (attaque depuis une page malveillante) | Bon | Contrôle de l'hôte, en-tête obligatoire pour toute modification, pas de CORS, CSP stricte |
| Contenu venant des forums (hostile par nature) | Bon | Toujours échappé, jamais exécuté |
| Requêtes SQL | Bon | Valeurs paramétrées, noms de colonnes issus de listes fixes |
| Robustesse mémoire | Bon | Rust ; `unsafe` limité à `winapi.rs` ; une erreur interne n'arrête pas le programme |
| **Secrets enregistrés** (mots de passe, cookies, clés d'API) | **À améliorer** | Stockés **en clair** dans la base |
| **Contrôle d'accès** | **À améliorer** | Aucun compte dans l'application : seuls les droits Windows du dossier protègent |
| Vie privée et traduction | Moyen | Les mots cherchés (et les extraits traduits) sont envoyés à un service tiers, désactivable |
| Installation | Moyen | Sans droits d'administrateur (bien), mais non signée numériquement |
| Dépendances | Moyen | Audit du 10/12/2026 : 1 avis (SQLite embarqué), 2 bibliothèques « non maintenues » |

### 6.2 Ce qui protège

**Le serveur local**

- N'écoute que sur **127.0.0.1** (cet ordinateur). Vérifié : la connexion est refusée via l'adresse réseau du poste.
- Refuse toute requête dont l'en-tête `Host` n'est pas `127.0.0.1`, `localhost` ou `::1` (réponse 403) : protection
  contre le *DNS rebinding*, où une page web malveillante ferait pointer son nom de domaine vers votre ordinateur.
- Toute requête qui **modifie** quelque chose (`POST`, `PUT`, `DELETE`) doit porter l'en-tête `X-AFS: 1`, qu'une page
  d'un autre site ne peut pas envoyer (réponse 403 sinon). Les requêtes de pré-vérification CORS (`OPTIONS`) sont
  aussi refusées : aucun autre site ne peut lire ni piloter l'application depuis le navigateur.
- En-têtes sur chaque réponse : `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY`, `Cache-Control: no-store` pour l'API.
- **Politique de sécurité du contenu (CSP)** de la page :
  `default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src
  'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'`. Aucun script ni style « en ligne » n'est
  autorisé, et la page ne peut rien charger ni contacter hors de l'application.
- Corps de requête limité à 32 Mo. Un plantage interne sur une requête est rattrapé : la requête échoue, le
  programme continue.

*Ces contrôles ont été vérifiés en lançant le programme et en envoyant les requêtes correspondantes : hôte étranger →
403, modification sans l'en-tête → 403, pré-vérification CORS → 403, requête légitime acceptée, connexion refusée par
l'adresse réseau du poste.*

**Les contenus des forums (non fiables par nature)**

- Côté serveur, tout texte coloré est d'abord **échappé** (`<`, `>`, `&`, guillemets) puis seulement habillé de balises
  `<span class="hl-…">` produites par le programme. Un test automatique vérifie qu'un message contenant `<b>` reste du
  texte.
- Côté navigateur, les données variables insérées dans la page passent par une fonction d'échappement (`esc()`) ; les
  fragments déjà colorés viennent du serveur, qui les a échappés. Les liens ne sont autorisés que s'ils commencent
  par `http://` ou `https://` (jamais `javascript:`), et s'ouvrent avec `rel="noopener noreferrer"`.
- Les pages téléchargées ne sont **jamais exécutées** : elles sont analysées comme du texte (aucun JavaScript). La
  taille d'une réponse est limitée à 8 Mo, après décompression.

**La base de données**

- Les valeurs sont toujours transmises comme **paramètres** de requêtes. Les rares noms de colonnes construits
  dynamiquement viennent de listes internes fixes (`SITE_FIELDS`). La requête de recherche est transmise comme
  paramètre de `MATCH`, guillemets neutralisés.

**Les secrets**

- L'API de l'application **ne renvoie jamais** un mot de passe ni la valeur des cookies (elle indique seulement
  « enregistré » ou non) ; les clés d'API apparaissent sous la forme `•••` ; l'export de la liste des sites n'inclut ni
  mots de passe ni cookies.
- Aucun message de journal ne contient de secret (recherche dans le code, puis vérification du journal après
  l'enregistrement de secrets de test).

*Vérifié à l'exécution : après avoir enregistré un site avec mot de passe et cookies et une clé DeepL, l'API n'a
renvoyé que « mot de passe enregistré : oui », « cookies : 1 » et `•••`.*

**Le poste et le réseau**

- Les connexions en HTTPS vérifient les certificats (magasin de certificats de Windows) ; aucune option ne désactive
  cette vérification. Une adresse saisie sans protocole est complétée en `https://`.
- Les seules destinations codées dans le programme : les forums de la liste, `api.stackexchange.com`,
  `www.reddit.com`, et les services de traduction (`translate.googleapis.com`, `api.mymemory.translated.net`,
  `api.deepl.com` / `api-free.deepl.com`, ou l'instance LibreTranslate choisie). **Aucune télémétrie, aucune
  vérification de mise à jour, aucun envoi de statistiques.**
- Installation **par utilisateur**, sans droits d'administrateur ; le programme ne tourne pas comme service et n'ouvre
  aucun port vers le réseau.
- **Instance unique** (mutex Windows) : on ne peut pas lancer deux copies sur le même port.
- Rust garantit la sûreté mémoire du code écrit pour ce projet. Les 14 lignes `unsafe` sont toutes dans `winapi.rs`
  (appels à Windows). Les parties en C (SQLite, `ring`) sont des bibliothèques tierces.

### 6.3 Points d'attention

1. **Mots de passe, cookies et clés d'API sont stockés en clair dans la base.** Vérifié : la table `sites` contient
   le mot de passe et les cookies tels que saisis, et `settings` contient les clés de traduction. L'interface ne les
   réaffiche jamais, mais **quiconque peut lire le fichier `autoforum.db` peut les lire**. Sur un disque réseau, les
   droits du dossier sont donc la seule protection.
2. **Aucune authentification dans l'application.** Toute personne qui lance le programme avec accès au dossier des
   données a les mêmes droits : chercher, modifier la liste des sites, lancer une MAJ, supprimer un site.
3. **Poste partagé entre plusieurs sessions Windows** (serveur Bureau à distance par exemple) : la boucle locale
   `127.0.0.1` est commune à toutes les sessions ; un autre utilisateur du même serveur pourrait donc appeler l'API
   locale. Sur un poste personnel, sans objet.
4. **Traduction automatique et vie privée.** Les mots de la recherche, et le texte des extraits quand on les traduit,
   sont envoyés au service choisi : par défaut Google (point d'accès public), puis MyMemory ; DeepL si une clé est
   renseignée ; LibreTranslate si une instance est indiquée. Le texte d'une requête Google est transmis dans
   l'adresse de la requête. Pour que rien ne sorte : dans Réglages > Traduction automatique, choisir le service
   **« Aucune (glossaire intégré uniquement) »** (la recherche garde alors le glossaire embarqué), ou utiliser une
   instance LibreTranslate interne. Le point d'accès public de Google n'est pas une API officielle : il peut changer
   ou être limité.
5. **Redirections et HTTP.** Les redirections sont suivies (10 au plus, comportement standard) sans vérifier que la
   destination reste sur le même site. Une adresse de site explicitement en `http://` reste en HTTP : un mot de passe
   y circulerait en clair, comme dans un navigateur.
6. **Installateur et exécutable non signés numériquement.** Windows SmartScreen peut afficher un avertissement au
   premier lancement. La signature de code est payante et n'a pas été mise en place.
7. **Dépendances.** `cargo audit` (base RustSec, 1 640 avis, 277 paquets analysés le 10 décembre 2026) signale :
   - **1 vulnérabilité, RUSTSEC-2026-0459** (gravité moyenne, 6,8) : le SQLite embarqué (bibliothèque
     `libsqlite3-sys` 0.30.1, SQLite antérieur à 3.54) peut renvoyer de la mémoire non initialisée si le processus
     ouvre une base accompagnée d'un fichier `-wal` forgé. L'exposition est faible ici : le programme n'utilise pas le
     mode WAL, et l'attaque suppose de pouvoir **écrire des fichiers dans le dossier des données** (ce qui donnerait
     de toute façon accès à la base). Correctif : passer à `rusqlite` 0.41 ou plus récent (non fait) ;
   - **2 avertissements « non maintenu »** : `chrono` (utilisé directement) et `fxhash` (via `scraper`), sans faille
     connue.
8. **Données de tiers.** La base contient des messages publics et des pseudonymes d'auteurs : usage interne, à ne pas
   republier ; les conditions d'utilisation de chaque forum s'appliquent (3.3).
9. **Aucun audit de sécurité indépendant** n'a été réalisé, ni test d'intrusion. Ce document décrit les contrôles
   présents dans le code et vérifiés ci-dessus.

### 6.4 Recommandations d'usage

- **Dossier réseau** : n'accorder l'accès qu'aux personnes autorisées (droits du partage et du dossier), jamais à
  « Tout le monde ».
- **Comptes de forum** : créer des comptes dédiés à l'outil, jamais votre mot de passe habituel ; ou préférer les
  **cookies de session**, qui expirent.
- **Sauvegarde** : copier `autoforum.db` régulièrement, hors MAJ.
- Ne pas exposer le port 5180 : pas de redirection de port, pas de tunnel.
- Laisser **« Respecter robots.txt »** activé.
- Ne jamais déposer `autoforum.db`, `config.json` ni le journal dans un dépôt de code ou un courriel. Le fichier
  `.gitignore` du projet exclut déjà `*.db`, `*.log`, `/dist/` et `/target/`.
- Mettre à jour `rusqlite` (voir 6.3, point 7).

---

## 7. Installation et fichiers

**Installateur** (`AutoForumSearch-Setup-2.0.0.exe`, NSIS) :

- installation **par utilisateur** dans `%LOCALAPPDATA%\Programs\AutoForumSearch`, sans administrateur ;
- page **« Vérification du poste »** (exécute `AutoForumSearch.exe --check-system`) : Windows 10 ou 11 en 64 bits,
  navigateur disponible (Edge, Chrome, sinon celui par défaut), connexions locales autorisées, dossiers de
  l'utilisateur modifiables, SQLite avec FTS5, application déjà ouverte, dossier des données déjà enregistré. Un point
  bloquant empêche de continuer ;
- page **dossier des données** : local ou réseau, vérifié par `--check-data-dir`, avec proposition du chemin
  `\\serveur\partage\…` ;
- l'installateur **ne télécharge rien** : tout est dans le fichier ;
- installation silencieuse pour déployer sur plusieurs postes :
  `AutoForumSearch-Setup-2.0.0.exe /S /DATADIR=\\serveur\partage\AutoForum` (ou `/DATADIR=local`, `/NODESKTOP`,
  `/D=dossier`) ; code de retour 2 si le poste est incompatible ;
- le désinstallateur ne supprime **jamais** une base placée sur le réseau et demande s'il faut effacer les réglages
  locaux.

**Au lancement** : l'application démarre un serveur sur `127.0.0.1:5180` (ou le premier port libre parmi les 20
suivants), puis ouvre l'interface dans Edge ou Chrome en mode « application » (fenêtre dédiée, sans barre
d'adresse). Si l'application tourne déjà, le second lancement ouvre simplement une nouvelle fenêtre sur l'instance
existante.

**Fermeture** : l'interface signale sa présence toutes les 20 s et prévient le programme quand on la ferme. Vingt
secondes après la fermeture de la dernière fenêtre, le programme s'arrête, sauf si une MAJ est en cours. Une fenêtre
qui disparaît sans prévenir (plantage du navigateur) est oubliée au bout de 2 min 30 ; si aucune fenêtre ne s'est
jamais connectée, le programme s'arrête après 10 minutes. Le bouton **Quitter** ferme tout de suite et arrête
proprement une éventuelle MAJ.

**Commandes** (`AutoForumSearch.exe`) : `--check-system`, `--check-data-dir CHEMIN`, `--get-data-dir`,
`--set-data-dir CHEMIN|local`, `--quit`, `--port`, `--data-dir`, `--no-browser`, `--no-idle-exit`, `--version`,
`--help`. Variables d'environnement : `AFS_DATA_DIR`, `AFS_CONFIG_DIR`, `AFS_LOCAL_DIR`, `AFS_NO_IDLE_EXIT`,
`AFS_MIN_DELAY` (délai minimal entre requêtes, 0,5 s par défaut), `AFS_BROWSER=default`.

**Réglages par défaut** (menu Réglages, table `settings`) : fournisseur de traduction *automatique*, délai 2 s,
150 pages par site et par MAJ, 8 pages par sujet, 4 sites en parallèle, délai de connexion 25 s, 25 résultats par
page, 6 langues de traduction au plus, respect de `robots.txt` activé.

---

## 8. Tests réalisés

| Test | Résultat |
|---|---|
| 27 tests unitaires (`cargo test --release`) | Réussis : empreintes compatibles avec Python, `robots.txt`, adresses canoniques, formulaire de connexion, dates, échappement HTML, contrôle de l'hôte… |
| Comparaison avec le prototype Python (`tools/difftest/`) : briques de texte | 696 cas (messages réels et simulés) : **0 écart** sur la normalisation, l'index, la langue, les véhicules, les informations repérées et les dates. Écarts acceptés : 3 sur 4 000 recherches de glossaire et 16 sur 9 000 racines (versions différentes du racinisateur), et des repères en double côté Python |
| Comparaison : recherche | 95 requêtes sur 2 bases : résultats, classement, facettes, extraits et détails identiques (seul l'affichage des racines néerlandaises et espagnoles diffère) |
| Comparaison : analyse de pages | 390 analyses (pages réelles téléchargées et faux forums) identiques, sauf la correction volontaire des dates SMF |
| Comparaison : collecte de faux forums | Statistiques identiques par site, sur deux tours de MAJ |
| MAJ de bout en bout sur faux forums | phpBB, XenForo, vBulletin 4, MyBB, SMF, Discourse et un site « protégé » (correctement signalé) ; deux MAJ simultanées refusées ; arrêt et fermeture propres |
| Test de l'API (47 vérifications) | Réussi sur Linux et sur le programme Windows exécuté sous Wine. Ces scripts ne sont **pas** dans le dépôt |
| Interface, pilotée par navigateur automatisé | Réussie : recherche, sites, données, MAJ, panne puis retour du dossier des données |
| Installateur sous Wine | Installation, mise à jour pendant que l'application tourne, désinstallation, assistant page par page, installation silencieuse, base sur un lecteur « réseau » simulé |
| Contrôles de sécurité (6.2) et audit des dépendances | Faits le 10 décembre 2026 |

Les comparaisons avec Python montrent que la version Rust **se comporte comme le prototype** ; elles ne prouvent pas que
l'extraction est correcte sur chacun des forums réels.

**Non vérifié** :

- le programme et l'installateur sur un **vrai Windows** : l'ouverture en mode « application » d'Edge et la conversion
  d'un lecteur réseau mappé en chemin `\\serveur\partage` n'ont été testées que sous Wine ;
- la collecte sur **chacun des ~100 sites réels** : l'environnement de développement n'avait pas accès à la plupart
  d'entre eux. Les profils Invision, Forumactif, Vanilla et WoltLab n'ont pas de page de test ;
- les performances sur une très grosse base (plusieurs millions de messages) ;
- le comportement d'un partage réseau réel avec plusieurs postes écrivant à tour de rôle.

---

## 9. Limites connues

- **Sites protégés** (Cloudflare…), **réservés aux professionnels** ou **sur abonnement** : non collectés (choix de
  conception).
- **Sites dont le contenu est chargé par JavaScript** : illisibles, le programme n'exécute pas de JavaScript.
- **Premiers résultats à contrôler** : après la première MAJ, vérifier les statuts dans le menu Sites et utiliser
  **Tester l'accès** pour chaque site en erreur ou « Aucun contenu reconnu ».
- **Reddit** : refus possible par `robots.txt` (3.8).
- **Dates** : enregistrées en heure locale du poste, sans fuseau horaire.
- **Traduction** : dépend de services gratuits (quotas, pannes). Un fournisseur en erreur est mis de côté 5 minutes et
  le suivant est essayé.
- **Taille de la base** : le texte est stocké deux fois (4.3).
- **Windows uniquement** pour l'installateur, le sélecteur de dossier et l'ouverture de la fenêtre. Une version Linux
  se compile mais sert au développement.
- **Sécurité** : secrets en clair, pas d'authentification, SQLite à mettre à jour (section 6).

**Pistes d'amélioration** :

1. mettre à jour `rusqlite` (0.41 ou plus récent) pour corriger l'avis RUSTSEC-2026-0459 ;
2. chiffrer les mots de passe, cookies et clés d'API avec la protection des données de Windows (DPAPI), ou ne pas les
   stocker dans le dossier partagé ;
3. contrôle d'accès optionnel (mot de passe de l'application, rôles lecture seule / administrateur) ;
4. sauvegarde automatique de la base (`VACUUM INTO` planifié) et contrôle d'intégrité à la demande ;
5. signature numérique de l'installateur ;
6. refuser les redirections vers un autre site ;
7. remplacer `chrono` par une bibliothèque maintenue ;
8. valider les profils Invision, Forumactif, Vanilla et WoltLab sur de vraies pages.

---

## Lexique

| Terme | Sens |
|---|---|
| **Scraping** | Lecture automatique de pages web pour en extraire des données |
| **robots.txt** | Fichier par lequel un site indique ce que les robots ont le droit de lire, et à quelle cadence |
| **SQLite** | Moteur de base de données contenu dans un seul fichier, sans serveur |
| **FTS5** | Extension de SQLite pour la recherche plein texte (index de mots) |
| **bm25** | Formule de classement des résultats selon la rareté et la fréquence des mots |
| **Trigramme** | Groupe de trois lettres consécutives ; sert à retrouver des mots proches (fautes de frappe) |
| **WAL** | Mode de journal rapide de SQLite, inutilisable sur un disque réseau |
| **UNC** | Chemin réseau de la forme `\\serveur\partage\dossier`, plus fiable qu'une lettre de lecteur |
| **CSP** | *Content Security Policy* : liste de ce qu'une page web a le droit de charger et d'exécuter |
| **CSRF / DNS rebinding** | Attaques où une page web malveillante fait agir votre navigateur sur un service local |
| **CORS** | Mécanisme par lequel un site autorise un autre site à lire ses réponses (refusé ici) |
| **DPAPI** | Fonction de Windows qui chiffre des données avec le compte de l'utilisateur |
