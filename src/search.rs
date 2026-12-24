//! Search, through sources the user adds (2026-12-14: no sites built in, the choice is
//! the user's). A source is a search address that answers in RSS or Torznab, the format of
//! Jackett and Prowlarr. It's only ever read as data, by the feeds' strict reader
//! (`feedxml.rs`), inside the box.
//!
//! Two kinds of source:
//! - On the internet: https only, fetched by the box through the VPN only, like a feed.
//! - On this PC (Jackett or Prowlarr): `http://localhost:port/…`, `127.0.0.1` or `[::1]`.
//!   The box may never reach this PC, so this part fetches it (`local_get`): only that one
//!   address and port, no redirect except to a magnet link, size and time limits. What it
//!   gets is handed to the box unread, and read there.
//!
//! An address can hold a personal key (Jackett's apikey): like a feed's, it's kept only in
//! `search.conf`, and the window, logs and problem entries only ever see its site's name.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::feedxml;

pub const MOST_SOURCES: usize = 10;
pub const ANSWER_BYTES: usize = crate::feeds::FEED_BYTES;
pub const SECONDS: u64 = 25;
const FILE: &str = "search.conf";
/// Where the search words go. Without it they go at the end.
pub const WORDS: &str = "{q}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: u32,
    pub on: bool,
    /// Never shown, never logged: it can hold a personal key.
    pub url: String,
}

/// Where a source is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// On the internet: the box fetches it through the VPN.
    Web,
    /// On this PC: "http://127.0.0.1:9117" and the like, its origin exactly.
    Here(String),
}

/// One result, or what one source said.
pub type Answer = (String, Result<Vec<feedxml::Entry>, String>);

/// A result to add: a .torrent's bytes, or a magnet link a source on this PC led to.
pub enum Got {
    Torrent(Vec<u8>),
    Magnet(String),
}

// ---------- addresses ----------

fn here_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
}

/// "http://localhost:9117/…" → its origin with the host as written, and the address it means.
fn here(url: &str) -> Option<(String, SocketAddr, String)> {
    let rest = url.strip_prefix("http://").or_else(|| url.get(..7).filter(|p| p.eq_ignore_ascii_case("http://")).map(|_| &url[7..]))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (hostport, path) = rest.split_at(end);
    if hostport.contains('@') {
        return None;
    }
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && (!h.starts_with('[') || h.ends_with(']')) => (h, p.parse::<u16>().ok().filter(|p| *p > 0)?),
        _ if hostport.starts_with('[') => return None,
        _ => (hostport, 80),
    };
    if !here_host(host) {
        return None;
    }
    let ip: std::net::IpAddr = if host == "[::1]" { Ipv6Addr::LOCALHOST.into() } else { Ipv4Addr::LOCALHOST.into() };
    let path = if path.is_empty() { "/".to_string() } else if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    Some((format!("http://{}:{port}", host.to_ascii_lowercase()), SocketAddr::new(ip, port), path))
}

/// Whether an address can be a source, and where it is.
pub fn place(url: &str) -> Result<Place, String> {
    let url = url.trim();
    if url.len() > feedxml::URL || url.contains(|c: char| c.is_whitespace() || crate::proto::is_hidden(c)) {
        return Err("That isn't a search address.".into());
    }
    if let Some((origin, _, _)) = here(url) {
        return Ok(Place::Here(origin));
    }
    if url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        return Err("Sites on the internet are only asked over https. Plain http is only for Jackett or Prowlarr on this PC (localhost).".into());
    }
    let u = feedxml::parse_https(url).map_err(|_| "That isn't a search address. It starts with https://, or http://localhost for Jackett or Prowlarr on this PC.".to_string())?;
    if u.ipv4().is_some() || feedxml::home_name(&u.host) {
        return Err("Sites on the internet are asked by name, never by a bare address or a name of your home network.".into());
    }
    Ok(Place::Web)
}

/// The site's name, the only thing the window sees of a source.
pub fn name(url: &str) -> String {
    match here(url) {
        Some((origin, _, _)) => origin.trim_start_matches("http://").to_string(),
        None => feedxml::host_of(url),
    }
}

/// The address with the search words in it, each one encoded.
pub fn address(url: &str, words: &str) -> String {
    let mut q = String::new();
    for b in words.trim().bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => q.push(b as char),
            b' ' => q.push_str("%20"),
            _ => q.push_str(&format!("%{b:02X}")),
        }
    }
    if url.contains(WORDS) {
        url.replacen(WORDS, &q, 1)
    } else {
        format!("{url}{q}")
    }
}

