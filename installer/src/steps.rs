//! What installing and removing really do. No window in here.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::{fs::OpenOptionsExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use honryuu::{config::Config, moving::no_links, opens, sandbox, store::write_whole, supervisor::{new_place, take_back}};
use windows::{core::HSTRING, Win32::{Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE}, System::Threading::CreateMutexW}};
use winreg::{enums::*, RegKey};

use crate::payload::{patient, Payload};
use crate::place::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Everything the setup ever puts into the program's folder, also in earlier versions.
const FILES: [&str; 2] = [EXE, ENGINE];
const FOLDERS: [&str; 1] = ["licenses"];
/// Everything Honryuu writes into its own folder. A download folder in there isn't among them.
const DATA: [&str; 28] = [
    "engine.conf", "order.txt", "watched.txt", "port.txt", "secret.txt", "records.bin", "records.key", "records.old", "box-folders.txt", "box-granted.txt", "box-again.txt",
    "box-test-write.tmp", "status.txt", "wakes.log", "worker-errors.log", "engine.log", "engine-old.log", "test-endpoint.txt", "stop", "water.txt",
    // Since 1.0: feeds and search sources (their addresses can hold personal keys), what feeds found,
    // the window's password, the firewall lock's note and the block list.
    "feeds.conf", "feeds-found.txt", "feeds-done.txt", "search.conf", "window password", "firewall lock.txt", "block list", "block list.txt",
];
/// "update" holds a downloaded setup.
const DATA_FOLDERS: [&str; 3] = ["torrents", "webview", "update"];
/// So far the installing is when it waits for an open Honryuu. The page knows this number too.
const CLOSING: f32 = 0.75;
/// Saving many torrents can take 25 seconds.
const PATIENCE: Duration = Duration::from_secs(40);

#[derive(Debug, PartialEq)]
pub enum Stop {
    /// Honryuu is open and didn't close.
    Open,
    /// Files of a torrent are only half moved.
    Moving,
    /// The folder is a link, and we're an administrator.
    Link,
    /// What's installed is newer than this setup.
    Newer,
    Other(String),
}

fn other(what: &str) -> impl FnOnce(io::Error) -> Stop + '_ {
    move |e| Stop::Other(format!("{what}. Check that the disk isn't full, restart the PC and try again. ({e})"))
}

/// Windows doesn't let anybody write to a program that's running.
fn in_use(exe: &Path) -> bool {
    matches!(OpenOptions::new().write(true).open(exe), Err(e) if matches!(e.raw_os_error(), Some(5 | 32)))
}

/// For as long as this is kept, nobody can change the file or put another one in its place. Reading and
/// starting it still work.
pub fn hold(file: &Path) -> io::Result<fs::File> {
    const ONLY_READ: u32 = 1;
    OpenOptions::new().read(true).share_mode(ONLY_READ).open(file)
}

pub fn running(p: &Place) -> bool {
    in_use(&p.exe()) || in_use(&p.program.join(ENGINE)) || (p.home.is_dir() && honryuu::is_open(&p.home))
}

fn start(p: &Place, arg: Option<&str>) -> io::Result<()> {
    const DETACHED_PROCESS: u32 = 8;
    let mut c = Command::new(p.exe());
    if !p.real {
        c.arg("--home").arg(&p.home);
    }
    c.args(arg).current_dir(&p.program).creation_flags(DETACHED_PROCESS).spawn().map(drop)
}

/// `quiet`: without its window.
pub fn launch(p: &Place, quiet: bool) -> Result<(), Stop> {
    start(p, quiet.then_some(opens::QUIET)).map_err(other("Honryuu didn't start"))
}

/// Nobody has used Honryuu in this Windows account yet.
pub fn fresh(p: &Place) -> bool {
    !p.home.join("webview").exists()
}

/// The water chosen in the setup, for a Honryuu that has never been open before.
pub fn first_water(p: &Place, id: &str) {
    if fresh(p) && id.len() < 20 && id.bytes().all(|b| b.is_ascii_lowercase()) && fs::create_dir_all(&p.home).is_ok() {
        let _ = fs::write(p.home.join("water.txt"), id);
    }
}

