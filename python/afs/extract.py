"""Extraction d'informations importantes : véhicule (marque, modèle, moteur, année),
codes défaut, calculateurs, puces mémoire, clés/antidémarrage, outils, références, mesures.
"""
import html
import re
from functools import lru_cache

from .textnorm import fold
from .vehicles_data import ENGINE_CODES, ENGINE_TECH, MAKES_RAW


def _flex(name):
    """« c4 picasso » -> regex tolérant espaces/tirets."""
    parts = re.split(r"[\s\-]+", name.strip())
    return r"[\s\-]?".join(re.escape(p) for p in parts if p)


def _display_model(canon):
    """Forme d'affichage d'un modèle : « grand c4 picasso » -> « Grand C4 Picasso », « i10 », « 320d »."""
    out = []
    for tok in canon.split():
        if tok[:1].isdigit():
            out.append(tok)
        elif re.match(r"^(?:i|ix|id\.)\d", tok):
            out.append(tok)
        elif any(c.isdigit() for c in tok) or len(tok) <= 2:
            out.append(tok.upper())
        else:
            out.append(tok[:1].upper() + tok[1:])
    return " ".join(out)


class _VehicleIndex:
    def __init__(self):
        self.makes = {}
        alias_items = []
        self.model_to_makes = {}   # nom replié -> [(marque, ambigu)]
        self.model_display = {}    # (marque, nom replié) -> affichage canonique
        for make, (aliases, models) in MAKES_RAW.items():
            mods = []
            for m in models.split(","):
                m = m.strip()
                if not m:
                    continue
                amb = m.startswith("?")
                m = m.lstrip("?")
                canon = m
                if "=" in m:
                    m, canon = (x.strip() for x in m.split("=", 1))
                mf = fold(m)
                mods.append((mf, amb))
                self.model_to_makes.setdefault(mf, []).append((make, amb))
                self.model_display[(make, mf)] = _display_model(fold(canon))
            if mods:
                rx = "|".join(_flex(m) for m, _ in sorted(mods, key=lambda x: -len(x[0])))
                model_rx = re.compile(r"(?<![\w])(" + rx + r")(?![\w])")
            else:
                model_rx = None
            self.makes[make] = {"models": mods, "model_rx": model_rx}
            for a in aliases.split(","):
                a = fold(a.strip())
                if a:
                    alias_items.append((a, make))
        alias_items.sort(key=lambda x: -len(x[0]))
        self.alias_to_make = {a: m for a, m in alias_items}
        self.alias_rx = re.compile(r"(?<![\w])(" + "|".join(_flex(a) for a, _ in alias_items) + r")(?![\w])")
        unamb = [m for m, lst in self.model_to_makes.items() if any(not amb for _, amb in lst)]
        unamb.sort(key=len, reverse=True)
        self.unamb_rx = re.compile(r"(?<![\w])(" + "|".join(_flex(m) for m in unamb) + r")(?![\w])")

    def display(self, make, model_folded):
        key = re.sub(r"[\s\-]+", " ", model_folded).strip()
        for k in ((make, model_folded), (make, key)):
            if k in self.model_display:
                return self.model_display[k]
        return _display_model(key)


# Génération / phase après le modèle : « Golf 4 », « Clio III », « Megane 2 », « Golf mk7 », « Corsa D »
_GEN_RX = re.compile(r"^[\s\-]?(mk\s?[1-9]|[1-9](?![\d.,])|iv|v?i{1,3}|v)(?![\w])", re.I)
_GEN_LETTER_RX = re.compile(r"^\s([a-f])(?![\w])")


_VI = None


def _vi():
    global _VI
    if _VI is None:
        _VI = _VehicleIndex()
    return _VI


