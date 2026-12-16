//! Reading a feed: a small, strict XML reader and what's taken out of RSS 2.0
//! and Atom. It runs inside the box, on data from strangers, so it's kept
//! simple on purpose: no DTD at all, no entities beyond the five plain ones
//! (and numbered characters), nothing is ever fetched from inside a feed, and
//! a limit for how deep elements may sit. The supervisor checks every entry
//! again (`feeds::Entry::checked`), because the box isn't trusted.

/// How deep elements may sit. Real feeds need about 6.
pub const DEEPEST: usize = 32;
/// Entries kept per feed. The rest of the feed isn't even read.
pub const ENTRIES: usize = 200;
/// The longest title kept, in characters.
pub const TITLE: usize = 300;
/// The longest link kept.
pub const LINK: usize = 8192;
/// The longest web address (of a feed, or a .torrent).
pub const URL: usize = 2048;

/// One entry, as the box read it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub title: String,
    /// A magnet link or an https link to a .torrent: the only links ever used.
    pub link: String,
    /// Another link of the entry, a web page: only ever shown as text.
    pub page: String,
    /// Bytes, 0 = not known.
    pub size: u64,
    /// Unix seconds, 0 = not known.
    pub date: u64,
    /// The torrent's v1 id (40 hex digits), if the feed says it.
    pub hash: String,
    /// The feed's own name for the entry (guid or id), to know it again.
    pub id: String,
    /// How many share it, if the source says (Torznab).
    pub seeders: Option<u32>,
}

// ---------- the XML reader ----------

#[derive(Debug, PartialEq)]
enum Token {
    Start { name: String, attrs: Vec<(String, String)>, empty: bool },
    End(String),
    Text(String),
}

struct Reader<'a> {
    s: &'a str,
    at: usize,
}

const WHY_DTD: &str = "it has a DTD, which Honryuu doesn't read";

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.at..]
    }

    fn skip_past(&mut self, end: &str) -> Result<(), &'static str> {
        match self.rest().find(end) {
            Some(i) => {
                self.at += i + end.len();
                Ok(())
            }
            None => Err("it's cut off"),
        }
    }

    /// The next token, or None at the end.
    fn next(&mut self) -> Result<Option<Token>, &'static str> {
        loop {
            let r = self.rest();
            if r.is_empty() {
                return Ok(None);
            }
            if !r.starts_with('<') {
                let end = r.find('<').unwrap_or(r.len());
                self.at += end;
                return Ok(Some(Token::Text(unescape(&r[..end]))));
            }
            if r.starts_with("<?") {
                self.skip_past("?>")?;
                continue;
            }
            if r.starts_with("<!--") {
                self.at += 4;
                self.skip_past("-->")?;
                continue;
            }
            if r.starts_with("<![CDATA[") {
                let inner = &r[9..];
                let end = inner.find("]]>").ok_or("it's cut off")?;
                self.at += 9 + end + 3;
                return Ok(Some(Token::Text(inner[..end].to_string())));
            }
            if r.starts_with("<!") {
                // <!DOCTYPE, <!ENTITY and everything else of that kind.
                return Err(WHY_DTD);
            }
            if let Some(after) = r.strip_prefix("</") {
                let end = after.find('>').ok_or("it's cut off")?;
                let name = after[..end].trim();
                if name.is_empty() || name.contains(char::is_whitespace) {
                    return Err("it isn't proper XML");
                }
                self.at += 2 + end + 1;
                return Ok(Some(Token::End(name.to_string())));
            }
            return self.start().map(Some);
        }
    }

    fn start(&mut self) -> Result<Token, &'static str> {
        let r = &self.rest()[1..];
        let name_end = r.find(|c: char| c.is_whitespace() || c == '/' || c == '>').ok_or("it's cut off")?;
        let name = &r[..name_end];
        if name.is_empty() || name.contains(['<', '=', '"', '\'', '&']) {
            return Err("it isn't proper XML");
        }
        let mut pos = name_end;
        let mut attrs = Vec::new();
        loop {
            let t = &r[pos..];
            let skip = t.len() - t.trim_start().len();
            pos += skip;
            let t = &r[pos..];
            if t.is_empty() {
                return Err("it's cut off");
            }
            if t.starts_with("/>") {
                self.at += 1 + pos + 2;
                return Ok(Token::Start { name: name.to_string(), attrs, empty: true });
            }
            if t.starts_with('>') {
                self.at += 1 + pos + 1;
                return Ok(Token::Start { name: name.to_string(), attrs, empty: false });
            }
            // name="value" or name='value'
            let eq = t.find('=').ok_or("it isn't proper XML")?;
            let key = t[..eq].trim();
            if key.is_empty() || key.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '/' | '"' | '\'')) {
                return Err("it isn't proper XML");
            }
            let v = t[eq + 1..].trim_start();
            let gap = t[eq + 1..].len() - v.len();
            let quote = v.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or("it isn't proper XML")?;
            let close = v[1..].find(quote).ok_or("it's cut off")?;
            let raw = &v[1..1 + close];
            if raw.contains('<') {
                return Err("it isn't proper XML");
            }
            if attrs.len() >= 64 {
                return Err("an element has too many attributes");
            }
            attrs.push((key.to_string(), unescape(raw)));
            pos += eq + 1 + gap + 1 + close + 1;
        }
    }
}

