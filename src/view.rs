//! What the window sees, and what it can ask for. The window never talks to
//! the boxed worker: everything goes through the supervisor, which has cleaned
//! the worker's texts and checks every path again before touching a file.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use crate::config::Config;
use crate::proto::{clean, is_hidden};
use crate::store::Prefs;

pub type Reply<T> = Sender<Result<T, String>>;

/// Says that it's time to stop. Beside `Command::Quit`, because whoever waits
/// for the VPN or for the worker doesn't read commands.
#[derive(Clone, Default)]
pub struct Leaving(Arc<AtomicU8>);

impl Leaving {
    /// `hurry`: Windows is shutting down and gives us a moment only.
    pub fn say(&self, hurry: bool) {
        self.0.fetch_max(1 + hurry as u8, Ordering::SeqCst);
    }
    pub fn asked(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }
    pub fn hurry(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 1
    }
}

pub enum Source {
    Torrent(Vec<u8>),
    Magnet(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Pause,
    Resume,
    /// Start now, past the queue.
    Force,
    InOrder(bool),
    Recheck,
    /// Ask trackers and the DHT again.
    Ask,
    Top,
    Up,
    Down,
    Bottom,
}

pub enum Command {
    Inspect { torrent: Vec<u8>, reply: Reply<Info> },
    /// A .torrent for a file or folder inside the download folder, checked before (`making.rs`).
    /// `progress`: pieces done in the upper half, all in the lower.
    Make { path: PathBuf, trackers: String, web_seeds: String, private: bool, progress: Arc<AtomicU64>, reply: Reply<Vec<u8>> },
    StopMaking,
    /// The block list in Honryuu's folder was changed or removed.
    BlockList,
    /// Asks every search source that's on (search.rs). One search at a time: a new one ends the last.
    Search { words: String, reply: Reply<Vec<crate::search::Answer>> },
    /// A result's .torrent, or the magnet link it leads to. Checked again here.
    SearchGet { link: String, reply: Reply<crate::search::Got> },
    /// `choose`: it waits, paused and with every file left out, until the user has chosen
    /// its files (`Chosen`). A magnet link always does once its files are known.
    /// `labels`: its labels from the start. The first one with a folder of its own decides where it goes.
    Add { source: Source, paused: bool, in_order: bool, prio: Vec<u8>, choose: bool, labels: Vec<String>, reply: Reply<String> },
    /// The .torrent of one that waits for the user's choice, and whether it was meant to stay paused.
    Choosing { id: String, reply: Reply<(Vec<u8>, bool)> },
    /// What the user chose for one that waited. `prio` empty = everything.
    Chosen { id: String, paused: bool, in_order: bool, prio: Vec<u8> },
    /// One that another app had, with everything known about it (moving.rs).
    /// Its folder was checked and the box may use it.
    Bring { torrent: Vec<u8>, magnet: String, resume: Vec<u8>, names: Vec<String>, prefs: Prefs, reply: Reply<String> },
    Act { ids: Vec<String>, act: Act },
    Priorities { id: String, prio: Vec<u8> },
    Label { ids: Vec<String>, label: String, on: bool },
    /// To another folder, one after the other. Waits for each to be idle.
    Move { ids: Vec<String>, folder: PathBuf },
    /// Empty = its own name. `disk`: its file or folder gets the name too.
    Rename { id: String, name: String, disk: bool },
    StopMoving,
    Files { id: String, reply: Reply<Vec<FileRow>> },
    Trackers { id: String, reply: Reply<Vec<TrackerRow>> },
    People { id: String, reply: Reply<Vec<PersonRow>> },
    /// `files`: also moves what was downloaded to the Recycle Bin.
    Remove { ids: Vec<String>, files: bool },
    /// Changes that work at once. A new VPN or folder needs a new supervisor.
    Settings(Box<Config>),
    /// Feeds and rules (feeds.rs).
    Feeds { ask: crate::feeds::Ask, reply: Reply<crate::feeds::Answer> },
    Quit,
}

/// What's inside a .torrent that isn't added yet.
#[derive(Debug)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub size: i64,
    pub private: bool,
    pub files: Vec<FileRow>,
}

#[derive(Clone, Debug)]
pub struct FileRow {
    /// Its number in the torrent (fillers are left out here but counted).
    pub index: usize,
    pub size: i64,
    pub done: i64,
    pub prio: u8,
    /// Relative, with backslashes.
    pub path: String,
    /// Why to be careful with it.
    pub danger: Option<&'static str>,
}

#[derive(Debug)]
pub struct TrackerRow {
    pub state: String,
    pub people: i64,
    pub host: String,
    pub message: String,
}