_TECH_MAKES = {
    "hdi": ["Peugeot", "Citroën", "DS"], "ehdi": ["Peugeot", "Citroën", "DS"], "bluehdi": ["Peugeot", "Citroën", "DS"],
    "thp": ["Peugeot", "Citroën", "DS", "Mini"], "puretech": ["Peugeot", "Citroën", "DS", "Opel"],
    "vti": ["Peugeot", "Citroën"], "dci": ["Renault", "Dacia", "Nissan"], "tce": ["Renault", "Dacia"],
    "tdi": ["Volkswagen", "Audi", "Seat", "Skoda"], "tsi": ["Volkswagen", "Seat", "Skoda"],
    "tfsi": ["Audi", "Volkswagen", "Seat", "Skoda"], "fsi": ["Volkswagen", "Audi", "Seat", "Skoda"],
    "cdti": ["Opel", "Chevrolet"], "cdi": ["Mercedes-Benz", "Smart"], "tdci": ["Ford"],
    "jtd": ["Fiat", "Alfa Romeo", "Lancia"], "jtdm": ["Fiat", "Alfa Romeo"], "multijet": ["Fiat", "Alfa Romeo", "Lancia"],
    "crdi": ["Hyundai", "Kia"], "d4d": ["Toyota"], "ivtec": ["Honda"], "idtec": ["Honda"], "ictdi": ["Honda"],
    "did": ["Mitsubishi"], "skyactiv": ["Mazda"], "ecoboost": ["Ford"], "ecotec": ["Opel", "Chevrolet"],
}

_ENGINE_DISP_RX = re.compile(
    r"(?<![\w.,])([0-9])[.,]([0-9])\s?(?:l\b|litre|liter)?\s?(" + ENGINE_TECH + r")?(?![\w])", re.I)
_ENGINE_TECH_RX = re.compile(r"(?<![\w])(" + ENGINE_TECH + r")(?![\w])", re.I)
_ENGINE_CODE_RX = re.compile(r"(?<![\w])(" + ENGINE_CODES + r")(?![\w])")
_YEAR_RX = re.compile(r"(?<![\w.,/\-])((?:19[89]\d|20[0-3]\d))(?![\w.,]\d)(?!\s?(?:rpm|tr|km|cc|cm3|€|\$|da|dzd|ohm))", re.I)
_STRONG_TECH = re.compile(r"^(?:TDI|TFSI|TSI|FSI|e-?HDI|HDI|BlueHDI|dCi|CDTI|CRDi|CDI|TDCi|JTDm?|MultiJet|M-?Jet|D-?4D|"
                          r"i-?VTEC|VTEC|i-?DTEC|i-?CTDi|DI-?D|DID|TDV6|TDV8|SDV6|VTi|THP|PureTech|TCe|EcoBoost|Ecotec|"
                          r"SKYACTIV(?:-?[DG])?|CRD|SDI|GTI|GTD|T-?Jet|BlueTEC|BlueMotion|16V|8V|V6|V8|GPL|LPG)$", re.I)


def _generation(folded_text, end_pos, make):
    rest = folded_text[end_pos:end_pos + 8]
    m = _GEN_RX.match(rest)
    if m:
        g = m.group(1).replace(" ", "")
        return g.upper() if not g.isdigit() else g
    if make == "Opel":
        m = _GEN_LETTER_RX.match(rest)
        if m:
            return m.group(1).upper()
    return None


