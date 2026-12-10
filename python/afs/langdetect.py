"""Détection de langue légère (scripts Unicode + mots vides), sans dépendance."""
import re

from .textnorm import STOPWORDS, WORD_RE, fold

_SCRIPTS = [
    ("ar", re.compile(r"[؀-ۿݐ-ݿﭐ-﷿ﹰ-﻿]")),
    ("ru", re.compile(r"[Ѐ-ӿ]")),
    ("el", re.compile(r"[Ͱ-Ͽ]")),
    ("he", re.compile(r"[֐-׿]")),
    ("zh", re.compile(r"[一-鿿]")),
    ("ja", re.compile(r"[぀-ヿ]")),
    ("ko", re.compile(r"[가-힯]")),
    ("th", re.compile(r"[฀-๿]")),
    ("hi", re.compile(r"[ऀ-ॿ]")),
]
_LATIN = re.compile(r"[A-Za-zÀ-ɏ]")
_UK_CHARS = re.compile(r"[їєіґЇЄІҐ]")
_FA_CHARS = re.compile(r"[پچژگ]")
_LATIN_LANGS = ["fr", "en", "es", "it", "pt", "de", "nl", "pl", "tr", "ro", "hu", "cs"]
# Indices orthographiques forts
_HINTS = {
    "fr": re.compile(r"[àâçèéêëîïôûùœ]|\b(?:est|les|des|une|pas|avec|pour|sur|j'ai|c'est|qu'il)\b", re.I),
    "es": re.compile(r"[ñ¿¡]|\b(?:el|los|las|una|pero|tengo|está)\b", re.I),
    "pt": re.compile(r"[ãõ]|\b(?:não|você|está|uma|com)\b", re.I),
    "de": re.compile(r"[äöüß]|\b(?:und|nicht|ist|ich|das|der|die)\b", re.I),
    "it": re.compile(r"\b(?:il|che|non|della|sono|questo)\b", re.I),
    "pl": re.compile(r"[ąćęłńśźż]", re.I),
    # pas de re.I : avec l'insensibilité à la casse, « İ » et « ı » correspondent aussi à « i » et « I »
    "tr": re.compile(r"[ğışĞŞİ]"),
    "ro": re.compile(r"[ăâîșțşţ]", re.I),
    "hu": re.compile(r"[őű]", re.I),
    "cs": re.compile(r"[ěřůčšž]", re.I),
    "en": re.compile(r"\b(?:the|and|with|this|have|is|it's|i'm|don't)\b", re.I),
}


def detect(text, default=None):
    """Renvoie un code langue ISO 639-1 ('fr', 'en', 'ar'…) ou `default` si incertain."""
    if not text:
        return default
    sample = text[:4000]
    letters = len(_LATIN.findall(sample))
    best_script, best_count = None, 0
    for code, rx in _SCRIPTS:
        n = len(rx.findall(sample))
        if n > best_count:
            best_script, best_count = code, n
    if best_script and best_count >= max(3, letters * 0.6):
        if best_script == "ru" and _UK_CHARS.search(sample):
            return "uk"
        if best_script == "ar" and len(_FA_CHARS.findall(sample)) > 3:
            return "fa"
        return best_script
    toks = WORD_RE.findall(fold(sample))
    if not toks:
        return default
    scores = {}
    for lang in _LATIN_LANGS:
        sw = STOPWORDS.get(lang, set())
        s = sum(1 for t in toks if t in sw)
        hint = _HINTS.get(lang)
        if hint:
            s += 0.5 * min(10, len(hint.findall(sample)))
        scores[lang] = s
    ranked = sorted(scores.items(), key=lambda kv: kv[1], reverse=True)
    top, second = ranked[0], ranked[1]
    if top[1] < 1.5 or (top[1] - second[1]) < 0.75:
        return default if default else (top[0] if top[1] >= 1.5 else None)
    return top[0]
