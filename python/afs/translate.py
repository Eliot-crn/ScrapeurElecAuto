"""Traduction automatique avec cache SQLite et plusieurs fournisseurs :
Google (point d'accès public « gtx »), MyMemory, LibreTranslate (instance au choix), DeepL (clé API).
En cas d'échec d'un fournisseur, le suivant est essayé ; un fournisseur en erreur est mis en pause."""
import hashlib
import re
import threading
import time
from concurrent.futures import ThreadPoolExecutor

import requests

from .langdetect import detect

GOOGLE_URL = "https://translate.googleapis.com/translate_a/single"
MYMEMORY_URL = "https://api.mymemory.translated.net/get"
DEEPL_TARGETS = {"ar", "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hu", "id", "it", "ja", "ko",
                 "lt", "lv", "nb", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "tr", "uk", "zh"}


class ProviderError(Exception):
    pass


def _key(text, src, tgt):
    return hashlib.sha1(f"{src or 'auto'}|{tgt}|{text}".encode("utf-8", "replace")).hexdigest()


def _chunks(text, limit):
    """Découpe un texte en morceaux <= limit caractères, aux fins de paragraphe/phrase si possible."""
    if len(text) <= limit:
        return [text]
    parts, cur = [], ""
    for piece in re.split(r"(?<=[\n.!?؟。])\s+", text):
        while len(piece) > limit:
            if cur:
                parts.append(cur)
                cur = ""
            parts.append(piece[:limit])
            piece = piece[limit:]
        if len(cur) + len(piece) + 1 > limit:
            if cur:
                parts.append(cur)
            cur = piece
        else:
            cur = (cur + " " + piece) if cur else piece
    if cur:
        parts.append(cur)
    return parts


