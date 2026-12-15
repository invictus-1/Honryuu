//! "Check for updates": only on a click, only through the VPN, only this repository's releases.
//!
//! Every connection is bound to the VPN's own address and pinned to its adapter, and names are
//! looked up with the VPN's own name server (`honryuu::dns`), so nothing of this goes past it. No
//! VPN, no check. Only https, only to GitHub, and only so much of it.
//!
//! The setup has to be signed with the suite's key (a minisign signature, `<file>.sig`, the same one
//! the hub and the other apps check). The signature names the file, and that name has to be this
//! release's setup and newer than this Honryuu. It's checked on the bytes in memory, which are then
//! written to Honryuu's own folder; just before it runs the file is opened so that nobody can change
//! it, read through that handle and checked again. The setup itself (`--silent`) asks Honryuu to
//! close, updates it and opens it again.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use honryuu::adapters::{self, Adapter};
use honryuu::problem_list::Problem;
use honryuu::problems::{note, Detail};
use honryuu::view::Leaving;
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State, Url};

use crate::App;

pub const REPO: &str = "invictus-1/Honryuu";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const AGENT: &str = concat!("Honryuu/", env!("CARGO_PKG_VERSION"));
/// The suite's key (made with `tauri signer generate`): it never leaves the maintainer's PC.
const KEY: &str = include_str!("../update-key.pub");
/// Far more than a setup needs.
const MOST_SETUP: u64 = 200 << 20;
const MOST_ANSWER: u64 = 1 << 20;
const MOST_SIG: u64 = 4 << 10;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What the last check found: where to get it is never taken from the page.
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

#[derive(Clone, Debug)]
struct Found {
    version: String,
    setup: String,
    sig: String,
}

/// The VPN, as far as fetching goes: its own address, its adapter, its name server.
struct Way {
    local: Ipv4Addr,
    if_index: u32,
    server: Ipv4Addr,
}

fn way(a: &Adapter) -> Option<Way> {
    let v4 = |l: &[std::net::IpAddr]| l.iter().find_map(|i| if let std::net::IpAddr::V4(x) = i { Some(*x) } else { None });
    Some(Way { local: *a.ipv4.first()?, if_index: a.if_index, server: v4(&a.dns).or_else(|| v4(&a.gateways))? })
}

const NO_VPN: &str = "Honryuu only checks for updates through your VPN, and it isn't connected right now. Connect it, then try again.";

fn the_way(app: &App) -> Result<Way, String> {
    let cfg = app.config().ok_or(NO_VPN)?;
    adapters::find(&cfg.vpn).filter(|a| a.up).as_ref().and_then(way).ok_or_else(|| NO_VPN.into())
}

/// "v1.2.3-beta" → (1, 2, 3). Anything else counts as 0.
fn parse(v: &str) -> (u64, u64, u64) {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let core = v.split(['-', '+']).next().unwrap_or("");
    let mut it = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (it.next().unwrap_or(0), it.next().unwrap_or(0), it.next().unwrap_or(0))
}

fn setup_name(version: &str) -> String {
    format!("Honryuu-Setup-{version}.exe")
}

// ---------- https through the VPN ----------

/// Only GitHub, over https on its own port.
fn allowed(u: &Url) -> bool {
    let host = u.host_str().unwrap_or("");
    u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && host.parse::<std::net::IpAddr>().is_err()
        && !host.starts_with('[')
        && (host == "api.github.com" || host == "github.com" || (host.ends_with(".githubusercontent.com") && host.len() > ".githubusercontent.com".len()))
}

