//! The supervisor: watches the VPN, gets the port, checks that it really
//! works, and keeps the boxed worker on the VPN only.
//!
//! After sleep, or when the VPN drops:
//! 1. Windows tells us, and we also look for ourselves every half second.
//! 2. VPN gone: all connections are closed and everything waits.
//! 3. VPN back: get the port, open the connections again, tell trackers and DHT.
//! 4. Check: are we listening on the VPN with the right port (asked from
//!    Windows itself, not only from libtorrent), and does anyone answer?
//! 5. If not: again, then restart the worker. If that fails too, say so plainly.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{BufReader, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::rand;
use crate::search;
use crate::blocklist;
use crate::adapters::{self, Adapter};
use crate::config::{Config, MOST};
use crate::feeds::{self, Feeds, Then};
use crate::log;
use crate::moving;
use crate::natpmp::{self, Proto};
use crate::problem_list::Problem;
use crate::problems::{note, Detail};
use crate::records::{Book, Traffic};
use crate::proto::{clean, read_line, FromWorker, ToWorker, MAX_LINE};
use crate::relocate::{self, Outcome, Plan, Progress, To};
use crate::sandbox::{self, Boxed, ContainerSid};
use crate::sockets::{self, Kind, Where};
use crate::store::{self, Prefs, Unread};
use crate::view::{self, Act, Command, FileRow, Info, Leaving, Light, Reply, Row, Shared, Source};
use crate::{dns, power};

const TICK: Duration = Duration::from_millis(500);
/// Fewer DHT nodes than this means we didn't really join.
const ENOUGH_NODES: i64 = 10;
/// Most bytes of worker messages waiting at once.
const MAX_WAITING: usize = 128 * 1024 * 1024;
/// The worker answers at least once a second. One that says nothing for this
/// long is frozen. A disk that has to wake up first takes maybe 15 seconds.
const FROZEN: Duration = Duration::from_secs(45);
/// So many may be started past the queue: the rest still needs a few places.
const PAST: u32 = MOST - 5;
/// Most log lines a minute that the worker can cause.
const WORKER_LINES: u32 = 120;
/// Statistics and history are written this often.
const BOOK_EVERY: Duration = Duration::from_secs(120);
const RENEW_EVERY: Duration = Duration::from_secs(45);
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
const NO_PORT_GRACE: Duration = Duration::from_secs(30);
#[cfg(test)]
const DHT_BOOTSTRAP: &[(&str, u16)] = &[("one.invalid", 6881), ("two.invalid", 6882), ("three.invalid", 6883), ("four.invalid", 6884)];
#[cfg(not(test))]
const DHT_BOOTSTRAP: &[(&str, u16)] = &[
    ("router.bittorrent.com", 6881),
    ("dht.transmissionbt.com", 6881),
    ("router.utorrent.com", 6881),
    ("dht.libtorrent.org", 25401),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// No usable VPN: nothing is sent, everything waits.
    NoVpn,
    /// VPN there: asking for the port.
    Starting,
    /// Port known or not needed: looking up the DHT's first addresses.
    Naming,
    /// Listening was requested: checking that it really happened.
    Checking,
    /// Working.
    Up,
    /// Recovery failed. Says so, and tries again every minute.
    Failed,
}

struct WorkerConn {
    boxed: Boxed,
    rx: Receiver<(usize, Option<FromWorker>)>,
    /// Bytes of messages waiting for us. The reader pauses above a limit.
    waiting: Arc<AtomicUsize>,
    /// What it's told goes through a thread of its own: a frozen worker doesn't
    /// read, and must never stop us from watching the VPN or from closing.
    lines: Sender<String>,
    unsent: Arc<AtomicUsize>,
    /// Since when it owes us an answer.
    owes: Option<Instant>,
    stuck: bool,
}

impl WorkerConn {
    fn took(&mut self, n: usize, m: Option<FromWorker>) -> Option<FromWorker> {
        self.waiting.fetch_sub(n, Ordering::Relaxed);
        self.owes = None;
        m
    }

    fn frozen(&self) -> bool {
        self.stuck || self.owes.is_some_and(|t| t.elapsed() > FROZEN)
    }
}

/// Counts `key`, but only so many different ones.
fn count(map: &mut BTreeMap<String, u64>, key: String, most: usize) {
    let key = if map.len() >= most && !map.contains_key(&key) { "other".into() } else { key };
    let n = map.entry(key).or_default();
    *n = n.saturating_add(1);
}

/// Places in a "torrent" line after the id (status_line in wall.cpp).
mod at {
    pub const STATE: usize = 0;
    pub const PPM: usize = 1;
    pub const PEOPLE: usize = 2;
    pub const SEEDS: usize = 3;
    pub const DOWN: usize = 4;
    pub const UP: usize = 5;
    pub const DONE: usize = 6;
    pub const SIZE: usize = 7;
    pub const UPLOADED: usize = 8;
    pub const ERROR: usize = 9;
    pub const PLACE: usize = 10;
    pub const PAUSED: usize = 11;
    pub const META: usize = 14;
    /// Seconds since it had everything that was wanted, pauses left out.
    pub const SHARED_FOR: usize = 15;
    pub const KNOWN: usize = 16;
    pub const TOTAL_DOWN: usize = 17;
    pub const TRACKER_OK: usize = 18;
    pub const COUNT: usize = 19;
}

#[derive(Default, Clone)]
struct TorrentInfo {
    /// Our copy of the .torrent, or the .magnet until its files are known.
    file: PathBuf,
    prefs: Prefs,
    name: String,
    error: String,
    n: [i64; at::COUNT],
    /// The worker has told us about it at least once.
    seen: bool,
    /// When it did so last: quiet ones aren't told about again.
    told: Option<Instant>,
    private: bool,
    hosts: Vec<String>,
    /// As the torrent itself says it, not as the user called it.
    own: String,
    /// Its files are on their way to another place.
    moving: Option<Arc<Progress>>,
    /// A move was cut off and its drive isn't there. It mustn't run like this.
    stuck: bool,
    /// Where it was in the queue before it moved.
    back_to: Option<i64>,
    /// It had arrived, but now its files aren't there. It doesn't run like this.
    gone: bool,
    /// The worker lets go of it and gets it again, with what we know now.
    again: bool,
    /// Why its notes can't be read right now. Until they can, nobody knows where its files are:
    /// it stays stopped.
    unread: Option<&'static str>,
    /// A note about it was damaged. It says so until somebody starts it.
    damaged: bool,
    /// How often its look had to wait for another torrent that can't be read.
    waits: u32,
    /// It was in the list before, so half a file with its name is its own.
    known: bool,
    /// When we asked what's in its place, see `look_around`.
    looked: Option<Instant>,
}

impl TorrentInfo {
    fn complete(&self) -> bool {
        self.seen && !self.again && self.n[at::META] == 1 && self.n[at::PPM] == 1_000_000
    }

    /// It mustn't run now, whatever the user wants.
    fn held(&self) -> bool {
        self.stuck || self.gone || self.unread.is_some()
    }

    /// Its files are known and the user hasn't chosen yet: nothing may be fetched.
    fn waits_for_choice(&self) -> bool {
        self.prefs.choose > 0 && is_torrent(&self.file)
    }

    /// New, and stopped before it wrote anything (store::LOOK).
    fn waits_for_a_look(&self) -> bool {
        self.prefs.look && self.seen && !self.again && self.n[at::META] == 1 && self.n[at::PAUSED] == 1 && matches!(self.n[at::STATE], 3..=5)
    }

    fn state(&self) -> &'static str {
        let n = &self.n;
        if self.moving.is_some() {
            return "moving";
        }
        if self.held() {
            return "error";
        }
        if !self.seen || self.again {
            return "checking";
        }
        if self.damaged && !self.error.is_empty() {
            return "error";
        }
        if self.waits_for_choice() && n[at::ERROR] == 0 && self.error.is_empty() {
            return "choose";
        }
        if self.prefs.paused && n[at::ERROR] == 0 {
            return if self.complete() { "done" } else { "paused" };
        }
        if n[at::ERROR] == 1 || !self.error.is_empty() {
            return "error";
        }
        if n[at::PAUSED] == 1 {
            return "queued";
        }
        match n[at::STATE] {
            1 | 7 => "checking",
            _ if n[at::META] == 0 => "asking",
            // 4 = everything that was wanted, 5 = everything there is
            _ if self.complete() || matches!(n[at::STATE], 4 | 5) => "sharing",
            _ => "downloading",
        }
    }

    fn counting(&self) -> bool {
        self.complete() && self.n[at::PAUSED] == 0 && !self.prefs.paused
    }

    /// Seconds, also right for one that has been quiet for a while.
    fn shared_for(&self) -> i64 {
        let since = if self.counting() { self.told.map_or(0, |t| t.elapsed().as_secs() as i64) } else { 0 };
        self.n[at::SHARED_FOR].clamp(0, u32::MAX as i64) + since
    }

    fn row(&self) -> Row {
        let n = &self.n;
        let name = if self.name.is_empty() { self.file.file_stem().unwrap_or_default().to_string_lossy().into_owned() } else { self.name.clone() };
        Row {
            rev: 0,
            name,
            state: self.state(),
            error: self.error.clone(),
            ppm: self.moving.as_ref().map_or(n[at::PPM].clamp(0, 1_000_000), |p| p.ppm()),
            people: n[at::PEOPLE],
            seeds: n[at::SEEDS],
            known: n[at::KNOWN],
            down: if self.moving.is_some() { 0 } else { n[at::DOWN] },
            up: if self.moving.is_some() { 0 } else { n[at::UP] },
            done: n[at::DONE],
            size: n[at::SIZE],
            uploaded: n[at::UPLOADED],
            place: n[at::PLACE],
            added: self.prefs.added,
            in_order: self.prefs.in_order,
            forced: self.prefs.forced,
            has_files: n[at::META] == 1,
            folder: self.prefs.folder.clone(),
            labels: self.prefs.labels.clone(),
            hosts: self.hosts.clone(),
            tracker_ok: n[at::TRACKER_OK] == 1,
            private: self.private,
            finished: self.prefs.finished,
            created: self.prefs.created,
            shared_for: if self.counting() { self.shared_for() - crate::unix_now() as i64 } else { self.shared_for() },
        }
    }
}

enum Asker {
    Files(Reply<Vec<FileRow>>),
    Trackers(Reply<Vec<view::TrackerRow>>),
    People(Reply<Vec<view::PersonRow>>),
    /// We ask ourselves, before moving the files to the Recycle Bin.
    Remove,
    /// The same, before moving them to another folder.
    Move,
    /// The same, before a new one writes into files that were there already.
    Look,
}

/// One torrent on its way to another place (relocate.rs).
struct Moving {
    id: String,
    to: To,
    step: Step,
    since: Instant,
    progress: Arc<Progress>,
}

enum Step {
    /// The box is asked for the files.
    Asking,
    Planning(Receiver<Result<Plan, String>>),
    /// It saves how far it is, one last time.
    Saving(Plan),
    /// It lets go of the files.
    LettingGo(Plan),
    Going(Arc<Plan>, Receiver<Outcome>),
}

const WAS_STOPPED: &str = "That was stopped.";
const CUT_OFF: &str = "It was being moved when Honryuu was cut off, and its drive isn't there. Connect it, then close Honryuu and open it again.";
const GONE: &str = "Its files aren't there any more. Connect their drive and press Start. To download them again, choose “Check its files again”.";

struct Ask {
    id: String,
    what: &'static str,
    since: Instant,
    to: Asker,
}

/// How many run at the same time. Ones nobody is asking for don't take up a
/// place, but there's a lid on everything together. `past`: how many were
/// started past the queue. libtorrent doesn't count those.
///
/// The lid is always the most torrents there can be, never less: slow and dead
/// ones count against it, so with fewer places (say 1 download, 0 sharing) dead
/// downloads at the front would take them all and hold up live ones behind.
pub fn queue(c: &Config, past: u32) -> String {
    let (d, s) = (c.active_downloads.clamp(1, MOST), c.active_seeds.min(MOST));
    format!(
        "active_downloads={d}\n\
         active_seeds={s}\n\
         active_limit={}\n\
         active_checking=1\n\
         dont_count_slow_torrents=true\n\
         auto_manage_interval=10\n",
        MOST.saturating_sub(past)
    )
}

fn local_day_minute() -> (u32, u32) {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    (t.wDayOfWeek as u32, t.wHour as u32 * 60 + t.wMinute as u32)
}

/// The download part belongs to another version of Honryuu.
const OTHER_VERSION: &str = "worker of another version";

const BUSY: &str = "Honryuu's note about it can't be read right now, so it's stopped. Another program may be using it. It goes on by itself once the note can be read.";
const DAMAGED: &str = "Honryuu's note about it was damaged, so it's stopped. Check its folder, its name and its files, then press Start. A copy of the old note is kept.";

/// What couldn't be read about the torrents in our folder.
#[derive(Default)]
struct Unreadable {
    /// The .torrent itself, and its place in the queue: tried again.
    later: HashMap<PathBuf, Option<i64>>,
    /// Places of those that could be read after all, until the worker has them.
    places: HashMap<PathBuf, i64>,
    /// Not taken by the download part: it never uses any files.
    refused: HashSet<PathBuf>,
    /// Its notes: stopped until they can be read.
    held: HashSet<PathBuf>,
    damaged: HashSet<PathBuf>,
    /// Damaged notes that couldn't be put aside, and when that was tried.
    stubborn: HashMap<PathBuf, Instant>,
    tried: Option<Instant>,
}

/// The answer while the download part is (again) starting.
pub const NOT_YET: &str = "The download part isn't running yet. Try again in a moment.";

/// Lets the box use more folders or files, for torrents that moved in. The
/// caller has checked them. Written down first, so it can be taken back one day.
pub fn grant_more(home: &Path, places: &[PathBuf]) -> Result<(), String> {
    note_places(home, places)?;
    let sid = ContainerSid::get()?;
    places.iter().try_for_each(|p| sandbox::grant(p, &sid, sandbox::Access::Modify))
}

/// What the box got that way. The download folder isn't in it.
pub fn box_places(home: &Path) -> Vec<PathBuf> {
    fs::read_to_string(home.join("box-folders.txt")).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect()
}

pub fn note_places(home: &Path, places: &[PathBuf]) -> Result<(), String> {
    let list = home.join("box-folders.txt");
    let mut text = fs::read_to_string(&list).unwrap_or_default();
    let known: HashSet<String> = text.lines().map(str::to_lowercase).collect();
    let new: Vec<_> = places.iter().map(|p| p.to_string_lossy()).filter(|p| !known.contains(&p.to_lowercase())).collect();
    if !new.is_empty() {
        new.iter().for_each(|p| text += &format!("{p}\n"));
        if !store::write_whole(&list, text.as_bytes()) {
            return Err("can't write the list of folders".into());
        }
    }
    Ok(())
}

/// Where the uninstaller took the rights back. If Honryuu comes back, so do they.
const AGAIN: &str = "box-again.txt";

/// Takes back every right the box ever got on the user's folders, for the uninstaller. Returns the
/// places that couldn't be reached, for example on a drive that isn't connected.
///
/// The list for a Honryuu that comes back is written first, and what says "the box has its rights" goes
/// before the first right does. So whenever this is cut off, the next start puts everything in order.
pub fn take_back(home: &Path, download_dir: Option<&Path>, for_good: bool, at: &dyn Fn(f32)) -> Result<Vec<PathBuf>, String> {
    let (sid, marker) = (ContainerSid::known()?, home.join("box-granted.txt"));
    let lines = |f: &Path| fs::read_to_string(f).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect::<Vec<_>>();
    let granted = lines(&marker); // the program's own folder, then the download folder
    let again = lines(&home.join(AGAIN));
    // An earlier download folder is in no list, but the torrents that are still in there know it.
    let of_torrents = fs::read_dir(home.join("torrents")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "conf"));
    let of_torrents = of_torrents.filter_map(|e| fs::read_to_string(e.path()).ok()?.lines().find_map(|l| l.strip_prefix("folder=").map(PathBuf::from)));
    let mut seen = HashSet::new();
    let all = box_places(home).into_iter().chain(again.iter().cloned()).chain(granted.iter().cloned()).chain(download_dir.map(PathBuf::from)).chain(of_torrents);
    // The box got the two usual ones even if they lie behind a link. Only its own rights change there,
    // so following it does no harm.
    let mut known = HashSet::new();
    let mut real = |p: PathBuf| {
        let usual = granted.contains(&p) || download_dir == Some(p.as_path());
        if !usual || store::on_the_network(&p.to_string_lossy()) || crate::moving::no_links(&p, &mut known) {
            return p;
        }
        fs::canonicalize(&p).ok().and_then(|r| r.to_string_lossy().strip_prefix(r"\\?\").filter(|r| !r.starts_with("UNC")).map(PathBuf::from)).unwrap_or(p)
    };
    let all: Vec<PathBuf> = all.map(&mut real).filter(|p| p.is_absolute() && seen.insert(p.to_string_lossy().to_lowercase())).collect();

    let (mut mine, mut missed, mut known) = (Vec::new(), Vec::new(), HashSet::new());
    for p in all {
        // Never asked of a folder on the network: the box gets none there, and asking would go past the VPN.
        let there = !store::on_the_network(&p.to_string_lossy()) && crate::moving::no_links(&p, &mut known);
        match if there { sandbox::has_own(&p, &sid) } else { Err(String::new()) } {
            Ok(true) => mine.push(p),
            Ok(false) => {}
            // Deleted or moved since: nothing to take back, as long as its drive is here.
            Err(_) if there && p.ancestors().last().is_some_and(Path::is_dir) && fs::symlink_metadata(&p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) => {}
            Err(_) => missed.push(p),
        }
    }
    // Only what the box really had comes back one day. The two it gets at every first start needn't be in there.
    let two: Vec<PathBuf> = granted.first().cloned().into_iter().chain(download_dir.map(PathBuf::from)).map(&mut real).collect();
    let usual = |p: &PathBuf| two.contains(p);
    let mut back: Vec<&PathBuf> = again.iter().collect();
    back.extend(mine.iter().chain(&missed).filter(|p| !usual(p) && !again.contains(p)));
    let text: String = back.iter().map(|p| format!("{}\n", p.display())).collect();
    if !text.is_empty() && !store::write_whole(&home.join(AGAIN), text.as_bytes()) && !for_good {
        return Err("The list of folders couldn't be written. Check that the disk isn't full, then try again.".into());
    }
    if let Err(e) = fs::remove_file(&marker) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Honryuu's own folder can't be changed. Restart the PC and try again. ({e})"));
        }
    }
    let n = mine.len();
    for (i, p) in mine.into_iter().enumerate() {
        if sandbox::revoke(&p, &sid).is_err() {
            missed.push(p);
        }
        at((i + 1) as f32 / n as f32);
    }
    Ok(missed)
}

/// Honryuu was installed where it wasn't before. The box needs its rights on the new folder, and no
/// longer on the one it was started from last. A copy that's still used there gets them back by itself.
pub fn new_place(home: &Path, now: &Path) {
    let marker = home.join("box-granted.txt");
    let before = fs::read_to_string(&marker).ok().and_then(|m| m.lines().next().map(PathBuf::from));
    if let (Some(b), Ok(sid)) = (before, ContainerSid::known()) {
        if b != now && b.is_absolute() && !store::on_the_network(&b.to_string_lossy()) && crate::moving::no_links(&b, &mut HashSet::new()) {
            let _ = sandbox::revoke(&b, &sid);
        }
    }
    let _ = fs::remove_file(marker);
}

/// After Honryuu was removed and installed again. Looks at every place anew: much can have happened
/// in between. What isn't there right now stays on the list for the next start.
fn grant_again(home: &Path, sid: &ContainerSid) {
    let list = home.join(AGAIN);
    let Ok(text) = fs::read_to_string(&list) else { return };
    let mut known = HashSet::new();
    let mut fine = |p: &Path| {
        !store::on_the_network(&p.to_string_lossy())
            && crate::moving::no_links(p, &mut known)
            // A torrent's own file may also lie in "Downloads": the box only gets the file.
            && match store::folder_check(p) { Ok(()) => true, Err(store::NotOk::Shared | store::NotOk::Drive) => p.is_file(), Err(_) => false }
    };
    let left: String = text.lines().filter(|l| !l.is_empty() && !(fine(Path::new(l)) && sandbox::grant(Path::new(l), sid, sandbox::Access::Modify).is_ok())).map(|l| format!("{l}\n")).collect();
    if left.is_empty() {
        let _ = fs::remove_file(&list);
    } else if left != text {
        store::write_whole(&list, left.as_bytes());
    }
}

/// Lets the box use its own program folder and the download folder.
pub fn grant_box(home: &Path, cfg: &Config, exe: &Path) -> Result<(), String> {
    if home.join(AGAIN).exists() {
        grant_again(home, &ContainerSid::get()?);
    }
    let marker = home.join("box-granted.txt");
    let own = exe.parent().ok_or("no program folder")?;
    let want = format!("{}\n{}\n", own.display(), cfg.download_dir.display());
    if cfg.download_dir.is_dir() && fs::read_to_string(&marker).ok().as_deref() == Some(want.as_str()) {
        return Ok(());
    }
    // Another download folder than before: the box keeps its right on the old one, for the torrents
    // that are still in there. So that one has to be on the list.
    if let Some(old) = fs::read_to_string(&marker).ok().and_then(|m| m.lines().nth(1).map(PathBuf::from)) {
        if old != cfg.download_dir {
            note_places(home, &[old])?;
        }
    }
    let sid = ContainerSid::get()?;
    fs::create_dir_all(&cfg.download_dir).map_err(|e| e.to_string())?;
    sandbox::grant(own, &sid, sandbox::Access::ReadExecute)?;
    sandbox::grant(&cfg.download_dir, &sid, sandbox::Access::Modify)?;
    fs::write(&marker, want).map_err(|e| e.to_string())
}

/// Something asked over the VPN in a thread of its own: a server that's slow or never answers must not hold up the
/// window's clicks. Its connections are bound to the VPN. When this goes, the thread sends nothing more and ends within
/// a moment, and what it still hears reaches nobody.
struct Aside<T> {
    /// The VPN as it was, who is asked there and our own port: an answer only counts for these.
    on: Adapter,
    to: (Ipv4Addr, u16),
    since: Instant,
    answer: Receiver<T>,
    thread: std::thread::JoinHandle<()>,
    told: bool,
    enough: Leaving,
}

type PortAsk = Aside<Result<PortAnswer, natpmp::Error>>;
type NamesAsk = Aside<Names>;

struct PortAnswer {
    udp: natpmp::Mapping,
    tcp: natpmp::Mapping,
    /// Only for tests.
    seen: Option<Ipv4Addr>,
}

/// The DHT's first addresses, and what went wrong on the way.
#[derive(Default)]
struct Names {
    nodes: Vec<String>,
    failed: Vec<String>,
}

/// Set as long as a thread asks, so that there's never a second one.
struct Busy(Arc<AtomicBool>);
impl Busy {
    fn new(flag: &Arc<AtomicBool>) -> Option<Busy> {
        (!flag.swap(true, Ordering::SeqCst)).then(|| Busy(flag.clone()))
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl<T: Send + 'static> Aside<T> {
    /// `ask` gets the VPN's address and adapter, and what tells it to stop.
    fn new(what: &str, on: &Adapter, to: (Ipv4Addr, u16), busy: Busy, ask: impl FnOnce(Ipv4Addr, u32, &Leaving) -> T + Send + 'static) -> std::io::Result<Aside<T>> {
        let (tx, answer) = mpsc::channel();
        let enough = Leaving::default();
        let stop = enough.clone();
        let (local, if_index) = (on.ipv4[0], on.if_index);
        let thread = std::thread::Builder::new().name(what.into()).spawn(move || {
            let _busy = busy;
            let _ = tx.send(ask(local, if_index, &stop));
        })?;
        Ok(Aside { on: on.clone(), to, since: Instant::now(), answer, thread, told: false, enough })
    }
}

impl<T> Aside<T> {
    /// Whether an answer still counts. An old one doesn't: a port could be somebody else's by now.
    fn fits(&self, a: &Adapter, to: (Ipv4Addr, u16)) -> bool {
        Supervisor::same_route(&self.on, a) && self.to == to && self.since.elapsed() < RENEW_EVERY
    }

    /// True once, so that nobody waits for the next look at everything.
    fn just_answered(&mut self) -> bool {
        !self.told && self.thread.is_finished() && {
            self.told = true;
            true
        }
    }
}

impl<T> Drop for Aside<T> {
    fn drop(&mut self) {
        self.enough.say(false);
    }
}

fn ask_port(local: Ipv4Addr, if_index: u32, gw: Ipv4Addr, port: u16, test_endpoint: bool, stop: &Leaving) -> Result<PortAnswer, natpmp::Error> {
    let sock = natpmp::vpn_udp_socket(local, if_index).map_err(natpmp::Error::Socket)?;
    let udp = natpmp::map(&sock, gw, Proto::Udp, port, stop)?;
    let tcp = natpmp::map(&sock, gw, Proto::Tcp, port, stop)?;
    let seen = if test_endpoint { natpmp::public_address(&sock, gw, stop).ok() } else { None };
    Ok(PortAnswer { udp, tcp, seen })
}

fn ask_names(local: Ipv4Addr, if_index: u32, server: Ipv4Addr, stop: &Leaving) -> Names {
    let mut n = Names::default();
    let asked = Instant::now();
    for (name, port) in DHT_BOOTSTRAP {
        match dns::resolve(name, server, local, if_index, stop) {
            Ok(ips) => n.nodes.extend(ips.iter().take(2).map(|ip| format!("{ip}:{port}"))),
            Err(e) => {
                n.failed.push(e);
                // A name server that's silent is silent for the others too.
                if stop.asked() || asked.elapsed() > Duration::from_secs(5) {
                    break;
                }
            }
        }
    }
    n
}

pub struct Supervisor {
    home: PathBuf,
    cfg: Config,
    exe: PathBuf,
    sid: ContainerSid,
    test_endpoint: bool,

    worker: Option<WorkerConn>,
    worker_starts: Vec<Instant>,

    state: State,
    state_since: Instant,
    check_attempt: u32,
    /// The port we listen on here. `port` is the one the outside world sees.
    /// Never Proton's own number: those lie where Windows hands out ports to
    /// any program, so somebody can take it while we sleep.
    local_port: u16,
    saved_port: u16,
    listen_failed: bool,
    vpn: Option<Adapter>,
    /// The chosen VPN is gone, and one that looks just like it is on: it waits until the person chooses again.
    vpn_replaced: bool,
    known_vpn_addrs: HashSet<IpAddr>,

    port: Option<u16>,
    natpmp_epoch: Option<u32>,
    port_ask: Option<PortAsk>,
    port_busy: Arc<AtomicBool>,
    names_ask: Option<NamesAsk>,
    names_busy: Arc<AtomicBool>,
    /// The VPN as a test wants it, there or gone.
    #[cfg(test)]
    made_up: Option<Option<Adapter>>,
    /// How often in a row we got no port.
    no_ports: u32,
    /// How often everything's progress was saved.
    saves: u32,
    last_renew: Instant,
    renewals: u64,
    renew_failures: u32,
    port_error_logged: bool,

    bootstrap: String,
    bootstrap_at: Option<Instant>,

    listen_tcp: Option<(IpAddr, u16)>,
    listen_utp: Option<(IpAddr, u16)>,
    last_answer: Option<Instant>,
    answer_restarts: u32,

    dht_nodes: i64,
    /// When we last joined the DHT.
    dht_at: Instant,
    incoming: u64,
    incoming_by: BTreeMap<String, u64>,
    /// Drives that didn't keep the mark "from the internet", said once each.
    unmarked: HashSet<String>,
    /// Why connections ended, counted. Reasons only, no addresses.
    ends: BTreeMap<String, u64>,
    outside_total: u64,
    torrents: BTreeMap<String, TorrentInfo>,
    added_files: HashSet<PathBuf>,
    unread: Unreadable,
    /// Changed since the window last heard.
    changed: BTreeSet<String>,
    window: Option<Receiver<Command>>,
    view: Shared,
    token: u32,
    /// At the end: whether it starts past the queue, and whether its files are gone.
    adding: HashMap<u32, (PathBuf, Option<Reply<String>>, bool, bool)>,
    /// How many run past the queue, as the worker knows it.
    past: u32,
    inspecting: HashMap<u32, Reply<Info>>,
    making: Option<(u32, Arc<AtomicU64>, Reply<Vec<u8>>)>,
    asks: Vec<Ask>,
    /// Waits for libtorrent to let go of the files.
    to_bin: HashMap<String, (Instant, Vec<PathBuf>)>,
    /// Waiting to be moved, the one that's on its way, and how many arrived.
    to_move: VecDeque<(String, To)>,
    moving: Option<Moving>,
    moved: Vec<String>,
    slow: bool,
    book: Option<Book>,
    writer: store::Writer,
    /// What the worker had counted last time.
    counted: (Instant, [u64; 10]),
    last_book: Instant,
    last_complaint: Instant,
    last_tick: Instant,
    last_resume_at: Instant,
    /// Log lines the worker caused in this minute.
    lines: u32,
    lines_since: Instant,

    power_counts: (u32, u32),
    asleep_ms: u64,
    /// Windows said "going to sleep" and no wake was handled since.
    sleep_announced: bool,
    sleep_at: Instant,
    wake: Option<WakeRecord>,
    wakes_done: u32,

    last_report: Instant,
    last_resume_save: Instant,
    last_heartbeat: Instant,
    last_scan: Instant,
    last_failed_try: Instant,
    leaving: Leaving,
    /// Every torrent in our folder was given to the worker once.
    scanned: bool,
    /// Feeds and their rules. The box reads them; everything it says is checked again.
    feeds: Feeds,
    /// What the box is reading for us, by token.
    fetches: HashMap<u32, Fetching>,
    /// Found ones on their way into the list: which, the answer, and whether they start by themselves.
    feed_adds: Vec<(u64, Receiver<Result<String, String>>, bool)>,
    searching: Option<Searching>,
    search_n: u32,
    /// What sources on this PC answered (search.rs, local_get), by token.
    here_tx: Sender<(u32, Result<search::Local, String>)>,
    here_rx: Receiver<(u32, Result<search::Local, String>)>,
    here_jobs: HashMap<u32, HereJob>,
    /// What the window was last shown of the feeds.
    feeds_shown: (u64, &'static str),
    feeds_rev: u64,
    /// The box knows the VPN's name server and address: only then can it read feeds.
    names_told: bool,
}

/// What a reading by the box was for.
enum Fetching {
    /// A search (its number), the source's place in it, and its origin if it's on this PC.
    Search(u32, usize, Option<String>),
    /// A search result's .torrent.
    Get(Reply<search::Got>),
    Feed(u32),
    /// A found one's .torrent; whether it may start by itself.
    Torrent(u64, bool),
}

struct Searching {
    n: u32,
    names: Vec<String>,
    answers: Vec<Option<Result<Vec<crate::feedxml::Entry>, String>>>,
    until: Instant,
    reply: Reply<Vec<search::Answer>>,
}

enum HereJob {
    Search(u32, usize, String),
    Get(Reply<search::Got>),
}

struct WakeRecord {
    n: u32,
    at: Instant,
    slept_s: u64,
    port_before: Option<u16>,
    outside_before: u64,
    vpn_gone_seen: bool,
    /// When it last came back. Cleared if it drops again.
    up_at: Option<Instant>,
    /// How often it came back and dropped again after this wake.
    drops: u32,
    /// Bytes on disk at the wake, to see that data really flows again.
    done_before: i64,
}

fn ago(t: Instant) -> String {
    format!("{:.1}s", t.elapsed().as_secs_f32())
}

impl Supervisor {
    pub fn new(home: PathBuf, cfg: Config, exe: PathBuf, test_endpoint: bool, first_port: Option<u16>) -> Result<Supervisor, String> {
        let sid = ContainerSid::get()?;
        let now = Instant::now();
        let old = now.checked_sub(Duration::from_secs(3600)).unwrap_or(now);
        let feeds = Feeds::open(&home);
        let (here_tx, here_rx) = mpsc::channel();
        let saved_port = fs::read_to_string(home.join("port.txt")).ok().and_then(|t| t.trim().parse().ok()).filter(|p| *p >= 20_000).unwrap_or(0);
        Ok(Supervisor {
            home,
            cfg,
            exe,
            sid,
            test_endpoint,
            worker: None,
            worker_starts: Vec::new(),
            state: State::NoVpn,
            state_since: now,
            check_attempt: 1,
            local_port: first_port.unwrap_or_else(|| if saved_port > 0 { saved_port } else { rand::local_port() }),
            saved_port,
            listen_failed: false,
            vpn: None,
            vpn_replaced: false,
            known_vpn_addrs: HashSet::new(),
            port: None,
            natpmp_epoch: None,
            port_ask: None,
            port_busy: Arc::default(),
            names_ask: None,
            names_busy: Arc::default(),
            #[cfg(test)]
            made_up: None,
            no_ports: 0,
            saves: 0,
            last_renew: old,
            renewals: 0,
            renew_failures: 0,
            port_error_logged: false,
            bootstrap: String::new(),
            bootstrap_at: None,
            listen_tcp: None,
            listen_utp: None,
            last_answer: None,
            answer_restarts: 0,
            dht_nodes: 0,
            dht_at: now,
            incoming: 0,
            incoming_by: BTreeMap::new(),
            unmarked: HashSet::new(),
            ends: BTreeMap::new(),
            outside_total: 0,
            torrents: BTreeMap::new(),
            added_files: HashSet::new(),
            unread: Unreadable::default(),
            changed: BTreeSet::new(),
            window: None,
            view: Shared::default(),
            token: 0,
            adding: HashMap::new(),
            past: 0,
            inspecting: HashMap::new(),
            making: None,
            asks: Vec::new(),
            to_bin: HashMap::new(),
            to_move: VecDeque::new(),
            moving: None,
            moved: Vec::new(),
            slow: false,
            book: None,
            writer: store::Writer::new(),
            counted: (now, [0; 10]),
            last_book: now,
            last_complaint: old,
            last_tick: old,
            last_resume_at: old,
            lines: 0,
            lines_since: now,
            power_counts: power::counts(),
            asleep_ms: power::asleep_ms(),
            sleep_announced: false,
            sleep_at: now,
            wake: None,
            wakes_done: 0,
            last_report: old,
            last_resume_save: now,
            last_heartbeat: old,
            last_scan: old,
            last_failed_try: old,
            leaving: Leaving::default(),
            scanned: false,
            feeds,
            fetches: HashMap::new(),
            feed_adds: Vec::new(),
            searching: None,
            search_n: 0,
            here_tx,
            here_rx,
            here_jobs: HashMap::new(),
            feeds_shown: (0, ""),
            feeds_rev: 0,
            names_told: false,
        })
    }

