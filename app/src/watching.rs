//! The watched folder: takes what `watch.rs` finds and adds it, as if somebody had chosen it.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::Duration;

use honryuu::config::Config;
use honryuu::problem_list::Problem;
use honryuu::problems::{note, Detail};
use honryuu::proto::clean;
use honryuu::supervisor::NOT_YET;
use honryuu::view::{Command, Source};
use honryuu::watch::{self, Watch};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::{lock, plain, words::tr, App, Noted, Res, NOT_RUNNING, NO_ANSWER};

const EVERY: Duration = Duration::from_secs(3);
/// So many looks without the folder until we say so: a drive can need a moment after the start.
const PATIENCE: u32 = 20;
/// So often a file is tried that can't be read: something else may be holding it.
const HELD: u32 = 10;
/// And one the download part gives no answer about. It may have crashed over it, and then everything
/// stands still each time. But it can also just be busy for a minute.
const SILENT: u32 = 5;

#[derive(Default)]
pub struct Watching {
    now: Option<Watch>,
    missed: u32,
}

/// Goes on where it stopped last time.
pub fn start(handle: &AppHandle) {
    let app = handle.state::<App>();
    if let Some(c) = app.config().filter(|c| c.watch && !c.watch_dir.as_os_str().is_empty()) {
        lock(&app.watching).now = Some(Watch::open(&app.home, &c.watch_dir));
    }
    let handle = handle.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(EVERY);
        let app = handle.state::<App>();
        if app.closing.load(Ordering::SeqCst) {
            return;
        }
        look(&app, &mut lock(&app.watching));
    });
}

fn look(app: &App, w: &mut Watching) {
    let Some(watch) = &mut w.now else { return };
    // A torrent on its way to another folder may be a file in this one before it's written down whose it is.
    if lock(&app.view).rows.values().any(|r| r.state == "moving") {
        return;
    }
    let new = match watch.look() {
        Ok(n) => n,
        Err(e) => {
            w.missed += 1;
            if w.missed == PATIENCE {
                note(Problem::WatchedFolder, &e);
                say(app, "bad", "Your watched folder can't be read right now. Honryuu keeps looking for it.".into());
            }
            return;
        }
    };
    w.missed = 0;
    let Some(c) = app.config().filter(|_| !new.is_empty()) else { return };
    let (mut noted, mut finished, mut names, mut dangers) = (Noted::new(), vec![], vec![], 0);
    for n in new {
        let path = &n.path;
        // Something the box may write to: no torrent of ours. `watch.rs` says why.
        if watch::open_to_box(&app.home, &c.download_dir, path) {
            finished.push(n);
            continue;
        }
        let what = app.read(path, &mut noted).and_then(|(bytes, info)| {
            if lock(&app.view).rows.contains_key(&info.id) {
                return Ok(None);
            }
            match app.ask(|reply| Command::Add { source: Source::Torrent(bytes), paused: !c.watch_start, in_order: false, prio: vec![], choose: true, labels: vec![], reply }) {
                Ok(_) => Ok(Some(info)),
                Err(e) if e.to_lowercase().contains("already") => Ok(None),
                Err(e) => Err(e),
            }
        });
        match what {
            Ok(Some(info)) => {
                dangers += info.files.iter().filter(|f| f.danger.is_some()).count();
                names.push(info.name);
            }
            Ok(None) => {}
            // Not the file's fault. The next look finds it again.
            Err(e) if e == NOT_YET || e == NOT_RUNNING => break,
            Err(e) if e == NO_ANSWER && !watch.failed(&n, SILENT) => break,
            Err(e) if e == CANT_READ && !watch.failed(&n, HELD) => continue,
            Err(e) => {
                let e = if e == NO_ANSWER { "The download part gave no answer about it several times, so it's left out.".into() } else { e };
                let file = clean(path.file_name().unwrap_or_default().to_string_lossy().into_owned(), 200);
                say(app, "bad", format!("{file}, in your watched folder: {}", plain(&e)));
            }
        }
        finished.push(n);
    }
    if !watch.done(&finished) {
        note(Problem::SettingsSave, Detail::None);
    }
    let harm = match dangers {
        0 => "",
        1 => " One file in there can harm your PC if you open it.",
        _ => " Some files in there can harm your PC if you open them.",
    };
    match &names[..] {
        [] => {}
        [one] => say(app, if dangers > 0 { "bad" } else { "info" }, format!("From your watched folder: {one}. It waits until you've chosen its files.{harm}")),
        all => say(app, if dangers > 0 { "bad" } else { "info" }, format!("{} torrents came from your watched folder. They wait until you've chosen their files.{harm}", all.len())),
    }
}