class Translator:
    def __init__(self, db, settings_fn, user_agent=None):
        self.db = db
        self.settings_fn = settings_fn
        self.session = requests.Session()
        self.session.headers["User-Agent"] = user_agent or "Mozilla/5.0 AutoForumSearch"
        self._paused = {}
        self._lock = threading.Lock()
        self.last_error = ""

    # -------------------------------------------------------------- fournisseurs
    def providers(self):
        s = self.settings_fn()
        choice = s.get("translation_provider", "auto")
        lib = (s.get("libretranslate_url") or "").strip()
        deepl = (s.get("deepl_key") or "").strip()
        if choice == "none":
            return []
        if choice == "google":
            chain = ["google"]
        elif choice == "mymemory":
            chain = ["mymemory"]
        elif choice == "libretranslate":
            chain = ["libretranslate"] if lib else []
        elif choice == "deepl":
            chain = ["deepl"] if deepl else []
        else:
            chain = (["deepl"] if deepl else []) + (["libretranslate"] if lib else []) + ["google", "mymemory"]
        now = time.time()
        return [p for p in chain if self._paused.get(p, 0) < now]

    def _pause(self, provider, seconds, err):
        with self._lock:
            self._paused[provider] = time.time() + seconds
            self.last_error = f"{provider} : {err}"

    def available(self):
        return bool(self.providers())

    def _google(self, texts, src, tgt, timeout):
        out = []
        # plusieurs textes courts envoyés en une requête, séparés par des retours à la ligne
        groups, cur, size = [], [], 0
        for t in texts:
            if cur and (size + len(t) > 1500 or len(cur) >= 40):
                groups.append(cur)
                cur, size = [], 0
            cur.append(t)
            size += len(t) + 1
        if cur:
            groups.append(cur)
        for g in groups:
            if len(g) == 1:
                res = []
                for ch in _chunks(g[0], 1500):
                    res.append(self._google_one(ch, src, tgt, timeout))
                out.append("".join(res) if len(res) == 1 else " ".join(res))
                continue
            joined = "\n".join(t.replace("\n", " ") for t in g)
            res = self._google_one(joined, src, tgt, timeout)
            lines = res.split("\n")
            if len(lines) == len(g):
                out.extend(x.strip() for x in lines)
            else:
                for t in g:
                    out.append(self._google_one(t.replace("\n", " "), src, tgt, timeout))
        return out

    def _google_one(self, text, src, tgt, timeout):
        try:
            r = self.session.get(GOOGLE_URL, params={"client": "gtx", "sl": src or "auto", "tl": tgt,
                                                     "dt": "t", "q": text}, timeout=timeout)
        except requests.RequestException as e:
            raise ProviderError(str(e)) from e
        if r.status_code != 200:
            raise ProviderError(f"HTTP {r.status_code}")
        try:
            data = r.json()
            return "".join(seg[0] for seg in data[0] if seg and seg[0])
        except (ValueError, TypeError, IndexError) as e:
            raise ProviderError("réponse illisible") from e

    def _mymemory(self, texts, src, tgt, timeout):
        out = []
        for t in texts:
            s = src if src and src != "auto" else (detect(t, default="en") or "en")
            if s == tgt:
                out.append(t)
                continue
            res = []
            for ch in _chunks(t, 450):
                try:
                    r = self.session.get(MYMEMORY_URL, params={"q": ch, "langpair": f"{s}|{tgt}"}, timeout=timeout)
                except requests.RequestException as e:
                    raise ProviderError(str(e)) from e
                if r.status_code != 200:
                    raise ProviderError(f"HTTP {r.status_code}")
                try:
                    data = r.json()
                except ValueError as e:
                    raise ProviderError("réponse illisible") from e
                status = data.get("responseStatus")
                txt = (data.get("responseData") or {}).get("translatedText") or ""
                if str(status) != "200" or "MYMEMORY WARNING" in txt or "QUERY LENGTH LIMIT" in txt:
                    raise ProviderError(txt[:120] or f"statut {status}")
                res.append(txt)
            out.append(" ".join(res))
        return out

    def _libretranslate(self, texts, src, tgt, timeout):
        s = self.settings_fn()
        url = s.get("libretranslate_url", "").rstrip("/") + "/translate"
        payload = {"q": texts, "source": src or "auto", "target": tgt, "format": "text"}
        if s.get("libretranslate_key"):
            payload["api_key"] = s["libretranslate_key"]
        try:
            r = self.session.post(url, json=payload, timeout=timeout)
        except requests.RequestException as e:
            raise ProviderError(str(e)) from e
        if r.status_code != 200:
            raise ProviderError(f"HTTP {r.status_code}")
        try:
            res = r.json().get("translatedText")
        except ValueError as e:
            raise ProviderError("réponse illisible") from e
        if isinstance(res, list) and len(res) == len(texts):
            return res
        if isinstance(res, str) and len(texts) == 1:
            return [res]
        raise ProviderError("format de réponse inattendu")

    def _deepl(self, texts, src, tgt, timeout):
        key = self.settings_fn().get("deepl_key", "").strip()
        if tgt not in DEEPL_TARGETS:
            raise ProviderError(f"langue {tgt} non gérée par DeepL")
        host = "https://api-free.deepl.com" if key.endswith(":fx") else "https://api.deepl.com"
        target = {"en": "EN-GB", "pt": "PT-PT"}.get(tgt, tgt.upper())
        data = [("text", t) for t in texts] + [("target_lang", target)]
        if src and src != "auto" and src in DEEPL_TARGETS:
            data.append(("source_lang", src.upper()))
        try:
            r = self.session.post(host + "/v2/translate", data=data,
                                  headers={"Authorization": "DeepL-Auth-Key " + key}, timeout=timeout)
        except requests.RequestException as e:
            raise ProviderError(str(e)) from e
        if r.status_code != 200:
            raise ProviderError(f"HTTP {r.status_code}")
        try:
            tr = r.json()["translations"]
            return [x["text"] for x in tr]
        except (ValueError, KeyError) as e:
            raise ProviderError("réponse illisible") from e

    # -------------------------------------------------------------- API publique
    def translate_many(self, texts, tgt, src="auto", timeout=12, use_cache=True):
        """Traduit une liste de textes. Renvoie (liste de traductions ou None, fournisseur)."""
        results = [None] * len(texts)
        todo = []
        provider_used = "cache"
        for i, t in enumerate(texts):
            t = (t or "").strip()
            if not t:
                results[i] = ""
                continue
            if src and src != "auto" and src == tgt:
                results[i] = t
                continue
            if use_cache and self.db is not None:
                cached, _prov = self.db.get_translation(_key(t, src, tgt))
                if cached is not None:
                    results[i] = cached
                    continue
            todo.append(i)
        if not todo:
            return results, provider_used
        batch = [texts[i].strip() for i in todo]
        for prov in self.providers():
            fn = getattr(self, "_" + prov)
            try:
                out = fn(batch, src, tgt, timeout)
            except ProviderError as e:
                self._pause(prov, 300, e)
                continue
            except Exception as e:  # pragma: no cover - sécurité
                self._pause(prov, 300, e)
                continue
            for i, tr in zip(todo, out):
                results[i] = tr
                if self.db is not None and tr:
                    self.db.put_translation(_key(texts[i].strip(), src, tgt), src, tgt, prov, tr)
            provider_used = prov
            break
        return results, provider_used

    def translate(self, text, tgt, src="auto", timeout=12):
        res, prov = self.translate_many([text], tgt, src, timeout)
        return res[0], prov

    def translate_query(self, items, targets, src="auto", timeout=8):
        """Traduit en parallèle une liste d'éléments (requête entière + mots) vers plusieurs langues.
        Renvoie {langue: [traductions]} (None si indisponible)."""
        out = {}
        targets = [t for t in targets if t and t != src]
        if not targets or not items:
            return out
        with ThreadPoolExecutor(max_workers=min(6, len(targets))) as ex:
            futs = {lang: ex.submit(self.translate_many, items, lang, src, timeout) for lang in targets}
            for lang, f in futs.items():
                try:
                    res, _prov = f.result(timeout=timeout * 3)
                except Exception:
                    res = None
                out[lang] = res
        return out
