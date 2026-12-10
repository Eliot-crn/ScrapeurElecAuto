//! Détection du moteur de forum et extraction : sous-forums, sujets (avec nombre de réponses et date
//! de dernière activité), messages (auteur, date, contenu), page suivante.
//!
//! Profils : XenForo 1/2, vBulletin 3/4, vBulletin 5/6, phpBB 2/3 (et thèmes dérivés), MyBB, Invision (IPS),
//! SMF, Forumactif/Forumotion, Vanilla, WoltLab, Discourse (HTML de secours) + heuristiques génériques.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use ::scraper::node::Text;
use ::scraper::{ElementRef, Html, Node, Selector};
use chrono::NaiveDateTime;
use ego_tree::NodeId;
use regex::Regex;
use serde_json::Value;

use super::fetcher::{clean_url, page_canon};
use crate::dates::parse_date;
use crate::textnorm::{clean_spaces, fix_mojibake, take_chars};

/// Valeur « vraie » au sens de Python.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct ThreadLink {
    pub url: String,
    pub title: String,
    pub replies: Option<i64>,
    pub last_raw: String,
    pub last_date: Option<NaiveDateTime>,
    pub sticky: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PostData {
    pub content: String,
    pub author: String,
    pub date_raw: String,
    pub date: Option<NaiveDateTime>,
    pub ext_id: String,
    pub url: String,
}

#[derive(Debug, Clone, Default)]
pub struct PageData {
    pub engine: String,
    pub title: String,
    pub breadcrumb: Vec<String>,
    /// (url, titre)
    pub forums: Vec<(String, String)>,
    pub threads: Vec<ThreadLink>,
    pub posts: Vec<PostData>,
    pub next_url: Option<String>,
    pub has_login_form: bool,
}

// ------------------------------------------------------------------------------ sélecteurs
static CSS: LazyLock<Mutex<HashMap<String, Option<&'static Selector>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Sélecteur CSS analysé une seule fois (None si invalide).
fn css(s: &str) -> Option<&'static Selector> {
    let mut m = CSS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = m.get(s) {
        return *v;
    }
    let v = Selector::parse(s).ok().map(|x| &*Box::leak(Box::new(x)));
    m.insert(s.to_string(), v);
    v
}

fn select_one<'a>(el: ElementRef<'a>, s: &str) -> Option<ElementRef<'a>> {
    el.select(css(s)?).next()
}

fn select_all<'a>(el: ElementRef<'a>, s: &str) -> Vec<ElementRef<'a>> {
    match css(s) {
        Some(c) => el.select(c).collect(),
        None => vec![],
    }
}

fn doc_select<'a>(doc: &'a Html, s: &str) -> Vec<ElementRef<'a>> {
    match css(s) {
        Some(c) => doc.select(c).collect(),
        None => vec![],
    }
}

fn doc_select_one<'a>(doc: &'a Html, s: &str) -> Option<ElementRef<'a>> {
    doc.select(css(s)?).next()
}

// ------------------------------------------------------------------------------ texte
/// `get_text(sep)` de BeautifulSoup.
pub fn get_text(el: ElementRef, sep: &str) -> String {
    el.text().collect::<Vec<_>>().join(sep)
}

/// `get_text(sep, strip=True)`.
fn get_text_strip(el: ElementRef, sep: &str) -> String {
    el.text().map(str::trim).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(sep)
}

fn has_text(el: ElementRef) -> bool {
    el.text().any(|t| !t.trim().is_empty())
}

pub fn link_text(a: ElementRef) -> String {
    take_chars(&clean_spaces(&get_text(a, " ")), 300).to_string()
}

fn attr<'a>(el: ElementRef<'a>, k: &str) -> Option<&'a str> {
    el.value().attr(k)
}

fn class_str(el: ElementRef) -> String {
    el.value().attr("class").map(|c| c.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default()
}

fn name(el: ElementRef) -> &str {
    el.value().name()
}

fn parent_el(el: ElementRef) -> Option<ElementRef> {
    el.parent().and_then(ElementRef::wrap)
}

fn is_descendant(el: ElementRef, of: NodeId) -> bool {
    el.ancestors().any(|a| a.id() == of)
}

/// Les éléments `html` / `body` comptent aussi pour `soup.select(...)` : on part de la racine du document.
fn doc_elements(doc: &Html) -> impl Iterator<Item = ElementRef<'_>> {
    doc.tree.root().descendants().filter_map(ElementRef::wrap)
}

// ------------------------------------------------------------------------------ détection
static GEN1: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)<meta[^>]+name=["']generator["'][^>]+content=["']([^"']+)"#).unwrap());
static GEN2: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)<meta[^>]+content=["']([^"']+)["'][^>]+name=["']generator"#).unwrap());
static VB56: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"vbulletin\s*[56]").unwrap());
static SMF_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"index\.php\?(?:topic|board)=\d+").unwrap());
static PHPBB_SEO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-[tf]\d+\.html").unwrap());

pub fn detect_engine(html: &str, _url: &str) -> String {
    let t = take_chars(html, 250000);
    let gen = GEN1
        .captures(t)
        .or_else(|| GEN2.captures(t))
        .map(|m| m[1].to_lowercase())
        .unwrap_or_default();
    let tl = t.to_lowercase();
    let has = |s: &str| tl.contains(s);
    let e = if gen.contains("discourse") || has("data-discourse-setup") || has("id=\"data-discourse-setup\"") {
        "discourse"
    } else if has("id=\"xf\"") || has("data-xf-init") || gen.contains("xenforo") || has("id=\"xenforo\"") || has("xenforo.css") {
        "xenforo"
    } else if VB56.is_match(&gen) || has("js-topic-item") || has("b-post__") || (has("vb5") && has("vbulletin")) {
        "vbulletin5"
    } else if gen.contains("vbulletin")
        || has("vbulletin_css")
        || has("vbmenu_")
        || has("vb_login_username")
        || (has("showthread.php") && has("forumdisplay.php"))
    {
        "vbulletin"
    } else if gen.contains("mybb")
        || has("powered by <a href=\"https://mybb.com")
        || has("my_post_key")
        || has("forumdisplay.php?fid=")
        || has("showthread.php?tid=")
    {
        "mybb"
    } else if gen.contains("invision") || has("ipslayout") || has("ips4") || has("data-ipsquote") || has("ipb_var") || has("ipsapp") {
        "ips"
    } else if gen.contains("woltlab") || has("woltlab-core") || has("wcf.language") || has("wbbthreadlist") {
        "woltlab"
    } else if gen.contains("vanilla") || has("gdn.meta") || has("vanilla_") {
        "vanilla"
    } else if has("forumactif") || has("forumotion") || has("forumgratuit") || has("forum-actif") {
        "forumotion"
    } else if gen.contains("simple machines") || has("smf_scripturl") || has("simplemachines.org") || SMF_URL.is_match(&tl) {
        "smf"
    } else if gen.contains("phpbb")
        || has("phpbb")
        || has("viewtopic.php")
        || has("viewforum.php")
        || has("class=\"topictitle\"")
        || has("class=\"forumlink\"")
        || PHPBB_SEO.is_match(&tl)
    {
        "phpbb"
    } else {
        "generic"
    };
    e.to_string()
}

// ------------------------------------------------------------------------------ outils
static NUM: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::Regex::new(r"(\d{1,3}(?:[.,\x{00a0}\x{202f}]\d{3})+(?!\d)|\d+(?:[.,]\d+)?)\s*([kKmM])?(?![\w])").unwrap()
});

static ND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d$").unwrap());

fn is_nd(c: char) -> bool {
    let mut b = [0u8; 4];
    ND.is_match(c.encode_utf8(&mut b))
}

/// Valeur d'un chiffre décimal Unicode (catégorie Nd), comme `int()` de Python.
/// Les chiffres Nd forment des suites contiguës alignées sur 0..9.
pub fn nd_value(c: char) -> Option<u32> {
    if c.is_ascii_digit() {
        return c.to_digit(10);
    }
    if !is_nd(c) {
        return None;
    }
    let mut start = c as u32;
    while let Some(p) = start.checked_sub(1).and_then(char::from_u32) {
        if !is_nd(p) {
            break;
        }
        start -= 1;
    }
    Some((c as u32 - start) % 10)
}

/// Chiffres Unicode -> ASCII (`int()` / `float()` de Python les acceptent).
pub fn ascii_digits(s: &str) -> String {
    s.chars().map(|c| nd_value(c).and_then(|d| char::from_digit(d, 10)).unwrap_or(c)).collect()
}

