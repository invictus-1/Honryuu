//! Moves a torrent's files to another folder or drive, or gives them another
//! name, while the download part has let go of them.
//!
//! Nothing may get lost, also when the power goes out in the middle. So it's
//! written down first ("<torrent>.moving"), and there is one single moment
//! where it counts as done: when that note says so. Before it, everything goes
//! back to the old place, after it, to the new one.
//! - On the same drive each file gets its new place at once.
//! - To another drive they are copied under a name of ours first. The old ones
//!   are only deleted when all the new ones are complete on the disk.
//!
//! The box says which files a torrent has, and it isn't trusted: it can only
//! name ones it may use anyway, or exactly those the .torrent has.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows_sys::Win32::Storage::FileSystem::*;

use crate::moving::{self, name_ok, UNFINISHED};
use crate::problem_list::Problem;
use crate::sandbox::{self, ContainerSid};
use crate::store::{self, write_whole, NotOk, Prefs};
use crate::supervisor::tell;

/// What a copy is called until everything has arrived. Only files with this
/// ending are ever deleted at the new place.
const COPY: &str = ".honryuu-copy";
/// The note beside the .torrent.
pub const NOTE: &str = "moving";

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    Folder(PathBuf),
    /// Another name for the file or the folder. Empty = its own again.
    Name(String),
}

/// What has to be known to plan it.
pub struct Job {
    pub home: PathBuf,
    pub download_dir: PathBuf,
    /// Our copy of the .torrent.
    pub torrent: PathBuf,
    pub id: String,
    pub old: PathBuf,
    pub to: To,
    /// All its files had arrived once.
    pub finished: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub old: PathBuf,
    pub folder: PathBuf,
    copy: bool,
    steps: Vec<(PathBuf, PathBuf)>,
    /// The names on the disk from now on. None = they stay as they are.
    pub names: Option<Vec<String>>,
    /// What the box needs at the new place.
    places: Vec<PathBuf>,
    bytes: u64,
    /// Files that hadn't started yet when it was planned. The box may start one before it's
    /// paused: then it comes along. Never written down: by then they're steps or nothing.
    late: Vec<(PathBuf, PathBuf)>,
}

impl Plan {
    pub fn nothing(&self) -> bool {
        self.steps.is_empty() && self.old == self.folder
    }
}

#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    all: AtomicU64,
    pub stop: AtomicBool,
}

impl Progress {
    pub fn ppm(&self) -> i64 {
        let (d, a) = (self.done.load(Relaxed), self.all.load(Relaxed));
        if a == 0 { 0 } else { (d.min(a) as u128 * 1_000_000 / a as u128) as i64 }
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// `left`: an old copy couldn't be deleted.
    Done { left: bool },
    /// Everything is where it was, and why.
    Back(String),
    /// Neither one nor the other, because its drive is gone. The note stays,
    /// and the next start goes on with it.
    Stuck,
}

const ODD: &str = "Its files are listed in an unusual way.";
const LINK: &str = "One of its files or folders is a link to another place.";
const GONE: &str = "Its files aren't in their folder any more. Is the drive connected?";
const TAKEN: &str = "There's already something with the same name there.";
const MIXED: &str = "It isn't complete yet, and that folder has other things in it. Choose an empty folder, or wait until it has arrived.";
pub const STOPPED: &str = "stopped";

/// A name Windows takes for a file or a folder.
pub fn name_for_disk(name: &str) -> Result<(), &'static str> {
    match name {
        "" => Ok(()),
        n if !name_ok(n) || n.contains('\\') => Err("Windows doesn't take that name for a file. Leave out \\ / : * ? \" < > | and a dot or space at the end."),
        n if n.encode_utf16().count() > 200 => Err("That name is too long for a file."),
        _ => Ok(()),
    }
}

struct File {
    size: u64,
    done: u64,
    wanted: bool,
    path: String,
}

/// The lines "size done prio path". None for a filler file.
fn told(blob: &[u8]) -> Option<Vec<Option<File>>> {
    let text = std::str::from_utf8(blob).ok()?;
    text.split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut f = l.splitn(4, ' ');
            let size: i64 = f.next()?.parse().ok()?;
            let (done, prio): (u64, u8) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            let path = f.next()?.replace('/', "\\");
            Some((size >= 0).then_some(File { size: size as u64, done, wanted: prio > 0, path }))
        })
        .collect()
}

