//! Reading a feed or a .torrent over https: inside the box, through the VPN
//! only, never to this PC or the home network.
//!
//! - Only https, also after a redirect, and at most `REDIRECTS` of those.
//! - Names are looked up through the VPN's name server (dns.rs). A name of the
//!   home network, or one that leads there, isn't read: every address a name
//!   gives must be outside.
//! - Everything of one reading together has `SECONDS`; whatever still goes on
//!   then is cut off, also a site that drips one byte at a time.
//! - At most `max` bytes. Nothing comes packed (we ask for it unpacked and
//!   refuse a packed answer), so there's nothing to blow up.
//!
//! Errors are short code words; the supervisor turns them into its own sentences
//! (`feeds::reason`) and never shows the box's words.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use crate::feeds::{FEED_BYTES, REDIRECTS, SECONDS, TORRENT_BYTES};
use crate::feedxml::{self, parse_https, Url};
use crate::tls::{self, Tls, Trust};

/// The answer's head may be this big.
const HEAD: usize = 64 * 1024;

type Resolve = dyn Fn(&str) -> Result<Vec<Ipv4Addr>, String> + Send + Sync;

/// How the box reaches the internet.
pub struct Way {
    /// Our address on the VPN and its adapter's number. None: tests on this PC only.
    pub via: Option<(Ipv4Addr, u32)>,
    /// Looks a name up through the VPN's name server.
    pub resolve: Box<Resolve>,
    /// Test runs only: the one address the filter lets through.
    pub allow: Option<Ipv4Addr>,
    /// This PC's own addresses.
    pub own: Vec<Ipv4Addr>,
    pub trust: Trust,
}

/// Names of the home network or of this PC: never even looked up.
pub fn home_name(h: &str) -> bool {
    const ENDS: &[&str] = &[".localhost", ".local", ".lan", ".home", ".internal", ".intranet", ".corp", ".home.arpa", ".localdomain", ".invalid"];
    h == "localhost" || !h.contains('.') || ENDS.iter().any(|e| h.ends_with(e))
}

/// This PC, the home network, and everything else that isn't the internet.
pub fn forbidden(ip: Ipv4Addr, way: &Way) -> bool {
    if Some(ip) == way.allow {
        return false;
    }
    let o = ip.octets();
    ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && o[1] & 0xc0 == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && o[1] & 0xfe == 18)
        || way.own.contains(&ip)
}

/// Cuts the connection off at the deadline, whatever it's doing then.
struct Watchdog {
    stop: Option<mpsc::Sender<()>>,
    fired: Arc<AtomicBool>,
}

impl Watchdog {
    fn new(sock: io::Result<TcpStream>, deadline: Instant) -> Watchdog {
        let (stop, rx) = mpsc::channel::<()>();
        let fired = Arc::new(AtomicBool::new(false));
        let f = fired.clone();
        std::thread::spawn(move || {
            if rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) == Err(mpsc::RecvTimeoutError::Timeout) {
                f.store(true, Ordering::SeqCst);
                if let Ok(s) = sock {
                    let _ = s.shutdown(std::net::Shutdown::Both);
                }
            }
        });
        Watchdog { stop: Some(stop), fired }
    }
    fn fired(&self) -> bool {
        self.fired.load(Ordering::SeqCst)
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        drop(self.stop.take());
    }
}

#[derive(Debug, Default, PartialEq)]
struct Head {
    status: u16,
    len: Option<usize>,
    chunked: bool,
    packed: bool,
    location: Option<String>,
    /// Where the body starts.
    end: usize,
}

fn find(b: &[u8], what: &[u8]) -> Option<usize> {
    b.windows(what.len()).position(|w| w == what)
}

fn head(buf: &[u8]) -> Result<Option<Head>, &'static str> {
    let Some(end) = find(&buf[..buf.len().min(HEAD + 4)], b"\r\n\r\n") else {
        return if buf.len() > HEAD { Err("bad") } else { Ok(None) };
    };
    let text = String::from_utf8_lossy(&buf[..end]);
    let mut lines = text.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut f = first.splitn(3, ' ');
    if !f.next().is_some_and(|v| v.starts_with("HTTP/1.")) {
        return Err("bad");
    }
    let status: u16 = f.next().and_then(|s| (s.len() == 3).then(|| s.parse().ok()).flatten()).filter(|s| (200..600).contains(s)).ok_or("bad")?;
    let mut h = Head { status, end: end + 4, ..Head::default() };
    for (i, l) in lines.enumerate() {
        if i >= 100 {
            return Err("bad");
        }
        let Some((k, v)) = l.split_once(':') else { return Err("bad") };
        let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
        match k.as_str() {
            "content-length" => {
                let n: usize = if v.bytes().all(|b| b.is_ascii_digit()) && v.len() <= 12 { v.parse().map_err(|_| "bad")? } else { return Err("bad") };
                if h.len.is_some_and(|x| x != n) {
                    return Err("bad");
                }
                h.len = Some(n);
            }
            "transfer-encoding" => {
                for c in v.split(',').map(|c| c.trim().to_ascii_lowercase()) {
                    match c.as_str() {
                        "chunked" => h.chunked = true,
                        "identity" | "" => {}
                        _ => h.packed = true,
                    }
                }
            }
            "content-encoding" if !v.is_empty() && !v.eq_ignore_ascii_case("identity") => h.packed = true,
            "location" => h.location = Some(v.to_string()),
            _ => {}
        }
    }
    Ok(Some(h))
}

