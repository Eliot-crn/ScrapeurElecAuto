"""Moteur de recherche : expansion de la requête (racines, glossaire multilingue, traduction
automatique, fautes de frappe), recherche FTS5, classement, regroupement par sujet, extraits colorés."""
import json
import math
import re
import time
from collections import Counter, defaultdict
from dataclasses import dataclass, field
from datetime import datetime

from . import glossary
from .extract import find_spans, find_vehicle, render, vehicle_spans, _vi
from .langdetect import detect
from .stem import stem
from .textnorm import ALL_STOPWORDS, WORD_RE, fold, fold_with_map, index_text, is_stopword

CANDIDATES = 3000
_AR = re.compile("[ء-ي]")
_CYR = re.compile("[а-яё]")
_ARTICLE_OPT = "(?:[وفبك]?ال|لل)?"
WB = r"(?<![^\W_])"
WE = r"(?![^\W_])"


@dataclass
class Alt:
    text: str            # forme indexée, mots séparés par des espaces
    lang: str = ""
    source: str = "original"   # original | glossaire | traduction | approchant | alias
    mode: str = "exact"        # exact | prefix | phrase

    def fts(self):
        if self.mode == "phrase":
            return '"%s"' % self.text
        if self.mode == "prefix":
            return '"%s"*' % self.text
        return '"%s"' % self.text

    def regex(self, for_original=False):
        toks = self.text.split()
        pre = ""
        if for_original and _AR.search(self.text):
            pre = _ARTICLE_OPT
        if self.mode == "phrase":
            body = r"[\W_]+".join(pre + re.escape(t) for t in toks)
            return WB + body + WE
        if self.mode == "prefix":
            return WB + pre + re.escape(self.text) + r"[^\W_]*"
        return WB + pre + re.escape(self.text) + WE


@dataclass
class Concept:
    label: str
    kind: str = "word"      # word | phrase | code | vehicle
    weight: float = 1.0
    alts: list = field(default_factory=list)
    fuzzy: list = field(default_factory=list)
    glossary: list = field(default_factory=list)

    def add(self, alt):
        if not alt.text:
            return
        for a in self.alts:
            if a.text == alt.text and (a.mode == alt.mode or a.mode == "prefix"):
                return
        self.alts.append(alt)

    def fts(self):
        return "(" + " OR ".join(dict.fromkeys(a.fts() for a in self.alts)) + ")"

    def compiled(self, for_original=False):
        key = "_rx_o" if for_original else "_rx_i"
        rx = getattr(self, key, None)
        if rx is None:
            pats = sorted({a.regex(for_original) for a in self.alts}, key=len, reverse=True)
            rx = re.compile("|".join(pats)) if pats else re.compile(r"(?!x)x")
            setattr(self, key, rx)
        return rx

    def compiled_original(self):
        rx = getattr(self, "_rx_orig", None)
        if rx is None:
            pats = sorted({a.regex() for a in self.alts if a.source in ("original", "alias")}, key=len, reverse=True)
            rx = re.compile("|".join(pats)) if pats else re.compile(r"(?!x)x")
            self._rx_orig = rx
        return rx


def _tokens(text):
    return WORD_RE.findall(index_text(text))


def _word_alts(word, lang, source):
    """Alternatives FTS pour un mot normalisé."""
    alts = []
    if not word:
        return alts
    alts.append(Alt(word, lang, source, "exact"))
    if word.isdigit() or not re.match(r"^[^\W\d_]+$", word):
        return alts
    if _AR.search(word):
        if len(word) >= 4:
            alts.append(Alt(word, lang, source, "prefix"))
        return alts
    if len(word) >= 4:
        st = stem(word, lang or "fr")
        # une racine courte tirée d'un mot long (« partida » -> « part ») attraperait trop de mots
        if len(st) >= 5 or (len(st) == 4 and len(word) - len(st) <= 1):
            alts.append(Alt(st, lang, source, "prefix"))
        else:
            alts.append(Alt(word, lang, source, "prefix"))
    elif len(word) == 3 and not _CYR.search(word):
        alts.append(Alt(word + "s", lang, source, "exact"))
    return alts


def _term_alts(term, lang, source):
    """Alternatives pour un terme (mot ou expression) quelconque."""
    toks = _tokens(term)
    if not toks:
        return []
    if len(toks) == 1:
        return _word_alts(toks[0], lang, source)
    return [Alt(" ".join(toks), lang, source, "phrase")]