/// The five plain entities and numbered characters. Every other `&name;` stays
/// as it is written: it's never looked up anywhere.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let semi = rest.as_bytes()[..rest.len().min(12)].iter().position(|&b| b == b';');
        let decoded = semi.and_then(|j| {
            let name = &rest[1..j];
            let c = match name {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let n = if let Some(h) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                        u32::from_str_radix(h, 16).ok()
                    } else if let Some(d) = name.strip_prefix('#') {
                        d.parse::<u32>().ok()
                    } else {
                        None
                    };
                    n.filter(|n| *n != 0).and_then(char::from_u32)
                }
            };
            c.map(|c| (c, j))
        });
        match decoded {
            Some((c, j)) => {
                out.push(c);
                rest = &rest[j + 1..];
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

/// Bytes as text. UTF-8 (with or without its mark), or Latin-1 if the feed says
/// so. Broken UTF-8 becomes "�". UTF-16 and anything else is refused.
fn as_text(b: &[u8]) -> Result<String, &'static str> {
    if b.starts_with(&[0xff, 0xfe]) || b.starts_with(&[0xfe, 0xff]) || (b.len() > 1 && b[1] == 0 && b[0] == b'<') {
        return Err("it's written in UTF-16, which Honryuu doesn't read");
    }
    let b = b.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(b);
    // The declaration, if there is one, names the encoding.
    let head = &b[..b.len().min(200)];
    if head.starts_with(b"<?xml") {
        let end = head.windows(2).position(|w| w == b"?>").unwrap_or(head.len());
        let decl = String::from_utf8_lossy(&head[..end]).to_lowercase();
        if let Some(i) = decl.find("encoding") {
            let v: String = decl[i + 8..].chars().skip_while(|c| c.is_whitespace() || *c == '=' || *c == '"' || *c == '\'').take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            match v.as_str() {
                "utf-8" | "utf8" | "us-ascii" | "ascii" => {}
                "iso-8859-1" | "latin1" | "latin-1" | "windows-1252" | "cp1252" => return Ok(b.iter().map(|&c| c as char).collect()),
                _ => return Err("it's written in an encoding Honryuu doesn't read"),
            }
        }
    }
    Ok(String::from_utf8_lossy(b).into_owned())
}

// ---------- RSS and Atom ----------

#[derive(Default)]
struct Item {
    title: Option<String>,
    links: Vec<(String, bool)>,
    page: Option<String>,
    size: u64,
    date: u64,
    hash: String,
    id: String,
    seeders: Option<u32>,
}

/// The name without its prefix, in small letters.
fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

/// Reads a feed: its entries, newest first as the feed has them, at most `ENTRIES`.
pub fn parse(bytes: &[u8]) -> Result<Vec<Entry>, &'static str> {
    parse_from(bytes, None)
}