pub fn parse_count(text: &str) -> Option<i64> {
    let m = NUM.captures(text).ok()??;
    let raw = m.get(1)?.as_str().trim();
    let suf = m.get(2).map(|x| x.as_str().to_lowercase()).unwrap_or_default();
    if !suf.is_empty() {
        let v: f64 = ascii_digits(&raw.replace(' ', "").replace(',', ".")).parse().ok()?;
        return Some((v * if suf == "k" { 1000.0 } else { 1_000_000.0 }) as i64);
    }
    let digits: String = ascii_digits(raw).chars().filter(char::is_ascii_digit).collect();
    if !digits.is_empty() && digits.len() <= 9 {
        digits.parse().ok()
    } else {
        None
    }
}

static TS_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{9,10}$").unwrap());
static YMD_RX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}").unwrap());

pub fn local_from_ts(ts: f64) -> Option<NaiveDateTime> {
    let secs = ts.floor() as i64;
    let nanos = ((ts - ts.floor()) * 1e9) as u32;
    chrono::DateTime::from_timestamp(secs, nanos).map(|d| d.with_timezone(&chrono::Local).naive_local())
}

/// Date à partir d'une valeur d'attribut : horodatage Unix, ISO 8601 ou texte.
pub fn date_from_value(v: &str, textual: bool) -> Option<NaiveDateTime> {
    if v.is_empty() {
        return None;
    }
    let v = v.trim();
    if TS_RX.is_match(v) {
        return local_from_ts(ascii_digits(v).parse::<i64>().ok()? as f64);
    }
    if YMD_RX.is_match(v) || textual {
        return parse_date(v, None, None);
    }
    None
}

const DATE_ATTRS: [(&str, bool); 10] = [
    ("datetime", false),
    ("data-time", false),
    ("data-timestamp", false),
    ("data-date", true),
    ("date", true),
    ("data-datestring", true),
    ("data-lastcontent", false),
    ("data-value", true),
    ("title", true),
    ("data-short", true),
];

/// Date lisible par machine dans les attributs d'un élément.
fn attr_date(el: ElementRef) -> Option<(NaiveDateTime, String)> {
    for (a, textual) in DATE_ATTRS {
        let Some(v) = attr(el, a).filter(|v| !v.is_empty()) else { continue };
        if let Some(d) = date_from_value(v, textual) {
            return Some((d, v.trim().to_string()));
        }
    }
    None
}

static REGISTERED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)inscription|inscrit|joined|join date|registered|member since|membre depuis|dabei seit|registriert|iscritt|registrad|miembro desde|membro desde|lid sinds|zarejestrowan|do[łl][aą]czy[łl]|üyelik|kayıt tarihi|регистрац|зарегистр|التسجيل|انضم",
    )
    .unwrap()
});

static LOGINISH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:mot de passe|password|connexion|se connecter|login|log in|s'inscrire|register|sign in|sign up|passwort|anmelden|contraseña|iniciar sesión|accedi|войти)\b",
    )
    .unwrap()
});

pub fn el_date(el: ElementRef, lang: Option<&str>) -> (Option<NaiveDateTime>, String) {
    if let Some((d, raw)) = attr_date(el) {
        return (Some(d), raw);
    }
    let mut n = 0;
    for sub in el.descendants().skip(1).filter_map(ElementRef::wrap) {
        if !matches!(name(sub), "time" | "abbr" | "span") {
            continue;
        }
        n += 1;
        if n > 8 {
            break;
        }
        if let Some((d, raw)) = attr_date(sub) {
            return (Some(d), raw);
        }
    }
    let txt = take_chars(&clean_spaces(&get_text(el, " ")), 160).to_string();
    if !txt.is_empty() && !REGISTERED.is_match(&txt) {
        if let Some(d) = parse_date(&txt, lang, None) {
            return (Some(d), txt);
        }
    }
    (None, txt)
}

// ------------------------------------------------------------------------------ texte d'un message
const REMOVE_TAGS: [&str; 14] = [
    "script", "style", "noscript", "iframe", "svg", "button", "form", "select", "input", "textarea", "object", "embed",
    "video", "audio",
];
const BLOCK: [&str; 20] = [
    "p", "div", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "table", "ul", "ol", "section", "article", "dd",
    "dt", "blockquote", "hr",
];
static QUOTE_CLS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[\s_-])(?:quote|bbcode_quote|bbcodeblock--quote|bbcquote|quotecontent|quoteheader|quotemain|ipsquote|bbc_standard_quote|mycode_quote|signature|message-signature|sig|bbcodeblock-expandlink|js-selecttoquoteend|post-signature|signature-container)(?:[\s_-]|$)",
    )
    .unwrap()
});
static SMILEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)smil|emoji|emot|icon|avatar|rank|star|\.gif$").unwrap());
static ALT_JUNK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[:;]\S+[:;]?|\W+)$").unwrap());
static WS_RUN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t\r\x0C\x0B\x{00a0}]+").unwrap());
static NL_SP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" *\n *").unwrap());
static NL3: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());
static EXPAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:Click to expand\.\.\.|Cliquez pour agrandir\.\.\.|Cliquez pour développer\.\.\.)").unwrap()
});

fn elements_under(doc: &Html, root: NodeId) -> Vec<ElementRef<'_>> {
    match doc.tree.get(root) {
        Some(n) => n.descendants().skip(1).filter_map(ElementRef::wrap).collect(),
        None => vec![],
    }
}

/// Analyse HTML « à la BeautifulSoup » : chaque texte fait uniquement d'espaces ASCII devient "\n"
/// (s'il contient un saut de ligne) ou " ", sauf dans <pre> / <textarea> (`BeautifulSoup.endData`).
pub fn parse_html(html: &str) -> Html {
    let mut doc = Html::parse_document(html);
    let ids: Vec<(NodeId, &'static str)> = doc
        .tree
        .root()
        .descendants()
        .filter_map(|n| {
            let Node::Text(t) = n.value() else { return None };
            let s: &str = &t.text;
            if s.is_empty() || !s.bytes().all(|b| matches!(b, b' ' | b'\n' | b'\t' | b'\x0c' | b'\r')) {
                return None;
            }
            let rep = if s.contains('\n') { "\n" } else { " " };
            if s == rep
                || n.ancestors().any(|a| matches!(a.value(), Node::Element(e) if matches!(e.name(), "pre" | "textarea")))
            {
                return None;
            }
            Some((n.id(), rep))
        })
        .collect();
    for (id, rep) in ids {
        if let Some(mut n) = doc.tree.get_mut(id) {
            if let Node::Text(t) = n.value() {
                t.text = rep.into();
            }
        }
    }
    doc
}

fn text_node(s: &str) -> Node {
    Node::Text(Text { text: s.into() })
}

/// Texte d'un message : sans citations ni signatures, retours à la ligne conservés.
/// Comme la version Python, l'arbre est modifié (citations retirées, images remplacées par leur texte…).
pub fn el_text_mut(doc: &mut Html, root: NodeId) -> String {
    let ids: Vec<NodeId> =
        elements_under(doc, root).into_iter().filter(|e| REMOVE_TAGS.contains(&name(*e))).map(|e| e.id()).collect();
    for id in ids {
        if let Some(mut n) = doc.tree.get_mut(id) {
            n.detach();
        }
    }
    let ids: Vec<NodeId> = elements_under(doc, root)
        .into_iter()
        .filter(|x| {
            let cls = class_str(*x);
            (!cls.is_empty() && QUOTE_CLS.is_match(&cls))
                || (name(*x) == "blockquote" && x.descendants().skip(1).filter_map(ElementRef::wrap).any(|d| name(d) == "cite"))
                || (name(*x) == "aside" && cls.contains("quote"))
        })
        .map(|e| e.id())
        .collect();
    for id in ids {
        if let Some(mut n) = doc.tree.get_mut(id) {
            n.detach();
        }
    }
    let imgs: Vec<(NodeId, Option<String>)> = elements_under(doc, root)
        .into_iter()
        .filter(|e| name(*e) == "img")
        .map(|img| {
            let alt = attr(img, "alt").unwrap_or("").trim().to_string();
            let src = attr(img, "src").unwrap_or("");
            let keep = !alt.is_empty() && alt.chars().count() > 3 && !SMILEY.is_match(src) && !ALT_JUNK.is_match(&alt);
            (img.id(), keep.then_some(alt))
        })
        .collect();
    for (id, alt) in imgs {
        if let Some(mut n) = doc.tree.get_mut(id) {
            if let Some(a) = alt {
                n.insert_before(text_node(&format!(" {a} ")));
            }
            n.detach();
        }
    }
    let brs: Vec<NodeId> = elements_under(doc, root).into_iter().filter(|e| name(*e) == "br").map(|e| e.id()).collect();
    for id in brs {
        if let Some(mut n) = doc.tree.get_mut(id) {
            n.insert_before(text_node("\n"));
            n.detach();
        }
    }
    let blocks: Vec<NodeId> =
        elements_under(doc, root).into_iter().filter(|e| BLOCK.contains(&name(*e))).map(|e| e.id()).collect();
    for id in blocks {
        if let Some(mut n) = doc.tree.get_mut(id) {
            n.insert_before(text_node("\n"));
            n.insert_after(text_node("\n"));
        }
    }
    let txt: String = match doc.tree.get(root).and_then(ElementRef::wrap) {
        Some(el) => el.text().collect(),
        None => return String::new(),
    };
    let txt = WS_RUN.replace_all(&txt, " ");
    let txt = NL_SP.replace_all(&txt, "\n");
    let txt = NL3.replace_all(&txt, "\n\n");
    let txt = EXPAND.replace_all(&txt, "");
    fix_mojibake(txt.trim())
}

/// Texte d'un fragment HTML (messages des API).
pub fn html_text(html: &str) -> String {
    if html.is_empty() {
        return String::new();
    }
    let mut doc = parse_html(html);
    let body = doc_select_one(&doc, "body").map(|b| b.id()).unwrap_or_else(|| doc.root_element().id());
    el_text_mut(&mut doc, body)
}

/// `html.unescape` de Python (toutes les entités HTML5).
pub fn html_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let frag = Html::parse_fragment(&format!("<textarea>x{}</textarea>", s.replace("</", "&lt;/")));
    match frag.select(css("textarea").unwrap()).next() {
        Some(t) => {
            let v: String = t.text().collect();
            v.strip_prefix('x').unwrap_or(&v).to_string()
        }
        None => s.to_string(),
    }
}

