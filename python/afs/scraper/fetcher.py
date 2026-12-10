"""Téléchargement poli : robots.txt, délai entre requêtes, reprises, cookies de session, connexion.

Les protections anti-robots (Cloudflare, DDoS-Guard...) ne sont PAS contournées : si un site présente
un défi, il est marqué « protégé » et sa collecte s'arrête. Les cookies de session ne servent qu'à lire,
avec le compte de l'utilisateur, les rubriques réservées aux membres.
"""
import codecs
import hashlib
import json
import os
import random
import re
import time
from urllib.parse import parse_qsl, urlencode, urljoin, urlparse, urlunparse

import requests
from bs4 import BeautifulSoup

from ..textnorm import fold


class FetchError(Exception):
    def __init__(self, msg, status=None):
        super().__init__(msg)
        self.status = status


class ProtectedError(FetchError):
    """Défi anti-robot (Cloudflare, DDoS-Guard, captcha...)."""


class LoginRequired(FetchError):
    """Contenu réservé aux membres."""


class RobotsDisallowed(FetchError):
    pass


def net_reason(exc):
    """(raison lisible, erreur définitive ?) pour une erreur réseau de requests."""
    s = str(exc)
    if isinstance(exc, requests.exceptions.ProxyError):
        m = re.search(r"Tunnel connection failed: (\d{3}[ \w]*)", s)
        extra = f" ({m.group(1).strip()})" if m else ""
        return "connexion bloquée par le proxy / pare-feu du réseau" + extra, True
    if isinstance(exc, requests.exceptions.SSLError):
        return "certificat SSL/TLS invalide ou connexion sécurisée impossible", True
    if re.search(r"NameResolution|Failed to resolve|getaddrinfo|Name or service not known|nodename nor servname|"
                 r"No address associated", s):
        return "nom de domaine introuvable (site fermé ou adresse erronée)", True
    if isinstance(exc, requests.Timeout):
        return "délai dépassé (site lent ou injoignable)", False
    if re.search(r"Connection refused|ECONNREFUSED|10061", s):
        return "connexion refusée par le serveur", False
    if re.search(r"Connection reset|ECONNRESET|10054|RemoteDisconnected|aborted", s):
        return "connexion interrompue par le serveur", False
    return exc.__class__.__name__, False


class StopRequested(Exception):
    pass


_CHALLENGE_STRONG = re.compile(
    r"cf_chl_|challenge-platform|cdn-cgi/challenge|cf-turnstile|<title>\s*Just a moment|"
    r"Attention Required! \| Cloudflare|DDoS-Guard|ddos-guard\.net|sucuri_cloudproxy|Sucuri WebSite Firewall|"
    r"_Incapsula_Resource|Pardon Our Interruption|px-captcha|Verifying you are human|"
    r"Checking your browser before accessing|Vérification que vous êtes humain|"
    r"Enable JavaScript and cookies to continue|aws-waf-token|awswaf", re.I)

LOGIN_MARKERS = re.compile(
    r"not logged in|must be logged|must be registered|need to (?:log ?in|register|be logged)|"
    r"requires you to be registered|do not have permission|don't have permission|you have no permission|"
    r"no permission to|members only|only registered members|log ?in or register|login or register|"
    r"réservé aux membres|vous devez (?:être|vous) (?:connecté|enregistré|inscrit|identifié|connecter|inscrire)|"
    r"vous n'(?:avez|êtes) pas (?:la permission|les droits|l'autorisation|autorisé|connecté)|veuillez vous (?:connecter|identifier)|"
    r"nicht eingeloggt|keine berechtigung|musst (?:dich )?(?:angemeldet|registriert)|"
    r"debe(?:s|rá)? (?:iniciar sesión|registrarse|estar registrado)|no tienes permiso|"
    r"devi (?:essere registrato|effettuare il login|essere loggato)|non hai il permesso|"
    r"(?:precisa|deve) (?:estar logado|se registrar|fazer login)|"
    r"يجب عليك (?:التسجيل|تسجيل الدخول)|ليس لديك صلاحي|عفوا، ليس لديك|"
    r"необходимо (?:войти|авторизоваться|зарегистрироваться)|у вас нет (?:прав|доступа)|"
    r"giriş yapmalısınız|üye olmalısınız|musisz (?:się zalogować|być zalogowany)", re.I)

