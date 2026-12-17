//! Fetching over https through the VPN only, for the few things Honryuu itself asks the internet
//! (updates, the leak check). Every connection is bound to the VPN's own address and pinned to its
//! adapter, names are looked up with the VPN's own name server (`honryuu::dns`), and only so much
//! of an answer is read. No VPN, no fetch. With "Only download through a VPN" off, the adapter
//! Windows uses for the internet takes the VPN's place, as it does for the downloads.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use honryuu::adapters::{self, Adapter};
use honryuu::view::Leaving;
use tauri::Url;

use crate::App;

const AGENT: &str = concat!("Honryuu/", env!("CARGO_PKG_VERSION"));

/// The VPN, as far as fetching goes: its own address, its adapter, its name server.
pub struct Way {
    guid: String,
    pub local: Ipv4Addr,
    pub if_index: u32,
    pub server: Ipv4Addr,
    /// Where NAT-PMP is asked: the setting, or the adapter's gateway.
    pub gateway: Option<Ipv4Addr>,
    /// "Only download through a VPN" is off.
    pub own: bool,
}

impl Way {
    fn matches(&self, a: &Adapter) -> bool {
        a.up && !self.guid.is_empty() && a.guid.eq_ignore_ascii_case(&self.guid)
            && self.if_index != 0 && a.if_index == self.if_index && !self.local.is_unspecified()
            && a.ipv4.contains(&self.local) && a.name_server(self.own) == Some(self.server)
    }

    pub fn current(&self) -> bool {
        adapters::list().iter().any(|a| self.matches(a))
    }
}

fn v4(l: &[std::net::IpAddr]) -> Option<Ipv4Addr> {
    l.iter().find_map(|i| if let std::net::IpAddr::V4(x) = i { Some(*x) } else { None })
}

fn way(a: &Adapter, gateway: Option<Ipv4Addr>, own: bool) -> Option<Way> {
    Some(Way { guid: a.guid.clone(), local: *a.ipv4.first()?, if_index: a.if_index, server: a.name_server(own)?, gateway: gateway.or_else(|| v4(&a.gateways)), own })
}

/// The VPN chosen in the settings, if it's connected. `no`: what to say if not.
pub fn the_way(app: &App, no: &str) -> Result<Way, String> {
    let cfg = app.config().ok_or(no)?;
    if !cfg.require_vpn {
        return adapters::default_route().and_then(|a| way(&a, None, true)).ok_or_else(|| "There's no internet connection right now. Connect this PC, then try again.".into());
    }
    adapters::find(&cfg.vpn).filter(|a| a.up).and_then(|a| way(&a, cfg.natpmp_gateway, false)).ok_or_else(|| no.into())
}

/// Https on its own port, to a name (never a bare address), without a user name.
pub fn plain_https(u: &Url) -> bool {
    let host = u.host_str().unwrap_or("");
    u.scheme() == "https" && u.port().is_none() && u.username().is_empty() && u.password().is_none() && host.parse::<std::net::IpAddr>().is_err() && !host.starts_with('[') && !host.is_empty()
}

fn tls() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            // ring has no post-quantum key exchange, but it builds without extra tools, and what's
            // fetched is public and checked by its signature anyway.
            #[allow(deprecated)]
            let ring = rustls::crypto::ring::default_provider();
            let c = rustls::ClientConfig::builder_with_provider(Arc::new(ring))
                .with_safe_default_protocol_versions()
                .expect("the ring provider knows TLS 1.2 and 1.3")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(c)
        })
        .clone()
}

pub enum Fail {
    /// Couldn't get there, or the line broke.
    Reach,
    /// An answer that isn't what it should be: too big, malformed, or sent elsewhere.
    Odd,
    Status(u16),
}

struct Answer {
    status: u16,
    location: Option<String>,
    body: Vec<u8>,
}

