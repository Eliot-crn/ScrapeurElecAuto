//! Fonctions d'URL au comportement identique à `urllib.parse` de Python 3.13 (urlsplit, urljoin,
//! parse_qsl, urlencode…) : les identifiants canoniques des sujets enregistrés par l'ancienne version
//! restent ainsi valables (pas de doublons après une MAJ).

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub params: String,
    pub query: String,
    pub fragment: String,
}

const USES_RELATIVE: [&str; 14] =
    ["", "ftp", "http", "gopher", "nntp", "imap", "wais", "file", "https", "shttp", "mms", "prospero", "rtsp", "rtsps"];
const USES_RELATIVE_MORE: [&str; 5] = ["rtspu", "sftp", "svn", "svn+ssh", "ws"];
const USES_NETLOC: [&str; 22] = [
    "", "ftp", "http", "gopher", "nntp", "telnet", "imap", "wais", "file", "mms", "https", "shttp", "snews",
    "prospero", "rtsp", "rtsps", "rtspu", "rsync", "svn", "svn+ssh", "sftp", "nfs",
];
const USES_NETLOC_MORE: [&str; 5] = ["git", "git+ssh", "ws", "wss", "itms-services"];
const USES_PARAMS: [&str; 16] = [
    "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtsps", "rtspu", "sip", "sips", "mms",
    "sftp", "tel",
];

fn uses_relative(s: &str) -> bool {
    USES_RELATIVE.contains(&s) || USES_RELATIVE_MORE.contains(&s) || s == "wss"
}

fn uses_netloc(s: &str) -> bool {
    USES_NETLOC.contains(&s) || USES_NETLOC_MORE.contains(&s)
}

fn is_scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.'
}

fn check_bracketed_host(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('v') {
        // IPvFuture : v<hex>.<…>
        let Some((hex, tail)) = rest.split_once('.') else { return false };
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()) && !tail.is_empty();
    }
    host.parse::<std::net::Ipv6Addr>().is_ok()
}

fn check_netloc(netloc: &str) -> bool {
    let has_o = netloc.contains('[');
    let has_c = netloc.contains(']');
    if has_o != has_c {
        return false;
    }
    if has_o {
        let hp = netloc.rsplit_once('@').map(|x| x.1).unwrap_or(netloc);
        if let Some((before, bracketed)) = hp.split_once('[') {
            if !before.is_empty() {
                return false;
            }
            let (host, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return false;
            }
            return check_bracketed_host(host);
        }
    }
    true
}

/// `urlsplit` (Err : « Invalid IPv6 URL » de Python).
pub fn urlsplit(url: &str, default_scheme: &str) -> Result<Parsed, ()> {
    let url = url.trim_start_matches(|c: char| c <= ' ');
    let mut url: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut scheme: String = default_scheme
        .trim_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut netloc = String::new();
    let mut query = String::new();
    let mut fragment = String::new();
    if let Some(i) = url.find(':') {
        if i > 0 && url.as_bytes()[0].is_ascii_alphabetic() && url[..i].chars().all(is_scheme_char) {
            scheme = url[..i].to_ascii_lowercase();
            url = url[i + 1..].to_string();
        }
    }
    if url.starts_with("//") {
        let rest = &url[2..];
        let delim = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        netloc = rest[..delim].to_string();
        url = rest[delim..].to_string();
        if !check_netloc(&netloc) {
            return Err(());
        }
    }
    if let Some(p) = url.find('#') {
        fragment = url[p + 1..].to_string();
        url.truncate(p);
    }
    if let Some(p) = url.find('?') {
        query = url[p + 1..].to_string();
        url.truncate(p);
    }
    Ok(Parsed { scheme, netloc, path: url, params: String::new(), query, fragment })
}

fn split_params(url: &str) -> (String, String) {
    let i = if let Some(slash) = url.rfind('/') {
        match url[slash..].find(';') {
            Some(k) => slash + k,
            None => return (url.to_string(), String::new()),
        }
    } else {
        match url.find(';') {
            Some(k) => k,
            None => return (url.to_string(), String::new()),
        }
    };
    (url[..i].to_string(), url[i + 1..].to_string())
}

/// `urlparse` : comme `urlsplit` avec les paramètres « ;… » du dernier segment séparés.
pub fn urlparse(url: &str, default_scheme: &str) -> Result<Parsed, ()> {
    let mut p = urlsplit(url, default_scheme)?;
    if USES_PARAMS.contains(&p.scheme.as_str()) && p.path.contains(';') {
        let (path, params) = split_params(&p.path);
        p.path = path;
        p.params = params;
    }
    Ok(p)
}

