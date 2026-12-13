//! Moving in from qBittorrent: what the page may ask for. Its files are only
//! read (see src/moving.rs), and nothing happens before somebody chose.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use honryuu::moving::{self, Found, Old, Tops};
use honryuu::problem_list::Problem;
use honryuu::problems::{note, Detail};
use honryuu::supervisor::{grant_more, NOT_YET};
use honryuu::view::{Command, Info};
use serde_json::{json, Value};
use tauri::State;

use crate::{lock, plain, App, Res};

#[derive(Default)]
pub struct Moving {
    /// What was found, kept until the page is done with it.
    found: Mutex<HashMap<usize, Old>>,
    /// What its torrents have put into their folders.
    tops: Mutex<Tops>,
    /// What qBittorrent counted in all.
    totals: Mutex<Option<(u64, u64)>>,
    /// Only one at a time.
    busy: Mutex<()>,
    at: AtomicUsize,
    all: AtomicUsize,
}

const OPEN: &str = "qBittorrent is still running. Close it first, also down by the clock.";

/// Where qBittorrent keeps its list, and its program. Test builds never look
/// at the real one.
fn place() -> (Option<PathBuf>, String) {
    if cfg!(feature = "testing") {
        return (std::env::var_os("HONRYUU_QBT").map(Into::into), std::env::var("HONRYUU_QBT_EXE").unwrap_or("no-such-program.exe".into()));
    }
    (std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("qBittorrent")), "qbittorrent.exe".into())
}

/// Where it keeps what it counted in all.
fn counted() -> Option<(u64, u64)> {
    let folder = if cfg!(feature = "testing") { place().0 } else { std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("qBittorrent")) };
    moving::totals(&folder?.join("qBittorrent-data.ini"))
}

/// Asks the download part. If the last one broke it, it's back in a moment.
fn ask<T>(app: &App, make: impl Fn(std::sync::mpsc::Sender<Res<T>>) -> Command) -> Res<T> {
    let since = Instant::now();
    loop {
        match app.ask(&make) {
            Err(e) if e == NOT_YET && since.elapsed() < Duration::from_secs(30) => std::thread::sleep(Duration::from_millis(500)),
            r => return r,
        }
    }
}

/// How many of its files are there.
fn there(old: &Old, info: &Info) -> usize {
    let wanted = |i: usize| old.prefs.prio.get(i) != Some(&0);
    info.files
        .iter()
        .filter(|f| wanted(f.index))
        .filter(|f| {
            let name = old.names.get(f.index).filter(|n| !n.is_empty()).unwrap_or(&f.path);
            moving::name_ok(name) && old.prefs.folder.join(name).is_file()
        })
        .take(1)
        .count()
}

/// The same question again and again for a folder with many torrents.
type Known = HashMap<PathBuf, Res<()>>;

/// What the box would get for it. A whole folder is only looked at once.
fn places(old: &Old, known: &mut Known, tops: &Tops) -> Res<Vec<PathBuf>> {
    let folder = &old.prefs.folder;
    match known.get(folder) {
        Some(Ok(())) => Ok(vec![folder.clone()]),
        Some(Err(e)) => Err(e.clone()),
        None => {
            let r = moving::places(old, tops);
            if r.as_ref().is_ok_and(|p| p == std::slice::from_ref(folder)) {
                known.insert(folder.clone(), Ok(()));
            }
            r
        }
    }
}