SESSION_PARAMS = {"s", "sid", "phpsessid", "sessionid", "session", "jsessionid", "oscsid", "zenid", "utm_source",
                  "utm_medium", "utm_campaign", "utm_content", "utm_term", "fbclid", "gclid", "ref", "referrer",
                  "highlight", "hilit", "hl", "nojs", "styleid", "langid", "language", "theme"}


# ------------------------------------------------------------------------------ URL
def clean_url(url, base=None):
    """URL absolue, sans fragment ni paramètres de session."""
    if not url:
        return None
    url = url.strip()
    if url.startswith(("javascript:", "mailto:", "tel:", "data:", "#")):
        return None
    try:
        url = urljoin(base, url) if base else url
        p = urlparse(url)
    except ValueError:
        return None
    if p.scheme not in ("http", "https"):
        return None
    path = re.sub(r";(?:jsessionid|sid)=[^/?#]*", "", p.path, flags=re.I) or "/"
    q = [(k, v) for k, v in parse_qsl(p.query, keep_blank_values=True) if k.lower() not in SESSION_PARAMS]
    return urlunparse((p.scheme, p.netloc.lower(), path, "", urlencode(q, doseq=True), ""))


_PAGE_PATH = [
    (re.compile(r"/page[-/]?\d+/?$", re.I), "/"),                       # XenForo /page-2, vB /page2, IPS /page/2/
    (re.compile(r"(-[tf]\d+)-\d+(\.html?)$", re.I), r"\1\2"),            # phpBB SEO -t123-15.html
    (re.compile(r"/([tf]\d+)p\d+(-[^/]*)?$", re.I), r"/\1\2"),           # Forumactif /t123p15-titre
    (re.compile(r"(/discussion/\d+(?:/[^/]+)?)/p\d+$", re.I), r"\1"),     # Vanilla /p2
    (re.compile(r"/(?:latest|unread|post-\d+|page-\d+)/?$", re.I), "/"),  # XenForo
    (re.compile(r"(/thread-\d+)-\d+(\.html?)$", re.I), r"\1\2"),          # Discuz
]
_PAGE_PARAMS = {"page", "start", "pageno", "pagenumber", "pg", "pp", "sort", "order", "direction", "view",
                "pid", "p_id", "comment", "do", "action"}


def page_canon(url):
    """Identifiant d'un sujet ou d'un forum indépendant de la page (pagination supprimée)."""
    u = clean_url(url)
    if not u:
        return None
    p = urlparse(u)
    path = p.path
    for rx, rep in _PAGE_PATH:
        path = rx.sub(rep, path)
    params = parse_qsl(p.query, keep_blank_values=True)
    keys = {k.lower() for k, _ in params}
    out = []
    for k, v in params:
        kl = k.lower()
        if kl in _PAGE_PARAMS and kl not in ("do", "action"):
            continue
        if kl in ("do", "action") and v.lower() in ("findcomment", "getnewcomment", "getlastcomment", "lastpost",
                                                    "newpost", "showpost", "getlastpost", "getnewpost"):
            continue
        if kl == "p" and keys & {"t", "tid", "topic", "threadid"}:
            continue
        if kl == "f" and "t" in keys and "viewtopic" in path:
            continue
        if kl in ("topic", "board"):
            v = re.sub(r"^(\d+)\..*$", r"\1.0", v)
        out.append((k, v))
    if len(path) > 1:
        path = path.rstrip("/") or "/"
    return urlunparse((p.scheme, p.netloc, path, "", urlencode(out, doseq=True), ""))


