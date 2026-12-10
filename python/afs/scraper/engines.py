"""Détection du moteur de forum et extraction : sous-forums, sujets (avec nombre de réponses et date
de dernière activité), messages (auteur, date, contenu), page suivante.

Profils : XenForo 1/2, vBulletin 3/4, vBulletin 5/6, phpBB 2/3 (et thèmes dérivés), MyBB, Invision (IPS),
SMF, Forumactif/Forumotion, Vanilla, WoltLab, Discourse (HTML de secours) + heuristiques génériques."""
import re
from dataclasses import dataclass, field
from datetime import datetime, timezone
from urllib.parse import urlparse

from bs4 import BeautifulSoup

from ..dates import parse_date
from ..textnorm import clean_spaces, fix_mojibake
from .fetcher import clean_url, page_canon


@dataclass
class ThreadLink:
    url: str
    title: str
    replies: int = None
    last_raw: str = ""
    last_date: datetime = None
    sticky: bool = False


@dataclass
class PostData:
    content: str
    author: str = ""
    date_raw: str = ""
    date: datetime = None
    ext_id: str = ""
    url: str = ""


@dataclass
class PageData:
    engine: str = "generic"
    title: str = ""
    breadcrumb: list = field(default_factory=list)
    forums: list = field(default_factory=list)      # [(url, titre)]
    threads: list = field(default_factory=list)     # [ThreadLink]
    posts: list = field(default_factory=list)       # [PostData]
    next_url: str = None
    has_login_form: bool = False


# ------------------------------------------------------------------------------ détection
def detect_engine(html, url=""):
    t = html[:250000]
    gen = ""
    m = re.search(r'<meta[^>]+name=["\']generator["\'][^>]+content=["\']([^"\']+)', t, re.I) or \
        re.search(r'<meta[^>]+content=["\']([^"\']+)["\'][^>]+name=["\']generator', t, re.I)
    if m:
        gen = m.group(1).lower()
    tl = t.lower()
    if "discourse" in gen or "data-discourse-setup" in tl or 'id="data-discourse-setup"' in tl:
        return "discourse"
    if 'id="xf"' in tl or "data-xf-init" in tl or "xenforo" in gen or 'id="xenforo"' in tl or "xenforo.css" in tl:
        return "xenforo"
    if re.search(r"vbulletin\s*[56]", gen) or "js-topic-item" in tl or "b-post__" in tl or "vb5" in tl \
            and "vbulletin" in tl:
        return "vbulletin5"
    if "vbulletin" in gen or "vbulletin_css" in tl or "vbmenu_" in tl or "vb_login_username" in tl or \
            "showthread.php" in tl and "forumdisplay.php" in tl:
        return "vbulletin"
    if "mybb" in gen or "powered by <a href=\"https://mybb.com" in tl or "my_post_key" in tl or \
            "forumdisplay.php?fid=" in tl or "showthread.php?tid=" in tl:
        return "mybb"
    if "invision" in gen or "ipslayout" in tl or "ips4" in tl or "data-ipsquote" in tl or "ipb_var" in tl \
            or "ipsapp" in tl:
        return "ips"
    if "woltlab" in gen or "woltlab-core" in tl or "wcf.language" in tl or "wbbthreadlist" in tl:
        return "woltlab"
    if "vanilla" in gen or "gdn.meta" in tl or "vanilla_" in tl:
        return "vanilla"
    if "forumactif" in tl or "forumotion" in tl or "forumgratuit" in tl or "forum-actif" in tl:
        return "forumotion"
    if "simple machines" in gen or "smf_scripturl" in tl or "simplemachines.org" in tl or \
            re.search(r"index\.php\?(?:topic|board)=\d+", tl):
        return "smf"
    if "phpbb" in gen or "phpbb" in tl or "viewtopic.php" in tl or "viewforum.php" in tl or \
            'class="topictitle"' in tl or 'class="forumlink"' in tl or re.search(r"-[tf]\d+\.html", tl):
        return "phpbb"
    return "generic"


# ------------------------------------------------------------------------------ outils
_NUM = re.compile(r"(\d{1,3}(?:[.,\u00a0\u202f]\d{3})+(?!\d)|\d+(?:[.,]\d+)?)\s*([kKmM])?(?![\w])")


def parse_count(text):
    if text is None:
        return None
    m = _NUM.search(str(text))
    if not m:
        return None
    raw, suf = m.group(1).strip(), (m.group(2) or "").lower()
    if suf:
        try:
            v = float(raw.replace(" ", "").replace(",", "."))
        except ValueError:
            return None
        return int(v * (1000 if suf == "k" else 1000000))
    digits = re.sub(r"[^\d]", "", raw)
    return int(digits) if digits and len(digits) <= 9 else None


def date_from_value(v, textual=True):
    """Date à partir d'une valeur d'attribut : horodatage Unix, ISO 8601 ou texte."""
    if not v:
        return None
    v = str(v).strip()
    if re.fullmatch(r"\d{9,10}", v):
        try:
            return datetime.fromtimestamp(int(v), tz=timezone.utc).astimezone().replace(tzinfo=None)
        except (OverflowError, OSError, ValueError):
            return None
    if re.match(r"\d{4}-\d{2}-\d{2}", v) or textual:
        return parse_date(v)
    return None


def _attr_date(el):
    """Date lisible par machine dans les attributs d'un élément."""
    if el is None or not hasattr(el, "get"):
        return None, ""
    for a in ("datetime", "data-time", "data-timestamp", "data-date", "date", "data-datestring", "data-lastcontent",
              "data-value", "title", "data-short"):
        v = el.get(a)
        if not v:
            continue
        d = date_from_value(v, textual=a in ("title", "data-short", "data-datestring", "data-value", "date",
                                             "data-date"))
        if d:
            return d, str(v).strip()
    return None, ""


