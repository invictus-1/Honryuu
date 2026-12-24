//! Making a torrent to share your own files. The window only picks and asks: what may be
//! shared is checked in `honryuu::making`, again in the supervisor, and the files are read
//! only by the boxed part, which may read nothing outside the download folder.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use honryuu::making;
use honryuu::store::{self, Prefs};
use honryuu::view::Command;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;

use crate::{plain, words::tr, App, Res};

const OUTSIDE: &str = "Only what's inside your download folder can be shared: the download part may read nothing else. Move it there first.";

/// Inside the download folder, as it really is, and what's in it.
fn checked(app: &App, path: &Path) -> Res<(PathBuf, making::Size)> {
    let cfg = app.config().ok_or("Choose a VPN and a download folder first.")?;
    let real = making::within(&cfg.download_dir, path).ok_or(OUTSIDE)?;
    let size = making::look(&real)?;
    Ok((real, size))
}

/// A file (`folder` false) or folder to share, picked in the download folder.
#[tauri::command(async)]
pub fn make_pick(handle: AppHandle, window: tauri::WebviewWindow, app: State<App>, folder: bool) -> Res<Option<Value>> {
    let mut d = handle.dialog().file().set_parent(&window);
    if let Some(cfg) = app.config() {
        d = d.set_directory(&cfg.download_dir);
    }
    let picked = if folder { d.set_title(tr("Which folder should be shared?")).blocking_pick_folder() } else { d.set_title(tr("Which file should be shared?")).blocking_pick_file() };
    let Some(p) = picked else { return Ok(None) };
    let p = p.into_path().map_err(|e| e.to_string())?;
    let (real, size) = checked(&app, &p)?;
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Some(json!({ "path": real.to_string_lossy(), "name": name, "files": size.files, "bytes": size.bytes })))
}

/// Makes it, saves the .torrent where the user says, and if `share`, adds it to the list:
/// its files are there already, so it only checks them and shares.
#[tauri::command(async)]
pub fn make_torrent(handle: AppHandle, window: tauri::WebviewWindow, app: State<App>, path: String, trackers: String, web_seeds: String, private: bool, share: bool) -> Res<Value> {
    let (real, _) = checked(&app, Path::new(&path))?;
    let trackers = making::addresses(&trackers, false)?.join("\n");
    let web_seeds = making::addresses(&web_seeds, true)?.join("\n");
    if private && trackers.is_empty() {
        return Err("A private torrent is only found through its trackers: add at least one.".into());
    }
    let progress = Arc::new(AtomicU64::new(0));
    let (tx, rx) = mpsc::channel();
    app.send(Command::Make { path: real.clone(), trackers, web_seeds, private, progress: progress.clone(), reply: tx })?;
    let bytes = loop {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(r) => break r?,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let p = progress.load(Ordering::Relaxed);
                let _ = handle.emit("make-progress", json!({ "done": p >> 32, "all": p & 0xffff_ffff }));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err("The download part stopped meanwhile. Try again.".into()),
        }
    };
    let save = handle
        .dialog()
        .file()
        .set_parent(&window)
        .set_title(tr("Where should the torrent file go?"))
        .set_file_name(making::file_name(&real))
        .add_filter(tr("Torrents"), &["torrent"])
        .blocking_save_file()
        .and_then(|p| p.into_path().ok());
    let saved = match &save {
        Some(p) if store::write_whole(p, &bytes) => Some(p.to_string_lossy().into_owned()),
        Some(_) => return Err("The torrent file couldn't be saved there. Choose another place.".into()),
        None => None,
    };
    let mut shared = false;
    if share {
        let folder = real.parent().map(Path::to_path_buf).ok_or(OUTSIDE)?;
        let prefs = Prefs { added: honryuu::unix_now(), folder, look: true, ..Prefs::default() };
        app.ask(|reply| Command::Bring { torrent: bytes, magnet: String::new(), resume: Vec::new(), names: Vec::new(), prefs, reply }).map_err(|e| plain(&e))?;
        shared = true;
    }
    Ok(json!({ "saved": saved, "shared": shared }))
}

#[tauri::command(async)]
pub fn make_stop(app: State<App>) -> Res<()> {
    app.send(Command::StopMaking)
}
