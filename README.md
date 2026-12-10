# ScrapeurElecAuto : AutoForum Search

Moteur de recherche **local** pour les forums d'électronique et de réparation automobile. L'application collecte
les forums choisis (bouton **MAJ**) et les range dans une base SQLite. On peut ensuite y chercher un mot ou une phrase
en français : la requête est traduite automatiquement dans les langues des forums. Les résultats affichent en
couleur les informations importantes (codes défaut, calculateurs, références, véhicule), avec le site, le lien et
la date.

Le programme est écrit en **Rust**. Seule l'interface est en HTML : un petit serveur local (127.0.0.1) l'affiche
dans Microsoft Edge, en mode « application » (fenêtre dédiée).

## Installation sous Windows

Lancez `AutoForumSearch-Setup-2.0.0.exe`. L'installation se fait pour l'utilisateur courant (aucun droit
d'administrateur) dans `%LOCALAPPDATA%\Programs\AutoForumSearch`. L'assistant :

1. **vérifie le poste** et affiche un rapport :
   - Windows 10 ou 11, 64 bits ;
   - navigateur pour l'interface (Edge, Chrome, sinon le navigateur par défaut) ;
   - connexions locales autorisées (antivirus, pare-feu) ;
   - dossiers de l'utilisateur modifiables ;
   - moteur SQLite avec recherche plein texte ;
   - application déjà ouverte (elle est fermée proprement) ;
   - accès au dossier des données déjà enregistré.

   Un point bloquant empêche de continuer. Aucun composant supplémentaire n'est nécessaire : le programme est
   autonome (ni Python, ni bibliothèque d'exécution Visual C++) ;
2. propose les raccourcis (Bureau, menu Démarrer) et le dossier d'installation ;
3. demande le **dossier des données** : dossier local, ou dossier partagé sur un **disque réseau**.
   - Le dossier est vérifié : accès, droit d'écriture, base existante.
   - Si l'on indique une lettre de lecteur réseau, l'assistant propose le chemin complet
     `\\serveur\partage\…`.
   - Si le dossier ne contient pas encore de base, une base neuve y est créée.

Installation silencieuse, pour un déploiement sur plusieurs postes :

```bat
AutoForumSearch-Setup-2.0.0.exe /S /DATADIR=\\serveur\partage\AutoForum
```

Options :
- `/DATADIR=local` : utiliser le dossier local de ce poste ;
- `/NODESKTOP` : pas de raccourci sur le Bureau ;
- `/D=dossier` : dossier d'installation (à placer en dernier).

Le code de retour vaut 2 si le poste n'est pas compatible.

La désinstallation se fait depuis Paramètres > Applications. Elle demande s'il faut aussi supprimer les réglages
du poste (par défaut, ils sont conservés). Une base placée sur le réseau n'est jamais supprimée.

## Utilisation

- **Recherche** : la barre principale ne tient compte ni de la casse ni des accents, et cherche aussi les mots
  approchants et les traductions.
- **Sites** : ajoutez des forums (adresse, type d'accès : public, compte, cookies, clé d'API).
- **MAJ** : met à jour la base. Une seule MAJ peut tourner à la fois sur une base partagée ; les autres postes
  en sont informés.
- **Données** : change le dossier des données à tout moment. Le bouton vérifie le dossier, sait copier la base
  actuelle vers un nouveau dossier, en créer une neuve, ou revenir au dossier local. Si le disque réseau est
  déconnecté, un bandeau l'indique avec un bouton « Réessayer ».
- **Quitter** : ferme l'application. Elle se ferme aussi d'elle-même quand plus aucune fenêtre n'est ouverte.

Fichiers sur le poste :
- `%APPDATA%\AutoForumSearch\config.json` : dossier des données choisi ;
- `%LOCALAPPDATA%\AutoForumSearch\autoforum.log` : journal ;
- `%LOCALAPPDATA%\AutoForumSearch\data` : base locale par défaut.

## Contenu du dépôt

| Dossier | Contenu |
|---|---|
| `src/`, `Cargo.toml` | Programme Rust : serveur local, recherche, collecte, base de données, commandes d'installation. |
| `ui/` | Interface HTML/CSS/JS, intégrée à l'exécutable. |
| `res/` | Icône, manifeste et informations de version Windows. |
| `installer/` | Installateur NSIS (`AutoForumSearch.nsi`), scripts de construction, `LISEZMOI.txt` installé avec l'application. |
| `assets/data/` | Données intégrées : glossaire technique multilingue, marques/modèles de véhicules, langues, liste d'une centaine de forums préchargés. |
| `python/` | Prototype Python/Flask d'origine, qui a servi de référence au portage Rust. `python/FORUMS.md` liste les forums retenus. |
| `tools/difftest/` | Tests différentiels : même entrée, même sortie en Python et en Rust. |

## Compiler

Programme seul :

```bash
cargo build --release
```

```bash
cargo test --release
```

Installateur Windows depuis Linux. Prérequis : `rustup target add x86_64-pc-windows-gnu`, et les paquets
`mingw-w64` et `nsis`.

```bash
./installer/build.sh
```

Installateur sous Windows. Prérequis : Rust ([rustup.rs](https://rustup.rs)) et NSIS 3.

```bat
installer\build.bat
```

Dans les deux cas, l'installateur est écrit dans `dist/`. Sous Windows avec MSVC, `.cargo/config.toml` intègre la
bibliothèque d'exécution C à l'exécutable : aucun « Visual C++ Redistributable » n'est requis sur les postes.

Commandes utilisées par l'installateur, utilisables aussi en ligne de commande :
- `--check-system` ;
- `--check-data-dir CHEMIN` ;
- `--get-data-dir` ;
- `--set-data-dir CHEMIN|local` ;
- `--quit`.

Voir `AutoForumSearch.exe --help`.

## Données et confidentialité

La base `autoforum.db` contient **en clair** les identifiants, mots de passe et cookies saisis pour les forums.
- Réservez l'accès au dossier partagé aux personnes qui utilisent l'application.
- Ne transmettez pas ce fichier et ne le versionnez pas : le `.gitignore` exclut les fichiers `*.db`.

La collecte respecte `robots.txt` et un délai entre les requêtes. Elle ne contourne aucune protection anti-robot.
Respectez les conditions d'utilisation de chaque forum.