/// A chunked body: None while it isn't complete.
fn dechunk(b: &[u8], max: usize) -> Result<Option<Vec<u8>>, &'static str> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let Some(le) = find(&b[pos..], b"\r\n") else {
            return if b.len() - pos > 1024 { Err("bad") } else { Ok(None) };
        };
        if le > 1024 {
            return Err("bad");
        }
        let line = String::from_utf8_lossy(&b[pos..pos + le]);
        let hex = line.split(';').next().unwrap_or("").trim();
        if hex.is_empty() || hex.len() > 15 {
            return Err("bad");
        }
        let size = usize::from_str_radix(hex, 16).map_err(|_| "bad")?;
        pos += le + 2;
        if size == 0 {
            return Ok(Some(out));
        }
        if out.len() + size > max {
            return Err("big");
        }
        if b.len() < pos + size + 2 {
            return Ok(None);
        }
        out.extend_from_slice(&b[pos..pos + size]);
        if &b[pos + size..pos + size + 2] != b"\r\n" {
            return Err("bad");
        }
        pos += size + 2;
    }
}

/// One request and its answer: the head, and the body if it's a 200.
fn exchange(ip: Ipv4Addr, url: &Url, max: usize, deadline: Instant, way: &Way) -> Result<(Head, Vec<u8>), String> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err("slow".into());
    }
    let sock = tls::connect(SocketAddrV4::new(ip, url.port), way.via, left.min(Duration::from_secs(10))).map_err(|e| if e.kind() == io::ErrorKind::TimedOut { "slow" } else { "connect" })?;
    let _ = sock.set_read_timeout(Some(left.max(Duration::from_millis(10))));
    let _ = sock.set_write_timeout(Some(left.max(Duration::from_millis(10))));
    let dog = Watchdog::new(sock.try_clone(), deadline);
    let mut t = Tls::client(sock, &url.host, &way.trust).map_err(|e| if dog.fired() { "slow" } else { e })?;
    let host = if url.port == 443 { url.host.clone() } else { format!("{}:{}", url.host, url.port) };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Mozilla/5.0 (compatible)\r\nAccept: application/rss+xml, application/atom+xml, application/xml, text/xml, application/x-bittorrent, */*;q=0.1\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n",
        url.path
    );
    t.write_all(req.as_bytes()).map_err(|_| if dog.fired() { "slow" } else { "connect" })?;
    let mut buf: Vec<u8> = Vec::new();
    let mut h: Option<Head> = None;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = match t.read(&mut chunk) {
            Ok(n) => n,
            Err(_) if dog.fired() => return Err("slow".into()),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err("slow".into()),
            Err(_) => return Err("connect".into()),
        };
        if dog.fired() {
            return Err("slow".into());
        }
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > max + HEAD {
            return Err("big".into());
        }
        if h.is_none() {
            h = head(&buf)?;
        }
        let Some(hd) = &h else { continue };
        // Only a 200 has a body we want.
        if hd.status != 200 {
            break;
        }
        if hd.packed {
            return Err("packed".into());
        }
        if hd.len.is_some_and(|l| l > max) {
            return Err("big".into());
        }
        let body = &buf[hd.end..];
        if body.len() > max && !hd.chunked {
            return Err("big".into());
        }
        let complete = if hd.chunked { buf.ends_with(b"\r\n\r\n") && dechunk(body, max)?.is_some() } else { hd.len.is_some_and(|l| body.len() >= l) };
        if complete {
            break;
        }
    }
    drop(dog);
    let hd = h.ok_or("bad")?;
    if hd.status != 200 {
        return Ok((hd, Vec::new()));
    }
    if hd.packed {
        return Err("packed".into());
    }
    let raw = &buf[hd.end..];
    let body = if hd.chunked {
        dechunk(raw, max)?.ok_or("bad")?
    } else if let Some(l) = hd.len {
        if raw.len() < l {
            return Err("bad".into());
        }
        raw[..l].to_vec()
    } else {
        raw.to_vec()
    };
    if body.len() > max {
        return Err("big".into());
    }
    Ok((hd, body))
}

/// Reads one https address, following at most `REDIRECTS` redirects.
pub fn get(url: &str, max: usize, way: &Way) -> Result<Vec<u8>, String> {
    let deadline = Instant::now() + Duration::from_secs(SECONDS);
    let mut url = parse_https(url).map_err(|_| "https")?;
    for _ in 0..=REDIRECTS {
        let ips = match url.ipv4() {
            Some(ip) => vec![ip],
            None if home_name(&url.host) => return Err("home".into()),
            None => (way.resolve)(&url.host).map_err(|_| "name")?,
        };
        if ips.is_empty() {
            return Err("name".into());
        }
        if ips.iter().any(|ip| forbidden(*ip, way)) {
            return Err("home".into());
        }
        let (hd, body) = exchange(ips[0], &url, max, deadline, way)?;
        match hd.status {
            200 => return Ok(body),
            301 | 302 | 303 | 307 | 308 => {
                let to = hd.location.ok_or("bad")?;
                url = url.join(&to).map_err(|_| "https")?;
            }
            n => return Err(format!("status:{n}")),
        }
    }
    Err("redirects".into())
}

/// A feed, read and taken apart: what the box sends the supervisor.
pub fn feed(url: &str, way: &Way) -> Result<Vec<u8>, String> {
    let body = get(url, FEED_BYTES, way)?;
    let entries = feedxml::parse(&body).map_err(|e| format!("feed:{e}"))?;
    Ok(crate::feeds::encode(&entries))
}

/// A .torrent from a feed. Only its first byte is looked at here: the supervisor
/// has it read like any other .torrent (in the box).
pub fn torrent(url: &str, way: &Way) -> Result<Vec<u8>, String> {
    let b = get(url, TORRENT_BYTES, way)?;
    if !b.starts_with(b"d") {
        return Err("torrent".into());
    }
    Ok(b)
}

/// A small https server on this PC for the tests: it hands each request's path
/// to `answer`, which writes whatever it likes, as slowly as it likes.
pub mod test_server {
    use super::*;

    pub struct Server {
        pub port: u16,
        pub der: Vec<u8>,
        stop: Arc<AtomicBool>,
        ip: Ipv4Addr,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            // Wakes the accept.
            let _ = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from((self.ip, self.port)), Duration::from_millis(500));
        }
    }

    pub fn serve(ip: Ipv4Addr, answer: impl Fn(&str, &mut Tls) + Send + Sync + 'static) -> Result<Server, String> {
        let id = Arc::new(tls::test_id(ip)?);
        let l = std::net::TcpListener::bind((ip, 0)).map_err(|e| e.to_string())?;
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, der) = (stop.clone(), id.der.clone());
        let answer = Arc::new(answer);
        std::thread::spawn(move || {
            for c in l.incoming() {
                if s2.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(c) = c else { continue };
                let (id, answer) = (id.clone(), answer.clone());
                std::thread::spawn(move || {
                    let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = c.set_write_timeout(Some(Duration::from_secs(30)));
                    let Ok(mut t) = Tls::server(c, &id) else { return };
                    let mut req = Vec::new();
                    let mut b = [0u8; 4096];
                    while find(&req, b"\r\n\r\n").is_none() && req.len() < 16 * 1024 {
                        match t.read(&mut b) {
                            Ok(n) if n > 0 => req.extend_from_slice(&b[..n]),
                            _ => return,
                        }
                    }
                    let text = String::from_utf8_lossy(&req);
                    let path = text.split(' ').nth(1).unwrap_or("/").to_string();
                    answer(&path, &mut t);
                });
            }
        });
        Ok(Server { port, der, stop, ip })
    }

    /// An answer with a body.
    pub fn ok(t: &mut Tls, kind: &str, body: &[u8]) {
        let _ = t.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
        let _ = t.write_all(body);
    }
}

#[cfg(test)]
mod tests {
    use super::test_server::{ok, serve};
    use super::*;

    fn way(der: Vec<u8>) -> Way {
        Way {
            via: None,
            resolve: Box::new(|n| match n {
                "feeds.example.org" => Ok(vec![Ipv4Addr::LOCALHOST]),
                "inside.example.org" => Ok(vec![Ipv4Addr::new(8, 8, 8, 8), Ipv4Addr::new(192, 168, 1, 1)]),
                _ => Err("no".into()),
            }),
            allow: Some(Ipv4Addr::LOCALHOST),
            own: vec![],
            trust: Trust::Only(der),
        }
    }

    #[test]
    fn heads_and_chunks() {
        let h = head(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\nxx").unwrap().unwrap();
        assert_eq!((h.status, h.len, h.chunked, h.end), (200, Some(5), true, 66));
        assert!(head(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\n").is_err());
        assert!(head(b"HTTP/1.1 200 OK\r\nContent-Length: -5\r\n\r\n").is_err());
        assert!(head(b"SSH-2.0\r\n\r\n").is_err());
        assert!(head(&vec![b'a'; HEAD + 10]).is_err());
        assert!(head(b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n").unwrap().unwrap().packed);
        assert_eq!(dechunk(b"3\r\nabc\r\n2;x=y\r\nde\r\n0\r\n\r\n", 10).unwrap().unwrap(), b"abcde");
        assert_eq!(dechunk(b"3\r\nabc\r\n", 10).unwrap(), None);
        assert_eq!(dechunk(b"ffffffff\r\n", 10), Err("big"));
        assert!(dechunk(b"zz\r\n", 10).is_err() && dechunk(b"3\r\nabcX\r\n", 10).is_err());
    }

    #[test]
    fn names_and_places_of_home() {
        let w = way(vec![]);
        for h in ["localhost", "router", "nas.local", "printer.lan", "x.home.arpa", "a.localhost"] {
            assert!(home_name(h), "{h}");
        }
        assert!(!home_name("feeds.example.org"));
        for ip in ["10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "255.255.255.255", "224.0.0.1", "127.0.0.2", "198.18.0.1"] {
            assert!(forbidden(ip.parse().unwrap(), &w), "{ip}");
        }
        assert!(!forbidden(Ipv4Addr::new(8, 8, 8, 8), &w) && !forbidden(Ipv4Addr::LOCALHOST, &w));
        let mine = Way { own: vec![Ipv4Addr::new(8, 8, 4, 4)], ..way(vec![]) };
        assert!(forbidden(Ipv4Addr::new(8, 8, 4, 4), &mine));
    }

    #[test]
    fn reads_and_refuses() {
        let s = serve(Ipv4Addr::LOCALHOST, |path, t| match path {
            "/feed" => ok(t, "application/rss+xml", b"<rss><channel><item><title>A</title><link>magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567</link></item></channel></rss>"),
            "/chunked" => {
                let _ = t.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n");
            }
            "/again" => {
                let _ = t.write_all(b"HTTP/1.1 302 Found\r\nLocation: /again\r\nContent-Length: 0\r\n\r\n");
            }
            "/once" => {
                let _ = t.write_all(b"HTTP/1.1 301 Moved\r\nLocation: /feed\r\n\r\n");
            }
            "/http" => {
                let _ = t.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://feeds.example.org/feed\r\n\r\n");
            }
            "/home" => {
                let _ = t.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://192.168.1.1/feed\r\n\r\n");
            }
            "/inside" => {
                let _ = t.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://inside.example.org/feed\r\n\r\n");
            }
            "/gzip" => {
                let _ = t.write_all(b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 4\r\n\r\n\x1f\x8b\x08\x00");
            }
            "/huge" => {
                let _ = t.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\n");
            }
            "/endless" => {
                let _ = t.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                let block = vec![b'x'; 64 * 1024];
                while t.write_all(&block).is_ok() {}
            }
            "/missing" => {
                let _ = t.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            }
            _ => {}
        })
        .unwrap();
        let w = way(s.der.clone());
        let at = |p: &str| format!("https://127.0.0.1:{}{p}", s.port);
        assert!(feed(&at("/feed"), &w).unwrap().starts_with(b"A\tmagnet:"));
        assert_eq!(get(&at("/chunked"), 100, &w).unwrap(), b"hello");
        assert_eq!(get(&at("/once"), FEED_BYTES, &w).unwrap(), get(&at("/feed"), FEED_BYTES, &w).unwrap());
        assert_eq!(get(&at("/again"), 100, &w), Err("redirects".into()));
        assert_eq!(get(&at("/http"), 100, &w), Err("https".into()));
        assert_eq!(get(&at("/home"), 100, &w), Err("home".into()));
        assert_eq!(get(&at("/inside"), 100, &w), Err("home".into()));
        assert_eq!(get(&at("/gzip"), 100, &w), Err("packed".into()));
        assert_eq!(get(&at("/huge"), FEED_BYTES, &w), Err("big".into()));
        assert_eq!(get(&at("/endless"), FEED_BYTES, &w), Err("big".into()));
        assert_eq!(get(&at("/missing"), 100, &w), Err("status:404".into()));
        assert_eq!(get("https://localhost/feed", 100, &w), Err("home".into()));
        assert_eq!(get("https://unknown.example.org/feed", 100, &w), Err("name".into()));
        assert_eq!(get("http://127.0.0.1/feed", 100, &w), Err("https".into()));
        // Without the address made allowed for the test, this PC is never read.
        let strict = Way { allow: None, ..way(s.der.clone()) };
        assert_eq!(get(&at("/feed"), 100, &strict), Err("home".into()));
        // Another certificate: refused.
        assert_eq!(get(&at("/feed"), 100, &way(tls::test_id(Ipv4Addr::LOCALHOST).unwrap().der.clone())), Err("tls".into()));
    }
}