/// The same for a search source on this PC (`here`: its origin, see search.rs): its own
/// links back to it count too.
pub fn parse_from(bytes: &[u8], here: Option<&str>) -> Result<Vec<Entry>, &'static str> {
    let text = as_text(bytes)?;
    let mut r = Reader { s: &text, at: 0 };
    let mut stack: Vec<String> = Vec::new();
    let mut atom = false;
    let mut out: Vec<Entry> = Vec::new();
    // Where the entry being read started on the stack, and what's known of it.
    let mut item: Option<(usize, Item)> = None;
    // The text of the element being read inside an entry.
    let mut buf = String::new();
    let mut root_done = false;
    while let Some(t) = r.next()? {
        match t {
            Token::Start { name, attrs, empty } => {
                if root_done {
                    return Err("it isn't proper XML");
                }
                if stack.is_empty() {
                    atom = match local(&name).as_str() {
                        "rss" => false,
                        "feed" => true,
                        "rdf" => return Err("it's RSS 1.0; Honryuu reads RSS 2.0 and Atom"),
                        _ => return Err("it isn't a feed"),
                    };
                }
                if stack.len() >= DEEPEST {
                    return Err("its elements sit too deep inside each other");
                }
                let l = local(&name);
                let plain = !name.contains(':');
                if item.is_none() && plain && l == if atom { "entry" } else { "item" } {
                    item = Some((stack.len(), Item::default()));
                } else if let Some((depth, it)) = item.as_mut() {
                    let direct = stack.len() == *depth + 1;
                    let get = |k: &str| attrs.iter().find(|(a, _)| a.eq_ignore_ascii_case(k)).map(|(_, v)| v.trim().to_string());
                    // Torznab and Newznab: <torznab:attr name="seeders" value="12"/>.
                    if direct && !plain && l == "attr" {
                        if let (Some(k), Some(v)) = (get("name"), get("value")) {
                            match k.to_ascii_lowercase().as_str() {
                                "seeders" => it.seeders = v.parse().ok(),
                                "magneturl" if it.links.len() < 16 => it.links.insert(0, (v, false)),
                                "size" => it.size = it.size.max(v.parse().unwrap_or(0)),
                                "infohash" => it.hash = v.to_ascii_lowercase(),
                                _ => {}
                            }
                        }
                    }
                    if direct && plain && l == "enclosure" {
                        if let Some(u) = get("url") {
                            let typed = get("type").is_some_and(|t| t.eq_ignore_ascii_case("application/x-bittorrent"));
                            it.links.push((u, typed));
                        }
                        if let Some(n) = get("length").and_then(|n| n.parse::<u64>().ok()) {
                            it.size = it.size.max(n);
                        }
                    }
                    if direct && plain && atom && l == "link" {
                        if let Some(u) = get("href") {
                            let rel = get("rel").unwrap_or_else(|| "alternate".into()).to_ascii_lowercase();
                            let typed = get("type").is_some_and(|t| t.eq_ignore_ascii_case("application/x-bittorrent"));
                            if rel == "enclosure" || typed {
                                it.links.push((u, typed));
                                if let Some(n) = get("length").and_then(|n| n.parse::<u64>().ok()) {
                                    it.size = it.size.max(n);
                                }
                            } else if rel == "alternate" {
                                it.links.push((u.clone(), false));
                                it.page.get_or_insert(u);
                            }
                        }
                    }
                }
                buf.clear();
                if !empty {
                    stack.push(name);
                } else if stack.is_empty() {
                    root_done = true;
                }
            }
            Token::End(name) => {
                if stack.last() != Some(&name) {
                    return Err("it isn't proper XML");
                }
                stack.pop();
                if stack.is_empty() {
                    root_done = true;
                }
                let at = stack.len();
                if let Some((depth, it)) = item.as_mut() {
                    if at == *depth {
                        let (_, it) = item.take().expect("there");
                        if let Some(e) = finish(it, here) {
                            out.push(e);
                            if out.len() >= ENTRIES {
                                return Ok(out);
                            }
                        }
                    } else {
                        let l = local(&name);
                        let plain = !name.contains(':');
                        let direct = at == *depth + 1;
                        let v = buf.trim();
                        match l.as_str() {
                            "title" if direct && plain => it.title = Some(v.to_string()),
                            "link" if direct && plain && !atom && !v.is_empty() => {
                                it.links.push((v.to_string(), false));
                                it.page.get_or_insert(v.to_string());
                            }
                            "guid" | "id" if direct && plain => it.id = v.chars().take(300).collect(),
                            "pubdate" if direct && plain => it.date = rfc822(v).unwrap_or(it.date),
                            "published" if direct && plain => it.date = rfc3339(v).unwrap_or(it.date),
                            "updated" if direct && plain && it.date == 0 => it.date = rfc3339(v).unwrap_or(0),
                            "magneturi" if it.links.len() < 16 => it.links.insert(0, (v.to_string(), false)),
                            "contentlength" => it.size = it.size.max(v.parse().unwrap_or(0)),
                            "size" if !plain => it.size = it.size.max(human_size(v).unwrap_or(0)),
                            "infohash" => it.hash = v.to_ascii_lowercase(),
                            _ => {}
                        }
                    }
                }
                buf.clear();
            }
            Token::Text(t) => {
                if stack.is_empty() {
                    if !t.trim().is_empty() {
                        return Err("it isn't proper XML");
                    }
                } else if item.is_some() && buf.len() < 64 * 1024 {
                    buf.push_str(&t);
                }
            }
        }
    }
    if !stack.is_empty() {
        return Err("it's cut off");
    }
    if !root_done {
        return Err("it's empty");
    }
    Ok(out)
}

// A download page may carry a private key in the path as well as the query.
// Only show the origin, even for records saved by earlier versions.
pub(crate) fn display_page(s: &str) -> String {
    let Ok(mut url) = parse_https(s) else { return String::new() };
    url.path.clear();
    url.text()
}