    /// With a window: it sends commands and reads `view`.
    pub fn connect(&mut self, window: Receiver<Command>, view: Shared, book: Book, leaving: Leaving) {
        self.leaving = leaving;
        self.window = Some(window);
        self.view = view;
        self.book = Some(book);
    }

    fn torrents_dir(&self) -> PathBuf {
        self.home.join("torrents")
    }

    // ---------- the worker ----------

    fn settings(&self, listen: bool) -> String {
        let guid = tied_to(&self.cfg, self.vpn.as_ref());
        let listen_if = if listen { format!("{guid}:{}", self.local_port) } else { String::new() };
        // What trackers and the DHT are told. 0 = the port we listen on.
        let announce = self.port.filter(|p| *p != self.local_port).unwrap_or(0);
        // alert categories: error, peer (incoming only is used), storage, tracker, connect, status, dht
        let alerts = 0x1 | 0x2 | 0x8 | 0x10 | 0x20 | 0x40 | 0x100 | 0x400;
        format!(
            "listen_interfaces={listen_if}\n\
             outgoing_interfaces={guid}\n\
             announce_port={announce}\n\
             listen_system_port_fallback=false\n\
             max_retry_port_bind=0\n\
             enable_upnp=false\n\
             enable_natpmp=false\n\
             enable_lsd=false\n\
             enable_dht=false\n\
             dht_bootstrap_nodes={boot}\n\
             dht_restrict_routing_ips=true\n\
             dht_privacy_lookups=true\n\
             anonymous_mode=true\n\
             user_agent=\n\
             handshake_client_version=\n\
             ssrf_mitigation=true\n\
             no_connect_privileged_ports=true\n\
             allow_idna=false\n\
             validate_https_trackers=true\n\
             enable_ip_notifier=true\n\
             allowed_enc_level=3\n\
             prefer_rc4=true\n\
             alert_queue_size=100000\n\
             alert_mask={alerts}\n{live}",
            boot = self.bootstrap,
            live = self.live_settings(),
        )
    }

    /// The settings that can change while everything runs.
    fn live_settings(&self) -> String {
        // libtorrent: 0 = encryption required, 1 = allowed, 2 = never.
        let enc = if self.cfg.require_encryption { 0 } else { 1 };
        let c = &self.cfg;
        let (down, up) = if self.slow { (c.slow_down, c.slow_up) } else { (c.down_limit, c.up_limit) };
        let bytes = |k: u32| k.min(2_000_000) * 1024;
        format!(
            "in_enc_policy={enc}\n\
             out_enc_policy={enc}\n\
             download_rate_limit={}\n\
             upload_rate_limit={}\n\
             honryuu_pex={}\n{}",
            bytes(down),
            bytes(up),
            u8::from(c.pex),
            queue(c, self.past),
        )
    }

    /// Joins the DHT (the network people are found through). Only once we are
    /// listening: libtorrent gives a newly opened connection an empty DHT that
    /// never fills up, so it has to start from scratch every time.
    fn join_dht(&mut self) {
        if !self.cfg.dht {
            return;
        }
        self.dht_nodes = 0;
        self.dht_at = Instant::now();
        self.send(ToWorker::Settings("enable_dht=false\n".into()));
        self.send(ToWorker::Settings("enable_dht=true\n".into()));
    }

    fn enough_found(&self) -> bool {
        !self.cfg.dht || self.dht_nodes >= ENOUGH_NODES
    }

    fn send(&mut self, m: ToWorker) {
        let Some(w) = self.worker.as_mut() else { return };
        // Thousands of torrents at the start: let it catch up, so that they
        // don't all lie in the memory.
        let start = Instant::now();
        while !w.stuck && w.unsent.load(Ordering::Relaxed) > MAX_WAITING {
            if self.leaving.asked() {
                return;
            }
            w.stuck = start.elapsed() > Duration::from_secs(10);
            std::thread::sleep(Duration::from_millis(5));
        }
        if w.stuck {
            return;
        }
        if matches!(m, ToWorker::Report) {
            w.owes.get_or_insert_with(Instant::now);
        }
        let line = m.encode();
        w.unsent.fetch_add(line.len(), Ordering::Relaxed);
        if w.lines.send(line).is_err() {
            log!("worker: can't reach it any more");
        }
    }

    /// Waits for a particular kind of reply during startup, handling others.
    fn wait_for(&mut self, what: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.leaving.asked() {
                return Err("closing".into());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!("worker didn't say '{what}' in time"));
            }
            let msg = match self.worker.as_mut() {
                Some(w) => w.rx.recv_timeout(left.min(Duration::from_millis(100))).map(|(n, m)| w.took(n, m)),
                None => return Err("no worker".into()),
            };
            match msg {
                Ok(Some(FromWorker::Ready(v))) if what == "ready" => {
                    // After a half-done update or an antivirus' restore, one of the two can be older.
                    return if v == env!("CARGO_PKG_VERSION") { Ok(()) } else { Err(format!("{OTHER_VERSION} ({v:?})")) };
                }
                Ok(Some(FromWorker::Started)) if what == "started" => return Ok(()),
                Ok(Some(FromWorker::Error(e))) => return Err(e),
                Ok(Some(m)) => self.handle(m),
                Ok(None) => return Err("worker ended".into()),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err("worker ended".into()),
            }
        }
    }

    /// The user's block list, as Honryuu keeps it (`blocklist.rs`), or none.
    fn send_block_list(&mut self) {
        let l = blocklist::load(&self.home).unwrap_or_default();
        if l.ranges() > 0 {
            log!("block list: {} ranges", l.ranges());
        }
        self.send(ToWorker::BlockList(if l.ranges() > 0 { blocklist::encode(&l) } else { Vec::new() }));
    }

    /// Whoever waits for an answer from a worker that's gone gets none.
    fn forget_questions(&mut self) {
        // Without it nobody looks at the VPN until it's back, so nothing is asked there meanwhile.
        self.port_ask = None;
        self.names_ask = None;
        self.adding.clear();
        self.past = self.past_queue(Path::new(""));
        self.inspecting.clear();
        if let Some((_, _, reply)) = self.making.take() {
            let _ = reply.send(Err("The download part stopped meanwhile. Try again.".into()));
        }
        let asks = std::mem::take(&mut self.asks);
        self.not_removed(&asks);
        self.fetches.clear();
        self.feeds.forget_busy();
        self.names_told = false;
    }