def el_date(el, lang=None):
    if el is None:
        return None, ""
    d, raw = _attr_date(el)
    if d:
        return d, raw
    for sub in el.find_all(["time", "abbr", "span"], limit=8):
        d, raw = _attr_date(sub)
        if d:
            return d, raw
    txt = clean_spaces(el.get_text(" "))[:160]
    if txt and not _REGISTERED.search(txt):
        d = parse_date(txt, lang=lang)
        if d:
            return d, txt
    return None, txt


_LOGINISH = re.compile(r"\b(?:mot de passe|password|connexion|se connecter|login|log in|s'inscrire|register|"
                       r"sign in|sign up|passwort|anmelden|contraseña|iniciar sesión|accedi|войти)\b", re.I)

# bloc « profil » de l'auteur : sa date d'inscription n'est pas la date du message
_REGISTERED = re.compile(r"inscription|inscrit|joined|join date|registered|member since|membre depuis|dabei seit|"
                         r"registriert|iscritt|registrad|miembro desde|membro desde|lid sinds|zarejestrowan|"
                         r"do[łl][aą]czy[łl]|üyelik|kayıt tarihi|регистрац|зарегистр|التسجيل|انضم", re.I)


_BLOCK = {"p", "div", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "table", "ul", "ol", "section",
          "article", "dd", "dt", "blockquote", "hr"}
_QUOTE_CLS = re.compile(r"(?:^|[\s_-])(?:quote|bbcode_quote|bbcodeblock--quote|bbcquote|quotecontent|quoteheader|"
                        r"quotemain|ipsquote|bbc_standard_quote|mycode_quote|signature|message-signature|sig|"
                        r"bbcodeblock-expandlink|js-selecttoquoteend|post-signature|signature-container)(?:[\s_-]|$)",
                        re.I)
_SMILEY = re.compile(r"smil|emoji|emot|icon|avatar|rank|star|\.gif$", re.I)


def el_text(el):
    """Texte d'un message : sans citations ni signatures, retours à la ligne conservés."""
    if el is None:
        return ""
    for x in el.find_all(["script", "style", "noscript", "iframe", "svg", "button", "form", "select", "input",
                          "textarea", "object", "embed", "video", "audio"]):
        x.decompose()
    to_remove = []
    for x in el.find_all(True):
        cls = " ".join(x.get("class") or [])
        if (cls and _QUOTE_CLS.search(cls)) or (x.name == "blockquote" and x.find("cite") is not None) or \
                (x.name == "aside" and "quote" in cls):
            to_remove.append(x)
    for x in to_remove:
        if not getattr(x, "decomposed", False):
            x.decompose()
    for img in el.find_all("img"):
        alt = (img.get("alt") or "").strip()
        src = img.get("src") or ""
        if alt and len(alt) > 3 and not _SMILEY.search(src) and not re.fullmatch(r"[:;]\S+[:;]?|\W+", alt):
            img.replace_with(f" {alt} ")
        else:
            img.decompose()
    for br in el.find_all("br"):
        br.replace_with("\n")
    for b in el.find_all(_BLOCK):
        b.insert_before("\n")
        b.insert_after("\n")
    txt = el.get_text("")
    txt = re.sub(r"[ \t\r\f\v\xa0]+", " ", txt)
    txt = re.sub(r" *\n *", "\n", txt)
    txt = re.sub(r"\n{3,}", "\n\n", txt)
    txt = re.sub(r"(?:Click to expand\.\.\.|Cliquez pour agrandir\.\.\.|Cliquez pour développer\.\.\.)", "", txt)
    return fix_mojibake(txt.strip())


def _first(el, selectors):
    for sel in selectors:
        attr = None
        if "@" in sel:
            sel, attr = sel.split("@", 1)
        try:
            found = el.select_one(sel) if sel else el
        except Exception:
            continue
        if found is None:
            continue
        if attr:
            v = found.get(attr)
            if v:
                return found, str(v).strip()
            continue
        return found, None
    return None, None


def _text_of(el, selectors, maxlen=80):
    found, attr_val = _first(el, selectors)
    if attr_val:
        return attr_val[:maxlen]
    if found is not None:
        return clean_spaces(found.get_text(" "))[:maxlen]
    return ""


def _select_all(soup, selectors):
    for sel in selectors:
        try:
            res = soup.select(sel)
        except Exception:
            continue
        if res:
            return res
    return []


