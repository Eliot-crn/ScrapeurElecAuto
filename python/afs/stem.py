"""Racinisation (stemming) multilingue via snowballstemmer, avec repli simple s'il est absent."""
import re
from functools import lru_cache

try:
    import snowballstemmer
except ImportError:  # pragma: no cover
    snowballstemmer = None

_SNOWBALL = {
    "fr": "french", "en": "english", "es": "spanish", "it": "italian", "pt": "portuguese",
    "de": "german", "nl": "dutch", "ru": "russian", "ar": "arabic", "tr": "turkish",
    "ro": "romanian", "hu": "hungarian", "el": "greek", "sv": "swedish", "da": "danish",
    "no": "norwegian", "fi": "finnish", "uk": "russian",
}
_STEMMERS = {}

_FALLBACK_SUFFIXES = sorted(
    "s es x aux eaux ment ements ement ation ations ions ion age ages eur eurs euse euses er ers ée ées é és "
    "ing ings ed ers ly ies ción ciones mente zione zioni ção ções ung ungen en e a o i".split(),
    key=len, reverse=True)


def _stemmer(lang):
    name = _SNOWBALL.get(lang)
    if not name or snowballstemmer is None:
        return None
    st = _STEMMERS.get(name)
    if st is None:
        try:
            st = snowballstemmer.stemmer(name)
        except KeyError:
            st = False
        _STEMMERS[name] = st
    return st or None


@lru_cache(maxsize=50000)
def stem(word, lang="fr"):
    """Racine d'un mot déjà normalisé (minuscules, sans accents)."""
    if not word or not re.match(r"^[^\W\d_]+$", word):
        return word
    st = _stemmer(lang)
    if st is not None:
        try:
            return st.stemWord(word)
        except Exception:  # pragma: no cover
            return word
    for suf in _FALLBACK_SUFFIXES:
        if word.endswith(suf) and len(word) - len(suf) >= 4:
            return word[: -len(suf)]
    return word