fn low(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// Whether the box may use everything in this folder already.
fn open_to_box(j: &Job, folder: &Path) -> bool {
    crate::watch::open_to_box(&j.home, &j.download_dir, folder)
}

fn own_paths(j: &Job) -> Option<Vec<moving::OwnFile>> {
    moving::files_of(&fs::read(&j.torrent).ok()?)
}

/// The box says the same as the .torrent and our own note of other names.
fn same_as_ours(j: &Job, files: &[Option<File>]) -> bool {
    let Some(own) = own_paths(j) else { return false };
    let mut names: Vec<String> = fs::read_to_string(j.torrent.with_extension("names")).unwrap_or_default().split('\n').map(String::from).collect();
    if j.finished {
        moving::really_there(&j.old, &mut names);
    }
    own.len() == files.len()
        && own.iter().zip(files).enumerate().all(|(n, (o, f))| match f {
            None => o.filler,
            Some(f) => !o.filler && f.size == o.size && f.path == *names.get(n).filter(|n| !n.is_empty()).unwrap_or(&o.path),
        })
}

/// Whether what the box says about its files may be used to take them away.
pub fn honest(j: &Job, blob: &[u8]) -> bool {
    open_to_box(j, &j.old) || told(blob).is_some_and(|f| same_as_ours(j, &f))
}

/// Where a torrent's files are, as our own notes say it. None if they can't tell:
/// its .torrent can't be read right now (a virus scanner, a backup), or it's a
/// magnet link whose files aren't known yet.
pub fn own_places(torrent: &Path, folder: &Path) -> Option<Vec<PathBuf>> {
    let own = moving::files_of(&fs::read(torrent).ok()?)?;
    let names = match fs::read_to_string(torrent.with_extension("names")) {
        Ok(names) => names,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    let names: Vec<&str> = names.split('\n').collect();
    own.iter()
        .enumerate()
        .filter(|(_, f)| !f.filler && f.size > 0)
        .map(|(n, f)| names.get(n).filter(|n| !n.is_empty()).map_or(f.path.as_str(), |n| *n))
        .map(|p| name_ok(p).then(|| folder.join(p)))
        .collect()
}

/// Other names for a new torrent whose own are taken in this folder, one for
/// each of its files: "Film (2)\\film.mkv" or "film (2).mkv". And what it's called then.
/// `others`: places other torrents in the list use, in small letters (they may not be on the disk yet).
pub fn beside(folder: &Path, files: &[crate::view::FileRow], others: &std::collections::HashSet<String>) -> Option<(Vec<String>, String)> {
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let (stem, end) = match (top(&paths), &paths[..]) {
        (Some(t), _) => (t, String::new()),
        (None, [one]) if !one.contains('\\') => {
            let p = Path::new(one);
            (p.file_stem()?.to_string_lossy().into_owned(), p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default())
        }
        _ => return None,
    };
    let used = |p: &Path| {
        let p = p.to_string_lossy().to_lowercase();
        others.iter().any(|o| o.strip_prefix(&p).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\')))
    };
    let new = (2..1000).map(|n| format!("{stem} ({n}){end}")).find(|n| {
        let path = folder.join(n);
        moving::no_links(&path, &mut HashSet::new())
            && fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            && !path.ancestors().any(|p| others.contains(&low(p))) && !used(&path)
    })?;
    let mut names = vec![String::new(); files.last()?.index + 1];
    for f in files {
        *names.get_mut(f.index)? = f.path.split_once('\\').map_or(new.clone(), |(_, rest)| format!("{new}\\{rest}"));
    }
    names.iter().all(|n| n.is_empty() || name_ok(n)).then_some((names, new))
}

/// The folder all of them share.
fn top(paths: &[&str]) -> Option<String> {
    let t = paths.first()?.split_once('\\')?.0;
    paths.iter().all(|p| p.split_once('\\').is_some_and(|x| x.0.eq_ignore_ascii_case(t))).then(|| t.into())
}

/// The same files under another name.
fn renamed(j: &Job, name: &str, files: &[Option<File>]) -> Result<Vec<String>, String> {
    name_for_disk(name)?;
    let real: Vec<&str> = files.iter().flatten().map(|f| f.path.as_str()).collect();
    let end = |p: &str| if p.ends_with(UNFINISHED) { UNFINISHED } else { "" };
    let new: Box<dyn Fn(usize, &str) -> Option<String>> = if name.is_empty() {
        let own = own_paths(j).filter(|o| o.len() == files.len()).ok_or("Its own name can't be read any more.")?;
        Box::new(move |n, p| own.get(n).map(|o| format!("{}{}", o.path, end(p))))
    } else if let Some(t) = top(&real) {
        Box::new(move |_, p| Some(format!("{name}{}", p.get(t.len()..)?)))
    } else if let [one] = real[..] {
        // What kind of file it is never changes.
        let plain = one.strip_suffix(UNFINISHED).unwrap_or(one);
        let kind = Path::new(plain).extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let name = if name.to_lowercase().ends_with(&kind.to_lowercase()) { name.to_string() } else { format!("{name}{kind}") };
        Box::new(move |_, p| Some(format!("{name}{}", end(p))))
    } else {
        return Err("Its files don't share a folder, so there's nothing to rename on the disk.".into());
    };
    files.iter().enumerate().map(|(n, f)| f.as_ref().map_or(Some(String::new()), |f| new(n, &f.path)).ok_or_else(|| ODD.into())).collect()
}

fn there(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

fn empty(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none())
}

/// Works out what goes where. Changes nothing. `blob`: the files, as the box
/// tells them.
pub fn plan(j: &Job, blob: &[u8]) -> Result<Plan, String> {
    let files = told(blob).filter(|f| f.iter().flatten().count() > 0).ok_or(ODD)?;
    let mut seen = HashSet::new();
    if !files.iter().flatten().all(|f| name_ok(&f.path) && seen.insert(f.path.to_lowercase())) {
        return Err("One of its files has a name that Honryuu doesn't take.".into());
    }
    if store::on_the_network(&low(&j.old)) {
        return Err("Its folder is on the network.".into());
    }
    if !open_to_box(j, &j.old) && !same_as_ours(j, &files) {
        return Err(ODD.into());
    }
    let (folder, names) = match &j.to {
        To::Folder(f) => (store::tidy(f), None),
        To::Name(n) => (j.old.clone(), Some(renamed(j, n, &files)?)),
    };
    let whole_ok = folder_allowed(&folder)?;
    if low(&folder) == low(&j.old) && names.is_none() {
        return Ok(Plan { old: j.old.clone(), folder: j.old.clone(), ..Plan::default() });
    }
    let mut links = HashSet::new();
    if !moving::no_links(&folder, &mut links) {
        return Err("That folder is a link to another place. Choose a normal one.".into());
    }
    if !folder.is_dir() {
        return Err(if names.is_some() { GONE } else { "That folder isn't there any more." }.into());
    }
    if volume(&folder).is_some_and(|v| !keeps_rights(&v)) {
        return Err("That drive is formatted in a way that can't protect files (like exFAT), and Honryuu's download part can't use it. It has to be NTFS.".into());
    }

    let mut p = Plan { copy: volume(&j.old) != volume(&folder), old: j.old.clone(), folder: folder.clone(), names, ..Plan::default() };
    let mut new_files = Vec::new();
    for (n, f) in files.iter().enumerate() {
        let Some(f) = f else { continue };
        let from = j.old.join(&f.path);
        let new = p.names.as_ref().map_or(f.path.as_str(), |l| l[n].as_str());
        let to = folder.join(new);
        new_files.push(to.clone());
        let meta = match fs::symlink_metadata(&from) {
            Ok(m) => m,
            Err(_) if f.wanted && f.size > 0 && f.done >= f.size => return Err(GONE.into()),
            Err(_) => {
                // Nothing of it has arrived yet. If it does before the box lets go, it comes along.
                if from != to && moving::no_links(&to, &mut links) {
                    p.late.push((from, to));
                }
                continue;
            }
        };
        if !meta.is_file() || store::inside(&j.old, &f.path).is_none() {
            return Err(LINK.into());
        }
        if from == to {
            continue;
        }
        if !moving::no_links(&to, &mut links) {
            return Err(LINK.into());
        }
        // Only big or small letters may differ: then it's itself.
        if there(&to) && low(&from) != low(&to) {
            return Err(TAKEN.into());
        }
        p.bytes += meta.len();
        p.steps.push((from, to));
    }

    // What the box may use from now on: the whole folder, or, if other things
    // are in it, only what belongs to this torrent.
    let known = open_to_box(j, &folder);
    if known || (whole_ok && empty(&folder)) {
        if !known {
            p.places.push(folder.clone());
        }
        // Where pieces of files lie that aren't wanted.
        let parts = format!(".{}.parts", j.id);
        let (from, to) = (j.old.join(&parts), folder.join(&parts));
        if from != to && name_ok(&parts) {
            if !moving::no_links(&from, &mut links) || !moving::no_links(&to, &mut links) {
                return Err(LINK.into());
            }
            if there(&to) || new_files.contains(&to) {
                return Err(TAKEN.into());
            }
            if store::inside(&j.old, &parts).is_some() && from.is_file() {
                p.bytes += fs::metadata(&from).map_or(0, |m| m.len());
                p.steps.push((from, to));
            } else if matches!(from.try_exists(), Ok(false)) {
                p.late.push((from, to));
            }
        }
    } else {
        if files.iter().flatten().any(|f| f.done < f.size) {
            return Err(MIXED.into());
        }
        let now: Vec<String> = new_files.iter().map(|f| f.strip_prefix(&folder).unwrap_or(f).to_string_lossy().into_owned()).collect();
        match top(&now.iter().map(String::as_str).collect::<Vec<_>>()) {
            Some(t) => {
                let t = folder.join(t);
                let itself = new_files.iter().all(|f| there(f)) && p.steps.iter().all(|(a, b)| low(a) == low(b));
                if there(&t) && !empty(&t) && !itself {
                    return Err(TAKEN.into());
                }
                p.places.push(t);
            }
            None => p.places = new_files,
        }
    }
    if p.copy {
        const SPARE: u64 = 200 << 20;
        if free(&folder).is_some_and(|f| f < p.bytes + SPARE) {
            return Err(format!("There isn't enough room on that drive: it needs {}, and {} are free.", gb(p.bytes + SPARE), gb(free(&folder).unwrap_or(0))));
        }
    }
    Ok(p)
}

/// Whether the box could get the whole folder, or only a torrent's own files.
pub fn folder_allowed(folder: &Path) -> Result<bool, String> {
    match store::folder_check(folder) {
        Ok(()) => Ok(true),
        Err(NotOk::Drive) if !folder.is_absolute() || folder.components().any(|c| c == std::path::Component::ParentDir) => Err("It isn't clear which folder that is.".into()),
        Err(NotOk::Drive | NotOk::Shared) => Ok(false),
        Err(NotOk::Network) => Err("Folders on the network aren't possible: the download part can't reach your home network.".into()),
        Err(NotOk::System) => Err("That folder belongs to Windows or your programs. Choose another one.".into()),
    }
}

fn gb(n: u64) -> String {
    format!("{:.1} GB", n as f64 / (1u64 << 30) as f64)
}

// ---------- Windows ----------

/// For long paths too.
fn raw(p: &Path) -> Vec<u16> {
    let s = p.to_string_lossy();
    crate::wide(&if s.starts_with("\\\\") { s.into_owned() } else { format!("\\\\?\\{s}") })
}

fn ok(r: i32) -> io::Result<()> {
    if r == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The drive (or the folder a drive hangs in) something is on.
fn volume(p: &Path) -> Option<String> {
    let mut b = [0u16; 1024];
    ok(unsafe { GetVolumePathNameW(raw(p).as_ptr(), b.as_mut_ptr(), b.len() as u32) }).ok()?;
    Some(String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0)?]).to_lowercase())
}

/// Whether each file there can say who may use it. The box needs that.
fn keeps_rights(volume: &str) -> bool {
    const PERSISTENT_ACLS: u32 = 8;
    let mut flags = 0;
    let none = std::ptr::null_mut();
    let r = unsafe { GetVolumeInformationW(crate::wide(volume).as_ptr(), none, 0, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, none, 0) };
    r == 0 || flags & PERSISTENT_ACLS != 0
}

fn free(folder: &Path) -> Option<u64> {
    let mut n = 0;
    ok(unsafe { GetDiskFreeSpaceExW(raw(folder).as_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) }).ok()?;
    Some(n)
}

/// Again for a while if somebody has the file open: the download part closes
/// its files a moment late, and virus scanners look at everything.
fn patient(stop: Option<&AtomicBool>, f: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match f() {
            // Not allowed, in use, locked.
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) && start.elapsed() < Duration::from_secs(10) && !stop.is_some_and(|s| s.load(Relaxed)) => std::thread::sleep(Duration::from_millis(150)),
            r => return r,
        }
    }
}