// ------------------------------------------------------------------------------ profils
type Prof = &'static [(&'static str, &'static [&'static str])];

static PROFILES: &[(&str, Prof)] = &[
    ("xenforo", &[
        ("forums", &[".node-title a[href]", "a.subNodeLink[href]", ".nodeTitle a[href]", ".node-subNodeFlatList a[href]"]),
        ("items", &[".structItem--thread", "li.discussionListItem"]),
        ("item_link", &[".structItem-title a[href*='threads/']:not(.labelLink)", "h3.title a[href*='threads/']",
                        ".structItem-title a[href]:not(.labelLink)"]),
        ("item_replies", &[".structItem-cell--meta dl.pairs dd", ".stats dl.major dd", ".structItem-minor dd"]),
        ("item_last", &[".structItem-latestDate", ".structItem-cell--latest time", ".lastPost .DateTime",
                        ".lastPostInfo .DateTime"]),
        ("next", &["a.pageNav-jump--next", ".PageNav a.text[href*='page-']", "link[rel=next]"]),
        ("posts", &["article.message--post", "article.message[data-author]", "li.message[data-author]", "article.message"]),
        ("body", &[".message-body .bbWrapper", ".message-userContent .bbWrapper", ".bbWrapper", ".messageText",
                   ".message-content"]),
        ("author", &["@data-author", ".message-name .username", ".userText .username", ".username"]),
        ("date", &["time.u-dt", ".message-attribution-main time", ".message-attribution time", ".DateTime", "time"]),
        ("link", &[".message-attribution-gadget[href]", "a[href*='/post-']", "a.datePermalink[href]",
                   "a.item.muted.postNumber[href]"]),
        ("title", &["h1.p-title-value", ".titleBar h1", "h1"]),
        ("crumbs", &[".p-breadcrumbs li a span", ".p-breadcrumbs li a", ".breadcrumb .crumb span", "nav.breadcrumb a"]),
    ]),
    ("vbulletin", &[
        ("forums", &["h2.forumtitle a[href]", ".forumtitle a[href]", "ol.subforumlist a[href]", "a[href*='forumdisplay.php']"]),
        ("items", &["li.threadbit", "tr:has(a[id^=thread_title_])", "tbody[id^=threadbits] tr"]),
        ("item_link", &["a.title[href]", "a[id^=thread_title_][href]"]),
        ("item_replies", &[".threadstats li", "a[href*='whoposted']", "td.alt2[title*='Repl']@title",
                           "td[title*='Repl']@title", "td[title*='Rép']@title"]),
        ("item_last", &[".threadlastpost dd:nth-of-type(2)", ".threadlastpost", "td.alt2 div.smallfont",
                        "td:nth-last-of-type(1) div.smallfont"]),
        ("next", &["a[rel=next]", "span.prev_next a[rel=next]", "link[rel=next]"]),
        ("posts", &["li.postcontainer", "li.postbitlegacy", "li.postbit", "li[id^=post_]",
                    "table[id^=post]:has(div[id^=post_message_])", "div[id^=edit]:has(div[id^=post_message_])"]),
        ("body", &["div[id^=post_message_]", "blockquote.postcontent", ".postcontent", ".postbody .content"]),
        ("author", &[".username", "a.bigusername", ".bigusername", ".popupmenu a.username"]),
        ("date", &["span.date", ".postdate", "td.thead", ".posthead .date"]),
        ("link", &["a.postcounter[href]", "a[href*='#post'][name]", "a[id^=postcount][href]", "a[href*='showpost.php']"]),
        ("title", &["span.threadtitle a", "span.threadtitle", "h1", "td.navbar strong", "div.navbar strong"]),
        ("crumbs", &["#breadcrumb .navbit a", "span.navbar a", "div.navbar a", ".breadcrumb a"]),
    ]),
    ("vbulletin5", &[
        ("forums", &["a.forum-title[href]", "td.cell-forum a[href]", ".subforum-list a[href]", ".forum-list-header a[href]",
                     "a.channel-title[href]"]),
        ("items", &["tr.topic-item", "li.topic-item", ".js-topic-item"]),
        ("item_link", &["a.topic-title[href]", "a.js-topic-title[href]"]),
        ("item_replies", &[".posts-count", ".topic-replies-count", ".cell-count .replies", ".cell-count"]),
        ("item_last", &["@data-lastcontent", ".cell-lastpost .date", ".lastpost-date", ".cell-lastpost .post-date",
                        ".cell-lastpost"]),
        ("next", &["a.right-arrow[href]:not(.h-disabled)", "a.js-pagenav-next-button[href]", "link[rel=next]"]),
        ("posts", &["li.b-post", "div.b-post", "li.js-post"]),
        ("body", &[".js-post__content-text", ".b-post__content", ".OLD__post-content", ".post-content"]),
        ("author", &[".b-post__author-name", ".author .username", "[itemprop=author] [itemprop=name]",
                     ".b-userinfo__username", ".author a"]),
        ("date", &["time[itemprop=dateCreated]", ".b-post__timestamp time", "time", ".b-post__timestamp", ".post-date"]),
        ("link", &["a.b-post__count[href]", "a.b-post__timestamp[href]", ".b-post__count a[href]"]),
        ("title", &["h1.main-title", "h1.js-topic-title", ".topic-title h1", "h1"]),
        ("crumbs", &[".breadcrumbs a span", ".breadcrumbs a", "#breadcrumbs a"]),
    ]),
    ("phpbb", &[
        ("forums", &["a.forumtitle[href]", "a.forumlink[href]", "a.forum-title[href]", "h2.forumtitle a[href]",
                     ".forum-name a[href]"]),
        ("items", &["li.row:has(a.topictitle)", "tr:has(> td a.topictitle)", "dl:has(a.topictitle)", "div.row.viewforum"]),
        ("item_link", &["a.topictitle[href]"]),
        ("item_replies", &["dd.posts", "td.posts", "span.postdetails", "td.row2 span.postdetails"]),
        ("item_last", &["dd.lastpost time", "dd.lastpost span", "dd.lastpost", "td.lastpost", "td:nth-last-of-type(1)"]),
        ("next", &["li.arrow.next a[href]", "a.arrow-right[href]", "li.next a[href]", "a[rel=next]",
                   ".pagination a.button[rel=next]"]),
        ("posts", &["div.post:has(div.content)", "div.post:has(.postbody)", "div.row.post", "tr:has(> td span.postbody)",
                    "tr:has(> td div.postbody)", "div.post"]),
        ("body", &["div.content", "div.postbody div.content", "div.postbody", "span.postbody", "td.postbody", ".post-text",
                   ".postText"]),
        ("author", &[".author .username", ".author .username-coloured", "p.author strong a", ".author strong",
                     "div.auteur a", "div.auteur", "span.auteur", "span.name", ".postprofile dt a", ".username"]),
        ("date", &[".author time", "p.author", "span.date", "div.date", ".postdetails", "td.postdetails", ".post-date"]),
        ("link", &["p.author a[href*='#p']", "h3 a[href*='#p']", "span.date a[href*='post']", "a[href*='#p'][title]"]),
        ("title", &["h2.topic-title a", "h2.topic-title", "h1 a", "h1", "h2 a", "h3.first a", "a.maintitle"]),
        ("crumbs", &[".breadcrumbs .crumb a span", ".breadcrumbs a", "li.icon-home a", "a.ariane2", "span.nav a"]),
    ]),
    ("mybb", &[
        ("forums", &["a[href*='forumdisplay.php?fid=']", "td.trow1 strong a[href*='Forum-']", "a[href*='Forum-']"]),
        ("items", &["tr.inline_row", "tr:has(span[id^=tid_])", "tr:has(a[href*='showthread.php?tid='])"]),
        ("item_link", &["span[id^=tid_] a[href]", "span.subject_new a[href]", "span.subject_old a[href]",
                        "a[href*='Thread-']", "a[href*='showthread.php?tid=']"]),
        ("item_replies", &["a[href*='whoposted']", "td:nth-of-type(4)"]),
        ("item_last", &["span.lastpost", "td:nth-last-of-type(1) span.smalltext", "td:nth-last-of-type(1)"]),
        ("next", &["a.pagination_next[href]", "link[rel=next]"]),
        ("posts", &["div.post[id^=post_]", "div.post", "table[id^=post_]"]),
        ("body", &["div.post_body", "div[id^=pid_]", ".post_content"]),
        ("author", &[".author_information .largetext a", ".post_author .largetext a", ".largetext a", ".author a",
                     ".post_author strong"]),
        ("date", &["span.post_date span[title]", "span.post_date", ".post_head .smalltext", ".post_date"]),
        ("link", &[".post_head a[href*='pid']", "a[href*='#pid']", "a[href*='pid=']"]),
        ("title", &["td.thead strong", ".thead h1", "h1", "title"]),
        ("crumbs", &[".navigation a", "#breadcrumb a"]),
    ]),
    ("ips", &[
        ("forums", &["h4.ipsDataItem_title a[href*='/forum/']", ".cForumRow .ipsDataItem_title a[href]",
                     "a[href*='/forum/'][data-ipshover]", ".ipsData__title a[href*='/forum/']", ".cForumTitle a[href]"]),
        ("items", &["li.ipsDataItem[data-rowid]", "li.ipsDataItem", ".ipsData__item", "li[data-rowid]"]),
        ("item_link", &["span.ipsType_break a[href*='/topic/']", "h4.ipsDataItem_title a[href*='/topic/']",
                        "a[href*='/topic/'][data-ipshover]", ".ipsData__title a[href]", "a[href*='/topic/']"]),
        ("item_replies", &[".ipsDataItem_stats li:first-child .ipsDataItem_stats_number", ".ipsDataItem_stats_number",
                           ".ipsData__stats li:first-child", ".ipsData__stats"]),
        ("item_last", &[".ipsDataItem_lastPoster time", "time", ".ipsData__last time"]),
        ("next", &["li.ipsPagination_next:not(.ipsPagination_inactive) a[href]", "a[rel=next]", "link[rel=next]",
                   ".ipsPagination__next a[href]"]),
        ("posts", &["article[id^=elComment_]", "article.ipsComment", "article.ipsEntry", "div[data-commentid]"]),
        ("body", &["div[data-role=commentContent]", ".cPost_contentWrap [data-role=commentContent]", ".ipsType_richText",
                   ".ipsRichText", ".ipsComment_content"]),
        ("author", &[".cAuthorPane_author a", "aside h3 a", "aside h3 strong", "[itemprop=author] [itemprop=name]",
                     ".ipsEntry__author-name a", ".cAuthorPane_author"]),
        ("date", &["div.ipsComment_meta time", ".ipsType_reset time", "time[datetime]", "time"]),
        ("link", &["a[href*='comment='][data-ipstooltip]", "div.ipsComment_meta a[href*='comment=']", "a[href*='#comment-']"]),
        ("title", &["h1.ipsType_pageTitle", ".ipsPageHeader h1", "h1"]),
        ("crumbs", &["nav.ipsBreadcrumb li a span", ".ipsBreadcrumb a", "nav.ipsBreadcrumb a"]),
    ]),
    ("smf", &[
        ("forums", &["a.subject[href*='board=']", ".board_name a[href]", "td.info a[href*='board=']", "a[href*='?board=']"]),
        ("items", &["tr:has(span[id^=msg_])", "div.windowbg:has(span[id^=msg_])", "div.message_index_title"]),
        ("item_link", &["span[id^=msg_] a[href*='topic=']", "span[id^=msg_] a[href]", "a[href*='topic=']"]),
        ("item_replies", &["td.stats", "div.board_stats p", ".stats", "td.replies"]),
        ("item_last", &["td.lastpost", "div.lastpost", ".lastpost"]),
        ("next", &["a.nav_page:has(.next_page)", "a[rel=next]", "link[rel=next]"]),
        ("posts", &["div.post_wrapper", "div[id^=msg]:has(div.inner)", "table:has(div.post)"]),
        ("body", &["div.inner[id^=msg_]", "div.post div.inner", "div.post", "div.list_posts"]),
        ("author", &["div.poster h4 a", ".poster h4", "td.poster_info b a", ".poster a"]),
        ("date", &[".keyinfo .smalltext", ".postinfo a.smalltext", ".keyinfo", ".postarea .smalltext"]),
        ("link", &[".keyinfo a[href*='msg']", "h5 a[href*='msg']", "a[href*='#msg']"]),
        ("title", &["#top_subject", "h3.catbg", "#forumposts h3", "h1", "title"]),
        ("crumbs", &[".navigate_section li a span", ".linktree a span", ".navigate_section a"]),
    ]),
    ("forumotion", &[
        ("forums", &["a.forumtitle[href]", "a.forumlink[href]", "h3.hierarchy a[href]", "a[href^='/f'][href*='-']"]),
        ("items", &["li.row:has(a.topictitle)", "tr:has(> td a.topictitle)", "dl:has(a.topictitle)"]),
        ("item_link", &["a.topictitle[href]"]),
        ("item_replies", &["dd.posts", "td.posts", ".posts", "td.row2 span.postdetails"]),
        ("item_last", &["dd.lastpost span", "dd.lastpost", "td.lastpost", "td:nth-last-of-type(1)"]),
        ("next", &["a.pag-img[rel=next]", "a[rel=next]", "link[rel=next]", ".pagination a:has(img[alt*='uiv'])"]),
        ("posts", &["div.post:has(div.content)", "div.post", "tr.post", "table.post", "div.post-entry", ".post-container"]),
        ("body", &["div.content", "div.postbody div.content", "div.postbody", "td.postbody", "div.post-entry", ".post-content"]),
        ("author", &[".author a", ".postprofile-name a", ".postprofile dt a", ".name a", ".name strong", "span.name"]),
        ("date", &[".author", ".topic-date", ".postdetails", "span.postdetails", ".post-date", ".date"]),
        ("link", &["a[href*='#'][href*='p']", ".topic-title a[href]"]),
        ("title", &["h1.page-title a", "h1.page-title", "h1", "a.maintitle"]),
        ("crumbs", &[".sub-header-path a", ".breadcrumbs a", ".nav a"]),
    ]),
    ("vanilla", &[
        ("forums", &[".CategoryName a[href]", "a.Title[href*='/categories/']", ".ItemCategory a[href]"]),
        ("items", &["li.ItemDiscussion", "tr.ItemDiscussion", ".DataList.Discussions li.Item", ".DiscussionsTable tr"]),
        ("item_link", &["a.Title[href]", ".Title a[href]", "a[href*='/discussion/']"]),
        ("item_replies", &[".CommentCount .Number", ".MItem.MCount.CommentCount", ".BigCount.CountComments .Number",
                           ".CountComments"]),
        ("item_last", &[".LastCommentDate time", ".MItem.LastCommentDate", "time"]),
        ("next", &["a.Next[href]", "link[rel=next]", "a[rel=next]"]),
        ("posts", &["li.ItemDiscussion", "div.ItemDiscussion", "li.ItemComment", "li.Item.Comment", "div.Comment"]),
        ("body", &[".Message.userContent", ".Message", ".userContent"]),
        ("author", &["a.Username", ".Username", ".Author a"]),
        ("date", &["time[datetime]", ".DateCreated time", ".MItem.DateCreated", "time"]),
        ("link", &["a.Permalink[href]", ".DateCreated a[href]", "a[href*='/discussion/comment/']"]),
        ("title", &["h1", ".PageTitle h1"]),
        ("crumbs", &[".Breadcrumbs a", ".BreadcrumbsBox a"]),
    ]),
    ("woltlab", &[
        ("forums", &["a.boardLink[href]", "h3.boardTitle a[href]", ".wbbBoardList a.boardLink[href]"]),
        ("items", &["li.wbbThread", "ol.wbbThreadList > li", "li.columnSubject", ".tabularListRow"]),
        ("item_link", &["a.wbbTopicLink[href]", "a.messageGroupLink[href]", "h3 a[href*='/thread/']"]),
        ("item_replies", &[".wbbStats dd", ".columnStats dd", ".messageGroupStats dd", ".stats dd"]),
        ("item_last", &["woltlab-core-date-time", ".wbbLastPost time", ".columnLastPost time", "time"]),
        ("next", &["a.pageNavigationNext[href]", "link[rel=next]", "a[rel=next]"]),
        ("posts", &["article.wbbPost", "li.wbbPost", "article.message", "div.message.wbbPost"]),
        ("body", &[".messageText", "[itemprop=text]", ".messageBody"]),
        ("author", &[".messageAuthor a.username", "a.username", "[itemprop=author] [itemprop=name]", ".username"]),
        ("date", &["woltlab-core-date-time", "time.datetime", "time", ".messageHeader time"]),
        ("link", &["a.wsShareButton[href]", ".messageHeader a.permalink[href]", "a[href*='postID=']", "a[href*='#post']"]),
        ("title", &["h1.contentTitle", ".contentHeaderTitle h1", "h1"]),
        ("crumbs", &[".breadcrumbs a span", ".breadcrumbs a"]),
    ]),
    ("discourse", &[
        ("forums", &["a.category-title-link[href]", ".category-name a[href]", "a[href*='/c/']"]),
        ("items", &["tr.topic-list-item", "div.topic-list-item", "span.link-top-line"]),
        ("item_link", &["a.title[href]", "a.raw-topic-link[href]", "a[itemprop=url][href]", "a[href*='/t/']"]),
        ("item_replies", &[".posts", ".replies", "span.posts"]),
        ("item_last", &[".activity", "td.age", "time"]),
        ("next", &["a[rel=next]", "link[rel=next]", "span[itemprop=pagination] a"]),
        ("posts", &["div.topic-body", "div[itemprop=comment]", "div.post[itemprop]", "article.boxed"]),
        ("body", &["div.post[itemprop=text]", "div.cooked", ".post"]),
        ("author", &["span.creator a", "[itemprop=author] [itemprop=name]", ".username a", ".creator"]),
        ("date", &["time[datetime]", "meta[itemprop=datePublished]@content", "span.crawler-post-infos time", ".post-time"]),
        ("link", &["a.post-date[href]", "a[itemprop=url][href]"]),
        ("title", &["h1 a", "h1", "#topic-title h1"]),
        ("crumbs", &[".category-breadcrumb a", "span.category-name"]),
    ]),
];