/// A link a source on this PC gave: only one back to that same source.
pub fn here_link(link: &str, origin: &str) -> Option<String> {
    let link = link.trim();
    if link.len() > feedxml::LINK || link.contains(|c: char| c.is_whitespace() || crate::proto::is_hidden(c)) {
        return None;
    }
    let (o, _, _) = here(link)?;
    (o == origin).then(|| link.to_string())
}

/// A short, fixed reason for what went wrong with a source.
pub fn reason(code: &str, here: bool) -> String {
    match code {
        "connect" if here => "Nothing answered there. Is Jackett or Prowlarr running?".into(),
        "answer" => "Its answer was broken.".into(),
        "redirect" => "It sent Honryuu somewhere else, and that isn't followed.".into(),
        "offline" => "There's no internet connection right now.".into(),
        "unguarded" => "Sites on the internet are only asked while \"Only download through a VPN\" is on.".into(),
        _ => crate::feeds::reason(code),
    }
}

// ---------- the sources, as kept ----------

pub fn load(home: &Path) -> Vec<Source> {
    let text = std::fs::read_to_string(home.join(FILE)).unwrap_or_default();
    let mut out: Vec<Source> = Vec::new();
    for l in text.lines().take(MOST_SOURCES * 2) {
        let mut f = l.splitn(3, '\t');
        let (Some(id), Some(on), Some(url)) = (f.next(), f.next(), f.next()) else { continue };
        let Ok(id) = id.parse() else { continue };
        if place(url).is_ok() && out.len() < MOST_SOURCES && !out.iter().any(|s| s.id == id) {
            out.push(Source { id, on: on == "1", url: url.to_string() });
        }
    }
    out
}

pub fn save(home: &Path, all: &[Source]) -> bool {
    let text: String = all.iter().map(|s| format!("{}\t{}\t{}\n", s.id, s.on as u8, s.url)).collect();
    crate::store::write_whole(&home.join(FILE), text.as_bytes())
}

/// Adds one. The error says in plain words why not.
pub fn add(home: &Path, url: &str) -> Result<(), String> {
    let url = url.trim();
    place(url)?;
    let mut all = load(home);
    if all.len() >= MOST_SOURCES {
        return Err(format!("At most {MOST_SOURCES} search sources."));
    }
    if all.iter().any(|s| s.url == url) {
        return Err("It's there already.".into());
    }
    let id = all.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    all.push(Source { id, on: true, url: url.to_string() });
    save(home, &all).then_some(()).ok_or_else(|| "It couldn't be saved. Is the drive full?".into())
}

// ---------- asking a source on this PC ----------

/// What a source on this PC answered.
#[derive(Debug, PartialEq)]
pub enum Local {
    Body(Vec<u8>),
    /// It led to a magnet link (Jackett does that for torrents that only have one).
    Magnet(String),
}

