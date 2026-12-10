# ScrapeurElecAuto — AutoForum Search

Moteur de recherche **local** pour les forums d'électronique et de réparation automobile : l'application collecte
les forums choisis (bouton **MAJ**), les range dans une base SQLite, et permet d'y chercher un mot ou une phrase en
français — la requête est traduite automatiquement dans les langues des forums, et les résultats affichent en couleur
les informations importantes (codes défaut, calculateurs, références, véhicule), avec le site, le lien et la date.

## Contenu du dépôt

| Dossier | Contenu |
|---|---|
| `src/`, `Cargo.toml` | **Version Rust** de l'application (en cours de finalisation, voir ci-dessous). |
| `assets/data/` | Données embarquées : glossaire technique multilingue, marques/modèles de véhicules, langues, liste d'une centaine de forums préchargés. |
| `python/` | Prototype Python/Flask complet et fonctionnel ; référence du portage Rust. `python/FORUMS.md` liste les forums retenus. |
| `tools/difftest/` | Scripts de tests différentiels (même entrée → même sortie en Python et en Rust). |

## État de la version Rust

Fait et validé contre le prototype Python :

- briques de texte : normalisation (casse, accents), détection de langue, racines des mots, dates de forum en
  plusieurs langues, repérage des véhicules et des informations techniques ;
- base SQLite **compatible avec celle du prototype** (une base existante est reprise telle quelle) et conçue pour
  un **dossier data sur un disque réseau** partagé entre plusieurs postes (pas de WAL, verrou de MAJ commun) ;
- recherche multilingue (traduction de la requête, glossaire, mots approchants, filtres, tri) ;
- collecte polie (robots.txt, délai entre requêtes, aucune protection anti-robot contournée) : 11 profils de
  logiciels de forum (phpBB, XenForo, vBulletin 3/4 et 5, MyBB, SMF, Invision, Discourse, Forumactif, Vanilla,
  WoltLab) plus un mode générique, et les API Discourse, Reddit et Stack Exchange ; MAJ de plusieurs sites en
  parallèle, interruptible.

En cours :

- serveur local et interface HTML, avec un bouton pour choisir le **dossier des données** (disque réseau) ;
- installateur Windows qui vérifie les dépendances du poste avant d'installer l'application en local.

## Compiler et tester

```bash
cargo build --release
```

```bash
cargo test --release
```

Pour Windows depuis Linux :

```bash
rustup target add x86_64-pc-windows-gnu
```

```bash
cargo build --release --target x86_64-pc-windows-gnu
```

## Données et confidentialité

La base `autoforum.db` contient les identifiants, mots de passe et cookies saisis pour les forums, **en clair** :
ne partagez pas le dossier des données en dehors des postes autorisés et ne le versionnez pas (le `.gitignore`
exclut les fichiers `*.db`). Respectez les conditions d'utilisation de chaque forum.