/// On the same drive, at once, and never over another file.
fn give_name(from: &Path, to: &Path) -> io::Result<()> {
    ok(unsafe { MoveFileExW(raw(from).as_ptr(), raw(to).as_ptr(), 0) })
}

// A failed copy can leave several files on a drive that has just disappeared.
// Record identity from CopyFileEx's handles, never from the name we hoped to get.
// Only rollback can put these on the retry list. Losing a record leaves the file.
fn identity(h: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(h, &mut info) } == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || info.nNumberOfLinks != 1 || info.dwVolumeSerialNumber == 0
        || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0) {
        return None;
    }
    Some(format!("{:08x}{:08x}{:08x}", info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
}

fn evidence(note: &Path) -> PathBuf {
    // Separate stream on the working note. Committing a move replaces the
    // note and retires its evidence. A filesystem without streams keeps copies.
    let mut name = note.as_os_str().to_owned();
    name.push(":HonryuuCopy");
    name.into()
}

fn record_copy(note: &Path, index: usize, source: windows_sys::Win32::Foundation::HANDLE,
    output: windows_sys::Win32::Foundation::HANDLE) -> Option<()> {
    use std::io::Write;
    let (a, b) = (identity(source)?, identity(output)?);
    let mut f = fs::OpenOptions::new().append(true).create(true).open(evidence(note)).ok()?;
    writeln!(f, "{index}\t{a}\t{b}").ok()?;
    f.sync_all().ok()
}

// Only plain local files with one data stream, and with allow_mark perhaps the
// internet mark (handed back). A file with other extra data stays in place for inspection.
fn inspected_file(path: &Path, disposing: bool, allow_mark: bool) -> Option<(fs::File, Option<Vec<u8>>)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Component;
    if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        || !path.is_absolute() || path.components().any(|c| c == Component::ParentDir)
        || path.to_str()?.get(2..)?.contains([':', '\r', '\n', '\t', '\0'])
        || store::on_the_network(path.to_str()?) || !moving::no_links(path, &mut HashSet::new()) {
        return None;
    }
    let mut options = fs::File::options();
    options.access_mode(0x80000000 | if disposing { DELETE } else { 0 })
        .share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let file = options.open(path).ok()?;
    let mut mark = None;
    let mut data: WIN32_FIND_STREAM_DATA = unsafe { std::mem::zeroed() };
    unsafe {
        let h = FindFirstStreamW(raw(path).as_ptr(), FindStreamInfoStandard, &mut data as *mut _ as _, 0);
        if h == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE { return None; }
        let unnamed = data.cStreamName.starts_with(&crate::wide("::$DATA"));
        let mut next = FindNextStreamW(h, &mut data as *mut _ as _);
        if allow_mark && next != 0 && data.cStreamName.starts_with(&crate::wide(":Zone.Identifier:$DATA")) {
            use std::io::Read;
            let mut name = path.as_os_str().to_owned();
            name.push(":Zone.Identifier");
            let mut bytes = Vec::new();
            let read = fs::File::open(name).and_then(|s| s.take(65537).read_to_end(&mut bytes));
            if read.is_err() || bytes.len() > 65536 { FindClose(h); return None; }
            mark = Some(bytes);
            next = FindNextStreamW(h, &mut data as *mut _ as _);
        }
        let only = next == 0
            && windows_sys::Win32::Foundation::GetLastError() == windows_sys::Win32::Foundation::ERROR_HANDLE_EOF;
        FindClose(h);
        if !unnamed || !only { return None; }
    }
    Some((file, mark))
}

fn same_prefix(mut from: &fs::File, mut to: &fs::File) -> io::Result<bool> {
    use std::io::Read;
    let mut left = to.metadata()?.len();
    if left > from.metadata()?.len() { return Ok(false); }
    let (mut a, mut b) = (vec![0u8; 128 << 10], vec![0u8; 128 << 10]);
    while left != 0 {
        let n = left.min(a.len() as u64) as usize;
        from.read_exact(&mut a[..n])?;
        to.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] { return Ok(false); }
        left -= n as u64;
    }
    Ok(true)
}