static GENERIC: Prof = &[
    ("next", &["a[rel=next]", "link[rel=next]", "a.next[href]", "li.next a[href]", "a.pagination_next[href]",
               "a[aria-label*='Next'][href]", "a[title*='Next'][href]", "a[title*='Suivant'][href]"]),
    ("body", &[".bbWrapper", ".messageText", "div[id^=post_message_]", ".postcontent", ".post_body", ".post-body",
               ".postbody", ".post-content", ".postContent", ".post_message", ".message-body", ".cooked",
               ".ipsType_richText", ".entry-content", ".comment-body", ".comment-content", ".messageContent",
               ".post-text", ".post_text", ".postText", ".post-message", ".forumpost", ".message-text", "div.content"]),
    ("author", &["[data-author]@data-author", ".username", ".author", ".auteur", ".poster", ".postauthor",
                 ".post-author", ".user-name", ".bigusername", "[itemprop=author]", ".name", ".uname",
                 "a[href*='member']", "a[href*='profile']", "a[href*='mode=viewprofile']"]),
    ("date", &["time[datetime]", "[data-time]", "[data-timestamp]", ".post-date", ".postdate", ".post_date", ".date",
               ".datetime", ".DateTime", ".timestamp", ".published", "[itemprop=datePublished]", ".postdetails", ".time"]),
    ("link", &["a[href*='#post']", "a[href*='#p']", "a[href*='#msg']", "a[href*='post']"]),
    ("crumbs", &[".breadcrumb a", ".breadcrumbs a", "nav[aria-label*='readcrumb'] a", "[itemtype*='BreadcrumbList'] a",
                 "ol.breadcrumb a"]),
];