pub const CANT_READ: &str = "It can't be read.";

fn say(app: &App, kind: &'static str, text: String) {
    lock(&app.view).notice(kind, text);
}

/// What the settings show.
pub fn state(c: &Config) -> Value {
    json!({ "on": c.watch, "folder": c.watch_dir.to_string_lossy() })
}

/// Switches it on or off. `other`: asks for another folder. Nothing changes if none is chosen.
#[tauri::command(async)]
pub fn watch_set(handle: AppHandle, window: tauri::WebviewWindow, app: State<App>, on: bool, other: bool) -> Res<Value> {
    let c = app.config().ok_or("No settings yet.")?;
    if !on {
        return switch(&app, None);
    }
    if !other && !c.watch_dir.as_os_str().is_empty() {
        return switch(&app, Some(&c.watch_dir));
    }
    let Some(p) = handle.dialog().file().set_parent(&window).set_title(tr("Which folder should Honryuu watch?")).blocking_pick_folder() else { return Ok(state(&c)) };
    switch(&app, Some(&p.into_path().map_err(|e| e.to_string())?))
}

/// Only in test builds: the same without Windows' window.
#[cfg(feature = "testing")]
#[tauri::command(async)]
pub fn watch_there(app: State<App>, folder: PathBuf) -> Res<Value> {
    switch(&app, Some(&folder))
}

fn switch(app: &App, folder: Option<&Path>) -> Res<Value> {
    let _change = lock(&crate::PREFERENCES);
    // Nobody looks meanwhile.
    let mut w = lock(&app.watching);
    let mut c = app.config().ok_or("No settings yet.")?;
    let folder: Option<PathBuf> = folder.map(|f| watch::allowed(&app.home, &c.download_dir, f)).transpose()?;
    let now = match &folder {
        Some(f) => Some(Watch::begin(&app.home, f).map_err(|e| {
            note(Problem::WatchedFolder, &e);
            "That folder can't be read. Choose another one."
        })?),
        None => None,
    };
    c.watch = now.is_some();
    if let Some(f) = folder {
        c.watch_dir = f;
    }
    let shown = state(&c);
    let off = !c.watch;
    app.keep(c)?;
    if off {
        Watch::end(&app.home);
    }
    *w = Watching { now, missed: 0 };
    Ok(shown)
}

/// Downloads and torrents can't go where torrents are picked up.
pub fn not_watched(c: Option<&Config>, folder: &Path) -> Res<()> {
    if c.is_some_and(|c| c.watch && watch::within(&c.watch_dir, folder) && watch::within(folder, &c.watch_dir)) {
        return Err("Honryuu watches that folder for new torrents. Choose another one, or switch that off first.".into());
    }
    Ok(())
}

/// The folder for downloads may also not be one that the watched folder is in: the box gets everything in it.
pub fn not_around_watched(c: Option<&Config>, folder: &Path) -> Res<()> {
    not_watched(c, folder)?;
    if c.is_some_and(|c| c.watch && watch::within(folder, &c.watch_dir)) {
        return Err("The folder that Honryuu watches for new torrents is in there. Choose another one, or switch that off first.".into());
    }
    Ok(())
}

pub type Shared = Mutex<Watching>;
