"""Chemins et réglages par défaut."""
import os

from . import __version__

BASE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DATA_DIR = os.environ.get("AFS_DATA_DIR") or os.path.join(BASE_DIR, "data")
DB_PATH = os.environ.get("AFS_DB") or os.path.join(DATA_DIR, "autoforum.db")
SEED_PATH = os.path.join(BASE_DIR, "data", "sites_seed.json")

# User-Agent de navigateur courant + nom de l'outil (transparence vis-à-vis des sites).
DEFAULT_UA = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0 Safari/537.36 AutoForumSearch/" + __version__
)

DEFAULT_SETTINGS = {
    # Traduction : auto (Google puis MyMemory), google, mymemory, libretranslate, deepl, none
    "translation_provider": "auto",
    "libretranslate_url": "",
    "libretranslate_key": "",
    "deepl_key": "",
    # Langues dans lesquelles la requête est traduite : "auto" = langues présentes dans la base
    "query_languages": "auto",
    "max_query_languages": 6,
    "auto_translate_results": True,
    # Scraping
    "delay": 2.0,            # secondes entre deux requêtes sur un même site
    "max_pages": 150,        # pages téléchargées par site et par MAJ
    "max_thread_pages": 8,   # pages lues par sujet (sujets très longs)
    "concurrency": 4,        # nombre de sites traités en parallèle
    "timeout": 25,
    "user_agent": DEFAULT_UA,
    "respect_robots": True,
    "results_per_page": 25,
}

ACCESS_TYPES = {
    "libre": "Libre (aucun compte)",
    "compte": "Compte requis (identifiant / mot de passe)",
    "cookies": "Session navigateur (cookies)",
    "cloudflare": "Protégé anti-robot (Cloudflare…)",
    "abonnement": "Abonnement payant / VIP",
    "pro": "Réservé aux professionnels",
    "invitation": "Sur invitation / parrainage",
    "api": "API publique (Reddit, Stack Exchange…)",
    "autre": "Autre (voir notes)",
}

LANGUAGES = {
    "auto": "Automatique", "fr": "Français", "en": "Anglais", "ar": "Arabe", "es": "Espagnol",
    "pt": "Portugais", "it": "Italien", "de": "Allemand", "nl": "Néerlandais", "ru": "Russe",
    "uk": "Ukrainien", "pl": "Polonais", "tr": "Turc", "ro": "Roumain", "hu": "Hongrois",
    "cs": "Tchèque", "el": "Grec", "bg": "Bulgare", "fa": "Persan", "zh": "Chinois",
}

ENGINES = {
    "auto": "Détection automatique", "xenforo": "XenForo", "vbulletin": "vBulletin",
    "phpbb": "phpBB", "mybb": "MyBB", "ips": "Invision (IPS)", "smf": "SMF",
    "discourse": "Discourse (API)", "forumotion": "Forumactif / Forumotion",
    "vanilla": "Vanilla", "woltlab": "WoltLab", "reddit": "Reddit (API)",
    "stackexchange": "Stack Exchange (API)", "generic": "Générique",
}