    fn start_worker(&mut self) -> Result<(), String> {
        // Nothing is shared without one, so that time doesn't count.
        self.torrents.values_mut().for_each(|t| t.told = None);
        self.forget_questions();
        self.counted = (Instant::now(), [0; 10]);
        // Never more than 5 starts in 10 minutes.
        self.worker_starts.retain(|t| t.elapsed() < Duration::from_secs(600));
        if self.worker_starts.len() >= 5 {
            return Err("worker keeps failing: waiting before the next try".into());
        }
        self.worker_starts.push(Instant::now());
        let stderr = log::worker_errors(&self.home).map_err(|e| e.to_string())?;
        let mut boxed = sandbox::spawn(&self.exe, &self.cfg.download_dir, &self.sid, stderr, sandbox::mitigations())?;
        let output = boxed.output.take().ok_or("no output pipe")?;
        let mut input = boxed.input.take().ok_or("no input pipe")?;
        let (lines, to_write) = mpsc::channel::<String>();
        let unsent = Arc::new(AtomicUsize::new(0));
        let left = unsent.clone();
        // Ends when the worker is gone or nobody has anything to say any more.
        std::thread::spawn(move || {
            for l in to_write {
                if writeln!(input, "{l}").and_then(|_| input.flush()).is_err() {
                    return;
                }
                left.fetch_sub(l.len(), Ordering::Relaxed);
            }
        });
        // Both the number and the size of waiting messages are limited, so a
        // worker that talks without end only fills its own pipe.
        let (tx, rx) = mpsc::sync_channel(4096);
        let waiting = Arc::new(AtomicUsize::new(0));
        let queued = waiting.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(output);
            loop {
                match read_line(&mut r, MAX_LINE) {
                    Ok(Some(l)) => {
                        if let Some(m) = FromWorker::decode(&l) {
                            while queued.load(Ordering::Relaxed) > MAX_WAITING {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            queued.fetch_add(l.len(), Ordering::Relaxed);
                            if tx.send((l.len(), Some(m))).is_err() {
                                return;
                            }
                        }
                        // Unreadable lines are dropped: the worker isn't trusted.
                    }
                    _ => {
                        let _ = tx.send((0, None));
                        return;
                    }
                }
            }
        });
        log!("worker: started in its box (process {})", boxed.pid);
        self.worker = Some(WorkerConn { boxed, rx, waiting, lines, unsent, owes: None, stuck: false });
        self.wait_for("ready", Duration::from_secs(15))?;
        // Start libtorrent with listening off and paused: nothing goes out yet.
        if self.test_endpoint {
            // Our own test helper comes back through the VPN with the gateway
            // as its sender, so that one address must get past the filter.
            let gw = adapters::find(&self.cfg.vpn).map(|a| self.gateway(&a)).unwrap_or(Ipv4Addr::new(10, 2, 0, 1));
            log!("TEST RUN: the filter for private addresses lets the VPN's own gateway through");
            self.send(ToWorker::TestAllow(gw));
        }
        let s = self.settings(false);
        self.send(ToWorker::Settings(s));
        self.wait_for("started", Duration::from_secs(15))?;
        self.send_block_list();
        self.send(ToWorker::Pause);
        self.added_files.clear();
        self.unread = Unreadable { damaged: std::mem::take(&mut self.unread.damaged), ..Unreadable::default() };
        // It reads what may only just have been changed.
        self.save_files(Duration::from_secs(60), Duration::ZERO);
        self.scan_torrents();
        Ok(())
    }

    fn stop_worker(&mut self, why: &str) {
        if let Some(mut w) = self.worker.take() {
            log!("worker: stopping ({why})");
            let _ = w.lines.send(ToWorker::Quit.encode());
            // Everything is saved by now; it only says goodbye to the trackers.
            let start = Instant::now();
            while w.boxed.wait(50).is_none() {
                if start.elapsed() > Duration::from_millis(if self.leaving.hurry() { 300 } else { 2000 }) {
                    log!("worker: didn't stop in time, ended it");
                    break;
                }
            }
            w.boxed.kill();
        }
        self.listen_tcp = None;
        self.listen_utp = None;
    }

    fn restart_worker(&mut self, why: &str) -> bool {
        self.stop_worker(why);
        match self.start_worker() {
            Ok(()) => true,
            Err(e) => {
                self.no_start(&e);
                false
            }
        }
    }

    fn no_start(&mut self, why: &str) {
        log!("worker: can't start: {why}");
        if !self.leaving.asked() {
            tell(if why.starts_with(OTHER_VERSION) { Problem::EngineVersion } else { Problem::EngineStart }, Detail::None);
        }
        self.worker = None;
    }

    /// Waits until everything is written, but not longer than `most`, or than
    /// `hurry` if Windows is shutting down.
    fn save_files(&self, most: Duration, hurry: Duration) -> bool {
        let start = Instant::now();
        while !self.writer.wait(Duration::from_millis(50)) {
            if start.elapsed() > if self.leaving.hurry() { hurry } else { most } {
                return false;
            }
        }
        true
    }

    // ---------- torrents ----------

    fn scan_torrents(&mut self) {
        self.last_scan = Instant::now();
        let dir = self.torrents_dir();
        let Ok(rd) = fs::read_dir(&dir) else { return };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("torrent") || x.eq_ignore_ascii_case("magnet")))
            .filter(|p| !self.added_files.contains(p) && !self.on_its_way(p))
            .collect();
        // The order in the queue is the order in which they're added.
        let order = fs::read_to_string(self.home.join("order.txt")).unwrap_or_default();
        let place: HashMap<&str, usize> = order.lines().enumerate().map(|(i, l)| (l, i)).collect();
        files.sort_by_cached_key(|f| {
            let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            (place.get(stem.as_str()).copied().unwrap_or(usize::MAX), f.clone())
        });
        for f in files {
            if self.leaving.asked() {
                return;
            }
            if let Err(e) = self.add_file(f.clone(), None) {
                log!("torrent: {} skipped ({e})", f.file_name().unwrap_or_default().to_string_lossy());
                tell(Problem::TorrentRestore, Detail::None);
                if let Some(p) = self.unread.later.get_mut(&f) {
                    *p = f.file_stem().and_then(|s| s.to_str()).and_then(|s| place.get(s)).map(|p| *p as i64);
                }
            }
        }
        self.scanned = true;
    }

    /// Another program held them, or their disk wasn't ready: now it may work.
    fn read_again(&mut self) {
        if self.unread.tried.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.unread.tried = Some(Instant::now());
        for (f, place) in std::mem::take(&mut self.unread.later) {
            if self.add_file(f.clone(), None).is_err() {
                if let Some(p) = self.unread.later.get_mut(&f) {
                    *p = place;
                }
            } else if let Some(p) = place {
                self.unread.places.insert(f, p);
            }
        }
        let busy = |f: &Path| {
            let why = [Prefs::read(f).err(), store::names(f).err().filter(|_| is_torrent(f))];
            // On a full disk a damaged one can't be put aside: not again every few seconds.
            why.contains(&Some(Unread::Busy)) || why.contains(&Some(Unread::Damaged)) && self.unread.stubborn.get(f).is_some_and(|t| t.elapsed() < Duration::from_secs(600))
        };
        let back: Vec<String> = self.torrents.iter().filter(|(_, t)| t.unread.is_some() && t.seen && !t.again && !busy(&t.file)).map(|(id, _)| id.clone()).collect();
        for id in back {
            self.get_again(&id);
        }
    }

    /// Gives a .torrent or .magnet from our own folder to the worker.
    fn add_file(&mut self, f: PathBuf, reply: Option<Reply<String>>) -> Result<(), String> {
        self.added_files.insert(f.clone());
        let bytes = match fs::metadata(&f).and_then(|m| if m.len() > 32 * 1024 * 1024 { Ok(None) } else { fs::read(&f).map(Some) }) {
            Ok(Some(b)) => b,
            Ok(None) => {
                self.unread.refused.insert(f);
                return Err("too big".into());
            }
            Err(e) => {
                // It's there, so it isn't given up.
                if reply.is_none() && e.kind() != std::io::ErrorKind::NotFound {
                    self.added_files.remove(&f);
                    self.unread.later.insert(f, None);
                }
                return Err(e.to_string());
            }
        };
        self.unread.later.remove(&f);
        let magnet = f.extension().is_some_and(|x| x.eq_ignore_ascii_case("magnet"));
        let conf = f.with_extension("conf");
        let (mut damaged, mut fresh) = (false, false);
        let note = Prefs::read(&f).or_else(|why| {
            // Kept beside first: what's written now takes its place.
            damaged = why == Unread::Damaged && fs::copy(&conf, f.with_extension(store::DAMAGED[0])).is_ok();
            if damaged { Ok(None) } else { Err(why) }
        });
        let mut prefs = self.filled(note.clone());
        // Without our note it's a leftover, or a power cut emptied it: it doesn't start by itself.
        if note == Ok(None) && (self.window.is_some() || damaged) {
            (prefs.added, prefs.paused, prefs.look) = (crate::unix_now(), true, true);
            prefs.save(&f);
            fresh = true;
            tell(Problem::TorrentRestore, Detail::None);
        }
        let mut names = if magnet { Ok(None) } else { store::names(&f) };
        if names == Err(Unread::Damaged) && note.is_ok() {
            // Which files are its own isn't known any more: it looks before it writes, like a new one.
            // That's written down before the names go.
            (prefs.paused, prefs.look) = (true, true);
            if prefs.save(&f) && fs::rename(f.with_extension("names"), f.with_extension(store::DAMAGED[1])).is_ok() {
                (damaged, fresh, names) = (true, true, Ok(None));
                tell(Problem::TorrentRestore, Detail::None);
            }
        }
        if damaged {
            self.unread.damaged.insert(f.clone());
        }
        let unread = note.is_err() || names.is_err();
        if unread {
            self.unread.held.insert(f.clone());
            if note.as_ref().err() == Some(&Unread::Damaged) || names == Err(Unread::Damaged) {
                self.unread.stubborn.insert(f.clone(), Instant::now());
            }
            tell(Problem::TorrentRestore, Detail::None);
        } else {
            self.unread.held.remove(&f);
        }
        // What it found in files that may not be its own isn't its progress.
        let mut resume = if magnet || fresh || unread { None } else { fs::read(f.with_extension("resume")).ok().filter(|r| r.len() <= 32 * 1024 * 1024) };
        let save_path = prefs.folder.to_string_lossy().into_owned();
        self.token = self.token.wrapping_add(1);
        let token = self.token;
        // Cut off in a move, see relocate.rs: it waits.
        let stuck = f.with_extension(relocate::NOTE).exists();
        let gone = !stuck && !magnet && !unread && if prefs.finished > 0 {
            let all = relocate::own_places(&f, &prefs.folder).unwrap_or_default();
            !all.is_empty() && !all.iter().any(|p| p.exists())
        } else {
            // Half of it is on a drive that isn't there. Started, it would forget that half.
            !prefs.folder.is_dir() && resume.as_ref().is_some_and(|r| moving::has_pieces(r))
        };
        if prefs.forced && !prefs.paused && self.past_queue(&f) >= PAST {
            prefs.forced = false;
            prefs.save(&f);
        }
        if prefs.look && !magnet && !unread && self.others_places(&f).is_some_and(|other| is_free(&bytes, &f, &prefs.folder, &other)) {
            prefs.look = false;
            prefs.save(&f);
        }
        let mut flags = prefs.flags();
        if stuck || gone || unread {
            flags = flags & !2 | 1;
        }
        if prefs.look && !magnet {
            flags |= store::LOOK;
        }
        let past = flags & 3 == 2;
        let m = if magnet {
            let uri = String::from_utf8(bytes).map_err(|_| "unreadable")?.trim().to_string();
            ToWorker::AddMagnet { token, uri, save_path, flags }
        } else {
            let names = match names {
                Ok(Some(text)) => {
                    let mut now: Vec<String> = text.split('\n').map(String::from).collect();
                    if prefs.finished > 0 {
                        moving::really_there(&prefs.folder, &mut now);
                    }
                    let now = now.join("\n");
                    if now != text {
                        self.writer.put(f.with_extension("names"), Some(now.clone().into_bytes()));
                    }
                    now
                }
                // Unread: it's stopped, so it uses none.
                _ => String::new(),
            };
            // It goes over as one line, two letters for each byte.
            let long = bytes.len() + names.len() + prefs.prio.len() + save_path.len();
            let fits = |n: usize| (long + n) * 2 + 1024 <= MAX_LINE;
            if !fits(0) {
                return Err("It's too big for Honryuu.".into());
            }
            // Without its progress it checks its files once.
            resume = resume.filter(|r| fits(r.len()));
            ToWorker::Add { token, torrent: bytes, resume, save_path, flags, prio: prefs.prio, names }
        };
        self.adding.insert(token, (f, reply, past, gone));
        self.tell_past();
        self.send(m);
        Ok(())
    }

    /// How many were started past the queue, not counting the one of `but`.
    fn past_queue(&self, but: &Path) -> u32 {
        let there = self.torrents.values().filter(|t| t.prefs.forced && !t.prefs.paused && !t.held()).map(|t| t.file.as_path());
        let coming = self.adding.values().filter(|a| a.2).map(|a| a.0.as_path());
        there.chain(coming).filter(|f| *f != but).collect::<HashSet<_>>().len() as u32
    }

    /// They take places away from the queue, so that all together stay below the lid.
    fn tell_past(&mut self) {
        let past = self.past_queue(Path::new(""));
        if past != self.past {
            self.past = past;
            let s = queue(&self.cfg, past);
            self.send(ToWorker::Settings(s));
        }
    }

    fn prefs_of(&self, f: &Path) -> Prefs {
        self.filled(Prefs::read(f))
    }

    fn filled(&self, note: Result<Option<Prefs>, Unread>) -> Prefs {
        let mut p = match note {
            Ok(p) => p.unwrap_or_default(),
            Err(_) => Prefs { unread: true, paused: true, ..Prefs::default() },
        };
        if p.added == 0 {
            p.added = crate::unix_now();
        }
        if p.folder.as_os_str().is_empty() {
            p.folder = self.cfg.download_dir.clone();
        }
        p
    }

    /// Our own files about a torrent (never what it downloaded).
    fn drop_files(&mut self, file: &Path) {
        self.added_files.remove(file);
        self.unread.refused.remove(file);
        self.unread.damaged.remove(file);
        for ext in ["torrent", "magnet", "resume", "conf", "names", relocate::NOTE].into_iter().chain(store::DAMAGED) {
            self.writer.put(file.with_extension(ext), None);
        }
    }

    fn save_order(&self) {
        // Not before every place is known: closed right after the start, only
        // some of them would be written down and the rest would lose theirs.
        if !self.scanned || !self.adding.is_empty() || self.torrents.values().any(|t| !t.seen) {
            return;
        }
        let mut v: Vec<(i64, String)> = self
            .torrents
            .values()
            .filter(|t| t.seen && t.n[at::PLACE] >= 0)
            .map(|t| (t.n[at::PLACE], t.file.file_stem().unwrap_or_default().to_string_lossy().into_owned()))
            .collect();
        v.sort();
        let mut v: Vec<String> = v.into_iter().map(|(_, s)| s).collect();
        // Those that can't be read yet keep their place.
        let mut later: Vec<(i64, String)> = self.unread.later.iter().filter_map(|(f, p)| Some(((*p)?, f.file_stem()?.to_string_lossy().into_owned()))).collect();
        later.sort();
        for (p, s) in later {
            v.insert((p.max(0) as usize).min(v.len()), s);
        }
        let text: String = v.into_iter().map(|s| s + "\n").collect();
        let path = self.home.join("order.txt");
        if fs::read_to_string(&path).unwrap_or_default() != text {
            store::write_whole(&path, text.as_bytes());
        }
    }

    // ---------- the window ----------

    fn notice(&self, kind: &'static str, text: String) {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).notice(kind, text);
    }

    /// Returns false when it's time to stop.
    fn commands(&mut self, mut wait: Duration) -> bool {
        let start = Instant::now();
        loop {
            if self.leaving.hurry() {
                return false;
            }
            let Some(rx) = self.window.as_ref() else {
                std::thread::sleep(wait);
                return true;
            };
            match rx.recv_timeout(wait) {
                Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => return false,
                Ok(c) => self.command(c),
                Err(mpsc::RecvTimeoutError::Timeout) => return true,
            }
            if start.elapsed() > Duration::from_millis(250) {
                return true; // the VPN has to be watched too
            }
            wait = Duration::ZERO;
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Quit => {}
            Command::Inspect { torrent, reply } => {
                if self.worker.is_none() {
                    let _ = reply.send(Err(NOT_YET.into()));
                    return;
                }
                self.token = self.token.wrapping_add(1);
                self.inspecting.insert(self.token, reply);
                self.send(ToWorker::Inspect { token: self.token, torrent });
            }
            Command::Make { path, trackers, web_seeds, private, progress, reply } => {
                if self.worker.is_none() {
                    let _ = reply.send(Err(NOT_YET.into()));
                    return;
                }
                if self.making.is_some() {
                    let _ = reply.send(Err("Honryuu is already making one. Wait until it's done.".into()));
                    return;
                }
                // Checked again here: the box may only read inside the download folder.
                let Some(path) = crate::making::within(&self.cfg.download_dir, &path) else {
                    let _ = reply.send(Err("Only what's inside your download folder can be shared. Move it there first.".into()));
                    return;
                };
                self.token = self.token.wrapping_add(1);
                self.making = Some((self.token, progress, reply));
                let path = path.to_string_lossy().into_owned();
                self.send(ToWorker::Make { token: self.token, path, trackers, web_seeds, private });
            }
            Command::BlockList => self.send_block_list(),
            Command::Search { words, reply } => self.search(words, reply),
            Command::SearchGet { link, reply } => self.search_get(link, reply),
            Command::StopMaking => {
                if let Some((token, _, _)) = &self.making {
                    self.send(ToWorker::StopMaking(*token));
                }
            }
            Command::Add { source, paused, in_order, prio, choose, labels, reply } => {
                let file = self.torrents_dir().join(rand::name());
                let (file, bytes) = match source {
                    Source::Torrent(b) => (file.with_extension("torrent"), b),
                    Source::Magnet(m) => (file.with_extension("magnet"), m.into_bytes()),
                };
                let mut labels: Vec<String> = labels.iter().filter_map(|l| store::label(l)).take(20).collect();
                labels.sort();
                labels.dedup();
                // A label's own folder lies inside the download folder: the box may use it already.
                let folder = self.cfg.folder_for(&labels);
                if folder != self.cfg.download_dir && fs::create_dir_all(&folder).is_err() {
                    let _ = reply.send(Err("The label's folder couldn't be made. Check that the download folder's drive is connected.".into()));
                    return;
                }
                let mut prefs = Prefs { added: crate::unix_now(), folder, paused, in_order, prio, look: true, labels, ..Prefs::default() };
                if choose && is_torrent(&file) {
                    wait_for_choice(&mut prefs, &bytes);
                }
                self.take_in(&file, &bytes, &prefs, &[], reply);
            }
            Command::Choosing { id, reply } => {
                let r = match self.torrents.get(&id) {
                    Some(t) if t.waits_for_choice() => fs::read(&t.file).map(|b| (b, t.prefs.choose == 2)).map_err(|_| "Its list of files can't be read right now. Try again in a moment.".to_string()),
                    Some(_) => Err("It doesn't wait for a choice any more.".into()),
                    None => Err("It isn't in your list any more.".into()),
                };
                let _ = reply.send(r);
            }
            Command::Chosen { id, paused, in_order, prio } => {
                let Some(t) = self.torrents.get_mut(&id).filter(|t| t.waits_for_choice()) else { return };
                // A torrent we can't read file by file (v2 only, odd names): the choice as the window got it
                // from libtorrent, never dropped.
                let n = fs::read(&t.file).ok().and_then(|b| moving::files_of(&b)).map_or(prio.len(), |f| f.len());
                // Files that weren't shown (over 20,000) download too, as when a .torrent is added.
                let mut prio: Vec<u8> = prio.iter().take(n).map(|p| *p.min(&7)).collect();
                if !prio.is_empty() {
                    prio.resize(n, 4);
                }
                // Everything: what libtorrent gets says so file by file.
                let all = if prio.is_empty() { vec![4; n] } else { prio.clone() };
                (t.prefs.choose, t.prefs.prio, t.prefs.in_order, t.prefs.paused, t.prefs.forced) = (0, prio, in_order, paused, false);
                if !t.prefs.save(&t.file) {
                    tell(Problem::ProgressSave, Detail::None);
                }
                self.changed.insert(id.clone());
                // First the files, then it may start.
                self.send(ToWorker::Priorities { id: id.clone(), prio: all });
                let arg = { let t = &self.torrents[&id]; t.prefs.flags() | (t.held() || t.waits_for_a_look()) as u32 };
                self.tell_past();
                self.send(ToWorker::Command { id, what: "flags".into(), arg });
            }
            Command::Bring { torrent, magnet, resume, names, prefs, reply } => {
                let file = self.torrents_dir().join(rand::name());
                if torrent.is_empty() {
                    // Once its files are known, it looks first, like any other magnet link.
                    let prefs = Prefs { look: true, ..prefs };
                    self.take_in(&file.with_extension("magnet"), magnet.as_bytes(), &prefs, &[], reply);
                } else {
                    let names = if names.is_empty() { Vec::new() } else { names.join("\n").into_bytes() };
                    self.take_in(&file.with_extension("torrent"), &torrent, &prefs, &[("resume", resume), ("names", names)], reply);
                }
            }
            Command::Act { ids, act } => {
                // Moved one by one in this order, they keep their order.
                let mut ids: Vec<String> = ids.into_iter().filter(|i| self.torrents.contains_key(i)).collect();
                ids.sort_by_key(|i| self.torrents[i].n[at::PLACE]);
                if matches!(act, Act::Down | Act::Top) {
                    ids.reverse();
                }
                // What's at the edge already stays there, or the next one would jump over it.
                let last = self.torrents.values().map(|t| t.n[at::PLACE]).max().unwrap_or(0);
                let (mut edge, inwards) = if act == Act::Down { (last, -1) } else { (0, 1) };
                for id in &ids {
                    if matches!(act, Act::Up | Act::Down) && self.torrents[id].n[at::PLACE] == edge {
                        edge += inwards;
                        continue;
                    }
                    self.act(id, act);
                }
                let waits = ids.iter().filter(|i| self.torrents.get(*i).is_some_and(|t| !t.prefs.forced && !t.held())).count();
                if act == Act::Force && waits > 0 {
                    let who = if waits == 1 { "One waits for its".into() } else { format!("{waits} wait for their") };
                    self.notice("info", format!("At most {PAST} torrents can start past the queue, so that the others get a place too. {who} turn."));
                }
            }
            Command::Priorities { id, prio } => {
                if let Some(t) = self.torrents.get_mut(&id) {
                    t.prefs.prio = prio.iter().map(|p| *p.min(&7)).collect();
                    t.prefs.save_soon(&t.file, &self.writer);
                    let prio = t.prefs.prio.clone();
                    self.send(ToWorker::Priorities { id, prio });
                }
            }
            Command::Label { ids, label, on } => {
                let Some(label) = store::label(&label) else { return };
                for id in ids {
                    let Some(t) = self.torrents.get_mut(&id) else { continue };
                    t.prefs.labels.retain(|l| *l != label);
                    if on && t.prefs.labels.len() < 20 {
                        t.prefs.labels.push(label.clone());
                        t.prefs.labels.sort();
                    }
                    t.prefs.save_soon(&t.file, &self.writer);
                    self.changed.insert(id);
                }
            }
            Command::Move { ids, folder } => {
                for id in ids {
                    self.to_move.retain(|(i, to)| *i != id || !matches!(to, To::Folder(_)));
                    self.to_move.push_back((id, To::Folder(folder.clone())));
                }
            }
            Command::Rename { id, name, disk } => {
                let Some(t) = self.torrents.get_mut(&id) else { return };
                t.prefs.name.clone_from(&name);
                t.prefs.save_soon(&t.file, &self.writer);
                t.name = if name.is_empty() { t.own.clone() } else { name.clone() };
                if let (Some(b), true) = (&self.book, self.cfg.history) {
                    b.lock().unwrap_or_else(|e| e.into_inner()).here(&id, t.prefs.added, &t.name, t.prefs.had);
                }
                self.changed.insert(id.clone());
                if disk {
                    self.to_move.push_back((id, To::Name(name)));
                }
            }
            Command::StopMoving => {
                self.to_move.clear();
                if let Some(m) = &self.moving {
                    m.progress.stop.store(true, Ordering::Relaxed);
                }
            }
            Command::Files { id, reply } => self.ask(id, "files", Asker::Files(reply)),
            Command::Trackers { id, reply } => self.ask(id, "trackers", Asker::Trackers(reply)),
            Command::People { id, reply } => self.ask(id, "people", Asker::People(reply)),
            Command::Remove { ids, files } => {
                for id in ids {
                    let Some(t) = self.torrents.get(&id) else { continue };
                    if t.moving.is_some() {
                        self.notice("bad", format!("“{}” is being moved right now. Stop that first, or wait.", t.name));
                        continue;
                    }
                    // While it looks, nothing in its place is its own yet.
                    if files && t.n[at::META] == 1 && !t.prefs.look {
                        if self.worker.is_none() {
                            self.notice("bad", format!("“{}” is still in your list. {NOT_YET}", t.name));
                            continue;
                        }
                        self.ask(id, "files", Asker::Remove);
                    } else {
                        self.remove(&id, Vec::new());
                    }
                }
            }
            Command::Feeds { ask, reply } => match self.feeds.apply(ask, crate::unix_now()) {
                Ok((answer, then)) => {
                    let _ = reply.send(Ok(answer));
                    self.feeds_then(then);
                }
                Err(e) => {
                    let _ = reply.send(Err(e));
                }
            },
            Command::Settings(c) => {
                // The window already saved this. Replaying an old file here could
                // undo a newer VPN choice while the window is restarting us.
                if !self.cfg.accepts_live(&c) {
                    return;
                }
                let dht = (self.cfg.dht, c.dht);
                self.cfg = *c;
                self.slow_check();
                let s = self.live_settings();
                self.send(ToWorker::Settings(s));
                match dht {
                    (true, false) => self.send(ToWorker::Settings("enable_dht=false\n".into())),
                    (false, true) if self.state == State::Up => self.set_state(State::Starting, "DHT switched on"),
                    _ => {}
                }
            }
        }
    }

    /// Writes down a new torrent and gives it to the worker. The .torrent comes
    /// last: without it the others don't count.
    fn take_in(&mut self, file: &Path, bytes: &[u8], prefs: &Prefs, more: &[(&str, Vec<u8>)], reply: Reply<String>) {
        if self.worker.is_none() {
            let _ = reply.send(Err(NOT_YET.into()));
            return;
        }
        let saved = more.iter().filter(|(_, b)| !b.is_empty()).all(|(ext, b)| store::write_whole(&file.with_extension(ext), b));
        if !saved || !prefs.save(file) || !store::write_whole(file, bytes) {
            self.drop_files(file);
            tell(Problem::ProgressSave, Detail::None);
            let _ = reply.send(Err("Couldn't save it. Is the disk full?".into()));
        } else if let Err(e) = self.add_file(file.into(), Some(reply.clone())) {
            self.drop_files(file);
            let _ = reply.send(Err(e));
        }
    }

    fn act(&mut self, id: &str, act: Act) {
        let room = act == Act::Force && self.torrents.get(id).is_some_and(|t| self.past_queue(&t.file) < PAST);
        let Some(t) = self.torrents.get_mut(id) else { return };
        if t.stuck {
            self.notice("bad", CUT_OFF.into());
            return;
        }
        if let Some(why) = t.unread {
            self.notice("bad", why.into());
            return;
        }
        if t.waits_for_choice() && matches!(act, Act::Resume | Act::Force | Act::Recheck) {
            let text = format!("“{}” waits until you've seen its files and chosen which ones to download.", t.name);
            self.notice("info", text);
            return;
        }
        if t.gone && !self.come_back(id, act) {
            return;
        }
        let Some(t) = self.torrents.get_mut(id) else { return };
        let simple = match act {
            Act::Pause => {
                t.prefs.paused = true;
                None
            }
            Act::Resume | Act::Force => {
                t.prefs.paused = false;
                t.prefs.forced = room;
                t.error.clear();
                t.damaged = false;
                self.unread.damaged.remove(&t.file);
                None
            }
            Act::InOrder(on) => {
                t.prefs.in_order = on;
                None
            }
            Act::Recheck => Some("recheck"),
            Act::Ask => Some("ask"),
            Act::Top => Some("top"),
            Act::Up => Some("up"),
            Act::Down => Some("down"),
            Act::Bottom => Some("bottom"),
        };
        let (what, arg) = match simple {
            Some(w) => (w, 0),
            None => {
                t.prefs.save_soon(&t.file, &self.writer);
                ("flags", t.prefs.flags() | (t.held() || t.waits_for_a_look()) as u32)
            }
        };
        self.changed.insert(id.to_string());
        self.tell_past(); // before it starts, so that there's never one too many
        self.send(ToWorker::Command { id: id.to_string(), what: what.into(), arg });
    }

    /// Its files weren't there. False if nothing else is to be done.
    fn come_back(&mut self, id: &str, act: Act) -> bool {
        let Some(t) = self.torrents.get_mut(id) else { return false };
        match act {
            Act::Resume | Act::Force => {
                if !relocate::own_places(&t.file, &t.prefs.folder).unwrap_or_default().iter().any(|p| p.exists()) {
                    let text = format!("“{}” wasn't started. {GONE}", t.name);
                    self.notice("bad", text);
                    return false;
                }
            }
            Act::Recheck => {
                t.prefs.finished = 0;
                // Otherwise it would wait for that drive again.
                self.writer.put(t.file.with_extension("resume"), None);
            }
            _ => return true,
        }
        (t.prefs.paused, t.prefs.forced) = (false, false);
        t.prefs.save_soon(&t.file, &self.writer);
        self.get_again(id);
        false
    }

    /// Takes it out of the worker and adds it once more ("removed" goes on with it).
    fn get_again(&mut self, id: &str) {
        let Some(t) = self.torrents.get_mut(id) else { return };
        let place = t.n[at::PLACE];
        (t.again, t.looked, t.back_to) = (true, None, (place >= 0).then_some(place));
        self.changed.insert(id.into());
        self.send(ToWorker::Remove { id: id.into() });
    }

    /// A new torrent that found its names taken has checked those files and stopped
    /// before it wrote anything. Now we look whose they are.
    fn look_around(&mut self) {
        let ready = |t: &TorrentInfo| {
            t.waits_for_a_look() && !t.held() && t.error.is_empty() && t.looked.is_none_or(|l| l.elapsed() > Duration::from_secs(20))
        };
        let ids: Vec<String> = self.torrents.iter().filter(|(_, t)| ready(t)).map(|(id, _)| id.clone()).collect();
        for id in ids {
            if let Some(t) = self.torrents.get_mut(&id) {
                t.looked = Some(Instant::now());
            }
            self.ask(id, "files", Asker::Look);
        }
    }

    /// Files with its names that have nothing right in them belong to something
    /// else: then it gets a place of its own, and nothing is overwritten.
    fn look_at(&mut self, id: &str, files: &[FileRow]) {
        let others = match self.torrents.get(id) {
            Some(t) => match self.others_places(&t.file) {
                Some(paths) => paths,
                None => return self.cant_look(id), // still held for a look, retry when the list is readable
            },
            None => return,
        };
        let Some(t) = self.torrents.get_mut(id).filter(|t| t.prefs.look && !t.again) else { return };
        // Not its own: a file another torrent in the list has (or will have) that isn't whole and right
        // for this one too, and a file that's there but isn't all right. Only one that was in the list
        // before may find half a file of its own. A whole, right file two of them share is never written.
        let foreign = |f: &FileRow| {
            f.size > 0 && {
                let path = t.prefs.folder.join(&f.path);
                if !moving::name_ok(&f.path) || !moving::no_links(&path, &mut HashSet::new()) {
                    return true;
                }
                let len = match fs::symlink_metadata(&path) {
                    Ok(m) if m.is_file() => Some(m.len()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    _ => return true,
                };
                let shared = reserved(&path, &others);
                if shared || !t.known {
                    (shared || len.is_some()) && (f.done < f.size || len.is_some_and(|n| n != f.size as u64))
                } else {
                    f.done == 0 && len.is_some_and(|n| n > f.size as u64)
                }
            }
        };
        if !files.is_empty() && !files.iter().any(foreign) {
            t.prefs.look = false;
            t.prefs.save_soon(&t.file, &self.writer);
            let arg = t.prefs.flags();
            self.changed.insert(id.into());
            self.send(ToWorker::Command { id: id.into(), what: "flags".into(), arg });
            return;
        }
        let new = relocate::beside(&t.prefs.folder, files, &others).filter(|(names, _)| store::write_whole(&t.file.with_extension("names"), names.join("\n").as_bytes()));
        let Some((_, new)) = new else {
            t.error = "Your folder already has something with the same name, so it wasn't started.".into();
            self.changed.insert(id.into());
            return;
        };
        t.prefs.look = false;
        t.prefs.save(&t.file);
        let text = format!("Your folder already has something called “{}”. That stays as it is: the new one goes into “{new}”.", t.name);
        // What it found in other files isn't its progress.
        self.writer.put(t.file.with_extension("resume"), None);
        self.get_again(id);
        self.notice("info", text);
    }

    /// Said once, after about a minute: a virus scanner is done sooner.
    fn cant_look(&mut self, id: &str) {
        let Some(t) = self.torrents.get_mut(id) else { return };
        t.waits += 1;
        if t.waits == 4 {
            let text = format!("“{}” hasn't started yet: another torrent in your list can't be read right now, so it isn't certain which files belong to whom. Honryuu keeps trying.", t.name);
            self.notice("bad", text);
        }
    }

    /// Where the other torrents in the list keep their files, in small letters. Read from the
    /// torrents' folder, as this is also asked while they're taken in at the start. A magnet link
    /// whose files aren't known yet looks for itself once they are.
    fn others_places(&self, me: &Path) -> Option<HashSet<String>> {
        let mut all = HashSet::new();
        for entry in fs::read_dir(self.torrents_dir()).ok()? {
            let f = entry.ok()?.path();
            if f == me || !is_torrent(&f) || self.unread.refused.contains(&f) {
                continue;
            }
            let folder = Prefs::load(&f)?.folder;
            if let Some(places) = relocate::own_places(&f, &folder) {
                all.extend(places.iter().map(|p| p.to_string_lossy().to_lowercase()));
            } else {
                // A readable v2 file may have no v1 file list. Reserve the
                // entire top entry instead. Unreadable records must wait.
                let top = moving::reserved_top(&fs::read(&f).ok()?)?;
                all.insert(folder.join(top).to_string_lossy().to_lowercase());
                match fs::read_to_string(f.with_extension("names")) {
                    Ok(n) => for path in n.lines().filter(|p| !p.is_empty()) {
                        if !moving::name_ok(path) { return None; }
                        all.insert(folder.join(path).to_string_lossy().to_lowercase());
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
        }
        Some(all)
    }

    /// Which of these files another torrent in the list has too, in small letters.
    /// True as well if that couldn't be told for one of them: then all of them count.
    fn used_by_others(&self, id: &str, folder: &Path, files: &[FileRow]) -> (HashSet<String>, bool) {
        let low = |p: &Path| p.to_string_lossy().to_lowercase();
        let top = |p: &str| p.split('\\').next().unwrap_or("").to_lowercase();
        let mine: HashSet<String> = files.iter().map(|f| low(&folder.join(&f.path))).collect();
        let tops: HashSet<String> = files.iter().map(|f| top(&f.path)).collect();
        // Relative top names are comparable only for identical roots. A second
        // download rooted one level further in can share the same absolute path.
        let root = low(folder);
        let maybe = |t: &TorrentInfo| {
            let other = low(&t.prefs.folder);
            let overlap = Path::new(&root).starts_with(&other) || Path::new(&other).starts_with(&root);
            if !overlap { return false; }
            if root != other || is_torrent(&t.file) || tops.contains(&t.own.to_lowercase()) {
                return true;
            }
            match fs::read_to_string(t.file.with_extension("names")) {
                Ok(n) => n.lines().any(|l| tops.contains(&top(l))),
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            }
        };
        // Nobody knows where the files of those are.
        if !self.unread.later.is_empty() || self.torrents.iter().any(|(i, t)| *i != id && t.unread.is_some()) {
            return (mine, true);
        }
        let mut used = HashSet::new();
        for (_, t) in self.torrents.iter().filter(|(i, t)| *i != id && maybe(t)) {
            let Some(places) = relocate::own_places(&t.file, &t.prefs.folder) else { return (mine, true) };
            used.extend(places.iter().map(|p| low(p)).filter(|p| mine.contains(p)));
        }
        (used, false)
    }

    /// The files to throw away with it: only its own, and none that another one has too.
    fn to_throw_away(&self, id: &str, blob: &[u8]) -> Vec<PathBuf> {
        let Some(t) = self.torrents.get(id) else { return Vec::new() };
        if t.unread.is_some() {
            self.notice("bad", format!("“{}” was removed, but its files are still there: Honryuu's note about where they are couldn't be read.", t.name));
            return Vec::new();
        }
        let folder = &t.prefs.folder;
        if !relocate::honest(&self.job(id, t, To::Folder(folder.clone())), blob) {
            self.notice("bad", format!("“{}” was removed, but its files are still there. Other things are in that folder too, and it isn't certain which files belong to it.", t.name));
            return Vec::new();
        }
        let mut files = view::parse_files(blob, 0, true);
        if files.is_empty() {
            self.notice("bad", format!("“{}” was removed, but its files are still there: the list of them is too long. Delete them in the Explorer.", t.name));
        }
        let (used, unsure) = self.used_by_others(id, folder, &files);
        if unsure {
            self.notice("info", format!("“{}” was removed, but its files are still there: another torrent in your list may use them too, and that couldn't be checked right now. Delete them in the Explorer if they're no longer needed.", t.name));
            return Vec::new();
        }
        if !used.is_empty() {
            files.retain(|f| !used.contains(&folder.join(&f.path).to_string_lossy().to_lowercase()));
            self.notice("info", format!("“{}” was removed. Files that another torrent in your list uses too are still there.", t.name));
        }
        store::to_remove(folder, &files)
    }

    fn job(&self, id: &str, t: &TorrentInfo, to: To) -> relocate::Job {
        relocate::Job {
            home: self.home.clone(),
            download_dir: self.cfg.download_dir.clone(),
            torrent: t.file.clone(),
            id: id.into(),
            old: t.prefs.folder.clone(),
            to,
            finished: t.prefs.finished > 0,
        }
    }

    fn ask(&mut self, id: String, what: &'static str, to: Asker) {
        if self.torrents.contains_key(&id) && self.asks.len() < 10_000 {
            self.send(ToWorker::Details { id: id.clone(), what: what.into() });
            self.asks.push(Ask { id, what, since: Instant::now(), to });
        }
    }

    fn answer(&mut self, id: &str, what: &str, blob: &[u8]) {
        let (mine, rest): (Vec<Ask>, Vec<Ask>) = std::mem::take(&mut self.asks).into_iter().partition(|a| a.id == id && a.what == what);
        self.asks = rest;
        for a in mine {
            match a.to {
                Asker::Files(r) => drop(r.send(Ok(view::parse_files(blob, 0, true)))),
                Asker::Trackers(r) => drop(r.send(Ok(view::parse_trackers(blob)))),
                Asker::People(r) => drop(r.send(Ok(view::parse_people(blob)))),
                Asker::Move => self.plan_move(id, blob),
                Asker::Look => self.look_at(id, &view::parse_files(blob, 0, true)),
                Asker::Remove => {
                    let paths = self.to_throw_away(id, blob);
                    self.remove(id, paths);
                }
            }
        }
    }

    /// Takes a torrent out of the list. `files` go to the Recycle Bin once
    /// libtorrent has let go of them.
    fn remove(&mut self, id: &str, files: Vec<PathBuf>) {
        self.note(id);
        if let Some(b) = &self.book {
            b.lock().unwrap_or_else(|e| e.into_inner()).removed(id);
            // Written soon, once for many.
            self.last_book = self.last_book.min(Instant::now().checked_sub(BOOK_EVERY - Duration::from_secs(2)).unwrap_or(self.last_book));
        }
        let Some(t) = self.torrents.remove(id) else { return };
        self.adding.retain(|_, a| a.0 != t.file);
        log!("torrent: {} removed{}", short(id), if files.is_empty() { "" } else { ", its files go to the Recycle Bin" });
        self.drop_files(&t.file);
        if !files.is_empty() {
            self.to_bin.insert(id.to_string(), (Instant::now(), files));
        }
        self.send(ToWorker::Remove { id: id.to_string() });
        self.tell_past();
        self.changed.remove(id);
        self.view.lock().unwrap_or_else(|e| e.into_inner()).take(id);
    }

    // ---------- to another place ----------

    fn on_its_way(&self, file: &Path) -> bool {
        self.moving.as_ref().is_some_and(|m| matches!(m.step, Step::LettingGo(_) | Step::Going(..)) && self.torrents.get(&m.id).is_some_and(|t| t.file == file))
    }

    /// Looks after the one that's on its way, or starts with the next.
    fn move_on(&mut self) {
        let Some(m) = self.moving.take() else {
            match self.to_move.pop_front() {
                Some((id, to)) => self.start_move(id, to),
                None if !self.moved.is_empty() => {
                    let all = std::mem::take(&mut self.moved);
                    self.notice("info", if let [one] = &all[..] { format!("“{one}” is in its new folder now.") } else { format!("{} torrents are in their new folder now.", all.len()) });
                }
                None => {}
            }
            return;
        };
        let stop = m.progress.stop.load(Ordering::Relaxed);
        let since = m.since.elapsed();
        match m.step {
            Step::Asking if stop => {}
            Step::Asking if since > Duration::from_secs(15) => self.no_move(&m.id, &m.to, "The download part didn't answer."),
            Step::Planning(ref r) => match r.try_recv() {
                _ if stop => {}
                Ok(Ok(p)) if p.nothing() => {}
                Ok(Ok(p)) => self.save_first(m.id, m.to, m.progress, p),
                Ok(Err(e)) => self.no_move(&m.id, &m.to, &e),
                Err(mpsc::TryRecvError::Disconnected) => self.no_move(&m.id, &m.to, "Something went wrong with its files."),
                Err(mpsc::TryRecvError::Empty) => self.moving = Some(m),
            },
            Step::Saving(_) if stop => {
                if let Some(t) = self.torrents.get_mut(&m.id) {
                    t.moving = None;
                    let arg = t.prefs.flags();
                    self.changed.insert(m.id.clone());
                    self.send(ToWorker::Command { id: m.id, what: "flags".into(), arg });
                }
            }
            Step::Saving(_) if since > Duration::from_secs(5) || self.worker.is_none() => {
                let id = m.id.clone();
                self.moving = Some(m);
                self.let_go(&id);
            }
            Step::LettingGo(_) if since > Duration::from_secs(10) || self.worker.is_none() => {
                self.moving = Some(m);
                self.go();
            }
            Step::Going(ref plan, ref r) => match r.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.changed.insert(m.id.clone());
                    self.moving = Some(m);
                }
                r => {
                    let plan = plan.clone();
                    self.arrived(&m.id, &m.to, &plan, r.unwrap_or(Outcome::Stuck), true);
                }
            },
            _ => self.moving = Some(m),
        }
    }

    fn start_move(&mut self, id: String, to: To) {
        let Some(t) = self.torrents.get(&id) else { return };
        let why = match t.state() {
            _ if self.worker.is_none() => NOT_YET,
            _ if t.stuck => CUT_OFF,
            _ if t.unread.is_some() => BUSY,
            _ if t.gone => "Its files aren't there any more. Is the drive connected?",
            _ if t.prefs.look || t.again => "It has only just been added. Try again in a moment.",
            _ if t.n[at::META] == 0 => "Its files aren't known yet.",
            "checking" => "It's still checking its files. Try again when that's done.",
            _ => "",
        };
        if !why.is_empty() {
            self.no_move(&id, &to, why);
            return;
        }
        self.moving = Some(Moving { id: id.clone(), to, step: Step::Asking, since: Instant::now(), progress: Arc::default() });
        self.ask(id, "files", Asker::Move);
    }

    fn no_move(&self, id: &str, to: &To, why: &str) {
        let name = self.torrents.get(id).map_or("", |t| t.name.as_str());
        self.notice(if why == WAS_STOPPED { "info" } else { "bad" }, match to {
            To::Folder(_) => format!("“{name}” stays where it is. {why}"),
            To::Name(_) => format!("“{name}” kept its old name on the disk. {why}"),
        });
    }

    /// The box has told the files. Looking at them can take a moment.
    fn plan_move(&mut self, id: &str, blob: &[u8]) {
        let (Some(t), Some(m)) = (self.torrents.get(id), self.moving.as_ref().filter(|m| m.id == id && matches!(m.step, Step::Asking))) else { return };
        let job = self.job(id, t, m.to.clone());
        let (used, unsure) = self.used_by_others(id, &t.prefs.folder, &view::parse_files(blob, 0, true));
        if unsure || !used.is_empty() {
            self.no_move(id, &job.to, if unsure { "It couldn't be checked whether another torrent in your list uses the same files. Try again in a moment." } else { "Another torrent in your list uses the same files." });
            self.moving = None;
            return;
        }
        let (tx, rx) = mpsc::channel();
        let blob = blob.to_vec();
        std::thread::spawn(move || tx.send(relocate::plan(&job, &blob)));
        if let Some(m) = self.moving.as_mut() {
            m.step = Step::Planning(rx);
        }
    }

    fn save_first(&mut self, id: String, to: To, progress: Arc<Progress>, plan: Plan) {
        let Some(t) = self.torrents.get_mut(&id) else { return };
        t.moving = Some(progress.clone());
        log!("torrent: {} goes to another place", short(&id));
        self.changed.insert(id.clone());
        self.send(ToWorker::Command { id: id.clone(), what: "flags".into(), arg: 1 });
        self.send(ToWorker::Command { id: id.clone(), what: "torrent".into(), arg: 0 });
        self.moving = Some(Moving { id, to, step: Step::Saving(plan), since: Instant::now(), progress });
    }

    /// Its progress is saved: now the box has to close the files.
    fn let_go(&mut self, id: &str) {
        let Some(m) = self.moving.as_mut().filter(|m| m.id == id && matches!(m.step, Step::Saving(_))) else { return };
        let Step::Saving(plan) = std::mem::replace(&mut m.step, Step::Asking) else { return };
        (m.step, m.since) = (Step::LettingGo(plan), Instant::now());
        self.send(ToWorker::Remove { id: id.into() });
    }

    fn go(&mut self) {
        let Some(m) = self.moving.as_mut() else { return };
        let Some(t) = self.torrents.get(&m.id) else {
            self.moving = None;
            return;
        };
        let Step::LettingGo(plan) = std::mem::replace(&mut m.step, Step::Asking) else { return };
        let (plan, (tx, rx)) = (Arc::new(plan), mpsc::channel());
        let (p, home, file, progress) = (plan.clone(), self.home.clone(), t.file.clone(), m.progress.clone());
        std::thread::spawn(move || tx.send(p.carry_out(&home, &file, &progress)));
        m.step = Step::Going(plan, rx);
    }

    /// Its files are at their place, the new one or still the old one. `again`:
    /// it goes on sharing from there.
    fn arrived(&mut self, id: &str, to: &To, plan: &Plan, how: Outcome, again: bool) {
        let Some(t) = self.torrents.get_mut(id) else { return };
        let file = t.file.clone();
        let place = t.n[at::PLACE];
        t.moving = None;
        (t.seen, t.back_to) = (false, (place >= 0).then_some(place));
        log!("torrent: {} {}", short(id), match &how { Outcome::Done { .. } => "is at its new place", Outcome::Back(_) => "is back at its old place", Outcome::Stuck => "is between two places" });
        if let Outcome::Done { left } = how {
            t.prefs.folder.clone_from(&plan.folder);
            let name = t.name.clone();
            t.prefs.save_soon(&file, &self.writer);
            self.save_files(Duration::from_secs(5), Duration::from_millis(500));
            // The same once more, beside what else is in there now.
            if !relocate::settle(&file, plan) {
                tell(Problem::ProgressSave, Detail::None);
            }
            if left {
                self.notice("bad", format!("“{name}” is at its new place, but an old copy of a file couldn't be deleted. Another program may be using it."));
            }
            if matches!(to, To::Folder(_)) {
                self.moved.push(name);
            }
        } else {
            self.save_files(Duration::from_secs(5), Duration::from_millis(500));
            if let Outcome::Back(why) = &how {
                self.no_move(id, to, if why == relocate::STOPPED { WAS_STOPPED } else { why });
            }
        }
        self.changed.insert(id.into());
        if again {
            if let Err(e) = self.add_file(file, None) {
                log!("torrent: {} couldn't be added again ({e})", short(id));
                tell(Problem::TorrentRestore, Detail::None);
            }
        }
    }

    /// We're closing. It goes back, or the next start goes on with it.
    fn end_move(&mut self) {
        self.to_move.clear();
        let Some(Moving { id, to, step: Step::Going(plan, r), .. }) = self.moving.take() else { return };
        if let Ok(how) = r.recv_timeout(if self.leaving.hurry() { Duration::from_millis(100) } else { Duration::from_secs(5) }) {
            self.arrived(&id, &to, &plan, how, false);
        }
    }

    /// libtorrent puts a new one at the end.
    fn back_in_queue(&mut self, id: &str, place: i64) {
        let last = self.torrents.iter().filter(|(i, t)| *i != id && t.n[at::PLACE] >= 0).count() as i64;
        for _ in place..last.min(place.saturating_add(2000)) {
            self.send(ToWorker::Command { id: id.into(), what: "up".into(), arg: 0 });
        }
    }

    fn bin(&mut self, id: &str) {
        let Some((_, files)) = self.to_bin.remove(id) else { return };
        let view = self.view.clone();
        std::thread::spawn(move || {
            // libtorrent closes its files a moment after it says so.
            for wait in [100, 400, 1500, 4000] {
                std::thread::sleep(Duration::from_millis(wait));
                let left: Vec<PathBuf> = files.iter().filter(|f| f.exists()).cloned().collect();
                // None: Windows asked, and the user said no.
                if left.is_empty() || store::recycle(&left).is_none_or(|all| all) {
                    return;
                }
            }
            tell(Problem::RecycleBin, Detail::None);
            let text = if files.iter().any(|f| f.exists() && f.to_string_lossy().encode_utf16().count() >= 260) {
                "Some files are still there: their names are too long for the Recycle Bin."
            } else {
                "Some files couldn't be moved to the Recycle Bin. Another program may be using them."
            };
            view.lock().unwrap_or_else(|e| e.into_inner()).notice("bad", text.into());
        });
    }

    /// Writes down how far a torrent is.
    fn note(&self, id: &str) {
        let (Some(b), Some(t)) = (&self.book, self.torrents.get(id)) else { return };
        if self.cfg.history && t.seen && t.n[at::META] == 1 {
            let size = t.n[at::SIZE];
            b.lock().unwrap_or_else(|e| e.into_inner()).progress(id, size, t.n[at::TOTAL_DOWN], t.n[at::UPLOADED], t.prefs.finished);
        }
    }

    fn save_book(&mut self) {
        self.last_book = Instant::now();
        let Some(b) = self.book.clone() else { return };
        for id in self.torrents.keys() {
            self.note(id);
        }
        if !b.lock().unwrap_or_else(|e| e.into_inner()).save() {
            log!("statistics and history: couldn't be saved");
            book_not_saved();
        }
    }

    /// The worker's counters only go up, and start at 0 with every worker.
    fn count(&mut self, f: &[&str]) {
        let Ok(c) = f.iter().map(|x| x.parse::<u64>()).collect::<Result<Vec<_>, _>>() else { return };
        let Ok(c) = <[u64; 10]>::try_from(c) else { return };
        let (since, last) = std::mem::replace(&mut self.counted, (Instant::now(), c));
        let d: [u64; 10] = std::array::from_fn(|i| c[i].saturating_sub(last[i]));
        let t: Traffic = [d[0].saturating_sub(d[2]), d[1].saturating_sub(d[3]), d[2], d[3], d[4], d[5], d[6], d[7], d[8], d[9]];
        if let Some(b) = &self.book {
            b.lock().unwrap_or_else(|e| e.into_inner()).add_traffic(if self.cfg.require_vpn { &self.cfg.vpn.friendly_name } else { "No VPN" }, since.elapsed().as_secs() + 1, &t);
        }
    }

    /// Tells the window what changed.
    fn publish(&mut self) {
        let light = Light {
            state: match self.state {
                State::NoVpn if self.vpn.is_some() => "starting",
                State::NoVpn if self.vpn_replaced => "vpn-replaced",
                State::NoVpn => "no-vpn",
                State::Starting | State::Naming | State::Checking => "connecting",
                State::Up if self.last_answer.is_none() => "silent",
                State::Up => "up",
                State::Failed => "failed",
            },
            vpn: self.cfg.vpn.friendly_name.clone(),
            port: self.port,
            dht_nodes: self.dht_nodes,
            incoming: self.incoming,
            outside: self.outside_total,
            slow: self.slow,
            unguarded: !self.cfg.require_vpn,
            none: self.cfg.without_vpn(),
            problem: String::new(),
        };
        let vpn = self.feeds_vpn();
        let feeds = (self.feeds_shown != (self.feeds.rev(), vpn)).then(|| {
            self.feeds_shown = (self.feeds.rev(), vpn);
            self.feeds_rev += 1;
            let mut b = self.feeds.board(true, vpn);
            b.rev = self.feeds_rev;
            b
        });
        let mut v = self.view.lock().unwrap_or_else(|e| e.into_inner());
        v.light = light;
        if let Some(b) = feeds {
            v.feeds = b;
        }
        for id in std::mem::take(&mut self.changed) {
            if let Some(t) = self.torrents.get(&id) {
                v.put(&id, t.row());
            }
        }
    }

    /// True if it changed.
    fn slow_check(&mut self) -> bool {
        let (d, m) = local_day_minute();
        let slow = self.cfg.slow_at(d, m);
        std::mem::replace(&mut self.slow, slow) != slow
    }

    /// Stops sharing what has been shared enough.
    fn stop_sharing(&mut self) {
        let (pct, min) = (self.cfg.stop_percent as i64, self.cfg.stop_minutes as i64);
        if pct == 0 && min == 0 {
            return;
        }
        let enough: Vec<String> = self
            .torrents
            .iter()
            .filter(|(_, t)| t.complete() && !t.prefs.paused && !t.prefs.enough && !t.prefs.forced)
            .filter(|(_, t)| {
                let part = (t.n[at::SIZE] / 100).max(1);
                (pct > 0 && t.n[at::UPLOADED] / part >= pct) || (min > 0 && t.shared_for() / 60 >= min)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in enough {
            if let Some(t) = self.torrents.get_mut(&id) {
                t.prefs.enough = true;
            }
            log!("torrent: {} has shared enough", short(&id));
            self.act(&id, Act::Pause);
        }
    }

    fn save_resume_blob(&mut self, id: &str, blob: &[u8]) {
        // Without its drive it looks as if nothing were there.
        let Some(info) = self.torrents.get(id).filter(|t| !t.held() && !t.again) else { return };
        self.writer.put(info.file.with_extension("resume"), Some(blob.to_vec()));
    }

    // ---------- events from the worker ----------

    fn handle(&mut self, m: FromWorker) {
        match m {
            FromWorker::Added(token, id) => {
                if let Some((file, reply, _, gone)) = self.adding.remove(&token) {
                    log!("torrent: added {}", short(&id));
                    let prefs = self.prefs_of(&file);
                    self.known_by_another_id(&file, &id);
                    let known = self.book.as_ref().is_some_and(|b| b.lock().unwrap_or_else(|e| e.into_inner()).had(&id));
                    let t = self.torrents.entry(id.clone()).or_default();
                    t.stuck = file.with_extension(relocate::NOTE).exists();
                    t.gone = gone;
                    // Its note may have become unreadable just now: then it stops as well.
                    let late = prefs.unread && !self.unread.held.contains(&file);
                    t.unread = (prefs.unread || self.unread.held.contains(&file)).then_some(BUSY);
                    t.damaged = self.unread.damaged.contains(&file);
                    t.known |= known;
                    if t.again {
                        (t.again, t.seen) = (false, false);
                        t.error.clear();
                    }
                    if t.held() {
                        t.error = if t.stuck { CUT_OFF } else if let Some(why) = t.unread { why } else { GONE }.into();
                    } else if t.damaged && prefs.paused {
                        t.error = DAMAGED.into();
                    }
                    let place = self.unread.places.remove(&file);
                    t.file = file;
                    t.prefs = prefs;
                    self.changed.insert(id.clone());
                    if late {
                        self.send(ToWorker::Command { id: id.clone(), what: "flags".into(), arg: 1 });
                    }
                    if let Some(place) = self.torrents.get_mut(&id).and_then(|t| t.back_to.take()).or(place) {
                        self.back_in_queue(&id, place);
                    }
                    if let Some(r) = reply {
                        let _ = r.send(Ok(id));
                    }
                    self.tell_past();
                }
            }
            FromWorker::AddFailed(token, e) => {
                if let Some((file, reply, _, _)) = self.adding.remove(&token) {
                    self.tell_past();
                    log!("torrent: couldn't add {}: {e}", file.file_name().unwrap_or_default().to_string_lossy());
                    if let Some(r) = reply {
                        self.drop_files(&file);
                        let _ = r.send(Err(e));
                    } else {
                        tell(Problem::TorrentRestore, Detail::None);
                        if !self.torrents.values().any(|t| t.file == file) {
                            self.unread.refused.insert(file.clone());
                        }
                        // One that had moved is in the list already.
                        if let Some((id, t)) = self.torrents.iter_mut().find(|(_, t)| t.file == file && (!t.seen || t.again)) {
                            t.again = false;
                            (t.seen, t.n[at::ERROR], t.error) = (true, 1, "It couldn't be started again. Close Honryuu and open it again.".into());
                            self.changed.insert(id.clone());
                        }
                    }
                }
            }
            FromWorker::Inspected(token, r) => {
                if let Some(reply) = self.inspecting.remove(&token) {
                    let _ = reply.send(r.and_then(|b| view::parse_info(&b).ok_or_else(|| "unreadable".into())));
                }
            }
            FromWorker::Making(token, done, all) => {
                if let Some((_, progress, _)) = self.making.as_ref().filter(|m| m.0 == token) {
                    progress.store((done as u64) << 32 | all as u64, Ordering::Relaxed);
                }
            }
            FromWorker::Made(token, r) => {
                if self.making.as_ref().is_some_and(|m| m.0 == token) {
                    let (_, _, reply) = self.making.take().unwrap();
                    let r = r.map_err(|e| match e.as_str() {
                        "stopped" => "Stopped.".to_string(),
                        "too big" => "Its list of files would be too big for a torrent. Share it in smaller parts.".to_string(),
                        _ => {
                            self.worker_log(format!("making a torrent: {e}"));
                            "It couldn't be read to the end. Check that nothing else has its files open, then try again.".to_string()
                        }
                    });
                    let _ = reply.send(r);
                }
            }
            FromWorker::Event { kind, text, blob } => self.handle_event(&kind, &text, blob),
            FromWorker::Probe(r) => self.worker_log(format!("box test: {r}")),
            FromWorker::Error(e) => self.worker_log(format!("worker says: {e}")),
            FromWorker::Fetched(token, r) => self.fetched(token, r),
            FromWorker::Ready(_) | FromWorker::Started => {}
        }
    }

    // ---------- search ----------

    fn search(&mut self, words: String, reply: Reply<Vec<search::Answer>>) {
        let words: String = words.trim().chars().filter(|c| !crate::proto::is_hidden(*c)).take(200).collect();
        if words.is_empty() {
            let _ = reply.send(Err("Type what to look for.".into()));
            return;
        }
        let sources: Vec<search::Source> = search::load(&self.home).into_iter().filter(|s| s.on).collect();
        if sources.is_empty() {
            let _ = reply.send(Err("Add a search source first: Settings, Search.".into()));
            return;
        }
        if let Some(old) = self.searching.take() {
            let _ = old.reply.send(Err("A new search started.".into()));
        }
        self.search_n = self.search_n.wrapping_add(1);
        let n = self.search_n;
        let vpn = self.feeds_vpn();
        let mut s = Searching { n, names: Vec::new(), answers: Vec::new(), until: Instant::now() + Duration::from_secs(search::SECONDS + 5), reply };
        for (i, src) in sources.iter().enumerate() {
            s.names.push(search::name(&src.url));
            let url = search::address(&src.url, &words);
            match search::place(&src.url) {
                Ok(search::Place::Web) if !Self::feeds_flow(vpn) || self.worker.is_none() => {
                    s.answers.push(Some(Err(search::reason(Self::feeds_wait(vpn), false))));
                }
                Ok(search::Place::Web) => {
                    s.answers.push(None);
                    self.token = self.token.wrapping_add(1);
                    self.fetches.insert(self.token, Fetching::Search(n, i, None));
                    self.send(ToWorker::Fetch { token: self.token, feed: true, url });
                }
                Ok(search::Place::Here(origin)) => {
                    s.answers.push(None);
                    self.token = self.token.wrapping_add(1);
                    self.here_jobs.insert(self.token, HereJob::Search(n, i, origin.clone()));
                    let (tx, token) = (self.here_tx.clone(), self.token);
                    std::thread::spawn(move || {
                        let _ = tx.send((token, search::local_get(&url, &origin, search::ANSWER_BYTES)));
                    });
                }
                Err(e) => s.answers.push(Some(Err(e))),
            }
        }
        log!("search: asking {} sources", sources.len());
        self.searching = Some(s);
    }

    fn search_get(&mut self, link: String, reply: Reply<search::Got>) {
        let link = link.trim().to_string();
        if let Some(m) = crate::feedxml::torrent_link(&link, true) {
            if m.starts_with("magnet:") {
                let _ = reply.send(Ok(search::Got::Magnet(m)));
            } else if !Self::feeds_flow(self.feeds_vpn()) || self.worker.is_none() {
                let _ = reply.send(Err(search::reason(Self::feeds_wait(self.feeds_vpn()), false)));
            } else {
                self.token = self.token.wrapping_add(1);
                self.fetches.insert(self.token, Fetching::Get(reply));
                self.send(ToWorker::Fetch { token: self.token, feed: false, url: m });
            }
            return;
        }
        // A link back to a source on this PC that's on, and only that.
        let origin = search::load(&self.home).into_iter().filter(|s| s.on).find_map(|s| match search::place(&s.url) {
            Ok(search::Place::Here(o)) if search::here_link(&link, &o).is_some() => Some(o),
            _ => None,
        });
        let Some(origin) = origin else {
            let _ = reply.send(Err("That link can't be used.".into()));
            return;
        };
        self.token = self.token.wrapping_add(1);
        self.here_jobs.insert(self.token, HereJob::Get(reply));
        let (tx, token) = (self.here_tx.clone(), self.token);
        std::thread::spawn(move || {
            let _ = tx.send((token, search::local_get(&link, &origin, feeds::TORRENT_BYTES)));
        });
    }

    /// What sources on this PC answered, and the search's end.
    fn search_tick(&mut self) {
        while let Ok((token, r)) = self.here_rx.try_recv() {
            match self.here_jobs.remove(&token) {
                None => {}
                Some(HereJob::Search(n, i, origin)) => {
                    let failed = match r {
                        // Read in the box, like a feed.
                        Ok(search::Local::Body(body)) if self.worker.is_some() => {
                            self.token = self.token.wrapping_add(1);
                            self.fetches.insert(self.token, Fetching::Search(n, i, Some(origin.clone())));
                            self.send(ToWorker::Read { token: self.token, origin, body });
                            None
                        }
                        Ok(search::Local::Body(_)) => Some(NOT_YET.to_string()),
                        Ok(search::Local::Magnet(_)) => Some(search::reason("answer", true)),
                        Err(code) => Some(search::reason(&code, true)),
                    };
                    if let (Some(e), Some(s)) = (failed, self.searching.as_mut().filter(|s| s.n == n)) {
                        if let Some(slot) = s.answers.get_mut(i) {
                            *slot = Some(Err(e));
                        }
                    }
                }
                Some(HereJob::Get(reply)) => {
                    let _ = reply.send(match r {
                        Ok(search::Local::Body(b)) if b.first() == Some(&b'd') && moving::files_of(&b).is_some() => Ok(search::Got::Torrent(b)),
                        Ok(search::Local::Body(_)) => Err(feeds::reason("torrent")),
                        Ok(search::Local::Magnet(m)) => Ok(search::Got::Magnet(m)),
                        Err(code) => Err(search::reason(&code, true)),
                    });
                }
            }
        }
        let done = self.searching.as_ref().is_some_and(|s| s.answers.iter().all(Option::is_some) || Instant::now() > s.until);
        if done {
            let s = self.searching.take().expect("there");
            let found: usize = s.answers.iter().map(|a| a.as_ref().map_or(0, |r| r.as_ref().map_or(0, Vec::len))).sum();
            log!("search: {found} results");
            let all = s.names.into_iter().zip(s.answers).map(|(name, a)| (name, a.unwrap_or_else(|| Err(format!("It didn't answer within {} seconds.", search::SECONDS))))).collect();
            let _ = s.reply.send(Ok(all));
        }
    }

    // ---------- feeds ----------

    /// "up": feeds are read. "no-vpn": not now. "unguarded": never, because
    /// "Only download through a VPN" is off and the box would go around it.
    /// Somebody who said they use no VPN has none to go around: "direct", or "offline".
    fn feeds_vpn(&self) -> &'static str {
        let ready = self.vpn.is_some() && self.worker.is_some() && self.state != State::NoVpn && self.names_told;
        match (self.cfg.require_vpn, self.cfg.without_vpn()) {
            (true, _) => if ready { "up" } else { "no-vpn" },
            (false, true) => if ready { "direct" } else { "offline" },
            (false, false) => "unguarded",
        }
    }

    fn feeds_flow(how: &str) -> bool {
        matches!(how, "up" | "direct")
    }

    /// Why not, in `search::reason`'s words.
    fn feeds_wait(how: &str) -> &'static str {
        match how {
            "unguarded" => "unguarded",
            "direct" | "offline" => "offline",
            _ => "novpn",
        }
    }

    /// Asks the box to read the feeds that are due, and looks after found ones on their way.
    fn feeds_tick(&mut self) {
        if Self::feeds_flow(self.feeds_vpn()) && !self.leaving.hurry() {
            for (id, url) in self.feeds.due(crate::unix_now()) {
                self.token = self.token.wrapping_add(1);
                self.fetches.insert(self.token, Fetching::Feed(id));
                self.send(ToWorker::Fetch { token: self.token, feed: true, url });
            }
        }
        let mut i = 0;
        while i < self.feed_adds.len() {
            let r = match self.feed_adds[i].1.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Ok(r) => r,
                // The worker went before it answered. The file is in our folder: it comes with the next one.
                Err(mpsc::TryRecvError::Disconnected) => Ok(String::new()),
            };
            let (n, _, by_itself) = self.feed_adds.swap_remove(i);
            let title = self.feeds.get(n).map(|f| f.entry.title.clone()).unwrap_or_default();
            match r {
                Ok(_) => {
                    log!("feeds: a found one was added{}", if by_itself { " by itself" } else { "" });
                    if by_itself {
                        self.notice("info", format!("From your feeds: “{title}”."));
                    }
                    self.feeds.added(n, Ok(()));
                }
                Err(e) => {
                    if by_itself {
                        self.notice("bad", format!("Your feeds found “{title}”, but it couldn't be added: {e}"));
                    }
                    self.feeds.added(n, Err(e));
                }
            }
        }
    }

    fn feeds_then(&mut self, then: Vec<Then>) {
        for Then::Add(n, by_itself) in then {
            self.add_found(n, by_itself);
        }
    }

    /// The same way into the list as one added by hand: the limit, the folder,
    /// and a wait for a look at its files.
    fn add_found(&mut self, n: u64, by_itself: bool) {
        let Some(link) = self.feeds.get(n).map(|f| f.entry.link.clone()) else { return };
        if self.worker.is_none() || !Self::feeds_flow(self.feeds_vpn()) {
            self.feeds.back(n);
            if !by_itself {
                self.notice("bad", format!("It can't be added without the VPN. {NOT_YET}"));
            }
            return;
        }
        if link.starts_with("magnet:") {
            let file = self.torrents_dir().join(rand::name()).with_extension("magnet");
            // Its files are seen once they're known (torrent_file): then it waits, or starts.
            let prefs = Prefs { added: crate::unix_now(), folder: self.cfg.download_dir.clone(), look: true, choose: if by_itself { 3 } else { 0 }, ..Prefs::default() };
            let (tx, rx) = mpsc::channel();
            self.take_in(&file, link.as_bytes(), &prefs, &[], tx);
            self.feed_adds.push((n, rx, by_itself));
        } else {
            self.token = self.token.wrapping_add(1);
            self.fetches.insert(self.token, Fetching::Torrent(n, by_itself));
            self.send(ToWorker::Fetch { token: self.token, feed: false, url: link });
        }
    }

    /// What the box read. Never trusted: entries are checked again, a .torrent is read again.
    fn fetched(&mut self, token: u32, r: Result<Vec<u8>, String>) {
        let now = crate::unix_now();
        match self.fetches.remove(&token) {
            None => {}
            Some(Fetching::Search(n, i, here)) => {
                let now_r = r.map(|b| feeds::decode_from(&b, now, here.as_deref())).map_err(|code| search::reason(&code, here.is_some()));
                if let Some(s) = self.searching.as_mut().filter(|s| s.n == n) {
                    if let Some(slot) = s.answers.get_mut(i) {
                        *slot = Some(now_r);
                    }
                }
            }
            Some(Fetching::Get(reply)) => {
                let _ = reply.send(match r {
                    Ok(b) if b.len() <= feeds::TORRENT_BYTES && b.first() == Some(&b'd') && moving::files_of(&b).is_some() => Ok(search::Got::Torrent(b)),
                    Ok(_) => Err(feeds::reason("torrent")),
                    Err(code) => Err(search::reason(&code, false)),
                });
            }
            Some(Fetching::Feed(id)) => {
                let r = r.map(|b| feeds::decode(&b, now));
                let read = match &r {
                    Ok(e) => format!("{} entries", e.len()),
                    Err(code) => feeds::reason(code),
                };
                let torrents = &self.torrents;
                let (new, then) = self.feeds.read(id, r, now, &|h| torrents.contains_key(h));
                log!("feeds: feed {id} read: {read}; {new} new found");
                if new > 0 && then.is_empty() {
                    let all = self.feeds.waiting();
                    self.notice("info", if new == 1 { "Your feeds found a new one. It waits for your OK in Settings, under Feeds.".into() } else { format!("Your feeds found {new} new ones ({all} wait). They wait for your OK in Settings, under Feeds.") });
                }
                self.feeds_then(then);
            }
            Some(Fetching::Torrent(n, by_itself)) => {
                let b = match r {
                    Ok(b) if b.len() <= feeds::TORRENT_BYTES as usize && b.first() == Some(&b'd') && moving::files_of(&b).is_some() => b,
                    Ok(_) => return self.found_failed(n, by_itself, feeds::reason("torrent")),
                    Err(code) => return self.found_failed(n, by_itself, feeds::reason(&code)),
                };
                let file = self.torrents_dir().join(rand::name()).with_extension("torrent");
                let mut prefs = Prefs { added: now, folder: self.cfg.download_dir.clone(), look: true, choose: if by_itself { 3 } else { 0 }, ..Prefs::default() };
                if wait_for_choice(&mut prefs, &b) {
                    self.notice("bad", "Something your feeds found has a file that can run something on your PC. It waits until you've chosen its files.".into());
                }
                let (tx, rx) = mpsc::channel();
                self.take_in(&file, &b, &prefs, &[], tx);
                self.feed_adds.push((n, rx, by_itself));
            }
        }
    }

    fn found_failed(&mut self, n: u64, by_itself: bool, why: String) {
        if by_itself {
            let title = self.feeds.get(n).map(|f| f.entry.title.clone()).unwrap_or_default();
            self.notice("bad", format!("Your feeds found “{title}”, but its .torrent couldn't be fetched: {why}"));
        }
        self.feeds.added(n, Err(why));
    }

    /// A magnet link can know a torrent by its older id only. Once the files are
    /// known it goes by the other one.
    fn known_by_another_id(&mut self, file: &Path, id: &str) {
        let Some(old) = self.torrents.iter().find(|(i, t)| *i != id && t.file == file).map(|(i, _)| i.clone()) else { return };
        let Some(t) = self.torrents.remove(&old) else { return };
        self.view.lock().unwrap_or_else(|e| e.into_inner()).take(&old);
        if let Some(b) = &self.book {
            b.lock().unwrap_or_else(|e| e.into_inner()).forget(std::slice::from_ref(&old));
        }
        self.changed.remove(&old);
        self.torrents.entry(id.into()).or_insert(t);
    }

    /// Writes a line the worker caused, but only so many a minute.
    fn worker_log(&mut self, line: String) {
        if self.lines_since.elapsed() > Duration::from_secs(60) {
            if self.lines > WORKER_LINES {
                log!("worker: {} more lines not shown", self.lines - WORKER_LINES);
            }
            self.lines = 0;
            self.lines_since = Instant::now();
        }
        self.lines = self.lines.saturating_add(1);
        if self.lines <= WORKER_LINES {
            log!("{line}");
        }
    }

    fn handle_event(&mut self, kind: &str, text: &str, blob: Option<Vec<u8>>) {
        let f: Vec<&str> = text.split(' ').collect();
        match kind {
            "listen_ok" if f.len() == 3 => {
                let (Ok(ip), Ok(port)) = (f[1].parse::<IpAddr>(), f[2].parse::<u16>()) else { return };
                let place = if self.vpn_addrs().contains(&ip) { "on the VPN" } else { "OUTSIDE THE VPN" };
                self.worker_log(format!("listening: {} port {port} {place}", f[0]));
                match f[0] {
                    "tcp" => self.listen_tcp = Some((ip, port)),
                    "utp" => self.listen_utp = Some((ip, port)),
                    _ => {}
                }
            }
            "listen_fail" => {
                self.worker_log(format!("listening failed: {text}"));
                if self.state == State::Checking {
                    self.listen_failed = true;
                }
            }
            "incoming" => {
                self.incoming += 1;
                count(&mut self.incoming_by, f.first().unwrap_or(&"").chars().take(20).collect(), 12);
                self.answered("someone connected to us");
            }
            "peer_end" => count(&mut self.ends, text.chars().take(200).collect(), 500),
            // The worker's word is only used to say it once per drive, not more than 30 times at all.
            "unmarked" => {
                if self.unmarked.len() < 30 && self.unmarked.insert(text.chars().take(3).collect()) {
                    tell(Problem::Unmarked, Detail::None);
                    self.notice("bad", "Downloaded files couldn't be marked as coming from the internet on one of your drives. Windows then doesn't warn when such a file is opened: be careful with programs from there.".into());
                }
            }
            "dht_nodes" => {
                let n = f.first().and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
                if n > 0 && self.dht_nodes == 0 {
                    self.answered("DHT answered");
                }
                self.dht_nodes = n;
            }
            "tracker_error" => {
                let why = text.split_once(' ').map(|x| x.1).unwrap_or("");
                count(&mut self.ends, format!("tracker: {}", why.chars().take(200).collect::<String>()), 500);
            }
            "dht_reply" | "tracker_reply" => self.answered(if kind == "dht_reply" { "DHT reply" } else { "tracker reply" }),
            "dht_bootstrap" => {
                self.worker_log("DHT: bootstrap finished".into());
                // Now there are people to ask; don't wait for the next round.
                if self.state == State::Up {
                    self.send(ToWorker::Reannounce);
                }
            }
            "resume" => {
                if let (Some(id), Some(b)) = (f.first(), blob) {
                    if b.len() <= MAX_LINE {
                        self.last_resume_at = Instant::now();
                        self.save_resume_blob(id, &b);
                        self.let_go(id);
                    }
                }
            }
            // Only torrents we gave it ourselves, here and below.
            "finished" => {
                // A magnet link only gets its list of files, and is "finished" then.
                // One that waits for a choice wants nothing yet, so it has everything it wants.
                if self.torrents.get(f[0]).is_none_or(|t| t.again || !is_torrent(&t.file) || t.waits_for_choice()) {
                    return;
                }
                self.worker_log(format!("torrent: {} finished", short(f[0])));
                if self.torrents.get(f[0]).is_some_and(|t| t.file.with_extension("names").exists()) {
                    self.send(ToWorker::Command { id: f[0].to_string(), what: "name".into(), arg: 0 });
                }
                if let Some(t) = self.torrents.get_mut(f[0]).filter(|t| t.prefs.finished == 0) {
                    t.prefs.finished = crate::unix_now();
                    // It only had to arrive soon. Now it shares when it's its turn, like the others.
                    let back = std::mem::take(&mut t.prefs.forced);
                    t.prefs.save_soon(&t.file, &self.writer);
                    let (name, arg) = (t.name.clone(), t.prefs.flags());
                    self.notice("good", name);
                    if back {
                        self.changed.insert(f[0].into());
                        self.send(ToWorker::Command { id: f[0].into(), what: "flags".into(), arg });
                        self.tell_past();
                    }
                }
            }
            "torrent" if f.len() == 1 + at::COUNT => {
                let up = self.state == State::Up && !self.sleep_announced;
                if let Some(t) = self.torrents.get_mut(f[0]).filter(|t| !t.again) {
                    let before = t.n[at::DONE];
                    for (to, from) in t.n.iter_mut().zip(&f[1..]) {
                        *to = if *from == "error" { 1 } else { from.parse().unwrap_or(0) };
                    }
                    // After a disk problem libtorrent goes on without saying
                    // so. It's only over once something was written again.
                    if t.n[at::ERROR] == 0 && t.n[at::DONE] > before {
                        t.error.clear();
                    }
                    t.seen = true;
                    t.told = up.then(Instant::now);
                    self.changed.insert(f[0].to_string());
                }
            }
            "name" => {
                if let Some((id, name)) = text.split_once(' ') {
                    if let Some(t) = self.torrents.get_mut(id) {
                        t.own = name.chars().take(300).collect();
                        t.name = if t.prefs.name.is_empty() { t.own.clone() } else { t.prefs.name.clone() };
                        self.changed.insert(id.to_string());
                        if let (Some(b), true) = (&self.book, self.cfg.history) {
                            b.lock().unwrap_or_else(|e| e.into_inner()).here(id, t.prefs.added, &t.name, t.prefs.had);
                        }
                    }
                }
            }
            "traffic" => self.count(&f),
            "about" => {
                let (Some(t), Some(b)) = (self.torrents.get_mut(f[0]), blob) else { return };
                let b = String::from_utf8_lossy(&b);
                let mut l = b.split('\n');
                t.private = l.next() == Some("1");
                let link = l.next().unwrap_or("");
                t.hosts = l.filter(|h| !h.is_empty()).take(50).map(|h| clean(h.into(), 200)).collect();
                self.changed.insert(f[0].to_string());
                if let (Some(b), true) = (&self.book, self.cfg.history) {
                    b.lock().unwrap_or_else(|e| e.into_inner()).about(f[0], t.private, link);
                }
            }
            "metadata" => {
                if let Some(t) = self.torrents.get_mut(f[0]).filter(|t| !is_torrent(&t.file)) {
                    t.again = true;
                    self.changed.insert(f[0].into());
                    self.send(ToWorker::Command { id: f[0].to_string(), what: "torrent".into(), arg: 0 });
                }
            }
            "torrent_file" => {
                // A magnet link knows its files now. From here on it's a .torrent and gets
                // added like one: only then does it write anything.
                // It stops there and waits for the user to see its files and choose (`Chosen`).
                if let (Some(t), Some(b)) = (self.torrents.get_mut(f[0]), blob) {
                    let new = t.file.with_extension("torrent");
                    if new == t.file {
                        return;
                    }
                    let mut prefs = t.prefs.clone();
                    let held = wait_for_choice(&mut prefs, &b);
                    // Its choice is written down before it's a .torrent: never one that runs by itself.
                    if b.len() <= 32 * 1024 * 1024 && prefs.save(&t.file) && store::write_whole(&new, &b) {
                        t.prefs = prefs;
                        let _ = fs::remove_file(&t.file);
                        self.added_files.remove(&t.file);
                        self.added_files.insert(new.clone());
                        t.file = new;
                        if held {
                            let name = t.name.clone();
                            self.notice("bad", format!("“{name}” from your feeds has a file that can run something on your PC. It waits until you've chosen its files."));
                        }
                        self.get_again(f[0]);
                    } else {
                        (t.again, t.seen, t.error) = (false, true, "Its list of files couldn't be saved. Is the disk full? Close Honryuu and open it again.".into());
                        self.changed.insert(f[0].into());
                    }
                }
            }
            // No blob = an empty list.
            "files" | "trackers" | "people" => self.answer(f[0], kind, &blob.unwrap_or_default()),
            "removed" => {
                self.bin(f[0]);
                let file = self.torrents.get(f[0]).filter(|t| t.again && is_torrent(&t.file)).map(|t| t.file.clone());
                if let Some(file) = file {
                    self.save_files(Duration::from_secs(5), Duration::from_millis(300));
                    if let Err(e) = self.add_file(file.clone(), None) {
                        // Only busy: it's tried again soon, and until then it's still on its way.
                        if self.unread.later.contains_key(&file) {
                            return;
                        }
                        log!("torrent: {} couldn't be added again ({e})", short(f[0]));
                        tell(Problem::TorrentRestore, Detail::None);
                        if let Some(t) = self.torrents.get_mut(f[0]) {
                            (t.again, t.seen, t.error) = (false, true, e);
                            self.changed.insert(f[0].into());
                        }
                    }
                }
                if self.moving.as_ref().is_some_and(|m| m.id == f[0] && matches!(m.step, Step::LettingGo(_))) {
                    self.go();
                }
            }
            "torrent_error" | "file_error" => {
                if let Some((id, why)) = text.split_once(' ') {
                    if let Some(t) = self.torrents.get_mut(id) {
                        t.error = why.chars().take(300).collect();
                        self.changed.insert(id.to_string());
                    }
                }
                self.worker_log(format!("{kind}: {text}"));
                if kind == "file_error" {
                    tell(Problem::DownloadWrite, Detail::None);
                }
            }
            "resume_fail" | "add_error" => {
                self.worker_log(format!("{kind}: {text}"));
                // The .torrent of a magnet link was asked for, and won't come.
                if let Some(t) = self.torrents.get_mut(f[0]).filter(|t| t.again && !is_torrent(&t.file)) {
                    (t.again, t.seen, t.error) = (false, true, "Its list of files couldn't be read. Close Honryuu and open it again.".into());
                    self.changed.insert(f[0].into());
                }
            }
            _ => {}
        }
    }

    fn answered(&mut self, what: &str) {
        if self.last_answer.is_none() && self.state == State::Up {
            log!("check: {what} — the connection works ({} after it came up)", ago(self.state_since));
        }
        self.last_answer = Some(Instant::now());
        self.answer_restarts = 0;
    }

    // ---------- the VPN ----------

    fn vpn_addrs(&self) -> Vec<IpAddr> {
        self.vpn.as_ref().map(|a| a.addresses()).unwrap_or_default()
    }

    /// Addresses a socket may use: the VPN's own, plus earlier VPN addresses
    /// that no other adapter has now (a socket left on one of those can't send).
    fn allowed_addrs(&self) -> Option<Vec<IpAddr>> {
        let mut v = self.vpn.as_ref().map(|a| a.all.clone()).unwrap_or_default();
        let all = adapters::list();
        if all.is_empty() {
            return None;
        }
        let others: HashSet<IpAddr> = all.iter()
            .filter(|a| !a.guid.eq_ignore_ascii_case(&self.cfg.vpn.guid))
            .flat_map(|a| a.all.clone())
            .collect();
        v.retain(|a| !a.is_unspecified() && !others.contains(a));
        v.extend(self.known_vpn_addrs.iter().filter(|a| !a.is_unspecified() && !others.contains(a)));
        Some(v)
    }

    fn vpn_usable(a: &Adapter) -> bool {
        a.up && a.if_index != 0 && a.ipv4.first().is_some_and(|ip| !ip.is_unspecified())
    }

    fn same_route(v: &Adapter, f: &Adapter) -> bool {
        (&v.ipv4, &v.ipv6, &v.guid, v.if_index, v.ipv6_if_index, &v.dns, &v.gateways)
            == (&f.ipv4, &f.ipv6, &f.guid, f.if_index, f.ipv6_if_index, &f.dns, &f.gateways)
    }

    /// The VPN as Windows shows it at this moment. With "Only download through a VPN" off, whatever
    /// Windows uses for the internet takes its place.
    fn way_now(&self) -> Option<Adapter> {
        #[cfg(test)]
        if let Some(a) = &self.made_up {
            return a.clone();
        }
        if self.cfg.require_vpn { adapters::find(&self.cfg.vpn) } else { adapters::default_route() }
    }

    // A port request or a name lookup can take several seconds. Don't act on
    // the old adapter after waiting, even if its address is still present.
    fn still_current(&self, a: &Adapter) -> bool {
        let now = self.way_now();
        now.is_some_and(|v| Self::vpn_usable(&v) && Self::same_route(a, &v))
            && !self.sleep_announced && power::counts() == self.power_counts
            && power::asleep_ms().saturating_sub(self.asleep_ms) <= 2000
    }

    fn gateway(&self, a: &Adapter) -> Ipv4Addr {
        if let Some(g) = self.cfg.natpmp_gateway {
            return g;
        }
        let v4 = |v: &Vec<IpAddr>| v.iter().find_map(|i| if let IpAddr::V4(x) = i { Some(*x) } else { None });
        v4(&a.gateways)
            .filter(|g| !g.is_unspecified())
            .or_else(|| v4(&a.dns))
            .unwrap_or(Ipv4Addr::new(10, 2, 0, 1))
    }

    fn set_state(&mut self, s: State, why: &str) {
        if matches!(s, State::Up | State::NoVpn | State::Failed) {
            self.check_attempt = 1; // the next trouble starts counting afresh
        }
        if self.state != s {
            log!("state: {:?} -> {:?} ({why})", self.state, s);
        }
        if let Some(w) = self.wake.as_mut() {
            if s == State::Up {
                w.up_at = Some(Instant::now());
            } else if w.up_at.take().is_some() {
                w.drops += 1;
            }
        }
        self.state = s;
        self.state_since = Instant::now();
        // Only the two that ask wait for the answer.
        if !matches!(s, State::Starting | State::Up) {
            self.port_ask = None;
        }
        if s != State::Naming {
            self.names_ask = None;
        }
        if s == State::Up {
            self.torrents.values_mut().filter(|t| t.seen && t.told.is_none()).for_each(|t| t.told = Some(Instant::now()));
        }
    }

    fn sum(&self, what: usize) -> i64 {
        self.torrents.values().map(|t| t.n[what]).fold(0, i64::saturating_add)
    }

    fn done_bytes(&self) -> i64 {
        self.sum(at::DONE)
    }

    /// A wake only counts as survived once the connection has stayed up for
    /// 45 seconds, somebody has answered and the DHT is joined again.
    fn finish_wake(&mut self) {
        let ready = match &self.wake {
            Some(w) => w.up_at.map(|t| t.elapsed() > Duration::from_secs(45)).unwrap_or(false) && self.last_answer.is_some() && self.enough_found(),
            None => false,
        };
        if !ready {
            return;
        }
        let Some(w) = self.wake.take() else { return };
        let back = w.up_at.map(|t| t.duration_since(w.at).as_secs_f32()).unwrap_or(0.0);
        let line = format!(
            "{} wake={} slept={}s back_after={back:.1}s stable=yes answered=yes dht_nodes={} vpn_reset_seen={} drops_after={} port_before={} port_now={} got_kB={} outside_vpn={}",
            log::stamp(),
            w.n,
            w.slept_s,
            self.dht_nodes,
            w.vpn_gone_seen,
            w.drops,
            w.port_before.map(|p| p.to_string()).unwrap_or("-".into()),
            self.port.map(|p| p.to_string()).unwrap_or("-".into()),
            self.done_bytes().saturating_sub(w.done_before) / 1024,
            self.outside_total - w.outside_before
        );
        log!("wake {} result: back after {back:.1} s and stayed up", w.n);
        self.wake_line(&line);
    }

    /// For the sleep tests.
    fn wake_line(&self, line: &str) {
        if !log::TESTING {
            return;
        }
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(self.home.join("wakes.log")) {
            let _ = writeln!(f, "{line}");
        }
    }

    /// Closes everything: no listening, no connections, paused.
    fn go_quiet(&mut self) {
        // Also before sleep, and when the VPN changed: whoever asked for a port or for names then gets no answer.
        self.port_ask = None;
        self.names_ask = None;
        // From here on nothing is shared, so that time doesn't count.
        for t in self.torrents.values_mut() {
            t.n[at::SHARED_FOR] = t.shared_for();
            t.told = None;
        }
        self.names_told = false;
        if self.cfg.require_vpn && self.worker.as_ref().is_some_and(|w| w.frozen() || w.unsent.load(Ordering::Relaxed) > MAX_WAITING) {
            // A pause behind a blocked pipe cannot be relied on.
            self.stop_unverified(Problem::EngineSilent);
        } else {
            self.send(ToWorker::Names(None));
            self.send(ToWorker::Pause);
            let s = self.settings(false);
            self.send(ToWorker::Settings(s));
            self.send(ToWorker::SaveResume { only_if_needed: true });
        }
        self.listen_tcp = None;
        self.listen_utp = None;
        self.last_answer = None;
        self.dht_nodes = 0;
    }

    /// Most VPNs have no ports and never answer, and waiting for them holds everything
    /// up for seconds: without a port we ask less and less often, at last every 12 minutes.
    fn renew_every(&self) -> Duration {
        if self.port.is_some() { RENEW_EVERY } else { RENEW_EVERY * (1 << self.no_ports.saturating_sub(1).min(4)) }
    }

    /// None while it's still being asked. The answer can take many seconds, and nobody has to wait for it here.
    fn natpmp_round(&mut self, a: &Adapter) -> Option<Result<u16, natpmp::Error>> {
        let (gw, port, test) = (self.gateway(a), self.local_port, self.test_endpoint);
        if !self.port_ask.as_ref().is_some_and(|p| p.fits(a, (gw, port))) {
            // An answer to another question, from before the VPN changed for example, counts for nothing.
            self.port_ask = None;
            // The one before ends within a moment. Until then nobody else asks.
            let busy = Busy::new(&self.port_busy)?;
            return match Aside::new("port", a, (gw, port), busy, move |ip, index, stop| ask_port(ip, index, gw, port, test, stop)) {
                Ok(p) => {
                    self.port_ask = Some(p);
                    None
                }
                Err(e) => Some(Err(natpmp::Error::Socket(e))),
            };
        }
        let answer = match self.port_ask.as_ref()?.answer.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Ok(r) => r,
            Err(mpsc::TryRecvError::Disconnected) => Err(natpmp::Error::NoAnswer),
        };
        self.port_ask = None;
        // Gone or changed since we looked: the next look at everything sees that too, and asks again.
        if answer.is_ok() && !self.still_current(a) {
            return None;
        }
        Some(answer.map(|x| self.port_given(x)))
    }

    fn port_given(&mut self, PortAnswer { udp, tcp, seen }: PortAnswer) -> u16 {
        if udp.public_port != tcp.public_port {
            log!("port: the VPN gave different ports for UDP ({}) and TCP ({}); using TCP's", udp.public_port, tcp.public_port);
        }
        if tcp.private_port != self.local_port || udp.private_port != self.local_port {
            // This VPN doesn't deliver to a port we choose: use its number here too.
            log!("port: the VPN delivers visitors to port {} (UDP {}) instead of ours", tcp.private_port, udp.private_port);
            self.local_port = if tcp.private_port != 0 { tcp.private_port } else { tcp.public_port };
        }
        if let Some(old) = self.natpmp_epoch {
            if tcp.epoch < old {
                log!("port: the VPN gateway restarted (its clock went back)");
            }
        }
        self.natpmp_epoch = Some(tcp.epoch);
        self.no_ports = 0;
        if let Some(ip) = seen {
            let _ = fs::write(self.home.join("test-endpoint.txt"), format!("{ip}:{}", tcp.public_port));
        }
        // The same port next time: the VPN then hands out the same place again
        // instead of counting a new one.
        if self.saved_port != self.local_port {
            self.saved_port = self.local_port;
            store::write_whole(&self.home.join("port.txt"), self.local_port.to_string().as_bytes());
        }
        tcp.public_port
    }

    /// Takes another port of our own, unless the user fixed one.
    fn new_local_port(&mut self) {
        if self.cfg.natpmp || self.cfg.manual_port == 0 {
            self.local_port = rand::local_port();
            log!("recover: taking another port on this PC ({})", self.local_port);
        }
    }

    /// The VPN adapter's own name server.
    fn name_server(&self, a: &Adapter) -> Ipv4Addr {
        a.name_server(!self.cfg.require_vpn).unwrap_or_else(|| self.gateway(a))
    }

    /// None while they're still being looked up. Nothing to look up is an answer too.
    fn names_round(&mut self, a: &Adapter) -> Option<Option<Names>> {
        let known = !self.bootstrap.is_empty() && self.bootstrap_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3600));
        if !self.cfg.dht || known {
            self.names_ask = None;
            return Some(None);
        }
        let server = self.name_server(a);
        if !self.names_ask.as_ref().is_some_and(|n| n.fits(a, (server, dns::PORT))) {
            self.names_ask = None;
            // The one before ends within a moment. Until then nobody else asks.
            let busy = Busy::new(&self.names_busy)?;
            return match Aside::new("names", a, (server, dns::PORT), busy, move |ip, index, stop| ask_names(ip, index, server, stop)) {
                Ok(n) => {
                    self.names_ask = Some(n);
                    None
                }
                Err(e) => Some(Some(Names { nodes: Vec::new(), failed: vec![e.to_string()] })),
            };
        }
        let names = match self.names_ask.as_ref()?.answer.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Ok(n) => n,
            Err(mpsc::TryRecvError::Disconnected) => Names::default(),
        };
        self.names_ask = None;
        Some(Some(names))
    }

    fn names_given(&mut self, n: Names) {
        for e in &n.failed {
            log!("DHT: couldn't look up a start node through the VPN: {e}");
        }
        log!("DHT: {} start nodes looked up through the VPN", n.nodes.len());
        if !n.nodes.is_empty() {
            self.bootstrap = n.nodes.join(",");
            self.bootstrap_at = Some(Instant::now());
        }
    }

    /// The last step before the connections open. It can take many seconds, and nobody has to wait for it here.
    fn name_and_listen(&mut self, a: &Adapter) {
        let answer = self.names_round(a);
        // Whatever was heard counts for nothing once the VPN went or changed.
        if self.leaving.asked() || !self.still_current(a) {
            self.go_quiet();
            self.set_state(State::NoVpn, "changed during lookup");
            return;
        }
        let Some(names) = answer else { return };
        if let Some(n) = names {
            self.names_given(n);
        }
        self.apply_listen(false);
        self.set_state(State::Checking, "opening connections on the VPN");
    }

    fn apply_listen(&mut self, reopen: bool) {
        if reopen {
            let s = self.settings(false);
            self.send(ToWorker::Settings(s));
        }
        self.listen_tcp = None;
        self.listen_utp = None;
        self.listen_failed = false;
        let names = self.vpn.as_ref().map(|a| (self.name_server(a), a.ipv4[0], a.if_index));
        self.names_told = names.is_some();
        self.send(ToWorker::Names(names));
        let s = self.settings(true);
        self.send(ToWorker::Settings(s));
    }

    /// Asks Windows which sockets the worker has, and checks every one is on
    /// the VPN. Returns (tcp listening on port, udp on port).
    fn watch_sockets(&mut self) -> (bool, bool) {
        let Some(w) = self.worker.as_ref() else { return (false, false) };
        let pid = w.boxed.pid;
        let allowed = self.allowed_addrs();
        let socks = sockets::of_process(pid);
        // We open none outside. But a window of Windows can load other people's parts into
        // our process, and what those do isn't the worker's fault: only tests look.
        let own = if log::TESTING { sockets::of_process(std::process::id()) } else { Some(Vec::new()) };
        let (Some(allowed), Some(socks), Some(own)) = (allowed, socks, own) else {
            if self.cfg.require_vpn {
                self.stop_unverified(Problem::SocketCheck);
            }
            return (false, false);
        };
        let mut outside = Vec::new();
        for s in socks.iter().chain(own.iter()) {
            if sockets::classify(s, &allowed) == Where::Outside {
                outside.push(format!("{:?} port {}", s.kind, s.port));
            }
        }
        // Switched off, there's nothing to keep to.
        if !outside.is_empty() && self.cfg.require_vpn {
            self.outside_total += outside.len() as u64;
            log!("ALERT: {} socket(s) outside the VPN: {} — ending the worker at once", outside.len(), outside.join(", "));
            self.stop_unverified(Problem::OutsideVpn);
            return (false, false);
        }
        let vpn = self.vpn_addrs();
        let port = Some(self.local_port);
        let tcp = socks.iter().any(|s| s.kind == Kind::TcpListen && vpn.contains(&s.local) && Some(s.port) == port);
        let udp = socks.iter().any(|s| s.kind == Kind::Udp && vpn.contains(&s.local) && Some(s.port) == port);
        (tcp, udp)
    }

    fn stop_unverified(&mut self, why: Problem) {
        if let Some(mut w) = self.worker.take() {
            w.boxed.kill();
        }
        self.listen_tcp = None;
        self.listen_utp = None;
        self.names_told = false;
        self.last_failed_try = Instant::now();
        self.set_state(State::Failed, "the connections could not be verified");
        tell(why, Detail::None);
    }

    // ---------- the loop ----------

    pub fn run(&mut self) -> i32 {
        log!(
            "Honryuu download part {} starting (process {}). VPN: \"{}\". Only through the VPN: {}.",
            env!("CARGO_PKG_VERSION"),
            std::process::id(),
            self.cfg.vpn.friendly_name,
            if self.cfg.require_vpn { "on" } else { "off" }
        );
        if !self.cfg.require_vpn {
            log!("\"Only download through a VPN\" is OFF: everything goes through the PC's own internet connection");
        }
        if !power::register() {
            log!("note: Windows didn't accept our sleep/wake subscription; checking the clock only");
            tell(Problem::Sleep, Detail::None);
        }
        let _ = fs::create_dir_all(self.torrents_dir());
        // Unfinished writes have unique names. A .tmp suffix is not proof of ownership.
        relocate::recover(&self.torrents_dir());
        if let Err(e) = self.start_worker() {
            self.no_start(&e);
        }
        self.go_on()
    }

    fn go_on(&mut self) -> i32 {
        loop {
            let file = self.home.join("stop");
            // Somebody waits for an answer: look more often.
            let waiting = !(self.adding.is_empty() && self.inspecting.is_empty() && self.asks.is_empty() && self.making.is_none() && self.searching.is_none());
            if !self.commands(Duration::from_millis(if waiting { 4 } else { 100 })) || (self.window.is_none() && file.exists()) {
                let _ = fs::remove_file(file);
                self.finish();
                return 0;
            }
            self.drain();
            self.move_on();
            if self.last_tick.elapsed() >= TICK || self.port_ask.as_mut().is_some_and(Aside::just_answered) || self.names_ask.as_mut().is_some_and(Aside::just_answered) {
                self.last_tick = Instant::now();
                self.tick();
                // Outside tick(), which can end early (no VPN, sleep): a search always gets its answer.
                self.search_tick();
                if self.window.is_none() {
                    self.write_status();
                }
            }
            self.publish();
        }
    }

    /// Saves everything and ends the worker, in a few seconds at most. When
    /// Windows shuts down: in about two, also with a frozen worker.
    fn finish(&mut self) {
        self.leaving.say(false); // also stopped by a file, or by a window that's gone
        self.port_ask = None;
        self.names_ask = None;
        if let Some(m) = &self.moving {
            m.progress.stop.store(true, Ordering::Relaxed);
        }
        self.go_quiet();
        // In a hurry, first what needs no answer from the worker.
        let early = self.leaving.hurry();
        if early {
            self.save_order();
            self.save_book();
        }
        let start = Instant::now();
        self.last_resume_at = start;
        while self.worker.is_some() {
            let (most, quiet) = if self.leaving.hurry() { (1000, 300) } else { (3000, 600) };
            if start.elapsed() >= Duration::from_millis(most) || self.last_resume_at.elapsed() >= Duration::from_millis(quiet) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            self.drain();
        }
        if !early {
            self.save_order();
            self.save_book();
        }
        self.stop_worker("asked to stop");
        self.end_move();
        if !self.save_files(Duration::from_secs(15), Duration::from_millis(600)) {
            log!("not everything could be saved in time; some progress is checked again next time");
            tell(Problem::ProgressSave, Detail::None);
        }
        // Nobody has to wait for this one: without us it runs out in a minute.
        if self.leaving.hurry() {
            log!("stopped, in a hurry.");
            return;
        }
        if let (true, Some(_), Some(a)) = (self.cfg.natpmp && self.cfg.require_vpn, self.port, self.vpn.clone()) {
            if !self.still_current(&a) { return; }
            if let Ok(sock) = natpmp::vpn_udp_socket(a.ipv4[0], a.if_index) {
                let gw = self.gateway(&a);
                natpmp::give_back(&sock, gw, Proto::Udp, self.local_port);
                natpmp::give_back(&sock, gw, Proto::Tcp, self.local_port);
            }
        }
        log!("stopped.");
    }

    fn drain(&mut self) {
        // Not longer than this at a time: a flood of messages must never keep us
        // from watching the VPN.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(250) {
            let msg = match self.worker.as_mut() {
                Some(w) => w.rx.try_recv().map(|(n, m)| w.took(n, m)),
                None => return,
            };
            match msg {
                Ok(Some(m)) => self.handle(m),
                Ok(None) | Err(mpsc::TryRecvError::Disconnected) => {
                    let code = self.worker.as_ref().and_then(|w| w.boxed.wait(1000));
                    log!("worker: ended unexpectedly (exit code {:?})", code);
                    if !shutting_down() {
                        tell(Problem::EngineCrashed, crash_number(code));
                    }
                    self.worker = None;
                    self.forget_questions();
                    self.listen_tcp = None;
                    self.listen_utp = None;
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
            }
        }
    }

    fn tick(&mut self) {
        // Sleep and wake.
        let pc = power::counts();
        let asleep = power::asleep_ms();
        let slept_ms = asleep.saturating_sub(self.asleep_ms);
        self.asleep_ms = asleep;
        if pc.0 > self.power_counts.0 {
            log!("power: going to sleep — closing all connections first");
            self.sleep_announced = true;
            self.sleep_at = Instant::now();
            self.go_quiet();
        }
        // Windows reports one wake twice if somebody uses the PC; count it once.
        if slept_ms > 2000 {
            self.torrents.values_mut().for_each(|t| t.told = None);
            // It couldn't answer asleep.
            if let Some(w) = self.worker.as_mut() {
                w.owes = None;
            }
        }
        if slept_ms > 2000 || (pc.1 > self.power_counts.1 && self.sleep_announced) {
            self.sleep_announced = false;
            self.wakes_done += 1;
            log!(
                "power: woke up (wake {}, asleep about {} s) — checking the VPN and port from scratch",
                self.wakes_done,
                slept_ms / 1000
            );
            if let Some(w) = self.wake.take() {
                log!("wake {} result: NOT back (or not stable) before the next sleep", w.n);
                self.wake_line(&format!("{} wake={} slept={}s NOT-BACK vpn_reset_seen={} drops_after={}", log::stamp(), w.n, w.slept_s, w.vpn_gone_seen, w.drops));
            }
            self.wake = Some(WakeRecord {
                n: self.wakes_done,
                at: Instant::now(),
                slept_s: slept_ms / 1000,
                port_before: self.port,
                outside_before: self.outside_total,
                vpn_gone_seen: false,
                up_at: None,
                drops: 0,
                done_before: self.done_bytes(),
            });
            self.go_quiet();
            // Ask for the port again after every wake, and say so if an
            // earlier wake never got to "works".
            self.set_state(State::NoVpn, "after a wake nothing is trusted");
        }
        self.power_counts = pc;

        // Between "going to sleep" and the wake: stay quiet, open nothing.
        if self.sleep_announced {
            if self.sleep_at.elapsed() < Duration::from_secs(60) {
                self.watch_sockets();
                return;
            }
            log!("power: the PC didn't go to sleep after all; carrying on");
            self.sleep_announced = false;
            self.set_state(State::NoVpn, "starting from scratch");
        }

        // The worker must exist.
        if self.worker.is_none() {
            if self.last_failed_try.elapsed() > Duration::from_secs(10) {
                self.last_failed_try = Instant::now();
                if let Err(e) = self.start_worker() {
                    self.no_start(&e);
                }
                if self.state != State::NoVpn {
                    self.set_state(State::Starting, "worker restarted");
                }
            }
            if self.worker.is_none() {
                return;
            }
        }

        // It must also answer. One that doesn't is ended and started again.
        if self.worker.as_ref().is_some_and(WorkerConn::frozen) {
            log!("worker: FROZEN, nothing heard from it for {} s; starting it again", FROZEN.as_secs());
            tell(Problem::EngineSilent, Detail::None);
            self.go_quiet();
            if self.restart_worker("frozen") && self.state != State::NoVpn {
                self.set_state(State::Starting, "fresh worker");
            }
            if self.worker.is_none() {
                return;
            }
        }

        self.chores();

        // The VPN, looked up fresh every tick.
        let found = self.way_now();
        let usable = found.as_ref().map(Self::vpn_usable).unwrap_or(false);
        self.vpn_replaced = self.cfg.require_vpn && found.is_none() && adapters::replaced(&self.cfg.vpn, &adapters::list());
        if let Some(a) = found.as_ref().filter(|_| self.cfg.require_vpn) {
            if usable {
                self.known_vpn_addrs.extend(a.all.iter().copied());
            }
        }
        let addr_changed = usable && self.vpn.as_ref().zip(found.as_ref()).is_some_and(|(v, f)| !Self::same_route(v, f));
        self.vpn = if usable { found.clone() } else { None };

        // Watch every socket, in every state, above all without a VPN.
        let (tcp_ok, udp_ok) = self.watch_sockets();
        if !usable {
            if self.state != State::NoVpn {
                let why = match &found {
                    None => "VPN adapter gone",
                    Some(a) if !a.up => "VPN adapter down",
                    Some(_) => "VPN has no address",
                };
                self.go_quiet();
                if let Some(w) = self.wake.as_mut() {
                    w.vpn_gone_seen = true;
                }
                self.set_state(State::NoVpn, &format!("{why}: everything waits"));
            } else if let Some(w) = self.wake.as_mut() {
                w.vpn_gone_seen = true;
            }
            return;
        }
        if addr_changed && self.state != State::NoVpn {
            self.go_quiet();
            self.set_state(State::Starting, "VPN address changed");
        }
        if self.worker.is_none() {
            return;
        }

        let a = self.vpn.clone().unwrap();
        match self.state {
            State::NoVpn => {
                self.set_state(State::Starting, "VPN is there");
                self.port_error_logged = false;
            }
            State::Starting => {
                if self.cfg.natpmp && self.cfg.require_vpn {
                    let Some(answer) = self.natpmp_round(&a) else { return };
                    match answer {
                        Ok(p) => {
                            if self.port != Some(p) {
                                log!("port: the VPN forwards port {p}{}", match self.port {
                                    Some(old) => format!(" (was {old})"),
                                    None => String::new(),
                                });
                            } else {
                                log!("port: the VPN forwards port {p} (same as before)");
                            }
                            self.port = Some(p);
                            self.last_renew = Instant::now();
                            self.renew_failures = 0;
                        }
                        Err(_) if self.leaving.asked() => return,
                        Err(e) => {
                            if !self.port_error_logged {
                                log!("port: no answer yet ({e}); trying again");
                                self.port_error_logged = true;
                            }
                            // A "no" is an answer too: no need to wait long.
                            // And one that has been silent all the time will stay it.
                            let grace = match e {
                                natpmp::Error::Refused(_) => Duration::from_secs(6),
                                _ if self.no_ports > 2 => Duration::from_secs(3),
                                _ => NO_PORT_GRACE,
                            };
                            if self.state_since.elapsed() < grace {
                                return;
                            }
                            log!("port: none for now; going on without (others can't reach us) and asking again later");
                            self.no_ports = self.no_ports.saturating_add(1);
                            self.last_renew = Instant::now();
                            self.renew_failures = 0;
                            self.port = None;
                        }
                    }
                } else if self.cfg.manual_port > 0 {
                    self.port = Some(self.cfg.manual_port);
                    self.local_port = self.cfg.manual_port;
                }
                if self.leaving.asked() || !self.still_current(&a) {
                    self.go_quiet();
                    self.set_state(State::NoVpn, "changed during port request");
                    return;
                }
                self.set_state(State::Naming, "port known");
                self.name_and_listen(&a);
            }
            State::Naming => self.name_and_listen(&a),
            State::Checking => {
                let lt_ok = self.listen_tcp.is_some() && self.listen_utp.is_some();
                if lt_ok && tcp_ok && udp_ok {
                    if self.leaving.asked() || !self.still_current(&a) {
                        self.go_quiet();
                        self.set_state(State::NoVpn, "changed before resume");
                        return;
                    }
                    self.join_dht();
                    self.send(ToWorker::Resume);
                    self.send(ToWorker::Reannounce);
                    self.last_answer = None;
                    let port = self.listen_tcp.map(|l| l.1).unwrap_or(0);
                    log!("check: listening on the VPN, port {port}, TCP and UDP (seen by Windows itself)");
                    self.set_state(State::Up, "working");
                } else if self.state_since.elapsed() > CHECK_TIMEOUT
                    || (self.listen_failed && self.state_since.elapsed() > Duration::from_secs(1))
                {
                    self.check_attempt += 1;
                    log!(
                        "check: not listening properly after {:.0} s (libtorrent tcp={} udp={}, Windows tcp={tcp_ok} udp={udp_ok})",
                        self.state_since.elapsed().as_secs_f32(),
                        self.listen_tcp.is_some(),
                        self.listen_utp.is_some()
                    );
                    match self.check_attempt {
                        2 => {
                            self.new_local_port();
                            self.go_quiet();
                            self.set_state(State::Starting, "another port of our own");
                        }
                        3 => {
                            log!("recover: restarting the download part");
                            self.new_local_port();
                            if self.restart_worker("check failed twice") {
                                self.set_state(State::Starting, "fresh worker");
                            }
                        }
                        _ => {
                            self.go_quiet();
                            self.set_state(State::Failed, "couldn't get the connection working");
                            log!("FAILED: the VPN is there but downloading doesn't work. Trying again every minute.");
                            tell(Problem::Connection, Detail::None);
                        }
                    }
                }
            }
            State::Up => {
                // Keep the port.
                if self.cfg.natpmp && self.cfg.require_vpn && self.last_renew.elapsed() >= self.renew_every() {
                    let here = self.local_port;
                    let answer = self.natpmp_round(&a);
                    if self.leaving.asked() || !self.still_current(&a) {
                        self.go_quiet();
                        self.set_state(State::NoVpn, "changed during renewal");
                        return;
                    }
                    // Without an answer yet, everything else goes on.
                    match answer {
                        None => {}
                        Some(Ok(p)) => {
                            self.renew_failures = 0;
                            self.renewals += 1;
                            self.last_renew = Instant::now();
                            if self.port != Some(p) {
                                log!("port: changed from {:?} to {p}", self.port);
                                self.port = Some(p);
                                if self.local_port == here {
                                    // Only the VPN's end is new: nothing to reopen here.
                                    self.send(ToWorker::Settings(format!("announce_port={p}\n")));
                                    self.send(ToWorker::Reannounce);
                                    return;
                                }
                                self.apply_listen(true);
                                self.check_attempt = 1;
                                self.set_state(State::Checking, "new port");
                                return;
                            }
                        }
                        Some(Err(e)) => {
                            self.renew_failures += 1;
                            self.no_ports = self.no_ports.saturating_add(1);
                            self.last_renew = Instant::now();
                            // Without a port it runs fine too: just ask again later.
                            if self.port.is_some() {
                                self.last_renew = Instant::now() - RENEW_EVERY + Duration::from_secs(5);
                                log!("port: renewing failed ({e}), try {}", self.renew_failures);
                                if self.renew_failures >= 3 && matches!(e, natpmp::Error::Refused(_)) {
                                    // The VPN itself is there and says no.
                                    log!("port: the VPN took it back; going on without one and asking again");
                                    self.port = None;
                                    self.renew_failures = 0;
                                    self.send(ToWorker::Settings("announce_port=0\n".into()));
                                } else if self.renew_failures >= 3 {
                                    self.go_quiet();
                                    self.set_state(State::Starting, "the VPN stopped answering");
                                    return;
                                }
                            }
                        }
                    }
                }
                // Still listening?
                if !(tcp_ok && udp_ok) && self.state_since.elapsed() > Duration::from_secs(5) {
                    log!("check: Windows no longer shows us listening (tcp={tcp_ok} udp={udp_ok}); reopening");
                    self.apply_listen(true);
                    self.check_attempt = 2;
                    self.set_state(State::Checking, "listening lost");
                    return;
                }
                // Did we really join the DHT again?
                if !self.enough_found() && self.dht_at.elapsed() > Duration::from_secs(90) {
                    log!("DHT: only {} others known after 90 s; joining again", self.dht_nodes);
                    self.join_dht();
                }
                // Does anyone answer?
                if self.cfg.dht && self.last_answer.is_none() && self.state_since.elapsed() > ANSWER_TIMEOUT {
                    self.answer_restarts += 1;
                    if self.answer_restarts <= 2 {
                        log!("check: nobody answered in {} s; restarting the download part", ANSWER_TIMEOUT.as_secs());
                        if self.restart_worker("nobody answered") {
                            self.set_state(State::Starting, "fresh worker");
                        }
                    } else if self.answer_restarts == 3 {
                        log!("FAILED: listening on the VPN, but nobody answers. Is the VPN connected to the internet?");
                        tell(Problem::Connection, Detail::None);
                    }
                }
            }
            State::Failed => {
                if self.state_since.elapsed() > Duration::from_secs(60) {
                    self.restart_worker("trying again after a failure");
                    self.set_state(State::Starting, "trying again");
                }
            }
        }

        self.finish_wake();
        self.feeds_tick();

        if self.last_heartbeat.elapsed() > Duration::from_secs(60) {
            self.last_heartbeat = Instant::now();
            log!("{}", self.summary());
        }
    }

    /// What has to happen with and without a VPN.
    fn chores(&mut self) {
        let every = if self.window.is_some() { Duration::from_millis(900) } else { Duration::from_secs(5) };
        if self.last_report.elapsed() > every {
            self.last_report = Instant::now();
            self.send(ToWorker::Report);
            if self.worker.is_some() {
                self.read_again();
                self.stop_sharing();
                self.look_around();
            }
            if self.slow_check() {
                log!("speed: {}", if self.slow { "the slower one from here on" } else { "back to normal" });
                let s = self.live_settings();
                self.send(ToWorker::Settings(s));
            }
        }
        if self.last_resume_save.elapsed() > Duration::from_secs(60) {
            self.last_resume_save = Instant::now();
            // For libtorrent the time something is shared is no change worth saving. If
            // that time counts, everything is saved twice an hour.
            self.saves = self.saves.wrapping_add(1);
            if self.saves % 10 == 0 && self.moving.is_none() {
                relocate::retry_later(self.torrents_dir());
            }
            let all = self.cfg.stop_minutes > 0 && self.saves % 30 == 0;
            self.send(ToWorker::SaveResume { only_if_needed: !all });
            self.save_order();
            self.forget_finished(crate::unix_now());
        }
        if self.last_book.elapsed() > BOOK_EVERY {
            self.save_book();
        }
        // Without a window, torrents are put into the folder by hand.
        if self.window.is_none() && self.last_scan.elapsed() > Duration::from_secs(5) {
            self.scan_torrents();
        }
        if self.writer.failed() {
            log!("couldn't save something about the torrents");
            tell(Problem::ProgressSave, Detail::None);
            if self.last_complaint.elapsed() > Duration::from_secs(600) {
                self.last_complaint = Instant::now();
                self.notice("bad", "Some progress couldn't be saved. Is the disk full?".into());
            }
        }
        let (late, rest) = std::mem::take(&mut self.asks).into_iter().partition(|a: &Ask| a.since.elapsed() >= Duration::from_secs(15));
        self.asks = rest;
        self.not_removed(&late);
        let late: Vec<String> = self.to_bin.iter().filter(|(_, (t, _))| t.elapsed() > Duration::from_secs(8)).map(|(id, _)| id.clone()).collect();
        for id in late {
            self.bin(&id);
        }
    }

    /// Finished torrents that share no more leave the list once the chosen days have passed since they
    /// finished. Their files stay, and History keeps them if it's on.
    fn forget_finished(&mut self, now: u64) {
        let days = self.cfg.forget_days;
        if days == 0 {
            return;
        }
        let old: Vec<(String, String)> = self
            .torrents
            .iter()
            .filter(|(_, t)| t.state() == "done" && t.prefs.finished > 0 && now.saturating_sub(t.prefs.finished) >= u64::from(days) * 86_400)
            .map(|(id, t)| (id.clone(), t.name.clone()))
            .collect();
        for (id, _) in &old {
            self.remove(id, Vec::new());
        }
        let it = if old.len() == 1 { "it" } else { "them" };
        let kept = if self.cfg.history { format!(" History still has {it}, to add again.") } else { String::new() };
        match old.as_slice() {
            [] => {}
            [(_, name)] => self.notice("info", format!("“{name}” finished more than {days} days ago and left the list. Its files stay where they are.{kept}")),
            _ => self.notice("info", format!("{} finished torrents left the list. Their files stay where they are.{kept}", old.len())),
        }
    }

    /// The worker never said which files they have.
    fn not_removed(&self, asks: &[Ask]) {
        for t in asks.iter().filter(|a| matches!(a.to, Asker::Remove)).filter_map(|a| self.torrents.get(&a.id)) {
            self.notice("bad", format!("“{}” is still in your list, because the download part didn't answer. Try again in a moment.", t.name));
        }
    }

    fn summary(&self) -> String {
        let (peers, down, up, done, want) = (self.sum(at::PEOPLE), self.sum(at::DOWN), self.sum(at::UP), self.sum(at::DONE), self.sum(at::SIZE));
        format!(
            "status: {:?} vpn={} port={} listen={} peers={} dht_nodes={} incoming={}{:?} down={}kB/s up={}kB/s done={}/{}MB torrents={} renewals={} wakes={} outside_vpn={}",
            self.state,
            if self.vpn.is_some() { "up" } else { "none" },
            self.port.map(|p| p.to_string()).unwrap_or("-".into()),
            match (self.listen_tcp.is_some(), self.listen_utp.is_some()) {
                (true, true) => "tcp+udp",
                (true, false) => "tcp",
                (false, true) => "udp",
                _ => "no",
            },
            peers,
            self.dht_nodes,
            self.incoming,
            self.incoming_by,
            down / 1024,
            up / 1024,
            done >> 20,
            want >> 20,
            self.torrents.len(),
            self.renewals,
            self.wakes_done,
            self.outside_total
        )
    }

    fn write_status(&self) {
        if !log::TESTING {
            return;
        }
        let mut s = format!("{}\n{}\n", log::stamp(), self.summary());
        for (id, t) in &self.torrents {
            let n = &t.n;
            if t.seen {
                s.push_str(&format!(
                    "torrent {} {:.1}% peers={} down={}kB/s up={}kB/s uploaded={}MB {}\n",
                    short(id),
                    n[at::PPM] as f64 / 10000.0,
                    n[at::PEOPLE],
                    n[at::DOWN] / 1024,
                    n[at::UP] / 1024,
                    n[at::UPLOADED] >> 20,
                    t.state()
                ));
            }
        }
        for (why, n) in self.ends.iter().take(40) {
            s.push_str(&format!("ended {n}x {why}\n"));
        }
        let tmp = self.home.join("status.tmp");
        if fs::write(&tmp, s).is_ok() {
            let _ = fs::rename(&tmp, self.home.join("status.txt"));
        }
    }
}