# ------------------------------------------------------------------------------ profils
P = {
    "xenforo": {
        "forums": [".node-title a[href]", "a.subNodeLink[href]", ".nodeTitle a[href]", ".node-subNodeFlatList a[href]"],
        "items": [".structItem--thread", "li.discussionListItem"],
        "item_link": [".structItem-title a[href*='threads/']:not(.labelLink)", "h3.title a[href*='threads/']",
                      ".structItem-title a[href]:not(.labelLink)"],
        "item_replies": [".structItem-cell--meta dl.pairs dd", ".stats dl.major dd", ".structItem-minor dd"],
        "item_last": [".structItem-latestDate", ".structItem-cell--latest time", ".lastPost .DateTime",
                      ".lastPostInfo .DateTime"],
        "next": ["a.pageNav-jump--next", ".PageNav a.text[href*='page-']", "link[rel=next]"],
        "posts": ["article.message--post", "article.message[data-author]", "li.message[data-author]",
                  "article.message"],
        "body": [".message-body .bbWrapper", ".message-userContent .bbWrapper", ".bbWrapper",
                 ".messageText", ".message-content"],
        "author": ["@data-author", ".message-name .username", ".userText .username", ".username"],
        "date": ["time.u-dt", ".message-attribution-main time", ".message-attribution time", ".DateTime",
                 "time"],
        "link": [".message-attribution-gadget[href]", "a[href*='/post-']", "a.datePermalink[href]",
                 "a.item.muted.postNumber[href]"],
        "title": ["h1.p-title-value", ".titleBar h1", "h1"],
        "crumbs": [".p-breadcrumbs li a span", ".p-breadcrumbs li a", ".breadcrumb .crumb span", "nav.breadcrumb a"],
    },
    "vbulletin": {
        "forums": ["h2.forumtitle a[href]", ".forumtitle a[href]", "ol.subforumlist a[href]",
                   "a[href*='forumdisplay.php']"],
        "items": ["li.threadbit", "tr:has(a[id^=thread_title_])", "tbody[id^=threadbits] tr"],
        "item_link": ["a.title[href]", "a[id^=thread_title_][href]"],
        "item_replies": [".threadstats li", "a[href*='whoposted']", "td.alt2[title*='Repl']@title",
                         "td[title*='Repl']@title", "td[title*='Rép']@title"],
        "item_last": [".threadlastpost dd:nth-of-type(2)", ".threadlastpost", "td.alt2 div.smallfont",
                      "td:nth-last-of-type(1) div.smallfont"],
        "next": ["a[rel=next]", "span.prev_next a[rel=next]", "link[rel=next]"],
        "posts": ["li.postcontainer", "li.postbitlegacy", "li.postbit", "li[id^=post_]",
                  "table[id^=post]:has(div[id^=post_message_])", "div[id^=edit]:has(div[id^=post_message_])"],
        "body": ["div[id^=post_message_]", "blockquote.postcontent", ".postcontent", ".postbody .content"],
        "author": [".username", "a.bigusername", ".bigusername", ".popupmenu a.username"],
        "date": ["span.date", ".postdate", "td.thead", ".posthead .date"],
        "link": ["a.postcounter[href]", "a[href*='#post'][name]", "a[id^=postcount][href]", "a[href*='showpost.php']"],
        "title": ["span.threadtitle a", "span.threadtitle", "h1", "td.navbar strong", "div.navbar strong"],
        "crumbs": ["#breadcrumb .navbit a", "span.navbar a", "div.navbar a", ".breadcrumb a"],
    },
    "vbulletin5": {
        "forums": ["a.forum-title[href]", "td.cell-forum a[href]", ".subforum-list a[href]",
                   ".forum-list-header a[href]", "a.channel-title[href]"],
        "items": ["tr.topic-item", "li.topic-item", ".js-topic-item"],
        "item_link": ["a.topic-title[href]", "a.js-topic-title[href]"],
        "item_replies": [".posts-count", ".topic-replies-count", ".cell-count .replies", ".cell-count"],
        "item_last": ["@data-lastcontent", ".cell-lastpost .date", ".lastpost-date", ".cell-lastpost .post-date",
                      ".cell-lastpost"],
        "next": ["a.right-arrow[href]:not(.h-disabled)", "a.js-pagenav-next-button[href]", "link[rel=next]"],
        "posts": ["li.b-post", "div.b-post", "li.js-post"],
        "body": [".js-post__content-text", ".b-post__content", ".OLD__post-content", ".post-content"],
        "author": [".b-post__author-name", ".author .username", "[itemprop=author] [itemprop=name]",
                   ".b-userinfo__username", ".author a"],
        "date": ["time[itemprop=dateCreated]", ".b-post__timestamp time", "time", ".b-post__timestamp", ".post-date"],
        "link": ["a.b-post__count[href]", "a.b-post__timestamp[href]", ".b-post__count a[href]"],
        "title": ["h1.main-title", "h1.js-topic-title", ".topic-title h1", "h1"],
        "crumbs": [".breadcrumbs a span", ".breadcrumbs a", "#breadcrumbs a"],
    },
    "phpbb": {
        "forums": ["a.forumtitle[href]", "a.forumlink[href]", "a.forum-title[href]", "h2.forumtitle a[href]",
                   ".forum-name a[href]"],
        "items": ["li.row:has(a.topictitle)", "tr:has(> td a.topictitle)", "dl:has(a.topictitle)",
                  "div.row.viewforum"],
        "item_link": ["a.topictitle[href]"],
        "item_replies": ["dd.posts", "td.posts", "span.postdetails", "td.row2 span.postdetails"],
        "item_last": ["dd.lastpost time", "dd.lastpost span", "dd.lastpost", "td.lastpost", "td:nth-last-of-type(1)"],
        "next": ["li.arrow.next a[href]", "a.arrow-right[href]", "li.next a[href]", "a[rel=next]",
                 ".pagination a.button[rel=next]"],
        "posts": ["div.post:has(div.content)", "div.post:has(.postbody)", "div.row.post", "tr:has(> td span.postbody)",
                  "tr:has(> td div.postbody)", "div.post"],
        "body": ["div.content", "div.postbody div.content", "div.postbody", "span.postbody", "td.postbody",
                 ".post-text", ".postText"],
        "author": [".author .username", ".author .username-coloured", "p.author strong a", ".author strong",
                   "div.auteur a", "div.auteur", "span.auteur", "span.name", ".postprofile dt a", ".username"],
        "date": [".author time", "p.author", "span.date", "div.date", ".postdetails", "td.postdetails", ".post-date"],
        "link": ["p.author a[href*='#p']", "h3 a[href*='#p']", "span.date a[href*='post']", "a[href*='#p'][title]"],
        "title": ["h2.topic-title a", "h2.topic-title", "h1 a", "h1", "h2 a", "h3.first a", "a.maintitle"],
        "crumbs": [".breadcrumbs .crumb a span", ".breadcrumbs a", "li.icon-home a", "a.ariane2", "span.nav a"],
    },
    "mybb": {
        "forums": ["a[href*='forumdisplay.php?fid=']", "td.trow1 strong a[href*='Forum-']", "a[href*='Forum-']"],
        "items": ["tr.inline_row", "tr:has(span[id^=tid_])", "tr:has(a[href*='showthread.php?tid='])"],
        "item_link": ["span[id^=tid_] a[href]", "span.subject_new a[href]", "span.subject_old a[href]",
                      "a[href*='Thread-']", "a[href*='showthread.php?tid=']"],
        "item_replies": ["a[href*='whoposted']", "td:nth-of-type(4)"],
        "item_last": ["span.lastpost", "td:nth-last-of-type(1) span.smalltext", "td:nth-last-of-type(1)"],
        "next": ["a.pagination_next[href]", "link[rel=next]"],
        "posts": ["div.post[id^=post_]", "div.post", "table[id^=post_]"],
        "body": ["div.post_body", "div[id^=pid_]", ".post_content"],
        "author": [".author_information .largetext a", ".post_author .largetext a", ".largetext a", ".author a",
                   ".post_author strong"],
        "date": ["span.post_date span[title]", "span.post_date", ".post_head .smalltext", ".post_date"],
        "link": [".post_head a[href*='pid']", "a[href*='#pid']", "a[href*='pid=']"],
        "title": ["td.thead strong", ".thead h1", "h1", "title"],
        "crumbs": [".navigation a", "#breadcrumb a"],
    },
    "ips": {
        "forums": ["h4.ipsDataItem_title a[href*='/forum/']", ".cForumRow .ipsDataItem_title a[href]",
                   "a[href*='/forum/'][data-ipshover]", ".ipsData__title a[href*='/forum/']",
                   ".cForumTitle a[href]"],
        "items": ["li.ipsDataItem[data-rowid]", "li.ipsDataItem", ".ipsData__item", "li[data-rowid]"],
        "item_link": ["span.ipsType_break a[href*='/topic/']", "h4.ipsDataItem_title a[href*='/topic/']",
                      "a[href*='/topic/'][data-ipshover]", ".ipsData__title a[href]", "a[href*='/topic/']"],
        "item_replies": [".ipsDataItem_stats li:first-child .ipsDataItem_stats_number",
                         ".ipsDataItem_stats_number", ".ipsData__stats li:first-child", ".ipsData__stats"],
        "item_last": [".ipsDataItem_lastPoster time", "time", ".ipsData__last time"],
        "next": ["li.ipsPagination_next:not(.ipsPagination_inactive) a[href]", "a[rel=next]", "link[rel=next]",
                 ".ipsPagination__next a[href]"],
        "posts": ["article[id^=elComment_]", "article.ipsComment", "article.ipsEntry", "div[data-commentid]"],
        "body": ["div[data-role=commentContent]", ".cPost_contentWrap [data-role=commentContent]",
                 ".ipsType_richText", ".ipsRichText", ".ipsComment_content"],
        "author": [".cAuthorPane_author a", "aside h3 a", "aside h3 strong", "[itemprop=author] [itemprop=name]",
                   ".ipsEntry__author-name a", ".cAuthorPane_author"],
        "date": ["div.ipsComment_meta time", ".ipsType_reset time", "time[datetime]", "time"],
        "link": ["a[href*='comment='][data-ipstooltip]", "div.ipsComment_meta a[href*='comment=']",
                 "a[href*='#comment-']"],
        "title": ["h1.ipsType_pageTitle", ".ipsPageHeader h1", "h1"],
        "crumbs": ["nav.ipsBreadcrumb li a span", ".ipsBreadcrumb a", "nav.ipsBreadcrumb a"],
    },
    "smf": {
        "forums": ["a.subject[href*='board=']", ".board_name a[href]", "td.info a[href*='board=']",
                   "a[href*='?board=']"],
        "items": ["tr:has(span[id^=msg_])", "div.windowbg:has(span[id^=msg_])", "div.message_index_title"],
        "item_link": ["span[id^=msg_] a[href*='topic=']", "span[id^=msg_] a[href]", "a[href*='topic=']"],
        "item_replies": ["td.stats", "div.board_stats p", ".stats", "td.replies"],
        "item_last": ["td.lastpost", "div.lastpost", ".lastpost"],
        "next": ["a.nav_page:has(.next_page)", "a[rel=next]", "link[rel=next]"],
        "posts": ["div.post_wrapper", "div[id^=msg]:has(div.inner)", "table:has(div.post)"],
        "body": ["div.inner[id^=msg_]", "div.post div.inner", "div.post", "div.list_posts"],
        "author": ["div.poster h4 a", ".poster h4", "td.poster_info b a", ".poster a"],
        "date": [".keyinfo .smalltext", ".postinfo a.smalltext", ".keyinfo", ".postarea .smalltext"],
        "link": [".keyinfo a[href*='msg']", "h5 a[href*='msg']", "a[href*='#msg']"],
        "title": ["#top_subject", "h3.catbg", "#forumposts h3", "h1", "title"],
        "crumbs": [".navigate_section li a span", ".linktree a span", ".navigate_section a"],
    },
    "forumotion": {
        "forums": ["a.forumtitle[href]", "a.forumlink[href]", "h3.hierarchy a[href]", "a[href^='/f'][href*='-']"],
        "items": ["li.row:has(a.topictitle)", "tr:has(> td a.topictitle)", "dl:has(a.topictitle)"],
        "item_link": ["a.topictitle[href]"],
        "item_replies": ["dd.posts", "td.posts", ".posts", "td.row2 span.postdetails"],
        "item_last": ["dd.lastpost span", "dd.lastpost", "td.lastpost", "td:nth-last-of-type(1)"],
        "next": ["a.pag-img[rel=next]", "a[rel=next]", "link[rel=next]", ".pagination a:has(img[alt*='uiv'])"],
        "posts": ["div.post:has(div.content)", "div.post", "tr.post", "table.post", "div.post-entry", ".post-container"],
        "body": ["div.content", "div.postbody div.content", "div.postbody", "td.postbody", "div.post-entry",
                 ".post-content"],
        "author": [".author a", ".postprofile-name a", ".postprofile dt a", ".name a", ".name strong", "span.name"],
        "date": [".author", ".topic-date", ".postdetails", "span.postdetails", ".post-date", ".date"],
        "link": ["a[href*='#'][href*='p']", ".topic-title a[href]"],
        "title": ["h1.page-title a", "h1.page-title", "h1", "a.maintitle"],
        "crumbs": [".sub-header-path a", ".breadcrumbs a", ".nav a"],
    },
    "vanilla": {
        "forums": [".CategoryName a[href]", "a.Title[href*='/categories/']", ".ItemCategory a[href]"],
        "items": ["li.ItemDiscussion", "tr.ItemDiscussion", ".DataList.Discussions li.Item", ".DiscussionsTable tr"],
        "item_link": ["a.Title[href]", ".Title a[href]", "a[href*='/discussion/']"],
        "item_replies": [".CommentCount .Number", ".MItem.MCount.CommentCount", ".BigCount.CountComments .Number",
                         ".CountComments"],
        "item_last": [".LastCommentDate time", ".MItem.LastCommentDate", "time"],
        "next": ["a.Next[href]", "link[rel=next]", "a[rel=next]"],
        "posts": ["li.ItemDiscussion", "div.ItemDiscussion", "li.ItemComment", "li.Item.Comment", "div.Comment"],
        "body": [".Message.userContent", ".Message", ".userContent"],
        "author": ["a.Username", ".Username", ".Author a"],
        "date": ["time[datetime]", ".DateCreated time", ".MItem.DateCreated", "time"],
        "link": ["a.Permalink[href]", ".DateCreated a[href]", "a[href*='/discussion/comment/']"],
        "title": ["h1", ".PageTitle h1"],
        "crumbs": [".Breadcrumbs a", ".BreadcrumbsBox a"],
    },
    "woltlab": {
        "forums": ["a.boardLink[href]", "h3.boardTitle a[href]", ".wbbBoardList a.boardLink[href]"],
        "items": ["li.wbbThread", "ol.wbbThreadList > li", "li.columnSubject", ".tabularListRow"],
        "item_link": ["a.wbbTopicLink[href]", "a.messageGroupLink[href]", "h3 a[href*='/thread/']"],
        "item_replies": [".wbbStats dd", ".columnStats dd", ".messageGroupStats dd", ".stats dd"],
        "item_last": ["woltlab-core-date-time", ".wbbLastPost time", ".columnLastPost time", "time"],
        "next": ["a.pageNavigationNext[href]", "link[rel=next]", "a[rel=next]"],
        "posts": ["article.wbbPost", "li.wbbPost", "article.message", "div.message.wbbPost"],
        "body": [".messageText", "[itemprop=text]", ".messageBody"],
        "author": [".messageAuthor a.username", "a.username", "[itemprop=author] [itemprop=name]", ".username"],
        "date": ["woltlab-core-date-time", "time.datetime", "time", ".messageHeader time"],
        "link": ["a.wsShareButton[href]", ".messageHeader a.permalink[href]", "a[href*='postID=']",
                 "a[href*='#post']"],
        "title": ["h1.contentTitle", ".contentHeaderTitle h1", "h1"],
        "crumbs": [".breadcrumbs a span", ".breadcrumbs a"],
    },
    "discourse": {
        "forums": ["a.category-title-link[href]", ".category-name a[href]", "a[href*='/c/']"],
        "items": ["tr.topic-list-item", "div.topic-list-item", "span.link-top-line"],
        "item_link": ["a.title[href]", "a.raw-topic-link[href]", "a[itemprop=url][href]", "a[href*='/t/']"],
        "item_replies": [".posts", ".replies", "span.posts"],
        "item_last": [".activity", "td.age", "time"],
        "next": ["a[rel=next]", "link[rel=next]", "span[itemprop=pagination] a"],
        "posts": ["div.topic-body", "div[itemprop=comment]", "div.post[itemprop]", "article.boxed"],
        "body": ["div.post[itemprop=text]", "div.cooked", ".post"],
        "author": ["span.creator a", "[itemprop=author] [itemprop=name]", ".username a", ".creator"],
        "date": ["time[datetime]", "meta[itemprop=datePublished]@content", "span.crawler-post-infos time",
                 ".post-time"],
        "link": ["a.post-date[href]", "a[itemprop=url][href]"],
        "title": ["h1 a", "h1", "#topic-title h1"],
        "crumbs": [".category-breadcrumb a", "span.category-name"],
    },
}