/// Somebody we're connected to. Never with an address.
#[derive(Debug)]
pub struct PersonRow {
    pub ppm: i64,
    pub down: i64,
    pub up: i64,
    pub came_to_us: bool,
    pub encrypted: bool,
    pub app: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub rev: u64,
    pub name: String,
    /// "error", "paused", "queued", "checking", "asking" (a magnet link that
    /// doesn't know its files yet), "choose" (they're known, and it waits for
    /// the user to choose them), "downloading", "sharing", "done", "moving"
    /// (then `ppm` says how much of that is done).
    pub state: &'static str,
    pub error: String,
    pub ppm: i64,
    pub people: i64,
    pub seeds: i64,
    pub known: i64,
    pub down: i64,
    pub up: i64,
    pub done: i64,
    pub size: i64,
    pub uploaded: i64,
    /// -1 = not in the queue (finished).
    pub place: i64,
    pub added: u64,
    pub in_order: bool,
    pub forced: bool,
    pub has_files: bool,
    /// Where it's saved.
    pub folder: PathBuf,
    pub labels: Vec<String>,
    /// The names of its trackers.
    pub hosts: Vec<String>,
    /// One of them has answered.
    pub tracker_ok: bool,
    pub private: bool,
    pub finished: u64,
    /// When somebody made the torrent, 0 = not known.
    pub created: u64,
    /// Seconds. Below zero while it counts: then add the time of now.
    pub shared_for: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Light {
    /// "starting", "no-vpn", "connecting", "up", "silent" (up, nobody
    /// answered yet), "failed".
    pub state: &'static str,
    pub vpn: String,
    pub port: Option<u16>,
    pub dht_nodes: i64,
    pub incoming: u64,
    /// How often something outside the VPN was seen (and stopped).
    pub outside: u64,
    pub slow: bool,
    /// "Only download through a VPN" is off: the PC's own connection is used, and the light says so.
    pub unguarded: bool,
    /// "I don't use a VPN" was chosen: there is none to go back to.
    pub none: bool,
    /// Why it can't run at all (state "broken").
    pub problem: String,
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub rev: u64,
    /// "good", "bad" or "info".
    pub kind: &'static str,
    pub text: String,
}

pub struct View {
    pub rev: u64,
    pub light: Light,
    pub rows: BTreeMap<String, Row>,
    pub removed: VecDeque<(u64, String)>,
    /// Older removals than this were forgotten: whoever is further behind
    /// has to start from an empty list.
    pub forgotten: u64,
    pub notices: VecDeque<Notice>,
    /// Feeds, rules and what they found. Without links: those can hold personal keys.
    pub feeds: crate::feeds::Board,
}

pub type Shared = Arc<Mutex<View>>;

impl Default for View {
    fn default() -> Self {
        // Starts at 1, so that the very first change is newer than "I've seen
        // everything up to the start".
        View { rev: 1, light: Light::default(), rows: BTreeMap::new(), removed: VecDeque::new(), forgotten: 0, notices: VecDeque::new(), feeds: Default::default() }
    }
}

impl View {
    pub fn notice(&mut self, kind: &'static str, text: String) {
        self.rev += 1;
        self.notices.push_back(Notice { rev: self.rev, kind, text });
        while self.notices.len() > 50 {
            self.notices.pop_front();
        }
    }

    pub fn put(&mut self, id: &str, mut row: Row) {
        let old = self.rows.get(id);
        row.rev = old.map_or(0, |o| o.rev);
        if old == Some(&row) {
            return;
        }
        self.rev += 1;
        row.rev = self.rev;
        self.rows.insert(id.to_string(), row);
    }

    pub fn take(&mut self, id: &str) {
        if self.rows.remove(id).is_some() {
            self.rev += 1;
            self.removed.push_back((self.rev, id.to_string()));
            while self.removed.len() > 10_000 {
                if let Some((r, _)) = self.removed.pop_front() {
                    self.forgotten = r;
                }
            }
        }
    }
}

/// Files that can run something, or look like something else.
pub fn danger(raw: &str) -> Option<&'static str> {
    const RUNS: &[&str] = &[
        "exe", "scr", "com", "pif", "bat", "cmd", "msi", "msp", "mst", "msix", "msixbundle", "appx", "appxbundle", "appinstaller", "application", "ps1", "psm1", "ps1xml", "vbs", "vbe", "js", "jse",
        "wsf", "wsh", "wsc", "hta", "cpl", "dll", "ocx", "sys", "drv", "reg", "inf", "jar", "gadget", "chm", "hlp", "msc", "sct", "diagcab", "xll", "xlam", "docm", "dotm", "xlsm", "xltm", "pptm", "potm",
        "ppam", "iso", "img", "vhd", "vhdx", "one", "py", "pyw",
    ];
    const LINKS: &[&str] = &["lnk", "url", "scf", "library-ms", "search-ms", "searchconnector-ms", "website", "settingcontent-ms", "theme", "themepack", "desktopthemepack", "rdp"];
    const LOOKS: &[&str] = &[
        "mp4", "mkv", "avi", "mov", "wmv", "webm", "mp3", "flac", "wav", "m4a", "jpg", "jpeg", "png", "gif", "webp", "pdf", "txt", "doc", "docx", "xls", "xlsx", "epub", "srt", "zip", "rar", "7z", "iso",
    ];
    if raw.contains(|c| is_hidden(c) || c == '\u{fffd}') {
        return Some("hidden signs in its name");
    }
    let file = raw.rsplit(['\\', '/']).next().unwrap_or("");
    let file = file.strip_suffix(crate::moving::UNFINISHED).unwrap_or(file).trim_end_matches([' ', '.']).to_lowercase();
    if file == "desktop.ini" || file == "autorun.inf" {
        return Some("changes what Windows does with a folder or drive");
    }
    if !file.contains('.') {
        return None;
    }
    let mut parts = file.rsplit('.');
    let ext = parts.next().unwrap_or("");
    let before = parts.next().unwrap_or("").trim();
    if RUNS.contains(&ext) && LOOKS.contains(&before) && ext != "iso" {
        return Some("a program dressed up as something else");
    }
    if LINKS.contains(&ext) {
        return Some("a shortcut: it can start something or call out");
    }
    if RUNS.contains(&ext) {
        return Some("can run something on your PC");
    }
    None
}