/// Whether a cut-off copy holds nothing but the start of the original. Windows gives a copy its
/// whole length at once, so after a crash the rest of it reads as zeros.
fn only_a_start(mut from: &fs::File, mut to: &fs::File) -> io::Result<bool> {
    use std::io::Read;
    let mut left = to.metadata()?.len();
    if left > from.metadata()?.len() { return Ok(false); }
    let (mut a, mut b) = (vec![0u8; 128 << 10], vec![0u8; 128 << 10]);
    let mut zeros = false;
    while left != 0 {
        let n = left.min(b.len() as u64) as usize;
        to.read_exact(&mut b[..n])?;
        if !zeros {
            from.read_exact(&mut a[..n])?;
            if let Some(i) = (0..n).find(|&i| a[i] != b[i]) {
                zeros = true;
                if b[i..n].iter().any(|&x| x != 0) { return Ok(false); }
            }
        } else if b[..n].iter().any(|&x| x != 0) {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(true)
}

// The move already committed. Losing evidence, replacing either file or
// changing its contents means we keep the original, even on recovery.
fn finish_original(from: &Path, to: &Path, ids: &str) -> Option<()> {
    use std::os::windows::io::AsRawHandle;
    let (a, b) = ids.split_once('\t')?;
    let (src, old_mark) = inspected_file(from, true, true)?;
    let (dst, new_mark) = inspected_file(to, false, true)?;
    if a == b || old_mark != new_mark || identity(src.as_raw_handle())? != a
        || identity(dst.as_raw_handle())? != b || src.metadata().ok()?.len() != dst.metadata().ok()?.len()
        || !same_prefix(&src, &dst).ok()? || identity(src.as_raw_handle())? != a {
        return None;
    }
    let mut dispose = FILE_DISPOSITION_INFO { DeleteFile: true };
    ok(unsafe { SetFileInformationByHandle(src.as_raw_handle(), FileDispositionInfo,
        &mut dispose as *mut _ as _, size_of::<FILE_DISPOSITION_INFO>() as u32) }).ok()
}

fn clear_verified(line: &str) -> Option<()> {
    use std::os::windows::io::AsRawHandle;
    let mut fields = line.split('\t');
    let (a, b) = (fields.next()?, fields.next()?);
    let (original, staged) = (Path::new(fields.next()?), Path::new(fields.next()?));
    if fields.next().is_some() || !staged.file_name()?.to_str()?.ends_with(COPY) || a == b {
        return None;
    }
    // Every finished download carries the internet mark, so the original may have it. The copy
    // may only have that same one: anything else on it stays for inspection.
    let (src, old_mark) = inspected_file(original, false, true)?;
    let (dst, new_mark) = inspected_file(staged, true, true)?;
    if new_mark.is_some() && new_mark != old_mark {
        return None;
    }
    if identity(src.as_raw_handle())? != a || identity(dst.as_raw_handle())? != b
        || !only_a_start(&src, &dst).ok()? || identity(dst.as_raw_handle())? != b {
        return None;
    }
    // Act on the handle just compared. Never reopen a path for deletion.
    let mut dispose = FILE_DISPOSITION_INFO { DeleteFile: true };
    ok(unsafe { SetFileInformationByHandle(dst.as_raw_handle(), FileDispositionInfo,
        &mut dispose as *mut _ as _, size_of::<FILE_DISPOSITION_INFO>() as u32) }).ok()
}

pub fn retry_later(torrents: PathBuf) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Relaxed) { return; }
    if std::thread::Builder::new().spawn(move || {
        retry_copies(&torrents);
        BUSY.store(false, Relaxed);
    }).is_err() {
        BUSY.store(false, Relaxed);
    }
}

fn retry_copies(torrents: &Path) {
    for f in fs::read_dir(torrents).into_iter().flatten().flatten() {
        let path = f.path();
        if path.extension().is_none_or(|x| x != "copy-list") || !moving::no_links(&path, &mut HashSet::new()) {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if name.len() != 16 || !name.bytes().all(|b| b.is_ascii_hexdigit()) { continue; }
        let label = format!("Honryuu copies 1 {name}");
        let Ok(locked) = fs::read(&path) else { continue };
        let Some(text) = crate::crypto::protect(&locked, false, label.as_bytes()).and_then(|b| String::from_utf8(b).ok()) else { continue };
        let Some(body) = text.strip_prefix("Honryuu copies 1\n") else { continue };
        let mut pending = String::from("Honryuu copies 1\n");
        let mut changed = false;
        for line in body.lines() {
            if clear_verified(line).is_some() {
                changed = true;
            } else {
                pending.push_str(line);
                pending.push('\n');
            }
        }
        if changed {
            if let Some(sealed) = crate::crypto::protect(pending.as_bytes(), true, label.as_bytes()) {
                write_whole(&path, &sealed);
            }
        }
    }
}

struct Copying<'a> {
    note: &'a Path,
    index: usize,
    recorded: AtomicBool,
    p: &'a Progress,
    before: u64,
}

unsafe extern "system" fn copied(_: i64, done: i64, _: i64, _: i64, _: u32, _: LPPROGRESS_ROUTINE_CALLBACK_REASON, source: windows_sys::Win32::Foundation::HANDLE, output: windows_sys::Win32::Foundation::HANDLE, data: *const core::ffi::c_void) -> u32 {
    let c = &*(data as *const Copying);
    if !c.recorded.swap(true, Relaxed) {
        let _ = record_copy(c.note, c.index, source, output);
    }
    c.p.done.store(c.before + done.max(0) as u64, Relaxed);
    c.p.stop.load(Relaxed) as u32 // 1 = cancel
}

/// With everything that belongs to it, also Windows' mark for files from the
/// internet. Returns when it's really on the disk.
fn copy(from: &Path, to: &Path, p: &Progress, note: &Path, index: usize) -> io::Result<()> {
    let c = Copying { p, note, index, recorded: AtomicBool::new(false), before: p.done.load(Relaxed) };
    let len = fs::metadata(from)?.len();
    ok(unsafe { CopyFileExW(raw(from).as_ptr(), raw(to).as_ptr(), Some(copied), &c as *const _ as _, std::ptr::null_mut(), COPY_FILE_FAIL_IF_EXISTS) })?;
    p.done.store(c.before + len, Relaxed);
    let rights = fs::metadata(to)?.permissions();
    let mut open = rights.clone();
    #[allow(clippy::permissions_set_readonly_false)] // Windows only
    open.set_readonly(false);
    fs::set_permissions(to, open)?;
    fs::OpenOptions::new().write(true).open(to)?.sync_all()?;
    fs::set_permissions(to, rights)?;
    if fs::metadata(to)?.len() != len {
        return Err(io::Error::other("it changed while it was copied"));
    }
    Ok(())
}

fn part(to: &Path) -> PathBuf {
    let mut t = to.as_os_str().to_owned();
    t.push(COPY);
    t.into()
}

/// Takes away the folders these files were in, if nothing is left in them.
/// `root` stays.
fn sweep<'a>(files: impl Iterator<Item = &'a PathBuf>, root: &Path) {
    let mut dirs: Vec<&Path> = files.flat_map(|f| f.ancestors().skip(1).take_while(|d| *d != root && d.starts_with(root))).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    dirs.dedup();
    for d in dirs {
        let _ = fs::remove_dir(d); // only works on an empty one
    }
}

// ---------- the note ----------

impl Plan {
    fn write(&self, note: &Path, done: bool) -> bool {
        let mut t = format!("{}\n{}\n{}\n{}\n", if done { "done" } else { "working" }, if self.copy { "copy" } else { "same drive" }, self.old.display(), self.folder.display());
        for (a, b) in &self.steps {
            t += &format!("{}\t{}\n", a.display(), b.display());
        }
        if let Some(n) = &self.names {
            t += &format!("names\n{}", n.join("\n"));
        }
        let proof = (done && self.copy).then(|| fs::read(evidence(note)).ok()).flatten();
        if !write_whole(note, t.as_bytes()) { return false; }
        // A cut between these writes can only leave an extra original.
        if let Some(bytes) = proof {
            use std::io::Write;
            let _ = fs::OpenOptions::new().create_new(true).write(true).open(evidence(note))
                .and_then(|mut f| { f.write_all(&bytes)?; f.sync_all() });
        }
        true
    }