/// Paused, and every file left out, until the user has chosen (`Command::Chosen`).
/// After that it starts, or stays paused if it was meant to.
/// One a feed found that may start by itself (choose 3) starts at once, unless
/// a file in it can run something: then it waits too, and this says true.
fn wait_for_choice(prefs: &mut Prefs, torrent: &[u8]) -> bool {
    let mut held = false;
    if prefs.choose == 3 {
        let safe = moving::files_of(torrent).is_some_and(|f| !f.is_empty() && f.iter().all(|f| f.filler || view::danger(&f.path).is_none()));
        if safe {
            prefs.choose = 0;
            return false;
        }
        (prefs.choose, held) = (1, true);
    }
    if prefs.choose == 0 {
        prefs.choose = if prefs.paused { 2 } else { 1 };
    }
    let n = moving::files_of(torrent).map_or(0, |f| f.len());
    (prefs.paused, prefs.forced, prefs.prio) = (true, false, vec![0; n]);
    held
}

fn reserved(path: &Path, others: &HashSet<String>) -> bool {
    path.ancestors().any(|p| others.contains(&p.to_string_lossy().to_lowercase()))
}

fn is_torrent(file: &Path) -> bool {
    file.extension().is_some_and(|x| x == "torrent")
}

/// Whether a new torrent's names are certainly free in this folder. The worker says the
/// rest: which names it really uses, and what's in the files.
/// `others`: where the other torrents in the list keep their files (`others_places`), which
/// may not be on the disk yet.
/// Only for names libtorrent writes as they are: not with fillers (one marked by its name only is a
/// real file), long parts (cut short) or two names that differ in capitals only (one gets ".1").
fn is_free(torrent: &[u8], file: &Path, folder: &Path, others: &HashSet<String>) -> bool {
    let plain = |p: &str| moving::name_ok(p) && !p.contains(crate::proto::is_hidden) && p.split('\\').all(|part| part.chars().count() <= 200);
    let mut known = HashSet::new();
    let mut free = |p: &Path| moving::no_links(p, &mut known)
        && fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && !reserved(p, others);
    let Some(list) = moving::files_of(torrent) else { return false };
    let mut seen = HashSet::new();
    matches!(file.with_extension("names").try_exists(), Ok(false))
        && list.iter().all(|f| !f.filler && plain(&f.path) && seen.insert(f.path.to_lowercase()) && free(&folder.join(&f.path)))
}

