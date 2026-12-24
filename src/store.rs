//! What we remember about each torrent (beside libtorrent's own progress),
//! and everything that touches downloaded files from outside the box. Names
//! come from strangers, so a path is only used after it was checked here.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Shell::SHFILEOPSTRUCTW;

use crate::view::FileRow;
use crate::wide;

/// Kept in "<torrent>.conf" next to the .torrent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs {
    /// Unix seconds.
    pub added: u64,
    pub finished: u64,
    /// When somebody made the torrent. Only known for ones that moved in.
    pub created: u64,
    pub folder: PathBuf,
    pub paused: bool,
    pub forced: bool,
    pub in_order: bool,
    /// Stopped sharing once by itself; if it's started again, it may go on.
    pub enough: bool,
    /// One digit per file, 0 = don't download. Empty = everything.
    pub prio: Vec<u8>,
    pub labels: Vec<String>,
    /// Down and up, as another app had counted them when it moved in.
    pub had: (u64, u64),
    /// Another name for the list than its own.
    pub name: String,
    /// New: nobody has looked yet whether its names are taken in the folder.
    pub look: bool,
    /// Its files are known, and it waits until the user has seen and chosen them:
    /// 1 = then it starts, 2 = then it stays paused. Until then it's paused and
    /// every file is left out, so nothing is fetched. 3 = found by a feed that
    /// may start by itself: once its files are known it starts, unless one of
    /// them can run something; then it waits like 1.
    pub choose: u8,
    /// Its note can't be read right now, so this isn't what's in it. Never saved over it.
    pub unread: bool,
}

/// Why a note that's there can't be used. One that isn't there is something else.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unread {
    /// Another program holds it, or its disk doesn't answer: a later try can work.
    Busy,
    /// What's in it isn't what we wrote.
    Damaged,
}

/// None = it isn't there.
fn read_note(path: &Path) -> Result<Option<String>, Unread> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(Unread::Damaged),
        Err(_) => Err(Unread::Busy),
    }
}

/// The names its files have on the disk, one a line. None = the torrent's own.
pub fn names(torrent: &Path) -> Result<Option<String>, Unread> {
    match read_note(&torrent.with_extension("names"))? {
        // Never written like this, but a power cut can leave it.
        Some(t) if t.is_empty() || t.contains('\0') => Err(Unread::Damaged),
        t => Ok(t),
    }
}

/// Our notes about a torrent that were damaged, kept beside the new ones.
pub const DAMAGED: [&str; 2] = ["conf-damaged", "names-damaged"];

/// Beside `Prefs::flags` (HR_LOOK in wall.h): it checks what's there and stops.
pub const LOOK: u32 = 8;

impl Prefs {
    pub fn flags(&self) -> u32 {
        (self.paused as u32) | (((self.forced && !self.paused) as u32) << 1) | ((self.in_order as u32) << 2)
    }

    pub fn load(torrent: &Path) -> Option<Prefs> {
        Self::read(torrent).ok().flatten()
    }