def osa_distance(a, b, maxd=3):
    """Distance d'édition (avec transpositions)."""
    if abs(len(a) - len(b)) > maxd:
        return maxd + 1
    prev2 = None
    prev = list(range(len(b) + 1))
    for i in range(1, len(a) + 1):
        cur = [i] + [0] * len(b)
        best = cur[0]
        for j in range(1, len(b) + 1):
            cost = 0 if a[i - 1] == b[j - 1] else 1
            cur[j] = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost)
            if i > 1 and j > 1 and a[i - 1] == b[j - 2] and a[i - 2] == b[j - 1]:
                cur[j] = min(cur[j], prev2[j - 2] + 1)
            best = min(best, cur[j])
        if best > maxd:
            return maxd + 1
        prev2, prev = prev, cur
    return prev[-1]


class SearchEngine:
    def __init__(self, db, translator=None):
        self.db = db
        self.translator = translator

    # ------------------------------------------------------------------ analyse de la requête
    def _fuzzy(self, word, limit=3):
        if len(word) < 4 or not re.match(r"^[^\W\d_]+$", word):
            return []
        row = self.db.query_one("SELECT df FROM vocab WHERE term=?", (word,))
        # mot présent dans la base : on ne propose que des formes nettement plus fréquentes
        min_df = max(2, row["df"] * 5) if row else 1
        maxd = 1 if len(word) <= 6 else 2
        tris = list({f"^{word}$"[i:i + 3] for i in range(len(word))})
        need = max(1, len(tris) - 3 * maxd)
        rows = self.db.query(
            f"SELECT term, COUNT(*) c FROM vocab_tri WHERE tri IN ({','.join('?' * len(tris))}) "
            f"GROUP BY term HAVING c>=? ORDER BY c DESC LIMIT 300", tris + [need])
        cands = []
        for r in rows:
            t = r["term"]
            if t == word or abs(len(t) - len(word)) > maxd:
                continue
            d = osa_distance(word, t, maxd)
            if d <= maxd:
                cands.append((d, t))
        if not cands:
            return []
        dfs = {r["term"]: r["df"] for r in self.db.query(
            f"SELECT term, df FROM vocab WHERE term IN ({','.join('?' * len(cands))})", [t for _, t in cands])}
        cands = [c for c in cands if dfs.get(c[1], 0) >= min_df]
        cands.sort(key=lambda x: (x[0], -dfs.get(x[1], 0)))
        return [t for _, t in cands[:limit]]

    def analyze(self, q, translate=True, fuzzy=True, languages=None):
        """Transforme la requête en concepts (chacun = ensemble d'alternatives multilingues)."""
        info = {"query": q, "translations": {}, "languages": [], "mt_provider": None, "mt_error": "",
                "vehicle": None}
        q = (q or "").strip()
        phrases = re.findall(r'"([^"]+)"', q)
        rest = re.sub(r'"[^"]*"', " ", q)
        excluded = [w[1:] for w in rest.split() if w.startswith("-") and len(w) > 1]
        rest = " ".join(w for w in rest.split() if not (w.startswith("-") and len(w) > 1))
        src = detect(q, default=None) or _glossary_lang(rest) or "fr"
        if src not in glossary.LANG_ORDER and src not in ("uk",):
            src = "fr"
        info["lang"] = src
        concepts = []
        units = []  # (concept, texte à traduire)

        # 1) expressions exactes entre guillemets
        for ph in phrases:
            c = Concept(label=ph, kind="phrase", weight=1.5)
            for a in _term_alts(ph, src, "original"):
                c.add(a)
            if c.alts:
                concepts.append(c)
                units.append((c, ph))

        # 2) véhicule (marque / modèle : jamais traduits, alias multilingues ajoutés)
        folded_rest = fold(rest)
        veh = find_vehicle(rest) if rest else None
        consumed = []
        if veh:
            info["vehicle"] = veh.get("label")
            vi = _vi()
            if veh.get("make"):
                aliases = [a for a, mk in vi.alias_to_make.items() if mk == veh["make"]]
                hit = [a for a in aliases if re.search(WB + re.escape(a).replace(r"\ ", r"[\s\-]?") + WE, folded_rest)]
                if hit:
                    c = Concept(label=veh["make"], kind="vehicle", weight=1.0)
                    for a in aliases:
                        for alt in _term_alts(a, "", "alias"):
                            if alt.mode == "prefix":
                                continue
                            c.add(alt)
                    concepts.append(c)
                    consumed += hit
            if veh.get("model"):
                m, gen = veh["model"], None
                g = re.match(r"^(.*\S)\s+((?:MK)?[1-9]|[IVX]{1,4}|[A-F])$", m)
                if g:
                    m, gen = g.group(1), g.group(2)
                fm = fold(m)
                if gen:
                    # la génération (« Golf 4 », « Clio III ») est un bonus de classement, pas une obligation
                    info["vehicle_gen"] = _gen_variants(fm, gen)
                    gm = re.search(WB + re.escape(fm).replace(r"\ ", r"[\s\-]?") + r"[\s\-]?" +
                                   re.escape(fold(gen)) + WE, folded_rest)
                    if gm:
                        folded_rest = folded_rest[:gm.start()] + " " + fm + " " + folded_rest[gm.end():]
                if re.search(WB + re.escape(fm).replace(r"\ ", r"[\s\-]?") + WE, folded_rest):
                    c = Concept(label=veh["model"], kind="vehicle", weight=1.2)
                    toks = WORD_RE.findall(index_text(fm))
                    if toks:
                        c.add(Alt(" ".join(toks), "", "original", "phrase" if len(toks) > 1 else "exact"))
                        if len(toks) > 1:
                            c.add(Alt("".join(toks), "", "original", "exact"))
                        concepts.append(c)
                        consumed.append(fm)
        for cons in sorted(set(consumed), key=len, reverse=True):
            folded_rest = re.sub(WB + re.escape(cons).replace(r"\ ", r"[\s\-]?") + WE, " ", folded_rest, count=1)

        # 3) expressions du glossaire (« ne démarre pas », « filtre à particules »...)
        for s, e, ci in sorted(glossary.find_phrases(folded_rest), key=lambda x: x[0]):
            label = folded_rest[s:e]
            c = Concept(label=label, kind="phrase", weight=1.3)
            for a in _term_alts(label, src, "original"):
                c.add(a)
            self._add_glossary(c, ci)
            concepts.append(c)
            units.append((c, label))
        for s, e, _ in sorted(glossary.find_phrases(folded_rest), key=lambda x: -x[0]):
            folded_rest = folded_rest[:s] + " " + folded_rest[e:]

        # 4) mots restants
        raw_tokens = re.findall(r"[^\s,;!?()\[\]{}«»\"]+", folded_rest)
        words = []
        for rt in raw_tokens:
            toks = WORD_RE.findall(index_text(rt))
            if not toks:
                continue
            if len(toks) > 1 or any(ch.isdigit() for ch in rt):
                # code / référence / cylindrée : « p0300 », « 1.6 », « edc16c34 »
                c = Concept(label=rt.strip(".:"), kind="code", weight=1.4)
                c.add(Alt(" ".join(toks), "", "original", "phrase" if len(toks) > 1 else "exact"))
                if len(toks) > 1 and all(len(t) <= 4 for t in toks):
                    c.add(Alt("".join(toks), "", "original", "exact"))
                concepts.append(c)
                continue
            words.append(toks[0])
        content_words = [w for w in words if not is_stopword(w)] or words
        for w in content_words:
            c = Concept(label=w, kind="word", weight=1.0)
            for a in _word_alts(w, src, "original"):
                c.add(a)
            for ci in glossary.lookup_word(w, src):
                self._add_glossary(c, ci)
            if fuzzy:
                for t in self._fuzzy(index_text(w)):
                    c.fuzzy.append(t)
                    c.add(Alt(t, src, "approchant", "exact"))
            concepts.append(c)
            units.append((c, w))

        # 5) traduction automatique (requête entière + chaque élément) vers les langues de la base
        langs = [l for l in (languages or []) if l != src]
        info["languages"] = langs
        if translate and self.translator is not None and langs and units:
            items = [q] + [u for _, u in units]
            t0 = time.time()
            res = self.translator.translate_query(items, langs, src=src)
            ok = False
            for lang, tr in res.items():
                if not tr:
                    continue
                ok = True
                if tr[0] and fold(tr[0]) != fold(q):
                    info["translations"][lang] = tr[0]
                for (c, _u), t in zip(units, tr[1:]):
                    if not t:
                        continue
                    toks = _tokens(t)
                    content = [x for x in toks if x not in ALL_STOPWORDS] or toks
                    if not content or (len(toks) == 1 and toks[0] == index_text(_u)):
                        continue
                    if len(toks) == 1 or len(content) == 1:
                        for a in _word_alts(content[0], lang, "traduction"):
                            c.add(a)
                    if len(toks) > 1:
                        c.add(Alt(" ".join(toks), lang, "traduction", "phrase"))
            info["mt_provider"] = "ok" if ok else None
            if not ok:
                info["mt_error"] = (self.translator.last_error or "traduction automatique indisponible")
            info["mt_ms"] = int((time.time() - t0) * 1000)
        for c in concepts:
            if c.kind in ("word", "phrase", "code") and c.label not in phrases:
                c.label = _orig_label(q, c.label)
        return concepts, excluded, info

    def _add_glossary(self, c, ci):
        c.glossary.append(glossary.concept_label(ci))
        for term, lang in glossary.concept_terms(ci):
            for a in _term_alts(term, lang, "glossaire"):
                c.add(a)

    # ------------------------------------------------------------------ recherche
    def _where(self, filters):
        sql, params = [], []
        if filters.get("site"):
            ids = [int(x) for x in str(filters["site"]).split(",") if str(x).strip().isdigit()]
            if ids:
                sql.append(f"p.site_id IN ({','.join('?' * len(ids))})")
                params += ids
        if filters.get("lang"):
            sql.append("p.lang=?")
            params.append(filters["lang"])
        if filters.get("make"):
            sql.append("COALESCE(p.vehicle_make, t.vehicle_make)=?")
            params.append(filters["make"])
        if filters.get("date_from"):
            sql.append("COALESCE(p.posted_at, t.last_post_at)>=?")
            params.append(filters["date_from"])
        if filters.get("date_to"):
            sql.append("COALESCE(p.posted_at, t.last_post_at)<=?")
            params.append(filters["date_to"] + "T23:59:59" if len(filters["date_to"]) == 10 else filters["date_to"])
        return sql, params

    def _fts_rows(self, match, filters, limit, exclude_ids=None):
        where, params = self._where(filters)
        sql = ("SELECT p.id, p.thread_id, p.site_id, p.posted_at, p.lang, p.is_title, "
               "COALESCE(p.vehicle_make, t.vehicle_make) make, t.last_post_at, "
               "bm25(posts_fts, 5.0, 1.0, 2.0, 1.5) AS rank "
               "FROM posts_fts JOIN posts p ON p.id=posts_fts.rowid JOIN threads t ON t.id=p.thread_id "
               "WHERE posts_fts MATCH ?")
        if where:
            sql += " AND " + " AND ".join(where)
        sql += " ORDER BY rank LIMIT ?"
        rows = self.db.query(sql, [match] + params + [limit])
        if exclude_ids:
            rows = [r for r in rows if r["id"] not in exclude_ids]
        return [dict(r) for r in rows]

    def search(self, q, page=1, per_page=25, filters=None, sort="pertinence", translate=True, fuzzy=True,
               languages=None):
        t0 = time.time()
        filters = filters or {}
        q = (q or "").strip()
        if languages is None:
            languages = []
        if not q:
            return self._browse(page, per_page, filters, t0)
        concepts, excluded, info = self.analyze(q, translate=translate, fuzzy=fuzzy, languages=languages)
        concepts = [c for c in concepts if c.alts]
        if not concepts:
            return {"info": info, "results": [], "total_threads": 0, "total_posts": 0, "facets": {},
                    "page": page, "pages": 0, "elapsed_ms": int((time.time() - t0) * 1000)}
        excl = ""
        if excluded:
            ex_alts = []
            for w in excluded:
                ex_alts += [a.fts() for a in _term_alts(w, info["lang"], "original")[:1]]
            if ex_alts:
                excl = " NOT (" + " OR ".join(ex_alts) + ")"
        and_expr = " AND ".join(c.fts() for c in concepts) + excl
        try:
            rows = self._fts_rows(and_expr, filters, CANDIDATES)
        except Exception as e:  # expression FTS invalide (caractères exotiques)
            info["error"] = f"Requête non comprise : {e}"
            rows = []
        full_ids = {r["id"] for r in rows}
        capped = len(rows) >= CANDIDATES
        if len(concepts) >= 2 and len(rows) < 300:
            or_expr = "(" + " OR ".join(c.fts() for c in concepts) + ")" + excl
            try:
                rows += self._fts_rows(or_expr, filters, CANDIDATES, exclude_ids=full_ids)
            except Exception:
                pass
        # coverage / classement
        texts = {}
        ids = [r["id"] for r in rows]
        for i in range(0, len(ids), 500):
            chunk = ids[i:i + 500]
            for r in self.db.query(f"SELECT rowid, title, content FROM posts_fts WHERE rowid IN "
                                   f"({','.join('?' * len(chunk))})", chunk):
                texts[r["rowid"]] = (r["title"] or "", r["content"] or "")
        total_w = sum(c.weight for c in concepts)
        q_phrase = " ".join(_tokens(q.replace('"', " ")))
        phrase_rx = []
        if len(q_phrase.split()) >= 2:
            phrase_rx.append(re.compile(WB + r"[\W_]+".join(map(re.escape, q_phrase.split())) + WE))
        for gv in info.get("vehicle_gen") or []:
            phrase_rx.append(re.compile(WB + r"[\W_]*".join(map(re.escape, gv.split())) + WE))
        for lang, tr in info["translations"].items():
            tt = _tokens(tr)
            if len(tt) >= 2:
                phrase_rx.append(re.compile(WB + r"[\W_]+".join(map(re.escape, tt)) + WE))
        max_r = max([-r["rank"] for r in rows] + [1e-9])
        now = datetime.now()
        qmake = None
        if info.get("vehicle"):
            qmake = next((c.label for c in concepts if c.kind == "vehicle"), None)
        scored = []
        for r in rows:
            title, content = texts.get(r["id"], ("", ""))
            matched, tmatched, omatched = [], 0.0, 0.0
            for ci, c in enumerate(concepts):
                rx = c.compiled()
                in_t = bool(rx.search(title))
                if in_t or rx.search(content):
                    matched.append(ci)
                    if in_t:
                        tmatched += c.weight
                    # bonus quand le mot exact saisi (dans la langue de la requête) est présent
                    orx = c.compiled_original()
                    if orx.search(title) or orx.search(content):
                        omatched += c.weight
            cov = sum(concepts[i].weight for i in matched) / total_w
            if r["id"] not in full_ids and (cov < 0.5 or not matched):
                continue
            if r["id"] in full_ids and len(matched) < len(concepts):
                # correspondance via racine FTS plus large que la regex : on garde mais sans bonus
                cov = max(cov, 0.75)
            bonus = 0.0
            hay = title + "\n" + content
            if any(p.search(hay) for p in phrase_rx):
                bonus += 12
            score = (100 * cov + bonus + 6 * (tmatched / total_w) + 12 * (omatched / total_w)
                     + 10 * ((-r["rank"]) / max_r))
            d = r["posted_at"] or r["last_post_at"]
            if d:
                try:
                    age_days = (now - datetime.fromisoformat(d[:19])).days
                    score += max(0.0, 3.0 - age_days / 365.0)
                except ValueError:
                    pass
            if qmake and r.get("make") == qmake:
                score += 4
            if r["is_title"]:
                score -= 3
            r.update(score=score, coverage=cov, matched=matched)
            scored.append(r)
        return self._assemble(scored, concepts, info, page, per_page, sort, t0, capped, full_ids)

    def _browse(self, page, per_page, filters, t0):
        where, params = self._where(filters)
        sql = ("SELECT p.id, p.thread_id, p.site_id, p.posted_at, p.lang, p.is_title, "
               "COALESCE(p.vehicle_make, t.vehicle_make) make, t.last_post_at FROM posts p "
               "JOIN threads t ON t.id=p.thread_id")
        if where:
            sql += " WHERE " + " AND ".join(where)
        sql += " ORDER BY COALESCE(p.posted_at, t.last_post_at) DESC LIMIT ?"
        rows = [dict(r) for r in self.db.query(sql, params + [CANDIDATES])]
        for r in rows:
            r.update(score=0, coverage=1.0, matched=[])
        info = {"query": "", "translations": {}, "languages": [], "browse": True}
        return self._assemble(rows, [], info, page, per_page, "recent", t0, len(rows) >= CANDIDATES, set())

    def _assemble(self, scored, concepts, info, page, per_page, sort, t0, capped, full_ids):
        groups = defaultdict(list)
        for r in scored:
            groups[r["thread_id"]].append(r)
        threads = []
        for tid, posts in groups.items():
            posts.sort(key=lambda r: -r["score"])
            best = posts[0]
            dates = [p["posted_at"] or p["last_post_at"] for p in posts if p["posted_at"] or p["last_post_at"]]
            threads.append({"thread_id": tid, "score": best["score"] + 2 * math.log1p(len(posts) - 1),
                            "posts": posts, "date": max(dates) if dates else "", "site_id": best["site_id"],
                            "full": any(p["id"] in full_ids for p in posts)})
        if sort == "recent":
            threads.sort(key=lambda t: t["date"] or "", reverse=True)
        elif sort == "ancien":
            threads.sort(key=lambda t: t["date"] or "9999")
        else:
            threads.sort(key=lambda t: -t["score"])
        facets = self._facets(scored)
        total = len(threads)
        pages = max(1, math.ceil(total / per_page)) if total else 0
        page = max(1, min(page, pages or 1))
        sel = threads[(page - 1) * per_page: page * per_page]
        results = self._hydrate(sel, concepts)
        info["concepts"] = [self._concept_info(c) for c in concepts]
        return {"info": info, "results": results, "total_threads": total, "total_posts": len(scored),
                "capped": capped, "facets": facets, "page": page, "pages": pages,
                "elapsed_ms": int((time.time() - t0) * 1000)}

    @staticmethod
    def _concept_info(c):
        by_lang = defaultdict(list)
        for a in c.alts:
            if a.source in ("traduction", "glossaire", "alias") and a.lang:
                txt = a.text + ("…" if a.mode == "prefix" else "")
                if txt not in by_lang[a.lang] and len(by_lang[a.lang]) < 6:
                    by_lang[a.lang].append(txt)
        return {"label": c.label, "kind": c.kind, "fuzzy": c.fuzzy, "glossary": c.glossary,
                "alts": dict(by_lang), "count": len(c.alts)}

    def _facets(self, scored):
        site_c, lang_c, make_c, year_c = Counter(), Counter(), Counter(), Counter()
        seen = set()
        for r in scored:
            if r["thread_id"] in seen:
                continue
            seen.add(r["thread_id"])
            site_c[r["site_id"]] += 1
            if r.get("lang"):
                lang_c[r["lang"]] += 1
            if r.get("make"):
                make_c[r["make"]] += 1
            d = r.get("posted_at") or r.get("last_post_at")
            if d:
                year_c[d[:4]] += 1
        names = {}
        if site_c:
            ids = list(site_c)
            for s in self.db.query(f"SELECT id, name FROM sites WHERE id IN ({','.join('?' * len(ids))})", ids):
                names[s["id"]] = s["name"]
        return {
            "sites": [{"id": k, "name": names.get(k, str(k)), "n": v} for k, v in site_c.most_common(40)],
            "langs": [{"id": k, "n": v} for k, v in lang_c.most_common(20)],
            "makes": [{"id": k, "n": v} for k, v in make_c.most_common(30)],
            "years": [{"id": k, "n": v} for k, v in sorted(year_c.items(), reverse=True)[:30]],
        }

    def _hydrate(self, sel, concepts):
        if not sel:
            return []
        tids = [t["thread_id"] for t in sel]
        trows = {r["id"]: dict(r) for r in self.db.query(
            f"SELECT t.*, s.name site_name, s.url site_url FROM threads t JOIN sites s ON s.id=t.site_id "
            f"WHERE t.id IN ({','.join('?' * len(tids))})", tids)}
        pids = [p["id"] for t in sel for p in t["posts"][:3]]
        prows = {r["id"]: dict(r) for r in self.db.query(
            f"SELECT * FROM posts WHERE id IN ({','.join('?' * len(pids))})", pids)}
        out = []
        for t in sel:
            th = trows.get(t["thread_id"])
            if not th:
                continue
            posts_out = []
            for p in t["posts"][:3]:
                pr = prows.get(p["id"])
                if not pr:
                    continue
                posts_out.append(self._post_view(pr, th, concepts, p))
            title = th["title"] or ""
            tspans = self._query_spans(title, concepts) + find_spans(title)
            veh = None
            for pv in posts_out:
                if pv.get("vehicle") and (not veh or (pv["vehicle"].get("model") and not veh.get("model"))):
                    veh = pv["vehicle"]
            if th.get("vehicle_label") and (not veh or not veh.get("model")):
                veh = {"label": th["vehicle_label"], "make": th["vehicle_make"], "model": th["vehicle_model"],
                       "year": th["vehicle_year"]}
            if veh:
                tspans += vehicle_spans(title, veh)
            out.append({
                "thread_id": th["id"], "title": title, "title_html": render(title, tspans),
                "title_lang": detect(title, default=None) or th["lang"],
                "url": th["url"], "forum": th["forum_name"], "replies": th["replies"],
                "site": {"id": th["site_id"], "name": th["site_name"], "url": th["site_url"]},
                "date": t["date"] or th["last_post_at"] or th["created_at"], "lang": th["lang"] or
                (posts_out[0]["lang"] if posts_out else None), "vehicle": veh, "title_only": bool(th["title_only"]),
                "posts": posts_out, "more_posts": max(0, len(t["posts"]) - 3), "match_full": t["full"],
                "score": round(t["score"], 1),
            })
        return out

    def _query_spans(self, text, concepts):
        if not text or not concepts:
            return []
        f, idx = fold_with_map(text)
        spans = []
        for c in concepts:
            for m in c.compiled(for_original=True).finditer(f):
                if m.end() > m.start():
                    spans.append((idx[m.start()], idx[m.end() - 1] + 1, "q"))
        return spans

    def _post_view(self, pr, th, concepts, scored=None, full=False):
        content = pr["content"] or ""
        if pr["is_title"]:
            content = th["title"] or content
        qspans = self._query_spans(content, concepts)
        if full or len(content) <= 600:
            a, b = 0, len(content)
        else:
            a, b = _best_window(content, qspans, 520)
        excerpt = content[a:b]
        spans = [(s - a, e - a, c) for s, e, c in qspans if s >= a and e <= b]
        spans += find_spans(excerpt)
        veh = None
        if pr.get("vehicle_label"):
            veh = {"label": pr["vehicle_label"], "make": pr["vehicle_make"], "model": pr["vehicle_model"],
                   "year": pr["vehicle_year"]}
        if veh or th.get("vehicle_label"):
            spans += vehicle_spans(excerpt, veh or {"make": th.get("vehicle_make"), "model": th.get("vehicle_model")})
        try:
            tags = json.loads(pr["tags"] or "{}")
        except ValueError:
            tags = {}
        return {
            "id": pr["id"], "url": pr["url"] or th["url"], "author": pr["author"], "date": pr["posted_at"],
            "date_raw": pr["date_raw"], "lang": pr["lang"], "excerpt": excerpt,
            "excerpt_html": ("… " if a > 0 else "") + render(excerpt, spans) + (" …" if b < len(content) else ""),
            "truncated": a > 0 or b < len(content), "vehicle": veh, "tags": tags, "is_title": bool(pr["is_title"]),
            "coverage": round(scored["coverage"], 2) if scored else None,
            "matched": [concepts[i].label for i in (scored or {}).get("matched", [])] if concepts else [],
        }

    def post_detail(self, post_id, q="", languages=None):
        """Message complet, coloré. Les traductions de la requête viennent du cache (déjà faites
        lors de la recherche), d'où `languages`."""
        pr = self.db.query_one("SELECT * FROM posts WHERE id=?", (post_id,))
        if not pr:
            return None
        pr = dict(pr)
        th = dict(self.db.query_one("SELECT t.*, s.name site_name, s.url site_url FROM threads t "
                                    "JOIN sites s ON s.id=t.site_id WHERE t.id=?", (pr["thread_id"],)))
        concepts = []
        if q:
            concepts, _, _ = self.analyze(q, translate=bool(languages), fuzzy=True, languages=languages)
        view = self._post_view(pr, th, concepts, full=True)
        view["thread"] = {"id": th["id"], "title": th["title"], "url": th["url"], "forum": th["forum_name"],
                          "site": {"id": th["site_id"], "name": th["site_name"], "url": th["site_url"]}}
        return view

    def highlight_many(self, texts, q, lang="fr"):
        """HTML coloré de textes écrits en `lang` (traductions françaises d'extraits) : termes de la requête
        (uniquement leurs équivalents dans cette langue, la traduction de la requête venant du cache) + infos."""
        rxs = []
        if q:
            concepts, _, _ = self.analyze(q, translate=True, fuzzy=False, languages=[lang])
            for c in concepts:
                pats = sorted({a.regex(True) for a in c.alts if (a.lang or "") in (lang, "")}, key=len, reverse=True)
                if pats:
                    rxs.append(re.compile("|".join(pats)))
        out = []
        for text in texts:
            text = text or ""
            spans = []
            if rxs:
                f, idx = fold_with_map(text)
                for rx in rxs:
                    for m in rx.finditer(f):
                        if m.end() > m.start():
                            spans.append((idx[m.start()], idx[m.end() - 1] + 1, "q"))
            spans += find_spans(text)
            v = find_vehicle(text)
            if v:
                spans += vehicle_spans(text, v)
            out.append(render(text, spans))
        return out

    def highlight_text(self, text, q):
        return self.highlight_many([text], q)[0]