/// The name a running Honryuu holds. While we have it, a Honryuu that's started ends by itself.
#[derive(Debug)]
pub struct Held(HANDLE);

impl Held {
    /// None if somebody else has it.
    pub fn get(name: &str) -> Option<Held> {
        unsafe {
            let h = CreateMutexW(None, false, &HSTRING::from(name)).ok()?;
            let theirs = GetLastError() == ERROR_ALREADY_EXISTS;
            let h = Held(h);
            (!theirs).then_some(h)
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        unsafe { drop(CloseHandle(self.0)) };
    }
}

/// Asks an open Honryuu to save and close, waits for it, and keeps it closed until we're done.
fn close(p: &Place) -> Result<Held, Stop> {
    if running(p) {
        // A copy from another folder, and none of ours that could ask it to close.
        if !p.exe().is_file() {
            return Err(Stop::Open);
        }
        let _ = start(p, Some(opens::QUIT));
        let end = Instant::now() + if cfg!(test) { Duration::from_secs(1) } else { PATIENCE };
        while running(p) {
            if Instant::now() > end {
                return Err(Stop::Open);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    Held::get(&honryuu::lock_name(&p.home)).ok_or(Stop::Open)
}

/// With an administrator's rights, a link that anybody could have put there would lead them elsewhere.
fn no_detour(p: &Place, admin: bool) -> Result<(), Stop> {
    let real = |f: &Path| no_links(f, &mut Default::default());
    if admin && !(real(&p.program) && real(&p.home) && real(&p.window)) { Err(Stop::Link) } else { Ok(()) }
}

pub fn installed(p: &Place) -> Option<String> {
    p.exe().is_file().then(|| RegKey::predef(HKEY_CURRENT_USER).open_subkey(&p.uninstall_key).and_then(|k| k.get_value("DisplayVersion")).unwrap_or_default())
}

fn numbers(v: &str) -> Vec<u32> {
    v.split(['.', '-']).map_while(|n| n.parse().ok()).collect()
}

/// An older Honryuu might not understand a newer one's list.
pub fn newer(p: &Place) -> bool {
    installed(p).is_some_and(|v| numbers(&v) > numbers(VERSION))
}

/// `desktop`: None leaves it as it is. False if a shortcut couldn't be made.
pub fn install(p: &Place, setup: &Path, desktop: Option<bool>, admin: bool, at: &dyn Fn(f32)) -> Result<bool, Stop> {
    no_detour(p, admin)?;
    if newer(p) {
        return Err(Stop::Newer);
    }
    if running(p) && !p.exe().is_file() {
        return Err(Stop::Open);
    }
    let payload = Payload::open(setup).map_err(|e| Stop::Other(e.to_string()))?;
    let first = !p.exe().is_file();
    fs::create_dir_all(&p.program).map_err(other("The folder for Honryuu couldn't be made"))?;
    let (own, total, whole) = (payload.start, payload.total(), payload.signed);
    let written = other("Honryuu's files couldn't be written");
    // Honryuu may stay open until everything new lies ready.
    let mut ready = payload.beside(&p.program, &|x| at(x * 0.7)).map_err(|e| if e.kind() == ErrorKind::InvalidData { Stop::Other(e.to_string()) } else { written(e) })?;
    // The uninstaller is this program without the files. A signed one stays whole, or its signature would be broken.
    ready.add(setup, whole.unwrap_or(own), p.program.join(UNINSTALLER)).map_err(other("The uninstaller couldn't be written"))?;
    at(CLOSING);
    let _held = close(p)?;
    at(CLOSING + 0.05);
    ready.swap().map_err(other("Honryuu's files couldn't be replaced"))?;
    if first {
        new_place(&p.home, &p.program);
    }
    at(0.9);
    register(p, (total + own) / 1024).map_err(other("Windows' list of apps couldn't be changed"))?;
    at(0.95);
    // Windows can forbid a program to write there. Honryuu is installed all the same.
    let mut linked = link(p, &p.start_menu).is_ok();
    if let (Some(d), Some(on)) = (&p.desktop, desktop) {
        if on {
            linked &= link(p, d).is_ok();
        } else {
            unlink(p, d);
        }
    }
    at(1.0);
    Ok(linked)
}

fn link(p: &Place, at: &Path) -> io::Result<()> {
    if let Some(d) = at.parent() {
        fs::create_dir_all(d)?;
    }
    let wrong = |e| io::Error::other(format!("{e:?}"));
    let mut l = mslnk::ShellLink::new(p.exe()).map_err(wrong)?;
    l.set_working_dir(Some(p.program.display().to_string()));
    l.set_name(Some("Torrents, only ever through your VPN".into()));
    l.create_lnk(at).map_err(wrong)
}

/// Only a shortcut to this Honryuu goes. Somebody may have made one with the same name for another copy.
fn unlink(p: &Place, at: &Path) {
    // Ours says where it works in: the program's folder.
    let folder: Vec<u8> = p.program.display().to_string().encode_utf16().flat_map(u16::to_le_bytes).collect();
    if fs::metadata(at).is_ok_and(|m| m.len() < 1 << 20) && fs::read(at).is_ok_and(|d| d.windows(folder.len()).any(|w| w.eq_ignore_ascii_case(&folder))) {
        let _ = fs::remove_file(at);
    }
}

fn register(p: &Place, size_kb: u64) -> io::Result<()> {
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&p.uninstall_key)?;
    let remove = format!("\"{}\" --uninstall", p.program.join(UNINSTALLER).display());
    for (name, value) in [
        ("DisplayName", APP),
        ("DisplayVersion", VERSION),
        ("Publisher", "invictus-1"),
        ("DisplayIcon", &p.exe().display().to_string()),
        ("InstallLocation", &p.program.display().to_string()),
        ("UninstallString", &remove),
        ("QuietUninstallString", &format!("{remove} --silent")),
    ] {
        k.set_value(name, &value)?;
    }
    k.set_value("EstimatedSize", &(size_kb as u32))?;
    k.set_value("NoModify", &1u32)?;
    k.set_value("NoRepair", &1u32)
}

fn half_moved(p: &Place) -> bool {
    fs::read_dir(p.home.join("torrents")).is_ok_and(|d| d.flatten().any(|f| f.path().extension().is_some_and(|x| x == "moving")))
}

/// What removing couldn't do.
#[derive(Debug, Default, PartialEq)]
pub struct Left {
    /// Download places that couldn't be reached, for example on a drive that isn't connected. There the
    /// box keeps a right that nobody can use, unless Honryuu is installed again.
    pub places: usize,
    /// Something in Honryuu's own folder that should have gone.
    pub files: bool,
}

/// Takes everything back that the setup and Honryuu have done to this PC. Never a downloaded file.
/// `everything`: the list, statistics and settings too.
pub fn uninstall(p: &Place, everything: bool, admin: bool, at: &dyn Fn(f32)) -> Result<Left, Stop> {
    no_detour(p, admin)?;
    let _held = close(p)?;
    if everything && half_moved(p) {
        return Err(Stop::Moving);
    }
    at(0.1);
    // Rights first. Should anything stop us after this, the next start of Honryuu gives them again.
    let missed = if p.home.is_dir() {
        let downloads = Config::load(&p.home).ok().map(|c| c.download_dir);
        take_back(&p.home, downloads.as_deref(), everything, &|x| at(0.1 + x * 0.4)).map_err(Stop::Other)?
    } else {
        Vec::new()
    };
    at(0.5);
    let _ = p.opens().remove();
    let _ = p.startup().forget();
    unlink(p, &p.start_menu);
    if let Some(d) = &p.desktop {
        unlink(p, d);
    }
    at(0.6);
    for f in FILES {
        gone(&p.program.join(f)).map_err(other("Honryuu's files couldn't be removed"))?;
    }
    // From an update that was cut off.
    for f in [EXE, ENGINE, UNINSTALLER] {
        let _ = (fs::remove_file(p.program.join(format!("{f}.new"))), fs::remove_file(p.program.join(format!("{f}.old"))));
    }
    for d in FOLDERS {
        let _ = fs::remove_dir_all(p.program.join(d));
    }
    if p.real {
        sandbox::remove_box();
    }
    at(0.75);
    let files = !forget(p, everything);
    if everything && !missed.is_empty() {
        // The only thing that stays: if Honryuu comes back one day, it can still take these back.
        let text: String = missed.iter().map(|m| format!("{}\n", m.display())).collect();
        let _ = fs::create_dir_all(&p.home);
        write_whole(&p.home.join("box-folders.txt"), text.as_bytes());
    }
    at(0.95);
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&p.uninstall_key);
    at(1.0);
    Ok(Left { places: missed.len(), files })
}

fn gone(f: &Path) -> io::Result<()> {
    patient(|| fs::remove_file(f).or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) }))
}