    /// None = there's no note about it.
    pub fn read(torrent: &Path) -> Result<Option<Prefs>, Unread> {
        let Some(text) = read_note(&torrent.with_extension("conf"))? else { return Ok(None) };
        if !text.contains("folder=") {
            // After a power cut it can be empty.
            return if text.chars().all(|c| c == '\0' || c.is_whitespace()) { Ok(None) } else { Err(Unread::Damaged) };
        }
        let mut p = Prefs::default();
        for l in text.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            match k {
                "added" => p.added = v.parse().unwrap_or(0),
                "finished" => p.finished = v.parse().unwrap_or(0),
                "created" => p.created = v.parse().unwrap_or(0),
                "folder" => p.folder = v.into(),
                "paused" => p.paused = v == "1",
                "forced" => p.forced = v == "1",
                "in_order" => p.in_order = v == "1",
                "enough" => p.enough = v == "1",
                "look" => p.look = v == "1",
                "choose" => p.choose = v.parse::<u8>().unwrap_or(1).min(3),
                "had" => p.had = v.split_once('\t').map_or((0, 0), |(d, u)| (d.parse().unwrap_or(0), u.parse().unwrap_or(0))),
                "name" => p.name = v.into(),
                "labels" => p.labels = v.split('\t').filter(|l| !l.is_empty()).map(String::from).collect(),
                "prio" => p.prio = v.bytes().filter(|b| (b'0'..=b'7').contains(b)).map(|b| b - b'0').collect(),
                _ => {}
            }
        }
        Ok(Some(p))
    }

    fn text(&self) -> Vec<u8> {
        format!(
            "added={}\nfinished={}\ncreated={}\nhad={}\t{}\nfolder={}\npaused={}\nforced={}\nin_order={}\nenough={}\nlook={}\nchoose={}\nprio={}\nlabels={}\nname={}\n",
            self.added,
            self.finished,
            self.created,
            self.had.0,
            self.had.1,
            self.folder.display(),
            self.paused as u8,
            self.forced as u8,
            self.in_order as u8,
            self.enough as u8,
            self.look as u8,
            self.choose,
            self.prio.iter().map(|p| (b'0' + p.min(&7)) as char).collect::<String>(),
            self.labels.join("\t"),
            self.name
        )
        .into_bytes()
    }

    pub fn save(&self, torrent: &Path) -> bool {
        if self.unread {
            return false;
        }
        write_whole(&torrent.with_extension("conf"), &self.text())
    }

    /// The same, but without waiting for the disk.
    pub fn save_soon(&self, torrent: &Path, writer: &Writer) {
        if self.unread {
            return;
        }
        writer.put(torrent.with_extension("conf"), Some(self.text()));
    }
}

/// A label as it's kept: short, without hidden signs.
pub fn label(l: &str) -> Option<String> {
    let l = crate::proto::clean(l.trim().replace('\t', " "), 40);
    (!l.is_empty()).then_some(l)
}

/// Writes and deletes small files in the background, one after the other. One
/// takes about 10 ms when a virus scanner looks at it, and there can be
/// thousands.
pub struct Writer(Arc<(Mutex<Jobs>, Condvar)>);

#[derive(Default)]
struct Jobs {
    /// What each file should hold, None = be gone. Only the newest counts.
    files: BTreeMap<PathBuf, Option<Vec<u8>>>,
    bytes: usize,
    busy: bool,
    end: bool,
    failed: bool,
}

/// More than this is never kept in memory.
const MOST_WAITING: usize = 256 * 1024 * 1024;

impl Writer {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Writer {
        let w = Writer(Arc::default());
        let all = w.0.clone();
        std::thread::spawn(move || {
            let (m, c) = &*all;
            let lock = || m.lock().unwrap_or_else(|e| e.into_inner());
            let mut j = lock();
            loop {
                // What makes it a torrent goes first: cut off in the middle, it must not come back.
                let first = j.files.iter().find(|(p, w)| w.is_none() && is_torrent(p)).map(|(p, _)| p.clone());
                let next = first.and_then(|p| j.files.remove_entry(&p)).or_else(|| j.files.pop_first());
                let Some((path, what)) = next else {
                    if j.end {
                        return;
                    }
                    j = c.wait(j).unwrap_or_else(|e| e.into_inner());
                    continue;
                };
                j.bytes -= what.as_ref().map_or(0, Vec::len);
                j.busy = true;
                drop(j);
                let ok = Writer::one(&path, what);
                j = lock();
                j.busy = false;
                j.failed |= !ok;
                c.notify_all();
            }
        });
        w
    }

    fn one(path: &Path, what: Option<Vec<u8>>) -> bool {
        match what {
            // A backup or a virus scanner may be reading it.
            None => (0..5).any(|n| {
                std::thread::sleep(Duration::from_millis(if n == 0 { 0 } else { 100 }));
                fs::remove_file(path).is_ok() || !path.exists()
            }),
            // Most of the time nothing is new.
            Some(b) if fs::read(path).is_ok_and(|old| old == b) => true,
            // Only progress: if it gets lost, the files are checked again. The disk needn't hurry.
            Some(b) if path.extension().is_some_and(|x| x == "resume") => replace(path, &b, false),
            Some(b) => write_whole(path, &b),
        }
    }