/// Everything that could come over. Changes nothing.
#[tauri::command(async)]
pub fn move_look(app: State<App>) -> Res<Value> {
    let m = &app.moving;
    let _one = m.busy.try_lock().map_err(|_| "It's still busy with that.")?;
    lock(&m.found).clear();
    m.all.store(0, Ordering::Relaxed);
    let (folder, exe) = place();
    if moving::running(&exe) {
        return Ok(json!({ "state": "open", "say": OPEN }));
    }
    let step = |n: usize, all: usize| {
        m.at.store(n, Ordering::Relaxed);
        m.all.store(all, Ordering::Relaxed);
    };
    // Reading is the quick half, looking inside the slow one.
    let list = match folder.map_or(Found::Nothing, |f| moving::look(&f, |n, all| step(n, all * 2))) {
        Found::Nothing => return Ok(json!({ "state": "nothing" })),
        Found::Database => return Ok(json!({ "state": "database" })),
        Found::List(l) => l,
    };
    let all = list.len();
    let mut known = Known::new();
    let mut found = HashMap::new();
    let tops = moving::tops(list.iter().flatten());
    let rows: Vec<Value> = list
        .into_iter()
        .enumerate()
        .map(|(n, r)| {
            step(all + n, all * 2);
            let mut old = match r {
                Ok(o) => o,
                Err((file, why)) => return json!({ "n": n, "name": file, "no": why }),
            };
            let mut row = json!({
                "n": n, "name": if old.prefs.name.is_empty() { &old.called } else { &old.prefs.name }, "folder": old.prefs.folder.to_string_lossy(), "labels": old.prefs.labels,
                "paused": old.prefs.paused, "ppm": old.ppm,
            });
            let mut box_gets = None;
            let mut no = None;
            if old.torrent.is_empty() {
                if row["name"] == "" {
                    row["name"] = json!("A magnet link without a name");
                }
                row["magnet"] = json!(true);
                box_gets = Some(places(&old, &mut known, &tops));
            } else {
                match ask(&app, |reply| Command::Inspect { torrent: old.torrent.clone(), reply }) {
                    Ok(info) => {
                        if old.prefs.name.is_empty() {
                            row["name"] = json!(info.name);
                        }
                        row["size"] = json!(info.size);
                        row["private"] = json!(info.private);
                        row["there"] = json!(lock(&app.view).rows.contains_key(&info.id));
                        old.listed = Some(info.files.iter().map(|f| (f.index, f.path.clone())).collect());
                        let gets = places(&old, &mut known, &tops);
                        if gets.is_ok() {
                            moving::keep_names(&mut old);
                        }
                        let box_gets = box_gets.insert(gets);
                        // Only asked where it's clear that the folder is on this PC.
                        row["missing"] = json!(box_gets.is_ok() && old.ppm > 0 && there(&old, &info) == 0);
                    }
                    Err(e) => no = Some(if e == crate::NO_ANSWER { "Something in it isn't right.".into() } else { plain(&e) }),
                }
            }
            if row["missing"] == true || old.torrent.is_empty() {
                old.prefs.finished = 0;
                old.ppm = 0;
            }
            match (no, box_gets) {
                (None, Some(Ok(p))) => {
                    row["narrow"] = json!(p != [old.prefs.folder.clone()]);
                    found.insert(n, old);
                }
                (no, gets) => row["no"] = json!(no.or_else(|| gets?.err()).unwrap_or("Something in it isn't right.".into())),
            }
            row
        })
        .collect();
    *lock(&m.found) = found;
    *lock(&m.tops) = tops;
    let totals = counted();
    *lock(&m.totals) = totals;
    Ok(json!({ "state": "list", "list": rows, "totals": totals }))
}

/// How far it is, for the page while one of the two others works.
#[tauri::command]
pub fn move_step(app: State<App>) -> (usize, usize) {
    (app.moving.at.load(Ordering::Relaxed), app.moving.all.load(Ordering::Relaxed))
}

/// Brings the chosen ones over, in their order. Says for each what went wrong.
#[tauri::command(async)]
pub fn move_bring(app: State<App>, picked: Vec<usize>, stopped: bool, totals: bool) -> Res<Value> {
    let m = &app.moving;
    let _one = m.busy.try_lock().map_err(|_| "It's still busy with that.")?;
    if moving::running(&place().1) {
        return Err(OPEN.into());
    }
    let mut picked = picked;
    picked.sort_unstable();
    picked.dedup();
    let mut known = Known::new();
    let tops = lock(&m.tops).clone();
    let mut failed = false;
    let all = picked.len();
    let mut results = Vec::new();
    for (at, n) in picked.into_iter().enumerate() {
        m.at.store(at, Ordering::Relaxed);
        m.all.store(all, Ordering::Relaxed);
        let Some(old) = lock(&m.found).remove(&n) else { continue };
        let seen = known.contains_key(&old.prefs.folder);
        let r = if !old.same() {
            Err("qBittorrent has changed it meanwhile. Look again.".to_string())
        } else {
            places(&old, &mut known, &tops)
                .and_then(|p| {
                    if seen {
                        return Ok(());
                    }
                    grant_more(&app.home, &p).map_err(|_| {
                        let e = "Windows didn't allow Honryuu to use its folder.".to_string();
                        if let Some(k) = known.get_mut(&old.prefs.folder) {
                            *k = Err(e.clone());
                        }
                        e
                    })
                })
                .and_then(|_| {
                    let mut prefs = old.prefs.clone();
                    if stopped {
                        (prefs.paused, prefs.forced) = (true, false);
                    }
                    if old.ppm == 1_000_000 && prefs.finished == 0 {
                        prefs.finished = prefs.added.max(1);
                    }
                    ask(&app, |reply| Command::Bring { torrent: old.torrent.clone(), magnet: old.magnet.clone(), resume: old.resume.clone(), names: old.names.clone(), prefs: prefs.clone(), reply })
                        .map_err(|e| plain(&e))
                })
        };
        failed |= r.is_err();
        results.push(json!([n, r.err()]));
    }
    m.at.store(all, Ordering::Relaxed);
    if let (true, Some((down, up))) = (totals, lock(&m.totals).take()) {
        let mut b = lock(&app.book);
        b.counted_before(down, up);
        if !b.save() {
            crate::book_not_saved();
        }
    }
    // Once for all of them: the log never tells how many.
    if failed {
        note(Problem::MoveIn, Detail::None);
    }
    Ok(json!(results))
}

/// The page is done: nothing of it stays in memory.
#[tauri::command(async)]
pub fn move_end(app: State<App>) {
    lock(&app.moving.found).clear();
    lock(&app.moving.tops).clear();
    *lock(&app.moving.totals) = None;
}
