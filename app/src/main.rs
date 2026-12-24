//! Honryuu 奔流: the window.
//!
//! The page can only ask for the few things below. It never names a file on
//! the PC by itself: files come from a dialog or from being dropped on the
//! window, and both are handled here. Torrents are read in the box, not here.
#![cfg_attr(not(feature = "testing"), windows_subsystem = "windows")]

mod feeds;
mod firewall;
mod gate;
mod leak;
mod make;
mod find;
mod update;
mod web;
mod move_in;
mod tray;
mod watching;
mod words;
#[cfg(test)]
mod words_test;

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use honryuu::adapters::{self, Fingerprint};
use honryuu::blocklist;
use honryuu::config::{Before, Config, NUMBERS};
use honryuu::opens::{self, is_torrent, Opened};
use honryuu::problem_list::Problem;
use honryuu::problems::{self, note, Detail};
use honryuu::proto::clean;
use honryuu::records::{Book, Records};
use honryuu::relocate;
use honryuu::startup;
use honryuu::store;
use honryuu::supervisor::{book_not_saved, grant_box, tell, Supervisor, NOT_YET};
use honryuu::view::{Act, Command, FileRow, Info, Leaving, Light, Shared, Source};
use serde::Deserialize;
use serde_json::{json, Value};
use words::tr;
use tauri::{window::Color, AppHandle, DragDropEvent, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;

/// The texts of every language but English, and the part of them for Windows' own windows (words.rs).
const LANGUAGES: [&str; 6] = [
    include_str!("../lang/de.json"), include_str!("../lang/es.json"), include_str!("../lang/ru.json"), include_str!("../lang/zh.json"), include_str!("../lang/ja.json"), include_str!("../lang/ko.json"),
];
const PART: &str = "native";
/// The language chosen in the settings, in Honryuu's folder.
const LANGUAGE: &str = "language";

const BIGGEST: u64 = 32 * 1024 * 1024;
/// So many torrents, or so many bytes of them, wait at most to be added.
const MANY: usize = 1000;
const MUCH: usize = 512 * 1024 * 1024;

// Commands can overlap. Keep one settings change together, from the read through
// any worker restart. Never wait on the tray's event thread.
static PREFERENCES: Mutex<()> = Mutex::new(());

struct App {
    home: PathBuf,
    view: Shared,
    book: Book,
    engine: Mutex<Option<Engine>>,
    /// Torrents somebody is looking at but hasn't added yet.
    looked: Mutex<HashMap<u32, Vec<u8>>>,
    next: AtomicU32,
    closing: AtomicBool,
    moving: move_in::Moving,
    watching: watching::Shared,
    /// The last run ended without closing, and nobody has been told yet.
    crashed: AtomicBool,
    /// Started with a folder of its own: a test. It never offers itself to Windows.
    separate: bool,
}

struct Engine {
    tx: Sender<Command>,
    leaving: Leaving,
    thread: JoinHandle<()>,
}

type Res<T> = Result<T, String>;

const NOT_RUNNING: &str = "The download part isn't running.";
const STILL_SAVING: &str = "The download part is still saving. Try again in a moment.";
const NO_ANSWER: &str = "No answer from the download part. Try again in a moment.";
const TOO_MANY: &str = "That's too many at once. Add the others first, then try again.";
/// The light says it for as long as `App::look_for_drive` looks.
const NO_DRIVE: &str = "Waiting for the drive of your download folder. Connect or unlock it, and Honryuu goes on by itself. Or choose another folder in the settings.";

/// For looking at many files at once: a kind of problem is noted once, so the
/// log doesn't tell how many there were.
type Noted = Vec<Problem>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl App {
    fn start(&self) {
        self.start_in(&mut lock(&self.engine));
    }

    fn start_in(&self, engine: &mut Option<Engine>) {
        if self.closing.load(Ordering::SeqCst) || engine.as_ref().is_some_and(|e| !e.thread.is_finished()) {
            return;
        }
        let (home, view, book) = (self.home.clone(), self.view.clone(), self.book.clone());
        lock(&view).light = Light { state: "starting", ..Light::default() };
        let (tx, rx) = mpsc::channel();
        let leaving = Leaving::default();
        let left = leaving.clone();
        let thread = std::thread::spawn(move || {
            if let Err(e) = supervise(home, rx, view.clone(), book, left) {
                honryuu::log!("can't start: {e}");
                let mut v = lock(&view);
                v.light = Light { state: "broken", problem: e, ..Light::default() };
            }
        });
        *engine = Some(Engine { tx, leaving, thread });
    }

    fn runs(&self) -> bool {
        lock(&self.engine).as_ref().is_some_and(|e| !e.thread.is_finished())
    }

    /// Starts again if it only waited for the drive, and that's there now.
    fn look_for_drive(&self) {
        let waits = lock(&self.view).light.problem == NO_DRIVE;
        if !waits || self.config().is_none_or(|c| !drive_there(&c.download_dir)) {
            return;
        }
        let mut engine = lock(&self.engine);
        // None: somebody is changing the settings and starts it right after.
        if engine.is_some() {
            self.start_in(&mut engine);
        }
    }

    /// Saves everything and stops, in a few seconds at most. False if it still
    /// runs: there must never be two. Two may wait for it at once: somebody
    /// closes the window, and Windows shuts down before it's saved.
    /// `hurry`: Windows shuts down.
    fn stop(&self, most: Duration, hurry: bool) -> bool {
        if let Some(e) = lock(&self.engine).as_ref() {
            e.leaving.say(hurry);
            let _ = e.tx.send(Command::Quit);
        }
        let start = std::time::Instant::now();
        loop {
            let mut engine = lock(&self.engine);
            if engine.as_ref().is_none_or(|e| e.thread.is_finished()) {
                *engine = None;
                return true;
            }
            drop(engine);
            if start.elapsed() >= most {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        honryuu::log!("the download part took too long to stop");
        // At Windows' shutdown it only gets a moment, and that's fine.
        if !hurry {
            note(Problem::EngineSlowEnd, Detail::None);
        }
        false
    }

    fn send(&self, c: Command) -> Res<()> {
        let e = lock(&self.engine);
        e.as_ref().and_then(|e| e.tx.send(c).ok()).ok_or_else(|| NOT_RUNNING.into())
    }

    fn ask<T>(&self, make: impl FnOnce(Sender<Res<T>>) -> Command) -> Res<T> {
        let (tx, rx) = mpsc::channel();
        self.send(make(tx))?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|e| {
            // The other case: it was stopped meanwhile, for example for new settings.
            if e == mpsc::RecvTimeoutError::Timeout {
                tell(Problem::EngineSilent, Detail::None);
            }
            NO_ANSWER.to_string()
        })?
    }

    /// After `stop`: saves these settings and starts with them. If they can't be saved, it goes on with
    /// the ones it had, so nothing is less protected than before.
    fn start_with(&self, c: &Config) -> Res<()> {
        let r = save(c, &self.home);
        if r.is_ok() || self.config().is_some() {
            self.start();
        }
        r
    }

    fn config(&self) -> Option<Config> {
        Config::load(&self.home).ok()
    }

    /// Settings that work at once. Callers hold PREFERENCES. Only the window writes them.
    fn keep(&self, c: Config) -> Res<()> {
        save(&c, &self.home)?;
        let _ = self.send(Command::Settings(Box::new(c)));
        Ok(())
    }

    /// Reads a .torrent file and looks into it, or says why it can't be used.
    fn read(&self, path: &Path, noted: &mut Noted) -> Res<(Vec<u8>, Info)> {
        let mut once = |p: Problem, d: Detail| {
            if !noted.contains(&p) {
                noted.push(p);
                note(p, d);
            }
        };
        let read = std::fs::metadata(path).and_then(|m| if m.is_file() && m.len() <= BIGGEST { std::fs::read(path).map(Some) } else { Ok(None) });
        if let Err(e) = &read {
            once(Problem::TorrentOpen, e.into());
        }
        let readable = read.is_ok();
        let r = read
            .map_err(|_| watching::CANT_READ.to_string())
            .and_then(|b| b.ok_or_else(|| "That isn't a torrent.".into()))
            .and_then(|bytes| {
                // A torrent always starts like this. Saves the box some nonsense.
                if bytes.first() != Some(&b'd') {
                    return Err("That isn't a torrent.".into());
                }
                let info: Info = self.ask(|reply| Command::Inspect { torrent: bytes.clone(), reply })?;
                Ok((bytes, info))
            });
        if let Err(e) = &r {
            if readable && e != NOT_RUNNING && e != NO_ANSWER && e != NOT_YET {
                once(Problem::TorrentDamaged, Detail::None);
            }
        }
        r
    }

    fn full(&self) -> bool {
        let l = lock(&self.looked);
        l.len() >= MANY || l.values().map(Vec::len).sum::<usize>() >= MUCH
    }

    /// The same for the page, which adds it later, or not.
    fn look(&self, path: &Path, noted: &mut Noted) -> Value {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = if self.full() { Err(TOO_MANY.into()) } else { self.read(path, noted) };
        match read {
            Ok((bytes, info)) => {
                let token = self.next.fetch_add(1, Ordering::Relaxed);
                lock(&self.looked).insert(token, bytes);
                json!({
                    "token": token, "id": info.id, "name": info.name, "size": info.size, "private": info.private,
                    "there": lock(&self.view).rows.contains_key(&info.id), "files": files_json(&info.files),
                })
            }
            Err(e) => json!({ "file": clean(file, 200), "problem": plain(&e) }),
        }
    }

    /// The same for a .torrent that came from elsewhere (a search result).
    fn look_bytes(&self, name: &str, bytes: Vec<u8>) -> Value {
        let r = if self.full() {
            Err(TOO_MANY.to_string())
        } else if bytes.first() != Some(&b'd') || bytes.len() as u64 > BIGGEST {
            Err("That isn't a torrent.".into())
        } else {
            self.ask(|reply| Command::Inspect { torrent: bytes.clone(), reply })
        };
        match r {
            Ok(info) => {
                let token = self.next.fetch_add(1, Ordering::Relaxed);
                lock(&self.looked).insert(token, bytes);
                json!({
                    "token": token, "id": info.id, "name": info.name, "size": info.size, "private": info.private,
                    "there": lock(&self.view).rows.contains_key(&info.id), "files": files_json(&info.files),
                })
            }
            Err(e) => json!({ "file": clean(name.to_string(), 200), "problem": plain(&e) }),
        }
    }

    /// Many, in groups, so the first ones can be shown already. What doesn't fit any more gets one
    /// line together. `give` is always called: the window waits for it.
    fn look_all(&self, paths: &[PathBuf], mut give: impl FnMut(Vec<Value>)) {
        const GROUP: usize = 200;
        let mut noted = Noted::new();
        if paths.is_empty() {
            give(vec![]);
        }
        for (i, some) in paths.chunks(GROUP).enumerate() {
            if self.full() {
                let n = paths.len() - i * GROUP;
                give(vec![json!({ "file": format!("{n} more file{}", if n == 1 { "" } else { "s" }), "problem": TOO_MANY })]);
                return;
            }
            give(some.iter().map(|p| self.look(p, &mut noted)).collect());
        }
    }
}

/// Notes the problem and hands the words on to the window.
#[track_caller]
fn noted<T>(p: Problem, r: Res<T>) -> Res<T> {
    if r.is_err() {
        note(p, Detail::None);
    }
    r
}

fn save(c: &Config, home: &Path) -> Res<()> {
    c.save(home).map_err(|e| {
        note(Problem::SettingsSave, &e);
        format!("Couldn't save the settings: {e}")
    })
}

fn supervise(home: PathBuf, rx: Receiver<Command>, view: Shared, book: Book, leaving: Leaving) -> Res<()> {
    let cfg = noted(Problem::EngineStart, Config::load_patiently(&home))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("honryuu-engine.exe");
    if !exe.is_file() {
        note(Problem::EngineMissing, Detail::None);
        return Err("honryuu-engine.exe is missing next to the program. Your antivirus may have moved it. Installing Honryuu again brings it back.".into());
    }
    noted(Problem::Folder, store::folder_ok(&cfg.download_dir))?;
    if !drive_there(&cfg.download_dir) {
        note(Problem::Folder, Detail::None);
        return Err(NO_DRIVE.into());
    }
    noted(Problem::EngineBox, grant_box(&home, &cfg, &exe))?;
    let mut s = noted(Problem::EngineBox, Supervisor::new(home, cfg, exe, cfg!(feature = "testing"), None))?;
    s.connect(rx, view, book, leaving);
    s.run();
    Ok(())
}

/// Also false if the letter belongs to the network by now: even asking would go past the VPN.
fn drive_there(folder: &Path) -> bool {
    !store::on_the_network(&folder.to_string_lossy()) && folder.ancestors().last().is_some_and(Path::is_dir)
}

/// The drive of the download folder can come long after the start.
fn watch_for_drive(handle: &AppHandle) {
    let handle = handle.clone();
    std::thread::spawn(move || {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetThreadErrorMode(mode: u32, before: *mut u32) -> i32;
        }
        // Otherwise Windows may show a message of its own each time, if the drive has no disk in it.
        const NO_MESSAGES: u32 = 1;
        unsafe { SetThreadErrorMode(NO_MESSAGES, std::ptr::null_mut()) };
        loop {
            std::thread::sleep(Duration::from_secs(30));
            handle.state::<App>().look_for_drive();
        }
    });
}

/// libtorrent's messages in plain words, where we know better ones.
fn plain(e: &str) -> String {
    let l = e.to_lowercase();
    for (has, say) in [
        ("already", "It's already in your list."),
        ("bad torrent", "This torrent file is broken."),
        ("bad magnet", "That magnet link doesn't work."),
        ("missing info-hash", "That magnet link doesn't work."),
    ] {
        if l.contains(has) {
            return say.into();
        }
    }
    e.to_string()
}

fn files_json(f: &[FileRow]) -> Vec<Value> {
    f.iter().take(20_000).map(|f| json!([f.index, f.size, f.done, f.prio, f.path, f.danger])).collect()
}

#[tauri::command(async)]
fn boot(app: State<App>) -> Value {
    let ready = {
        let _change = lock(&PREFERENCES);
        let ready = Config::load_patiently(&app.home).is_ok();
        // Another program held them when Honryuu started, so nothing was started then.
        if ready && lock(&app.engine).is_none() {
            app.start();
        }
        ready
    };
    // A page that was loaded again doesn't know them any more.
    lock(&app.looked).clear();
    // Chosen in the setup, and only for the very first start.
    let water = app.home.join("water.txt");
    let first = std::fs::read_to_string(&water).ok().filter(|w| w.len() < 20);
    if first.is_some() {
        let _ = std::fs::remove_file(&water);
    }
    json!({ "water": first, "ready": ready, "unread": !ready && !matches!(Config::before(&app.home), Before::Nothing), "version": env!("CARGO_PKG_VERSION"), "problem": lock(&app.book).problem.take(), "crashed": app.crashed.swap(false, Ordering::Relaxed) })
}

type Bounds = (i32, i32, u32, u32);
#[derive(Default, Clone, Deserialize, serde::Serialize)]
#[serde(default)]
struct Frame {
    normal: Option<Bounds>,
    screen: Option<String>,
    maximized: bool,
    minimized: bool,
}

static FRAME: Mutex<Option<Frame>> = Mutex::new(None);
static FIRST_SHOW: AtomicBool = AtomicBool::new(true);
/// Started with Windows: then it comes back exactly as it was left, minimized too. Started by
/// hand, it opens normally (maximized if it was before it was minimized), size and place kept.
static WITH_WINDOWS: AtomicBool = AtomicBool::new(false);

fn area(m: &tauri::Monitor) -> Bounds {
    let work = m.work_area();
    (work.position.x, work.position.y, work.size.width, work.size.height)
}

fn fits((x, y, w, h): Bounds, (a, b, width, height): Bounds) -> bool {
    w > 0 && h > 0 && x >= a && y >= b && i64::from(x) + i64::from(w) <= i64::from(a) + i64::from(width)
        && i64::from(y) + i64::from(h) <= i64::from(b) + i64::from(height)
}

fn fit(old: Bounds, work: Bounds, scale: f64, keep: bool) -> Bounds {
    let (x, y, w, h) = old;
    let (a, b, width, height) = work;
    let w = w.max((820. * scale).ceil() as u32).min(width);
    let h = h.max((520. * scale).ceil() as u32).min(height);
    if keep && fits((x, y, w, h), work) { return (x, y, w, h); }
    (a.saturating_add(((width - w) / 2) as i32), b.saturating_add(((height - h) / 2) as i32), w, h)
}

fn restore_frame(w: &tauri::WebviewWindow, app: &App) {
    let mut last = fs_frame(&app.home).unwrap_or_else(|| {
        let mut last = Frame::default();
        if !app.separate {
            // Older copies used the window-state plugin. Never read its state for a test copy.
            if let Ok(dir) = w.app_handle().path().app_config_dir() {
                if let Ok(data) = std::fs::read(dir.join(".window-state.json")) {
                    if let Ok(value) = serde_json::from_slice::<Value>(&data) {
                        let main = &value["main"];
                        last.maximized = main["maximized"].as_bool().unwrap_or(false);
                        let (x, y) = if last.maximized { ("prev_x", "prev_y") } else { ("x", "y") };
                        last.normal = serde_json::from_value(json!([main[x], main[y], main["width"], main["height"]])).ok();
                    }
                }
            }
        }
        last
    });
    let old = last.normal.unwrap_or((0, 0, 1240, 800));
    let saved = w.available_monitors().unwrap_or_default().into_iter().find(|m| {
        last.normal.is_some() && last.screen.as_ref().is_none_or(|s| m.name() == Some(s)) && fits(old, area(m))
    });
    let keep = saved.is_some();
    if let Some(m) = saved.or_else(|| w.primary_monitor().ok().flatten()) {
        let scale = m.scale_factor();
        let first = (0, 0, (1240. * scale) as u32, (800. * scale) as u32);
        let b = fit(last.normal.unwrap_or(first), area(&m), scale, keep);
        let _ = w.set_position(tauri::PhysicalPosition::new(b.0, b.1));
        let _ = w.set_size(tauri::PhysicalSize::new(b.2, b.3));
        last.normal = Some(b);
        last.screen = m.name().cloned();
    }
    if last.maximized { let _ = w.maximize(); }
    *lock(&FRAME) = Some(last);
}

fn fs_frame(home: &Path) -> Option<Frame> {
    serde_json::from_slice(&std::fs::read(home.join("window-position.json")).ok()?).ok()
}

#[link(name = "user32")]
unsafe extern "system" { fn IsZoomed(hwnd: *mut std::ffi::c_void) -> i32; }

/// Asked of Windows itself: maximized with Win+Up, the window has moved before the library knows why,
/// and the size of the whole screen was kept as its normal one.
fn maximized(w: &tauri::Window) -> Option<bool> {
    // SAFETY: the window is there while its own event is being handled.
    w.hwnd().map(|h| unsafe { IsZoomed(h.0) != 0 }).ok()
}

fn remember_frame(w: &tauri::Window) {
    if !w.is_visible().unwrap_or(false) { return; }
    let Some(mut last) = lock(&FRAME).clone() else { return };
    last.minimized = w.is_minimized().unwrap_or(last.minimized);
    if !last.minimized {
        last.maximized = maximized(w).unwrap_or(last.maximized);
        if !last.maximized {
            if let (Ok(p), Ok(s)) = (w.outer_position(), w.inner_size()) {
                if s.width > 0 && s.height > 0 {
                    last.normal = Some((p.x, p.y, s.width, s.height));
                    last.screen = w.current_monitor().ok().flatten().and_then(|m| m.name().cloned());
                }
            }
        }
    }
    *lock(&FRAME) = Some(last);
}

fn save_frame(app: &App) {
    if let Some(last) = lock(&FRAME).clone() {
        if let Ok(bytes) = serde_json::to_vec(&last) {
            if !store::write_whole(&app.home.join("window-position.json"), &bytes) {
                note(Problem::SettingsSave, Detail::None);
            }
        }
    }
}

#[test]
fn restore_to_a_work_area() {
    let work = (0, 40, 1920, 1040);
    assert_eq!(fit((-1800, 60, 900, 600), work, 2., false), (140, 40, 1640, 1040));
    assert_eq!(fit((20, 60, 860, 540), work, 1., true), (20, 60, 860, 540));
    assert!(!fits((i32::MAX, 0, u32::MAX, 2), work));
    let f: Frame = serde_json::from_str(r#"{"maximized":true}"#).unwrap();
    assert!(!f.minimized && f.maximized);
}

#[tauri::command]
fn show(window: tauri::WebviewWindow) {
    if tray::is_away() {
        return;
    }
    let minimize = FIRST_SHOW.swap(false, Ordering::SeqCst) && WITH_WINDOWS.load(Ordering::SeqCst)
        && lock(&FRAME).as_ref().is_some_and(|f| f.minimized);
    let _ = window.show();
    tray::unhide(&window);
    if minimize {
        let _ = window.minimize();
    } else {
        let _ = window.set_focus();
    }
}

/// The colour of the theme, seen for a moment while the window is resized.
#[tauri::command]
fn backdrop(window: tauri::WebviewWindow, colour: [u8; 3]) {
    let [r, g, b] = colour;
    let _ = window.set_background_color(Some(Color(r, g, b, 255)));
}

/// What changed since the page last asked.
#[tauri::command]
fn news(app: State<App>, since: u64) -> Value {
    let v = lock(&app.view);
    // Too far behind (or the first time): everything from the start.
    let fresh = since == 0 || since < v.forgotten || since > v.rev;
    let from = if fresh { 0 } else { since };
    let rows: Vec<Value> = v
        .rows
        .iter()
        .filter(|(_, r)| r.rev > from)
        .map(|(id, r)| {
            json!([
                id, r.name, r.state, r.error, r.ppm, r.people, r.seeds, r.known, r.down, r.up, r.done, r.size, r.uploaded, r.place, r.added, r.in_order, r.forced, r.has_files, r.labels, r.hosts, r.tracker_ok, r.private, r.finished, r.created, r.shared_for, r.folder.to_string_lossy()
            ])
        })
        .collect();
    let gone: Vec<&String> = if fresh { vec![] } else { v.removed.iter().filter(|(r, _)| *r > from).map(|(_, id)| id).collect() };
    let notices: Vec<Value> = if fresh { vec![] } else { v.notices.iter().filter(|n| n.rev > from).map(|n| json!([n.kind, n.text])).collect() };
    let l = &v.light;
    json!({
        "rev": v.rev, "fresh": fresh, "rows": rows, "gone": gone, "notices": notices,
        "light": { "state": l.state, "vpn": l.vpn, "port": l.port, "nodes": l.dht_nodes, "incoming": l.incoming, "outside": l.outside, "slow": l.slow, "unguarded": l.unguarded, "none": l.none, "problem": l.problem },
    })
}

// ---------- first start, VPN and folder ----------

#[tauri::command(async)]
fn vpns() -> Vec<Value> {
    let mut all: Vec<_> = adapters::list().into_iter().filter(|a| a.is_vpn() && a.if_type != 24).collect();
    all.sort_by_key(|a| (!a.up, a.friendly_name.to_lowercase()));
    all.iter().map(|a| json!({ "id": a.guid, "name": a.friendly_name, "kind": a.description, "up": a.up && !a.ipv4.is_empty() })).collect()
}

#[tauri::command]
fn first_folder() -> String {
    Path::new(&std::env::var("USERPROFILE").unwrap_or_default()).join("Downloads").join("Honryuu").to_string_lossy().into_owned()
}

#[tauri::command(async)]
fn pick_folder(handle: AppHandle, window: tauri::WebviewWindow) -> Res<Option<String>> {
    let Some(p) = handle.dialog().file().set_parent(&window).set_title(tr("Where should downloads go?")).blocking_pick_folder() else { return Ok(None) };
    let p = p.into_path().map_err(|e| e.to_string())?;
    store::folder_ok(&p)?;
    Ok(Some(p.to_string_lossy().into_owned()))
}

/// Chooses the VPN and the folder. Everything starts again with them. An empty VPN means "I don't
/// use one". That's only for somebody who never chose one: with a VPN, the switch in the settings
/// and its two warnings are the only way to turn the guard off.
#[tauri::command(async)]
fn choose(handle: AppHandle, app: State<App>, vpn: String, folder: String) -> Res<()> {
    let _change = lock(&PREFERENCES);
    let old = Config::to_change(&app.home, vpn.is_empty())?;
    let chosen = if vpn.is_empty() {
        Fingerprint::default()
    } else {
        Fingerprint::of(&adapters::list().into_iter().find(|a| a.guid == vpn && a.is_vpn()).ok_or("That VPN isn't there any more.")?)
    };
    let folder = store::tidy(Path::new(&folder));
    store::folder_ok(&folder)?;
    watching::not_around_watched(old.as_ref(), &folder)?;
    let mut c = old.unwrap_or_default();
    // If the same folder as before was deleted, `grant_box` makes it, and gives the box its rights again.
    if c.download_dir != folder || !drive_there(&folder) {
        std::fs::create_dir_all(&folder).map_err(|e| {
            note(Problem::Folder, &e);
            "That folder can't be made. Choose another one."
        })?;
    }
    if c.vpn.guid == chosen.guid && c.download_dir == folder && app.runs() {
        return Ok(());
    }
    // A first VPN switches the guard on; going on without one keeps it off. Another VPN, or only
    // another folder, leaves the switch as it was.
    if chosen.guid.is_empty() || c.vpn.guid.is_empty() {
        c.require_vpn = !chosen.guid.is_empty();
    }
    c.vpn = chosen;
    c.download_dir = folder;
    if !app.stop(Duration::from_secs(25), false) {
        return Err(STILL_SAVING.into());
    }
    app.start_with(&c)?;
    if !c.require_vpn {
        lock_in_the_way(&handle);
    }
    Ok(())
}

// ---------- adding ----------

#[tauri::command(async)]
fn pick_torrents(handle: AppHandle, window: tauri::WebviewWindow, app: State<App>) -> Vec<Value> {
    let picked = handle.dialog().file().set_parent(&window).set_title(tr("Choose torrents")).add_filter(tr("Torrents"), &["torrent"]).blocking_pick_files().unwrap_or_default();
    let picked: Vec<PathBuf> = picked.into_iter().filter_map(|p| p.into_path().ok()).collect();
    let mut all = Vec::new();
    app.look_all(&picked, |some| all.extend(some));
    all
}

/// Only in test builds: what a dropped file does, without dropping one.
#[cfg(feature = "testing")]
#[tauri::command(async)]
fn look_at(app: State<App>, paths: Vec<PathBuf>) -> Vec<Value> {
    let mut noted = Noted::new();
    paths.iter().map(|p| app.look(p, &mut noted)).collect()
}

#[derive(Deserialize)]
struct Choice {
    token: u32,
    paused: bool,
    in_order: bool,
    /// One per file of the torrent, 0 = leave out. Empty = everything.
    prio: Vec<u8>,
    #[serde(default)]
    labels: Vec<String>,
}

#[tauri::command(async)]
fn add(app: State<App>, what: Choice) -> Res<String> {
    let bytes = lock(&app.looked).get(&what.token).cloned().ok_or("Choose the torrent again.")?;
    let r = app.ask(|reply| Command::Add { source: Source::Torrent(bytes), paused: what.paused, in_order: what.in_order, prio: what.prio, choose: false, labels: what.labels, reply });
    lock(&app.looked).remove(&what.token);
    r.map_err(|e| plain(&e))
}

#[tauri::command]
fn forget(app: State<App>, tokens: Vec<u32>) {
    let mut l = lock(&app.looked);
    for t in tokens {
        l.remove(&t);
    }
}

/// One that waits until the user has seen its files: a magnet link whose files are known
/// now, or a torrent from the watched folder. Shown like a .torrent that was chosen.
#[tauri::command(async)]
fn files_to_choose(app: State<App>, id: String) -> Res<Value> {
    let (bytes, later) = app.ask(|reply| Command::Choosing { id: id.clone(), reply }).map_err(|e| plain(&e))?;
    let info: Info = app.ask(|reply| Command::Inspect { torrent: bytes, reply }).map_err(|e| plain(&e))?;
    Ok(json!({ "choose": id, "id": info.id, "name": info.name, "size": info.size, "private": info.private, "later": later, "files": files_json(&info.files) }))
}

#[tauri::command(async)]
fn chosen(app: State<App>, id: String, paused: bool, in_order: bool, prio: Vec<u8>) -> Res<()> {
    app.send(Command::Chosen { id, paused, in_order, prio })
}

#[tauri::command(async)]
fn add_magnet(app: State<App>, link: String, paused: bool, labels: Option<Vec<String>>) -> Res<String> {
    let link = link.trim().to_string();
    if !link.to_lowercase().starts_with("magnet:?") || link.len() > 64 * 1024 || link.contains(char::is_whitespace) {
        return Err("That isn't a magnet link. It starts with \"magnet:?\".".into());
    }
    app.ask(|reply| Command::Add { source: Source::Magnet(link), paused, in_order: false, prio: vec![], choose: true, labels: labels.unwrap_or_default(), reply }).map_err(|e| plain(&e))
}

// ---------- what Windows opens with us ----------

/// Files and links Windows gave us and the page hasn't fetched yet.
static OPENED: Mutex<Vec<Opened>> = Mutex::new(Vec::new());
/// How many more there were than fit in there.
static LEFT_OUT: AtomicU32 = AtomicU32::new(0);

// ---------- the extra firewall lock ----------

/// What the last look found. None: not looked yet.
static FIREWALL: Mutex<Option<firewall::Lock>> = Mutex::new(None);

/// Looks at the extra firewall lock now and then, and says it once when it goes missing or changes.
fn watch_firewall(app: AppHandle) {
    std::thread::sleep(Duration::from_secs(20));
    loop {
        let Some(a) = app.try_state::<App>() else { return };
        let mut now = firewall::look(&a.home);
        // Nobody misses the lock without a VPN: there it's only in the way.
        let no_vpn = a.config().is_some_and(|c| c.without_vpn());
        if no_vpn && now == firewall::Lock::Missing {
            firewall::forget(&a.home);
            now = firewall::look(&a.home);
        }
        let before = lock(&FIREWALL).replace(now);
        if before != Some(now) {
            let words = match now {
                firewall::Lock::On if no_vpn => Some(LOCK_IN_THE_WAY),
                firewall::Lock::Missing => Some("The extra firewall lock is gone. Check that Only download through a VPN is on. Run the setup again to restore the rules."),
                firewall::Lock::Changed => Some("The extra firewall lock has changed. Check Windows Firewall, the four rules and your VPN setting."),
                firewall::Lock::Unreadable if before == Some(firewall::Lock::On) => Some("Windows couldn't confirm the extra firewall lock. Check your VPN setting."),
                _ => None,
            };
            if let Some(w) = words {
                if !matches!(now, firewall::Lock::Unreadable | firewall::Lock::On) {
                    note(Problem::FirewallLock, Detail::None);
                }
                lock(&a.view).notice("bad", w.into());
            }
        }
        drop(a);
        std::thread::sleep(Duration::from_secs(300));
    }
}

const LOCK_IN_THE_WAY: &str = "The extra firewall lock blocks downloads without a VPN. Run Honryuu's setup again to take it out.";

/// Without a VPN the lock blocks every download, so that's said at once.
fn lock_in_the_way(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(a) = app.try_state::<App>() else { return };
        if firewall::look(&a.home) == firewall::Lock::On {
            lock(&a.view).notice("bad", LOCK_IN_THE_WAY.into());
        }
    });
}