/// The list of problems always goes. The rest only if the user wants that, and then only by its name.
/// False if something is still there afterwards.
fn forget(p: &Place, everything: bool) -> bool {
    // A link in place of one of our folders is nobody's loss, but what's behind it isn't ours.
    let folder = |d: PathBuf| match fs::symlink_metadata(&d) {
        Ok(m) if m.is_dir() && !m.is_symlink() => patient(|| fs::remove_dir_all(&d)).is_ok(),
        _ => true,
    };
    let mut all = folder(p.home.join("Problems"));
    if !everything {
        return all;
    }
    for d in DATA_FOLDERS {
        all &= folder(p.home.join(d));
    }
    // Also what a power cut left half written, and a book that couldn't be read and was put aside.
    let ours = |name: &str| DATA.iter().any(|d| name.strip_prefix(d).is_some_and(|more| matches!(more, "" | ".tmp") || more.strip_prefix(".unreadable-").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())))) || name == "status.tmp";
    for f in fs::read_dir(&p.home).into_iter().flatten().flatten() {
        if f.file_name().to_str().is_some_and(ours) && f.file_type().is_ok_and(|t| !t.is_dir()) {
            all &= gone(&f.path()).is_ok();
        }
    }
    let _ = fs::remove_dir(&p.home);
    all &= gone(&p.window.join(".window-state.json")).is_ok();
    let _ = fs::remove_dir(&p.window);
    all
}