/// A GET to a source on this PC. Only the address and port of `origin`, no proxy, no
/// redirect except to a magnet link, at most `most` bytes and `SECONDS`.
pub fn local_get(url: &str, origin: &str, most: usize) -> Result<Local, String> {
    let (o, to, path) = here(url).ok_or("home")?;
    if o != origin {
        return Err("home".into());
    }
    let deadline = Instant::now() + Duration::from_secs(SECONDS);
    let left = || deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
    let mut s = TcpStream::connect_timeout(&to, Duration::from_secs(5)).map_err(|_| "connect")?;
    s.set_read_timeout(Some(left())).map_err(|_| "connect")?;
    s.set_write_timeout(Some(Duration::from_secs(5))).map_err(|_| "connect")?;
    let host = o.trim_start_matches("http://");
    let ask = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Honryuu\r\nAccept: application/rss+xml, application/xml, application/x-bittorrent, */*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n");
    s.write_all(ask.as_bytes()).map_err(|_| "connect")?;
    read_answer(s, most, deadline)
}

/// What came back, read carefully.
fn read_answer<S: Read>(s: S, most: usize, deadline: Instant) -> Result<Local, String> {
    let mut r = BufReader::new(s);
    let mut line = String::new();
    let mut head_bytes = 0usize;
    let next_line = |r: &mut BufReader<S>, line: &mut String, total: &mut usize, limit: usize| -> Result<(), String> {
        line.clear();
        let n = r.by_ref().take(8192).read_line(line).map_err(|_| "slow")?;
        *total += n;
        if n == 0 || !line.ends_with('\n') || *total > limit || Instant::now() > deadline {
            return Err("answer".into());
        }
        Ok(())
    };
    next_line(&mut r, &mut line, &mut head_bytes, 64 * 1024)?;
    let mut words = line.split_ascii_whitespace();
    if !matches!(words.next(), Some("HTTP/1.0" | "HTTP/1.1")) { return Err("answer".into()); }
    let status: u16 = words.next().filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|c| c.parse().ok()).ok_or("answer")?;
    let (mut length, mut chunked, mut location) = (None::<usize>, false, None::<String>);
    loop {
        next_line(&mut r, &mut line, &mut head_bytes, 64 * 1024)?;
        let l = line.trim_end();
        if l.is_empty() {
            break;
        }
        let Some((k, v)) = l.split_once(':') else { return Err("answer".into()) };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" if length.is_none() && !chunked => length = Some(v.parse().map_err(|_| "answer")?),
            "transfer-encoding" if length.is_none() && !chunked && v.eq_ignore_ascii_case("chunked") => chunked = true,
            "content-length" | "transfer-encoding" => return Err("answer".into()),
            "location" => location = Some(v.to_string()),
            "content-encoding" if !v.eq_ignore_ascii_case("identity") => return Err("packed".into()),
            _ => {}
        }
    }
    if (300..400).contains(&status) {
        // Only to a magnet link: anything else would lead somewhere else.
        return match location.and_then(|l| feedxml::torrent_link(&l, false).filter(|m| m.starts_with("magnet:"))) {
            Some(m) => Ok(Local::Magnet(m)),
            None => Err("redirect".into()),
        };
    }
    if status != 200 {
        return Err(format!("status:{status}"));
    }
    if length.is_some_and(|n| n > most) {
        return Err("big".into());
    }
    let mut body = Vec::new();
    if chunked {
        let mut chunk_bytes = 0;
        let limit = most.saturating_mul(6).clamp(128 * 1024, 8 << 20);
        loop {
            next_line(&mut r, &mut line, &mut chunk_bytes, limit)?;
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or("").trim(), 16).map_err(|_| "answer")?;
            if size == 0 {
                break;
            }
            if size > most.saturating_sub(body.len()) {
                return Err("big".into());
            }
            let at = body.len();
            body.resize(at + size, 0);
            r.read_exact(&mut body[at..]).map_err(|_| "slow")?;
            next_line(&mut r, &mut line, &mut chunk_bytes, limit)?;
            if line != "\r\n" { return Err("answer".into()); }
            if Instant::now() > deadline {
                return Err("slow".into());
            }
        }
    } else {
        let n = r.take(length.unwrap_or(most + 1) as u64).take(most as u64 + 1).read_to_end(&mut body).map_err(|_| "slow")?;
        if n > most {
            return Err("big".into());
        }
        if length.is_some_and(|l| l != n) {
            return Err("answer".into());
        }
    }
    if Instant::now() > deadline {
        return Err("slow".into());
    }
    Ok(Local::Body(body))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn addresses_are_checked_and_words_go_in() {
        assert_eq!(place("http://localhost:9117/api/v2.0/indexers/all/results/torznab/api?apikey=K&t=search&q="), Ok(Place::Here("http://localhost:9117".into())));
        assert_eq!(place("http://127.0.0.1:9696/1/api?t=search&q={q}"), Ok(Place::Here("http://127.0.0.1:9696".into())));
        assert_eq!(place("http://[::1]:9117/x?q="), Ok(Place::Here("http://[::1]:9117".into())));
        assert_eq!(place("https://search.example.org/rss?q="), Ok(Place::Web));
        for bad in ["http://example.org/rss?q=", "http://localhost.evil.org:9117/", "http://user@localhost:9117/", "https://192.168.1.5/rss", "https://router.local/q=", "file:///C:/x", "javascript:alert(1)", "http://localhost:0/", "http://[::1/", "https://exa mple.org/"] {
            assert!(place(bad).is_err(), "{bad}");
        }
        assert_eq!(address("https://s.example/rss?q=", "big buck bunny"), "https://s.example/rss?q=big%20buck%20bunny");
        assert_eq!(address("https://s.example/rss?q={q}&cat=1", "a&b=c#d 水"), "https://s.example/rss?q=a%26b%3Dc%23d%20%E6%B0%B4&cat=1");
        assert_eq!(name("http://localhost:9117/api?apikey=SECRET"), "localhost:9117");
        assert!(!name("https://s.example/rss?key=SECRET").contains("SECRET"));
        assert_eq!(here_link("http://localhost:9117/dl/x?jackett_apikey=K", "http://localhost:9117").as_deref(), Some("http://localhost:9117/dl/x?jackett_apikey=K"));
        assert_eq!(here_link("http://localhost:9118/dl/x", "http://localhost:9117"), None);
        assert_eq!(here_link("http://127.0.0.1:9117/dl/x", "http://localhost:9117"), None);
    }

    #[test]
    fn sources_are_kept_and_checked_again() {
        let home = std::env::temp_dir().join(format!("honryuu-search-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let _ = std::fs::remove_file(home.join(FILE));
        add(&home, "http://localhost:9117/api?q=").unwrap();
        assert!(add(&home, "http://localhost:9117/api?q=").is_err());
        add(&home, "https://s.example/rss?q=").unwrap();
        std::fs::write(home.join(FILE), std::fs::read_to_string(home.join(FILE)).unwrap() + "7\t1\thttp://evil.org/\nbroken line\n").unwrap();
        let all = load(&home);
        assert_eq!(all.iter().map(|s| (s.id, s.on)).collect::<Vec<_>>(), [(1, true), (2, true)]);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A made-up Jackett on this PC that answers what it's told to, once.
    fn serve(answer: Vec<u8>, wait: Duration) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                // The whole question first: closing with some of it unread would cut the answer off
                // on a busy PC, when it comes in two parts.
                let (mut asked, mut buf) = (Vec::new(), [0u8; 4096]);
                while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf) {
                        Ok(n) if n > 0 => asked.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                }
                std::thread::sleep(wait);
                let _ = s.write_all(&answer);
                let _ = s.shutdown(std::net::Shutdown::Write);
                let _ = s.read(&mut buf);
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[test]
    fn a_source_on_this_pc_is_asked() {
        let ok = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
        let o = serve(ok("<rss/>"), Duration::ZERO);
        assert_eq!(local_get(&format!("{o}/api?q=x"), &o, 1000), Ok(Local::Body(b"<rss/>".to_vec())));
        // Chunked.
        let o = serve(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\n<rs\r\n3\r\ns/>\r\n0\r\n\r\n".to_vec(), Duration::ZERO);
        assert_eq!(local_get(&format!("{o}/"), &o, 1000), Ok(Local::Body(b"<rss/>".to_vec())));
        // Only the source's own address.
        let o = serve(ok(""), Duration::ZERO);
        assert_eq!(local_get("http://127.0.0.1:1/", &o, 1000), Err("home".into()));
        assert_eq!(local_get("http://example.org/", "http://example.org", 1000), Err("home".into()));
    }

    /// Without a connection: a program like AdGuard stands between the two ends of one, for every program it hasn't
    /// seen before (each new build of this test), and answers a broken answer with its own "502".
    #[test]
    fn answers_are_read_carefully() {
        let ok = |body: &str| format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
        let read = |answer: Vec<u8>, most| read_answer(&answer[..], most, Instant::now() + Duration::from_secs(SECONDS));
        assert_eq!(read(ok("<rss/>"), 1000), Ok(Local::Body(b"<rss/>".to_vec())));
        assert_eq!(read(b"OTHER 200 OK\r\n\r\n".to_vec(), 1000), Err("answer".into()));
        assert_eq!(read([&b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n"[..],
            &b"1\r\nx\r\n".repeat(14000), b"0\r\n\r\n"].concat(), 14000), Ok(Local::Body(vec![b'x'; 14000])));
        // Too big, said or not said.
        assert_eq!(read(ok(&"x".repeat(2000)), 1000), Err("big".into()));
        assert_eq!(read([&b"HTTP/1.1 200 OK\r\n\r\n"[..], &vec![b'x'; 5000]].concat(), 1000), Err("big".into()));
        assert_eq!(read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFF\r\n".to_vec(), 1000), Err("big".into()));
        // A size that would overflow after a first small piece: refused, not a crash.
        assert_eq!(read(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nx\r\nffffffffffffffff\r\n".to_vec(), 1000), Err("big".into()));
        // Redirects: only to a magnet link.
        let m = format!("magnet:?xt=urn:btih:{}", "a".repeat(40));
        assert_eq!(read(format!("HTTP/1.1 302 Found\r\nLocation: {m}\r\nContent-Length: 0\r\n\r\n").into_bytes(), 1000), Ok(Local::Magnet(m)));
        assert_eq!(read(b"HTTP/1.1 302 Found\r\nLocation: http://evil.org/x.torrent\r\n\r\n".to_vec(), 1000), Err("redirect".into()));
        // Packed, odd, endless head.
        assert_eq!(read(b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n".to_vec(), 1000), Err("packed".into()));
        assert!(read(b"nonsense".to_vec(), 1000).is_err());
        assert_eq!(read([&b"HTTP/1.1 200 OK\r\n"[..], &b"X: y\r\n".repeat(20_000)].concat(), 1000), Err("answer".into()));
    }
}
