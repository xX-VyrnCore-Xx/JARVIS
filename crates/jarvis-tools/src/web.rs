//! Reading public web pages for the agent (ADR-038, slice 7a). Only the pure rules live here: which
//! addresses may be fetched, how a redirect is followed, which answers are accepted and how a page
//! becomes plain text. The network sits behind two small traits, so every rule is tested with fake
//! resolvers and transports and no test touches the network. No cookies, no login, no JavaScript, no body.

use std::net::{IpAddr, Ipv4Addr};

pub const MAX_URL: usize = 512;
pub const MAX_BODY: usize = 1 << 20;
pub const MAX_REDIRECTS: usize = 5;
const MAX_LINKS: usize = 40;

/// An https address that passed the shape checks. `target` is the path and query, always starting with `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub host: String,
    pub target: String,
}

impl Url {
    pub fn as_string(&self) -> String {
        format!("https://{}{}", self.host, self.target)
    }
}

const LOCAL_SUFFIXES: [&str; 8] = [
    "localhost",
    "local",
    "internal",
    "lan",
    "home",
    "corp",
    "intranet",
    "arpa",
];

/// Parse and check an address. Only the shape: the address a name resolves to is checked separately.
pub fn parse_url(s: &str) -> Result<Url, &'static str> {
    if s.len() > MAX_URL {
        return Err("the address is longer than 512 characters");
    }
    if s.bytes().any(|b| b <= b' ' || b >= 0x7f || b == b'\\') {
        return Err("the address has a space, a control or a non-ASCII character");
    }
    let rest = s
        .strip_prefix("https://")
        .ok_or("only https addresses are fetched")?;
    let rest = rest.split('#').next().unwrap_or("");
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('@') {
        return Err("no credentials in an address");
    }
    let host = match authority.rsplit_once(':') {
        Some((h, "443")) => h,
        Some(_) => return Err("only port 443"),
        None => authority,
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 {
        return Err("no host");
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return Err("a public host name has at least one dot");
    }
    for l in &labels {
        let ok = !l.is_empty()
            && l.len() <= 63
            && !l.starts_with('-')
            && !l.ends_with('-')
            && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !ok {
            return Err("the host name is not valid");
        }
    }
    // A name, never a number: `127.1`, `2130706433` and `0x7f000001` are all read as addresses by resolvers.
    let tld = labels[labels.len() - 1];
    if !tld.starts_with(|c: char| c.is_ascii_alphabetic()) || tld.starts_with("0x") {
        return Err("use a host name, not an IP address");
    }
    if LOCAL_SUFFIXES.contains(&tld) {
        return Err("a local network name");
    }
    let target = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('/') {
        tail.to_string()
    } else {
        format!("/{tail}")
    };
    Ok(Url { host, target })
}

fn v4_allowed(a: Ipv4Addr) -> bool {
    let o = a.octets();
    !(a.is_loopback()
        || a.is_private()
        || a.is_link_local()
        || a.is_multicast()
        || a.is_unspecified()
        || a.is_broadcast()
        || a.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (64..128).contains(&o[1])) // carrier-grade NAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // benchmarking
        || o[0] >= 240) // reserved
}

/// May the core connect to this address? Public unicast only, IPv4-embedding IPv6 forms included.
pub fn ip_allowed(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => v4_allowed(a),
        IpAddr::V6(a) => {
            let s = a.segments();
            if a.is_loopback() || a.is_unspecified() || a.is_multicast() {
                return false;
            }
            if let Some(v4) = a.to_ipv4_mapped() {
                return v4_allowed(v4);
            }
            let embedded = |hi: u16, lo: u16| {
                let [a, b] = hi.to_be_bytes();
                let [c, d] = lo.to_be_bytes();
                Ipv4Addr::new(a, b, c, d)
            };
            let blocked = (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] & 0xffc0) == 0xfec0 // site-local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x2001 && s[1] == 0) // Teredo
                || s[..6] == [0, 0, 0, 0, 0, 0] // IPv4-compatible
                || (s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0); // discard-only
            if blocked {
                return false;
            }
            if s[0] == 0x0064 && s[1] == 0xff9b {
                return v4_allowed(embedded(s[6], s[7])); // NAT64
            }
            if s[0] == 0x2002 {
                return v4_allowed(embedded(s[1], s[2])); // 6to4
            }
            true
        }
    }
}