def same_site(url, host):
    h = urlparse(url).netloc.lower()
    h = h[4:] if h.startswith("www.") else h
    host = host[4:] if host.startswith("www.") else host
    return h == host or h.endswith("." + host)


# ------------------------------------------------------------------------------ cookies
def parse_cookies(text, default_domain):
    """Cookies au format en-tête (« a=b; c=d »), Netscape (cookies.txt) ou JSON (extensions navigateur)."""
    text = (text or "").strip()
    out = []
    if not text:
        return out
    if text[:1] in "[{":
        try:
            data = json.loads(text)
            if isinstance(data, dict):
                data = data.get("cookies", [data])
            for c in data:
                if isinstance(c, dict) and c.get("name"):
                    out.append((c["name"], str(c.get("value", "")), c.get("domain") or default_domain,
                                c.get("path") or "/"))
            return out
        except ValueError:
            pass
    lines = [l for l in text.splitlines() if l.strip()]
    if any(l.count("\t") >= 6 for l in lines):
        for l in lines:
            if l.startswith("#") and not l.startswith("#HttpOnly_"):
                continue
            parts = l.split("\t")
            if len(parts) >= 7:
                dom = parts[0].replace("#HttpOnly_", "")
                out.append((parts[5], parts[6].strip(), dom, parts[2] or "/"))
        return out
    text = re.sub(r"^\s*cookie\s*:\s*", "", text, flags=re.I)
    for part in re.split(r";\s*|\n", text):
        if "=" in part:
            k, v = part.split("=", 1)
            if k.strip():
                out.append((k.strip(), v.strip(), default_domain, "/"))
    return out


# ------------------------------------------------------------------------------ robots.txt
class Robots:
    """Analyseur robots.txt avec jokers (* et $), règle la plus longue gagnante."""

    def __init__(self, text, agent="autoforumsearch"):
        self.rules = []
        self.crawl_delay = None
        self.sitemaps = []
        groups, cur_agents, cur_rules, cur_delay, last_was_agent = [], [], [], None, False
        for raw in (text or "").splitlines():
            line = raw.split("#", 1)[0].strip()
            if ":" not in line:
                continue
            k, v = line.split(":", 1)
            k, v = k.strip().lower(), v.strip()
            if k == "sitemap":
                self.sitemaps.append(v)
                continue
            if k == "user-agent":
                if not last_was_agent and (cur_agents or cur_rules):
                    groups.append((cur_agents, cur_rules, cur_delay))
                    cur_agents, cur_rules, cur_delay = [], [], None
                cur_agents.append(v.lower())
                last_was_agent = True
                continue
            last_was_agent = False
            if k in ("allow", "disallow"):
                cur_rules.append((k == "allow", v))
            elif k == "crawl-delay":
                try:
                    cur_delay = float(v)
                except ValueError:
                    pass
        if cur_agents or cur_rules:
            groups.append((cur_agents, cur_rules, cur_delay))
        chosen = None
        for agents, rules, delay in groups:
            if any(a != "*" and a in agent for a in agents):
                chosen = (rules, delay)
                break
        if chosen is None:
            for agents, rules, delay in groups:
                if "*" in agents:
                    chosen = (rules, delay)
                    break
        if chosen:
            self.crawl_delay = chosen[1]
            for allow, path in chosen[0]:
                if not path:
                    if not allow:
                        continue  # « Disallow: » vide = tout autoriser
                rx = re.escape(path).replace(r"\*", ".*")
                if rx.endswith(r"\$"):
                    rx = rx[:-2] + "$"
                self.rules.append((allow, len(path), re.compile(rx)))

    def allowed(self, url):
        p = urlparse(url)
        path = (p.path or "/") + (("?" + p.query) if p.query else "")
        best = None
        for allow, ln, rx in self.rules:
            if rx.match(path):
                if best is None or ln > best[1] or (ln == best[1] and allow):
                    best = (allow, ln)
        return True if best is None else best[0]