GENERIC = {
    "forums": [],
    "items": [],
    "item_link": [],
    "item_replies": [".replies", ".posts", ".stats", ".count", "td.stats"],
    "item_last": ["time", ".lastpost", ".last-post", ".date"],
    "next": ["a[rel=next]", "link[rel=next]", "a.next[href]", "li.next a[href]", "a.pagination_next[href]",
             "a[aria-label*='Next'][href]", "a[title*='Next'][href]", "a[title*='Suivant'][href]"],
    "posts": [],
    "body": [".bbWrapper", ".messageText", "div[id^=post_message_]", ".postcontent", ".post_body", ".post-body",
             ".postbody", ".post-content", ".postContent", ".post_message", ".message-body", ".cooked",
             ".ipsType_richText", ".entry-content", ".comment-body", ".comment-content", ".messageContent",
             ".post-text", ".post_text", ".postText", ".post-message", ".forumpost", ".message-text",
             "div.content"],
    "author": ["[data-author]@data-author", ".username", ".author", ".auteur", ".poster", ".postauthor",
               ".post-author", ".user-name", ".bigusername", "[itemprop=author]", ".name", ".uname",
               "a[href*='member']", "a[href*='profile']", "a[href*='mode=viewprofile']"],
    "date": ["time[datetime]", "[data-time]", "[data-timestamp]", ".post-date", ".postdate", ".post_date", ".date",
             ".datetime", ".DateTime", ".timestamp", ".published", "[itemprop=datePublished]", ".postdetails",
             ".time"],
    "link": ["a[href*='#post']", "a[href*='#p']", "a[href*='#msg']", "a[href*='post']"],
    "title": ["h1", "h2", "title"],
    "crumbs": [".breadcrumb a", ".breadcrumbs a", "nav[aria-label*='readcrumb'] a", "[itemtype*='BreadcrumbList'] a",
               "ol.breadcrumb a"],
}