    pub fn put(&self, path: PathBuf, what: Option<Vec<u8>>) {
        if path.file_name().is_none() {
            return;
        }
        let mut j = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(Some(old)) = j.files.remove(&path) {
            j.bytes -= old.len();
        }
        let n = what.as_ref().map_or(0, Vec::len);
        if j.bytes + n > MOST_WAITING {
            j.failed = true;
            return;
        }
        j.bytes += n;
        j.files.insert(path, what);
        self.0 .1.notify_all();
    }

    /// Waits until everything is on the disk, but not longer than this.
    pub fn wait(&self, most: Duration) -> bool {
        let j = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
        let (j, _) = self.0 .1.wait_timeout_while(j, most, |j| j.busy || !j.files.is_empty()).unwrap_or_else(|e| e.into_inner());
        !j.busy && j.files.is_empty()
    }

    /// Whether something couldn't be written since the last time asked.
    pub fn failed(&self) -> bool {
        std::mem::take(&mut self.0 .0.lock().unwrap_or_else(|e| e.into_inner()).failed)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap_or_else(|e| e.into_inner()).end = true;
        self.0 .1.notify_all();
    }
}

fn is_torrent(p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "torrent" || x == "magnet")
}

/// Writes a file so that it's never half there, also if the power goes out.
pub fn write_whole(path: &Path, bytes: &[u8]) -> bool {
    replace(path, bytes, true)
}

/// `sure`: it's really on the disk before it takes the old one's place.
fn replace(path: &Path, bytes: &[u8], sure: bool) -> bool {
    try_replace(path, bytes, sure).is_ok()
}