#[cfg(test)]
#[test]
fn only_the_site_is_shown() {
    assert_eq!(display_page("https://EXAMPLE.org:8443/private/key?id=5"), "https://example.org:8443");
    assert_eq!(display_page("https://example.org/download.torrent?key=sample"), "https://example.org");
    assert_eq!(display_page("file:///private"), "");
}

fn finish(it: Item, here: Option<&str>) -> Option<Entry> {
    let mut link = String::new();
    for (l, typed) in &it.links {
        if let Some(t) = torrent_link(l, *typed).or_else(|| here.and_then(|o| crate::search::here_link(l, o))) {
            link = t;
            break;
        }
    }
    let title = one_line(it.title.as_deref().unwrap_or(""), TITLE);
    if title.is_empty() && link.is_empty() {
        return None;
    }
    let page = it.page.map(|p| one_line(&p, 500)).filter(|p| *p != link).unwrap_or_default();
    let hash = if is_hash(&it.hash) { it.hash } else { magnet_hash(&link).unwrap_or_default() };
    Some(Entry { title, link, page, size: if it.size <= 1 << 50 { it.size } else { 0 }, date: it.date, hash, id: one_line(&it.id, 300), seeders: it.seeders })
}

/// Whitespace becomes one space, and the signs nobody sees become "?".
pub fn one_line(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in s.trim().chars().take(max * 2) {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(if crate::proto::is_hidden(c) { '?' } else { c });
    }
    out.chars().take(max).collect()
}

fn is_hash(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

// ---------- links ----------

/// An https address, taken apart. Never with a user name, never IPv6.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    /// Small letters: a name or an IPv4 address.
    pub host: String,
    pub port: u16,
    /// The path and the question, starting with "/".
    pub path: String,
}

impl Url {
    pub fn text(&self) -> String {
        if self.port == 443 {
            format!("https://{}{}", self.host, self.path)
        } else {
            format!("https://{}:{}{}", self.host, self.port, self.path)
        }
    }

    pub fn ipv4(&self) -> Option<std::net::Ipv4Addr> {
        let ip: std::net::Ipv4Addr = self.host.parse().ok()?;
        // Only the plain four numbers count as an address.
        (ip.to_string() == self.host).then_some(ip)
    }

    /// Where a redirect leads: absolute, without the scheme, or a path.
    pub fn join(&self, to: &str) -> Result<Url, &'static str> {
        let to = to.trim();
        if to.len() > URL {
            return Err("its redirect is too long");
        }
        if has_scheme(to) {
            return parse_https(to);
        }
        if let Some(rest) = to.strip_prefix("//") {
            return parse_https(&format!("https://{rest}"));
        }
        let path = if to.starts_with('/') {
            to.to_string()
        } else {
            let dir = self.path.split('?').next().unwrap_or("/");
            format!("{}{}", &dir[..dir.rfind('/').map_or(1, |i| i + 1)], to)
        };
        parse_https(&format!("https://{}:{}{}", self.host, self.port, path))
    }
}

/// "word:" at the start: an address of its own, whatever comes after.
fn has_scheme(s: &str) -> bool {
    let Some(i) = s.find(':') else { return false };
    let w = &s[..i];
    w.starts_with(|c: char| c.is_ascii_alphabetic()) && w.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

/// Only https, with a name or an IPv4 address. Everything else is refused.
pub fn parse_https(s: &str) -> Result<Url, &'static str> {
    let s = s.trim();
    if s.len() > URL {
        return Err("the address is too long");
    }
    if s.contains(|c: char| c.is_whitespace() || crate::proto::is_hidden(c)) {
        return Err("the address has spaces or hidden signs in it");
    }
    let lower = s.to_ascii_lowercase();
    let rest = match lower.strip_prefix("https://") {
        Some(_) => &s[8..],
        None => return Err("only https addresses are used"),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (auth, tail) = (&rest[..end], &rest[end..]);
    if auth.contains('@') {
        return Err("the address has a user name in it");
    }
    if auth.starts_with('[') {
        return Err("IPv6 addresses aren't used");
    }
    let (host, port) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().ok().filter(|p| *p > 0).ok_or("the address has a wrong port")?),
        None => (auth, 443),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 || !host.split('.').all(|l| !l.is_empty() && l.len() <= 63 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        return Err("the address has a wrong name");
    }
    let tail = tail.split('#').next().unwrap_or("");
    let mut path = String::new();
    if !tail.starts_with('/') {
        path.push('/');
    }
    // Letters outside ASCII are written the way addresses write them.
    for c in tail.chars() {
        if c.is_ascii() {
            path.push(c);
        } else {
            let mut b = [0u8; 4];
            for x in c.encode_utf8(&mut b).bytes() {
                path.push_str(&format!("%{x:02X}"));
            }
        }
    }
    Ok(Url { host, port, path })
}