THREAD_URL = re.compile(
    r"showthread\.php|/threads?/|viewtopic\.php|/topic/|/topics/|[?&]topic=\d|Thread-|-t\d+(?:-\d+)?\.html?$|"
    r"/t\d+(?:p\d+)?-|/discussion/\d+|/thread-\d+|/sujet|/questions?/\d+|[?&]tid=\d+|/t/[^/]+/\d+|"
    r"/d/\d+|/conversation/", re.I)
FORUM_URL = re.compile(
    r"forumdisplay\.php|/forums?/[^?#]*$|/forums?/[\w%.-]+\.\d+/?$|viewforum\.php|[?&]board=\d|Forum-|"
    r"-f\d+(?:-\d+)?\.html?$|/f\d+(?:p\d+)?-|/c/[\w%-]+|/categories/|/board/|[?&]fid=\d|/forum-\d+|"
    r"/subforum|/section/", re.I)
EXCLUDE_URL = re.compile(
    r"login|log-in|logout|log-out|register|signup|sign-up|lost-?password|lostpw|resetpassword|"
    r"/members?/|member\.php|memberlist|/profile|usercp|ucp\.php|privmsg|private\.php|pm\.php|/conversations|"
    r"sendmessage|newreply|newthread|post-thread|posting\.php|/reply|report|/search|search\.php|calendar|"
    r"faq\.php|/faq|/help|whats-new|online\.php|/online|/tags?/|attachment|/attachments|misc\.php|printthread|"
    r"showpost\.php|mode=(?:reply|quote|post|edit|delete|report)|do=(?:add|new|post|edit|reply|sendtofriend|"
    r"markread|getdaily|whoposted)|action=(?:post|reply|profile|login|register|search|calendar|stats|who|help|pm|"
    r"printpage|emailuser|markasread|unread|unreadreplies|recent|mlist)|"
    r"\.(?:jpe?g|png|gif|webp|svg|bmp|ico|pdf|zip|rar|7z|exe|bin|mp4|avi|mp3|css|js|xml|rss|atom)(?:\?|$)|"
    r"/feed|rss|external\.php|mark-?read|markread|subscription|subscribe|view=(?:next|previous|print|unread)|"
    r"[?&](?:sort|order|direction|prefix_id|daysprune|f[a-z]*filter)=|/latest\.json|/goto/|/redirect|"
    r"newposts|getnewpost|lastpost|/unread|/watched|/bookmarks|/whats-new|/admin|modcp|moderator|social-groups|"
    r"galleryhome|/gallery|/album|/blogs?(?:/|$)|/articles?(?:/|$)|/activity|/media/|/resources/|/marketplace|"
    r"/classifieds|/store|/shop|/donate|/upgrade|/payments|/contact|/privacy|/terms|/rules|/cookies", re.I)