/// "I took the lock away myself."
#[tauri::command(async)]
fn firewall_forget(app: State<App>) {
    firewall::forget(&app.home);
    if lock(&FIREWALL).is_some_and(|l| l == firewall::Lock::Missing) {
        *lock(&FIREWALL) = Some(firewall::Lock::None);
    }
}

/// The block list as the window shows it: its file's name and how many ranges.
fn block_note(home: &Path) -> Option<Value> {
    blocklist::load_note(home).map(|(name, ranges)| json!({ "name": name, "ranges": ranges }))
}

/// Reads a block list from a file the user picks, and keeps Honryuu's own copy.
#[tauri::command(async)]
fn block_pick(handle: AppHandle, window: tauri::WebviewWindow, app: State<App>) -> Res<Option<Value>> {
    let picked = handle.dialog().file().set_parent(&window).set_title(tr("Choose a block list")).add_filter(tr("Block lists"), &["p2p", "dat", "txt", "list"]).add_filter(tr("All files"), &["*"]).blocking_pick_file();
    let Some(p) = picked else { return Ok(None) };
    let p = p.into_path().map_err(|e| e.to_string())?;
    let big = std::fs::metadata(&p).map_err(|_| "It can't be read.".to_string())?.len();
    if big > blocklist::MOST_BYTES {
        return Err("It's over 50 MB. Block lists are smaller: is it the right file?".into());
    }
    let bytes = std::fs::read(&p).map_err(|_| "It can't be read.".to_string())?;
    let list = blocklist::read(&bytes)?;
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    blocklist::keep(&app.home, &list, &name)?;
    // Without a download part running, it takes the list when it starts.
    let _ = app.send(Command::BlockList);
    Ok(Some(json!({ "name": name, "ranges": list.ranges(), "skipped": list.skipped })))
}