/// "size path" or "size done prio path" lines.
pub fn parse_files(blob: &[u8], skip: usize, with_progress: bool) -> Vec<FileRow> {
    String::from_utf8_lossy(blob)
        .split('\n')
        .skip(skip)
        .filter(|l| !l.is_empty())
        .enumerate()
        .filter_map(|(index, l)| {
            let mut f = l.splitn(if with_progress { 4 } else { 2 }, ' ');
            let size: i64 = f.next()?.parse().ok()?;
            let (done, prio) = if with_progress { (f.next()?.parse().ok()?, f.next()?.parse().ok()?) } else { (0, 4) };
            let raw = f.next()?;
            (size >= 0).then(|| FileRow { index, size, done, prio, danger: danger(raw), path: clean(raw.replace('/', "\\"), 1000) })
        })
        .collect()
}

pub fn parse_info(blob: &[u8]) -> Option<Info> {
    let text = String::from_utf8_lossy(blob);
    let mut l = text.split('\n');
    Some(Info {
        id: l.next()?.to_string(),
        name: clean(l.next()?.to_string(), 300),
        size: l.next()?.parse().ok()?,
        private: l.next()? == "1",
        files: parse_files(blob, 4, false),
    })
}

pub fn parse_trackers(blob: &[u8]) -> Vec<TrackerRow> {
    String::from_utf8_lossy(blob)
        .split('\n')
        .take(500)
        .filter_map(|l| {
            let mut f = l.splitn(4, ' ');
            Some(TrackerRow {
                state: clean(f.next()?.into(), 20),
                people: f.next()?.parse().ok()?,
                host: clean(f.next()?.into(), 200),
                message: clean(f.next()?.into(), 300),
            })
        })
        .collect()
}

pub fn parse_people(blob: &[u8]) -> Vec<PersonRow> {
    String::from_utf8_lossy(blob)
        .split('\n')
        .take(2000)
        .filter_map(|l| {
            let mut f = l.splitn(5, ' ');
            let (ppm, down, up) = (f.next()?.parse().ok()?, f.next()?.parse().ok()?, f.next()?.parse().ok()?);
            let flags = f.next()?;
            Some(PersonRow { ppm, down, up, came_to_us: flags.starts_with('i'), encrypted: flags.contains('e'), app: clean(f.next()?.into(), 60) })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_change_is_seen() {
        let mut v = View::default();
        let seen = v.rev; // the window asked before anything was there
        v.put("a", Row { name: "x".into(), ..Row::default() });
        assert!(seen > 0 && v.rows["a"].rev > seen);
    }

    #[test]
    fn warns_about_the_right_files() {
        for bad in ["a\\movie.mp4.exe", "setup.msi", "x.LNK", "Desktop.ini", "invoice\u{202e}fdp.exe", "a.exe.", "b.scr ", "song.mp3.url", "x.library-ms"] {
            assert!(danger(bad).is_some(), "{bad}");
        }
        for fine in ["movie.mp4", "a\\b\\song.flac", "read me.txt", "exe", "my.exe.files\\a.jpg"] {
            assert!(danger(fine).is_none(), "{fine}");
        }
        assert_eq!(danger("movie.mp4.exe"), Some("a program dressed up as something else"));
    }

    #[test]
    fn file_numbers_survive_fillers() {
        let f = parse_files(b"5 5 4 a\\one.txt\n-1 0 4 .pad\\3\n7 0 0 b two.txt\n", 0, true);
        assert_eq!(f.len(), 2);
        assert_eq!((f[1].index, f[1].size, f[1].prio, f[1].path.as_str()), (2, 7, 0, "b two.txt"));
        let i = parse_info(b"aa\nname\n12\n1\n12 x/y.txt\n").unwrap();
        assert!(i.private && i.files[0].path == "x\\y.txt");
        // Nonsense never crashes it.
        for b in [&b""[..], b"\n\n\n", b"x", b"1 2 3", b"\xff\xfe 1", b"9999999999999999999999 1 1 a"] {
            let _ = (parse_files(b, 0, true), parse_files(b, 4, false), parse_info(b), parse_trackers(b), parse_people(b));
        }
    }
}