/// One GET, no redirects followed. `progress` hears how much of the body has come.
fn get_once(w: &Way, u: &Url, accept: &str, most: u64, progress: &mut dyn FnMut(u64, u64)) -> Result<Answer, Fail> {
    let host = u.host_str().ok_or(Fail::Odd)?.to_string();
    if !w.current() {
        return Err(Fail::Reach);
    }
    let leaving = Leaving::default();
    let ips = honryuu::dns::resolve(&host, w.server, w.local, w.if_index, &leaving).map_err(|_| Fail::Reach)?;
    // Check the entire answer before connecting, including on each redirect.
    let local = adapters::list();
    if local.is_empty() || ips.iter().any(|ip| {
        !honryuu::dns::public_destination(*ip) || local.iter().any(|a| a.all.contains(&std::net::IpAddr::V4(*ip)))
    }) {
        return Err(Fail::Reach);
    }
    if !local.iter().any(|a| w.matches(a)) {
        return Err(Fail::Reach);
    }
    let tcp = ips
        .iter()
        .take(3)
        .take_while(|_| w.current())
        .find_map(|ip| honryuu::natpmp::vpn_tcp(w.local, w.if_index, SocketAddrV4::new(*ip, 443), Duration::from_secs(10)).ok())
        .ok_or(Fail::Reach)?;
    tcp.set_read_timeout(Some(Duration::from_secs(30))).map_err(|_| Fail::Reach)?;
    tcp.set_write_timeout(Some(Duration::from_secs(30))).map_err(|_| Fail::Reach)?;
    let name = rustls::pki_types::ServerName::try_from(host.clone()).map_err(|_| Fail::Odd)?;
    let conn = rustls::ClientConnection::new(tls(), name).map_err(|_| Fail::Odd)?;
    let mut s = rustls::StreamOwned::new(conn, tcp);
    let path = match u.query() {
        Some(q) => format!("{}?{q}", u.path()),
        None => u.path().to_string(),
    };
    let ask = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: {AGENT}\r\nAccept: {accept}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n");
    s.write_all(ask.as_bytes()).map_err(|_| Fail::Reach)?;
    s.flush().map_err(|_| Fail::Reach)?;
    let mut r = BufReader::new(s);

    let line = |r: &mut BufReader<_>| -> Result<String, Fail> {
        let mut l = Vec::new();
        let n = r.by_ref().take(8 << 10).read_until(b'\n', &mut l).map_err(|_| Fail::Reach)?;
        if n == 0 || !l.ends_with(b"\n") {
            return Err(Fail::Odd);
        }
        String::from_utf8(l).map(|t| t.trim_end().to_string()).map_err(|_| Fail::Odd)
    };
    let first = line(&mut r)?;
    let status: u16 = first.split(' ').nth(1).and_then(|c| c.parse().ok()).filter(|_| first.starts_with("HTTP/1.")).ok_or(Fail::Odd)?;
    let (mut length, mut chunked, mut location) = (None::<u64>, false, None);
    for _ in 0..100 {
        let h = line(&mut r)?;
        if h.is_empty() {
            break;
        }
        let Some((k, v)) = h.split_once(':') else { return Err(Fail::Odd) };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = Some(v.parse().map_err(|_| Fail::Odd)?),
            "transfer-encoding" => chunked = v.eq_ignore_ascii_case("chunked"),
            "location" => location = Some(v.to_string()),
            _ => {}
        }
    }
    if (300..400).contains(&status) || status >= 400 {
        return Ok(Answer { status, location, body: Vec::new() });
    }
    if length.is_some_and(|l| l > most) {
        return Err(Fail::Odd);
    }
    let total = length.unwrap_or(0);
    let mut body = Vec::with_capacity(length.unwrap_or(0).min(most) as usize);
    let mut buf = vec![0u8; 64 << 10];
    let mut take = |r: &mut dyn Read, want: Option<u64>, body: &mut Vec<u8>| -> Result<(), Fail> {
        let mut left = want;
        loop {
            let room = left.map_or(buf.len() as u64, |l| l.min(buf.len() as u64)) as usize;
            if room == 0 {
                return Ok(());
            }
            let n = match r.read(&mut buf[..room]) {
                Ok(n) => n,
                // Without a proper goodbye: fine only if nothing more was expected.
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && want.is_none() => 0,
                Err(_) => return Err(Fail::Reach),
            };
            if n == 0 {
                return if want.is_none() { Ok(()) } else { Err(Fail::Reach) };
            }
            body.extend_from_slice(&buf[..n]);
            if body.len() as u64 > most {
                return Err(Fail::Odd);
            }
            left = left.map(|l| l - n as u64);
            progress(body.len() as u64, total);
        }
    };
    if chunked {
        loop {
            let size = line(&mut r)?;
            let size = u64::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).map_err(|_| Fail::Odd)?;
            if size == 0 {
                break;
            }
            if size > most || body.len() as u64 + size > most {
                return Err(Fail::Odd);
            }
            take(&mut r, Some(size), &mut body)?;
            if !line(&mut r)?.is_empty() {
                return Err(Fail::Odd);
            }
        }
    } else {
        take(&mut r, length, &mut body)?;
    }
    Ok(Answer { status, location: None, body })
}

/// A GET that follows up to five redirects, each one checked by `allow` again.
pub fn get(w: &Way, url: &str, accept: &str, most: u64, allow: &dyn Fn(&Url) -> bool, progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<u8>, Fail> {
    let mut at = Url::parse(url).map_err(|_| Fail::Odd)?;
    for _ in 0..6 {
        if !plain_https(&at) || !allow(&at) {
            return Err(Fail::Odd);
        }
        let a = get_once(w, &at, accept, most, progress)?;
        match a.status {
            200 => return Ok(a.body),
            301 | 302 | 303 | 307 | 308 => at = at.join(a.location.as_deref().ok_or(Fail::Odd)?).map_err(|_| Fail::Odd)?,
            s => return Err(Fail::Status(s)),
        }
    }
    Err(Fail::Odd)
}