def find_vehicle(text, context=""):
    """Renvoie dict(make, model, engine, year, label) ou None.
    `context` (titre du sujet, catégorie du forum) aide à lever les ambiguïtés."""
    if not text and not context:
        return None
    vi = _vi()
    full = (text or "")
    f, idx = _fold_map(full)
    fctx = fold(context or "")
    makes_in_text = []
    for m in vi.alias_rx.finditer(f):
        makes_in_text.append((m.start(), vi.alias_to_make.get(m.group(1).replace("-", " "), None)
                              or vi.alias_to_make.get(m.group(1))))
    makes_in_text = [(p, mk) for p, mk in makes_in_text if mk]
    ctx_makes = []
    for m in vi.alias_rx.finditer(fctx):
        mk = vi.alias_to_make.get(m.group(1))
        if mk and mk not in ctx_makes:
            ctx_makes.append(mk)
    candidates = []  # (pos, make, model, model_span)
    seen_makes = list(dict.fromkeys([mk for _, mk in makes_in_text] + ctx_makes))
    for mk in seen_makes:
        rx = vi.makes[mk]["model_rx"]
        if rx is None:
            continue
        for m in rx.finditer(f):
            candidates.append((m.start(), mk, m.group(1), (m.start(), m.end())))
    if not candidates:
        for m in vi.unamb_rx.finditer(f):
            model = m.group(1)
            owners = [mk for mk, amb in vi.model_to_makes.get(re.sub(r"[\s\-]+", " ", model), [])
                      or vi.model_to_makes.get(model, []) if not amb]
            if owners:
                candidates.append((m.start(), owners[0], model, (m.start(), m.end())))
    if not candidates:
        # modèle ambigu + technologie moteur caractéristique (ex. « 307 HDi », « 206 1.4 hdi »)
        for t in _ENGINE_TECH_RX.finditer(full):
            key = re.sub(r"[^a-z0-9]", "", fold(t.group(1)))
            mks = _TECH_MAKES.get(key)
            if not mks:
                continue
            window_start = max(0, t.start() - 25)
            window = fold(full[window_start:t.start()])
            for mk in mks:
                rx = vi.makes[mk]["model_rx"]
                if rx is None:
                    continue
                found = list(rx.finditer(window))
                if found:
                    mm = found[-1]
                    candidates.append((window_start + mm.start(), mk, mm.group(1), None))
                    break
            if candidates:
                break
    make = model = None
    pos = None
    if candidates:
        candidates.sort(key=lambda c: c[0])
        pos, make, model_f, span = candidates[0]
        model = vi.display(make, model_f)
        if span and not any(c.isdigit() for c in model.split()[-1]):
            gen = _generation(f, span[1], make)
            if gen:
                model = f"{model} {gen}"
    elif makes_in_text:
        pos, make = makes_in_text[0]
    elif ctx_makes:
        make = ctx_makes[0]
    if not make:
        return None
    # Moteur
    engine = None
    o_pos = idx[pos] if pos is not None and pos < len(idx) else 0
    best = None
    for m in _ENGINE_DISP_RX.finditer(full):
        tech = m.group(3)
        dist = abs(m.start() - o_pos)
        if tech and not _STRONG_TECH.match(tech) and dist > 40:
            continue
        if not tech and dist > 40:
            continue
        score = dist - (100 if tech and _STRONG_TECH.match(tech) else 0)
        if best is None or score < best[0]:
            disp = f"{m.group(1)}.{m.group(2)}"
            label = disp + (" " + _fmt_tech(tech) if tech and _STRONG_TECH.match(tech) else "")
            best = (score, label)
    if best:
        engine = best[1]
    else:
        mc = _ENGINE_CODE_RX.search(full)
        if mc:
            engine = mc.group(1)
        else:
            mt = _ENGINE_TECH_RX.search(full)
            if mt and _STRONG_TECH.match(mt.group(1)):
                engine = _fmt_tech(mt.group(1))
    # Année : proche de la mention du véhicule
    year = None
    best_y = None
    for m in _YEAR_RX.finditer(full):
        y = m.group(1)
        if model and y == str(model):
            continue
        d = abs(m.start() - o_pos)
        if d <= 80 and (best_y is None or d < best_y[0]):
            best_y = (d, y)
    if best_y:
        year = best_y[1]
    parts = [make]
    if model:
        parts.append(model)
    if engine:
        parts.append(engine)
    label = " ".join(parts) + (f" ({year})" if year else "")
    return {"make": make, "model": model, "engine": engine, "year": year, "label": label}


_TECH_CASE = {"hdi": "HDi", "ehdi": "e-HDi", "bluehdi": "BlueHDi", "dci": "dCi", "tdi": "TDI", "tsi": "TSI",
              "tfsi": "TFSI", "fsi": "FSI", "cdti": "CDTi", "cdi": "CDI", "tdci": "TDCi", "crdi": "CRDi",
              "jtd": "JTD", "jtdm": "JTDm", "multijet": "MultiJet", "d4d": "D-4D", "puretech": "PureTech",
              "tce": "TCe", "thp": "THP", "vti": "VTi", "ecoboost": "EcoBoost", "bluetec": "BlueTEC"}


def _fmt_tech(t):
    k = re.sub(r"[^a-z0-9]", "", fold(t))
    return _TECH_CASE.get(k, t.upper() if len(t) <= 4 else t)


def _fold_map(text):
    from .textnorm import fold_with_map
    return fold_with_map(text)