def _glossary_lang(text):
    """Langue probable d'une requête courte (« check engine light ») d'après les termes du glossaire
    qu'elle contient ; à égalité, le français l'emporte."""
    f = fold(text or "")
    votes = Counter()
    for s, e, ci in glossary.find_phrases(f):
        m = f[s:e]
        for term, lang in glossary.concept_terms(ci):
            if fold(term) == m:
                votes[lang] += 2
    for w in WORD_RE.findall(index_text(f)):
        for ci in glossary.lookup_word(w, "fr"):
            for term, lang in glossary.concept_terms(ci):
                if index_text(fold(term)) == w:
                    votes[lang] += 1
    if not votes:
        return None
    top = max(votes.values())
    if votes.get("fr", 0) == top:
        return "fr"
    return max(votes, key=lambda k: (votes[k], k == "en"))


def _orig_label(q, folded_label):
    """Libellé tel que saisi (« Démarreur » plutôt que la forme repliée « demarreur »)."""
    toks = folded_label.split()
    if not toks:
        return folded_label
    f, idx = fold_with_map(q)
    m = re.search(WB + r"[\W_]*".join(map(re.escape, toks)) + WE, f)
    if m and m.end() > m.start():
        return q[idx[m.start()]: idx[m.end() - 1] + 1]
    return folded_label