fn prof_list(eng: &str, key: &str) -> Vec<&'static str> {
    PROFILES
        .iter()
        .find(|(e, _)| *e == eng)
        .and_then(|(_, p)| p.iter().find(|(k, _)| *k == key))
        .map(|(_, v)| v.to_vec())
        .unwrap_or_default()
}

fn generic_list(key: &str) -> Vec<&'static str> {
    GENERIC.iter().find(|(k, _)| *k == key).map(|(_, v)| v.to_vec()).unwrap_or_default()
}

fn with_generic(eng: &str, key: &str) -> Vec<&'static str> {
    let mut v = prof_list(eng, key);
    v.extend(generic_list(key));
    v
}

pub static THREAD_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)showthread\.php|/threads?/|viewtopic\.php|/topic/|/topics/|[?&]topic=\d|Thread-|-t\d+(?:-\d+)?\.html?$|/t\d+(?:p\d+)?-|/discussion/\d+|/thread-\d+|/sujet|/questions?/\d+|[?&]tid=\d+|/t/[^/]+/\d+|/d/\d+|/conversation/",
    )
    .unwrap()
});
pub static FORUM_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)forumdisplay\.php|/forums?/[^?#]*$|/forums?/[\w%.-]+\.\d+/?$|viewforum\.php|[?&]board=\d|Forum-|-f\d+(?:-\d+)?\.html?$|/f\d+(?:p\d+)?-|/c/[\w%-]+|/categories/|/board/|[?&]fid=\d|/forum-\d+|/subforum|/section/",
    )
    .unwrap()
});
pub static EXCLUDE_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)login|log-in|logout|log-out|register|signup|sign-up|lost-?password|lostpw|resetpassword|",
        r"/members?/|member\.php|memberlist|/profile|usercp|ucp\.php|privmsg|private\.php|pm\.php|/conversations|",
        r"sendmessage|newreply|newthread|post-thread|posting\.php|/reply|report|/search|search\.php|calendar|",
        r"faq\.php|/faq|/help|whats-new|online\.php|/online|/tags?/|attachment|/attachments|misc\.php|printthread|",
        r"showpost\.php|mode=(?:reply|quote|post|edit|delete|report)|do=(?:add|new|post|edit|reply|sendtofriend|",
        r"markread|getdaily|whoposted)|action=(?:post|reply|profile|login|register|search|calendar|stats|who|help|pm|",
        r"printpage|emailuser|markasread|unread|unreadreplies|recent|mlist)|",
        r"\.(?:jpe?g|png|gif|webp|svg|bmp|ico|pdf|zip|rar|7z|exe|bin|mp4|avi|mp3|css|js|xml|rss|atom)(?:\?|$)|",
        r"/feed|rss|external\.php|mark-?read|markread|subscription|subscribe|view=(?:next|previous|print|unread)|",
        r"[?&](?:sort|order|direction|prefix_id|daysprune|f[a-z]*filter)=|/latest\.json|/goto/|/redirect|",
        r"newposts|getnewpost|lastpost|/unread|/watched|/bookmarks|/whats-new|/admin|modcp|moderator|social-groups|",
        r"galleryhome|/gallery|/album|/blogs?(?:/|$)|/articles?(?:/|$)|/activity|/media/|/resources/|/marketplace|",
        r"/classifieds|/store|/shop|/donate|/upgrade|/payments|/contact|/privacy|/terms|/rules|/cookies"
    ))
    .unwrap()
});