pub(crate) fn try_replace(path: &Path, bytes: &[u8], sure: bool) -> std::io::Result<()> {
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    let tmp = parent.join(format!(".honryuu-{}.tmp", crate::rand::name()));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = f.write_all(bytes).and_then(|_| if sure { f.sync_all() } else { Ok(()) });
    drop(f);
    let r = written.and_then(|_| fs::rename(&tmp, path));
    if r.is_err() {
        // Made just now by us alone. Left there, each try would take more of a full disk.
        let _ = fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
#[test]
fn a_failed_save_leaves_nothing_behind() {
    let dir = std::env::temp_dir().join(crate::rand::name());
    // A folder has its name: the last step fails, as on a disk that's full.
    fs::create_dir_all(dir.join("notes")).unwrap();
    assert!(!write_whole(&dir.join("notes"), b"new"));
    fs::create_dir_all(crate::config::Config::path(&dir)).unwrap();
    assert!(crate::config::Config::default().save(&dir).is_err());
    let left: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name()).filter(|n| n.to_string_lossy().ends_with(".tmp")).collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
#[test]
fn save_leaves_a_neighbours_tmp_file_alone() {
    let dir = std::env::temp_dir().join(crate::rand::name());
    fs::create_dir(&dir).unwrap();
    let neighbour = dir.join("notes.tmp");
    fs::write(&neighbour, b"someone else").unwrap();
    assert!(write_whole(&dir.join("notes"), b"new"));
    assert_eq!(fs::read(neighbour).unwrap(), b"someone else");
}

/// Where a file of a torrent lies, if it really lies inside the folder. A link
/// that leads somewhere else doesn't count.
pub fn inside(folder: &Path, rel: &str) -> Option<PathBuf> {
    if rel.is_empty() || rel.contains(':') || !Path::new(rel).components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    let root = fs::canonicalize(folder).ok()?;
    let real = fs::canonicalize(root.join(rel)).ok()?;
    (real != root && real.starts_with(&root)).then(|| folder.join(rel))
}

/// What to move to the Recycle Bin for a torrent: its whole folder if nothing
/// else is in it, otherwise only its own files.
pub fn to_remove(folder: &Path, files: &[FileRow]) -> Vec<PathBuf> {
    let known: HashSet<String> = files.iter().map(|f| folder.join(&f.path).to_string_lossy().to_lowercase()).collect();
    let mut tops: Vec<&str> = files.iter().filter_map(|f| f.path.split_once('\\').map(|x| x.0)).collect();
    tops.sort();
    tops.dedup();
    // A torrent has one folder. Several mean someone plays games: files only.
    if let [top] = tops.as_slice() {
        if let Some(top) = inside(folder, top) {
            if files.iter().all(|f| f.path.contains('\\')) && only_ours(&top, &known, 0) {
                return vec![top];
            }
        }
    }
    files.iter().filter(|f| f.done > 0 || f.prio > 0).filter_map(|f| inside(folder, &f.path)).filter(|p| p.is_file()).collect()
}

pub fn only_ours(dir: &Path, known: &HashSet<String>, depth: u32) -> bool {
    let Ok(mut rd) = fs::read_dir(dir) else { return false };
    depth < 64
        && rd.all(|e| {
            let Ok(e) = e else { return false };
            match e.file_type() {
                Ok(t) if t.is_dir() => only_ours(&e.path(), known, depth + 1),
                Ok(t) if t.is_file() => known.contains(&e.path().to_string_lossy().to_lowercase()),
                _ => false, // a link
            }
        })
}

/// Moves files or folders to the Recycle Bin. If one doesn't fit, Windows asks
/// before deleting it for good, and None means that the user said no.
pub fn recycle(paths: &[PathBuf]) -> Option<bool> {
    type F = unsafe extern "system" fn(*mut SHFILEOPSTRUCTW) -> i32;
    let mut all = true;
    unsafe {
        // Loaded late: the boxed worker is the same program and must stay free
        // of the window system.
        let lib = LoadLibraryW(wide("shell32.dll").as_ptr());
        if lib.is_null() {
            return Some(false);
        }
        let Some(f) = GetProcAddress(lib, c"SHFileOperationW".as_ptr() as _) else { return Some(false) };
        let f: F = std::mem::transmute(f);
        for p in paths {
            let mut from = wide(&p.to_string_lossy());
            from.push(0);
            let mut op: SHFILEOPSTRUCTW = std::mem::zeroed();
            op.wFunc = 3; // delete
            op.pFrom = from.as_ptr();
            // undo possible, no questions, silent, no error windows, but warn before a real deletion
            op.fFlags = 0x40 | 0x10 | 0x4 | 0x400 | 0x4000;
            let r = f(&mut op);
            if op.fAnyOperationsAborted != 0 && p.exists() {
                return None;
            }
            all &= r == 0 && !p.exists();
        }
    }
    Some(all)
}

/// The same folder, written the usual way (no doubled or trailing slashes).
pub fn tidy(folder: &Path) -> PathBuf {
    folder.components().collect()
}

/// A path to another computer, or a drive letter that stands for a folder on another computer. Windows knows
/// this without asking the network.
pub fn on_the_network(folder: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const REMOTE: u32 = 4;
    folder.starts_with("\\\\") || folder.get(..2).is_some_and(|d| d.ends_with(':') && unsafe { GetDriveTypeW(wide(&format!("{d}\\")).as_ptr()) } == REMOTE)
}

/// Why the box may not get into a whole folder.
#[derive(Debug, PartialEq)]
pub enum NotOk {
    Network,
    System,
    Drive,
    /// "Downloads" and the like: other things are in it too.
    Shared,
}

/// Documents, Downloads and so on, in small letters.
fn known_folders() -> &'static [String] {
    use windows_sys::Win32::UI::Shell::*;
    static ALL: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    type F = unsafe extern "system" fn(*const windows_sys::core::GUID, u32, *mut std::ffi::c_void, *mut *mut u16) -> i32;
    ALL.get_or_init(|| {
        // Loaded late, see recycle().
        let f = unsafe { GetProcAddress(LoadLibraryW(wide("shell32.dll").as_ptr()), c"SHGetKnownFolderPath".as_ptr() as _) };
        let Some(f) = f else { return Vec::new() };
        let f: F = unsafe { std::mem::transmute(f) };
        let ids = [
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Videos, FOLDERID_Music, FOLDERID_SkyDrive,
            FOLDERID_Profile, FOLDERID_Public, FOLDERID_PublicDesktop, FOLDERID_PublicDocuments, FOLDERID_PublicDownloads, FOLDERID_PublicPictures,
            FOLDERID_PublicVideos, FOLDERID_PublicMusic, FOLDERID_SavedGames, FOLDERID_Favorites, FOLDERID_Contacts,
        ];
        ids.iter()
            .filter_map(|id| unsafe {
                let mut p = std::ptr::null_mut();
                // Only looks it up, makes nothing.
                let ok = f(id, KF_FLAG_DONT_VERIFY as u32, std::ptr::null_mut(), &mut p) >= 0 && !p.is_null();
                // The few letters stay in memory: this only happens once.
                let path = ok.then(|| {
                    let n = (0..32_768).take_while(|i| *p.add(*i) != 0).count();
                    String::from_utf16_lossy(std::slice::from_raw_parts(p, n)).trim_end_matches('\\').to_lowercase()
                });
                path.filter(|p| p.len() > 3)
            })
            .collect()
    })
}

/// The box gets the right to write into the download folder, so it must not be
/// a place where other things live.
pub fn folder_check(folder: &Path) -> Result<(), NotOk> {
    let low = |p: &str| p.trim_end_matches('\\').to_lowercase();
    let me = low(&folder.to_string_lossy());
    if on_the_network(&me) {
        return Err(NotOk::Network);
    }
    if !folder.is_absolute() || folder.components().count() < 3 || folder.components().any(|c| c == Component::ParentDir) {
        return Err(NotOk::Drive);
    }
    let env = |n: &str| std::env::var(n).map(|v| low(&v)).unwrap_or_default();
    for n in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "APPDATA", "LOCALAPPDATA"] {
        let base = env(n);
        if !base.is_empty() && (me == base || me.starts_with(&format!("{base}\\")) || base.starts_with(&format!("{me}\\"))) {
            return Err(NotOk::System);
        }
    }
    // Where they really are: "Documents" can also be on another drive.
    if known_folders().iter().any(|k| *k == me || k.starts_with(&format!("{me}\\"))) {
        return Err(NotOk::Shared);
    }
    // Tests can't use the real "Downloads", so they have a made-up one too.
    let made_up = if cfg!(feature = "testing") { env("HONRYUU_PROFILE") } else { String::new() };
    for home in [env("USERPROFILE"), made_up].into_iter().filter(|h| !h.is_empty()) {
        let shared = ["desktop", "documents", "downloads", "pictures", "videos", "music", "onedrive"];
        // Also when they moved into OneDrive: OneDrive\Documents and so on.
        let own = me
            .strip_prefix(&format!("{home}\\"))
            .is_some_and(|rest| shared.contains(&rest) || rest.strip_prefix("onedrive\\").is_some_and(|r| shared.contains(&r)));
        if own || me == home || home.starts_with(&format!("{me}\\")) {
            return Err(NotOk::Shared);
        }
    }
    Ok(())
}