/// The list itself remembers, also after a restart, and an emptied one notes it again.
fn noted_this_week(p: Problem) -> bool {
    // Days since a March long ago, so that leap days come last.
    let day = |when: &str| {
        let mut n = when.get(..10)?.split('-').map(|n| n.parse::<i64>().ok());
        let (y, m, d) = (n.next()??, n.next()??, n.next()??);
        let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
        Some(y * 365 + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d)
    };
    let today = day(&log::stamp());
    crate::problems::list().iter().any(|e| e.code == p as u16 && day(&e.when).zip(today).is_some_and(|(a, b)| (b - a).abs() < 7))
}

/// Notes a problem, at most once in 10 minutes each. What fails for one torrent
/// often fails for all of them, and the log mustn't tell how many there are.
#[track_caller]
pub fn tell(p: Problem, d: impl Into<Detail>) {
    static LAST: Mutex<Vec<(Problem, Instant)>> = Mutex::new(Vec::new());
    if cfg!(test) {
        return; // the log's own tests count every entry
    }
    // What happens without the user would otherwise say how long the PC was on.
    use Problem::*;
    if matches!(p, EngineStart | EngineSilent | Connection | DownloadWrite | ProgressSave | BookSave | TorrentRestore | WatchedFolder) && noted_this_week(p) {
        return;
    }
    let mut l = LAST.lock().unwrap_or_else(|e| e.into_inner());
    l.retain(|(_, t)| t.elapsed() < Duration::from_secs(600));
    if l.iter().all(|(q, _)| *q != p) {
        l.push((p, Instant::now()));
        drop(l);
        note(p, d);
    }
}