/// Follow one redirect: an absolute https address, or a path on the same host. Never another scheme.
pub fn resolve_redirect(base: &Url, location: &str) -> Result<Url, &'static str> {
    let l = location.trim();
    if l.starts_with("https://") {
        return parse_url(l);
    }
    if let Some(r) = l.strip_prefix("//") {
        return parse_url(&format!("https://{r}"));
    }
    let scheme_end = l.find([':', '/', '?', '#']);
    if scheme_end.is_some_and(|i| l.as_bytes()[i] == b':') {
        return Err("a redirect to another scheme");
    }
    let path = if l.starts_with('/') {
        l.to_string()
    } else if l.starts_with('?') {
        let p = base.target.split('?').next().unwrap_or("/");
        format!("{p}{l}")
    } else {
        let p = base.target.split('?').next().unwrap_or("/");
        let dir = &p[..=p.rfind('/').unwrap_or(0)];
        format!("{dir}{l}")
    };
    parse_url(&format!("https://{}{}", base.host, path))
}

/// Only text the core can read safely: never a binary, an archive or a script.
pub fn content_type_ok(ct: &str) -> bool {
    let t = ct
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        t.as_str(),
        "text/html"
            | "text/plain"
            | "text/markdown"
            | "application/json"
            | "application/xml"
            | "text/xml"
    )
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest[..rest.len().min(12)].find(';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let ch = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => name
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                })
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

const VOID: [&str; 14] = [
    "br", "hr", "img", "input", "meta", "link", "area", "base", "col", "embed", "source", "track",
    "wbr", "param",
];
const SKIP: [&str; 8] = [
    "script", "style", "noscript", "template", "iframe", "object", "embed", "svg",
];
const BLOCK: [&str; 24] = [
    "p",
    "div",
    "br",
    "li",
    "ul",
    "ol",
    "tr",
    "table",
    "section",
    "article",
    "header",
    "footer",
    "nav",
    "main",
    "pre",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "dd",
];

struct Tag {
    name: String,
    closing: bool,
    attrs: Vec<(String, String)>,
    len: usize,
}

/// Read a tag that starts at `s[0] == '<'`. `None` when it is not a tag (a lone `<`).
fn read_tag(s: &str) -> Option<Tag> {
    let b = s.as_bytes();
    let mut i = 1;
    let closing = b.get(i) == Some(&b'/');
    if closing {
        i += 1;
    }
    if !b.get(i).is_some_and(u8::is_ascii_alphabetic) {
        return None;
    }
    let ns = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
        i += 1;
    }
    let name = s[ns..i].to_ascii_lowercase();
    let mut attrs = Vec::new();
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        match b.get(i) {
            None => return None,
            Some(b'>') => {
                i += 1;
                break;
            }
            _ => {}
        }
        let ks = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let key = s[ks..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut val = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let vs = i + 1;
                    let e = s[vs..].find(q as char)?;
                    val = s[vs..vs + e].to_string();
                    i = vs + e + 1;
                }
                _ => {
                    let vs = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    val = s[vs..i].to_string();
                }
            }
        }
        if key.is_empty() {
            i += 1; // never stall on a stray byte
        } else {
            attrs.push((key, val));
        }
    }
    Some(Tag {
        name,
        closing,
        attrs,
        len: i,
    })
}

fn is_hidden(t: &Tag) -> bool {
    t.attrs.iter().any(|(k, v)| {
        let v = v.to_ascii_lowercase().replace(' ', "");
        k == "hidden"
            || (k == "aria-hidden" && v == "true")
            || (k == "type" && v == "hidden")
            || (k == "style" && (v.contains("display:none") || v.contains("visibility:hidden")))
    })
}