#[tauri::command(async)]
fn block_remove(app: State<App>) -> Res<()> {
    blocklist::forget(&app.home)?;
    let _ = app.send(Command::BlockList);
    Ok(())
}

/// Answers nothing but the password while the window is locked.
fn gated(handler: impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        if gate::refuses(invoke.message.command()) {
            invoke.resolver.reject("Honryuu is locked.");
            return true;
        }
        handler(invoke)
    }
}

fn opened_with(args: &[String]) -> opens::Start {
    let s = opens::read(args);
    let mut o = lock(&OPENED);
    for x in &s.opened {
        if o.contains(x) {
            continue;
        }
        if o.len() < 200 {
            o.push(x.clone());
        } else {
            LEFT_OUT.fetch_add(1, Ordering::Relaxed);
        }
    }
    s
}

/// The page asks for them when it's ready to show them. Nothing is added by itself.
#[tauri::command(async)]
fn opened(app: State<App>) -> Value {
    let all = std::mem::take(&mut *lock(&OPENED));
    let (mut noted, mut links, mut torrents) = (Noted::new(), vec![], vec![]);
    let since = std::time::Instant::now();
    for x in all {
        match x {
            Opened::Link(l) => links.push(l),
            // Right after the start the download part isn't there yet.
            Opened::File(f) => loop {
                let t = app.look(&f, &mut noted);
                if t["problem"] != NOT_YET || since.elapsed() > Duration::from_secs(20) {
                    torrents.push(t);
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            },
        }
    }
    json!({ "torrents": torrents, "links": links, "more": LEFT_OUT.swap(0, Ordering::Relaxed) })
}

/// Whether Windows may offer Honryuu for torrent files and magnet links, and whether it's chosen.
#[tauri::command(async)]
fn opens_state(app: State<App>) -> Value {
    if app.separate {
        return json!({ "can": false });
    }
    let s = opens::Entries::default().state();
    json!({ "can": true, "on": s.on, "torrents": s.torrents, "magnets": s.magnets })
}

#[tauri::command(async)]
fn opens_set(app: State<App>, on: bool) -> Res<()> {
    if app.separate {
        return Err("Only the normal Honryuu can do that.".into());
    }
    let e = opens::Entries::default();
    let r = if on { std::env::current_exe().and_then(|exe| e.add(&exe)) } else { e.remove() };
    r.map_err(|e| {
        note(Problem::OpenWith, &e);
        "Windows didn't accept the change. Try again.".into()
    })
}

/// Windows' own page for it. Only the user can choose, and only there.
#[tauri::command(async)]
fn opens_choose() -> Res<()> {
    opens::show_settings().then_some(()).ok_or_else(|| "Windows' settings didn't open. Open them yourself: Apps, Default apps, Honryuu.".into())
}

// ---------- torrents ----------

#[tauri::command]
fn act(app: State<App>, ids: Vec<String>, what: String) -> Res<()> {
    let act = match what.as_str() {
        "pause" => Act::Pause,
        "resume" => Act::Resume,
        "force" => Act::Force,
        "in_order" => Act::InOrder(true),
        "any_order" => Act::InOrder(false),
        "recheck" => Act::Recheck,
        "ask" => Act::Ask,
        "top" => Act::Top,
        "up" => Act::Up,
        "down" => Act::Down,
        "bottom" => Act::Bottom,
        _ => return Err("unknown".into()),
    };
    app.send(Command::Act { ids, act })
}

#[tauri::command(async)]
fn details(app: State<App>, id: String, what: String) -> Res<Value> {
    Ok(match what.as_str() {
        "files" => json!(files_json(&app.ask(|reply| Command::Files { id, reply })?)),
        "trackers" => {
            let t = app.ask(|reply| Command::Trackers { id, reply })?;
            json!(t.iter().map(|t| json!([t.state, t.people, t.host, t.message])).collect::<Vec<_>>())
        }
        "people" => {
            let p = app.ask(|reply| Command::People { id, reply })?;
            json!(p.iter().map(|p| json!([p.ppm, p.down, p.up, p.came_to_us, p.encrypted, p.app])).collect::<Vec<_>>())
        }
        _ => return Err("unknown".into()),
    })
}

#[tauri::command]
fn priorities(app: State<App>, id: String, prio: Vec<u8>) -> Res<()> {
    app.send(Command::Priorities { id, prio })
}

#[tauri::command]
fn remove(app: State<App>, ids: Vec<String>, files: bool) -> Res<()> {
    app.send(Command::Remove { ids, files })
}

/// Asks for a folder and moves them there. False if none was chosen.
#[tauri::command(async)]
fn move_to(handle: AppHandle, window: tauri::WebviewWindow, app: State<App>, ids: Vec<String>) -> Res<bool> {
    let now = ids.first().and_then(|id| lock(&app.view).rows.get(id).map(|r| r.folder.clone())).ok_or("It isn't in the list any more.")?;
    let mut ask = handle.dialog().file().set_parent(&window).set_title(tr("Where should it go?"));
    if !store::on_the_network(&now.to_string_lossy()) && now.is_dir() {
        ask = ask.set_directory(&now);
    }
    let Some(p) = ask.blocking_pick_folder() else { return Ok(false) };
    start_move(&app, ids, &p.into_path().map_err(|e| e.to_string())?).map(|_| true)
}

fn start_move(app: &App, ids: Vec<String>, folder: &Path) -> Res<()> {
    let folder = store::tidy(folder);
    relocate::folder_allowed(&folder)?;
    watching::not_watched(app.config().as_ref(), &folder)?;
    app.send(Command::Move { ids, folder })
}

/// Only in test builds: the same without Windows' window.
#[cfg(feature = "testing")]
#[tauri::command(async)]
fn move_there(app: State<App>, ids: Vec<String>, folder: PathBuf) -> Res<()> {
    start_move(&app, ids, &folder)
}

#[tauri::command]
fn stop_moving(app: State<App>) -> Res<()> {
    app.send(Command::StopMoving)
}

/// `disk`: also its file or folder. Empty = its own name.
#[tauri::command]
fn rename(app: State<App>, id: String, name: String, disk: bool) -> Res<()> {
    let name = clean(name.trim().into(), 200);
    if disk {
        relocate::name_for_disk(&name)?;
    }
    app.send(Command::Rename { id, name, disk })
}

/// Shows a torrent in the Explorer. Nothing is ever opened from here.
#[tauri::command(async)]
fn show_files(app: State<App>, id: String) -> Res<()> {
    let folder = lock(&app.view).rows.get(&id).map(|r| r.folder.clone()).ok_or("It isn't in the list any more.")?;
    let files = app.ask(|reply| Command::Files { id, reply }).unwrap_or_default();
    let first = files.iter().find_map(|f| f.path.split('\\').next().and_then(|top| store::inside(&folder, top)));
    let arg = match &first {
        Some(p) => format!("/select,\"{}\"", p.display()),
        None if folder.is_dir() => format!("\"{}\"", folder.display()),
        None => return Err("The folder isn't there any more.".into()),
    };
    let explorer = Path::new(&std::env::var("SystemRoot").unwrap_or("C:\\Windows".into())).join("explorer.exe");
    std::process::Command::new(explorer).raw_arg(arg).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn label(app: State<App>, ids: Vec<String>, label: String, on: bool) -> Res<()> {
    app.send(Command::Label { ids, label, on })
}

// ---------- statistics and history ----------

/// `before`: [down, up, when] from the app they came from.
/// [hour since 1970, VPN, TCP in, TCP out, uTP in, out, DHT in, out, trackers in, out, files in, out]
#[tauri::command(async)]
fn stats(app: State<App>) -> Value {
    let b = lock(&app.book);
    let t: Vec<Value> = b.traffic.iter().map(|((h, v), t)| json!([h, v, t])).collect();
    json!({ "vpns": b.vpns, "traffic": t, "before": b.before })
}

/// The five torrents that moved the most from hour `from` to before hour `to`:
/// [name, bytes] each, down and up. `on`: the history is on (without it none are counted).
#[tauri::command(async)]
fn stats_top(app: State<App>, from: u64, to: u64) -> Value {
    let on = app.config().is_some_and(|c| c.history);
    let b = lock(&app.book);
    let named = |v: Vec<(String, u64)>| v.into_iter().map(|(id, n)| json!([b.history.get(&id).map_or("", |e| e.name.as_str()), n])).collect::<Vec<_>>();
    let [down, up] = b.tops(from, to, 5);
    json!({ "on": on, "down": named(down), "up": named(up) })
}

#[tauri::command(async)]
fn history(app: State<App>) -> Vec<Value> {
    let b = lock(&app.book);
    b.history.iter().map(|(id, e)| json!([id, e.name, e.size, e.down, e.up, e.added, e.finished, e.removed, e.private, !e.link.is_empty()])).collect()
}

#[tauri::command(async)]
fn add_again(app: State<App>, id: String) -> Res<String> {
    let link = lock(&app.book).history.get(&id).map(|e| e.link.clone()).filter(|l| !l.is_empty()).ok_or("There's no link saved for this one.")?;
    app.ask(|reply| Command::Add { source: Source::Magnet(link), paused: false, in_order: false, prio: vec![], choose: true, labels: vec![], reply }).map_err(|e| plain(&e))
}

fn saved(ok: bool) -> Res<()> {
    if !ok {
        book_not_saved();
        return Err("Couldn't be saved. Is the disk full?".into());
    }
    Ok(())
}

/// Forgets some, or with none given everything that isn't in the list.
#[tauri::command(async)]
fn forget_history(app: State<App>, ids: Vec<String>) -> Res<()> {
    let mut b = lock(&app.book);
    if ids.is_empty() {
        b.forget_history();
    } else {
        b.forget(&ids);
    }
    saved(b.save_clean())
}

#[tauri::command(async)]
fn forget_stats(app: State<App>) -> Res<()> {
    let mut b = lock(&app.book);
    b.forget_traffic();
    saved(b.save_clean())
}

// ---------- settings ----------

#[tauri::command]
fn settings(app: State<App>) -> Res<Value> {
    let mut c = app.config().ok_or("No settings yet.")?;
    let mut v = json!({
        "vpn": c.vpn.guid, "vpn_name": c.vpn.friendly_name, "folder": c.download_dir.to_string_lossy(),
        "dht": c.dht, "pex": c.pex, "require_encryption": c.require_encryption, "slow_on": c.slow_on, "slow_plan": c.slow_plan,
        "require_vpn": c.require_vpn, "gate": gate::has(), "firewall": lock(&FIREWALL).map(firewall::Lock::word), "natpmp": c.natpmp, "manual_port": c.manual_port, "history": c.history, "watch": watching::state(&c), "watch_start": c.watch_start, "label_folders": c.label_folders, "block_list": block_note(&app.home), "search_sources": find::sources(&app.home),
    });
    for k in NUMBERS {
        v[k] = json!(c.number(k).map(|x| *x));
    }
    Ok(v)
}

/// Changes one setting. The VPN and the folder go through `choose`.
#[tauri::command(async)]
fn set(handle: AppHandle, app: State<App>, name: String, value: Value) -> Res<()> {
    let _change = lock(&PREFERENCES);
    let mut c = app.config().ok_or("No settings yet.")?;
    let mut again = false;
    let flag = || value.as_bool().ok_or("yes or no".to_string());
    match name.as_str() {
        "dht" => c.dht = flag()?,
        "pex" => c.pex = flag()?,
        "require_encryption" => c.require_encryption = flag()?,
        "slow_on" => c.slow_on = flag()?,
        "slow_plan" => c.slow_plan = flag()?,
        "history" => c.history = flag()?,
        "watch_start" => c.watch_start = flag()?,
        // value: [label, on]. Only names that can be a folder; it's made when a torrent goes there.
        "label_folder" => {
            let (l, on) = value.as_array().and_then(|a| Some((honryuu::store::label(a.first()?.as_str()?)?, a.get(1)?.as_bool()?))).ok_or("a label")?;
            c.label_folders.retain(|x| *x != l);
            if on {
                if !honryuu::config::Config::folder_name_ok(&l) {
                    return Err("That label can't be a folder's name. Leave out \\ / : * ? \" < > | and a dot or space at the end.".into());
                }
                if c.label_folders.len() >= 30 {
                    return Err("At most 30 labels can have a folder of their own.".into());
                }
                c.label_folders.push(l);
            }
        }
        "natpmp" => {
            c.natpmp = flag()?;
            again = true;
        }
        // Off only through the window's two warnings. Everything starts again either way.
        "require_vpn" => {
            c.require_vpn = flag()?;
            if c.require_vpn && c.vpn.guid.is_empty() {
                return Err("Choose your VPN first.".into());
            }
            again = true;
        }
        "manual_port" => {
            c.manual_port = value.as_u64().filter(|p| *p == 0 || (1024..=65535).contains(p)).ok_or("A port between 1024 and 65535.")? as u16;
            again = true;
        }
        k => {
            let n = value.as_u64().filter(|n| *n <= 10_000_000).ok_or("a number")? as u32;
            *c.number(k).ok_or("unknown")? = n;
        }
    }
    if again {
        if !app.stop(Duration::from_secs(25), false) {
            return Err(STILL_SAVING.into());
        }
        app.start_with(&c)?;
        if name == "require_vpn" && !c.require_vpn {
            lock_in_the_way(&handle);
        }
        return Ok(());
    }
    app.keep(c)
}

// ---------- closing, and starting with Windows ----------

/// The page heard that somebody wants to close it, and asks them what they mean.
#[tauri::command]
fn heard() {
    tray::heard();
}

/// The answer, remembered for the next time.
#[tauri::command(async)]
fn close_how(handle: AppHandle, app: State<App>, keep: bool) -> Res<()> {
    let _change = lock(&PREFERENCES);
    let mut c = app.config().ok_or("No settings yet.")?;
    if gate::shut() {
        return Err("Unlock Honryuu first.".into());
    }
    c.on_close = if keep { 1 } else { 2 };
    let r = app.keep(c);
    if keep {
        r?;
        tray::go_away(&handle);
    } else {
        tray::quit(&handle);
    }
    Ok(())
}

#[tauri::command(async)]
fn startup_state(app: State<App>) -> Value {
    if app.separate {
        return json!({ "can": false });
    }
    let s = startup::Entry::default().state();
    json!({ "can": true, "on": s.on, "blocked": s.blocked })
}

#[tauri::command(async)]
fn startup_set(app: State<App>, on: bool) -> Res<()> {
    if app.separate {
        return Err("Only the normal Honryuu can do that.".into());
    }
    let e = startup::Entry::default();
    let r = if on { std::env::current_exe().and_then(|exe| e.add(&exe)) } else { e.remove() };
    r.map_err(|e| {
        note(Problem::StartWith, &e);
        "Windows didn't accept the change. Try again.".into()
    })
}

/// Windows' own list. What's switched off there, only the user switches on again.
#[tauri::command(async)]
fn startup_choose() -> Res<()> {
    startup::show_settings().then_some(()).ok_or_else(|| "Windows' settings didn't open. Open them yourself: Apps, Startup.".into())
}

// ---------- what went wrong ----------

/// The list of problems. It holds our own words and nothing else: `problems.rs`.
#[tauri::command(async)]
fn problem_log() -> Value {
    let list: Vec<Value> = problems::list()
        .into_iter()
        .map(|p| json!({ "when": p.when, "version": p.version, "place": p.place, "what": p.what, "fix": p.fix, "code": p.code, "detail": p.detail, "spot": p.spot, "times": p.times }))
        .collect();
    json!({ "on": problems::is_on(), "list": list, "report": problems::report() })
}

/// False if it didn't work. The page says so.
#[tauri::command(async)]
fn clear_problems() -> bool {
    problems::clear()
}

#[tauri::command(async)]
fn record_problems(on: bool) -> bool {
    problems::set_on(on)
}

/// The language chosen in the settings. Empty, also for anything unknown or damaged: the same as Windows.
fn language(home: &Path) -> String {
    let chosen = std::fs::read(home.join(LANGUAGE)).ok().and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
    words::TAGS.into_iter().find(|t| *t == chosen.trim()).unwrap_or_default().into()
}

fn keep_language(home: &Path, choice: &str) -> std::io::Result<()> {
    let to = home.join(LANGUAGE);
    if choice.is_empty() {
        return match std::fs::remove_file(&to) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let new = home.join("language.tmp");
    std::fs::write(&new, choice)?;
    std::fs::rename(&new, &to)
}

/// The page loads itself again afterwards. The icon next to the clock looks by itself.
#[tauri::command(async)]
fn language_set(app: State<App>, choice: String) -> Res<()> {
    if !choice.is_empty() && !words::TAGS.contains(&choice.as_str()) {
        return Err("That didn't work.".into());
    }
    let _change = lock(&PREFERENCES);
    keep_language(&app.home, &choice).map_err(|e| {
        note(Problem::SettingsSave, &e);
        format!("Couldn't save the settings: {e}")
    })?;
    words::speak(&choice);
    Ok(())
}

/// An error in the page: which of our files, line and column, never its text.
#[tauri::command(async)]
fn page_problem(part: u8, line: u32, column: u32) {
    const OURS: [&str; 9] = [include_str!("../ui/app.js"), include_str!("../ui/menu.js"), include_str!("../ui/book.js"), include_str!("../ui/scene.js"), include_str!("../ui/moving.js"), include_str!("../ui/waters.js"), include_str!("../ui/words.js"), include_str!("../ui/feeds.js"), include_str!("../ui/search.js")];
    static SEEN: AtomicU32 = AtomicU32::new(0);
    let seen = SEEN.load(Ordering::Relaxed);
    if seen >= 10 {
        return;
    }
    SEEN.store(seen + 1, Ordering::Relaxed);
    // Only a place that really is in that file. The rest is 0:0.
    let file = OURS.get(part as usize).unwrap_or(&OURS[0]);
    let there = (line > 0).then(|| file.lines().nth(line as usize - 1)).flatten().is_some_and(|l| column as usize <= l.encode_utf16().count() + 1);
    let (line, column) = if there { (line, column) } else { (0, 0) };
    let p = match part {
        1 => Problem::PageMenu,
        2 => Problem::PageBook,
        3 | 5 => Problem::PageRiver,
        4 => Problem::PageMoving,
        _ => Problem::Page,
    };
    note(p, Detail::Page(line, column));
}

// ---------- start ----------

/// True if no other Honryuu uses this folder. Two would undo each other's files.
/// Windows lets go of the name when the program ends, however it ends.
fn alone_with(home: &Path) -> bool {
    use std::os::raw::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(security: *const c_void, owned: i32, name: *const u16) -> *mut c_void;
    }
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(window: *mut c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    const NOT_ALLOWED: i32 = 5;
    const ALREADY_EXISTS: i32 = 183;
    let name = honryuu::wide(&honryuu::lock_name(home));
    let m = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    let e = std::io::Error::last_os_error().raw_os_error();
    if m.is_null() && e == Some(NOT_ALLOWED) {
        // It's there, but somebody with more rights opened it.
        let (text, title) = (honryuu::wide(tr("Honryuu is already open, started as administrator. Close that one first.")), honryuu::wide("Honryuu"));
        unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x40) };
        return false;
    }
    m.is_null() || e != Some(ALREADY_EXISTS)
}

/// While this copy closes, it can't take a new start any more: that one waits until it's gone.
pub fn closing_sign(home: &Path) {
    use std::os::raw::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(security: *const c_void, owned: i32, name: *const u16) -> *mut c_void;
    }
    static SIGN: OnceLock<usize> = OnceLock::new();
    // Kept until the process ends, which takes the sign away.
    SIGN.get_or_init(|| {
        let name = honryuu::wide(&format!("{} closing", honryuu::lock_name(home)));
        unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) as usize }
    });
}

