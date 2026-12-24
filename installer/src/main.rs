//! Honryuu Setup: installs and removes Honryuu, only for this Windows account and without an
//! administrator. The same program is the uninstaller: then it carries no files.
//!
//! `--silent` (or `/S`) installs, updates or, with `--uninstall`, removes without a window. Then the
//! list, statistics and settings always stay.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alt;
mod firewall;
mod payload;
mod place;
mod steps;
#[cfg(test)]
mod tests;
mod webview2;
#[path = "../../app/src/words.rs"]
mod words;

/// Only the setup's part of them (build.rs).
const LANGUAGES: [&str; 6] = [
    include_str!(concat!(env!("OUT_DIR"), "/de.json")), include_str!(concat!(env!("OUT_DIR"), "/es.json")), include_str!(concat!(env!("OUT_DIR"), "/ru.json")),
    include_str!(concat!(env!("OUT_DIR"), "/zh.json")), include_str!(concat!(env!("OUT_DIR"), "/ja.json")), include_str!(concat!(env!("OUT_DIR"), "/ko.json")),
];
const PART: &str = "setup";

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{window::Color, AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

use place::{Place, UNINSTALLER};
use steps::Stop;
use words::tr;

struct Setup {
    place: Place,
    removing: bool,
    /// While this is on, the window doesn't close.
    busy: AtomicBool,
    /// Honryuu is gone, and this program goes last.
    removed: AtomicBool,
    /// We closed it for an update, so it comes back, whatever becomes of the update.
    reopen: AtomicBool,
}

fn is_admin() -> bool {
    #[link(name = "shell32")]
    extern "system" {
        fn IsUserAnAdmin() -> i32;
    }
    unsafe { IsUserAnAdmin() != 0 }
}

/// Started with "Run as administrator", while the user's other programs have fewer rights. Then any of
/// them could put something in our way and have it run with ours. Nothing here needs an administrator.
/// Where everything has those rights anyway, this is false.
fn raised() -> bool {
    use windows::Win32::{Foundation::{CloseHandle, HANDLE}, Security::*, System::Threading::{GetCurrentProcess, OpenProcessToken}};
    unsafe {
        let (mut token, mut kind, mut n) = (HANDLE::default(), TOKEN_ELEVATION_TYPE::default(), 0);
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let r = GetTokenInformation(token, TokenElevationType, Some((&raw mut kind).cast()), size_of_val(&kind) as u32, &mut n);
        let _ = CloseHandle(token);
        r.is_ok() && kind == TokenElevationTypeFull
    }
}

/// A plain message of Windows, for when there's no window of ours. True if they said yes.
fn tell(text: &str, ask: bool) -> bool {
    use windows::{core::HSTRING, Win32::UI::WindowsAndMessaging::*};
    unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(tr("Honryuu Setup")), if ask { MB_YESNO | MB_ICONQUESTION } else { MB_OK | MB_ICONWARNING }) == IDYES }
}

fn me() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

const LINKED: &str = "A folder or shortcut is linked or can't be checked. Check Honryuu's folders and shortcuts before trying again.";

/// In English: the page puts it into the language.
fn say(e: Stop) -> String {
    match e {
        Stop::Open => "Honryuu is still open. Close it completely with the icon next to the clock, then try again.".into(),
        Stop::Moving => "Honryuu was interrupted while it moved a torrent. Open it once so it can finish, then try again. Or remove it without deleting the list.".into(),
        Stop::Link => LINKED.into(),
        Stop::Newer => "A newer Honryuu is already installed. Remove it first if you really want this older one.".into(),
        Stop::Other(s) => s,
    }
}

#[tauri::command(async)]
fn info(s: tauri::State<Setup>) -> Value {
    json!({
        "removing": s.removing, "version": steps::VERSION, "installed": steps::installed(&s.place),
        "newer": steps::newer(&s.place), "fresh": steps::fresh(&s.place), "desktop": s.place.desktop.as_ref().is_some_and(|d| d.is_file()),
        "open": steps::running(&s.place),
    })
}

/// Lets the work run beside the window, and never twice.
async fn work<T: Send + 'static>(app: AppHandle, f: impl FnOnce(&AppHandle, &Setup) -> Result<T, Stop> + Send + 'static) -> Result<T, String> {
    if app.state::<Setup>().busy.swap(true, Ordering::SeqCst) {
        return Err("It's already running.".into());
    }
    let a = app.clone();
    let r = tauri::async_runtime::spawn_blocking(move || f(&a, &a.state::<Setup>())).await;
    app.state::<Setup>().busy.store(false, Ordering::SeqCst);
    r.map_err(|_| "It stopped unexpectedly. Try again.".to_string())?.map_err(say)
}

