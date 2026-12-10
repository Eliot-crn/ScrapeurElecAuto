"""Normalisation de texte : casse, accents, arabe, ligatures ; mots vides multilingues."""
import re
import unicodedata
from functools import lru_cache

_AR_DIACRITICS = re.compile("[ؐ-ًؚ-ٰٟۖ-ۭـ]")
_AR_MAP = str.maketrans({"أ": "ا", "إ": "ا", "آ": "ا", "ٱ": "ا", "ة": "ه", "ى": "ي",
                         "ؤ": "و", "ئ": "ي", "ک": "ك", "ی": "ي"})
_SPECIAL = str.maketrans({"œ": "oe", "Œ": "oe", "æ": "ae", "Æ": "ae", "ß": "ss", "ø": "o",
                          "Ø": "o", "ł": "l", "Ł": "l", "đ": "d", "Đ": "d", "ı": "i",
                          "’": "'", "‘": "'", "´": "'", "`": "'", "ё": "е", "Ё": "е",
                          " ": " "})

WORD_RE = re.compile(r"[^\W_]+", re.UNICODE)


def fold(text):
    """Minuscules + suppression des accents/diacritiques (latin, arabe, cyrillique)."""
    if not text:
        return ""
    s = text.translate(_SPECIAL)
    s = unicodedata.normalize("NFKD", s)
    s = "".join(c for c in s if not unicodedata.combining(c))
    s = s.casefold()
    s = _AR_DIACRITICS.sub("", s).translate(_AR_MAP)
    return s


@lru_cache(maxsize=4096)
def _fold_char(c):
    return fold(c)


def fold_with_map(text):
    """Comme fold(), mais renvoie aussi, pour chaque caractère normalisé, l'index du
    caractère d'origine (pour surligner dans le texte original)."""
    out, idx = [], []
    for i, c in enumerate(text):
        for fc in _fold_char(c):
            out.append(fc)
            idx.append(i)
    return "".join(out), idx


def words(text):
    """Mots normalisés (lettres/chiffres)."""
    return WORD_RE.findall(fold(text))


# Texte UTF-8 décodé par erreur en Windows-1252 par le site lui-même (« oubliÃ© » -> « oublié »)
_CP1252_CONT = "".join(bytes([b]).decode("cp1252", "ignore") for b in range(0x80, 0xC0))
_MOJIBAKE = re.compile("(?:[ÂÃÄÅ][" + re.escape(_CP1252_CONT) + "])|(?:â€[" + re.escape(_CP1252_CONT) + "])|â‚¬")


def fix_mojibake(text):
    if not text or ("Ã" not in text and "Â" not in text and "â€" not in text and "Å" not in text
                    and "Ä" not in text and "â‚" not in text):
        return text

    def rep(m):
        try:
            return m.group(0).encode("cp1252").decode("utf-8")
        except (UnicodeEncodeError, UnicodeDecodeError):
            return m.group(0)
    return _MOJIBAKE.sub(rep, text)


def clean_spaces(text):
    text = fix_mojibake(text)
    text = re.sub(r"[ \t\r\f\v ]+", " ", text or "")
    text = re.sub(r"\n\s*\n\s*\n+", "\n\n", text)
    return text.strip()