/// The site's name, the only part of a feed's address the window shows. A
/// personal key in the address never leaves the settings file.
pub fn host_of(url: &str) -> String {
    parse_https(url).map(|u| u.host).unwrap_or_else(|_| "?".into())
}

/// Names of the home network or of this PC: never even looked up.
pub fn home_name(h: &str) -> bool {
    const ENDS: &[&str] = &[".localhost", ".local", ".lan", ".home", ".internal", ".intranet", ".corp", ".home.arpa", ".localdomain", ".invalid"];
    h == "localhost" || !h.contains('.') || ENDS.iter().any(|e| h.ends_with(e))
}

/// A magnet link with a torrent's id, or an https link to a .torrent (`typed`:
/// the feed says it is one). Nothing else is ever used: no `javascript:`, no
/// `file:`, no http.
pub fn torrent_link(s: &str, typed: bool) -> Option<String> {
    let s = s.trim();
    if s.len() > LINK || s.is_empty() || s.contains(|c: char| c.is_whitespace() || crate::proto::is_hidden(c)) {
        return None;
    }
    if s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("magnet:?")) {
        return magnet_hash(s).is_some().then(|| s.to_string()).or_else(|| s.to_ascii_lowercase().contains("xt=urn:btmh:1220").then(|| s.to_string()));
    }
    let u = parse_https(s).ok()?;
    let path = u.path.split('?').next().unwrap_or("").to_ascii_lowercase();
    (typed || path.ends_with(".torrent")).then(|| u.text())
}

/// The v1 id in a magnet link, as 40 small hex digits.
pub fn magnet_hash(link: &str) -> Option<String> {
    if !link.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("magnet:?")) {
        return None;
    }
    for part in link[8..].split('&') {
        let Some((k, v)) = part.split_once('=') else { continue };
        if !k.eq_ignore_ascii_case("xt") || !v.get(..9).is_some_and(|p| p.eq_ignore_ascii_case("urn:btih:")) {
            continue;
        }
        let h = &v[9..];
        if h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(h.to_ascii_lowercase());
        }
        if h.len() == 32 {
            // Base32, as older links have it.
            let mut bits: u64 = 0;
            let mut n = 0;
            let mut out = Vec::new();
            for c in h.bytes() {
                let v = match c.to_ascii_uppercase() {
                    c @ b'A'..=b'Z' => c - b'A',
                    c @ b'2'..=b'7' => c - b'2' + 26,
                    _ => return None,
                };
                bits = bits << 5 | v as u64;
                n += 5;
                if n >= 8 {
                    n -= 8;
                    out.push((bits >> n) as u8);
                }
            }
            return Some(crate::hex::encode(&out));
        }
    }
    None
}

// ---------- sizes and dates ----------

/// "1.4 GiB", "700 MB", "12345": bytes.
pub fn human_size(s: &str) -> Option<u64> {
    let s = s.trim();
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(s.len());
    let number: f64 = s[..split].replace(',', ".").parse().ok()?;
    let unit = s[split..].trim().to_ascii_lowercase();
    let k: f64 = match unit.as_str() {
        "" | "b" | "bytes" => 1.0,
        "kb" => 1e3,
        "kib" | "k" => 1024.0,
        "mb" => 1e6,
        "mib" | "m" => 1048576.0,
        "gb" => 1e9,
        "gib" | "g" => 1073741824.0,
        "tb" => 1e12,
        "tib" | "t" => 1099511627776.0,
        _ => return None,
    };
    let v = number * k;
    (v.is_finite() && v >= 0.0 && v <= (1u64 << 50) as f64).then_some(v as u64)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn to_unix(y: i64, mo: u32, d: u32, h: u32, mi: u32, s: u32, offset_min: i64) -> Option<u64> {
    if !(1990..=2200).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let t = days_from_civil(y, mo, d) * 86400 + (h * 3600 + mi * 60 + s.min(59)) as i64 - offset_min * 60;
    u64::try_from(t).ok()
}

/// RSS: "Mon, 14 Dec 2026 21:03:00 +0100" (the day's name may be missing).
pub fn rfc822(s: &str) -> Option<u64> {
    let s = s.trim();
    let s = s.split_once(',').map_or(s, |(_, r)| r).trim();
    let mut f = s.split_whitespace();
    let d: u32 = f.next()?.parse().ok()?;
    let mon = f.next()?.to_ascii_lowercase();
    let mo = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| mon.starts_with(m))? as u32 + 1;
    let mut y: i64 = f.next()?.parse().ok()?;
    if y < 100 {
        y += if y < 70 { 2000 } else { 1900 };
    }
    let time = f.next()?;
    let mut t = time.split(':').map(|x| x.parse::<u32>().ok());
    let (h, mi, sec) = (t.next()??, t.next()??, t.next().flatten().unwrap_or(0));
    let zone = f.next().unwrap_or("GMT");
    let off = match zone.to_ascii_uppercase().as_str() {
        "GMT" | "UT" | "UTC" | "Z" => 0,
        "EST" => -300,
        "EDT" => -240,
        "CST" => -360,
        "CDT" => -300,
        "MST" => -420,
        "MDT" => -360,
        "PST" => -480,
        "PDT" => -420,
        z if (z.starts_with('+') || z.starts_with('-')) && z.len() == 5 && z[1..].bytes().all(|b| b.is_ascii_digit()) => {
            let n: i64 = z[1..3].parse::<i64>().ok()? * 60 + z[3..5].parse::<i64>().ok()?;
            if z.starts_with('-') { -n } else { n }
        }
        _ => 0,
    };
    to_unix(y, mo, d, h, mi, sec, off)
}