# ------------------------------------------------------------------------------ décodage
def decode_body(content, content_type=""):
    enc = None
    m = re.search(r"charset=[\"']?([\w\-]+)", content_type or "", re.I)
    if m:
        enc = m.group(1)
    if not enc:
        head = content[:6000].decode("ascii", "ignore")
        m = re.search(r"<meta[^>]+charset=[\"']?([\w\-]+)", head, re.I)
        if m:
            enc = m.group(1)
    if enc:
        enc = enc.lower()
        if enc in ("iso-8859-1", "latin-1", "latin1", "us-ascii", "ascii"):
            enc = "cp1252"
        try:
            codecs.lookup(enc)
        except LookupError:
            enc = None
    if not enc:
        try:
            return content.decode("utf-8")
        except UnicodeDecodeError:
            enc = "cp1252"
    return content.decode(enc, errors="replace")


class Response:
    def __init__(self, url, status, text, headers):
        self.url = url
        self.status = status
        self.text = text
        self.headers = headers

    def json(self):
        return json.loads(self.text)


def is_challenge(status, text, headers):
    h = {k.lower(): v for k, v in (headers or {}).items()}
    if h.get("cf-mitigated", "").lower() == "challenge":
        return True
    if "ddos-guard" in h.get("server", "").lower() and status in (403, 503):
        return True
    small = len(text or "") < 60000
    if (status in (403, 429, 503) or small) and _CHALLENGE_STRONG.search((text or "")[:60000]):
        # une page de forum normale contient beaucoup plus de liens
        return status in (403, 429, 503) or (text or "").count("<a ") < 25
    return False