/// Started while another copy closes: handed to it, nothing would open. So wait until it's gone.
/// After two seconds a small note says why nothing is there yet, and if it never goes, a message.
fn wait_while_closing(home: &Path, visible: bool) {
    use std::os::raw::c_void;
    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
            parent: *mut c_void, menu: *mut c_void, instance: *mut c_void, param: *mut c_void) -> *mut c_void;
        fn DestroyWindow(window: *mut c_void) -> i32;
        fn PeekMessageW(msg: *mut u8, window: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
        fn TranslateMessage(msg: *const u8) -> i32;
        fn DispatchMessageW(msg: *const u8) -> isize;
        fn GetSystemMetrics(index: i32) -> i32;
        fn SendMessageW(window: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
        fn MessageBoxW(window: *mut c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn GetStockObject(index: i32) -> *mut c_void;
    }
    let start = std::time::Instant::now();
    let mut note: *mut c_void = std::ptr::null_mut();
    let mut msg = [0u8; 64];
    while is_closing(home) {
        if start.elapsed() > Duration::from_secs(60) {
            if !note.is_null() {
                unsafe { DestroyWindow(note) };
            }
            if visible {
                let (text, title) = (honryuu::wide(tr("Honryuu is still closing from last time and doesn't finish. Try again in a minute. If it stays this way, restart Windows.")), honryuu::wide("Honryuu"));
                unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x30) };
            }
            std::process::exit(1);
        }
        if visible && note.is_null() && start.elapsed() > Duration::from_secs(2) {
            const WS_POPUP: u32 = 0x8000_0000;
            const WS_VISIBLE: u32 = 0x1000_0000;
            const WS_BORDER: u32 = 0x0080_0000;
            const SS_CENTER_BOTH: u32 = 0x0001 | 0x0200;
            const WS_EX_TOPMOST_TOOL: u32 = 0x0008 | 0x0080;
            let (w, h) = (420, 90);
            let (x, y) = unsafe { ((GetSystemMetrics(0) - w) / 2, (GetSystemMetrics(1) - h) / 2) };
            let (class, text) = (honryuu::wide("STATIC"), honryuu::wide(tr("Honryuu is finishing its last session…")));
            note = unsafe { CreateWindowExW(WS_EX_TOPMOST_TOOL, class.as_ptr(), text.as_ptr(), WS_POPUP | WS_VISIBLE | WS_BORDER | SS_CENTER_BOTH,
                x, y, w, h, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
            if !note.is_null() {
                const WM_SETFONT: u32 = 0x30;
                const DEFAULT_GUI_FONT: i32 = 17;
                unsafe { SendMessageW(note, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1) };
            }
        }
        while unsafe { PeekMessageW(msg.as_mut_ptr(), std::ptr::null_mut(), 0, 0, 1) } != 0 {
            unsafe { TranslateMessage(msg.as_ptr()) };
            unsafe { DispatchMessageW(msg.as_ptr()) };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !note.is_null() {
        unsafe { DestroyWindow(note) };
    }
}

/// For trying the note and the message: holds the sign of a closing copy for a while.
#[test]
#[ignore]
fn holds_the_closing_sign() {
    let Ok(home) = std::env::var("HONRYUU_SIGN_HOME") else { return };
    closing_sign(Path::new(&home));
    let secs = std::env::var("HONRYUU_SIGN_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    std::thread::sleep(Duration::from_secs(secs));
}

/// When somebody last started Honryuu while it was open, in Windows' clock.
static STARTED_AGAIN: Mutex<Option<u32>> = Mutex::new(None);

#[link(name = "kernel32")]
extern "system" {
    fn GetTickCount() -> u32;
}

/// When Windows was last asked to close the window, or 0. Taken as the message arrives
/// (`watch_for_shutdown`): our own "close requested" can come later, and the time would be another
/// message's by then.
static ASKED_TO_CLOSE: AtomicU32 = AtomicU32::new(0);

/// Whether the start came after the close was asked for. The clock starts over every 49 days.
fn came_after(start: u32, close: u32) -> bool {
    start.wrapping_sub(close) as i32 >= 0
}

/// Asked to close: has it been started again since? When Honryuu is busy, Windows hands it the
/// later start before the close, and the window would come and go again. So it stays open.
fn wanted_again() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetMessageTime() -> i32;
    }
    // The window's own X doesn't go through Windows' message, so it leaves no time there. Without
    // this, a start from any time before would keep the window open at the first click.
    let asked = match ASKED_TO_CLOSE.swap(0, Ordering::SeqCst) {
        0 => unsafe { GetMessageTime() as u32 },
        at => at,
    };
    lock(&STARTED_AGAIN).take().is_some_and(|start| came_after(start, asked))
}

/// This copy is the one that stays, and hasn't handed its start to another.
static OURS: AtomicBool = AtomicBool::new(false);

/// Let go of when this start was handed to the copy that's open, right before the program ends.
/// If that one was closing in the same moment, nothing would open. So it starts once more, and that
/// one waits until the other is gone.
struct Handed(PathBuf);
impl tauri::Resource for Handed {}
impl Drop for Handed {
    fn drop(&mut self) {
        if OURS.load(Ordering::SeqCst) || (!is_closing(&self.0) && honryuu::is_open(&self.0)) {
            return;
        }
        if let Ok(me) = std::env::current_exe() {
            let _ = std::process::Command::new(me).args(std::env::args_os().skip(1)).spawn();
        }
    }
}

/// Whether a copy for this folder is closing right now (`closing_sign`).
fn is_closing(home: &Path) -> bool {
    use std::os::raw::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    const SYNCHRONIZE: u32 = 0x0010_0000;
    let name = honryuu::wide(&format!("{} closing", honryuu::lock_name(home)));
    let h = unsafe { OpenMutexW(SYNCHRONIZE, 0, name.as_ptr()) };
    !h.is_null() && unsafe { CloseHandle(h) } != 0
}

#[test]
fn a_start_after_the_close_counts() {
    assert!(came_after(101, 100) && came_after(100, 100) && came_after(3, u32::MAX));
    assert!(!came_after(100, 101) && !came_after(u32::MAX, 3));
}

static WINDOW: OnceLock<AppHandle> = OnceLock::new();

/// Windows signs out or shuts down, and may end us right after saying so: the
/// sign "still open" goes first, then whatever can be saved in a moment.
/// Also keeps Alt from opening the window's hidden menu.
fn watch_for_shutdown(window: &tauri::WebviewWindow) {
    use std::os::raw::c_void;
    type Proc = unsafe extern "system" fn(*mut c_void, u32, usize, isize, usize, usize) -> isize;
    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: *mut c_void, proc: Proc, id: usize, data: usize) -> i32;
        fn DefSubclassProc(hwnd: *mut c_void, msg: u32, w: usize, l: isize) -> isize;
    }
    unsafe extern "system" fn after(hwnd: *mut c_void, msg: u32, w: usize, l: isize, _: usize, _: usize) -> isize {
        #[link(name = "user32")]
        extern "system" {
            fn GetMessageTime() -> i32;
        }
        const WM_CLOSE: u32 = 0x10;
        const WM_ENDSESSION: u32 = 0x16;
        const WM_SYSCOMMAND: u32 = 0x112;
        const SC_KEYMENU: usize = 0xF100;
        if msg == WM_CLOSE {
            ASKED_TO_CLOSE.store(GetMessageTime() as u32, Ordering::SeqCst);
        }
        if msg == WM_ENDSESSION && w != 0 {
            leave();
        }
        // Alt or F10 alone would open a menu nobody sees: the page then waits for it, and the next key is lost.
        // Alt+Space, which has the space with it, still opens the one to move the window with.
        if msg == WM_SYSCOMMAND && w & 0xFFF0 == SC_KEYMENU && l == 0 {
            return 0;
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
    let _ = WINDOW.set(window.app_handle().clone());
    if let Ok(hwnd) = window.hwnd() {
        unsafe { SetWindowSubclass(hwnd.0 as _, after, 1, 0) };
    }
}

/// The way out when there's no time.
fn leave() {
    problems::finish();
    if let Some(app) = WINDOW.get().and_then(|w| w.try_state::<App>()) {
        last_moment(&app);
    }
    problems::finish();
}

fn last_moment(app: &App) {
    app.closing.store(true, Ordering::SeqCst); // nothing starts any more
    save_frame(app);
    app.stop(Duration::from_millis(2500), true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up() -> App {
        let home = std::env::temp_dir().join(format!("honryuu-window-{}", honryuu::rand::name()));
        std::fs::create_dir_all(&home).unwrap();
        App {
            view: Arc::default(),
            book: Arc::new(Mutex::new(Records::open(&home))),
            home,
            engine: Mutex::new(None),
            looked: Mutex::default(),
            next: AtomicU32::new(1),
            closing: AtomicBool::new(false),
            moving: Default::default(),
            watching: Default::default(),
            crashed: AtomicBool::new(false),
            separate: true,
        }
    }

    #[test]
    fn run_as_administrator_is_refused_and_nothing_else() {
        assert!(refused(Some(2)) && refused(None));
        // UAC off or the built-in administrator, and the normal start.
        assert!(!refused(Some(1)) && !refused(Some(3)));
    }

    #[test]
    fn settings_that_cant_be_saved_dont_stop_the_downloads() {
        use std::os::windows::fs::OpenOptionsExt;
        let app = made_up();
        let mut c = Config { download_dir: app.home.join("downloads"), ..Config::default() };
        c.vpn.guid = "{made up}".into();
        // The first start: without settings nothing starts.
        std::fs::create_dir(Config::path(&app.home)).unwrap();
        assert!(app.start_with(&c).is_err() && lock(&app.engine).is_none());
        std::fs::remove_dir(Config::path(&app.home)).unwrap();
        c.save(&app.home).unwrap();
        // It can be read, but not replaced.
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(Config::path(&app.home)).unwrap();
        c.require_vpn = false;
        assert!(app.start_with(&c).is_err());
        assert!(lock(&app.engine).is_some(), "it goes on");
        assert!(app.config().unwrap().require_vpn, "with the guard it had");
        assert!(app.stop(Duration::from_secs(10), true));
        drop(held);
        let _ = std::fs::remove_dir_all(&app.home);
    }

    #[test]
    fn at_a_shutdown_the_windows_place_is_saved_before_anything_slow() {
        let app = made_up();
        *lock(&FRAME) = Some(Frame { normal: Some((-1600, 90, 1200, 700)), screen: Some("Left".into()), maximized: true, minimized: false });
        let (tx, rx) = mpsc::channel();
        let file = app.home.join("window-position.json");
        let (told, saved) = mpsc::channel();
        // A download part that's busy when Windows says so.
        let thread = std::thread::spawn(move || {
            assert!(matches!(rx.recv(), Ok(Command::Quit)));
            told.send(file.is_file()).unwrap();
            std::thread::sleep(Duration::from_millis(3500));
        });
        *lock(&app.engine) = Some(Engine { tx, leaving: Leaving::default(), thread });
        let start = std::time::Instant::now();
        last_moment(&app);
        assert!(saved.recv().unwrap(), "the place comes first");
        assert!(start.elapsed() < Duration::from_millis(3400), "Windows doesn't wait");
        let f = fs_frame(&app.home).unwrap();
        assert!(f.normal == Some((-1600, 90, 1200, 700)) && f.screen.as_deref() == Some("Left") && f.maximized && !f.minimized);
        let _ = std::fs::remove_dir_all(&app.home);
    }
}

/// Whether somebody chose "Run as administrator", while their other programs have fewer rights. False
/// where Windows gives every program those rights: with UAC off, or in the built-in administrator's account.
fn raised() -> bool {
    use std::ffi::c_void;
    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
        fn GetTokenInformation(token: *mut c_void, what: i32, into: *mut c_void, room: u32, size: *mut u32) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn CloseHandle(h: *mut c_void) -> i32;
    }
    const TOKEN_QUERY: u32 = 8;
    const TOKEN_ELEVATION_TYPE: i32 = 18;
    let (mut token, mut kind, mut size) = (std::ptr::null_mut(), 0i32, 0);
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return true;
        }
        let asked = GetTokenInformation(token, TOKEN_ELEVATION_TYPE, (&raw mut kind).cast(), 4, &mut size);
        CloseHandle(token);
        refused((asked != 0).then_some(kind))
    }
}