// ------------------------------------------------------------------------------ analyse
/// Analyse une page de forum quelconque.
pub fn analyze(html: &str, url: &str, engine: Option<&str>, lang: Option<&str>) -> PageData {
    let mut doc = parse_html(html);
    let mut eng = match engine {
        Some(e) if !e.is_empty() && e != "auto" && e != "generic" => e.to_string(),
        _ => detect_engine(html, url),
    };
    if eng == "vbulletin" && (html.contains("js-topic-item") || html.contains("b-post__")) {
        eng = "vbulletin5".into();
    }
    let mut data = PageData { engine: eng.clone(), ..Default::default() };
    data.has_login_form = doc_select(&doc, "input[type]")
        .iter()
        .any(|i| attr(*i, "type").is_some_and(|t| t.strip_suffix('\n').unwrap_or(t).eq_ignore_ascii_case("password")));
    data.title = page_title(&doc, &eng);
    let mut crumbs: Vec<String> = Vec::new();
    for sel in with_generic(&eng, "crumbs") {
        if css(sel).is_none() {
            continue;
        }
        crumbs = doc_select(&doc, sel)
            .into_iter()
            .map(|x| clean_spaces(&get_text(x, " ")))
            .filter(|c| !c.is_empty() && c.chars().count() < 120)
            .collect();
        if !crumbs.is_empty() && crumbs.iter().any(|c| LOGINISH.is_match(c)) {
            crumbs.clear(); // menu de connexion pris pour un fil d'Ariane
            continue;
        }
        if !crumbs.is_empty() {
            break;
        }
    }
    data.breadcrumb = crumbs;
    data.posts = posts(&mut doc, url, &eng, lang);
    data.threads = threads(&doc, url, &eng, lang);
    let turls: HashSet<String> = data.threads.iter().map(|t| t.url.clone()).collect();
    data.forums = forums(&doc, url, &eng, &turls);
    data.next_url = next_page(&doc, url, &eng);
    data
}

static TITLE_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+[|\-–—»]\s+").unwrap());

fn page_title(doc: &Html, eng: &str) -> String {
    let mut sels = prof_list(eng, "title");
    sels.push("h1");
    for sel in sels {
        if let Some(el) = doc_select_one(doc, sel) {
            let t = clean_spaces(&get_text(el, " "));
            if !t.is_empty() && t.chars().count() < 300 {
                return t;
            }
        }
    }
    let t = doc_select_one(doc, "title").map(|t| get_text(t, " ")).unwrap_or_default();
    let t = if t.is_empty() {
        String::new()
    } else {
        let c = clean_spaces(&t);
        TITLE_SPLIT.split(&c).next().unwrap_or("").to_string()
    };
    take_chars(&t, 300).to_string()
}

static REPLIES_RX: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::Regex::new(concat!(
        r"(?i)(\d{1,3}(?:[.,\x{00a0}\x{202f}]\d{3})+(?!\d)|\d+(?:[.,]\d+)?[kKmM]?)\s*(?:r[ée]ponses?|replies|reply|respuestas?|risposte|respostas?|antworten|antwoorden|",
        r"ответ\w*|ردود|رد|cevap|odpowied\w*|comments?|commentaires?|responses?)(?![\w])|",
        r"(?:r[ée]ponses?|replies|antworten|respuestas|risposte|respostas|ответов|ردود)\s*[:：]?\s*",
        r"(\d{1,3}(?:[.,\x{00a0}\x{202f}]\d{3})+(?!\d)|\d+(?:[.,]\d+)?[kKmM]?)"
    ))
    .unwrap()
});
static DATE_IN_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}(?::\d{2})?)?|",
        r"\d{1,2}[/.\-]\d{1,2}[/.\-]\d{2,4}(?:,?\s+(?:à\s+)?\d{1,2}[:h]\d{2}(?:\s?[AaPp][Mm])?)?|",
        r"(?:[^\W\d_]{2,10}\.?,?\s+)?\d{1,2}(?:st|nd|rd|th|er)?\.?\s+[^\W\d_]{3,12}\.?,?\s+\d{4}(?:,?\s+(?:à\s+|at\s+|-\s+)?\d{1,2}[:h]\d{2}(?::\d{2})?(?:\s?[AaPp][Mm])?)?|",
        r"[^\W\d_]{3,12}\.?\s+\d{1,2}(?:st|nd|rd|th)?,?\s+\d{4}(?:,?\s+(?:at\s+)?\d{1,2}:\d{2}(?::\d{2})?(?:\s?[AaPp][Mm])?)?|",
        r"(?:today|yesterday|aujourd'hui|hier|hoy|ayer|oggi|ieri|hoje|ontem|heute|gestern|сегодня|вчера|اليوم|أمس|bugün|dün|",
        r"dzisiaj|wczoraj)[,\s]*(?:à\s+|at\s+)?(?:\d{1,2}[:h]\d{2}(?:\s?[AaPp][Mm])?)?"
    ))
    .unwrap()
});

pub fn dates_in_text(text: &str, lang: Option<&str>) -> Vec<(NaiveDateTime, String)> {
    DATE_IN_TEXT
        .find_iter(text)
        .filter_map(|m| parse_date(m.as_str(), lang, None).map(|d| (d, m.as_str().to_string())))
        .collect()
}

/// Remonte depuis le lien d'un sujet jusqu'à la ligne de liste qui ne contient que ce sujet.
fn row_of<'a>(a: ElementRef<'a>, link_ids: &HashSet<NodeId>) -> ElementRef<'a> {
    let mut row = a;
    let canon = page_canon(attr(a, "href").unwrap_or(""));
    for _ in 0..7 {
        let Some(parent) = parent_el(row) else { break };
        if matches!(name(parent), "body" | "html" | "table" | "tbody" | "ul" | "ol") {
            break;
        }
        let mut others: HashSet<Option<String>> = select_all(parent, "a[href]")
            .into_iter()
            .filter(|x| link_ids.contains(&x.id()))
            .map(|x| page_canon(attr(x, "href").unwrap_or("")))
            .collect();
        if let Some(c) = &canon {
            others.remove(&Some(c.clone()));
        }
        if !others.is_empty() {
            break;
        }
        row = parent;
    }
    row
}

static STICKY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)sticky|announce|pinned|epingl|sticked|post-it|annonce").unwrap());

fn text_of(el: ElementRef, selectors: &[&str], maxlen: usize) -> String {
    let (found, val) = first(el, selectors);
    if let Some(v) = val.filter(|v| !v.is_empty()) {
        return take_chars(&v, maxlen).to_string();
    }
    match found {
        Some(f) => take_chars(&clean_spaces(&get_text(f, " ")), maxlen).to_string(),
        None => String::new(),
    }
}

/// Premier sélecteur qui trouve un élément (« sel@attr » : valeur d'attribut non vide).
fn first<'a>(el: ElementRef<'a>, selectors: &[&str]) -> (Option<ElementRef<'a>>, Option<String>) {
    for sel in selectors {
        let (s, at) = match sel.split_once('@') {
            Some((s, a)) => (s, Some(a)),
            None => (*sel, None),
        };
        let found = if s.is_empty() {
            Some(el)
        } else {
            if css(s).is_none() {
                continue;
            }
            select_one(el, s)
        };
        let Some(found) = found else { continue };
        if let Some(a) = at {
            if let Some(v) = attr(found, a).filter(|v| !v.is_empty()) {
                return (Some(found), Some(v.trim().to_string()));
            }
            continue;
        }
        return (Some(found), None);
    }
    (None, None)
}