/// One place for all: a line of its own for "clear the history" would tell that
/// somebody tried to.
pub fn book_not_saved() {
    tell(Problem::BookSave, Detail::None);
}

/// Why the worker ended, if it's one of the numbers Windows gives for a crash.
/// Any other number is the worker's own choice, and it isn't trusted.
fn crash_number(code: Option<u32>) -> Detail {
    const KNOWN: [u32; 12] = [0xc000_0005, 0xc000_0006, 0xc000_0008, 0xc000_0017, 0xc000_001d, 0xc000_0094, 0xc000_00fd, 0xc000_0135, 0xc000_0142, 0xc000_0374, 0xc000_0409, 0xe06d_7363];
    code.filter(|c| KNOWN.contains(c)).map_or(Detail::None, |c| Detail::System(c as i32))
}

/// Windows is signing out or shutting down, and may end the worker before us.
fn shutting_down() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

fn short(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(i, _)| &id[..i])
}

/// Runs the box tests: what the worker can and can't reach.
pub fn box_test(home: &Path, cfg: &Config, exe: &Path, mitigation: [u64; 2]) -> Result<(), String> {
    let sid = ContainerSid::get()?;
    let stderr = log::worker_errors(home).map_err(|e| e.to_string())?;
    let mut b = sandbox::spawn(exe, &cfg.download_dir, &sid, stderr, mitigation)?;
    let out = b.output.take().unwrap();
    let mut r = BufReader::new(out);
    let mut ask = |m: ToWorker, label: &str| -> String {
        if let Some(i) = b.input.as_mut() {
            let _ = writeln!(i, "{}", m.encode());
            let _ = i.flush();
        }
        loop {
            match read_line(&mut r, MAX_LINE) {
                Ok(Some(l)) => match FromWorker::decode(&l) {
                    Some(FromWorker::Probe(p)) => return format!("{label}: {p}"),
                    Some(_) => continue,
                    None => continue,
                },
                _ => return format!("{label}: worker ended (exit code {:#x})", b.wait(2000).unwrap_or(0)),
            }
        }
    };
    // Only files and folders of our own: nothing of the user's is touched even if
    // the box were broken. (The suite folder is like any other user folder.)
    let suite = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent()).unwrap_or(home);
    let dl = cfg.download_dir.join("box-test-write.tmp");
    let router = adapters::list().iter().filter(|a| a.up && !a.is_vpn()).flat_map(|a| a.gateways.clone()).find(|g| g.is_ipv4()).map_or("192.168.1.1".into(), |g| g.to_string());
    let tests: Vec<(ToWorker, String)> = vec![
        (ToWorker::ProbeRead(suite.join("Honryuu plan.md").to_string_lossy().into()), "read a document in a user folder".into()),
        (ToWorker::ProbeRead(home.join("engine.conf").to_string_lossy().into()), "read Honryuu's own settings".into()),
        (ToWorker::ProbeWrite(home.join("box-test-write.tmp").to_string_lossy().into()), "write into Honryuu's own settings folder".into()),
        (ToWorker::ProbeWrite(exe.with_extension("box-test.tmp").to_string_lossy().into()), "write next to its own program".into()),
        (ToWorker::ProbeWrite(dl.to_string_lossy().into()), "write into the download folder".into()),
        (ToWorker::ProbeConnect(format!("{router}:80")), "reach the home router".into()),
        (ToWorker::ProbeConnect("127.0.0.1:135".into()), "reach this PC's own services (loopback)".into()),
    ];
    for (m, label) in tests {
        println!("{}", ask(m, &label));
    }
    if let Some(i) = b.input.as_mut() {
        let _ = writeln!(i, "{}", ToWorker::Quit.encode());
    }
    b.wait(3000);
    if dl.exists() {
        let _ = fs::rename(&dl, cfg.download_dir.join("box-test-write.done"));
    }
    Ok(())
}

/// Step 3, the attack test: somebody has taken over the boxed worker and says
/// whatever they like. The supervisor must not crash, must not fill up the
/// memory, and must not let them write fake lines into the log.
/// The adapter every connection is tied to: the chosen VPN, or with "Only download through a VPN"
/// off whatever Windows uses for the internet. None there: one that doesn't exist, never "any".
fn tied_to<'a>(cfg: &'a Config, now: Option<&'a Adapter>) -> &'a str {
    match now {
        Some(a) if !cfg.require_vpn => &a.guid,
        _ if cfg.vpn.guid.is_empty() => "{00000000-0000-0000-0000-000000000000}",
        _ => &cfg.vpn.guid,
    }
}

#[cfg(test)]
#[test]
fn connections_are_always_tied_to_one_adapter() {
    let own = Adapter { guid: "{own}".into(), ..Default::default() };
    let mut cfg = Config::default();
    cfg.vpn.guid = "{vpn}".into();
    cfg.require_vpn = true;
    assert_eq!(tied_to(&cfg, Some(&own)), "{vpn}");
    assert_eq!(tied_to(&cfg, None), "{vpn}");
    cfg.require_vpn = false;
    assert_eq!(tied_to(&cfg, Some(&own)), "{own}");
    cfg.vpn.guid = String::new();
    assert_eq!(tied_to(&cfg, Some(&own)), "{own}");
    assert!(tied_to(&cfg, None).starts_with("{0000"));
    cfg.require_vpn = true;
    assert!(tied_to(&cfg, Some(&own)).starts_with("{0000"));
}

#[cfg(test)]
mod attack {
    use super::*;

    fn victim() -> Supervisor {
        let home = std::env::temp_dir().join(format!("honryuu-attack-{}-{}", std::process::id(), rand::u16()));
        fs::create_dir_all(home.join("torrents")).unwrap();
        let cfg = Config { download_dir: home.join("downloads"), ..Config::default() };
        let exe = home.join("none.exe");
        let mut s = Supervisor::new(home, cfg, exe, false, None).unwrap();
        s.book = Some(Arc::new(std::sync::Mutex::new(crate::records::Records::open(&s.home))));
        s
    }

    fn say(s: &mut Supervisor, line: &str) {
        if let Some(m) = FromWorker::decode(line) {
            s.handle(m);
        }
    }

    fn ev(kind: &str, text: &str) -> String {
        FromWorker::Event { kind: kind.into(), text: text.into(), blob: None }.encode()
    }

    #[test]
    fn odd_letters_dont_crash_it() {
        let mut s = victim();
        for bad in ["奔流奔流奔流", "aaaaaaa流", "", "\u{202e}x", "🦀🦀🦀"] {
            s.adding.insert(1, ("x.torrent".into(), None, false, false));
            say(&mut s, &FromWorker::Added(1, bad.into()).encode());
            for kind in ["finished", "torrent", "torrent_error", "listen_ok", "resume", "dht_nodes", "incoming", "peer_end", "name", "metadata", "torrent_file", "files", "trackers", "people", "removed", "tracker_error", "traffic", "about"] {
                say(&mut s, &ev(kind, bad));
                say(&mut s, &ev(kind, &format!("{bad} {}", "9223372036854775807 ".repeat(12))));
            }
            s.publish();
            s.write_status();
        }
    }

    #[test]
    fn huge_numbers_dont_crash_it() {
        let mut s = victim();
        for c in ["a", "b", "c"] {
            let id = c.repeat(40);
            s.torrents.entry(id.clone()).or_default();
            (s.cfg.stop_percent, s.cfg.stop_minutes) = (100, 60);
            for n in [i64::MAX, i64::MIN] {
                say(&mut s, &ev("torrent", &format!("{id} {}", vec![n.to_string(); at::COUNT].join(" "))));
                assert!(s.torrents[&id].seen);
                // Looks finished, with absurd amounts.
                let mut f = vec![n.to_string(); at::COUNT];
                (f[at::PPM], f[at::META]) = ("1000000".into(), "1".into());
                say(&mut s, &ev("torrent", &format!("{id} {}", f.join(" "))));
                s.stop_sharing();
                s.publish();
                s.save_order();
                say(&mut s, &ev("dht_nodes", &n.to_string()));
                s.write_status();
                s.done_bytes();
            }
        }
    }

    #[test]
    fn no_fake_log_lines() {
        let fake = "x\n2026-01-01 00:00:00 state: Checking -> Up (working)\u{202e}\r\u{85}\u{2028}";
        let all = [
            FromWorker::Added(1, fake.into()).encode(),
            FromWorker::AddFailed(1, fake.into()).encode(),
            FromWorker::Inspected(1, Err(fake.into())).encode(),
            FromWorker::Error(fake.into()).encode(),
            FromWorker::Probe(fake.into()).encode(),
            ev("torrent_error", fake),
            ev("listen_fail", fake),
            ev(fake, fake),
        ];
        for l in all {
            let said = match FromWorker::decode(&l) {
                Some(FromWorker::Added(_, t) | FromWorker::AddFailed(_, t) | FromWorker::Inspected(_, Err(t)) | FromWorker::Error(t) | FromWorker::Probe(t)) => t,
                Some(FromWorker::Event { kind, text, .. }) => kind + &text,
                _ => continue,
            };
            assert!(!said.chars().any(|c| c.is_control() || "\u{2028}\u{2029}\u{202e}".contains(c)), "{said:?}");
        }
    }

    #[test]
    fn floods_dont_fill_the_memory() {
        let mut s = victim();
        for i in 0..200_000 {
            say(&mut s, &ev("peer_end", &format!("reason {i}")));
            say(&mut s, &ev("incoming", &format!("kind{i}")));
            say(&mut s, &ev("torrent", &format!("id{i} {}", "1 ".repeat(at::COUNT).trim_end())));
            say(&mut s, &FromWorker::Added(i, format!("{i:040x}")).encode());
            say(&mut s, &ev("tracker_error", &format!("id why{i}")));
        }
        assert!(s.ends.len() <= 1000, "{} reasons kept", s.ends.len());
        assert!(s.incoming_by.len() <= 100, "{} kinds kept", s.incoming_by.len());
        assert!(s.torrents.len() <= 10, "{} torrents made up", s.torrents.len());
    }

