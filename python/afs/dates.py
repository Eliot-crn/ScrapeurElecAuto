"""Analyse de dates de forums en plusieurs langues (absolues, relatives, horodatages)."""
import re
from datetime import datetime, timedelta, timezone

from dateutil import parser as _dparser

from .textnorm import fold

_EN_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]

_MONTHS_RAW = {
    1: "january jan janvier janv enero ene gennaio gen janeiro januar janner januari styczen stycznia sty "
       "январь января янв січня ocak يناير جانفي januar ianuarie ledna",
    2: "february feb fevrier fevr fev febrero febbraio fevereiro februar februari luty lutego lut "
       "февраль февраля лютого subat فبراير فيفري شباط februarie unora",
    3: "march mar mars marzo marco marz mrz maart mrt marzec marca март марта березня mart مارس اذار marcius martie brezna",
    4: "april apr avril avr abril abr aprile kwiecien kwietnia kwi апрель апреля квітня nisan ابريل افريل نيسان "
       "aprilis aprilie dubna",
    5: "may mai mayo maggio mag maio mei maj maja май мая травня mayis مايو ماي ايار majus kvetna",
    6: "june jun juin junio giugno giu junho juni czerwiec czerwca cze июнь июня червня haziran يونيو جوان حزيران "
       "junius iunie cervna",
    7: "july jul juillet juil julio luglio lug julho juli lipiec lipca lip июль июля липня temmuz يوليو جويليه تموز "
       "julius iulie cervence",
    8: "august aug aout aou agosto ago augustus sierpien sierpnia sie август августа серпня agustos اغسطس اوت "
       "augusztus srpna",
    9: "september sep sept septembre septiembre setiembre settembre set setembro wrzesien wrzesnia wrz "
       "сентябрь сентября сент вересня eylul سبتمبر ايلول szeptember septembrie zari",
    10: "october oct octobre octubre ottobre ott outubro out oktober okt pazdziernik pazdziernika paz "
        "октябрь октября жовтня ekim اكتوبر octombrie rijna",
    11: "november nov novembre noviembre novembro listopad listopada lis ноябрь ноября ноя листопада kasim "
        "نوفمبر noiembrie listopadu",
    12: "december dec decembre diciembre dic dicembre dezembro dez dezember grudzien grudnia gru декабрь "
        "декабря дек грудня aralik ديسمبر decembrie prosince",
}
MONTHS = {}
for _num, _names in _MONTHS_RAW.items():
    for _n in fold(_names).split():
        MONTHS.setdefault(_n, _num)
for _n, _num in (("фев", 2), ("мар", 3), ("апр", 4), ("июн", 6), ("июл", 7), ("авг", 8), ("сен", 9),
                 ("окт", 10)):
    MONTHS.setdefault(fold(_n), _num)
_AR_MULTI = {"كانون الثاني": 1, "تشرين الاول": 10, "تشرين الثاني": 11, "كانون الاول": 12}

_WEEKDAYS = set(fold(
    "monday tuesday wednesday thursday friday saturday sunday mon tue tues wed thu thur thurs fri sat sun "
    "lundi mardi mercredi jeudi vendredi samedi dimanche lun mar mer jeu ven sam dim "
    "lunes martes miercoles jueves viernes sabado domingo lunedi martedi mercoledi giovedi venerdi sabato "
    "domenica segunda terca quarta quinta sexta feira montag dienstag mittwoch donnerstag freitag samstag "
    "sonnabend sonntag понедельник вторник среда четверг пятница суббота воскресенье пн вт ср чт пт сб вс "
    "pazartesi sali carsamba persembe cuma cumartesi pazar poniedzialek wtorek sroda czwartek piatek sobota "
    "niedziela الاثنين الثلاثاء الاربعاء الخميس الجمعه السبت الاحد").split())

_NOISE = re.compile(
    r"\b(?:posted|posts?|written|on|at|le|a|el|il|em|um|op|om|publie|poste|envoye|ecrit|message|reponse|"
    r"reply|replied|date|du|de|del|den|vom|von|alle|ore|в)\b")

_TODAY = re.compile(r"(?:\btoday\b|aujourd'?hui|\bhoy\b|\boggi\b|\bhoje\b|\bheute\b|\bvandaag\b|сегодня|\bbugun\b|"
                    r"\bdzisiaj\b|\bdzis\b|\bastazi\b|\bdnes\b|اليوم)")