fn threads(doc: &Html, url: &str, eng: &str, lang: Option<&str>) -> Vec<ThreadLink> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pairs: Vec<(ElementRef, ElementRef)> = Vec::new();
    let item_link = prof_list(eng, "item_link");
    let mut items: Vec<ElementRef> = Vec::new();
    for sel in prof_list(eng, "items") {
        let r = doc_select(doc, sel);
        if !r.is_empty() {
            items = r;
            break;
        }
    }
    for it in &items {
        let mut a: Option<ElementRef> = None;
        for sel in &item_link {
            if css(sel).is_none() {
                continue;
            }
            let cands: Vec<(ElementRef, usize)> = select_all(*it, sel)
                .into_iter()
                .filter(|c| attr(*c, "href").is_some_and(|h| !h.is_empty()))
                .map(|c| (c, link_text(c).chars().count()))
                .filter(|(_, n)| *n > 0)
                .collect();
            if !cands.is_empty() {
                // le lien le plus long du titre est le vrai sujet (les autres sont des préfixes / pages)
                let mut best = cands[0];
                for c in &cands[1..] {
                    if c.1 > best.1 {
                        best = *c;
                    }
                }
                a = Some(best.0);
                break;
            }
        }
        if let Some(a) = a {
            pairs.push((*it, a));
        }
    }
    if pairs.is_empty() {
        let mut links: Vec<ElementRef> = Vec::new();
        for sel in &item_link {
            links = if css(sel).is_some() {
                doc_select(doc, sel)
                    .into_iter()
                    .filter(|x| attr(*x, "href").is_some_and(|h| !h.is_empty()) && !link_text(*x).is_empty())
                    .collect()
            } else {
                vec![]
            };
            if !links.is_empty() {
                break;
            }
        }
        let ids: HashSet<NodeId> = links.iter().map(|x| x.id()).collect();
        pairs = links.iter().map(|x| (row_of(*x, &ids), *x)).collect();
    }
    let item_replies = prof_list(eng, "item_replies");
    let item_last = prof_list(eng, "item_last");
    for (it, a) in pairs {
        let Some(u) = clean_url(attr(a, "href").unwrap_or(""), Some(url)) else { continue };
        if EXCLUDE_URL.is_match(&u) {
            continue;
        }
        let cn = page_canon(&u);
        if !seen.insert(cn) {
            continue;
        }
        let mut replies: Option<i64> = None;
        for sel in &item_replies {
            let txt = text_of(it, &[sel], 120);
            if !txt.is_empty() {
                if let Some(c) = parse_count(&txt) {
                    replies = Some(c);
                    break;
                }
            }
        }
        let (mut last_date, mut last_raw): (Option<NaiveDateTime>, String) = (None, String::new());
        for sel in &item_last {
            if let Some(at) = sel.strip_prefix('@') {
                if let Some(v) = attr(it, at) {
                    if let Some(d) = date_from_value(v, true) {
                        last_date = Some(d);
                        last_raw = v.to_string();
                        break;
                    }
                }
                continue;
            }
            if css(sel).is_none() {
                continue;
            }
            let Some(el) = select_one(it, sel) else { continue };
            let (d, raw) = el_date(el, lang);
            if d.is_some() {
                last_date = d;
                last_raw = raw;
                break;
            }
            if !raw.is_empty() && last_raw.is_empty() {
                last_raw = raw;
            }
        }
        let mut row_text: Option<String> = None;
        if replies.is_none() {
            let rt = clean_spaces(&get_text(it, " "));
            if let Ok(Some(m)) = REPLIES_RX.captures(&rt) {
                let g = m.get(1).or_else(|| m.get(2)).map(|x| x.as_str()).unwrap_or("");
                replies = parse_count(g);
            }
            row_text = Some(rt);
        }
        if last_date.is_none() {
            let rt = row_text.unwrap_or_else(|| clean_spaces(&get_text(it, " ")));
            let found = dates_in_text(&rt, lang);
            if !found.is_empty() {
                let mut best = &found[0];
                for f in &found[1..] {
                    if f.0 > best.0 {
                        best = f;
                    }
                }
                last_date = Some(best.0);
                last_raw = best.1.clone();
            }
        }
        let cls = format!("{} {}", class_str(it), take_chars(&clean_spaces(&get_text(it, " ")), 60));
        out.push(ThreadLink {
            url: u,
            title: link_text(a),
            replies,
            last_raw: take_chars(&last_raw, 80).to_string(),
            last_date,
            sticky: STICKY.is_match(&cls),
        });
    }
    if out.is_empty() {
        out = generic_threads(doc, url);
    }
    out
}

static NUMERIC_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:[\d\s.,»«›‹>]+|(?:page\s*)?\d+)$").unwrap());

fn generic_threads(doc: &Html, url: &str) -> Vec<ThreadLink> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for a in doc_select(doc, "a[href]") {
        let Some(u) = clean_url(attr(a, "href").unwrap_or(""), Some(url)) else { continue };
        if EXCLUDE_URL.is_match(&u) || !THREAD_URL.is_match(&u) {
            continue;
        }
        let t = link_text(a);
        if t.chars().count() < 6 || NUMERIC_LINK.is_match(&t) {
            continue;
        }
        if !seen.insert(page_canon(&u)) {
            continue;
        }
        out.push(ThreadLink { url: u, title: t, ..Default::default() });
    }
    out
}

fn forums(doc: &Html, url: &str, eng: &str, thread_urls: &HashSet<String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut links: Vec<ElementRef> = Vec::new();
    for sel in prof_list(eng, "forums") {
        let r = doc_select(doc, sel);
        if !r.is_empty() {
            links = r;
            break;
        }
    }
    if links.is_empty() {
        links = doc_select(doc, "a[href]")
            .into_iter()
            .filter(|a| {
                let h = attr(*a, "href").unwrap_or("");
                FORUM_URL.is_match(&clean_url(h, Some(url)).unwrap_or_default()) && !THREAD_URL.is_match(h)
            })
            .collect();
    }
    for a in links {
        let Some(u) = attr(a, "href").and_then(|h| clean_url(h, Some(url))) else { continue };
        if thread_urls.contains(&u) || EXCLUDE_URL.is_match(&u) {
            continue;
        }
        if !seen.insert(page_canon(&u)) {
            continue;
        }
        out.push((u, link_text(a)));
    }
    out
}

static NEXT_SKIP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)view=(?:next|previous)|newest|unread").unwrap());
static VIEW_NP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"view=(?:next|previous)").unwrap());
static NEXT_WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:suivante?|next|siguiente|successiv[ao]|próxima|weiter|nächste|volgende|следующая|التالي|sonraki|następna)\s*[›»>]*|[›»>])$")
        .unwrap()
});
const CURRENT_PAGE: &str = "[aria-current=page], .pagination .active, .pagination strong, .pagination .current, \
    span.current, li.active, .pagenav strong, .pagelinks strong, span.current_page, .pageNav-page--current, \
    .PageNav .currentPage, .ipsPagination_active";

/// `int(txt) if txt.isdigit()` (les exposants « ² » feraient échouer int() en Python : ignorés ici).
fn py_isdigit_int(s: &str) -> Option<i64> {
    if s.is_empty() || !s.chars().all(|c| nd_value(c).is_some()) {
        return None;
    }
    ascii_digits(s).parse().ok()
}

fn next_page(doc: &Html, url: &str, eng: &str) -> Option<String> {
    let cur = page_canon(url);
    let here = clean_url(url, None);
    for sel in with_generic(eng, "next") {
        if css(sel).is_none() {
            continue;
        }
        for el in doc_select(doc, sel) {
            let Some(href) = attr(el, "href").filter(|h| !h.is_empty()) else { continue };
            if href.starts_with('#') || href.starts_with("javascript") || NEXT_SKIP.is_match(href) {
                continue;
            }
            let Some(u) = clean_url(href, Some(url)) else { continue };
            if Some(&u) == here.as_ref() || page_canon(&u) != cur {
                continue;
            }
            return Some(u);
        }
    }
    // repli : lien dont le texte est « suivant » / « next » / numéro de page courante + 1
    for a in doc_select(doc, "a[href]") {
        let t = link_text(a).to_lowercase();
        if NEXT_WORD.is_match(&t) {
            if let Some(u) = clean_url(attr(a, "href").unwrap_or(""), Some(url)) {
                if Some(&u) != here.as_ref() && page_canon(&u) == cur && !VIEW_NP.is_match(&u) {
                    return Some(u);
                }
            }
        }
    }
    let mut current: Option<i64> = None;
    for el in doc_select(doc, CURRENT_PAGE) {
        if let Some(n) = py_isdigit_int(&link_text(el)) {
            current = Some(n);
            break;
        }
    }
    if let Some(c) = current.filter(|c| *c != 0) {
        let want = (c + 1).to_string();
        for a in doc_select(doc, "a[href]") {
            if link_text(a) == want {
                if let Some(u) = clean_url(attr(a, "href").unwrap_or(""), Some(url)) {
                    if page_canon(&u) == cur {
                        return Some(u);
                    }
                }
            }
        }
    }
    None
}

fn post_containers(doc: &Html, eng: &str) -> Vec<NodeId> {
    for sel in prof_list(eng, "posts") {
        if css(sel).is_none() {
            continue;
        }
        let res: Vec<ElementRef> = doc_select(doc, sel).into_iter().filter(|r| has_text(*r)).collect();
        if !res.is_empty() {
            // éliminer les conteneurs imbriqués
            let ids: HashSet<NodeId> = res.iter().map(|r| r.id()).collect();
            return res
                .into_iter()
                .filter(|r| !r.ancestors().any(|p| ids.contains(&p.id())))
                .map(|r| r.id())
                .collect();
        }
    }
    vec![]
}