pub fn urlunsplit(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut url = path.to_string();
    if !netloc.is_empty() {
        if !url.is_empty() && !url.starts_with('/') {
            url = format!("/{url}");
        }
        url = format!("//{netloc}{url}");
    } else if url.starts_with("//") || (!scheme.is_empty() && uses_netloc(scheme) && (url.is_empty() || url.starts_with('/'))) {
        url = format!("//{url}");
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    if !query.is_empty() {
        url.push('?');
        url.push_str(query);
    }
    if !fragment.is_empty() {
        url.push('#');
        url.push_str(fragment);
    }
    url
}

pub fn urlunparse(p: &Parsed) -> String {
    let path = if p.params.is_empty() { p.path.clone() } else { format!("{};{}", p.path, p.params) };
    urlunsplit(&p.scheme, &p.netloc, &path, &p.query, &p.fragment)
}

/// `urljoin(base, url)` de Python.
pub fn urljoin(base: &str, url: &str) -> Result<String, ()> {
    if base.is_empty() {
        return Ok(url.to_string());
    }
    if url.is_empty() {
        return Ok(base.to_string());
    }
    let b = urlparse(base, "")?;
    let mut u = urlparse(url, &b.scheme)?;
    if u.scheme != b.scheme || !uses_relative(&u.scheme) {
        return Ok(url.to_string());
    }
    if uses_netloc(&u.scheme) {
        if !u.netloc.is_empty() {
            return Ok(urlunparse(&u));
        }
        u.netloc = b.netloc.clone();
    }
    if u.path.is_empty() && u.params.is_empty() {
        u.path = b.path.clone();
        u.params = b.params.clone();
        if u.query.is_empty() {
            u.query = b.query.clone();
        }
        return Ok(urlunparse(&u));
    }
    let mut base_parts: Vec<&str> = b.path.split('/').collect();
    if base_parts.last().is_some_and(|x| !x.is_empty()) {
        base_parts.pop();
    }
    let segments: Vec<&str> = if u.path.starts_with('/') {
        u.path.split('/').collect()
    } else {
        let mut s: Vec<&str> = base_parts;
        s.extend(u.path.split('/'));
        // segments[1:-1] = filter(None, segments[1:-1])
        if s.len() > 2 {
            let last = s[s.len() - 1];
            let mut out = vec![s[0]];
            out.extend(s[1..s.len() - 1].iter().copied().filter(|x| !x.is_empty()));
            out.push(last);
            s = out;
        }
        s
    };
    let mut resolved: Vec<&str> = Vec::new();
    for seg in &segments {
        match *seg {
            ".." => {
                resolved.pop();
            }
            "." => {}
            s => resolved.push(s),
        }
    }
    if matches!(segments.last(), Some(&".") | Some(&"..")) {
        resolved.push("");
    }
    let joined = resolved.join("/");
    u.path = if joined.is_empty() { "/".to_string() } else { joined };
    Ok(urlunparse(&u))
}

fn hexval(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// `unquote` (UTF-8, erreurs remplacées), appliqué comme Python aux seules suites ASCII.
pub fn unquote(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut run: Vec<u8> = Vec::new();
    let flush = |run: &mut Vec<u8>, out: &mut String| {
        if run.is_empty() {
            return;
        }
        let mut bytes = Vec::with_capacity(run.len());
        let mut k = 0;
        while k < run.len() {
            if run[k] == b'%' && k + 2 < run.len() {
                if let (Some(h), Some(l)) = (hexval(run[k + 1]), hexval(run[k + 2])) {
                    bytes.push(h * 16 + l);
                    k += 3;
                    continue;
                }
            }
            bytes.push(run[k]);
            k += 1;
        }
        out.push_str(&String::from_utf8_lossy(&bytes));
        run.clear();
    };
    for c in s.chars() {
        if c.is_ascii() {
            run.push(c as u8);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

pub fn unquote_plus(s: &str) -> String {
    unquote(&s.replace('+', " "))
}

/// `quote(s, safe)` (UTF-8, hexadécimal en majuscules).
pub fn quote(s: &str, safe: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || (b.is_ascii() && safe.as_bytes().contains(&b)) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn quote_plus(s: &str) -> String {
    if !s.contains(' ') {
        return quote(s, "");
    }
    quote(s, " ").replace(' ', "+")
}

/// `parse_qsl(qs, keep_blank_values=True)`.
pub fn parse_qsl(qs: &str) -> Vec<(String, String)> {
    let mut r = Vec::new();
    if qs.is_empty() {
        return r;
    }
    for nv in qs.split('&') {
        if nv.is_empty() {
            continue;
        }
        let (name, value) = nv.split_once('=').unwrap_or((nv, ""));
        r.push((unquote_plus(name), unquote_plus(value)));
    }
    r
}

/// `urlencode(pairs, doseq=True)` pour des paires de chaînes.
pub fn urlencode(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", quote_plus(k), quote_plus(v))).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_like_python() {
        let b = "https://forum.test/a/b/c.php?x=1#f";
        assert_eq!(urljoin(b, "d.php").unwrap(), "https://forum.test/a/b/d.php");
        assert_eq!(urljoin(b, "../d").unwrap(), "https://forum.test/a/d");
        assert_eq!(urljoin(b, "/z").unwrap(), "https://forum.test/z");
        assert_eq!(urljoin(b, "?y=2").unwrap(), "https://forum.test/a/b/c.php?y=2");
        assert_eq!(urljoin(b, "//other.test/p").unwrap(), "https://other.test/p");
        assert_eq!(urljoin(b, "#frag").unwrap(), "https://forum.test/a/b/c.php?x=1#frag");
        assert_eq!(urljoin("https://f.test/a/", "./").unwrap(), "https://f.test/a/");
        assert_eq!(urljoin("https://f.test", "x").unwrap(), "https://f.test/x");
        assert_eq!(parse_qsl("a=1&b=&c&&d=%C3%A9+x"), vec![
            ("a".into(), "1".into()), ("b".into(), "".into()), ("c".into(), "".into()), ("d".into(), "é x".into())
        ]);
        assert_eq!(urlencode(&[("q".into(), "é x/y*".into())]), "q=%C3%A9+x%2Fy%2A");
        assert!(urlsplit("http://[::1/", "").is_err());
    }
}