pub fn folder_ok(folder: &Path) -> Result<(), String> {
    folder_check(folder).map_err(|e| {
        match e {
            NotOk::Network => "Folders on the network aren't possible: the download part can't reach your home network.",
            NotOk::Drive => "Choose a folder, not a whole drive.",
            NotOk::System => "That folder belongs to Windows or your programs. Choose another one.",
            NotOk::Shared => "Choose or make a folder of its own in there, for example \"Honryuu\". The download part may write into it, so nothing else should be in it.",
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(path: &str) -> FileRow {
        FileRow { index: 0, size: 1, done: 1, prio: 4, path: path.into(), danger: None }
    }

    #[test]
    fn prefs_come_back() {
        let dir = std::env::temp_dir().join(format!("honryuu-prefs-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let t = dir.join("x.torrent");
        let p = Prefs { unread: false, added: 5, finished: 9, created: 3, had: (4, 1 << 50), folder: "C:\\水\\a b".into(), paused: true, forced: true, in_order: true, enough: true, look: true, choose: 2, prio: vec![4, 0, 7], labels: vec!["a b".into(), "水".into()], name: "a=b 水".into() };
        assert!(p.save(&t));
        assert_eq!(Prefs::load(&t).unwrap(), p);
        assert_eq!(p.flags(), 5);
        assert!(Prefs::load(&dir.join("none.torrent")).is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_empty_note_is_none() {
        let t = std::env::temp_dir().join(format!("honryuu-empty-{}.torrent", std::process::id()));
        for text in [&b""[..], &[0; 300]] {
            fs::write(t.with_extension("conf"), text).unwrap();
            assert!(Prefs::load(&t).is_none());
        }
        fs::remove_file(t.with_extension("conf")).unwrap();
    }

    #[test]
    fn the_newest_wins() {
        let dir = std::env::temp_dir().join(format!("honryuu-writer-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let w = Writer::new();
        for n in 0..50u8 {
            for f in ["a", "b", "c"] {
                w.put(dir.join(f), Some(vec![n; 100]));
            }
        }
        w.put(dir.join("c"), None);
        assert!(w.wait(Duration::from_secs(20)) && !w.failed());
        assert_eq!(fs::read(dir.join("a")).unwrap(), [49; 100]);
        assert!(!dir.join("c").exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        w.put(dir.join("nowhere").join("x"), Some(vec![1]));
        assert!(w.wait(Duration::from_secs(20)) && w.failed() && !w.failed());
        w.put(dir.join("huge"), Some(vec![0; MOST_WAITING + 1]));
        assert!(w.failed());
        fs::remove_dir_all(dir).unwrap();
    }

    /// A lying worker must not be able to point at files outside the folder.
    #[test]
    fn removing_stays_inside() {
        let dir = std::env::temp_dir().join(format!("honryuu-inside-{}", std::process::id()));
        let d = dir.join("downloads");
        for f in ["secret.txt", "downloads\\t\\a.txt", "downloads\\t\\sub\\b.txt", "downloads\\other.txt", "downloads\\single.bin"] {
            let p = dir.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        let outside = dir.join("secret.txt").to_string_lossy().into_owned();
        for bad in ["..\\secret.txt", "t\\..\\..\\secret.txt", outside.as_str(), "", ".", "\\x", "C:secret.txt", "t\\a.txt:stream", "\\\\?\\C:\\x", "nothing.txt"] {
            assert!(inside(&d, bad).is_none(), "{bad}");
        }
        assert_eq!(to_remove(&d, &[row("..\\secret.txt")]), Vec::<PathBuf>::new());
        assert_eq!(to_remove(&d, &[row("..\\downloads\\other.txt")]), Vec::<PathBuf>::new());
        assert_eq!(to_remove(&d, &[row("single.bin")]), vec![d.join("single.bin")]);
        // Everything in its folder is known: the folder goes as a whole.
        assert_eq!(to_remove(&d, &[row("t\\a.txt"), row("t\\sub\\b.txt")]), vec![d.join("t")]);
        // Something else is in there: only its own files go.
        assert_eq!(to_remove(&d, &[row("t\\a.txt")]), vec![d.join("t\\a.txt")]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_folder_of_its_own() {
        let home = std::env::var("USERPROFILE").unwrap();
        for bad in [
            "C:\\", "C:", "x", "C:\\Windows\\x", "C:\\Program Files\\y", "\\\\server\\share\\x", "C:\\Users", "D:\\a\\..\\..\\Windows", &home,
            &format!("{home}\\Documents"), &format!("{home}\\Desktop\\"), &format!("{home}\\OneDrive\\Pictures"), &format!("{home}\\AppData\\Local\\z"), &format!("{home}\\AppData"),
        ] {
            assert!(folder_ok(Path::new(bad)).is_err(), "{bad}");
        }
        assert_eq!(tidy(Path::new("C:\\\\a\\\\b/c\\")), Path::new("C:\\a\\b\\c"));
        assert_eq!(tidy(Path::new("C:\\\\a\\\\b/c\\")).to_string_lossy(), "C:\\a\\b\\c");
        assert!(known_folders().len() > 5);
        for known in known_folders() {
            assert!(folder_ok(Path::new(known)).is_err(), "{known}");
        }
        for fine in [&format!("{home}\\Downloads\\Honryuu"), "D:\\Torrents", "D:\\a\\b"] {
            assert!(folder_ok(Path::new(fine)).is_ok(), "{fine}");
        }
    }
}