/// A page as plain text: no scripts, styles, comments or hidden elements; links listed at the end as
/// `text -> address` (https only, resolved against `base`).
pub fn html_to_text(html: &str, base: &Url) -> String {
    let mut text = String::new();
    let mut title = String::new();
    let mut links: Vec<(String, String)> = Vec::new();
    let mut in_title = false;
    // The element being skipped: its name and how deep inside it the reader is.
    let mut skipping: Option<(String, usize)> = None;
    // The link being read: its address and where its text starts.
    let mut link: Option<(String, usize)> = None;
    let mut i = 0;
    while i < html.len() {
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
            continue;
        }
        if rest.starts_with('<') {
            if let Some(t) = read_tag(rest) {
                i += t.len;
                if let Some((name, depth)) = &mut skipping {
                    if t.name == *name && !VOID.contains(&t.name.as_str()) {
                        if t.closing {
                            *depth -= 1;
                        } else {
                            *depth += 1;
                        }
                        if *depth == 0 {
                            skipping = None;
                        }
                    }
                    continue;
                }
                if !t.closing && (SKIP.contains(&t.name.as_str()) || is_hidden(&t)) {
                    if !VOID.contains(&t.name.as_str()) {
                        // Raw-text elements end at their own closing tag, whatever is inside.
                        if matches!(t.name.as_str(), "script" | "style") {
                            let close = format!("</{}", t.name);
                            let r = &html[i..];
                            let e = r.to_ascii_lowercase().find(&close).unwrap_or(r.len());
                            i += e;
                            if let Some(g) = html[i..].find('>') {
                                i += g + 1;
                            } else {
                                i = html.len();
                            }
                        } else {
                            skipping = Some((t.name.clone(), 1));
                        }
                    }
                    continue;
                }
                match (t.name.as_str(), t.closing) {
                    ("title", false) => in_title = true,
                    ("title", true) => in_title = false,
                    ("a", false) => {
                        let href = t.attrs.iter().find(|(k, _)| k == "href").map(|(_, v)| v);
                        if let Some(h) = href.and_then(|h| resolve_redirect(base, h).ok()) {
                            link = Some((h.as_string(), text.len()));
                        }
                    }
                    ("a", true) => {
                        if let Some((u, from)) = link.take() {
                            let label = text[from..]
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ");
                            if !label.is_empty()
                                && links.len() < MAX_LINKS
                                && !links.iter().any(|(_, x)| *x == u)
                            {
                                let label: String = label.chars().take(80).collect();
                                links.push((label, u));
                            }
                        }
                    }
                    ("li", false) => text.push_str("\n- "),
                    ("li", true) => {}
                    (n, _) if BLOCK.contains(&n) => text.push('\n'),
                    _ => {}
                }
                continue;
            }
        }
        // Plain text up to the next tag.
        let end = rest[1..].find('<').map_or(rest.len(), |e| e + 1);
        if skipping.is_none() {
            let chunk = decode_entities(&rest[..end]);
            if in_title {
                title.push_str(&chunk);
            } else {
                text.push_str(&chunk);
            }
        }
        i += end;
    }
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() && lines.last().is_none_or(String::is_empty) {
            continue;
        }
        lines.push(l);
    }
    let mut out = String::new();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if !title.is_empty() {
        out.push_str(&format!("Title: {title}\n\n"));
    }
    out.push_str(lines.join("\n").trim());
    if !links.is_empty() {
        out.push_str("\n\nLinks:\n");
        for (t, u) in links {
            out.push_str(&format!("- {t} -> {u}\n"));
        }
    }
    out.trim().to_string()
}

/// The name service. The production one resolves with the system and returns every address.
pub trait Resolver: Send + Sync {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, String>;
}

/// What the network gave back. The transport never follows a redirect and never keeps a cookie.
#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub location: Option<String>,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// One GET, to the address the core already checked (the name only serves for the certificate and the Host line).
pub trait Transport: Send + Sync {
    fn get(&self, url: &Url, ip: IpAddr, max_body: usize) -> Result<Response, String>;
}

#[derive(Debug, Clone)]
pub struct Page {
    /// The address the text came from, after redirects.
    pub url: String,
    pub text: String,
}

/// Fetch one page under the ADR-038 rules. Every refusal is a short plain reason.
pub fn fetch(
    url: &str,
    resolver: &dyn Resolver,
    transport: &dyn Transport,
) -> Result<Page, String> {
    let mut current = parse_url(url).map_err(String::from)?;
    for _ in 0..=MAX_REDIRECTS {
        let ips = resolver
            .resolve(&current.host)
            .map_err(|_| "the host name could not be resolved".to_string())?;
        // Every address the name gives must be public: a name that also points inside is refused whole.
        if ips.is_empty() || ips.iter().any(|ip| !ip_allowed(*ip)) {
            return Err("the host is not a public internet address".into());
        }
        let r = transport
            .get(&current, ips[0], MAX_BODY)
            .map_err(|_| "the connection failed".to_string())?;
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
            let loc = r.location.ok_or("a redirect without a location")?;
            current = resolve_redirect(&current, &loc).map_err(String::from)?;
            continue;
        }
        if r.status != 200 {
            return Err(format!("the server answered {}", r.status));
        }
        let ct = r.content_type.unwrap_or_default();
        if !content_type_ok(&ct) {
            return Err("that kind of content is not read".into());
        }
        if r.body.len() > MAX_BODY {
            return Err("the page is larger than 1 MiB".into());
        }
        let body = String::from_utf8_lossy(&r.body).into_owned();
        let text = if ct.to_ascii_lowercase().contains("html") {
            html_to_text(&body, &current)
        } else {
            body
        };
        return Ok(Page {
            url: current.as_string(),
            text,
        });
    }
    Err("too many redirects".into())
}