/// Exactly a file of this repository's releases.
fn release_file(url: &str) -> bool {
    let Ok(u) = Url::parse(url) else { return false };
    let segs: Vec<&str> = u.path_segments().map(|s| s.collect()).unwrap_or_default();
    let (owner, repo) = REPO.split_once('/').unwrap_or_default();
    allowed(&u)
        && u.host_str() == Some("github.com")
        && u.query().is_none()
        && segs.len() == 6
        && segs[0].eq_ignore_ascii_case(owner)
        && segs[1].eq_ignore_ascii_case(repo)
        && segs[2] == "releases"
        && segs[3] == "download"
        && segs[4..].iter().all(|s| !s.is_empty() && *s != "." && *s != ".." && !s.contains('%'))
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

enum Fail {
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
    let leaving = Leaving::default();
    let ips = honryuu::dns::resolve(&host, w.server, w.local, w.if_index, &leaving).map_err(|_| Fail::Reach)?;
    let tcp = ips
        .iter()
        .take(3)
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
            if body.len() as u64 + size > most {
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

/// A GET that follows up to five redirects, each one to GitHub over https again.
fn get(w: &Way, url: &str, accept: &str, most: u64, progress: &mut dyn FnMut(u64, u64)) -> Result<Vec<u8>, Fail> {
    let mut at = Url::parse(url).map_err(|_| Fail::Odd)?;
    for _ in 0..6 {
        if !allowed(&at) {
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

fn say(f: Fail, what: &str) -> String {
    match f {
        Fail::Reach => {
            note(Problem::UpdateReach, Detail::None);
            "GitHub couldn't be reached through the VPN. Try again in a little while.".into()
        }
        Fail::Odd => {
            note(Problem::UpdateRefused, Detail::None);
            format!("GitHub sent something unexpected for {what}, so it was left alone. Try again later.")
        }
        Fail::Status(403 | 429) => {
            note(Problem::UpdateReach, Detail::Http(429));
            "GitHub is limiting update checks right now. Try again in a little while.".into()
        }
        Fail::Status(code) => {
            note(Problem::UpdateReach, Detail::Http(code));
            format!("GitHub answered with an error ({code}). Try again later.")
        }
    }
}

// ---------- the signature ----------

/// Checks `data` against a signature from `tauri signer sign` and the suite's key. Gives back the
/// name of the file that was signed.
fn signed_name(data: &[u8], sig: &str) -> Result<String, String> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let text = |s: &str| b64.decode(s.trim()).ok().and_then(|b| String::from_utf8(b).ok());
    let bad = || "This update's signature doesn't match, so it wasn't used.".to_string();
    let key = text(KEY).and_then(|k| minisign_verify::PublicKey::decode(&k).ok()).ok_or_else(bad)?;
    let sig = text(sig).and_then(|s| minisign_verify::Signature::decode(&s).ok()).ok_or_else(bad)?;
    key.verify(data, &sig, false).map_err(|_| bad())?;
    Ok(sig.trusted_comment().split('\t').find_map(|p| p.strip_prefix("file:")).unwrap_or_default().to_string())
}

/// Signed, and exactly the setup of `version`, which is newer than this Honryuu.
fn verify(data: &[u8], sig: &str, version: &str) -> Result<(), String> {
    let name = signed_name(data, sig)?;
    if name != setup_name(version) || parse(version) <= parse(VERSION) || !data.starts_with(b"MZ") {
        return Err("This download isn't a newer Honryuu setup, so it wasn't used.".into());
    }
    Ok(())
}

// ---------- the commands ----------

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

/// Plain text only, and not too much of it.
fn plain(notes: &str) -> String {
    let t: String = notes.chars().filter(|c| !c.is_control() || *c == '\n').filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}')).take(3000).collect();
    t.trim().to_string()
}

#[tauri::command(async)]
pub fn update_check(app: State<App>) -> Result<Value, String> {
    let w = the_way(&app)?;
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = match get(&w, &url, "application/vnd.github+json", MOST_ANSWER, &mut |_, _| ()) {
        Ok(b) => b,
        // No release yet.
        Err(Fail::Status(404)) => return Ok(json!({ "current": VERSION, "newer": false })),
        Err(f) => return Err(say(f, "the check")),
    };
    let rel: Release = serde_json::from_slice(&body).map_err(|_| say(Fail::Odd, "the check"))?;
    let latest = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let well_formed = !latest.is_empty() && latest.len() < 20 && latest.chars().all(|c| c.is_ascii_digit() || c == '.');
    let newer = well_formed && !rel.draft && !rel.prerelease && parse(&latest) > parse(VERSION);
    if newer {
        let want = setup_name(&latest);
        let file = |n: &str| rel.assets.iter().find(|a| a.name == n && release_file(&a.browser_download_url));
        match (file(&want), file(&format!("{want}.sig"))) {
            (Some(s), Some(g)) if s.size <= MOST_SETUP => {
                *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = Some(Found { version: latest.clone(), setup: s.browser_download_url.clone(), sig: g.browser_download_url.clone() });
            }
            _ => return Err(format!("Honryuu {latest} is out, but its signed setup isn't on the release page yet. Try again later.")),
        }
    }
    Ok(json!({ "current": VERSION, "latest": well_formed.then_some(latest), "newer": newer, "notes": plain(rel.body.as_deref().unwrap_or("")) }))
}

fn folder(home: &Path) -> PathBuf {
    home.join("update")
}

/// Fetches the setup the last check found, checks it, and starts it. The setup closes Honryuu,
/// updates it and opens it again.
#[tauri::command(async)]
pub fn update_install(app: AppHandle, state: State<App>) -> Result<(), String> {
    let found = FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or("Check for updates first.")?;
    let w = the_way(&state)?;
    let sig = get(&w, &found.sig, "application/octet-stream", MOST_SIG, &mut |_, _| ()).map_err(|f| say(f, "the signature"))?;
    let sig = String::from_utf8(sig).map_err(|_| say(Fail::Odd, "the signature"))?;
    let mut last = Instant::now();
    let data = get(&w, &found.setup, "application/octet-stream", MOST_SETUP, &mut |done, total| {
        if last.elapsed() > Duration::from_millis(100) {
            let _ = app.emit("update-progress", json!({ "done": done, "total": total }));
            last = Instant::now();
        }
    })
    .map_err(|f| say(f, "the setup"))?;
    verify(&data, &sig, &found.version).inspect_err(|_| note(Problem::UpdateRefused, Detail::None))?;
    let dir = folder(&state.home);
    let saved = |e: std::io::Error| {
        note(Problem::UpdateStart, &e);
        "The update couldn't be saved. Check that the disk isn't full.".to_string()
    };
    fs::create_dir_all(&dir).map_err(saved)?;
    // Older ones that are still there.
    if let Ok(all) = fs::read_dir(&dir) {
        for e in all.flatten() {
            let _ = fs::remove_file(e.path());
        }
    }
    let path = dir.join(setup_name(&found.version));
    fs::write(&path, &data).map_err(saved)?;
    drop(data);
    start(&path, &sig, &found.version)
}

/// Opens it so that nobody may change, move or delete it, checks those bytes again, and starts it
/// while that holds.
fn start(path: &Path, sig: &str, version: &str) -> Result<(), String> {
    const FILE_SHARE_READ: u32 = 1;
    let mut held = File::options().read(true).share_mode(FILE_SHARE_READ).open(path).map_err(|e| {
        note(Problem::UpdateStart, &e);
        "The update was changed or removed by another program, so it wasn't used.".to_string()
    })?;
    let mut again = Vec::new();
    held.read_to_end(&mut again).map_err(|e| {
        note(Problem::UpdateStart, &e);
        "The update couldn't be read back.".to_string()
    })?;
    verify(&again, sig, version).inspect_err(|_| note(Problem::UpdateRefused, Detail::None))?;
    std::process::Command::new(path).arg("--silent").creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW).spawn().map_err(|e| {
        note(Problem::UpdateStart, &e);
        "The update couldn't be started.".to_string()
    })?;
    drop(held);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &[u8] = include_bytes!("../tests-data/signature-test.txt");
    const SIG: &str = include_str!("../tests-data/signature-test.txt.sig");

    #[test]
    fn only_the_suites_signature_counts() {
        assert_eq!(signed_name(DATA, SIG).as_deref(), Ok("fixture.txt"));
        // Signed, but not a setup.
        assert!(verify(DATA, SIG, "999.0.0").is_err());
        let mut changed = DATA.to_vec();
        changed[0] ^= 1;
        assert!(signed_name(&changed, SIG).is_err());
        assert!(signed_name(DATA, "not a signature").is_err());
        assert!(parse("v1.0.1") > parse("1.0.0") && parse("1.0.0") > parse("0.99.99"));
        assert_eq!(parse("1.2.0-beta"), parse("1.2.0"));
    }

    #[test]
    fn only_github_over_https() {
        let ok = |s: &str| allowed(&Url::parse(s).unwrap());
        assert!(ok("https://api.github.com/repos/x/y"));
        assert!(ok("https://release-assets.githubusercontent.com/x"));
        assert!(!ok("http://github.com/x"));
        assert!(!ok("https://github.com:8443/x"));
        assert!(!ok("https://github.com.evil.io/x"));
        assert!(!ok("https://githubusercontent.com/x"));
        assert!(!ok("https://evil.io/.githubusercontent.com"));
        assert!(!ok("https://user@github.com/x"));
        assert!(!ok("https://140.82.112.3/x"));
        assert!(release_file("https://github.com/invictus-1/Honryuu/releases/download/v1.0.1/Honryuu-Setup-1.0.1.exe"));
        assert!(release_file("https://github.com/invictus-1/honryuu/releases/download/v1.0.1/Honryuu-Setup-1.0.1.exe"));
        assert!(!release_file("https://github.com/invictus-1/Honryuu-evil/releases/download/v1/a.exe"));
        assert!(!release_file("https://github.com/invictus-1/Honryuu/releases/download/v1/%2e%2e/a.exe"));
        assert!(!release_file("https://github.com/invictus-1/Honryuu/releases/download/../../../../evil/x/releases/download/v1/a.exe"));
        assert!(!release_file("https://github.com/invictus-1/Honryuu/releases/download/v1/a.exe?x=1"));
        assert!(!release_file("https://objects.githubusercontent.com/invictus-1/Honryuu/releases/download/v1/a.exe"));
    }

    #[test]
    fn release_notes_are_plain_text() {
        assert_eq!(plain("a\u{202e}b\u{0007}c\nd"), "abc\nd");
        assert_eq!(plain(&"x".repeat(5000)).len(), 3000);
    }
}
