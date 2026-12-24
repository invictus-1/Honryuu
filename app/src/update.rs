//! "Check for updates": only on a click, only this repository's releases, and only through the VPN
//! unless "Only download through a VPN" is off.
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
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use honryuu::problem_list::Problem;
use honryuu::problems::{note, Detail};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State, Url};

use crate::web::{get, plain_https, the_way, Fail};
use crate::App;

pub const REPO: &str = "invictus-1/Honryuu";
const VERSION: &str = env!("CARGO_PKG_VERSION");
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

// ---------- only GitHub ----------

const NO_VPN: &str = "Honryuu only checks for updates through your VPN, and it isn't connected right now. Connect it, then try again.";

/// Only GitHub, over https on its own port.
fn allowed(u: &Url) -> bool {
    let host = u.host_str().unwrap_or("");
    plain_https(u) && (host == "api.github.com" || host == "github.com" || (host.ends_with(".githubusercontent.com") && host.len() > ".githubusercontent.com".len()))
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

fn say(f: Fail, what: &str) -> String {
    match f {
        Fail::Reach => {
            note(Problem::UpdateReach, Detail::None);
            "GitHub couldn't be reached. Try again in a little while.".into()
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
    let w = the_way(&app, NO_VPN)?;
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let body = match get(&w, &url, "application/vnd.github+json", MOST_ANSWER, &allowed, &mut |_, _| ()) {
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

/// Setups that earlier updates left behind. Only what `save_new` makes, and nothing behind a link.
/// The one that's still running stays: the next start takes it.
pub fn clear_old(home: &Path, age: Duration) {
    use std::os::windows::fs::MetadataExt;
    let plain = |p: &Path| fs::symlink_metadata(p).ok().filter(|m| m.file_attributes() & 0x400 == 0);
    let dir = folder(home);
    if plain(&dir).is_none_or(|m| !m.is_dir()) {
        return;
    }
    for d in fs::read_dir(&dir).into_iter().flatten().flatten().map(|d| d.path()) {
        let ours = d.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.len() == 16 && n.bytes().all(|b| b.is_ascii_hexdigit()));
        let old = plain(&d).is_some_and(|m| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|a| a >= age)));
        if !ours || !old {
            continue;
        }
        for f in fs::read_dir(&d).into_iter().flatten().flatten().map(|f| f.path()) {
            let setup = f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("Honryuu-Setup-") && n.ends_with(".exe"));
            if setup && plain(&f).is_some_and(|m| m.is_file()) {
                let _ = fs::remove_file(&f);
            }
        }
        let _ = fs::remove_dir(&d); // only works on an empty one
    }
}

/// Fetches the setup the last check found, checks it, and starts it. The setup closes Honryuu,
/// updates it and opens it again.
#[tauri::command(async)]
pub fn update_install(app: AppHandle, state: State<App>) -> Result<(), String> {
    let found = FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or("Check for updates first.")?;
    let w = the_way(&state, NO_VPN)?;
    let sig = get(&w, &found.sig, "application/octet-stream", MOST_SIG, &allowed, &mut |_, _| ()).map_err(|f| say(f, "the signature"))?;
    let sig = String::from_utf8(sig).map_err(|_| say(Fail::Odd, "the signature"))?;
    let mut last = Instant::now();
    let data = get(&w, &found.setup, "application/octet-stream", MOST_SETUP, &allowed, &mut |done, total| {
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
    let (path, guards) = save_new(&dir, &found.version, &data).map_err(saved)?;
    drop(data);
    start(&path, &sig, &found.version, guards)
}

fn hold(path: &Path, directory: bool) -> std::io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    let mut options = File::options();
    // OPEN_REPARSE_POINT and BACKUP_SEMANTICS. Hold directory names against renames.
    options.custom_flags(0x00200000 | 0x02000000);
    if directory { options.access_mode(0x80).share_mode(3); } else { options.read(true).share_mode(1); }
    let file = options.open(path)?;
    let m = file.metadata()?;
    if m.file_attributes() & 0x400 != 0 || m.is_dir() != directory {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

fn save_new(dir: &Path, version: &str, data: &[u8]) -> std::io::Result<(PathBuf, Vec<File>)> {
    use std::io::{ErrorKind, Write};
    let home = dir.parent().ok_or(ErrorKind::InvalidInput)?;
    if !home.is_absolute() || home.components().any(|c| c == std::path::Component::ParentDir)
        || honryuu::store::on_the_network(&home.to_string_lossy()) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut guards = Vec::new();
    for p in home.ancestors().collect::<Vec<_>>().into_iter().rev() {
        guards.push(hold(p, true)?);
    }
    if let Err(e) = fs::create_dir(dir) {
        if e.kind() != ErrorKind::AlreadyExists { return Err(e); }
    }
    guards.push(hold(dir, true)?);
    let fresh = dir.join(honryuu::rand::name());
    fs::create_dir(&fresh)?;
    guards.push(hold(&fresh, true)?);
    let path = fresh.join(setup_name(version));
    let mut out = File::options().write(true).create_new(true).share_mode(0).open(&path)?;
    out.write_all(data)?;
    out.sync_all()?;
    Ok((path, guards))
}

/// Recheck the bytes the setup will start with, holding all the parents too.
fn start(path: &Path, sig: &str, version: &str, guards: Vec<File>) -> Result<(), String> {
    let held = hold(path, false).map_err(|e| {
        note(Problem::UpdateStart, &e);
        "The update was changed or removed by another program, so it wasn't used.".to_string()
    })?;
    let mut again = Vec::new();
    (&held).take(MOST_SETUP + 1).read_to_end(&mut again).map_err(|e| {
        note(Problem::UpdateStart, &e);
        "The update couldn't be read back.".to_string()
    })?;
    if again.len() as u64 > MOST_SETUP || crate::gate::shut() {
        return Err("The update couldn't start. Unlock Honryuu and check again.".into());
    }
    verify(&again, sig, version).inspect_err(|_| note(Problem::UpdateRefused, Detail::None))?;
    std::process::Command::new(path).arg("--silent").creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW).spawn().map_err(|e| {
        note(Problem::UpdateStart, &e);
        "The update couldn't be started.".to_string()
    })?;
    // Held a little longer, until the setup holds itself (the first thing it does).
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(15));
        drop((held, guards));
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &[u8] = include_bytes!("../tests-data/signature-test.txt");
    const SIG: &str = include_str!("../tests-data/signature-test.txt.sig");

    #[test]
    fn earlier_setups_are_cleared_away() {
        let home = std::env::temp_dir().join(format!("honryuu-update-{}", honryuu::rand::name()));
        fs::create_dir_all(&home).unwrap();
        let (one, guards) = save_new(&folder(&home), "9.0.0", b"old").unwrap();
        drop(guards);
        let kept = folder(&home).join("mine");
        fs::create_dir(&kept).unwrap();
        fs::write(kept.join("Honryuu-Setup-1.exe"), "x").unwrap();
        let (two, guards) = save_new(&folder(&home), "9.0.1", b"with something else").unwrap();
        drop(guards);
        let note = two.with_file_name("note.txt");
        fs::write(&note, "x").unwrap();
        clear_old(&home, Duration::from_secs(3600));
        assert!(one.is_file() && two.is_file(), "one that's just been fetched stays");
        clear_old(&home, Duration::ZERO);
        assert!(!one.parent().unwrap().exists() && !two.exists());
        assert!(note.is_file() && kept.join("Honryuu-Setup-1.exe").is_file(), "only what an update made");
        fs::remove_dir_all(&home).unwrap();
    }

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
    fn an_update_never_reuses_the_previous_setup() {
        let home = std::env::temp_dir().join(honryuu::rand::name());
        fs::create_dir(&home).unwrap();
        let dir = folder(&home);
        let (one, _first) = save_new(&dir, "2.0.0", b"first").unwrap();
        let (two, _second) = save_new(&dir, "2.0.0", b"second").unwrap();
        assert_ne!(one, two);
        assert_eq!(fs::read(one).unwrap(), b"first");
        let _held = hold(&two, false).unwrap();
        assert!(File::options().write(true).open(two).is_err());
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