_ROMAN = {"1": "i", "2": "ii", "3": "iii", "4": "iv", "5": "v", "6": "vi", "7": "vii", "8": "viii", "9": "ix"}


def _gen_variants(model_folded, gen):
    g = fold(gen).replace("mk", "")
    arabic = g if g.isdigit() else next((k for k, v in _ROMAN.items() if v == g), None)
    out = {f"{model_folded} {fold(gen)}"}
    if arabic:
        out |= {f"{model_folded} {arabic}", f"{model_folded} {_ROMAN[arabic]}", f"{model_folded} mk{arabic}",
                f"{model_folded} mk {arabic}"}
    return sorted(out)


def _best_window(content, spans, width):
    """Fenêtre de texte couvrant le plus de correspondances distinctes."""
    if not spans:
        end = min(len(content), width)
        cut = content.rfind(" ", int(width * 0.8), end)
        return 0, (cut if cut > 0 and end < len(content) else end)
    spans = sorted(spans)
    best, best_score = (spans[0][0], spans[0][1]), -1
    for i, (s, _e, _c) in enumerate(spans):
        start = max(0, s - 90)
        end = start + width
        inside = {(ss, ee) for ss, ee, _ in spans[i:] if ee <= end}
        score = len({content[ss:ee].lower() for ss, ee in inside}) * 10 + len(inside)
        if score > best_score:
            best, best_score = (start, end), score
    a, b = best
    b = min(len(content), b)
    if a > 0:
        sp = content.find(" ", a, a + 30)
        a = sp + 1 if sp > 0 else a
    if b < len(content):
        sp = content.rfind(" ", b - 40, b)
        b = sp if sp > a else b
    return a, b