_YESTERDAY = re.compile(r"(?:\byesterday\b|\bhier\b|\bayer\b|\bieri\b|\bontem\b|\bgestern\b|\bgisteren\b|вчера|"
                        r"\bwczoraj\b|\btegnap\b|\bvcera\b|امس)")
_BEFORE_YESTERDAY = re.compile(r"(?:avant-?hier|day before yesterday|позавчера|anteayer|vorgestern|l'altro ieri|"
                               r"anteontem|przedwczoraj|اول امس)")
_TIME = re.compile(r"(?<![\d.:])(\d{1,2})\s?(?::|h)\s?(\d{2})(?::(\d{2}))?(?![\d.])\s*(am|pm|a\.m\.|p\.m\.|ص|م)?")
_ISO = re.compile(r"\d{4}-\d{2}-\d{2}(?:[t ]\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:z|[+-]\d{2}:?\d{2})?)?")

_UNITS = [
    ("seconds", r"sec|second|seconde|segundo|secondo|sekunde|секунд|saniye|sekund|ثانيه|ثواني"),
    ("minutes", r"min|minute|minuto|minuta|минут|dakika|دقيقه|دقائق"),
    ("hours", r"h|hr|hour|heure|hora|ora|ore|stunde|час|saat|godzin|ساعه|ساعات"),
    ("days", r"j|d|day|jour|dia|giorn|tag|дн|день|дня|gun|dni|dzien|يوم|ايام"),
    ("weeks", r"w|wk|week|semaine|sem|semana|settiman|woche|недел|hafta|tydzien|tygodni|اسبوع|اسابيع"),
    ("months", r"mo|month|mois|mes|mese|mesi|monat|месяц|ay|miesiac|miesiecy|شهر|اشهر|شهور"),
    ("years", r"y|yr|year|an|annee|ano|anno|anni|jahr|год|лет|yil|rok|lat|سنه|سنوات"),
]
_NUMWORDS = {"a": 1, "an": 1, "one": 1, "un": 1, "une": 1, "una": 1, "uno": 1, "um": 1, "uma": 1,
             "einem": 1, "einer": 1, "ein": 1}
_UNIT_RX = "|".join(f"(?P<{name}>(?:{rx})\\w*)" for name, rx in _UNITS)
_AGO = [
    re.compile(r"(?P<n>\d+|an?|one)\s*(?:" + _UNIT_RX + r")\s+ago\b"),
    re.compile(r"il y a\s+(?P<n>\d+|une?)\s*(?:" + _UNIT_RX + r")"),
    re.compile(r"\bhace\s+(?P<n>\d+|una?)\s*(?:" + _UNIT_RX + r")"),
    re.compile(r"\bha\s+(?P<n>\d+|uma?)\s*(?:" + _UNIT_RX + r")"),
    re.compile(r"(?P<n>\d+|una?)\s*(?:" + _UNIT_RX + r")\s+fa\b"),
    re.compile(r"\bvor\s+(?P<n>\d+|einem|einer)\s*(?:" + _UNIT_RX + r")"),
    re.compile(r"(?P<n>\d+)\s*(?:" + _UNIT_RX + r")\s+(?:назад|once|temu)"),
    re.compile(r"منذ\s+(?P<n>\d+)?\s*(?:" + _UNIT_RX + r")"),
]


def _local_naive(dt):
    if dt.tzinfo is not None:
        dt = dt.astimezone().replace(tzinfo=None)
    return dt


def _apply_time(base_date, s):
    m = _TIME.search(s)
    h = mi = sec = 0
    if m:
        h, mi = int(m.group(1)), int(m.group(2))
        sec = int(m.group(3) or 0)
        ap = (m.group(4) or "").replace(".", "")
        if ap in ("pm", "م") and h < 12:
            h += 12
        elif ap in ("am", "ص") and h == 12:
            h = 0
        if h > 23 or mi > 59:
            h = mi = 0
    return datetime(base_date.year, base_date.month, base_date.day, h, mi, sec)


def _sane(dt, now):
    if dt is None:
        return None
    if dt > now + timedelta(days=1):
        try:
            dt = dt.replace(year=dt.year - 1)
        except ValueError:
            return None
        if dt > now + timedelta(days=1):
            return None
    if dt.year < 1990:
        return None
    return dt