def link_text(a):
    return clean_spaces(a.get_text(" "))[:300]


# ------------------------------------------------------------------------------ analyse
def analyze(html, url, engine=None, lang=None):
    """Analyse une page de forum quelconque."""
    soup = BeautifulSoup(html, "lxml")
    eng = engine if engine and engine not in ("auto", "generic") else detect_engine(html, url)
    if eng == "vbulletin" and ("js-topic-item" in html or "b-post__" in html):
        eng = "vbulletin5"
    prof = P.get(eng, {})
    data = PageData(engine=eng)
    data.has_login_form = bool(soup.find("input", attrs={"type": re.compile("^password$", re.I)}))
    data.title = _page_title(soup, prof)
    crumbs = []
    for sel in prof.get("crumbs", []) + GENERIC["crumbs"]:
        try:
            crumbs = [clean_spaces(x.get_text(" ")) for x in soup.select(sel)]
        except Exception:
            continue
        crumbs = [c for c in crumbs if c and len(c) < 120]
        if crumbs and any(_LOGINISH.search(c) for c in crumbs):
            crumbs = []      # menu de connexion pris pour un fil d'Ariane
            continue
        if crumbs:
            break
    data.breadcrumb = crumbs
    data.posts = _posts(soup, url, prof, lang)
    data.threads = _threads(soup, url, prof, lang)
    data.forums = _forums(soup, url, prof, {t.url for t in data.threads})
    data.next_url = _next(soup, url, prof)
    return data


def _page_title(soup, prof):
    for sel in prof.get("title", []) + ["h1"]:
        try:
            el = soup.select_one(sel)
        except Exception:
            continue
        if el is not None:
            t = clean_spaces(el.get_text(" "))
            if t and len(t) < 300:
                return t
    t = soup.title.get_text(" ") if soup.title else ""
    t = re.split(r"\s+[|\-–—»]\s+", clean_spaces(t))[0] if t else ""
    return t[:300]


_REPLIES_RX = re.compile(
    r"(\d{1,3}(?:[.,\u00a0\u202f]\d{3})+(?!\d)|\d+(?:[.,]\d+)?[kKmM]?)\s*(?:r[ée]ponses?|replies|reply|respuestas?|risposte|respostas?|antworten|antwoorden|"
    r"ответ\w*|ردود|رد|cevap|odpowied\w*|comments?|commentaires?|responses?)(?![\w])|"
    r"(?:r[ée]ponses?|replies|antworten|respuestas|risposte|respostas|ответов|ردود)\s*[:：]?\s*"
    r"(\d{1,3}(?:[.,\u00a0\u202f]\d{3})+(?!\d)|\d+(?:[.,]\d+)?[kKmM]?)",
    re.I)