    fn read(note: &Path) -> Option<(Plan, bool)> {
        let text = fs::read_to_string(note).ok()?;
        let mut l = text.split('\n');
        let done = l.next()? == "done";
        let mut p = Plan { copy: l.next()? == "copy", old: l.next()?.into(), folder: l.next()?.into(), ..Plan::default() };
        for s in l.by_ref() {
            match s.split_once('\t') {
                Some((a, b)) => p.steps.push((a.into(), b.into())),
                None if s == "names" => {
                    p.names = Some(l.map(String::from).collect());
                    break;
                }
                None => break,
            }
        }
        Some((p, done))
    }

    /// Everything up to the moment that counts.
    fn work(&self, home: &Path, p: &Progress, note: &Path) -> io::Result<()> {
        let other = |e: String| io::Error::other(e);
        for (_, to) in &self.steps {
            if let Some(d) = to.parent() {
                fs::create_dir_all(d)?;
            }
        }
        // Folders first: what comes in then may be used by itself.
        let sid = ContainerSid::get().map_err(other)?;
        crate::supervisor::note_places(home, &self.places).map_err(other)?;
        let grant = |at: &Path| sandbox::grant(at, &sid, sandbox::Access::Modify).map_err(other);
        self.places.iter().filter(|d| d.is_dir()).try_for_each(|d| grant(d))?;
        p.all.store(if self.copy { self.bytes } else { self.steps.len() as u64 }, Relaxed);
        for (index, (from, to)) in self.steps.iter().enumerate() {
            if p.stop.load(Relaxed) {
                return Err(io::Error::other(STOPPED));
            }
            if self.copy {
                let to = part(to);
                let before = p.done.load(Relaxed);
                patient(Some(&p.stop), || {
                    p.done.store(before, Relaxed);
                    copy(from, &to, p, note, index)
                })?;
            } else {
                patient(Some(&p.stop), || give_name(from, to))?;
                p.done.fetch_add(1, Relaxed);
            }
        }
        if self.copy && self.steps.iter().any(|(_, to)| there(to)) {
            return Err(io::Error::from_raw_os_error(183));
        }
        for f in self.places.iter().filter(|f| !f.is_dir()) {
            let f = if self.copy { part(f) } else { f.clone() };
            if there(&f) {
                grant(&f)?;
            }
        }
        Ok(())
    }

    /// Before that moment: everything back. False if that doesn't work now.
    fn undo(&self, note: &Path) -> bool {
        if self.copy {
            // Each entry came from a successful create-new operation, never
            // from a directory scan or from a file already at the destination.
            let proofs = fs::read_to_string(evidence(note)).unwrap_or_default();
            let mut pending = String::from("Honryuu copies 1\n");
            let mut count = 0;
            for line in proofs.lines() {
                let Some((n, ids)) = line.split_once('\t') else { continue };
                let Some((from, to)) = n.parse::<usize>().ok().and_then(|i| self.steps.get(i)) else { continue };
                let file = part(to);
                let (Some(src), Some(dst)) = (from.to_str(), file.to_str()) else { continue };
                if src.contains(['\r', '\n', '\t']) || dst.contains(['\r', '\n', '\t']) { continue; }
                let row = format!("{ids}\t{src}\t{dst}");
                if clear_verified(&row).is_none() {
                    pending.push_str(&row);
                    pending.push('\n');
                    count += 1;
                }
            }
            if count != 0 {
                use std::io::Write;
                let name = crate::rand::name();
                let list = note.with_file_name(format!("{name}.copy-list"));
                let label = format!("Honryuu copies 1 {name}");
                let Some(sealed) = crate::crypto::protect(pending.as_bytes(), true, label.as_bytes()) else { return false };
                if fs::OpenOptions::new().create_new(true).write(true).open(list)
                    .and_then(|mut f| { f.write_all(&sealed)?; f.sync_all() }).is_err() {
                    return false;
                }
            } else {
                // Only empty folders go; remove_dir refuses anything else.
                sweep(self.steps.iter().map(|s| &s.1), &self.folder);
            }
            return true;
        }
        let mut all = true;
        // Both folders are there: then a file that's in neither was taken away by somebody else.
        let drives = self.old.is_dir() && self.folder.is_dir();
        for (from, to) in self.steps.iter().rev() {
            if !there(from) && !(drives && !there(to)) {
                all &= there(to) && from.parent().is_some_and(|d| fs::create_dir_all(d).is_ok()) && patient(None, || give_name(to, from)).is_ok();
            }
        }
        sweep(self.steps.iter().map(|s| &s.1), &self.folder);
        all
    }

    /// After it: the rest. None if that doesn't work now, otherwise whether an
    /// old copy is left.
    fn complete(&self, note: &Path) -> Option<bool> {
        let mut left = false;
        if self.copy {
            for (_, to) in &self.steps {
                match (there(&part(to)), there(to)) {
                    (true, false) => patient(None, || give_name(&part(to), to)).ok()?,
                    (false, true) => {}
                    _ => return None,
                }
            }
            let proof = fs::read_to_string(evidence(note)).unwrap_or_default();
            let ids: std::collections::HashMap<_, _> = proof.lines().filter_map(|line| {
                let (n, pair) = line.split_once('\t')?;
                Some((n.parse::<usize>().ok()?, pair))
            }).collect();
            for (i, (from, to)) in self.steps.iter().enumerate() {
                if matches!(fs::symlink_metadata(from), Err(e) if e.kind() == io::ErrorKind::NotFound) { continue; }
                left |= ids.get(&i).and_then(|pair| finish_original(from, to, pair)).is_none();
            }
        }
        sweep(self.steps.iter().map(|s| &s.0), &self.old);
        Some(left)
    }

    /// The whole thing. Only called when the download part has let go.
    pub fn carry_out(&self, home: &Path, torrent: &Path, p: &Progress) -> Outcome {
        let mut me = self.clone();
        if !me.late_ones() {
            return Outcome::Back(TAKEN.into());
        }
        me.carry_out_planned(home, torrent, p)
    }