# --------------------------------------------------------------------------------------
# Informations techniques importantes (catégories colorées dans l'interface)
# --------------------------------------------------------------------------------------
_TOOLS_CI = [
    r"K-?TAG", r"KESS\s?(?:V[23]|3)?", r"Kess3", r"MPPS(?:\s?V\d+)?", r"Galletto(?:\s?\d+)?", r"BDM\s?100",
    r"FG\s?Tech", r"FGTech", r"PCM\s?Flash", r"PCMflash", r"CMD\s?Flash", r"Autotuner", r"Magic\s?Motorsport",
    r"Flex\s?Magic", r"Byteshooter", r"Dimsport", r"New\s?Trasdata", r"Trasdata", r"Alientech", r"X-?PROG(?:-?M)?",
    r"VVDI\s?(?:2|Prog|Key\s?Tool|MB|BIM\s?Tool|Mini)?", r"Key\s?Tool\s?(?:Max|Plus)", r"UPA(?:\s?USB)?",
    r"Orange\s?5", r"Carprog", r"R270", r"CG\s?Pro", r"CGDI(?:\s?(?:MB|BMW|Prog))?", r"Autel", r"IM508", r"IM608",
    r"MaxiSys", r"MaxiIM", r"X-?431", r"Thinkdiag", r"DS150E?", r"Autocom", r"WoW\s?Snooper", r"Lexia(?:\s?3)?",
    r"PP2000", r"DiagBox", r"Can\s?Clip", r"DDT4ALL", r"Renolink", r"VCDS", r"VAG-?COM", r"ODIS(?:-?[SE])?",
    r"VAS\s?\d{4}", r"VAS\s?PC", r"Xentry", r"Star\s?Diagnosis", r"SD\s?Connect", r"ISTA(?:\+|-[DP])?", r"INPA",
    r"E-?Sys", r"NCS\s?Expert", r"BimmerCode", r"Techstream", r"GDS2", r"FORScan", r"Tech\s?2", r"MDI\s?2?",
    r"Abrites", r"AVDI", r"Lonsdor(?:\s?K518\w*)?", r"K518\w*", r"Xhorse", r"Zed-?Full", r"Smart\s?Pro",
    r"MVP\s?Pro", r"T-?Code", r"WinOLS", r"ECM\s?Titanium", r"Swiftec", r"TunerPro", r"ECUFlash", r"EcuTek",
    r"HP\s?Tuners", r"EFILive", r"Ross-?Tech", r"OBDeleven", r"ELM\s?327", r"J2534", r"Mongoose", r"Tactrix",
    r"Openport", r"Scanmatik", r"PicoScope", r"Jaltest", r"TEXA(?:\s?IDC\d)?", r"KTS\s?\d{3}", r"mega\s?macs",
    r"Hella\s?Gutmann", r"Topdon", r"Xtool", r"Foxwell", r"ThinkCar", r"iCarsoft", r"OBDStar", r"Yanhua",
    r"(?:Mini\s?)?ACDP", r"Digimaster", r"Carista", r"ECU\s?Safe", r"Immo\s?Universal\s?Decoding", r"Launch\s?X-?431",
    r"CH341A?", r"TL866\w*", r"T48", r"RT809\w*", r"Ktag", r"Kess",
]
_TOOLS_CS = [r"CLIP", r"DAS", r"IDS", r"Tango", r"Launch", r"Delphi", r"Carly", r"Zeus", r"Verus", r"Modis", r"Solus",
             r"Snap-?on", r"Bosch\s?KTS", r"GDS", r"MPM"]