/// Windows' word for it: 1 = everything here has the same rights, 2 = raised by hand, 3 = the normal,
/// lower ones. None = Windows didn't say.
fn refused(kind: Option<i32>) -> bool {
    !matches!(kind, Some(1 | 3))
}

fn main() {
    // `args()` would give up on a file name that isn't proper Unicode.
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let opens::Start { home: own_home, quit, quiet, .. } = opened_with(&args);
    // Before anything is written or started: the list and the settings can be changed by any program of
    // this person, and none of them may lead one with more rights somewhere.
    if raised() {
        if !quit && !quiet {
            words::speak(""); // nothing is read from the folder yet
            #[link(name = "user32")]
            extern "system" {
                fn MessageBoxW(window: *mut std::ffi::c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
            }
            let (text, title) = (honryuu::wide(tr("Start this normally, not as administrator. Honryuu is only for your own Windows account and needs no special rights.")), honryuu::wide("Honryuu"));
            unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0x30) };
        }
        std::process::exit(6);
    }
    WITH_WINDOWS.store(quiet, Ordering::SeqCst);
    let alone = own_home.is_some();
    let home = own_home.unwrap_or_else(|| PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into())).join("Honryuu"));
    let _ = std::fs::create_dir_all(&home);
    words::speak(&language(&home));
    // Asked to close: the closing copy is doing that already.
    if !quit {
        wait_while_closing(&home, !quiet);
    }
    gate::start(&home);

    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(feature = "testing")]
    {
        context.config_mut().identifier += ".test";
    }
    let mut builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init());
    // A test copy has an identifier of its own, so it never talks to the normal one.
    if !alone || cfg!(feature = "testing") {
        if !quit && !quiet {
            let home = home.clone();
            builder = builder.plugin(tauri::plugin::Builder::<_, ()>::new("handed").setup(move |app, _| {
                app.resources_table().add(Handed(home));
                Ok(())
            }).build());
        }
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _| {
            let start = opened_with(args.get(1..).unwrap_or_default());
            // Opened again just as this one closes: the new one sees that, and starts once more (`Handed`).
            if app.try_state::<App>().is_some_and(|a| a.closing.load(Ordering::SeqCst)) {
                return;
            }
            if start.quit {
                return tray::quit(app);
            }
            // Windows starts us, and somebody was faster.
            if start.quiet {
                return;
            }
            *lock(&STARTED_AGAIN) = Some(unsafe { GetTickCount() });
            tray::come_back(app);
            let _ = app.emit("opened", ());
        }));
    }
    if !alone {
        builder = builder
            .plugin(tauri_plugin_window_state::Builder::default().skip_initial_state("main").with_state_flags(tauri_plugin_window_state::StateFlags::all() & !tauri_plugin_window_state::StateFlags::VISIBLE).build());
    }
    builder
        .invoke_handler(gated(tauri::generate_handler![
            #[cfg(feature = "testing")]
            look_at,
            #[cfg(feature = "testing")]
            move_there,
            #[cfg(feature = "testing")]
            watching::watch_there,
            boot, show, backdrop, news, vpns, first_folder, pick_folder, choose, pick_torrents, add, forget, add_magnet, files_to_choose, chosen, opened, opens_state, opens_set, opens_choose, heard, close_how, startup_state, startup_set, startup_choose, act, details, priorities, remove, move_to, stop_moving, rename, show_files, settings, set, watching::watch_set, label, stats, stats_top, history, add_again, forget_history, forget_stats, problem_log, clear_problems, record_problems, page_problem, language_set,
            move_in::move_look, move_in::move_step, move_in::move_bring, move_in::move_end,
            gate::gate_shut, gate::gate_enter, gate::gate_close, gate::gate_set, firewall_forget, update::update_check, update::update_install, leak::leak_check,
            make::make_pick, make::make_torrent, make::make_stop, block_pick, block_remove, feeds::feeds_state, feeds::feeds_do,
            find::search, find::search_add, find::search_source_add, find::search_source_set, find::search_source_remove
        ]))
        .setup(move |app| {
            // Only here, a second copy of the program is gone already. Asked to close, and none is open: done.
            if quit || !alone_with(&home) {
                std::process::exit(0);
            }
            OURS.store(true, Ordering::SeqCst);
            let crashed = problems::start(&home.join("Problems"));
            let log = home.join("engine.log");
            if !honryuu::log::TESTING {
                if !honryuu::log::remove_old(&home) {
                    note(Problem::OldLogs, Detail::None);
                }
            } else if std::fs::metadata(&log).is_ok_and(|m| m.len() > 5 * 1024 * 1024) {
                let _ = std::fs::rename(&log, home.join("engine-old.log"));
            }
            let _ = honryuu::log::open(&log);
            let book = Records::open(&home);
            if book.problem.is_some() {
                note(if book.keeps() { Problem::BookRead } else { Problem::BookKey }, Detail::None);
            }
            app.manage(App {
                home: home.clone(),
                view: Arc::default(),
                book: Arc::new(Mutex::new(book)),
                engine: Mutex::new(None),
                looked: Mutex::default(),
                next: AtomicU32::new(1),
                closing: AtomicBool::new(false),
                moving: Default::default(),
                watching: Default::default(),
                crashed: AtomicBool::new(crashed),
                separate: alone,
            });
            {
                let app = app.handle().clone();
                std::thread::spawn(move || watch_firewall(app));
            }
            {
                let home = home.clone();
                std::thread::spawn(move || update::clear_old(&home, Duration::from_secs(3600)));
            }
            // Switched on once, and the program has moved since.
            if !alone {
                if let Ok(exe) = std::env::current_exe() {
                    let e = opens::Entries::default();
                    if e.is_old(&exe) {
                        if let Err(e) = e.add(&exe) {
                            note(Problem::OpenWith, &e);
                        }
                    }
                    let s = startup::Entry::default();
                    if s.is_old(&exe) {
                        if let Err(e) = s.add(&exe) {
                            note(Problem::StartWith, &e);
                        }
                    }
                }
            }
            // The page is inside the program. Its browser part gets no way to
            // the internet at all: every address leads nowhere.
            #[allow(unused_mut)]
            let mut browser = String::from(
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --no-pings \
                 --proxy-server=http://127.0.0.1:9 --proxy-bypass-list=<-loopback>",
            );
            #[cfg(feature = "testing")]
            browser.push_str(" --remote-debugging-port=9377");
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title("Honryuu")
                .inner_size(1240.0, 800.0)
                .min_inner_size(820.0, 520.0)
                .center()
                .decorations(false)
                .shadow(true)
                .visible(false)
                .background_color(Color(7, 22, 29, 255))
                .additional_browser_args(&browser)
                .data_directory(home.join("webview"))
                .on_navigation(|u| u.scheme() == "tauri" || u.host_str() == Some("tauri.localhost"))
                // The page asks for its words each time it's loaded, so a new choice counts at once.
                .on_web_resource_request({
                    let home = home.clone();
                    move |ask, answer| {
                        if ask.uri().path() == "/words-now.js" {
                            *answer.body_mut() = words::page(&language(&home), "words", "said").into();
                        }
                    }
                })
                .build()?;
            watch_for_shutdown(&window);
            let state = app.state::<App>();
            restore_frame(&window, &state);
            if Config::load_patiently(&state.home).is_ok() {
                state.start();
            }
            watch_for_drive(app.handle());
            watching::start(app.handle());
            if tray::start(app.handle()).is_err() {
                note(Problem::ClockIcon, Detail::None);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                if wanted_again() {
                    return tray::come_back(window.app_handle());
                }
                tray::close(window.app_handle());
            }
            // Minimized or closed, nothing has to be drawn.
            WindowEvent::Moved(_) => remember_frame(window),
            WindowEvent::Resized(_) => {
                remember_frame(window);
                if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                    let page: &tauri::Webview = w.as_ref();
                    let _ = if tray::is_away() || window.is_minimized().unwrap_or(false) { page.hide() } else { page.show() };
                }
            }
            // While locked, a dropped file isn't even read: "already in your list" would tell too much.
            WindowEvent::DragDrop(_) if gate::shut() => {}
            WindowEvent::DragDrop(e) => match e {
                DragDropEvent::Enter { paths, .. } => {
                    let n = paths.iter().filter(|p| is_torrent(p)).count();
                    let _ = window.emit("hover", n);
                }
                DragDropEvent::Leave => {
                    let _ = window.emit("hover", -1);
                }
                DragDropEvent::Drop { paths, .. } => {
                    let paths: Vec<PathBuf> = paths.iter().filter(|p| is_torrent(p)).cloned().collect();
                    let window = window.clone();
                    std::thread::spawn(move || {
                        window.state::<App>().look_all(&paths, |some| drop(window.emit("looked", some)));
                    });
                }
                _ => {}
            },
            _ => {}
        })
        .build(context)
        .expect("Honryuu couldn't open its window")
        .run(|_, e| {
            if let tauri::RunEvent::Exit = e {
                leave();
            }
        });
}