/// Atom: "2026-12-14T21:03:00+01:00" or "...Z", fractions allowed.
pub fn rfc3339(s: &str) -> Option<u64> {
    let s = s.trim();
    if s.len() < 19 || !s.is_char_boundary(19) {
        return None;
    }
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<u32>().ok();
    let (y, mo, d, h, mi, sec) = (n(0, 4)? as i64, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if &s[4..5] != "-" || &s[7..8] != "-" || !matches!(&s[10..11], "T" | "t" | " ") || &s[13..14] != ":" || &s[16..17] != ":" {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(r) = rest.strip_prefix('.') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let off = match rest {
        "" | "Z" | "z" => 0,
        z if z.len() == 6 && z.is_ascii() && (z.starts_with('+') || z.starts_with('-')) && &z[3..4] == ":" => {
            let m: i64 = z[1..3].parse::<i64>().ok()? * 60 + z[4..6].parse::<i64>().ok()?;
            if z.starts_with('-') { -m } else { m }
        }
        _ => return None,
    };
    to_unix(y, mo, d, h, mi, sec, off)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:torrent="http://xmlns.ezrss.it/0.1/" xmlns:nyaa="https://nyaa.si/xmlns/nyaa">
<channel><title>Made-up tracker</title><link>https://example.org/</link>
<item><title>River Survey 2026 &amp; More</title><link>https://example.org/view/1</link>
<guid isPermaLink="false">one</guid><pubDate>Mon, 14 Dec 2026 21:03:00 +0100</pubDate>
<enclosure url="https://example.org/get/1.torrent?key=SECRET" length="734003200" type="application/x-bittorrent"/>
<torrent:infoHash>0123456789ABCDEF0123456789ABCDEF01234567</torrent:infoHash></item>
<item><title><![CDATA[Field <Notes> 水]]></title><link>magnet:?xt=urn:btih:abcdefabcdefabcdefabcdefabcdefabcdefabcd&amp;dn=x</link><nyaa:size>1.5 GiB</nyaa:size></item>
<item><title>Only a page</title><link>javascript:alert(1)</link><enclosure url="file:///C:/Windows/notepad.exe" type="application/x-bittorrent"/></item>
</channel></rss>"#;

    #[test]
    fn reads_rss() {
        let e = parse(RSS.as_bytes()).unwrap();
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].title, "River Survey 2026 & More");
        assert_eq!(e[0].link, "https://example.org/get/1.torrent?key=SECRET");
        assert_eq!(e[0].page, "https://example.org/view/1");
        assert_eq!((e[0].size, e[0].id.as_str()), (734003200, "one"));
        assert_eq!(e[0].hash, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(e[0].date, rfc3339("2026-12-14T20:03:00Z").unwrap());
        assert_eq!(e[1].title, "Field <Notes> 水");
        assert!(e[1].link.starts_with("magnet:?xt=urn:btih:abcdef") && e[1].link.contains("&dn=x"));
        assert_eq!(e[1].hash, "abcdefabcdefabcdefabcdefabcdefabcdefabcd");
        assert_eq!(e[1].size, 1610612736);
        // Neither of its links is ever used, the page is only text.
        assert_eq!((e[2].link.as_str(), e[2].page.as_str()), ("", "javascript:alert(1)"));
    }

    #[test]
    fn reads_atom() {
        let a = r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>x</title>
<entry><title type="html">Notes &lt;b&gt;bold&lt;/b&gt;</title><id>tag:a,1</id><updated>2026-12-14T21:03:00.5+01:00</updated>
<link rel="alternate" href="https://example.org/a"/><link rel="enclosure" type="application/x-bittorrent" length="42" href="https://example.org/dl/7"/></entry>
<entry><title>Second</title><link href="magnet:?xt=urn:btih:MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U"/></entry></feed>"#;
        let e = parse(a.as_bytes()).unwrap();
        assert_eq!(e[0].title, "Notes <b>bold</b>");
        assert_eq!((e[0].link.as_str(), e[0].size, e[0].page.as_str()), ("https://example.org/dl/7", 42, "https://example.org/a"));
        assert_eq!(e[0].date, rfc3339("2026-12-14T20:03:00Z").unwrap());
        assert_eq!(e[1].hash, "6162636465666768696a6b6c6d6e6f7071727374");
    }

    #[test]
    fn refuses_what_could_hurt() {
        let bomb = r#"<?xml version="1.0"?><!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;">]><rss><channel><item><title>&lol2;</title></item></channel></rss>"#;
        assert_eq!(parse(bomb.as_bytes()), Err(WHY_DTD));
        let ext = r#"<rss><channel><item><title>&xxe;</title></item></channel></rss>"#;
        // An entity nobody defined stays as it's written.
        assert_eq!(parse(ext.as_bytes()).unwrap()[0].title, "&xxe;");
        let deep = format!("<rss>{}{}</rss>", "<a>".repeat(100), "</a>".repeat(100));
        assert_eq!(parse(deep.as_bytes()), Err("its elements sit too deep inside each other"));
        for bad in ["<rss><channel>", "<rss><a></b></rss>", "<html><body>hi</body></html>", "", "just text", "<rss></rss><rss></rss>", "<rss a=b></rss>", "<rss", "<rdf:RDF></rdf:RDF>"] {
            assert!(parse(bad.as_bytes()).is_err(), "{bad}");
        }
        assert!(parse(&[0xff, 0xfe, b'<', 0]).is_err());
        assert!(parse(br#"<?xml version="1.0" encoding="EBCDIC"?><rss/>"#).is_err());
        // Broken UTF-8 is "?" then, not the end.
        let broken = b"<rss><channel><item><title>A\xff\xfeB</title><link>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567</link></item></channel></rss>";
        assert_eq!(parse(broken).unwrap()[0].title, "A\u{fffd}\u{fffd}B");
        let latin = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><rss><channel><item><title>Caf\xe9</title></item></channel></rss>";
        assert_eq!(parse(latin).unwrap()[0].title, "Café");
    }

    #[test]
    fn titles_with_hidden_signs() {
        let t = "<rss><channel><item><title>evil\u{202e}gpj.exe\n\t\u{7}bell&#8238;&#0;&#x7;</title></item></channel></rss>";
        let e = parse(t.as_bytes()).unwrap();
        assert_eq!(e[0].title, "evil?gpj.exe ?bell?&#0;?");
        assert!(!e[0].title.contains(crate::proto::is_hidden));
    }

    #[test]
    fn many_entries_stop_at_the_limit() {
        let mut f = String::from("<rss><channel>");
        for i in 0..10_000 {
            f.push_str(&format!("<item><title>n{i}</title></item>"));
        }
        // It isn't even closed: what comes after the limit isn't read.
        let e = parse(f.as_bytes()).unwrap();
        assert_eq!((e.len(), e[199].title.as_str()), (ENTRIES, "n199"));
    }

    #[test]
    fn links() {
        for good in ["magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567", "MAGNET:?dn=a&xt=urn:btih:MFRGGZDFMZTWQ2LKNNWG23TPOBYXE43U", "https://a.example/x.torrent", "https://a.example:8443/dl/X.TORRENT?passkey=1"] {
            assert!(torrent_link(good, false).is_some(), "{good}");
        }
        for bad in ["javascript:alert(1)", "file:///C:/x.torrent", "http://a.example/x.torrent", "https://a.example/page", "magnet:?xt=urn:btih:nothex", "https://user@a.example/x.torrent", "https://[::1]/x.torrent", "data:text/html,x.torrent", "https://a.example/x.torrent\u{202e}", "\\\\server\\share\\x.torrent", "https://a b/x.torrent"] {
            assert!(torrent_link(bad, false).is_none(), "{bad}");
        }
        assert_eq!(torrent_link("https://a.example/dl/7", true).as_deref(), Some("https://a.example/dl/7"));
        let u = parse_https("https://Feeds.Example.org:444/rss?passkey=abc#x").unwrap();
        assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("feeds.example.org", 444, "/rss?passkey=abc"));
        assert_eq!(host_of("https://feeds.example.org/rss?passkey=abc"), "feeds.example.org");
        assert_eq!(u.join("/b").unwrap().text(), "https://feeds.example.org:444/b");
        assert_eq!(u.join("c?d").unwrap().text(), "https://feeds.example.org:444/c?d");
        assert_eq!(u.join("//other.example/z").unwrap().host, "other.example");
        assert!(u.join("http://other.example/").is_err() && u.join("file:///C:/").is_err() && u.join("javascript:x").is_err());
        assert_eq!(parse_https("https://10.0.0.1/").unwrap().ipv4(), Some(std::net::Ipv4Addr::new(10, 0, 0, 1)));
        assert_eq!(parse_https("https://010.0.0.1/").unwrap().ipv4(), None);
    }

    #[test]
    fn sizes_and_dates() {
        assert_eq!(human_size("700 MB"), Some(700_000_000));
        assert_eq!(human_size("1,5 GiB"), Some(1610612736));
        assert_eq!(human_size("lots"), None);
        assert_eq!(human_size("1e400"), None);
        assert_eq!(rfc822("Mon, 14 Dec 2026 21:03:00 GMT"), rfc3339("2026-12-14T21:03:00Z"));
        // A sign that isn't plain text where the zone should be: no date, and no harm.
        assert_eq!(rfc3339("2026-12-14T21:03:00+1é00"), None);
        assert_eq!(rfc3339("2026-12-14T21:03:00é1:00"), None);
        assert_eq!(rfc822("14 Dec 26 21:03 -0500"), rfc3339("2026-12-15T02:03:00Z"));
        assert_eq!(rfc3339("1970-01-01T00:00:00Z"), None);
        for bad in ["", "yesterday", "Mon, 99 Foo 2026", "2026-13-01T00:00:00Z", "2026-12-14T21:03:00+5"] {
            assert!(rfc822(bad).is_none() || rfc3339(bad).is_none(), "{bad}");
        }
    }

    /// Step 3's way: broken feeds by the thousand must never crash it or take long.
    #[test]
    fn broken_feeds() {
        let base = RSS.as_bytes().to_vec();
        let rounds = std::env::var("HR_ROUNDS").ok().and_then(|x| x.parse().ok()).unwrap_or(20_000);
        let mut r = [0u8; 16];
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            crate::rand::fill(&mut r);
            let mut b = base.clone();
            for k in 0..1 + (r[0] % 6) as usize {
                let at = (u16::from_le_bytes([r[1 + k], r[2 + k]]) as usize) % b.len();
                b[at] = [b'<', b'>', b'&', b'"', b'/', 0xff, b';', r[9]][(r[10 + k % 4] % 8) as usize];
            }
            b.truncate(if r[15] & 3 == 0 { r[14] as usize * 4 % b.len() } else { b.len() });
            if let Ok(e) = parse(&b) {
                assert!(e.len() <= ENTRIES);
                for x in e {
                    assert!(x.title.chars().count() <= TITLE && !x.title.contains(crate::proto::is_hidden));
                    assert!(x.link.is_empty() || torrent_link(&x.link, true).is_some());
                }
            }
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }

    #[test]
    fn torznab_answers_are_read_and_links_home_only_from_home() {
        let xml = br#"<?xml version="1.0"?><rss version="2.0" xmlns:torznab="http://torznab.com/schemas/2015/feed"><channel>
<item><title>Big Buck Bunny</title><link>http://localhost:9117/dl/x?jackett_apikey=K&amp;file=a</link>
<enclosure url="http://localhost:9117/dl/x?jackett_apikey=K&amp;file=a" length="5" type="application/x-bittorrent"/>
<torznab:attr name="seeders" value="42"/><torznab:attr name="size" value="734003200"/></item>
<item><title>Sintel</title><link>http://localhost:9117/dl/y</link>
<torznab:attr name="magneturl" value="magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&amp;dn=Sintel"/></item>
<item><title>Elsewhere</title><link>http://evil.org:9117/dl/z.torrent</link><enclosure url="http://localhost:9118/dl/z" type="application/x-bittorrent"/></item>
</channel></rss>"#;
        let e = parse_from(xml, Some("http://localhost:9117")).unwrap();
        assert_eq!((e[0].seeders, e[0].size), (Some(42), 734003200));
        assert_eq!(e[0].link, "http://localhost:9117/dl/x?jackett_apikey=K&file=a");
        assert!(e[1].link.starts_with("magnet:?xt=urn:btih:0123"));
        assert_eq!(e[2].link, "");
        // As a feed, or from another source: links home are never used.
        assert!(parse(xml).unwrap().iter().all(|e| !e.link.starts_with("http:")));
        assert_eq!(parse_from(xml, Some("http://localhost:9118")).unwrap()[0].link, "");
    }
}