/// At the very end. A running program can't be deleted, but it can be moved out of the way. The next
/// setup clears it up.
pub fn step_aside(p: &Place) {
    let me = p.program.join(UNINSTALLER);
    let name = format!("honryuu-removed-{}.tmp", std::process::id());
    if me.is_file() && fs::remove_file(&me).is_err() && fs::rename(&me, std::env::temp_dir().join(&name)).is_err() {
        // The folder for temporary files can be on another drive.
        let _ = fs::rename(&me, p.program.with_file_name(&name));
    }
    let _ = fs::remove_dir(&p.program);
}

/// What earlier setups and uninstallers couldn't take with them, because they were still running.
/// And if the power failed while one was replacing the program, the old one is put back.
pub fn sweep(p: &Place) {
    for f in [EXE, ENGINE, UNINSTALLER] {
        let (f, old) = (p.program.join(f), p.program.join(format!("{f}.old")));
        if !f.exists() && old.is_file() {
            let _ = fs::rename(old, f);
        }
    }
    let number = |n: &str, before: &str, after: &str| n.strip_prefix(before).and_then(|n| n.strip_suffix(after)).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let beside = p.program.parent().map(Path::to_path_buf);
    for f in [Some(std::env::temp_dir()), beside].into_iter().flatten().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten() {
        let name = f.file_name();
        let (name, kind) = (name.to_string_lossy(), f.file_type());
        if number(&name, "honryuu-removed-", ".tmp") && kind.as_ref().is_ok_and(|k| k.is_file()) {
            let _ = fs::remove_file(f.path());
        } else if number(&name, "honryuu-setup-", "") && kind.is_ok_and(|k| k.is_dir()) {
            let _ = fs::remove_dir_all(f.path());
        }
    }
}