_DATE_IN_TEXT = re.compile(
    r"\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2})?)?|"
    r"\d{1,2}[/.\-]\d{1,2}[/.\-]\d{2,4}(?:,?\s+(?:à\s+)?\d{1,2}[:h]\d{2}(?:\s?[AaPp][Mm])?)?|"
    r"(?:[^\W\d_]{2,10}\.?,?\s+)?\d{1,2}(?:st|nd|rd|th|er)?\.?\s+[^\W\d_]{3,12}\.?,?\s+\d{4}(?:,?\s+(?:à\s+|at\s+|-\s+)?\d{1,2}[:h]\d{2}(?::\d{2})?(?:\s?[AaPp][Mm])?)?|"
    r"[^\W\d_]{3,12}\.?\s+\d{1,2}(?:st|nd|rd|th)?,?\s+\d{4}(?:,?\s+(?:at\s+)?\d{1,2}:\d{2}(?::\d{2})?(?:\s?[AaPp][Mm])?)?|"
    r"(?:today|yesterday|aujourd'hui|hier|hoy|ayer|oggi|ieri|hoje|ontem|heute|gestern|сегодня|вчера|اليوم|أمس|bugün|dün|"
    r"dzisiaj|wczoraj)[,\s]*(?:à\s+|at\s+)?(?:\d{1,2}[:h]\d{2}(?:\s?[AaPp][Mm])?)?", re.I)


def dates_in_text(text, lang=None):
    out = []
    for m in _DATE_IN_TEXT.finditer(text or ""):
        d = parse_date(m.group(0), lang=lang)
        if d:
            out.append((d, m.group(0)))
    return out


def _row_of(a, link_ids):
    """Remonte depuis le lien d'un sujet jusqu'à la ligne de liste qui ne contient que ce sujet."""
    row = a
    canon = page_canon(a.get("href") or "") or ""
    for _ in range(7):
        parent = row.parent
        if parent is None or parent.name in ("body", "html", "[document]", "table", "tbody", "ul", "ol"):
            break
        others = {page_canon(x.get("href") or "") for x in parent.find_all("a", href=True) if id(x) in link_ids}
        others.discard(canon)
        if others:
            break
        row = parent
    return row


def _threads(soup, url, prof, lang):
    out, seen = [], set()
    pairs = []
    for it in _select_all(soup, prof.get("items", [])):
        a = None
        for sel in prof.get("item_link", []):
            try:
                cands = it.select(sel)
            except Exception:
                continue
            cands = [c for c in cands if c.get("href") and link_text(c)]
            if cands:
                # le lien le plus long du titre est le vrai sujet (les autres sont des préfixes / pages)
                a = max(cands, key=lambda c: len(link_text(c)))
                break
        if a is not None:
            pairs.append((it, a))
    if not pairs:
        links = []
        for sel in prof.get("item_link", []):
            try:
                links = [x for x in soup.select(sel) if x.get("href") and link_text(x)]
            except Exception:
                links = []
            if links:
                break
        ids = {id(x) for x in links}
        pairs = [(_row_of(x, ids), x) for x in links]
    for it, a in pairs:
        u = clean_url(a.get("href"), url)
        if not u or EXCLUDE_URL.search(u):
            continue
        cn = page_canon(u)
        if cn in seen:
            continue
        seen.add(cn)
        replies = None
        for sel in prof.get("item_replies", []):
            txt = _text_of(it, [sel], 120)
            if txt:
                c = parse_count(txt)
                if c is not None:
                    replies = c
                    break
        last_date, last_raw = None, ""
        for sel in prof.get("item_last", []):
            if sel.startswith("@"):
                v = it.get(sel[1:])
                d = date_from_value(v)
                if d:
                    last_date, last_raw = d, str(v)
                    break
                continue
            try:
                el = it.select_one(sel)
            except Exception:
                continue
            if el is None:
                continue
            d, raw = el_date(el, lang)
            if d:
                last_date, last_raw = d, raw
                break
            if raw and not last_raw:
                last_raw = raw
        row_text = None
        if replies is None:
            row_text = clean_spaces(it.get_text(" "))
            m = _REPLIES_RX.search(row_text)
            if m:
                replies = parse_count(m.group(1) or m.group(2))
        if last_date is None:
            row_text = row_text or clean_spaces(it.get_text(" "))
            found = dates_in_text(row_text, lang)
            if found:
                last_date, last_raw = max(found, key=lambda x: x[0])
        cls = " ".join(it.get("class") or []) + " " + clean_spaces(it.get_text(" "))[:60]
        sticky = bool(re.search(r"sticky|announce|pinned|epingl|sticked|post-it|annonce", cls, re.I))
        out.append(ThreadLink(url=u, title=link_text(a), replies=replies, last_raw=last_raw[:80],
                              last_date=last_date, sticky=sticky))
    if not out:
        out = _generic_threads(soup, url)
    return out


def _generic_threads(soup, url):
    out, seen = [], set()
    for a in soup.find_all("a", href=True):
        u = clean_url(a["href"], url)
        if not u or EXCLUDE_URL.search(u) or not THREAD_URL.search(u):
            continue
        t = link_text(a)
        if len(t) < 6 or re.fullmatch(r"[\d\s.,»«›‹>]+|(?:page\s*)?\d+", t, re.I):
            continue
        cn = page_canon(u)
        if cn in seen:
            continue
        seen.add(cn)
        out.append(ThreadLink(url=u, title=t))
    return out


def _forums(soup, url, prof, thread_urls):
    out, seen = [], set()
    links = _select_all(soup, prof.get("forums", []))
    if not links:
        links = [a for a in soup.find_all("a", href=True)
                 if FORUM_URL.search(clean_url(a["href"], url) or "") and not THREAD_URL.search(a["href"])]
    for a in links:
        u = clean_url(a.get("href"), url)
        if not u or u in thread_urls or EXCLUDE_URL.search(u):
            continue
        cn = page_canon(u)
        if cn in seen:
            continue
        seen.add(cn)
        out.append((u, link_text(a)))
    return out