    /// Broken and half-broken lines, a lot of them.
    #[test]
    fn broken_lines() {
        let mut s = victim();
        let id = "a".repeat(40);
        let good = [
            FromWorker::Ready("1.0.0".into()).encode(),
            FromWorker::Added(1, id.clone()).encode(),
            FromWorker::Inspected(2, Ok(b"id\nname\n5\n0\n5 a.txt\n".to_vec())).encode(),
            ev("name", &format!("{id} something")),
            FromWorker::Event { kind: "files".into(), text: id.clone(), blob: Some(b"5 5 4 ..\\x\n".to_vec()) }.encode(),
            ev("listen_ok", "tcp 10.2.0.2 30000"),
            ev("torrent", &format!("{id} 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 1")),
            FromWorker::Event { kind: "resume".into(), text: id, blob: Some(vec![1; 50]) }.encode(),
            ev("dht_nodes", "-9223372036854775808"),
        ];
        let rounds = std::env::var("HR_ROUNDS").ok().and_then(|x| x.parse().ok()).unwrap_or(20_000);
        let mut r = vec![0u8; 8];
        for _ in 0..rounds {
            rand::fill(&mut r);
            let mut b = good[r[0] as usize % good.len()].clone().into_bytes();
            for k in 0..(r[1] % 4) as usize {
                let at = (u16::from_le_bytes([r[2 + k], r[3 + k]]) as usize) % b.len().max(1);
                match r[4 + k.min(3)] % 4 {
                    0 if !b.is_empty() => b[at] = r[7],
                    1 => b.insert(at.min(b.len()), b' '),
                    2 if !b.is_empty() => drop(b.remove(at)),
                    _ => b.truncate(at),
                }
            }
            say(&mut s, &String::from_utf8_lossy(&b));
        }
        s.write_status();
        let outside: Vec<_> = fs::read_dir(&s.home).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).filter(|n| n != "torrents" && n != "status.txt" && !n.to_string_lossy().starts_with("records.")).collect();
        assert!(outside.is_empty(), "{outside:?}");
    }

    /// The worker lies about which files belong to a torrent, so that "remove
    /// with its files" would throw away something else.
    #[test]
    fn cant_make_us_remove_other_files() {
        let mut s = victim();
        let d = s.cfg.download_dir.clone();
        fs::create_dir_all(d.join("t")).unwrap();
        for f in ["secret.txt", "downloads\\t\\a.txt"] {
            fs::write(s.home.join(f), "x").unwrap();
        }
        let id = "a".repeat(40);
        s.torrents.insert(id.clone(), TorrentInfo { prefs: Prefs { folder: d.clone(), ..Prefs::default() }, file: s.home.join("torrents\\t.torrent"), ..TorrentInfo::default() });
        s.asks.push(Ask { id: id.clone(), what: "files", since: Instant::now(), to: Asker::Remove });
        let secret = s.home.join("secret.txt");
        let lie = format!("1 1 4 ..\\secret.txt\n1 1 4 t/../../secret.txt\n1 1 4 {}\n1 1 4 t/a.txt\n", secret.display());
        s.handle(FromWorker::Event { kind: "files".into(), text: id.clone(), blob: Some(lie.into_bytes()) });
        assert_eq!(s.to_bin[&id].1, vec![d.join("t\\a.txt")]);
        assert!(s.torrents.is_empty() && secret.exists());
    }

    /// Statistics and history with a lying worker: no crash, no nonsense.
    #[test]
    fn lies_about_the_numbers() {
        let mut s = victim();
        let id = "a".repeat(40);
        s.torrents.entry(id.clone()).or_default().prefs.added = 7;
        for t in ["100 200 40 50 1 2 3 4 90 180", "0 0 0 0 0 0 0 0 0 0", "18446744073709551615 1 2 3 4 5 6 7 8 9", "-1 x", "1 2 3"] {
            say(&mut s, &ev("traffic", t));
        }
        say(&mut s, &ev("name", &format!("{id} a\tname")));
        for about in ["1\nmagnet:?secret\nx", "0\nmagnet:?xt=a\nt.example", "0\nfile:///c:/x\n", "", "0\nmagnet:?a b"] {
            s.handle(FromWorker::Event { kind: "about".into(), text: id.clone(), blob: Some(about.as_bytes().to_vec()) });
        }
        say(&mut s, &ev("name", &format!("{} not ours", "b".repeat(40))));
        for n in [i64::MAX, i64::MIN] {
            let mut f = vec![n.to_string(); at::COUNT];
            f[at::META] = "1".into();
            say(&mut s, &ev("torrent", &format!("{id} {}", f.join(" "))));
            s.save_book();
        }
        s.remove(&id, Vec::new());
        s.save_book();
        let b = crate::records::Records::open(&s.home);
        assert_eq!(b.history.len(), 1);
        assert!(b.history[&id].link == "magnet:?xt=a" && b.history[&id].removed > 0 && b.history[&id].added == 7);
        let t = b.traffic.values().next().unwrap();
        assert!(t[0] >= 60 && t[0] < 1 << 60 && t[2] >= 40);
    }

    /// Closed again before the worker has told all places: the order stays.
    #[test]
    fn closing_early_keeps_the_order() {
        let mut s = victim();
        let order = s.home.join("order.txt");
        let kept = || fs::read_to_string(&order).unwrap();
        fs::write(&order, "b\na\n").unwrap();
        s.save_order();
        assert_eq!(kept(), "b\na\n");
        for n in ["a", "b"] {
            fs::write(s.torrents_dir().join(n).with_extension("torrent"), "d").unwrap();
        }
        s.scan_torrents();
        s.save_order();
        assert_eq!(kept(), "b\na\n");
        // "b" was given to it first, so it has the first token.
        let (t, n) = (s.token, "1 ".repeat(at::COUNT));
        let row = |s: &mut Supervisor, token, id: &str, place: &str| {
            say(s, &FromWorker::Added(token, id.repeat(40)).encode());
            let mut f: Vec<&str> = n.split_whitespace().collect();
            f[at::PLACE] = place;
            say(s, &ev("torrent", &format!("{} {}", id.repeat(40), f.join(" "))));
        };
        row(&mut s, t - 1, "b", "1");
        s.save_order();
        assert_eq!(kept(), "b\na\n");
        row(&mut s, t, "a", "0");
        s.save_order();
        assert_eq!(kept(), "a\nb\n");
        // Without a worker, or with a frozen one, closing is quick.
        s.leaving.say(true);
        let start = Instant::now();
        s.finish();
        assert!(start.elapsed() < Duration::from_secs(2) && kept() == "a\nb\n");
    }

    /// Enough for a long list, far from what made a VPN drop.
    #[test]
    fn how_many_run_at_once() {
        let mut s = victim();
        let lid = |s: &Supervisor| s.live_settings().lines().find_map(|l| l.strip_prefix("active_limit=")?.parse::<u32>().ok()).unwrap();
        assert_eq!(lid(&s), 50);
        // Fewer places don't make the lid smaller: dead ones at the front would fill it.
        (s.cfg.active_downloads, s.cfg.active_seeds) = (0, 0);
        assert_eq!(lid(&s), 50);
        (s.cfg.active_downloads, s.cfg.active_seeds) = (100, 200);
        assert_eq!(lid(&s), 50);
        // Started past the queue, they count too, and not even those go over it.
        for i in 0..60 {
            s.torrents.insert(format!("{i:040x}"), TorrentInfo { file: s.home.join(format!("torrents\\{i}.torrent")), ..TorrentInfo::default() });
        }
        let ids: Vec<String> = (0..60).map(|i| format!("{i:040x}")).collect();
        let past = |s: &Supervisor| s.torrents.values().filter(|t| t.prefs.flags() == 2).count();
        s.command(Command::Act { ids: ids[..20].to_vec(), act: Act::Force });
        assert_eq!((past(&s), lid(&s)), (20, 30));
        s.command(Command::Act { ids: ids.clone(), act: Act::Force });
        assert_eq!((past(&s), lid(&s)), (45, 5));
        assert!(s.view.lock().unwrap().notices.back().unwrap().text.contains("15 wait for"));
        // Once more changes nothing: each of them already has its place.
        s.command(Command::Act { ids: ids.clone(), act: Act::Force });
        assert_eq!((past(&s), lid(&s)), (45, 5));
        let first: Vec<String> = ids.iter().filter(|i| s.torrents[*i].prefs.forced).cloned().collect();
        s.command(Command::Act { ids: first[..5].to_vec(), act: Act::Pause });
        s.command(Command::Act { ids: first[5..15].to_vec(), act: Act::Resume });
        assert_eq!((past(&s), lid(&s)), (30, 20));
        s.command(Command::Remove { ids: first[15..20].to_vec(), files: false });
        assert_eq!((past(&s), lid(&s)), (25, 25));
    }

    /// "t" with a.txt (5 bytes) and sub\\b.mp4 (3), in the list and in the folder.
    fn with_files(s: &mut Supervisor, id: &str, stem: &str) -> PathBuf {
        fs::create_dir_all(s.torrents_dir()).unwrap();
        let (file, folder) = (s.torrents_dir().join(format!("{stem}.torrent")), s.cfg.download_dir.clone());
        fs::write(&file, TWO_FILES).unwrap();
        fs::create_dir_all(folder.join("t\\sub")).unwrap();
        fs::write(folder.join("t\\a.txt"), "aaaaa").unwrap();
        fs::write(folder.join("t\\sub\\b.mp4"), "bbb").unwrap();
        let prefs = Prefs { added: 5, folder, ..Prefs::default() };
        assert!(prefs.save(&file));
        s.torrents.insert(id.into(), TorrentInfo { file: file.clone(), prefs, name: "t".into(), own: "t".into(), seen: true, ..TorrentInfo::default() });
        file
    }
    const TWO_FILES: &str = "d4:infod5:filesld6:lengthi5e4:pathl5:a.txteed6:lengthi3e4:pathl3:sub5:b.mp4eee4:name1:t12:piece lengthi8e6:pieces0:ee";

    #[test]
    fn two_new_ones_with_the_same_names_never_share_files() {
        let mut s = victim();
        let id = "d".repeat(40);
        let file = with_files(&mut s, &id, "x");
        let empty = s.cfg.download_dir.join("empty");
        fs::create_dir_all(&empty).unwrap();
        // Another one with the same names goes into an empty folder: nothing of it on the disk yet.
        let other = s.torrents_dir().join("y.torrent");
        fs::write(&other, TWO_FILES).unwrap();
        assert!(Prefs { added: 6, folder: empty.clone(), look: true, ..Prefs::default() }.save(&other));
        assert!(is_free(TWO_FILES.as_bytes(), &other, &empty, &s.others_places(&other).unwrap()));
        assert!(!is_free(TWO_FILES.as_bytes(), &file, &empty, &s.others_places(&file).unwrap()));
        // Whole and right for both (the other one finished there): they share it, nothing is written.
        let t = s.torrents.get_mut(&id).unwrap();
        (t.prefs.folder, t.prefs.look, t.again) = (empty.clone(), true, false);
        s.look_at(&id, &view::parse_files(b"5 5 4 t\\a.txt\n3 3 4 t\\sub\\b.mp4\n", 0, true));
        assert!(!s.torrents[&id].prefs.look && !file.with_extension("names").exists());
        // This one then wants the same folder: it gets a place of its own.
        let t = s.torrents.get_mut(&id).unwrap();
        (t.prefs.folder, t.prefs.look, t.again) = (empty.clone(), true, false);
        s.look_at(&id, &view::parse_files(b"5 0 4 t\\a.txt\n3 0 4 t\\sub\\b.mp4\n", 0, true));
        assert_eq!(fs::read_to_string(file.with_extension("names")).unwrap(), "t (2)\\a.txt\nt (2)\\sub\\b.mp4");
        // A magnet link whose files aren't known yet doesn't count, and nothing is unsure because of it.
        fs::write(s.torrents_dir().join("z.magnet"), "magnet:?xt=urn:btih:".to_string() + &"e".repeat(40)).unwrap();
        assert_eq!(s.others_places(&file).unwrap().len(), 2);
        fs::create_dir(s.torrents_dir().join("blocked.torrent")).unwrap();
        assert!(s.others_places(&file).is_none());
    }

    #[test]
    fn a_new_one_never_writes_over_other_files() {
        let mut s = victim();
        let id = "c".repeat(40);
        let file = with_files(&mut s, &id, "x");
        let folder = s.cfg.download_dir.clone();
        let none = HashSet::new();
        assert!(!is_free(TWO_FILES.as_bytes(), &file, &folder, &none) && is_free(TWO_FILES.as_bytes(), &file, &folder.join("t"), &none));
        // Names libtorrent wouldn't write as they are always get the look.
        let empty = folder.join("nothing here");
        let capitals = "d4:infod5:filesld6:lengthi5e4:pathl5:a.mkveed6:lengthi3e4:pathl5:A.mkveee4:name1:u12:piece lengthi8e6:pieces0:ee";
        let long = format!("d4:infod6:lengthi5e4:name250:{}12:piece lengthi8e6:pieces0:ee", "x".repeat(250));
        let padding = "d4:infod5:filesld6:lengthi5e4:pathl5:a.mkveed6:lengthi3e4:pathl19:_____padding_file_0eee4:name1:u12:piece lengthi8e6:pieces0:ee";
        for t in [capitals, &long, padding] {
            assert!(!is_free(t.as_bytes(), &file, &empty, &none), "{}", &t[..40]);
        }
        let fine = "d4:infod5:filesld6:lengthi5e4:pathl5:a.mkveed6:lengthi3e4:pathl5:b.mkveee4:name1:u12:piece lengthi8e6:pieces0:ee";
        assert!(is_free(fine.as_bytes(), &file, &empty, &none));
        let reserved_top = HashSet::from([empty.join("u").to_string_lossy().to_lowercase()]);
        assert!(!is_free(fine.as_bytes(), &file, &empty, &reserved_top));
        let look = |s: &mut Supervisor, blob: &[u8]| {
            let t = s.torrents.get_mut(&id).unwrap();
            (t.prefs.look, t.again) = (true, false);
            s.look_at(&id, &view::parse_files(blob, 0, true));
            (s.torrents[&id].prefs.look, s.torrents[&id].again)
        };
        // Each of them has something right in it: they're its own.
        assert_eq!(look(&mut s, b"5 5 4 t\\a.txt\n3 3 4 t\\sub\\b.mp4\n"), (false, false));
        // One that isn't there yet is no problem.
        assert_eq!(look(&mut s, b"5 5 4 t\\a.txt\n9 0 4 t\\c.txt\n"), (false, false));
        assert!(!file.with_extension("names").exists());
        // Half a file of one that was in the list before, but nothing longer than it could be.
        s.torrents.get_mut(&id).unwrap().known = true;
        assert_eq!(look(&mut s, b"9 0 4 t\\a.txt\n"), (false, false));
        assert_eq!(look(&mut s, b"4 0 4 t\\a.txt\n"), (false, true));
        s.torrents.get_mut(&id).unwrap().known = false;
        // A file with only a little right in it isn't its own either.
        assert_eq!(look(&mut s, b"5 3 4 t\\a.txt\n"), (false, true));
        assert_eq!(look(&mut s, b"5 5 4 t\\a.txt\n-1 0 4 t\\.pad\\3\n3 0 4 t\\sub\\b.mp4\n"), (false, true));
        assert_eq!(fs::read_to_string(file.with_extension("names")).unwrap(), "t (2)\\a.txt\n\nt (2)\\sub\\b.mp4");
        assert!(!Prefs::load(&file).unwrap().look);
        // If it can't be said which files those are, it doesn't start.
        assert_eq!(look(&mut s, b""), (true, false));
        assert!(!s.torrents[&id].error.is_empty());
        assert_eq!(fs::read(folder.join("t\\a.txt")).unwrap(), b"aaaaa");
    }

    #[test]
    fn a_magnet_link_becomes_a_torrent() {
        let mut s = victim();
        let (old, new) = ("d".repeat(40), "e".repeat(40));
        fs::create_dir_all(s.torrents_dir()).unwrap();
        let file = s.torrents_dir().join("m.magnet");
        fs::write(&file, "magnet:?xt=urn:btih:d").unwrap();
        assert!(Prefs { added: 5, look: true, paused: true, ..Prefs::default() }.save(&file));
        s.add_file(file.clone(), None).unwrap();
        s.handle(FromWorker::Added(s.token, old.clone()));
        let ev = |kind: &str, blob: Option<&[u8]>| FromWorker::Event { kind: kind.into(), text: old.clone(), blob: blob.map(<[u8]>::to_vec) };
        for e in [ev("metadata", None), ev("finished", None), ev("torrent_file", Some(TWO_FILES.as_bytes())), ev("finished", None)] {
            s.handle(e);
        }
        assert!(s.torrents[&old].again && s.torrents[&old].prefs.finished == 0 && !file.exists());
        s.handle(ev("removed", None));
        s.handle(FromWorker::Added(s.token, new.clone()));
        assert_eq!(s.torrents.keys().collect::<Vec<_>>(), [&new]);
        let t = &s.torrents[&new];
        assert!(!t.again && t.prefs.paused && !t.prefs.look && t.file == file.with_extension("torrent"));
    }

    /// Nothing of a magnet link is fetched before the user has seen its files and chosen.
    #[test]
    fn a_magnet_link_waits_for_a_choice() {
        let mut s = victim();
        let (old, new) = ("d".repeat(40), "e".repeat(40));
        fs::create_dir_all(s.torrents_dir()).unwrap();
        let file = s.torrents_dir().join("m.magnet");
        fs::write(&file, "magnet:?xt=urn:btih:d").unwrap();
        assert!(Prefs { added: 5, ..Prefs::default() }.save(&file));
        s.add_file(file.clone(), None).unwrap();
        s.handle(FromWorker::Added(s.token, old.clone()));
        let ev = |kind: &str, id: &str, blob: Option<&[u8]>| FromWorker::Event { kind: kind.into(), text: id.into(), blob: blob.map(<[u8]>::to_vec) };
        s.handle(ev("metadata", &old, None));
        s.handle(ev("torrent_file", &old, Some(TWO_FILES.as_bytes())));
        // Written down before it's a .torrent, and it's added again like this.
        let torrent = file.with_extension("torrent");
        let p = Prefs::load(&torrent).unwrap();
        assert!(p.paused && !p.forced && p.prio == [0, 0] && p.choose == 1, "{p:?}");
        s.handle(ev("removed", &old, None));
        s.handle(FromWorker::Added(s.token, new.clone()));
        s.handle(ev("torrent", &new, Some(b"")));
        s.torrents.get_mut(&new).unwrap().seen = true;
        assert_eq!(s.torrents[&new].state(), "choose");
        // Nothing wanted means everything wanted is there: that isn't "finished".
        s.handle(ev("finished", &new, None));
        assert_eq!(s.torrents[&new].prefs.finished, 0);
        // Starting it some other way doesn't get past the choice.
        for act in [Act::Resume, Act::Force, Act::Recheck] {
            s.command(Command::Act { ids: vec![new.clone()], act });
            assert!(s.torrents[&new].prefs.paused && s.torrents[&new].prefs.prio == [0, 0]);
        }
        let (tx, rx) = mpsc::channel();
        s.command(Command::Choosing { id: new.clone(), reply: tx });
        assert_eq!(rx.recv().unwrap().unwrap(), (TWO_FILES.as_bytes().to_vec(), false));
        s.command(Command::Chosen { id: new.clone(), paused: false, in_order: true, prio: vec![4] });
        let p = Prefs::load(&torrent).unwrap();
        assert!(!p.paused && p.in_order && p.prio == [4, 4] && p.choose == 0, "{p:?}");
        assert_ne!(s.torrents[&new].state(), "choose");
        // Once is enough.
        let (tx, rx) = mpsc::channel();
        s.command(Command::Choosing { id: new.clone(), reply: tx });
        assert!(rx.recv().unwrap().is_err());
    }

    /// A torrent from the watched folder waits too, and so does its wish to stay paused.
    #[test]
    fn a_watched_one_waits_for_a_choice() {
        let mut p = Prefs { paused: true, ..Prefs::default() };
        wait_for_choice(&mut p, TWO_FILES.as_bytes());
        assert!(p.paused && p.choose == 2 && p.prio == [0, 0]);
    }

    #[test]
    fn a_found_one_starts_by_itself_unless_a_file_can_run() {
        let mut p = Prefs { choose: 3, ..Prefs::default() };
        assert!(!wait_for_choice(&mut p, TWO_FILES.as_bytes()));
        assert!(!p.paused && p.choose == 0 && p.prio.is_empty(), "safe files: it starts");
        let runs = TWO_FILES.replace("5:b.mp4", "9:b.mp4.exe");
        let mut p = Prefs { choose: 3, ..Prefs::default() };
        assert!(wait_for_choice(&mut p, runs.as_bytes()));
        assert!(p.paused && p.choose == 1 && p.prio == [0, 0], "a program: it waits for a choice");
        // Files it can't read: it waits too.
        let mut p = Prefs { choose: 3, ..Prefs::default() };
        assert!(wait_for_choice(&mut p, b"d4:infode"));
        assert!(p.paused && p.choose == 1);
        // It is kept as it is until its files are known.
        let dir = std::env::temp_dir().join(format!("honryuu-choose-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let f = dir.join("x.magnet");
        assert!(Prefs { choose: 3, ..Prefs::default() }.save(&f));
        assert_eq!(Prefs::load(&f).map(|p| p.choose), Some(3));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_two_torrents_have_stay() {
        let mut s = victim();
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let blob = b"5 5 4 t\\a.txt\n3 3 4 t\\sub\\b.mp4\n";
        with_files(&mut s, &a, "x");
        let top = s.cfg.download_dir.join("t");
        assert_eq!(s.to_throw_away(&a, blob), [top.clone()]);
        let file = with_files(&mut s, &b, "y");
        assert!(s.to_throw_away(&a, blob).is_empty());
        // The other one calls one of them something else.
        fs::write(file.with_extension("names"), "t\\other.txt\n").unwrap();
        assert_eq!(s.to_throw_away(&a, blob), [top.join("a.txt")]);
        // In a folder with other things, the worker's word alone isn't enough.
        s.cfg.download_dir = s.home.join("elsewhere");
        assert_eq!(s.to_throw_away(&a, blob), [top.join("a.txt")]);
        assert!(s.to_throw_away(&a, b"5 5 4 t\\a.txt\n3 3 4 taxes.pdf\n").is_empty());
    }

    #[test]
    fn nested_folders_can_share_a_file() {
        let mut s = victim();
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        with_files(&mut s, &a, "one");
        let file = with_files(&mut s, &b, "two");
        let other = s.torrents.get_mut(&b).unwrap();
        other.prefs.folder.push("t");
        other.own = "a.txt".into();
        fs::write(&file, b"d4:infod6:lengthi5e4:name5:a.txt12:piece lengthi8e6:pieces0:ee").unwrap();
        let rows = view::parse_files(b"5 5 4 t\\a.txt\n", 0, true);
        let (used, unsure) = s.used_by_others(&a, &s.cfg.download_dir, &rows);
        assert!(!unsure && used.contains(&s.cfg.download_dir.join("t\\a.txt").to_string_lossy().to_lowercase()));
        fs::create_dir(file.with_extension("names")).unwrap();
        assert!(s.used_by_others(&a, &s.cfg.download_dir, &rows).1);
    }

    #[test]
    fn a_torrent_that_cant_be_read_keeps_its_files() {
        let mut s = victim();
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let blob = b"5 5 4 t\\a.txt\n3 3 4 t\\sub\\b.mp4\n";
        with_files(&mut s, &a, "x");
        let file = with_files(&mut s, &b, "y");
        // A virus scanner or a backup holds the other one's .torrent right now.
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(s.to_throw_away(&a, blob).is_empty());
        assert!(s.used_by_others(&a, &s.cfg.download_dir.clone(), &view::parse_files(blob, 0, true)).1);
        // A magnet link of the same name: its files may be on the way.
        fs::remove_dir(&file).unwrap();
        let magnet = file.with_extension("magnet");
        fs::write(&magnet, "magnet:?xt=urn:btih:b").unwrap();
        s.torrents.get_mut(&b).unwrap().file = magnet;
        assert!(s.to_throw_away(&a, blob).is_empty());
        // One with another name doesn't matter.
        s.torrents.get_mut(&b).unwrap().own = "other".into();
        assert_eq!(s.to_throw_away(&a, blob), [s.cfg.download_dir.join("t")]);
    }

    /// Held by another program, as a backup or a virus scanner does it.
    fn held(f: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).write(true).share_mode(0).open(f).unwrap()
    }

    fn put_in(s: &mut Supervisor, file: &Path, id: &str) {
        s.add_file(file.into(), None).unwrap();
        s.handle(FromWorker::Added(s.token, id.into()));
        // It has told about it.
        s.torrents.get_mut(id).unwrap().seen = true;
    }

    /// The next look at what couldn't be read, and the worker letting go of what it had.
    fn try_again(s: &mut Supervisor, id: &str) {
        s.unread.tried = None;
        s.read_again();
        s.handle(FromWorker::Event { kind: "removed".into(), text: id.into(), blob: None });
        s.handle(FromWorker::Added(s.token, id.into()));
    }

    #[test]
    fn without_its_names_a_torrent_doesnt_run() {
        let mut s = victim();
        let id = "a".repeat(40);
        let file = with_files(&mut s, &id, "x");
        // Somebody else's files have its own names, so it's beside them.
        let names = file.with_extension("names");
        fs::write(&names, "t (2)\\a.txt\nt (2)\\sub\\b.mp4").unwrap();
        let lock = held(&names);
        put_in(&mut s, &file, &id);
        assert_eq!((s.torrents[&id].state(), s.past), ("error", 0));
        assert!(!s.torrents[&id].error.is_empty());
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Resume });
        assert_eq!(s.torrents[&id].state(), "error");
        // Its files aren't known, so none are thrown away.
        assert!(s.to_throw_away(&id, b"5 5 4 t\\a.txt\n3 3 4 t\\sub\\b.mp4\n").is_empty());
        drop(lock);
        try_again(&mut s, &id);
        assert_ne!(s.torrents[&id].state(), "error");
        // Damaged for good: it's kept beside, and the torrent waits, looks first and trusts no old progress.
        fs::write(&names, [b't', 0xff, 0xfe]).unwrap();
        put_in(&mut s, &file, &id);
        let t = &s.torrents[&id];
        assert!(t.prefs.paused && t.prefs.look && t.state() == "error" && !t.error.is_empty());
        assert_eq!(fs::read(file.with_extension("names-damaged")).unwrap(), [b't', 0xff, 0xfe]);
        assert!(!names.exists());
    }

    #[test]
    fn a_note_that_cant_be_read_is_never_written_over() {
        let mut s = victim();
        let (_tx, rx) = mpsc::channel();
        s.window = Some(rx);
        let id = "a".repeat(40);
        let file = with_files(&mut s, &id, "x");
        let conf = file.with_extension("conf");
        let folder = s.home.join("other");
        assert!(Prefs { added: 5, finished: 7, folder: folder.clone(), labels: vec!["mine".into()], ..Prefs::default() }.save(&file));
        let before = fs::read(&conf).unwrap();
        let lock = held(&conf);
        put_in(&mut s, &file, &id);
        assert_eq!(s.torrents[&id].state(), "error");
        // Whatever is changed meanwhile, the real note stays.
        drop(lock);
        s.command(Command::Label { ids: vec![id.clone()], label: "new".into(), on: true });
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Pause });
        assert!(s.writer.wait(Duration::from_secs(5)));
        assert_eq!(fs::read(&conf).unwrap(), before);
        // Its folder isn't known, so another torrent's files can't be told apart from its own.
        let other = with_files(&mut s, &"b".repeat(40), "y");
        assert!(s.used_by_others(&"b".repeat(40), &s.cfg.download_dir.clone(), &view::parse_files(b"5 5 4 t\\a.txt\n", 0, true)).1);
        fs::remove_file(other).unwrap();
        s.torrents.remove(&"b".repeat(40));
        try_again(&mut s, &id);
        assert!(s.torrents[&id].prefs.folder == folder && s.torrents[&id].prefs.finished == 7 && !s.torrents[&id].prefs.paused);
        // Damaged: kept beside, and it says so.
        let odd = b"added=5\nfold\xff\xfe".to_vec();
        fs::write(&conf, &odd).unwrap();
        put_in(&mut s, &file, &id);
        assert_eq!(fs::read(file.with_extension("conf-damaged")).unwrap(), odd);
        assert!(Prefs::load(&file).unwrap().paused && s.torrents[&id].state() == "error");
        s.remove(&id, Vec::new());
        assert!(s.writer.wait(Duration::from_secs(5)) && !file.with_extension("conf-damaged").exists());
        // It can't be kept beside: then it isn't written over either, and it isn't tried all the time.
        let file = with_files(&mut s, &id, "w");
        fs::write(file.with_extension("conf"), &odd).unwrap();
        fs::create_dir(file.with_extension("conf-damaged")).unwrap();
        put_in(&mut s, &file, &id);
        s.unread.tried = None;
        s.read_again();
        assert!(s.torrents[&id].state() == "error" && !s.torrents[&id].again);
        assert_eq!(fs::read(file.with_extension("conf")).unwrap(), odd);
        fs::remove_dir(file.with_extension("conf-damaged")).unwrap();
        s.torrents.clear();
        fs::remove_file(&file).unwrap();
        // Emptied by a power cut: as before.
        let file = with_files(&mut s, &id, "z");
        fs::write(file.with_extension("conf"), [0; 40]).unwrap();
        put_in(&mut s, &file, &id);
        assert!(Prefs::load(&file).unwrap().paused && !file.with_extension("conf-damaged").exists());
    }

    #[test]
    fn a_torrent_thats_busy_at_the_start_comes_later() {
        let mut s = victim();
        let id = "a".repeat(40);
        let file = with_files(&mut s, &id, "x");
        s.torrents.clear();
        fs::write(s.home.join("order.txt"), "x\n").unwrap();
        let lock = held(&file);
        s.scan_torrents();
        assert!(s.adding.is_empty());
        // Nobody writes down an order without it.
        s.save_order();
        assert_eq!(fs::read_to_string(s.home.join("order.txt")).unwrap(), "x\n");
        drop(lock);
        s.unread.tried = None;
        s.read_again();
        assert_eq!(s.adding.len(), 1);
        s.handle(FromWorker::Added(s.token, id.clone()));
        assert_eq!(s.torrents[&id].file, file);
        // Busy in the moment in which the worker gets it once more: it isn't given up either.
        s.get_again(&id);
        let lock = held(&file);
        s.handle(FromWorker::Event { kind: "removed".into(), text: id.clone(), blob: None });
        assert!(s.adding.is_empty() && s.torrents[&id].error.is_empty());
        drop(lock);
        s.unread.tried = None;
        s.read_again();
        s.handle(FromWorker::Added(s.token, id.clone()));
        assert!(!s.torrents[&id].again);
    }

    #[test]
    fn a_broken_torrent_file_doesnt_hold_up_the_others() {
        let mut s = victim();
        let file = with_files(&mut s, &"a".repeat(40), "x");
        s.torrents.clear();
        let bad = s.torrents_dir().join("bad.torrent");
        fs::write(&bad, "d4:info").unwrap();
        assert!(Prefs { added: 6, folder: s.cfg.download_dir.clone(), ..Prefs::default() }.save(&bad));
        // As long as nobody knows what it is, it counts.
        assert!(s.others_places(&file).is_none());
        s.add_file(bad, None).unwrap();
        s.handle(FromWorker::AddFailed(s.token, "bad torrent".into()));
        assert!(s.others_places(&file).is_some());
    }

    #[test]
    fn half_a_download_waits_for_its_drive() {
        let mut s = victim();
        let id = "a".repeat(40);
        let file = with_files(&mut s, &id, "x");
        let away = s.home.join("stick");
        assert!(Prefs { added: 5, folder: away.clone(), ..Prefs::default() }.save(&file));
        let resume = file.with_extension("resume");
        // Nothing arrived yet: it just starts.
        fs::write(&resume, b"d6:pieces2:\0\0e").unwrap();
        put_in(&mut s, &file, &id);
        assert!(!s.torrents[&id].gone);
        let progress = b"d6:pieces2:\x01\0e";
        fs::write(&resume, progress).unwrap();
        put_in(&mut s, &file, &id);
        assert!(s.torrents[&id].gone && s.torrents[&id].state() == "error");
        s.save_resume_blob(&id, b"d6:pieces2:\0\0e");
        assert!(s.writer.wait(Duration::from_secs(5)));
        assert_eq!(fs::read(&resume).unwrap(), progress);
        // The drive is back.
        fs::create_dir_all(away.join("t")).unwrap();
        fs::write(away.join("t\\a.txt"), "aa").unwrap();
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Resume });
        assert!(s.torrents[&id].again);
        // Given up instead: then it starts from nothing.
        fs::rename(&away, s.home.join("gone")).unwrap();
        put_in(&mut s, &file, &id);
        assert!(s.torrents[&id].gone);
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Recheck });
        assert!(s.writer.wait(Duration::from_secs(5)) && !resume.exists());
        put_in(&mut s, &file, &id);
        assert!(!s.torrents[&id].gone);
    }

    #[test]
    fn missing_files_arent_fetched_again_by_themselves() {
        let mut s = victim();
        let id = "a".repeat(40);
        let file = with_files(&mut s, &id, "x");
        let mut prefs = Prefs::load(&file).unwrap();
        (prefs.finished, prefs.forced) = (7, true);
        assert!(prefs.save(&file));
        let again = |s: &mut Supervisor| {
            s.add_file(file.clone(), None).unwrap();
            s.handle(FromWorker::Added(s.token, id.clone()));
            s.torrents[&id].gone
        };
        assert!(!again(&mut s));
        fs::rename(s.cfg.download_dir.join("t"), s.cfg.download_dir.join("away")).unwrap();
        assert!(again(&mut s) && s.torrents[&id].state() == "error" && s.past == 0);
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Resume });
        assert!(s.torrents[&id].gone && !s.torrents[&id].again);
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Recheck });
        assert!(s.torrents[&id].again && s.torrents[&id].prefs.finished == 0);
    }

    #[test]
    fn finished_ones_are_forgotten_only_when_asked_and_keep_their_files() {
        let mut s = victim();
        let day = 86_400;
        let make = |s: &mut Supervisor, id: &str, stem: &str, finished: u64, paused: bool| {
            let file = with_files(s, id, stem);
            let t = s.torrents.get_mut(id).unwrap();
            (t.prefs.finished, t.prefs.paused) = (finished, paused);
            (t.n[at::META], t.n[at::PPM]) = (1, 1_000_000);
            file
        };
        let now = 100 * day;
        let (old, sharing, new) = ("a".repeat(40), "b".repeat(40), "c".repeat(40));
        make(&mut s, &old, "old", now - 31 * day, true);
        make(&mut s, &sharing, "sharing", now - 90 * day, false);
        make(&mut s, &new, "new", now - 29 * day, true);
        assert_eq!(s.torrents[&old].state(), "done");
        // Off from the start: nothing happens.
        s.forget_finished(now);
        assert_eq!(s.torrents.len(), 3);
        s.cfg.forget_days = 30;
        s.forget_finished(now);
        // Only the old one that no longer shares; its files stay.
        assert!(!s.torrents.contains_key(&old) && s.torrents.contains_key(&sharing) && s.torrents.contains_key(&new));
        assert!(s.cfg.download_dir.join("t\\a.txt").is_file() && s.cfg.download_dir.join("t\\sub\\b.mp4").is_file());
        assert!(s.view.lock().unwrap().notices.back().unwrap().text.contains("files stay"));
    }

    /// More than the lid in the files: from a move, or from an older version.
    #[test]
    fn too_many_past_the_queue() {
        let mut s = victim();
        fs::create_dir_all(s.torrents_dir()).unwrap();
        for i in 0..55 {
            let f = s.torrents_dir().join(format!("{i}.torrent"));
            fs::write(&f, "d").unwrap();
            assert!(Prefs { forced: true, ..Prefs::default() }.save(&f));
            s.add_file(f, None).unwrap();
        }
        assert_eq!((s.adding.values().filter(|a| a.2).count(), s.past), (45, 45));
        for t in s.adding.keys().copied().collect::<Vec<_>>() {
            s.handle(FromWorker::Added(t, format!("{t:040x}")));
        }
        assert_eq!((s.torrents.values().filter(|t| t.prefs.forced).count(), s.past), (45, 45));
    }

    /// A whole move with a made-up box: it's asked in the right order, lets go
    /// first, and what the user changed meanwhile counts.
    #[test]
    fn moves_a_torrent() {
        let mut s = victim();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target\\move-tests\\s-{:x}", rand::u16()));
        let (old, new) = (dir.join("old"), dir.join("new"));
        s.cfg.download_dir.clone_from(&old);
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(old.join("a.txt"), "abc").unwrap();
        let (f, id) = (s.torrents_dir().join("x.torrent"), "a".repeat(40));
        fs::write(&f, "d").unwrap();
        let row = format!("{id} 5 1000000 0 0 0 0 3 3 0 ok 4 0 1 0 1 0 0 0 0");
        let until = |s: &mut Supervisor, f: &dyn Fn(&Supervisor) -> bool| {
            let t = Instant::now();
            while !f(s) {
                assert!(t.elapsed() < Duration::from_secs(20));
                s.move_on();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let last = |s: &Supervisor| s.view.lock().unwrap().notices.back().map(|n| (n.kind, n.text.clone()));
        s.add_file(f.clone(), None).unwrap();
        let t = s.token;
        s.handle(FromWorker::Added(t, id.clone()));
        say(&mut s, &ev("torrent", &row));
        say(&mut s, &ev("name", &format!("{id} a.txt")));
        // There's no box in this test, which is said plainly.
        s.command(Command::Move { ids: vec![id.clone()], folder: new.clone() });
        s.move_on();
        assert!(s.moving.is_none() && last(&s).unwrap().1.contains(NOT_YET));
        let go = |s: &mut Supervisor, to: To| {
            s.moving = Some(Moving { id: id.clone(), to, step: Step::Asking, since: Instant::now(), progress: Arc::default() });
            s.asks.push(Ask { id: id.clone(), what: "files", since: Instant::now(), to: Asker::Move });
        };
        go(&mut s, To::Folder(new.clone()));
        s.handle(FromWorker::Event { kind: "files".into(), text: id.clone(), blob: Some(b"3 3 4 a.txt\n".to_vec()) });
        let t = s.token;
        until(&mut s, &|s| !matches!(s.moving.as_ref().unwrap().step, Step::Planning(_)));
        assert_eq!((s.torrents[&id].state(), old.join("a.txt").exists()), ("moving", true));
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Pause });
        s.command(Command::Remove { ids: vec![id.clone()], files: true });
        until(&mut s, &|s| s.moving.is_none());
        assert!(s.token == t + 1 && new.join("a.txt").exists() && !old.join("a.txt").exists());
        let p = Prefs::load(&f).unwrap();
        assert!(p.folder == new && p.paused && !f.with_extension(relocate::NOTE).exists());
        s.handle(FromWorker::Added(t + 1, id.clone()));
        assert!(s.torrents[&id].prefs.folder == new && !s.torrents[&id].stuck);
        s.move_on();
        assert_eq!(last(&s).unwrap(), ("info", "“a.txt” is in its new folder now.".into()));
        // A name for the list, and its own one again.
        s.command(Command::Rename { id: id.clone(), name: "水".into(), disk: false });
        assert!(s.torrents[&id].row().name == "水" && s.to_move.is_empty());
        s.command(Command::Rename { id: id.clone(), name: String::new(), disk: true });
        assert!(s.torrents[&id].row().name == "a.txt" && s.to_move.len() == 1);
        // Cut off, and its drive is gone: it's in the list, but waits.
        fs::write(f.with_extension(relocate::NOTE), format!("working\nsame drive\nQ:\\a\nQ:\\b\nQ:\\a\\x\tQ:\\b\\x\n")).unwrap();
        relocate::recover(&s.torrents_dir());
        s.add_file(f.clone(), None).unwrap();
        let t = s.token;
        s.handle(FromWorker::Added(t, id.clone()));
        assert_eq!(s.torrents[&id].state(), "error");
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Resume });
        assert!(Prefs::load(&f).unwrap().paused && last(&s).unwrap().1 == CUT_OFF);
        fs::remove_dir_all(dir).unwrap();
    }

    /// A gateway that never answers holds nothing up, and an answer to an old question isn't used.
    #[test]
    fn the_port_is_asked_beside_everything_else() {
        let gw = Ipv4Addr::new(127, 0, 0, 77);
        let adapter = |ip: Ipv4Addr| {
            let mut a = adapters::list().into_iter().find(|a| a.ipv4.contains(&Ipv4Addr::LOCALHOST)).unwrap();
            a.ipv4 = vec![ip];
            a
        };
        let (a, mut s) = (adapter(Ipv4Addr::LOCALHOST), victim());
        s.cfg.natpmp_gateway = Some(gw);
        s.made_up = Some(Some(a.clone()));
        let silent = super::port_beside::opened(gw);
        let start = Instant::now();
        assert!(s.natpmp_round(&a).is_none() && s.natpmp_round(&a).is_none());
        assert!(start.elapsed() < Duration::from_millis(400), "{:?}", start.elapsed());
        let ask = s.port_ask.take().unwrap();
        ask.enough.say(false);
        let from = Instant::now();
        while !ask.thread.is_finished() {
            assert!(from.elapsed() < Duration::from_secs(5), "it goes on asking");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(from.elapsed() < Duration::from_secs(2), "{:?}", from.elapsed());
        // Now one that answers: port 4000 for the first, 4001 for the second and so on.
        let answers = std::thread::spawn(move || {
            silent.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let (mut buf, mut given) = ([0u8; 64], std::collections::HashMap::new());
            loop {
                let from = match silent.recv_from(&mut buf) {
                    Ok((12, from)) => from,
                    // An answer to one that has stopped asking comes back as this.
                    Err(e) if e.raw_os_error() == Some(10054) => continue,
                    _ => return,
                };
                let n = 4000 + given.len() as u16;
                let port = *given.entry(from.ip()).or_insert(n);
                let mut r = [0u8; 16];
                r[1] = 128 + buf[1];
                r[8..10].copy_from_slice(&buf[4..6]);
                r[10..12].copy_from_slice(&port.to_be_bytes());
                r[15] = 60;
                silent.send_to(&r, from).unwrap();
            }
        });
        let wait = |s: &mut Supervisor, a: &Adapter| {
            let from = Instant::now();
            loop {
                if let Some(r) = s.natpmp_round(a) {
                    return r.unwrap();
                }
                assert!(from.elapsed() < Duration::from_secs(8));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let first = wait(&mut s, &a);
        // Asked over one address, and then the VPN has another: the first answer is thrown away.
        assert!(s.natpmp_round(&a).is_none());
        let from = Instant::now();
        while !s.port_ask.as_mut().unwrap().just_answered() {
            assert!(from.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!s.port_ask.as_mut().unwrap().just_answered(), "said once");
        let other = adapter(Ipv4Addr::new(127, 0, 0, 5));
        s.made_up = Some(Some(other.clone()));
        let second = wait(&mut s, &other);
        s.made_up = Some(Some(a.clone()));
        assert!(first != second, "{first} {second}");
        // Asleep or without the VPN, nothing asks.
        assert!(s.natpmp_round(&a).is_none() && s.port_ask.is_some());
        s.set_state(State::NoVpn, "test");
        assert!(s.port_ask.is_none());
        let bye = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        bye.send_to(&[0], (gw, 5351)).unwrap();
        answers.join().unwrap();
    }

    /// What was added, stopped and ordered is still so after a restart.
    #[test]
    fn choices_survive() {
        let mut s = victim();
        let f = s.torrents_dir().join("x.torrent");
        let id = "a".repeat(40);
        fs::write(&f, "d").unwrap();
        s.add_file(f.clone(), None).unwrap();
        let token = s.token;
        s.handle(FromWorker::Added(token, id.clone()));
        s.command(Command::Act { ids: vec![id.clone(), "unknown".into()], act: Act::Pause });
        s.command(Command::Act { ids: vec![id.clone()], act: Act::InOrder(true) });
        s.command(Command::Priorities { id: id.clone(), prio: vec![4, 0, 99] });
        assert!(s.writer.wait(Duration::from_secs(20)));
        let p = Prefs::load(&f).unwrap();
        assert!(p.paused && p.in_order && p.prio == [4, 0, 7] && p.folder == s.cfg.download_dir);
        s.command(Command::Act { ids: vec![id.clone()], act: Act::Force });
        assert!(s.writer.wait(Duration::from_secs(20)));
        assert_eq!(Prefs::load(&f).unwrap().flags(), 6);
        s.command(Command::Remove { ids: vec![id], files: false });
        assert!(s.writer.wait(Duration::from_secs(20)));
        assert!(!f.exists() && !f.with_extension("conf").exists() && s.torrents.is_empty());
    }
}

#[cfg(test)]
mod box_rights {
    use super::*;

    fn may(p: &Path) -> bool {
        let out = std::process::Command::new("icacls").arg(p).output().unwrap().stdout;
        let s = String::from_utf8_lossy(&out).to_lowercase();
        s.contains("s-1-15-2-") || s.contains("honryuu download part") || s.contains("honryuu.engine")
    }

    /// A folder for one test that goes with it, also when a check fails. One whose test was ended from outside goes at
    /// the next run.
    struct Passing(PathBuf);
    impl Passing {
        fn new(kind: &str) -> Passing {
            let all = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
            fs::create_dir_all(&all).unwrap();
            for old in fs::read_dir(&all).unwrap().flatten() {
                let name = old.file_name().to_string_lossy().into_owned();
                if let Some(id) = name.strip_prefix(kind).and_then(|n| n.strip_prefix('-')).and_then(|n| n.parse::<u32>().ok()) {
                    if !runs(id) {
                        drop(Passing(old.path()));
                    }
                }
            }
            Passing(all.join(format!("{kind}-{}", std::process::id())))
        }
    }
    impl Drop for Passing {
        fn drop(&mut self) {
            // Written like this, Windows also finds "a.". Links in there go, not what's behind them.
            let _ = fs::remove_dir_all(format!(r"\\?\{}", self.0.display()));
        }
    }

    fn runs(id: u32) -> bool {
        use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE}};
        unsafe {
            let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
            let on = !h.is_null() && WaitForSingleObject(h, 0) != 0;
            CloseHandle(h);
            on
        }
    }

    /// A folder like "a.", which the Explorer can't delete. Windows itself takes it away with the handle: also when the
    /// test is ended from outside.
    fn odd_folder(path: &str) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE_READ: u32 = 0x0011_0000 | 0x8000_0000;
        const BACKUP_SEMANTICS_DELETE_ON_CLOSE: u32 = 0x0200_0000 | 0x0400_0000;
        fs::create_dir(path).unwrap();
        fs::OpenOptions::new().access_mode(DELETE_READ).share_mode(7).custom_flags(BACKUP_SEMANTICS_DELETE_ON_CLOSE).open(path).unwrap()
    }

    #[test]
    fn nothing_stays_behind() {
        let p = Passing::new("odd");
        fs::create_dir_all(&p.0).unwrap();
        let odd = format!(r"\\?\{}\a.", p.0.display());
        drop(odd_folder(&odd));
        assert!(!Path::new(&odd).exists());
        fs::create_dir(&odd).unwrap();
        let root = p.0.clone();
        drop(p);
        assert!(!root.exists());
        // One of a test that isn't there any more: no process has an odd number.
        let old = root.with_file_name("odd-4294967295");
        fs::create_dir_all(old.join("in")).unwrap();
        fs::create_dir(format!(r"\\?\{}\a.", old.display())).unwrap();
        let _p = Passing::new("odd");
        assert!(!old.exists());
    }

    /// Removed and installed again. Not in the usual folder for tests: the box gets nothing in there.
    #[test]
    fn taken_back_and_given_again() {
        let passing = Passing::new("rights");
        let root = passing.0.clone();
        let (home, own, film, other) = (root.join("home"), root.join("Own"), root.join("Mixed").join("film.mkv"), root.join("Other"));
        let (private, earlier, older, old_dl) = (root.join("Private"), root.join("Earlier"), root.join("Older"), root.join("Downloads"));
        for d in [&home.join("torrents"), &own.join("Inside"), &root.join("Mixed"), &other, &private, &earlier, &older, &old_dl] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(own.join("Inside").join("a.bin"), "x").unwrap();
        fs::write(&film, "x").unwrap();
        let places = [own.clone(), film.clone(), other.clone(), private.clone(), root.join("deleted since"), PathBuf::from("\\\\no-such-pc\\share"), PathBuf::from("B:\\not connected")];
        note_places(&home, &places).unwrap();
        fs::write(home.join("box-granted.txt"), format!("{}\n{}\n", root.join("program").display(), earlier.display())).unwrap();
        fs::write(home.join("torrents").join("a.conf"), format!("added=1\nfolder={}\n", older.display())).unwrap();
        let sid = ContainerSid::known().unwrap();
        for p in [&own, &film, &other, &earlier, &older, &old_dl] {
            sandbox::grant(p, &sid, sandbox::Access::Modify).unwrap();
        }
        // A file with a right of its own that was moved in here later.
        sandbox::grant(&own.join("Inside").join("a.bin"), &sid, sandbox::Access::Modify).unwrap();
        assert!(may(&own.join("Inside").join("a.bin")) && may(&film) && !may(&private));

        // The box makes a name that Windows takes for another one, with a link behind it.
        let odd = format!(r"\\?\{}\a.", own.display());
        let kept = odd_folder(&odd);
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(own.join("a")).arg(&own).output().unwrap().status.success());
        // And the download folder is reached through a link.
        let via = root.join("via");
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&via).arg(&old_dl).output().unwrap().status.success());
        assert_eq!(take_back(&home, Some(&via), false, &|_| ()).unwrap().len(), 2, "the network and the drive that isn't here");
        for p in [&own, &own.join("Inside").join("a.bin"), &film, &other, &earlier, &older, &old_dl] {
            assert!(!may(p), "{}", p.display());
        }
        assert!(!home.join("box-granted.txt").exists());
        let list = fs::read_to_string(home.join(AGAIN)).unwrap();
        assert!(!list.contains("Private") && !list.contains("deleted") && !list.lines().any(|l| l.ends_with("Downloads")) && list.contains("Earlier") && list.contains("Older"), "{list}");
        // Once more, before Honryuu ever came back: nothing is forgotten.
        take_back(&home, Some(&old_dl), false, &|_| ()).unwrap();
        assert_eq!(fs::read_to_string(home.join(AGAIN)).unwrap(), list);

        // Meanwhile somebody put a link there.
        fs::remove_dir(&other).unwrap();
        let secret = root.join("Secret");
        fs::create_dir_all(&secret).unwrap();
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&other).arg(&secret).output().unwrap().status.success());
        grant_again(&home, &sid);
        assert!(may(&own.join("Inside").join("a.bin")) && may(&film) && !may(&root.join("Mixed")) && !may(&secret) && !may(&other));
        let left = fs::read_to_string(home.join(AGAIN)).unwrap();
        assert!(left.contains("Other") && left.contains("B:\\") && !left.contains("Own") && !left.contains("film") && !may(&private), "{left}");
        assert!(Path::new(&odd).is_dir());
        drop(kept);
        drop(passing);
        assert!(!root.exists());
    }

    /// A folder that was cut off from what's above it stays cut off, and nobody else's right changes.
    #[test]
    fn only_the_box_changes() {
        let passing = Passing::new("cut");
        let d = passing.0.clone();
        fs::create_dir_all(&d).unwrap();
        let icacls = |a: &[&str]| String::from_utf8_lossy(&std::process::Command::new("icacls").arg(&d).args(a).output().unwrap().stdout).into_owned();
        icacls(&["/inheritance:d"]);
        let before = icacls(&[]);
        assert!(!before.contains("(I)"), "{before}");
        let sid = ContainerSid::known().unwrap();
        sandbox::grant(&d, &sid, sandbox::Access::Modify).unwrap();
        assert!(sandbox::has_own(&d, &sid).unwrap() && !icacls(&[]).contains("(I)"));
        sandbox::revoke(&d, &sid).unwrap();
        assert_eq!(icacls(&[]), before);
    }
}