# ------------------------------------------------------------------------------ Fetcher
class Fetcher:
    MAX_BYTES = 8 * 1024 * 1024

    def __init__(self, site, settings, stop_event=None, log=None):
        self.site = site
        self.settings = settings
        self.stop_event = stop_event
        self.log = log or (lambda msg: None)
        self.session = requests.Session()
        ua = (site.get("user_agent") or settings.get("user_agent") or "").strip()
        lang = site.get("lang") or "fr"
        accept_lang = {"fr": "fr-FR,fr;q=0.9,en;q=0.7", "ar": "ar,fr;q=0.8,en;q=0.7", "es": "es-ES,es;q=0.9,en;q=0.7",
                       "de": "de-DE,de;q=0.9,en;q=0.7", "it": "it-IT,it;q=0.9,en;q=0.7",
                       "pt": "pt-PT,pt;q=0.9,en;q=0.7", "ru": "ru-RU,ru;q=0.9,en;q=0.7"}.get(lang, "en-US,en;q=0.9,fr;q=0.8")
        self.session.headers.update({
            "User-Agent": ua,
            "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,application/json;q=0.8,*/*;q=0.7",
            "Accept-Language": accept_lang,
        })
        self.host = urlparse(site["url"]).netloc.lower()
        for name, value, domain, path in parse_cookies(site.get("cookies"), self.host):
            self.session.cookies.set(name, value, domain=domain.lstrip(".") if domain else self.host, path=path)
        d = site.get("delay")
        min_delay = float(os.environ.get("AFS_MIN_DELAY", "0.5"))
        self.delay = max(min_delay, float(d if d not in (None, "") else settings.get("delay", 2.0)))
        self.timeout = float(settings.get("timeout", 25))
        self.respect_robots = bool(settings.get("respect_robots", True)) and bool(site.get("respect_robots", 1))
        self._robots = {}
        self._last = 0.0
        self.requests = 0
        self.logged_in = False

    # -------------------------------------------------------------- pauses
    def _check_stop(self):
        if self.stop_event is not None and self.stop_event.is_set():
            raise StopRequested()

    def sleep(self, seconds):
        end = time.time() + seconds
        while True:
            self._check_stop()
            left = end - time.time()
            if left <= 0:
                return
            time.sleep(min(0.25, left))

    def _wait_turn(self):
        delay = self.delay
        rb = self._robots.get(self.host)
        if rb is not None and rb.crawl_delay:
            delay = max(delay, min(float(rb.crawl_delay), 60.0))
        wait = self._last + delay + (random.uniform(0, delay * 0.3) if delay > 0 else 0) - time.time()
        if wait > 0:
            self.sleep(wait)
        self._check_stop()

    # -------------------------------------------------------------- robots
    def robots(self, url):
        host = urlparse(url).netloc.lower()
        if host not in self._robots:
            rb = Robots("")
            try:
                r = self.session.get(f"{urlparse(url).scheme}://{host}/robots.txt", timeout=self.timeout)
                if r.status_code == 200 and "html" not in r.headers.get("Content-Type", "").lower():
                    rb = Robots(decode_body(r.content[:500000], r.headers.get("Content-Type", "")))
                elif r.status_code in (401, 403) and not is_challenge(r.status_code, r.text[:20000], r.headers):
                    rb = Robots("User-agent: *\nDisallow: /")  # convention : accès refusé => tout interdit
            except requests.RequestException:
                pass
            self._robots[host] = rb
        return self._robots[host]

    def allowed(self, url):
        if not self.respect_robots:
            return True
        return self.robots(url).allowed(url)

    # -------------------------------------------------------------- requêtes
    def request(self, url, method="GET", data=None, json_body=None, headers=None, check_robots=True,
                accept_json=False, allow_status=()):
        if check_robots and not self.allowed(url):
            raise RobotsDisallowed(f"Interdit par robots.txt : {url}")
        last_exc = None
        for attempt in range(3):
            self._wait_turn()
            self._last = time.time()
            self.requests += 1
            try:
                h = dict(headers or {})
                if accept_json:
                    h.setdefault("Accept", "application/json")
                r = self.session.request(method, url, data=data, json=json_body, headers=h, timeout=self.timeout,
                                         stream=True, allow_redirects=True)
                content = b""
                for chunk in r.iter_content(65536):
                    content += chunk
                    if len(content) > self.MAX_BYTES:
                        break
                r.close()
            except (requests.ConnectionError, requests.Timeout) as e:
                reason, permanent = net_reason(e)
                if permanent:   # inutile d'insister (proxy qui refuse, domaine inconnu, certificat invalide)
                    raise FetchError(f"Erreur réseau : {reason}") from e
                last_exc = reason
                self.log(f"Erreur réseau ({reason}), nouvel essai…")
                self.sleep(3 * (attempt + 1))
                continue
            except requests.RequestException as e:
                raise FetchError(f"Erreur réseau : {net_reason(e)[0]}") from e
            text = decode_body(content, r.headers.get("Content-Type", ""))
            status = r.status_code
            if is_challenge(status, text, r.headers):
                raise ProtectedError("Protection anti-robot détectée (Cloudflare / DDoS-Guard / captcha) : ce site "
                                     "refuse la collecte automatique, il n'est donc pas collecté. "
                                     "Consultez-le directement dans votre navigateur.", status)
            if status in (429, 503) and attempt < 2:
                ra = r.headers.get("Retry-After", "")
                wait = int(ra) if ra.isdigit() else 20 * (attempt + 1)
                self.log(f"Le site demande de ralentir (HTTP {status}), pause de {min(wait, 120)} s")
                self.sleep(min(wait, 120))
                continue
            if status in allow_status:
                return Response(r.url, status, text, r.headers)
            if status in (401, 403):
                if LOGIN_MARKERS.search(text[:200000]) or re.search(r'type=["\']?password', text[:200000], re.I):
                    raise LoginRequired("Contenu réservé aux membres (connexion requise).", status)
                raise FetchError(f"Accès refusé (HTTP {status})", status)
            if status >= 400:
                raise FetchError(f"HTTP {status}", status)
            return Response(r.url, status, text, r.headers)
        raise FetchError(f"Erreur réseau persistante : {last_exc}")

    def get(self, url, **kw):
        return self.request(url, **kw)

    def get_json(self, url, **kw):
        r = self.request(url, accept_json=True, **kw)
        try:
            return r.json()
        except ValueError as e:
            raise FetchError("Réponse JSON invalide") from e

    # -------------------------------------------------------------- connexion
    def login(self, login_url=None):
        """Connexion générique : trouve le formulaire contenant un mot de passe, le remplit et l'envoie."""
        user, pwd = (self.site.get("username") or "").strip(), self.site.get("password") or ""
        if not user or not pwd:
            return False, "Aucun identifiant renseigné."
        base = self.site["url"]
        candidates = [login_url] if login_url else []
        root = f"{urlparse(base).scheme}://{urlparse(base).netloc}"
        prefix = base if base.endswith("/") else base.rsplit("/", 1)[0] + "/"
        for p in ("login/", "login.php", "ucp.php?mode=login", "member.php?action=login", "index.php?action=login",
                  "login", "index.php?login/", "account/login", "user/login"):
            candidates.append(urljoin(prefix, p))
        candidates.append(base)
        candidates.append(root + "/login/")
        seen = set()
        for url in candidates:
            if not url or url in seen:
                continue
            seen.add(url)
            try:
                r = self.get(url, check_robots=False, allow_status=(401, 403, 404))
            except FetchError:
                continue
            if r.status >= 400 and r.status != 403:
                continue
            soup = BeautifulSoup(r.text, "lxml")
            form = None
            for f in soup.find_all("form"):
                if f.find("input", attrs={"type": re.compile("^password$", re.I)}):
                    form = f
                    break
            if form is None:
                continue
            fields = {}
            user_field = pass_field = None
            for inp in form.find_all(["input", "select", "textarea"]):
                name = inp.get("name")
                if not name:
                    continue
                typ = (inp.get("type") or "text").lower()
                if typ == "password":
                    pass_field = pass_field or name
                    continue
                if typ in ("checkbox", "radio"):
                    if inp.has_attr("checked") or re.search(r"remember|cookieuser|autologin|keep", name, re.I):
                        fields[name] = inp.get("value") or "1"
                    continue
                if typ in ("submit", "button", "image"):
                    if name and name not in fields and re.search(r"login|submit|connex", name, re.I):
                        fields[name] = inp.get("value") or "1"
                    continue
                fields[name] = inp.get("value") or ""
                if user_field is None and typ in ("text", "email") and re.search(
                        r"user|login|email|mail|ident|auth|pseudo|name|member", name, re.I):
                    user_field = name
            if not pass_field or not user_field:
                continue
            fields[user_field] = user
            fields[pass_field] = pwd
            if "vb_login_md5password" in fields:  # vBulletin 3/4
                md5 = hashlib.md5(pwd.encode("utf-8")).hexdigest()
                fields["vb_login_md5password"] = md5
                fields["vb_login_md5password_utf"] = md5
                fields[pass_field] = ""
            action = urljoin(r.url, form.get("action") or r.url)
            try:
                resp = self.request(action, method="POST", data=fields, headers={"Referer": r.url},
                                    check_robots=False, allow_status=(400, 401, 403))
            except FetchError as e:
                return False, f"Échec de la connexion : {e}"
            txt = resp.text
            ok = bool(re.search(r"logout|log-out|log out|sign out|déconnexion|se déconnecter|abmelden|"
                                r"cerrar sesión|esci|sair|выход|خروج|do=logout|action=logout|mode=logout", txt, re.I))
            if ok or fold(user) in fold(txt[:300000]):
                self.logged_in = True
                return True, "Connexion réussie."
            if re.search(r"captcha|recaptcha|hcaptcha", txt, re.I):
                return False, "Le formulaire de connexion demande un captcha : utilisez plutôt vos cookies de session."
            return False, "Connexion refusée (identifiants incorrects ou formulaire non reconnu)."
        return False, "Formulaire de connexion introuvable : renseignez l'URL de connexion ou utilisez vos cookies."