_SW = {
    "fr": """a ai aie aient aies ait alors as au aucun aucune aupres auquel aura aurai auraient aurais
        aurait auras aurez auriez aurions aurons auront aussi autre autres aux auxquelles auxquels avaient
        avais avait avant avec avez aviez avions avoir avons ayant ayez ayons bon c ca ce ceci cela celle
        celles celui cependant ces cet cette ceux chaque chez ci comme comment d dans de des deja depuis
        donc dont du elle elles en encore entre es est et etaient etais etait etant ete etes etre eu eue
        eues eumes eurent eus eusse eussent eusses eussiez eussions eut eux fait faites fois font furent
        fus fut ici il ils j je jusqu jusque l la le les leur leurs lors lorsque lui m ma mais me meme
        memes mes moi mon n ne ni non nos notre nous on ont or ou par parce pas peu peut plus pour pourquoi
        qu quand que quel quelle quelles quels qui quoi s sa sans se sera serai seraient serais serait
        seras serez seriez serions serons seront ses si sien son sont sous soyez soyons suis sur t ta te
        tes toi ton tous tout toute toutes tres tu un une unes uns vers voici voila vos votre vous y
        bonjour salut merci svp stp aide besoin probleme quelqu quelque""",
    "en": """a about above after again against all am an and any are aren as at be because been before
        being below between both but by can cannot could couldn did didn do does doesn doing don down
        during each few for from further had hadn has hasn have haven having he her here hers herself him
        himself his how i if in into is isn it its itself just let me more most my myself no nor not now
        of off on once only or other ought our ours ourselves out over own same she should shouldn so some
        such than that the their theirs them themselves then there these they this those through to too
        under until up very was wasn we were weren what when where which while who whom why will with
        won would wouldn you your yours yourself yourselves hi hello thanks thank please help anyone got
        get also any""",
    "es": """a al algo algunas algunos ante antes como con contra cual cuando de del desde donde durante
        e el ella ellas ellos en entre era es esa esas ese eso esos esta estaba estas este esto estos fue
        ha han hasta hay la las le les lo los mas me mi mis mucho muy nada ni no nos nosotros o os otra
        otro para pero poco por porque que quien se sea ser si sin sobre son su sus tambien tanto te
        tengo tiene todo todos tu tus un una uno unos y ya yo hola gracias ayuda""",
    "it": """a ad al alla alle anche ancora avere aveva c che chi ci come con contro cosa da dal dalla
        dei del della delle di dove e ed era essere gli ha hanno ho i il in io la le lei lo loro lui ma
        mi mio ne nei nel nella no noi non o per perche piu poi quale quando quello questa questo se sei
        si sia siamo sono su sua sue suo tra tu tutti tutto un una uno vi ciao grazie aiuto""",
    "pt": """a ao aos as ate com como da das de dela dele deles do dos e ela elas ele eles em entre era
        essa esse esta este eu foi ha isso ja la lhe mais mas me mesmo meu minha muito na nao nas nem no
        nos o os ou para pela pelo por qual quando que quem se sem ser seu sua suas tambem te tem um uma
        voce voces ola obrigado ajuda""",
    "de": """aber alle allem allen aller alles als also am an ander andere anderem anderen anderer anderes
        auch auf aus bei bin bis bist da damit dann das dass dein deine dem den der des dich die dies diese
        dieser dieses dir doch dort du durch ein eine einem einen einer eines er es etwas euch euer fur
        gegen hab habe haben hat hatte ich ihr im in ist ja jede jedem jeden jeder jedes jetzt kann kein
        keine man mein meine mich mir mit muss nach nicht nichts noch nun nur ob oder ohne sehr sein seine
        sich sie sind so soll um und uns unser unter vom von vor war waren was weil wenn wer wie wir wird
        wo zu zum zur hallo danke hilfe""",
    "nl": """aan al als bij dan dat de die dit een en er had heb heeft het hij hoe ik in is je kan maar
        me met mij mijn na naar niet nog nu of om ook op over te tot u uit van voor was wat we wel werd
        wij zal ze zich zijn zo""",
    "ru": """а без более бы был была были было быть в вам вас весь во вот все всего всех вы где да даже
        для до его ее если есть еще же за здесь и из или им их к как ко когда кто ли либо мне может мы
        на надо наш не него нее нет ни них но ну о об однако он она они оно от очень по под при с со так
        также такой там те тем то того тоже той только том ты у уже хотя чего чей чем что чтобы чье чья
        эта эти это я привет спасибо помогите""",
    "uk": """і в на з що як але та це не до по за від він вона вони ми ви ти так щоб або є був була""",
    "ar": """في من على الى إلى عن مع هذا هذه ذلك التي الذي ان أن إن كان كانت هو هي لا ما لم لن قد ثم او أو
        كل بعد قبل عند حتى اذا إذا هل يا تم لقد السلام عليكم شكرا اخي أخي الله""",
    "tr": """acaba ama aslında az bazı belki biri birkaç birşey biz bu çok çünkü da daha de defa diye eğer
        en gibi hem hep hepsi her hiç için ile ise kez ki kim mı mu mü nasıl ne neden nerde nerede nereye
        niçin niye o sanki şey siz şu tüm ve veya ya yani merhaba teşekkürler yardım""",
    "pl": """a aby ale bo by byc byl byla bylo czy dla do gdy gdzie i ich ile im ja jak jakie jako je jego
        jej jest jestem juz ktora ktore ktory ma mam mi mnie moze na nad nie nic niz o od on ona one oni
        oraz po pod przez przy sa sie ta tak tam te tego tej to tu ty tylko w we wiec z za ze witam dzieki""",
    "ro": """si in la cu de pe un o este sunt ca care din pentru nu mai sau am ai dar""",
    "hu": """a az es egy hogy nem is meg de csak van mar ez azt mint vagy ha volt""",
    "cs": """a v se na je ze to s z do o k i jak ale by jsem jsou pro tak jako""",
}

STOPWORDS = {lang: set(fold(" ".join(v.split())).split()) for lang, v in _SW.items()}
ALL_STOPWORDS = set().union(*STOPWORDS.values())


def is_stopword(word, lang=None):
    w = fold(word)
    if lang and lang in STOPWORDS:
        return w in STOPWORDS[lang]
    return w in ALL_STOPWORDS


# Article défini et prépositions collées en arabe : « البطارية », « بالكمبيوتر », « للسيارة »
AR_ARTICLE = re.compile(r"(?<![^\W_])(?:[وفبك]?ال|لل)(?=[ء-ي]{3,})")


def index_text(text):
    """Forme indexée d'un texte : fold() + suppression de l'article arabe collé."""
    f = fold(text)
    if any("؀" <= ch <= "ۿ" for ch in f[:2000]) or "ال" in f:
        f = AR_ARTICLE.sub("", f)
    return f