/// The port, asked for with a made-up VPN (this PC's own loopback), a made-up gateway on it and nobody in the box.
#[cfg(test)]
mod port_beside {
    use super::*;
    use std::net::{SocketAddr, UdpSocket};

    #[derive(Clone, Copy, Debug)]
    struct Asked {
        at: Instant,
        from: SocketAddr,
        op: u8,
        lease: u32,
    }

    /// A gateway that notes every question and answers as it's told: after so long, with that port. None: silence.
    struct Gateway {
        at: Ipv4Addr,
        asked: Arc<Mutex<Vec<Asked>>>,
        end: Arc<AtomicBool>,
        t: Option<std::thread::JoinHandle<()>>,
    }

    /// Some filters on a PC (seen here) swallow whatever the first one says to a door that has just been opened.
    pub fn opened(at: Ipv4Addr) -> UdpSocket {
        opened_at(at, 5351)
    }

    fn opened_at(at: Ipv4Addr, port: u16) -> UdpSocket {
        let sock = UdpSocket::bind((at, port)).unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
        let heard = (0..25).any(|_| {
            let knock = UdpSocket::bind("127.0.0.1:0").unwrap();
            knock.send_to(&[0], (at, port)).unwrap();
            sock.recv_from(&mut [0u8; 64]).is_ok()
        });
        assert!(heard, "nothing gets to {at}");
        sock
    }

    impl Gateway {
        fn new(last: u8, how: impl Fn(Asked) -> Option<(Duration, u16)> + Send + 'static) -> Gateway {
            let at = Ipv4Addr::new(127, 0, 0, last);
            let sock = opened(at);
            sock.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
            let (asked, end) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
            let (list, stop, start) = (asked.clone(), end.clone(), Instant::now());
            let t = std::thread::spawn(move || {
                let mut later = Vec::<(Instant, [u8; 16], SocketAddr)>::new();
                let mut buf = [0u8; 64];
                while !stop.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(60) {
                    if let Ok((12, from)) = sock.recv_from(&mut buf) {
                        let q = Asked { at: Instant::now(), from, op: buf[1], lease: u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]) };
                        list.lock().unwrap().push(q);
                        let known = later.iter().any(|l| l.2 == from && l.1[1] == 128 + q.op);
                        if let Some((wait, port)) = how(q).filter(|_| !known) {
                            let mut r = [0u8; 16];
                            r[1] = 128 + q.op;
                            r[8..10].copy_from_slice(&buf[4..6]);
                            r[10..12].copy_from_slice(&port.to_be_bytes());
                            r[15] = 60;
                            later.push((q.at + wait, r, from));
                        }
                    }
                    later.retain(|(due, r, to)| {
                        let wait = *due > Instant::now();
                        if !wait {
                            let _ = sock.send_to(r, to);
                        }
                        wait
                    });
                }
            });
            Gateway { at, asked, end, t: Some(t) }
        }
        fn asked(&self) -> Vec<Asked> {
            self.asked.lock().unwrap().clone()
        }
        /// Every round comes from a place of its own.
        fn places(&self, t: Instant) -> usize {
            self.asked().iter().filter(|q| q.at > t).map(|q| q.from).collect::<HashSet<_>>().len()
        }
        fn since(&self, t: Instant) -> usize {
            self.asked().iter().filter(|q| q.at > t).count()
        }
    }

    impl Drop for Gateway {
        fn drop(&mut self) {
            self.end.store(true, Ordering::SeqCst);
            let _ = self.t.take().unwrap().join();
        }
    }

    fn vpn(ip: Ipv4Addr) -> Adapter {
        let mut a = adapters::list().into_iter().find(|a| a.ipv4.contains(&Ipv4Addr::LOCALHOST)).unwrap();
        a.ipv4 = vec![ip];
        a.up = true;
        a
    }

    /// Somebody in the box who only listens to what's said.
    struct Said {
        lines: Receiver<String>,
        all: Vec<String>,
        _open: mpsc::SyncSender<(usize, Option<FromWorker>)>,
    }
    impl Said {
        fn has(&mut self, what: &str) -> bool {
            self.all.extend(self.lines.try_iter().map(|l| match ToWorker::decode(&l) {
                Some(ToWorker::Settings(s)) => s,
                _ => l,
            }));
            self.all.iter().any(|l| l.contains(what))
        }
    }

    fn ready(gw: &Gateway, a: &Adapter) -> (Supervisor, Said) {
        let home = std::env::temp_dir().join(format!("honryuu-port-{}-{}", std::process::id(), rand::u16()));
        fs::create_dir_all(home.join("torrents")).unwrap();
        let cfg = Config { download_dir: home.join("downloads"), dht: false, natpmp_gateway: Some(gw.at), ..Config::default() };
        let exe = home.join("none.exe");
        let mut s = Supervisor::new(home, cfg, exe, false, None).unwrap();
        s.made_up = Some(Some(a.clone()));
        s.power_counts = power::counts();
        s.asleep_ms = power::asleep_ms();
        let (lines, heard) = mpsc::channel();
        let (tx, rx) = mpsc::sync_channel(16);
        s.worker = Some(WorkerConn { boxed: sandbox::Boxed::nobody(), rx, waiting: Arc::default(), lines, unsent: Arc::default(), owes: None, stuck: false });
        (s, Said { lines: heard, all: Vec::new(), _open: tx })
    }

    /// Works, with this port, and it's time to ask again.
    fn up(s: &mut Supervisor, a: &Adapter, port: Option<u16>) {
        s.vpn = Some(a.clone());
        s.port = port;
        s.set_state(State::Up, "test");
        s.last_renew = Instant::now() - Duration::from_secs(3600);
    }

    /// Looks at everything again and again, like the loop does. The longest look comes back.
    fn look(s: &mut Supervisor, most: u64, mut done: impl FnMut(&mut Supervisor) -> bool) -> Duration {
        let (start, mut longest) = (Instant::now(), Duration::ZERO);
        while !done(s) {
            assert!(start.elapsed() < Duration::from_secs(most), "not in {most} s: {:?} port {:?}", s.state, s.port);
            let t = Instant::now();
            s.tick();
            longest = longest.max(t.elapsed());
            std::thread::sleep(Duration::from_millis(20));
        }
        longest
    }

    const QUICK: Duration = Duration::from_millis(1000);

    /// The real loop, and a gateway that takes five seconds. The window asks all the time and always hears back at once.
    #[test]
    fn the_window_hears_back_while_the_vpn_thinks() {
        let gw = Gateway::new(81, |_| Some((Duration::from_millis(2500), 4000)));
        let a = vpn(Ipv4Addr::LOCALHOST);
        let (mut s, mut said) = ready(&gw, &a);
        let (tx, rx) = mpsc::channel();
        s.window = Some(rx);
        let window = std::thread::spawn(move || {
            let (start, mut longest, mut n) = (Instant::now(), Duration::ZERO, 0);
            while !said.has("announce_port=4000") {
                assert!(start.elapsed() < Duration::from_secs(25), "no port");
                let (reply, answer) = mpsc::channel();
                let asked = Instant::now();
                tx.send(Command::Files { id: "nobody".into(), reply }).unwrap();
                // It knows no such torrent, so it lets go of the question.
                assert!(matches!(answer.recv_timeout(Duration::from_secs(20)), Err(mpsc::RecvTimeoutError::Disconnected)));
                longest = longest.max(asked.elapsed());
                n += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            tx.send(Command::Quit).unwrap();
            (start.elapsed(), longest, n)
        });
        assert_eq!((s.go_on(), s.port), (0, Some(4000)));
        let (all, longest, n) = window.join().unwrap();
        println!("{n} questions in {all:?}, the slowest answer after {longest:?}");
        assert!(all > Duration::from_secs(5) && longest < QUICK, "{longest:?} of {all:?}");
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// Silence: one round after the other, never two at once, and on without a port, asking less and less often.
    #[test]
    fn silence_costs_no_time_and_is_asked_less_and_less() {
        let gw = Gateway::new(82, |_| None);
        let a = vpn(Ipv4Addr::LOCALHOST);
        let (mut s, _said) = ready(&gw, &a);
        s.no_ports = 3; // silent before: three seconds are enough
        let longest = look(&mut s, 25, |s| s.state == State::Checking);
        assert!(longest < QUICK, "{longest:?}");
        assert_eq!((s.port, s.no_ports), (None, 4));
        // One round, about UDP. (The tries after the first may be swallowed by a filter on the PC.)
        let q = gw.asked();
        assert!(!q.is_empty() && q.iter().all(|q| q.op == 1 && q.lease == 60) && q.iter().all(|x| x.from == q[0].from), "{q:?}");
        let mut every = Vec::new();
        for n in 1..8 {
            s.no_ports = n;
            every.push(s.renew_every().as_secs());
        }
        assert_eq!(every, [45, 90, 180, 360, 720, 720, 720]);
        // Up and without one: not asked before it's time, and then once more.
        up(&mut s, &a, None);
        (s.last_renew, s.no_ports) = (Instant::now(), 4);
        let t = Instant::now();
        look(&mut s, 5, |_| t.elapsed() > Duration::from_millis(500));
        assert_eq!(gw.since(t), 0);
        s.last_renew -= s.renew_every();
        look(&mut s, 25, |s| { s.state_since = Instant::now(); s.no_ports == 5 });
        assert_eq!((gw.places(t), s.state), (1, State::Up));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// The VPN goes while it's asked, or gets another address, or only another gateway: the answer to that counts for nothing.
    #[test]
    fn an_answer_from_before_counts_for_nothing() {
        // 4999 for every question from before the change, however late it's heard.
        let now = Arc::new(AtomicBool::new(false));
        let new = now.clone();
        let gw = Gateway::new(83, move |_| Some(if new.load(Ordering::SeqCst) { (Duration::from_millis(20), 4001) } else { (Duration::from_millis(400), 4999) }));
        let a = vpn(Ipv4Addr::LOCALHOST);
        let mut same_address = a.clone();
        same_address.gateways = vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 99))];
        for (gone, then) in [(true, a.clone()), (false, vpn(Ipv4Addr::new(127, 0, 0, 6))), (false, same_address)] {
            now.store(false, Ordering::SeqCst);
            let (mut s, mut said) = ready(&gw, &a);
            up(&mut s, &a, Some(4000));
            let t = Instant::now();
            s.tick();
            assert!(s.port_ask.is_some());
            while gw.since(t) == 0 {
                assert!(t.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(5));
            }
            // Asked, and answered already if it has only changed, but nobody looked.
            std::thread::sleep(Duration::from_millis(if gone { 100 } else { 1500 }));
            let changed = Instant::now();
            if gone {
                s.made_up = Some(None);
                s.tick();
                assert_eq!(s.state, State::NoVpn);
                assert!(s.port_ask.is_none());
                std::thread::sleep(Duration::from_millis(1500));
                s.tick();
                assert_eq!(gw.since(changed), 0, "asked on without the VPN");
            }
            now.store(true, Ordering::SeqCst);
            s.made_up = Some(Some(then));
            let longest = look(&mut s, 20, |s| s.state == State::Checking);
            assert!(longest < QUICK, "{longest:?}");
            assert_eq!(s.port, Some(4001));
            assert!(said.has("announce_port=4001") && !said.has("4999"));
            fs::remove_dir_all(&s.home).unwrap();
        }
    }

    /// Ready to be used, and at that moment the VPN is gone: nothing of the answer stays.
    #[test]
    fn the_vpn_is_checked_once_more_before_an_answer_is_used() {
        let gw = Gateway::new(84, |_| Some((Duration::ZERO, 4002)));
        let a = vpn(Ipv4Addr::LOCALHOST);
        let (mut s, _said) = ready(&gw, &a);
        s.vpn = Some(a.clone());
        s.saved_port = 1;
        let ours = s.local_port;
        assert!(s.natpmp_round(&a).is_none());
        let t = Instant::now();
        while !s.port_ask.as_mut().unwrap().just_answered() {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        s.made_up = Some(None);
        assert!(s.natpmp_round(&a).is_none() && s.port_ask.is_none());
        assert_eq!((s.port, s.local_port, s.saved_port, s.natpmp_epoch), (None, ours, 1, None));
        // And one that lay around for a minute is asked for again.
        s.made_up = Some(Some(a.clone()));
        assert!(s.natpmp_round(&a).is_none());
        let t = Instant::now();
        while !s.port_ask.as_mut().unwrap().just_answered() {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(5));
        }
        s.port_ask.as_mut().unwrap().since -= Duration::from_secs(60);
        assert!(s.natpmp_round(&a).is_none() && s.port_ask.as_ref().unwrap().since.elapsed() < Duration::from_secs(10));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// Everything closes before sleep, the question too, and it isn't asked any further.
    #[test]
    fn nothing_is_asked_once_it_went_quiet() {
        // UDP is answered just after everything closed: the question about TCP doesn't follow any more.
        let gw = Gateway::new(85, |_| Some((Duration::from_millis(330), 4003)));
        let a = vpn(Ipv4Addr::LOCALHOST);
        let (mut s, _said) = ready(&gw, &a);
        up(&mut s, &a, Some(4000));
        s.tick();
        let t = Instant::now();
        while gw.asked().is_empty() {
            assert!(t.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(300));
        (s.sleep_announced, s.sleep_at) = (true, Instant::now());
        s.go_quiet();
        let quiet = Instant::now();
        while quiet.elapsed() < Duration::from_millis(2500) {
            s.tick();
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(gw.since(quiet), 0, "{:?}", gw.asked());
        assert_eq!((s.port, s.port_ask.is_none()), (Some(4000), true));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// The VPN hands out another port at a renewal: it's told on, and nothing else stops.
    #[test]
    fn another_port_at_a_renewal() {
        let gw = Gateway::new(86, |_| Some((Duration::from_millis(700), 4004)));
        let a = vpn(Ipv4Addr::LOCALHOST);
        let (mut s, mut said) = ready(&gw, &a);
        up(&mut s, &a, Some(4000));
        let longest = look(&mut s, 20, |s| { s.state_since = Instant::now(); s.port == Some(4004) });
        assert!(longest < QUICK, "{longest:?}");
        assert_eq!((s.state, s.renewals, s.renew_failures), (State::Up, 1, 0));
        assert!(said.has("announce_port=4004") && s.last_renew.elapsed() < Duration::from_secs(5));
        let q = gw.asked();
        assert_eq!(q.iter().map(|q| q.op).collect::<BTreeSet<_>>(), BTreeSet::from([1, 2]));
        assert!(q.iter().all(|x| x.lease == 60 && x.from == q[0].from));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// A VPN that changes all the time: always only one thread, and one place that asks.
    #[test]
    fn never_two_at_once() {
        let gw = Gateway::new(87, |_| None);
        let (a, b) = (vpn(Ipv4Addr::LOCALHOST), vpn(Ipv4Addr::new(127, 0, 0, 7)));
        let (mut s, _said) = ready(&gw, &a);
        let t = Instant::now();
        let mut rounds = 0;
        while t.elapsed() < Duration::from_millis(1500) {
            let _ = s.natpmp_round(if rounds % 2 == 0 { &a } else { &b });
            rounds += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        let places = gw.asked().iter().map(|q| q.from).collect::<HashSet<_>>().len();
        println!("{rounds} changes, {places} rounds");
        // One ends within a tenth of a second at most, but not before it looked.
        assert!(rounds > 30 && places >= 2 && places <= rounds / 2, "{places} of {rounds}");
        s.port_ask = None;
        let t = Instant::now();
        while s.port_busy.load(Ordering::SeqCst) {
            assert!(t.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// Closing in the middle waits for no answer. The port it has is given back, and that's the last thing said.
    #[test]
    fn quitting_in_the_middle() {
        for had in [None, Some(4000)] {
            let gw = Gateway::new(88, |q| (q.lease == 0).then_some((Duration::ZERO, 1)));
            let a = vpn(Ipv4Addr::LOCALHOST);
            let (mut s, _said) = ready(&gw, &a);
            let (tx, rx) = mpsc::channel();
            s.window = Some(rx);
            up(&mut s, &a, had);
            let asked = gw.asked.clone();
            let window = std::thread::spawn(move || {
                let start = Instant::now();
                while asked.lock().unwrap().is_empty() {
                    assert!(start.elapsed() < Duration::from_secs(10));
                    std::thread::sleep(Duration::from_millis(5));
                }
                tx.send(Command::Quit).unwrap();
                Instant::now()
            });
            s.go_on();
            let quit = window.join().unwrap();
            println!("closed after {:?}", quit.elapsed());
            assert!(quit.elapsed() < Duration::from_millis(3000), "{:?}", quit.elapsed());
            std::thread::sleep(Duration::from_millis(800));
            // One question may have been on its way when it was told to close.
            let after: Vec<_> = gw.asked().into_iter().filter(|q| q.at > quit + Duration::from_millis(100)).map(|q| (q.op, q.lease)).collect();
            assert_eq!(after, if had.is_some() { vec![(1, 0), (2, 0)] } else { vec![] });
            fs::remove_dir_all(&s.home).unwrap();
        }
    }

    /// A made-up name server: notes when it's asked, and by whom, and answers as it's told.
    struct NameServer {
        at: Ipv4Addr,
        asked: Arc<Mutex<Vec<(Instant, SocketAddr)>>>,
        end: Arc<AtomicBool>,
        t: Option<std::thread::JoinHandle<()>>,
    }

    impl NameServer {
        /// `how`: after so long, with that address. None: silence.
        fn new(last: u8, how: impl Fn() -> Option<(Duration, [u8; 4])> + Send + 'static) -> NameServer {
            let at = Ipv4Addr::new(127, 0, 0, last);
            let sock = opened_at(at, dns::PORT);
            sock.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
            let (asked, end) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
            let (list, stop, start) = (asked.clone(), end.clone(), Instant::now());
            let t = std::thread::spawn(move || {
                let mut later = Vec::<(Instant, Vec<u8>, SocketAddr)>::new();
                let mut buf = [0u8; 512];
                while !stop.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(60) {
                    if let Ok((n, from)) = sock.recv_from(&mut buf) {
                        if n > 12 {
                            list.lock().unwrap().push((Instant::now(), from));
                            if let Some((wait, ip)) = how() {
                                let mut r = buf[..n].to_vec();
                                (r[2], r[3], r[7]) = (0x81, 0x80, 1);
                                r.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
                                r.extend_from_slice(&ip);
                                later.push((Instant::now() + wait, r, from));
                            }
                        }
                    }
                    later.retain(|(due, r, to)| {
                        let wait = *due > Instant::now();
                        if !wait {
                            let _ = sock.send_to(r, to);
                        }
                        wait
                    });
                }
            });
            NameServer { at, asked, end, t: Some(t) }
        }
        fn since(&self, t: Instant) -> usize {
            self.asked.lock().unwrap().iter().filter(|q| q.0 > t).count()
        }
        fn places(&self) -> usize {
            self.asked.lock().unwrap().iter().map(|q| q.1).collect::<HashSet<_>>().len()
        }
        fn vpn(&self, ip: Ipv4Addr) -> Adapter {
            let mut a = vpn(ip);
            a.dns = vec![IpAddr::V4(self.at)];
            a
        }
    }

    impl Drop for NameServer {
        fn drop(&mut self) {
            self.end.store(true, Ordering::SeqCst);
            let _ = self.t.take().unwrap().join();
        }
    }

    /// The port comes at once, and then the names are looked up.
    fn ready_for_names(gw: &Gateway, a: &Adapter) -> (Supervisor, Said) {
        let (mut s, said) = ready(gw, a);
        s.cfg.dht = true;
        (s, said)
    }

    const NODES: &str = "dht_bootstrap_nodes=8.8.1.1:6881,8.8.1.1:6882,8.8.1.1:6883,8.8.1.1:6884\n";

    /// The real loop, and a name server that takes its time with each of the four. The window always hears back at once.
    #[test]
    fn the_window_hears_back_while_names_are_looked_up() {
        let gw = Gateway::new(91, |_| Some((Duration::ZERO, 4000)));
        let names = NameServer::new(91, || Some((Duration::from_millis(700), [8, 8, 1, 1])));
        let a = names.vpn(Ipv4Addr::LOCALHOST);
        let (mut s, mut said) = ready_for_names(&gw, &a);
        s.cfg.vpn.guid = "{test}".into();
        let (tx, rx) = mpsc::channel();
        s.window = Some(rx);
        let window = std::thread::spawn(move || {
            let (start, mut longest, mut n) = (Instant::now(), Duration::ZERO, 0);
            while !said.has("listen_interfaces={test}") {
                assert!(start.elapsed() < Duration::from_secs(25), "it doesn't open");
                let (reply, answer) = mpsc::channel();
                let asked = Instant::now();
                tx.send(Command::Files { id: "nobody".into(), reply }).unwrap();
                assert!(matches!(answer.recv_timeout(Duration::from_secs(20)), Err(mpsc::RecvTimeoutError::Disconnected)));
                longest = longest.max(asked.elapsed());
                n += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            // Opened only now, and with all four.
            assert!(said.all.iter().any(|l| l.contains("listen_interfaces={test}") && l.contains(NODES)), "{:?}", said.all);
            tx.send(Command::Quit).unwrap();
            (start.elapsed(), longest, n)
        });
        s.go_on();
        let (all, longest, n) = window.join().unwrap();
        println!("{n} questions in {all:?}, the slowest answer after {longest:?}");
        assert!(all > Duration::from_millis(2800) && longest < QUICK, "{longest:?} of {all:?}");
        // The port was asked for once, not again while the names took their time.
        assert_eq!((names.places(), gw.asked().iter().filter(|q| q.lease > 0).map(|q| q.from).collect::<HashSet<_>>().len()), (4, 1));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// Silence: only the first name is tried, and then it goes on without.
    #[test]
    fn a_silent_name_server_holds_nothing_up() {
        let gw = Gateway::new(92, |_| Some((Duration::ZERO, 4000)));
        let names = NameServer::new(92, || None);
        let a = names.vpn(Ipv4Addr::LOCALHOST);
        let (mut s, mut said) = ready_for_names(&gw, &a);
        let start = Instant::now();
        let longest = look(&mut s, 25, |s| s.state == State::Checking);
        assert!(start.elapsed() > Duration::from_secs(6) && longest < QUICK, "{longest:?} of {:?}", start.elapsed());
        assert_eq!((names.places(), s.port, s.bootstrap.as_str()), (1, Some(4000), ""));
        assert!(said.has("dht_bootstrap_nodes=\n"));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// Closing in the middle waits for no name, and nothing more is asked.
    #[test]
    fn quitting_while_names_are_looked_up() {
        let gw = Gateway::new(93, |_| Some((Duration::ZERO, 4000)));
        let names = NameServer::new(93, || None);
        let a = names.vpn(Ipv4Addr::LOCALHOST);
        let (mut s, _said) = ready_for_names(&gw, &a);
        let (tx, rx) = mpsc::channel();
        s.window = Some(rx);
        let asked = names.asked.clone();
        let window = std::thread::spawn(move || {
            let start = Instant::now();
            while asked.lock().unwrap().is_empty() {
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(5));
            }
            tx.send(Command::Quit).unwrap();
            Instant::now()
        });
        s.go_on();
        let quit = window.join().unwrap();
        println!("closed after {:?}", quit.elapsed());
        assert!(quit.elapsed() < Duration::from_millis(3000), "{:?}", quit.elapsed());
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(names.since(quit + Duration::from_millis(100)), 0);
        fs::remove_dir_all(&s.home).unwrap();
    }

    // --- new
    /// Looks until the names are being asked for and the first question is there.
    fn asking(s: &mut Supervisor, names: &NameServer) {
        let t = Instant::now();
        look(s, 10, |s| s.state == State::Naming && names.since(t) > 0);
        assert!(s.names_ask.is_some());
    }

    fn wait_for_names(s: &mut Supervisor) {
        let t = Instant::now();
        while !s.names_ask.as_mut().unwrap().just_answered() {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The VPN goes during it, or gets another address, or only another gateway: names from before count for nothing.
    #[test]
    fn names_from_before_count_for_nothing() {
        let gw = Gateway::new(94, |_| Some((Duration::ZERO, 4000)));
        let now = Arc::new(AtomicBool::new(false));
        let new = now.clone();
        let names = NameServer::new(94, move || Some(if new.load(Ordering::SeqCst) { (Duration::ZERO, [8, 8, 1, 1]) } else { (Duration::from_millis(300), [9, 9, 9, 9]) }));
        let a = names.vpn(Ipv4Addr::LOCALHOST);
        let mut same_address = a.clone();
        same_address.gateways = vec![IpAddr::V4(Ipv4Addr::new(127, 0, 0, 99))];
        for (gone, then) in [(true, a.clone()), (false, names.vpn(Ipv4Addr::new(127, 0, 0, 8))), (false, same_address)] {
            now.store(false, Ordering::SeqCst);
            let (mut s, mut said) = ready_for_names(&gw, &a);
            asking(&mut s, &names);
            if gone {
                s.made_up = Some(None);
                s.tick();
                let gone = Instant::now();
                assert!(s.state == State::NoVpn && s.names_ask.is_none());
                std::thread::sleep(Duration::from_millis(1500));
                s.tick();
                assert_eq!(names.since(gone), 0, "asked on without the VPN");
            } else {
                // All four answered, but nobody looked.
                wait_for_names(&mut s);
            }
            now.store(true, Ordering::SeqCst);
            s.made_up = Some(Some(then));
            let longest = look(&mut s, 20, |s| s.state == State::Checking);
            assert!(longest < QUICK, "{longest:?}");
            assert!(said.has(NODES) && !said.has("9.9.9.9") && !s.bootstrap.contains("9.9.9.9"));
            fs::remove_dir_all(&s.home).unwrap();
        }
    }

    /// Ready to be used, and at that moment the VPN is gone: nothing stays, nothing opens. Old ones are asked for again.
    #[test]
    fn the_vpn_is_checked_once_more_before_names_are_used() {
        let gw = Gateway::new(95, |_| Some((Duration::ZERO, 4000)));
        let names = NameServer::new(95, || Some((Duration::ZERO, [8, 8, 1, 1])));
        let a = names.vpn(Ipv4Addr::LOCALHOST);
        let (mut s, mut said) = ready_for_names(&gw, &a);
        s.cfg.vpn.guid = "{test}".into();
        s.vpn = Some(a.clone());
        s.set_state(State::Naming, "test");
        s.name_and_listen(&a);
        wait_for_names(&mut s);
        s.names_ask.as_mut().unwrap().since -= Duration::from_secs(60);
        s.name_and_listen(&a);
        assert!(s.state == State::Naming && s.bootstrap.is_empty());
        let t = Instant::now();
        while s.names_ask.is_none() {
            assert!(t.elapsed() < Duration::from_secs(5));
            s.name_and_listen(&a);
        }
        wait_for_names(&mut s);
        s.made_up = Some(None);
        s.name_and_listen(&a);
        assert_eq!((s.state, s.names_ask.is_none(), s.bootstrap.as_str(), s.bootstrap_at), (State::NoVpn, true, "", None));
        assert!(!said.has("listen_interfaces={test}") && !said.has("8.8.1.1"));
        // Switched off meanwhile: nothing is asked, and it opens.
        (s.made_up, s.cfg.dht) = (Some(Some(a.clone())), false);
        s.set_state(State::Naming, "test");
        let t = Instant::now();
        s.name_and_listen(&a);
        assert_eq!((s.state, names.since(t)), (State::Checking, 0));
        fs::remove_dir_all(&s.home).unwrap();
    }

    /// Before sleep, and when the download part is gone, no further name is asked for.
    #[test]
    fn no_name_is_asked_once_it_went_quiet() {
        let gw = Gateway::new(96, |_| Some((Duration::ZERO, 4000)));
        let names = NameServer::new(96, || Some((Duration::from_millis(300), [8, 8, 1, 1])));
        let a = names.vpn(Ipv4Addr::LOCALHOST);
        for sleep in [true, false] {
            let (mut s, said) = ready_for_names(&gw, &a);
            asking(&mut s, &names);
            if sleep {
                (s.sleep_announced, s.sleep_at) = (true, Instant::now());
                s.go_quiet();
            } else {
                drop(said);
                s.last_failed_try = Instant::now();
                s.drain();
                assert!(s.worker.is_none());
            }
            let quiet = Instant::now();
            while quiet.elapsed() < Duration::from_millis(1500) {
                s.tick();
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!((names.since(quiet), s.names_ask.is_none(), s.bootstrap.as_str()), (0, true, ""));
            fs::remove_dir_all(&s.home).unwrap();
        }
    }

    /// A VPN that changes all the time: always only one thread looks up names.
    #[test]
    fn names_are_never_asked_by_two() {
        let names = NameServer::new(97, || None);
        let gw = Gateway::new(97, |_| None);
        let (a, b) = (names.vpn(Ipv4Addr::LOCALHOST), names.vpn(Ipv4Addr::new(127, 0, 0, 9)));
        let (mut s, _said) = ready_for_names(&gw, &a);
        let (t, mut rounds) = (Instant::now(), 0);
        while t.elapsed() < Duration::from_millis(1500) {
            assert!(s.names_round(if rounds % 2 == 0 { &a } else { &b }).is_none());
            rounds += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        let places = names.places();
        println!("{rounds} changes, {places} rounds");
        assert!(rounds > 30 && places >= 2 && places <= rounds / 2, "{places} of {rounds}");
        s.names_ask = None;
        let t = Instant::now();
        while s.names_busy.load(Ordering::SeqCst) {
            assert!(t.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        fs::remove_dir_all(&s.home).unwrap();
    }
}