def _next(soup, url, prof):
    cur = page_canon(url)
    for sel in prof.get("next", []) + GENERIC["next"]:
        try:
            els = soup.select(sel)
        except Exception:
            continue
        for el in els:
            href = el.get("href")
            if not href or href.startswith(("#", "javascript")):
                continue
            if re.search(r"view=(?:next|previous)|newest|unread", href, re.I):
                continue
            u = clean_url(href, url)
            if not u or u == clean_url(url):
                continue
            if page_canon(u) != cur:
                continue
            return u
    # repli : lien dont le texte est « suivant » / « next » / numéro de page courante + 1
    for a in soup.find_all("a", href=True):
        t = link_text(a).lower()
        if re.fullmatch(r"(?:suivante?|next|siguiente|successiv[ao]|próxima|weiter|nächste|volgende|следующая|"
                        r"التالي|sonraki|następna)\s*[›»>]*|[›»>]", t):
            u = clean_url(a["href"], url)
            if u and u != clean_url(url) and page_canon(u) == cur and not re.search(r"view=(?:next|previous)", u):
                return u
    current = None
    for el in soup.select("[aria-current=page], .pagination .active, .pagination strong, .pagination .current, "
                          "span.current, li.active, .pagenav strong, .pagelinks strong, span.current_page, "
                          ".pageNav-page--current, .PageNav .currentPage, .ipsPagination_active"):
        txt = link_text(el)
        if txt.isdigit():
            current = int(txt)
            break
    if current:
        for a in soup.find_all("a", href=True):
            if link_text(a) == str(current + 1):
                u = clean_url(a["href"], url)
                if u and page_canon(u) == cur:
                    return u
    return None


def _post_containers(soup, prof):
    for sel in prof.get("posts", []):
        try:
            res = soup.select(sel)
        except Exception:
            continue
        res = [r for r in res if r.get_text(strip=True)]
        if res:
            # éliminer les conteneurs imbriqués
            ids = {id(r) for r in res}
            res = [r for r in res if not any(id(p) in ids for p in r.parents)]
            return res
    return []


def _posts(soup, url, prof, lang):
    containers = _post_containers(soup, prof)
    body_sels = prof.get("body", []) + GENERIC["body"]
    if not containers:
        containers = _generic_containers(soup, body_sels)
    posts = []
    for c in containers:
        body = None
        for sel in body_sels:
            try:
                body = c.select_one(sel)
            except Exception:
                body = None
            if body is not None and body.get_text(strip=True):
                break
            body = None
        if body is None:
            continue
        author = _text_of(c, prof.get("author", []) + GENERIC["author"], 60)
        author = re.sub(r"\s+(?:Offline|Online|Hors ligne|En ligne)$", "", author, flags=re.I)
        date, date_raw = None, ""
        for sel in prof.get("date", []) + GENERIC["date"]:
            attr = None
            if "@" in sel:
                sel, attr = sel.split("@", 1)
            try:
                el = c.select_one(sel)
            except Exception:
                continue
            if el is None or (body is not None and el in body.descendants):
                continue
            if attr:
                d = parse_date(el.get(attr) or "")
                if d:
                    date, date_raw = d, el.get(attr)
                    break
                continue
            d, raw = el_date(el, lang)
            if d:
                date, date_raw = d, raw
                break
        ext_id = ""
        for cand in (c.get("id"), c.get("data-content"), c.get("data-node-id"), c.get("data-commentid"),
                     c.get("data-post-id")):
            if cand and re.search(r"\d{2,}", str(cand)):
                ext_id = re.search(r"\d{2,}", str(cand)).group(0)
                break
        if not ext_id:
            a = c.find("a", attrs={"name": re.compile(r"\d{2,}")}) or c.find(attrs={"id": re.compile(r"(?:post|msg|p)_?\d{2,}")})
            if a is not None:
                m = re.search(r"\d{2,}", a.get("name") or a.get("id") or "")
                ext_id = m.group(0) if m else ""
        link = ""
        el, _ = _first(c, prof.get("link", []) + GENERIC["link"])
        if el is not None and el.get("href"):
            link = clean_url(el.get("href"), url) or ""
            if link and ext_id and ext_id not in link:
                link = ""
        if not link:
            link = clean_url(url) + (f"#post{ext_id}" if ext_id else "")
        text = el_text(body)
        if len(text) < 2:
            continue
        posts.append(PostData(content=text[:60000], author=author, date_raw=(date_raw or "")[:120], date=date,
                              ext_id=ext_id, url=link))
    return posts


def _generic_containers(soup, body_sels):
    """Conteneurs de messages trouvés à partir des blocs de contenu répétés."""
    for sel in body_sels:
        try:
            bodies = soup.select(sel)
        except Exception:
            continue
        bodies = [b for b in bodies if len(b.get_text(strip=True)) > 1]
        if not bodies:
            continue
        ids = {id(b) for b in bodies}
        bodies = [b for b in bodies if not any(id(p) in ids for p in b.parents)]
        conts = []
        for b in bodies:
            cont = b
            for _ in range(6):
                parent = cont.parent
                if parent is None or parent.name in ("body", "html", "[document]"):
                    break
                # le conteneur ne doit pas englober un autre message
                inner = [x for x in parent.select(sel) if id(x) in ids]
                if len(inner) > 1:
                    break
                cont = parent
                cls = " ".join(cont.get("class") or []) + " " + (cont.get("id") or "")
                if re.search(r"post|message|comment|reply|entry", cls, re.I) and cont.name in ("div", "li",
                                                                                                  "article", "tr",
                                                                                                  "table", "section"):
                    break
            conts.append(cont)
        if conts:
            return conts
    return []


def single_page_text(html):
    """Dernier recours : texte principal d'une page (article, page de discussion non reconnue)."""
    soup = BeautifulSoup(html, "lxml")
    for x in soup.select("header, footer, nav, aside, script, style, noscript, form, .sidebar, #sidebar, .menu"):
        x.decompose()
    best, best_len = None, 0
    for el in soup.find_all(["article", "main", "div", "section", "td"]):
        txt_len = len(el.get_text(" ", strip=True))
        links_len = sum(len(a.get_text(" ", strip=True)) for a in el.find_all("a"))
        score = txt_len - 2 * links_len
        if score > best_len:
            best, best_len = el, score
    return el_text(best) if best is not None else ""


def host_of(url):
    return urlparse(url).netloc.lower()