static POSTISH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)post|message|comment|reply|entry").unwrap());

/// Conteneurs de messages trouvés à partir des blocs de contenu répétés.
fn generic_containers(doc: &Html, body_sels: &[&str]) -> Vec<NodeId> {
    for sel in body_sels {
        if css(sel).is_none() {
            continue;
        }
        let bodies: Vec<ElementRef> =
            doc_select(doc, sel).into_iter().filter(|b| get_text_strip(*b, "").chars().count() > 1).collect();
        if bodies.is_empty() {
            continue;
        }
        let ids: HashSet<NodeId> = bodies.iter().map(|b| b.id()).collect();
        let bodies: Vec<ElementRef> = bodies.into_iter().filter(|b| !b.ancestors().any(|p| ids.contains(&p.id()))).collect();
        let mut conts = Vec::new();
        for b in bodies {
            let mut cont = b;
            for _ in 0..6 {
                let Some(parent) = parent_el(cont) else { break };
                if matches!(name(parent), "body" | "html") {
                    break;
                }
                // le conteneur ne doit pas englober un autre message
                let inner = select_all(parent, sel).into_iter().filter(|x| ids.contains(&x.id())).count();
                if inner > 1 {
                    break;
                }
                cont = parent;
                let cls = format!("{} {}", class_str(cont), attr(cont, "id").unwrap_or(""));
                if POSTISH.is_match(&cls) && matches!(name(cont), "div" | "li" | "article" | "tr" | "table" | "section") {
                    break;
                }
            }
            conts.push(cont.id());
        }
        if !conts.is_empty() {
            return conts;
        }
    }
    vec![]
}

static ONLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s+(?:Offline|Online|Hors ligne|En ligne)$").unwrap());
static DIGITS2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{2,}").unwrap());
static POST_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:post|msg|p)_?\d{2,}").unwrap());

struct PostMeta {
    body: NodeId,
    author: String,
    date: Option<NaiveDateTime>,
    date_raw: String,
    ext_id: String,
    link: String,
}

fn post_meta(doc: &Html, cid: NodeId, url: &str, eng: &str, lang: Option<&str>, body_sels: &[&str]) -> Option<PostMeta> {
    let c = doc.tree.get(cid).and_then(ElementRef::wrap)?;
    if !c.ancestors().any(|a| a.id() == doc.tree.root().id()) {
        return None; // retiré de l'arbre par un message précédent
    }
    let mut body: Option<ElementRef> = None;
    for sel in body_sels {
        if css(sel).is_none() {
            continue;
        }
        if let Some(b) = select_one(c, sel) {
            if has_text(b) {
                body = Some(b);
                break;
            }
        }
    }
    let body = body?;
    let author = text_of(c, &with_generic(eng, "author"), 60);
    let author = ONLINE.replace(&author, "").to_string();
    let (mut date, mut date_raw): (Option<NaiveDateTime>, String) = (None, String::new());
    for sel in with_generic(eng, "date") {
        let (s, at) = match sel.split_once('@') {
            Some((s, a)) => (s, Some(a)),
            None => (sel, None),
        };
        if css(s).is_none() {
            continue;
        }
        let Some(el) = select_one(c, s) else { continue };
        if is_descendant(el, body.id()) {
            continue;
        }
        if let Some(a) = at {
            let v = attr(el, a).unwrap_or("");
            if let Some(d) = parse_date(v, None, None) {
                date = Some(d);
                date_raw = v.to_string();
                break;
            }
            continue;
        }
        let (d, raw) = el_date(el, lang);
        if d.is_some() {
            date = d;
            date_raw = raw;
            break;
        }
    }
    let mut ext_id = String::new();
    for k in ["id", "data-content", "data-node-id", "data-commentid", "data-post-id"] {
        if let Some(m) = attr(c, k).filter(|v| !v.is_empty()).and_then(|v| DIGITS2.find(v)) {
            ext_id = m.as_str().to_string();
            break;
        }
    }
    if ext_id.is_empty() {
        let under: Vec<ElementRef> = c.descendants().skip(1).filter_map(ElementRef::wrap).collect();
        let a = under
            .iter()
            .find(|e| name(**e) == "a" && attr(**e, "name").is_some_and(|n| DIGITS2.is_match(n)))
            .or_else(|| under.iter().find(|e| attr(**e, "id").is_some_and(|i| POST_ID.is_match(i))));
        if let Some(a) = a {
            let src = attr(*a, "name").filter(|v| !v.is_empty()).or_else(|| attr(*a, "id").filter(|v| !v.is_empty())).unwrap_or("");
            ext_id = DIGITS2.find(src).map(|m| m.as_str().to_string()).unwrap_or_default();
        }
    }
    let mut link = String::new();
    if let (Some(el), _) = first(c, &with_generic(eng, "link")) {
        if let Some(h) = attr(el, "href").filter(|h| !h.is_empty()) {
            link = clean_url(h, Some(url)).unwrap_or_default();
            if !link.is_empty() && !ext_id.is_empty() && !link.contains(&ext_id) {
                link.clear();
            }
        }
    }
    if link.is_empty() {
        link = clean_url(url, None).unwrap_or_else(|| url.to_string())
            + &if ext_id.is_empty() { String::new() } else { format!("#post{ext_id}") };
    }
    Some(PostMeta { body: body.id(), author, date, date_raw, ext_id, link })
}

fn posts(doc: &mut Html, url: &str, eng: &str, lang: Option<&str>) -> Vec<PostData> {
    let body_sels = with_generic(eng, "body");
    let mut containers = post_containers(doc, eng);
    if containers.is_empty() {
        containers = generic_containers(doc, &body_sels);
    }
    let mut out = Vec::new();
    for cid in containers {
        let Some(m) = post_meta(doc, cid, url, eng, lang, &body_sels) else { continue };
        let text = el_text_mut(doc, m.body);
        if text.chars().count() < 2 {
            continue;
        }
        out.push(PostData {
            content: take_chars(&text, 60000).to_string(),
            author: m.author,
            date_raw: take_chars(&m.date_raw, 120).to_string(),
            date: m.date,
            ext_id: m.ext_id,
            url: m.link,
        });
    }
    out
}

/// Dernier recours : texte principal d'une page (article, page de discussion non reconnue).
pub fn single_page_text(html: &str) -> String {
    let mut doc = parse_html(html);
    let ids: Vec<NodeId> = doc_select(&doc, "header, footer, nav, aside, script, style, noscript, form, .sidebar, #sidebar, .menu")
        .into_iter()
        .map(|e| e.id())
        .collect();
    for id in ids {
        if let Some(mut n) = doc.tree.get_mut(id) {
            n.detach();
        }
    }
    let mut best: Option<NodeId> = None;
    let mut best_len: i64 = 0;
    for el in doc_elements(&doc) {
        if !matches!(name(el), "article" | "main" | "div" | "section" | "td") {
            continue;
        }
        let txt_len = get_text_strip(el, " ").chars().count() as i64;
        let links_len: i64 =
            select_all(el, "a").into_iter().map(|a| get_text_strip(a, " ").chars().count() as i64).sum();
        let score = txt_len - 2 * links_len;
        if score > best_len {
            best = Some(el.id());
            best_len = score;
        }
    }
    match best {
        Some(id) => el_text_mut(&mut doc, id),
        None => String::new(),
    }
}

pub fn host_of(url: &str) -> String {
    super::fetcher::netloc_of(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_text() {
        assert_eq!(parse_count("1,234 réponses"), Some(1234));
        assert_eq!(parse_count("2.5k"), Some(2500));
        assert_eq!(parse_count("Réponses: 12"), Some(12));
        assert_eq!(parse_count("abc"), None);
        let mut doc = Html::parse_document(
            "<div id=b>Bonjour<br>la <b>suite</b><blockquote><cite>X</cite>citation</blockquote><p>para</p>\
             <img alt='Schéma faisceau' src='x.png'><img alt=':)' src='smile.gif'><script>x()</script></div>",
        );
        let id = doc_select_one(&doc, "#b").unwrap().id();
        assert_eq!(el_text_mut(&mut doc, id), "Bonjour\nla suite\npara\nSchéma faisceau");
        assert_eq!(parse_count("١٢ ردود"), Some(12));
        assert_eq!(parse_count("১২"), Some(12));
        assert_eq!(html_unescape("a &amp; b &eacute; &#39;c&#39; &lt;d&gt;"), "a & b é 'c' <d>");
    }
}