_CATEGORIES = [
    # (catégorie, regex, flags)
    ("dtc", r"(?<![\w-])(?:[PCBU][0-3][0-9A-F]{3}(?:-[0-9A-F]{2})?|DF\d{3}|DTC\s?\d{4,5})(?![\w])", re.I),
    ("dtc", r"\b(?:code|defaut|défaut|fault|error|erreur|fehler)\s(?:VAG\s)?(?P<v>\d{5})(?![\w])", re.I),
    ("ecu", r"(?<![\w])(?:EDC\s?1[5-7][A-Z]{0,3}\d{0,3}(?:\.\d+)?|MED\s?\d{1,2}(?:\.\d+){0,3}|MEV[D]?\s?\d{1,2}(?:\.\d+){0,3}|"
            r"ME\s?\d{1,2}(?:\.\d+){1,3}|ME7\w*|MG1[A-Z]{0,2}\d{0,3}|MD1[A-Z]{0,2}\d{0,3}|SIMOS\s?\d{1,2}(?:\.\d+)?|"
            r"SID\s?\d{3}|SIM\s?\d{3,4}|SIM2K[-\s]?\d+|PCR\s?2\.1|PPD\s?1\.\d|EMS\s?\d{4}|MSD\s?\d{2}|MSV\s?\d{2}|"
            r"DCM\s?\d(?:\.\d+)?[A-Z]?|DDCR|IAW\s?[0-9][0-9A-Z]{1,4}|MJD\s?\d[A-Z0-9]{1,3}|[78]GMF|8GMK|"
            r"MM\s?\d{1,2}[A-Z]{1,3}|DME\s?(?:MS\s?)?\d{1,2}(?:\.\d+)?|DDE\s?\d(?:\.\d+)?|MSS\s?\d{2}|MEVD\s?\d{2}(?:\.\d+)?|"
            r"CRD\s?[23](?:\.\d+)?|ME9(?:\.\d)?|M7\.9\.\d|MP7\.\d|ME17\.\d+(?:\.\d+)?|J34P|S2000|SH705\w*|VD56\.\d|"
            r"MT\s?(?:20U|22\.1|38|60|80|86|92)\w*|E8[37]|E98|E3[89]|E40|E67|E78|E92|T8[37]|T4[23])(?![\w])", 0),
    ("ecu", r"(?<![\w])(?:Bosch|Siemens|Continental|Delphi|Denso|Magneti\s?Marelli|Marelli|Valeo|Sagem|Visteon|Hitachi|"
            r"Kefico|Transtron|Keihin|Lucas|Motorola)\s?(?:EDC|MED|ME|SID|SIM|DCM|IAW|MJD|MT|PCR|EMS)[\w.\-]*", re.I),
    ("part", r"(?<![\w])(?:0\s?2[68]1\s?\d{3}\s?\d{3}|5W[SK]\s?\d{4,5}|A2C\d{8,9}|[0-9][A-Z0-9]{2}\s?9(?:0[67]|1[0-9]|20|37|59|62)"
             r"\s?\d{3}\s?[A-Z]{0,3}|96\d{2}\s?\d{3}\s?\d{2}(?:\s?80)?|8200\s?\d{3}\s?\d{3}|237[0-9]{2}\s?-?\s?[0-9A-Z]{5}|"
             r"28\d{6}|275\d{3}-\d{4}|MB\d{6}-\d{4}|89661-\w{5})(?![\w])", 0),
    ("chip", r"(?<![\w])(?:24C(?:01|02|04|08|16|32|64|128|256|512)[A-Z]?|24LC\d{2,3}|93C(?:46|56|66|76|86)[A-Z]?|"
             r"93LC\d{2}[A-Z]?|M?95(?:010|020|040|080|160|320|640|128|256|512|M01|M02|P08)|M?35080\w*|35160\w*|"
             r"160D0\w*|080D0\w*|TC17\d{2}\w*|TC2\d{2}\w*|TC3\d{2}\w*|SAK-TC\w+|MPC5\d{2,3}\w*|SPC5\d{2,4}\w*|"
             r"MC9S12\w+|S9S12\w+|9S12\w+|MC68HC\w+|68HC\d+\w*|HC(?:08|11|12)\w*|9S08\w+|ST10F\w+|ST10\w+|R5F\w+|"
             r"V850\w*|UPD70F\w+|D70F\w+|M37\d{3}\w*|MB91\w+|MB9\w+|SH7\d{3}\w*|PCF79\d{2}\w*|ATMEGA\d+\w*|"
             r"PIC\d{2}[A-Z]\d+\w*|S12XE\w*|XC2\d{3}\w*|C167\w*|ADuC\w+|0L01Y|1L59W|2M25J|0L15Y|1K79X|5M48H|3K91D|"
             r"912D60|912DG128|912DT128|9S12DG\w+|H8S?/\d+\w*)(?![\w])", re.I),
    ("immo", r"(?<![\w])(?:ID\s?(?:4[0-9]|1[0-3]|33|60|63|70|73|8A|88)|4D\s?(?:6[0-9]|70)|HITAG\s?(?:2|3|PRO|AES)|"
             r"MEGAMOS(?:\s?CRYPTO)?(?:\s?(?:AES|48))?|DST\s?(?:40|80|AES)|EWS\s?[1-4]|CAS\s?[1-4]\+?|KESSY|"
             r"immo\s?(?:off|box|1|2|3|4|5)|code\s?pin|pin\s?code|CS\s?code|SKC|ELV|ESL|transpond(?:eur|er)s?|"
             r"antid[ée]marrage|anti-d[ée]marrage|immobili[sz]er|immobilizador|immobilizzatore|Wegfahrsperre|"
             r"иммобилайзер|immobiliser|IMMO)(?![\w])", re.I),
    ("tool", r"(?<![\w])(?:" + "|".join(_TOOLS_CI) + r")(?![\w])", re.I),
    ("tool", r"(?<![\w])(?:" + "|".join(_TOOLS_CS) + r")(?![\w])", 0),
    ("measure", r"(?<![\w.,])\d+(?:[.,]\d+)?\s?(?:mV|kV|V|mA|A|Ω|ohms?|kΩ|k?ohms|bars?|psi|kPa|hPa|Nm|°C|ms|Hz|kHz|MHz|rpm|"
                r"tr/min|tr\.min|µF|uF|nF|pF)(?![\w])", 0),
]
_COMPILED = [(cat, re.compile(rx, fl)) for cat, rx, fl in _CATEGORIES]