fn progress(app: &AppHandle) -> impl Fn(f32) + '_ {
    move |x| drop(app.emit("progress", x))
}

#[tauri::command]
async fn install(app: AppHandle, desktop: bool, water: String) -> Result<bool, String> {
    work(app, move |a, s| {
        s.reopen.fetch_or(steps::running(&s.place), Ordering::SeqCst);
        let linked = steps::install(&s.place, &me(), Some(desktop), is_admin(), &progress(a))?;
        steps::first_water(&s.place, &water);
        Ok(linked)
    })
    .await
}

/// How many places couldn't be reached, and whether the extra lock is still there.
#[tauri::command]
async fn uninstall(app: AppHandle, everything: bool) -> Result<Value, String> {
    work(app, move |a, s| {
        let left = steps::uninstall(&s.place, everything, is_admin(), &progress(a))?;
        s.removed.store(true, Ordering::SeqCst);
        Ok(json!({ "missed": left.places, "files": left.files, "lock": s.place.real && firewall::some() }))
    })
    .await
}

/// Asked on its own, after the window is there: Windows can need seconds to go through its rules.
#[tauri::command]
async fn locked(s: tauri::State<'_, Setup>) -> Result<bool, ()> {
    let real = s.place.real;
    tauri::async_runtime::spawn_blocking(move || real && firewall::is_on()).await.map_err(drop)
}

/// The user pressed the button for it, and Windows asks them once more.
#[tauri::command]
async fn lock(app: AppHandle, on: bool) -> Result<bool, String> {
    work(app, move |_, s| Ok(s.place.real && firewall::ask(if on { firewall::ADD } else { firewall::REMOVE }))).await
}