    /// The box has let go: what started meanwhile joins the rest. Only real files, and never over
    /// something.
    fn late_ones(&mut self) -> bool {
        for (from, to) in std::mem::take(&mut self.late) {
            let Some(rel) = from.strip_prefix(&self.old).ok().and_then(Path::to_str) else { continue };
            if !moving::no_links(&from, &mut HashSet::new()) || !moving::no_links(&to, &mut HashSet::new())
                || !matches!(to.try_exists(), Ok(false)) {
                return false;
            }
            match fs::symlink_metadata(&from) {
                Ok(meta) if meta.is_file() && store::inside(&self.old, rel).is_some() => {
                    self.bytes += meta.len();
                    self.steps.push((from, to));
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return false,
            }
        }
        true
    }

    fn carry_out_planned(&self, home: &Path, torrent: &Path, p: &Progress) -> Outcome {
        let note = torrent.with_extension(NOTE);
        if !self.write(&note, false) {
            let _ = fs::remove_file(&note);
            return Outcome::Back("Honryuu couldn't write down what it's about to do. Is the disk full?".into());
        }
        let mut r = self.work(home, p, &note);
        if r.is_ok() && !self.write(&note, true) {
            r = Err(io::Error::other("couldn't be written down"));
        }
        if let Err(e) = r {
            let stopped = p.stop.load(Relaxed);
            if !stopped {
                tell(Problem::Moving, &e);
            }
            if !self.undo(&note) {
                return Outcome::Stuck;
            }
            let _ = fs::remove_file(&note);
            return Outcome::Back(if stopped { STOPPED.into() } else { why(&e).into() });
        }
        match self.complete(&note) {
            Some(left) => Outcome::Done { left },
            None => Outcome::Stuck,
        }
    }
}

fn why(e: &io::Error) -> &'static str {
    match e.raw_os_error() {
        Some(32 | 33) => "Another program is using one of its files.",
        Some(5) => "Windows doesn't allow it there.",
        Some(112 | 39) => "That drive is full.",
        Some(80 | 183) => TAKEN,
        Some(223) => "One of its files is too big for that drive.",
        Some(2 | 3 | 15 | 21 | 55 | 1117 | 1167) => "The drive or a file isn't there any more.",
        _ => "Something went wrong with its files.",
    }
}

/// Writes down where a torrent is from now on, and that nothing is left to do.
pub fn settle(torrent: &Path, plan: &Plan) -> bool {
    let Some(mut prefs) = Prefs::load(torrent) else { return false };
    prefs.folder.clone_from(&plan.folder);
    let named = plan.names.as_ref().is_none_or(|n| write_whole(&torrent.with_extension("names"), n.join("\n").as_bytes()));
    named && prefs.save(torrent) && fs::remove_file(torrent.with_extension(NOTE)).is_ok()
}