CATEGORY_LABELS = {
    "dtc": "Code défaut", "ecu": "Calculateur", "part": "Référence", "chip": "Puce / mémoire",
    "immo": "Clé / antidémarrage", "tool": "Outil / logiciel", "measure": "Mesure", "vehicle": "Véhicule",
}

_GENERIC_IMMO = re.compile(r"^(?:antid[ée]marrage|anti-d[ée]marrage|immobili[sz]er|immobilizador|immobilizzatore|"
                           r"wegfahrsperre|иммобилайзер|immo|transpond\w*)$", re.I)


def find_spans(text):
    """Liste de (début, fin, catégorie) des informations importantes dans `text`."""
    spans = []
    if not text:
        return spans
    for cat, rx in _COMPILED:
        has_v = "v" in rx.groupindex
        for m in rx.finditer(text):
            s, e = m.span("v") if has_v else m.span()
            if e > s >= 0:
                spans.append((s, e, cat))
    return spans


@lru_cache(maxsize=2048)
def _tags_cached(text):
    out = {}
    for s, e, cat in find_spans(text):
        val = re.sub(r"\s+", " ", text[s:e]).strip()
        if cat == "immo" and _GENERIC_IMMO.match(val):
            continue
        if cat == "measure":
            continue
        key = val.upper() if cat in ("dtc", "ecu", "chip", "part", "immo") else val
        lst = out.setdefault(cat, [])
        if key not in lst and len(lst) < 12:
            lst.append(key)
    return out


def find_tags(text):
    """Dictionnaire catégorie -> valeurs uniques (pour les étiquettes des résultats)."""
    return _tags_cached(text or "")


def vehicle_spans(text, vehicle):
    """Positions des mentions de la marque / du modèle du véhicule détecté."""
    if not vehicle or not text:
        return []
    terms = [t for t in (vehicle.get("make"), vehicle.get("model")) if t]
    vi = _vi()
    for a, mk in vi.alias_to_make.items():
        if mk == vehicle.get("make") and a not in terms:
            terms.append(a)
    spans = []
    f, idx = _fold_map(text)
    for t in terms:
        ft = fold(t)
        if len(ft) < 2:
            continue
        for m in re.finditer(r"(?<![\w])" + _flex(ft) + r"(?![\w])", f):
            s, e = idx[m.start()], idx[m.end() - 1] + 1
            spans.append((s, e, "vehicle"))
    return spans


def render(text, spans, max_len=None):
    """Produit du HTML échappé où chaque caractère reçoit les classes des segments qui le couvrent."""
    if text is None:
        return ""
    if max_len and len(text) > max_len:
        text = text[:max_len]
    n = len(text)
    if not spans:
        return html.escape(text).replace("\n", "<br>")
    bounds = {0, n}
    for s, e, _ in spans:
        if 0 <= s < e <= n:
            bounds.add(s)
            bounds.add(e)
    points = sorted(bounds)
    active = []
    for s, e, c in spans:
        if 0 <= s < e <= n:
            active.append((s, e, c))
    out = []
    for a, b in zip(points, points[1:]):
        classes = sorted({c for s, e, c in active if s <= a and e >= b})
        seg = html.escape(text[a:b]).replace("\n", "<br>")
        if classes:
            out.append('<span class="%s">%s</span>' % (" ".join("hl-" + c for c in classes), seg))
        else:
            out.append(seg)
    return "".join(out)