def parse_date(raw, lang=None, now=None, dayfirst=None):
    """Convertit un texte de date de forum en datetime (naïf, heure locale) ou None."""
    if raw is None:
        return None
    now = now or datetime.now()
    if isinstance(raw, datetime):
        return _sane(_local_naive(raw), now)
    if isinstance(raw, (int, float)):
        try:
            v = float(raw)
            if v > 1e12:
                v /= 1000.0
            return _sane(datetime.fromtimestamp(v), now)
        except (OverflowError, OSError, ValueError):
            return None
    s = fold(str(raw)).strip()
    if not s:
        return None
    if re.fullmatch(r"\d{10}(?:\.\d+)?|\d{13}", s):
        return parse_date(float(s), now=now)
    m = _ISO.search(s)
    if m:
        iso = m.group(0).replace("z", "+00:00").replace(" ", "t")
        try:
            return _sane(_local_naive(datetime.fromisoformat(iso.upper())), now)
        except ValueError:
            pass
    # Relatif : aujourd'hui / hier / avant-hier
    if _BEFORE_YESTERDAY.search(s):
        return _apply_time((now - timedelta(days=2)).date(), s)
    if _TODAY.search(s):
        return _apply_time(now.date(), s)
    if _YESTERDAY.search(s):
        return _apply_time((now - timedelta(days=1)).date(), s)
    # Relatif : "il y a 3 jours", "2 hours ago", "hace 5 días"…
    for rx in _AGO:
        m = rx.search(s)
        if m:
            n_raw = m.group("n") or "1"
            n = int(n_raw) if n_raw.isdigit() else _NUMWORDS.get(n_raw, 1)
            for unit, _ in _UNITS:
                if m.group(unit):
                    if unit == "months":
                        return now - timedelta(days=30 * n)
                    if unit == "years":
                        return now - timedelta(days=365 * n)
                    return now - timedelta(**{unit: n})
    # Absolu : remplacer mois étrangers par l'anglais, retirer jours de la semaine
    for ar_name, num in _AR_MULTI.items():
        if ar_name in s:
            s = s.replace(ar_name, f" {_EN_MONTHS[num - 1]} ")
    s = re.sub(r"[«»|•,;()\[\]]", " ", s)
    toks = re.split(r"(\s+)", s)
    out = []
    month_seen = False
    words_only = [t for t in toks if t.strip()]
    for i, t in enumerate(toks):
        w = t.strip().rstrip(".")
        if not w:
            out.append(t)
            continue
        if w in MONTHS and not month_seen:
            # "mar" en tête suivi d'un autre mois = mardi
            others = [x.rstrip(".") for x in words_only if x.rstrip(".") != w and x.rstrip(".") in MONTHS]
            if w in _WEEKDAYS and others:
                continue
            out.append(_EN_MONTHS[MONTHS[w] - 1])
            month_seen = True
            continue
        if w in _WEEKDAYS:
            continue
        out.append(t)
    s2 = "".join(out)
    s2 = _NOISE.sub(" ", s2)
    s2 = re.sub(r"(\d)\s*h\s*(\d{2})", r"\1:\2", s2)          # 14h30 -> 14:30
    s2 = re.sub(r"(\d)(er|e|st|nd|rd|th)\b", r"\1", s2)        # 1er, 2nd…
    s2 = re.sub(r"\s+", " ", s2).strip(" -/.")
    if not re.search(r"\d", s2):
        return None
    if dayfirst is None:
        dayfirst = lang != "en"
    default = datetime(now.year, 1, 1)
    try:
        dt = _dparser.parse(s2, fuzzy=True, dayfirst=dayfirst, default=default)
    except (ValueError, OverflowError, TypeError):
        return None
    # Rejeter un résultat sans année ni mois réel (ex : seulement une heure)
    if not month_seen and not re.search(r"\d{1,2}[/.\-]\d{1,2}[/.\-]\d{2,4}|\d{4}[/.\-]\d{1,2}[/.\-]\d{1,2}", s2):
        return None
    return _sane(_local_naive(dt), now)


def iso(dt):
    return dt.strftime("%Y-%m-%dT%H:%M:%S") if dt else None


def now_iso():
    return datetime.now(timezone.utc).astimezone().replace(tzinfo=None).strftime("%Y-%m-%dT%H:%M:%S")