#[tauri::command(async)]
fn launch(s: tauri::State<Setup>) -> Result<(), String> {
    steps::launch(&s.place, false).map_err(say)?;
    s.reopen.store(false, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
fn show(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = (w.show(), w.set_focus());
    }
}

#[tauri::command]
fn quit(app: AppHandle) {
    if !app.state::<Setup>().busy.load(Ordering::SeqCst) {
        // With its window, the browser lets go of its folder too.
        match app.get_webview_window("main").map(|w| w.destroy()) {
            Some(Ok(())) => {}
            _ => app.exit(0),
        }
    }
}

fn main() {
    // Nothing that lies beside a downloaded setup is ever loaded. And no folder is kept in use.
    unsafe {
        let _ = windows::Win32::System::LibraryLoader::SetDefaultDllDirectories(windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    let uninstaller = me().file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(UNINSTALLER));
    // Kept until the end: this file is read again for installing, and started again as administrator. In
    // some folders others could swap it meanwhile. The uninstaller has to move itself away.
    let own = if uninstaller { None } else { Some(payload::patient(|| steps::hold(&me()))) };
    let _ = std::env::set_current_dir(std::env::temp_dir());
    words::speak(""); // Windows' own
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    // Started by ourselves, as administrator, for this one thing.
    if let [only] = args.as_slice() {
        let r = match only.as_str() {
            firewall::ADD => Some(firewall::add()),
            firewall::REMOVE => Some(firewall::remove()),
            _ => None,
        };
        if let Some(r) = r {
            std::process::exit(r.is_err() as i32);
        }
    }
    let Some(place) = Place::get() else {
        std::process::exit(2);
    };
    let removing = has("--uninstall") || uninstaller;
    let silent = has("--silent") || has("/S");
    if matches!(own, Some(Err(_))) {
        if !silent {
            tell(tr("Another program is using this setup file. Close it, or copy the file to another folder, then try again."), false);
        }
        std::process::exit(1);
    }
    if raised() {
        if !silent {
            tell(tr("Start this normally, not as administrator. Honryuu is only for your own Windows account and needs no special rights."), false);
        }
        std::process::exit(6);
    }
    if let Err(reason) = steps::no_detour(&place, is_admin()) {
        if !silent {
            tell(tr(match reason {
                Stop::Link => LINKED,
                _ => "Something went wrong. Restart the PC and try again.",
            }), false);
        }
        std::process::exit(1);
    }
    // Two setups at once would write the same files.
    let Some(_alone) = steps::Held::get(&format!("{}-setup", honryuu::lock_name(&place.program.with_extension("setup")))) else {
        if !silent {
            tell(tr("The setup is already open."), false);
        }
        std::process::exit(7);
    };
    steps::sweep(&place);
    if silent {
        std::process::exit(quietly(&place, removing));
    }
    if removing && tauri::webview_version().is_err() {
        // No reason to fetch something for the window just to remove Honryuu.
        if tell(tr("Remove Honryuu?\n\nYour downloads, list, statistics and settings stay."), true) && quietly(&place, true) != 0 {
            tell(tr("Honryuu couldn't be removed. Close it completely, then try again."), false);
        }
        std::process::exit(0);
    }
    if !webview2::ensure(tr("Honryuu Setup"), false) {
        std::process::exit(1);
    }
    // Without this, a window that can't be made would just be nothing at all.
    std::panic::set_hook(Box::new(|_| {
        tell(tr("Something went wrong, and the setup has to close. Restart the PC and try again."), false);
    }));
    let cache = std::env::temp_dir().join(format!("honryuu-setup-{}", std::process::id()));
    let folder = cache.clone();
    tauri::Builder::default()
        .manage(Setup { place, removing, busy: AtomicBool::new(false), removed: AtomicBool::new(false), reopen: AtomicBool::new(false) })
        .invoke_handler(tauri::generate_handler![info, install, uninstall, locked, lock, launch, show, quit])
        .setup(move |app| {
            // The page is inside the program. It gets no way to the internet.
            #[allow(unused_mut)]
            let mut browser = String::from("--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-background-networking --disable-component-update --disable-domain-reliability --disable-sync --no-pings --proxy-server=http://127.0.0.1:9 --proxy-bypass-list=<-loopback>");
            #[cfg(feature = "testing")]
            browser.push_str(" --remote-debugging-port=9378");
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title(if removing { tr("Remove Honryuu") } else { tr("Honryuu Setup") })
                .inner_size(860.0, 560.0)
                .resizable(false)
                .maximizable(false)
                .center()
                .decorations(false)
                .shadow(true)
                .visible(false)
                .background_color(Color(7, 22, 29, 255))
                .additional_browser_args(&browser)
                .data_directory(folder)
                .on_web_resource_request(|ask, answer| {
                    if ask.uri().path() == "/words-now.js" {
                        *answer.body_mut() = words::page("", "setup", "setup").into();
                    }
                })
                .build()?;
            alt::opens_no_menu(&window);
            // On a small screen with large writing the window wouldn't fit.
            if let Ok(Some(m)) = window.primary_monitor() {
                let (free, f) = (m.work_area().size, m.scale_factor());
                let k = (free.width as f64 / f / 880.0).min(free.height as f64 / f / 570.0);
                if k < 1.0 {
                    let _ = (window.set_size(tauri::LogicalSize::new(860.0 * k, 560.0 * k)), window.set_zoom(k), window.center());
                }
            }
            let w = window.clone();
            window.on_window_event(move |e| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                    if w.state::<Setup>().busy.load(Ordering::SeqCst) {
                        api.prevent_close();
                    }
                }
            });
            // The page shows the window once it's drawn. If it can't, it's shown anyway.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                show(handle);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("the window can't be made")
        .run(move |app, event| {
            if let tauri::RunEvent::Exit = event {
                let s = app.state::<Setup>();
                if s.removed.load(Ordering::SeqCst) {
                    steps::step_aside(&s.place);
                } else if s.reopen.load(Ordering::SeqCst) && s.place.exe().is_file() {
                    let _ = steps::launch(&s.place, true);
                }
                let _ = payload::patient(|| std::fs::remove_dir_all(&cache));
            }
        });
}

/// For the suite's hub and for Windows. Nothing is asked, so the firewall stays as it is: without the
/// box its rules stop nothing. 0 is fine, the other numbers say why not.
fn quietly(p: &Place, removing: bool) -> i32 {
    let admin = is_admin();
    let code = |e: Stop| match e {
        Stop::Other(_) | Stop::Link => 1,
        Stop::Open => 3,
        Stop::Moving => 4,
        Stop::Newer => 5,
    };
    if removing {
        return match steps::uninstall(p, false, admin, &|_| ()) {
            Ok(_) => {
                steps::step_aside(p);
                0
            }
            Err(e) => code(e),
        };
    }
    if !webview2::ensure("Honryuu Setup", true) {
        return 8;
    }
    let reopen = steps::running(p);
    let r = steps::install(p, &me(), None, admin, &|_| ());
    // Whatever became of the update. It was started with "Update now" in the window, so the window comes back.
    if reopen && p.exe().is_file() {
        let _ = steps::launch(p, false);
    }
    r.map_or_else(code, |_| 0)
}