/// At the start: goes on with what was cut off. What can't be done now (its
/// drive isn't there) keeps its note.
pub fn recover(torrents: &Path) {
    // Retrying can mean comparing large files. Never hold up the VPN watcher.
    retry_later(torrents.to_owned());
    for note in fs::read_dir(torrents).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == NOTE)) {
        let torrent = note.with_extension("torrent");
        let Some((plan, done)) = Plan::read(&note) else { continue };
        let fixed = match done {
            false => plan.undo(&note) && fs::remove_file(&note).is_ok(),
            true => plan.complete(&note).is_some() && (settle(&torrent, &plan) || (!torrent.exists() && fs::remove_file(&note).is_ok())),
        };
        crate::log!("a move that was cut off: {}", if fixed { if done { "finished" } else { "taken back" } } else { "can't go on now" });
        if !fixed {
            tell(Problem::Moving, crate::problems::Detail::None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up torrent "t" with two files and a filler between them.
    fn set_up(name: &str) -> (PathBuf, Job) {
        // Not in the temp folder: that's inside AppData, where nothing may go.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target\\move-tests\\{name}-{:x}", crate::rand::u16()));
        let (home, old) = (dir.join("home"), dir.join("old"));
        fs::create_dir_all(home.join("torrents")).unwrap();
        fs::create_dir_all(old.join("t\\sub")).unwrap();
        fs::create_dir_all(dir.join("new")).unwrap();
        fs::write(old.join("t\\a.txt"), "aaaaa").unwrap();
        fs::write(old.join("t\\sub\\b.mp4"), "bbb").unwrap();
        let torrent = home.join("torrents\\x.torrent");
        fs::write(&torrent, "d4:infod5:filesld6:lengthi5e4:pathl5:a.txteed4:attr1:p6:lengthi3e4:pathl4:.pad1:3eed6:lengthi3e4:pathl3:sub5:b.mp4eee4:name1:t12:piece lengthi8e6:pieces0:ee").unwrap();
        Prefs { added: 5, folder: old.clone(), labels: vec!["L".into()], ..Prefs::default() }.save(&torrent);
        let job = Job { home, download_dir: old.clone(), torrent, id: "a".repeat(40), old, to: To::Folder(dir.join("new")), finished: true };
        (dir, job)
    }

    #[test]
    fn a_name_beside() {
        let (dir, job) = set_up("beside");
        let rows = |b: &[u8]| crate::view::parse_files(b, 0, true);
        fs::write(job.old.join("film.mkv"), "x").unwrap();
        fs::create_dir(job.old.join("t (2)")).unwrap();
        let none = std::collections::HashSet::new();
        let (names, new) = beside(&job.old, &rows(FILES), &none).unwrap();
        assert_eq!((names.join("|").as_str(), new.as_str()), ("t (3)\\a.txt||t (3)\\sub\\b.mp4", "t (3)"));
        // Another torrent in the list will put its files into "t (3)": not on the disk yet, but taken.
        let others = std::collections::HashSet::from([job.old.join("t (3)\\a.txt").to_string_lossy().to_lowercase(), job.old.join("t (30)").to_string_lossy().to_lowercase()]);
        assert_eq!(beside(&job.old, &rows(FILES), &others).unwrap().1, "t (4)");
        assert_eq!(beside(&job.old, &rows(b"5 0 4 film.mkv\n"), &none).unwrap().0, ["film (2).mkv"]);
        assert!(beside(&job.old, &rows(b"5 0 4 a\\x\n5 0 4 b\\x\n"), &none).is_none() && beside(&job.old, &[], &none).is_none());
        fs::remove_dir_all(dir).unwrap();
    }
    const FILES: &[u8] = b"5 5 4 t\\a.txt\n-1 0 4 t\\.pad\\3\n3 3 4 t\\sub\\b.mp4\n";

    fn all(dir: &Path) -> Vec<String> {
        fn go(root: &Path, d: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().into_owned());
                if p.is_dir() {
                    go(root, &p, out);
                }
            }
        }
        let mut v = Vec::new();
        go(dir, dir, &mut v);
        v.sort();
        v
    }
    const WHOLE: [&str; 4] = ["t", "t\\a.txt", "t\\sub", "t\\sub\\b.mp4"];

    /// Both ways of moving, whatever drives this PC has.
    #[test]
    fn moves_and_comes_back() {
        for copy in [false, true] {
            let (dir, j) = set_up("there");
            let mut p = plan(&j, FILES).unwrap();
            p.copy = copy;
            let g = Progress::default();
            assert_eq!(p.carry_out(&j.home, &j.torrent, &g), Outcome::Done { left: false });
            assert_eq!((all(&dir.join("new")), all(&j.old), g.ppm()), (WHOLE.map(String::from).to_vec(), vec![], 1_000_000));
            assert!(settle(&j.torrent, &p) && !j.torrent.with_extension(NOTE).exists());
            let prefs = Prefs::load(&j.torrent).unwrap();
            assert!(prefs.folder == dir.join("new") && prefs.labels == ["L"] && prefs.added == 5);
            fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Cut off at every possible place, then started again.
    #[test]
    fn a_power_cut_loses_nothing() {
        for copy in [false, true] {
            for steps_done in 0..=2 {
                for done in [false, true] {
                    for after in 0..=if done && copy { 4 } else { 0 } {
                        if done && steps_done < 2 {
                            continue;
                        }
                        let (dir, j) = set_up("cut");
                        let mut p = plan(&j, FILES).unwrap();
                        p.copy = copy;
                        let note = j.torrent.with_extension(NOTE);
                        assert!(p.write(&note, false));
                        for (from, to) in &p.steps[..steps_done] {
                            fs::create_dir_all(to.parent().unwrap()).unwrap();
                            if copy {
                                let index = p.steps.iter().position(|(f, _)| f == from).unwrap();
                                super::copy(from, &part(to), &Progress::default(), &note, index).unwrap();
                            } else { give_name(from, to).unwrap() }
                        }
                        // Half a copy of the next one.
                        if let (true, Some((_, to))) = (copy, p.steps.get(steps_done)) {
                            fs::create_dir_all(to.parent().unwrap()).unwrap();
                            // An unrelated partial must not be considered ours.
                            let unknown = part(to);
                            fs::write(&unknown, "x").unwrap();
                        }
                        if done {
                            assert!(p.write(&note, true));
                            for n in 0..after {
                                let (from, to) = &p.steps[n % 2];
                                if n < 2 { give_name(&part(to), to).unwrap() } else { fs::remove_file(from).unwrap() }
                            }
                        }
                        recover(note.parent().unwrap());
                        let (full, bare) = if done { (dir.join("new"), j.old.clone()) } else { (j.old.clone(), dir.join("new")) };
                        assert_eq!(all(&full), WHOLE.map(String::from).to_vec(), "{copy} {steps_done} {done} {after}");
                        if copy && !done && steps_done < 2 {
                            assert_eq!(fs::read(part(&p.steps[steps_done].1)).unwrap(), b"x");
                            for (_, to) in &p.steps[..steps_done] {
                                assert!(!part(to).exists());
                            }
                        } else {
                            // Unverified empty destination folders may remain after a cut.
                            if copy && !done {
                                assert!(p.steps.iter().all(|(_, to)| !part(to).exists()));
                            } else {
                                assert!(all(&bare).is_empty());
                            }
                        }
                        assert_eq!(fs::read(full.join("t\\a.txt")).unwrap(), b"aaaaa");
                        assert!(!note.exists() && Prefs::load(&j.torrent).unwrap().folder == full);
                        fs::remove_dir_all(dir).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn a_changed_original_stays_even_at_the_same_length() {
        use std::os::windows::io::AsRawHandle;
        let (_, j) = set_up("changed");
        let a = j.old.join("t\\a.txt");
        let b = j.old.join("t\\sub\\b.mp4");
        fs::write(&b, "other").unwrap();
        let id = |path: &Path| identity(fs::File::open(path).unwrap().as_raw_handle()).unwrap();
        let pair = format!("{}\t{}", id(&a), id(&b));
        assert!(finish_original(&a, &b, &pair).is_none());
        assert_eq!(fs::read(a).unwrap(), b"aaaaa");
    }

    #[test]
    fn a_replacement_is_not_our_temporary_file() {
        use std::os::windows::io::AsRawHandle;
        let (dir, j) = set_up("identity");
        let src = j.old.join("t\\a.txt");
        let dst = dir.join("new\\test.honryuu-copy");
        fs::write(&dst, "aaaaa").unwrap();
        let id = |p: &Path| identity(fs::File::open(p).unwrap().as_raw_handle()).unwrap();
        let receipt = format!("{}\t{}\t{}\t{}", id(&src), id(&dst), src.display(), dst.display());
        fs::rename(&dst, dir.join("set aside")).unwrap();
        fs::write(&dst, "aaaaa").unwrap();
        assert!(clear_verified(&receipt).is_none());
        assert_eq!(fs::read(&dst).unwrap(), b"aaaaa");
    }

    /// A move cut off on another drive: the half copy goes later, also when the original has the
    /// internet mark every download gets. A copy with another mark stays.
    #[test]
    fn a_marked_original_still_lets_our_copy_go() {
        use std::os::windows::io::AsRawHandle;
        let (dir, j) = set_up("marked");
        let src = j.old.join("t\\a.txt");
        let mark = "[ZoneTransfer]\r\nZoneId=3\r\n";
        fs::write(format!("{}:Zone.Identifier", src.display()), mark).unwrap();
        let id = |p: &Path| identity(fs::File::open(p).unwrap().as_raw_handle()).unwrap();
        let receipt = |dst: &Path| format!("{}\t{}\t{}\t{}", id(&src), id(dst), src.display(), dst.display());
        let half = dir.join("new\\half.honryuu-copy");
        fs::write(&half, "aaa").unwrap();
        assert!(clear_verified(&receipt(&half)).is_some() && !half.exists());
        let same = dir.join("new\\same.honryuu-copy");
        fs::write(&same, "aaaaa").unwrap();
        fs::write(format!("{}:Zone.Identifier", same.display()), mark).unwrap();
        assert!(clear_verified(&receipt(&same)).is_some() && !same.exists());
        // Cut off: the start, then the zeros Windows put there. With anything else after the start it stays.
        let cut = dir.join("new\\cut.honryuu-copy");
        fs::write(&cut, b"aa\0\0\0").unwrap();
        assert!(clear_verified(&receipt(&cut)).is_some() && !cut.exists());
        let changed = dir.join("new\\changed.honryuu-copy");
        fs::write(&changed, b"aa\0x\0").unwrap();
        assert!(clear_verified(&receipt(&changed)).is_none() && changed.exists());
        let other = dir.join("new\\other.honryuu-copy");
        fs::write(&other, "aaaaa").unwrap();
        fs::write(format!("{}:Zone.Identifier", other.display()), "[ZoneTransfer]\r\nZoneId=4\r\n").unwrap();
        assert!(clear_verified(&receipt(&other)).is_none() && other.exists());
        assert_eq!(fs::read(&src).unwrap(), b"aaaaa");
        assert_eq!(fs::read_to_string(format!("{}:Zone.Identifier", src.display())).unwrap(), mark);
        fs::remove_dir_all(dir).unwrap();
    }

    /// Says, for each leftover on a test copy's lists, which check holds it back.
    #[test]
    #[ignore]
    fn says_why_leftovers_stay() {
        use std::os::windows::io::AsRawHandle;
        let Ok(dir) = std::env::var("HONRYUU_LISTS") else { return };
        for f in fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|x| x == "copy-list")) {
            let name = f.path().file_stem().unwrap().to_string_lossy().into_owned();
            let text = crate::crypto::protect(&fs::read(f.path()).unwrap(), false, format!("Honryuu copies 1 {name}").as_bytes()).map(|b| String::from_utf8(b).unwrap());
            let Some(text) = text else { println!("LIST unreadable"); continue };
            for line in text.lines().skip(1) {
                let v: Vec<&str> = line.split('\t').collect();
                let (o, st) = (Path::new(v[2]), Path::new(v[3]));
                let src = inspected_file(o, false, true);
                let dst = inspected_file(st, true, true);
                println!("ROW original there {} opens {} | copy there {} opens {} | ids {} {}", o.exists(), src.is_some(), st.exists(), dst.is_some(),
                    src.as_ref().and_then(|(f, _)| identity(f.as_raw_handle())).is_some_and(|i| i == v[0]),
                    dst.as_ref().and_then(|(f, _)| identity(f.as_raw_handle())).is_some_and(|i| i == v[1]));
                if let (Some((a, _)), Some((b, _))) = (&src, &dst) {
                    println!("    only a start {:?}", only_a_start(a, b));
                }
            }
        }
    }

    #[test]
    fn never_over_something_else() {
        let (dir, mut j) = set_up("taken");
        fs::create_dir_all(dir.join("new\\t\\sub")).unwrap();
        fs::write(dir.join("new\\t\\sub\\b.mp4"), "mine").unwrap();
        // Not even when the box may use that folder.
        assert!(plan(&j, FILES).is_err());
        crate::supervisor::note_places(&j.home, &[dir.join("new")]).unwrap();
        assert_eq!(plan(&j, FILES).unwrap_err(), TAKEN);
        // It came after the plan was made.
        fs::remove_file(dir.join("new\\t\\sub\\b.mp4")).unwrap();
        for copy in [false, true] {
            let mut p = plan(&j, FILES).unwrap();
            p.copy = copy;
            fs::create_dir_all(dir.join("new\\t\\sub")).unwrap();
            fs::write(dir.join("new\\t\\sub\\b.mp4"), "mine").unwrap();
            assert_eq!(p.carry_out(&j.home, &j.torrent, &Progress::default()), Outcome::Back(TAKEN.into()));
            assert_eq!((all(&j.old), all(&dir.join("new"))), (WHOLE.map(String::from).to_vec(), vec!["t".into(), "t\\sub".into(), "t\\sub\\b.mp4".into()]));
            assert_eq!(fs::read(dir.join("new\\t\\sub\\b.mp4")).unwrap(), b"mine");
            fs::remove_file(dir.join("new\\t\\sub\\b.mp4")).unwrap();
        }
        // Somebody has a file open: back to the start, and it says so.
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(j.old.join("t\\sub\\b.mp4")).unwrap();
        let p = plan(&j, FILES).unwrap();
        assert!(matches!(p.carry_out(&j.home, &j.torrent, &Progress::default()), Outcome::Back(w) if w.contains("Another program")));
        drop(held);
        assert_eq!(all(&j.old), WHOLE.map(String::from));
        // The same folder: nothing to do.
        j.to = To::Folder(j.old.clone());
        assert!(plan(&j, FILES).unwrap().nothing());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_starts_meanwhile_comes_along() {
        for copy in [false, true] {
            let (dir, j) = set_up("late");
            fs::remove_file(j.old.join("t\\sub\\b.mp4")).unwrap();
            // b.mp4 hasn't started: not part of the plan's steps.
            let mut p = plan(&j, b"5 5 4 t\\a.txt\n-1 0 4 t\\.pad\\3\n3 0 4 t\\sub\\b.mp4\n").unwrap();
            p.copy = copy;
            // Now the box starts it, before it's paused.
            let parts = format!(".{}.parts", j.id);
            fs::write(j.old.join(&parts), "pieces").unwrap();
            fs::write(j.old.join("t\\sub\\b.mp4"), "new").unwrap();
            assert!(matches!(p.carry_out(&j.home, &j.torrent, &Progress::default()), Outcome::Done { .. }));
            assert_eq!(fs::read(dir.join("new\\t\\sub\\b.mp4")).unwrap(), b"new");
            assert!(!j.old.join("t\\sub\\b.mp4").exists());
            assert_eq!(fs::read(dir.join("new").join(parts)).unwrap(), b"pieces");
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn stopping_goes_back() {
        for copy in [false, true] {
            let (dir, j) = set_up("stop");
            let mut p = plan(&j, FILES).unwrap();
            p.copy = copy;
            let g = Progress::default();
            g.stop.store(true, Relaxed);
            assert_eq!(p.carry_out(&j.home, &j.torrent, &g), Outcome::Back(STOPPED.into()));
            assert_eq!((all(&j.old), all(&dir.join("new"))), (WHOLE.map(String::from).to_vec(), vec![]));
            assert!(!j.torrent.with_extension(NOTE).exists());
            fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn new_names() {
        let (dir, mut j) = set_up("name");
        let go = |j: &Job, files: &[u8]| {
            let p = plan(j, files).unwrap();
            assert_eq!(p.carry_out(&j.home, &j.torrent, &Progress::default()), Outcome::Done { left: false });
            assert!(settle(&j.torrent, &p));
        };
        j.to = To::Name("水 two".into());
        go(&j, FILES);
        assert_eq!(all(&j.old), ["水 two", "水 two\\a.txt", "水 two\\sub", "水 two\\sub\\b.mp4"]);
        assert_eq!(fs::read_to_string(j.torrent.with_extension("names")).unwrap(), "水 two\\a.txt\n\n水 two\\sub\\b.mp4");
        j.to = To::Name(String::new());
        go(&j, "5 5 4 水 two\\a.txt\n-1 0 4 t\\.pad\\3\n3 3 4 水 two\\sub\\b.mp4\n".as_bytes());
        assert_eq!(all(&j.old), WHOLE);
        // Only big and small letters.
        j.to = To::Name("T".into());
        go(&j, FILES);
        for bad in ["a\\b", "..", "a:b", "x.", "con", "a/b", " ", &"a".repeat(201)] {
            j.to = To::Name(bad.into());
            assert!(plan(&j, FILES).is_err(), "{bad}");
        }
        // A single file keeps its kind, and the mark that it isn't complete.
        fs::write(j.old.join("film.mp4.!qB"), "fff").unwrap();
        let one = b"9 3 4 film.mp4.!qB\n";
        for (name, want) in [("new", "new.mp4.!qB"), ("New.MP4", "New.MP4.!qB"), ("a.exe", "a.exe.mp4.!qB")] {
            j.to = To::Name(name.into());
            assert_eq!(plan(&j, one).unwrap().names.unwrap(), [want]);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// A box that somebody has taken over can't get at other files this way.
    #[test]
    fn the_box_cant_name_other_files() {
        let (dir, mut j) = set_up("lies");
        fs::write(j.old.join("secret.txt"), "s").unwrap();
        // In a folder it may use as a whole, that gives it nothing new. In any
        // other, only what the .torrent says.
        j.download_dir = dir.join("elsewhere");
        for lie in [&b"1 1 4 secret.txt\n"[..], b"5 5 4 t\\a.txt\n-1 0 4 x\n1 1 4 secret.txt\n", b"5 5 4 t\\a.txt\n", b"5 5 4 ..\\home\\x\n", b"", b"x", b"\xff"] {
            assert!(plan(&j, lie).is_err(), "{}", String::from_utf8_lossy(lie));
        }
        let p = plan(&j, FILES).unwrap();
        assert_eq!(p.steps.len(), 2);
        // Other things are in the new folder: only its own part is opened up,
        // and only if it's complete.
        fs::write(dir.join("new\\holiday.jpg"), "h").unwrap();
        assert_eq!(plan(&j, FILES).unwrap().places, [dir.join("new\\t")]);
        assert_eq!(plan(&j, b"5 2 4 t\\a.txt\n-1 0 4 t\\.pad\\3\n3 3 4 t\\sub\\b.mp4\n").unwrap_err(), MIXED);
        // Places that are never allowed.
        for bad in ["\\\\server\\share", "C:\\Windows\\x", "x", ""] {
            j.to = To::Folder(bad.into());
            assert!(plan(&j, FILES).is_err(), "{bad}");
        }
        // A file that should be there isn't.
        j.to = To::Folder(dir.join("new"));
        fs::remove_file(j.old.join("t\\a.txt")).unwrap();
        assert_eq!(plan(&j, FILES).unwrap_err(), GONE);
        fs::remove_dir_all(dir).unwrap();
    }
}
