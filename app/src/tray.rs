//! The small icon next to the clock, and Honryuu without its window.
//!
//! Out of sight the window is only hidden: the downloads don't notice. The icon is grey while
//! nothing can flow. Pointing at it tells the speed, never a name.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use honryuu::problem_list::Problem;
use honryuu::problems::{note, Detail};
use honryuu::view::View;
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

use super::{lock, words, words::tr, App};

const ID: &str = "clock";
/// The window was sent to the tray.
static AWAY: AtomicBool = AtomicBool::new(false);
/// The page was asked what closing means, and hasn't said yet that it heard.
static UNHEARD: AtomicBool = AtomicBool::new(false);

pub fn is_away() -> bool {
    AWAY.load(Ordering::SeqCst)
}

/// Nothing is drawn while nobody can see it.
fn draws(app: &AppHandle, on: bool) {
    if let Some(w) = app.get_webview_window("main") {
        let page: &tauri::Webview = w.as_ref();
        let _ = if on { page.show() } else { page.hide() };
    }
}

pub fn go_away(app: &AppHandle) {
    crate::save_frame(&app.state::<App>());
    AWAY.store(true, Ordering::SeqCst);
    crate::gate::lock(app);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    draws(app, false);
}

pub fn come_back(app: &AppHandle) {
    if app.try_state::<App>().is_none_or(|a| a.closing.load(Ordering::SeqCst)) {
        return;
    }
    AWAY.store(false, Ordering::SeqCst);
    draws(app, true);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        unhide(&w);
        let _ = (w.unminimize(), w.set_focus());
    }
}

#[link(name = "user32")]
extern "system" {
    fn IsWindowVisible(hwnd: *mut std::ffi::c_void) -> i32;
    fn ShowWindow(hwnd: *mut std::ffi::c_void, how: i32) -> i32;
}

/// Another program can hide the window behind Tauri's back. Tauri still counts it as shown then, and
/// its show() does nothing.
pub fn unhide(w: &tauri::WebviewWindow) {
    if let Ok(h) = w.hwnd() {
        show_hidden(h.0.cast());
    }
}

fn show_hidden(hwnd: *mut std::ffi::c_void) {
    const SW_SHOW: i32 = 5;
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            ShowWindow(hwnd, SW_SHOW);
        }
    }
}

/// Saves and ends. Gone from sight at once; saving takes a moment longer.
pub fn quit(app: &AppHandle) {
    crate::closing_sign(&app.state::<App>().home);
    if app.state::<App>().closing.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::save_frame(&app.state::<App>());
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    let app = app.clone();
    std::thread::spawn(move || {
        app.remove_tray_by_id(ID);
        app.state::<App>().stop(Duration::from_secs(25), false);
        app.exit(0);
    });
}

/// The X, Alt+F4, or "Close window" in the taskbar.
pub fn close(app: &AppHandle) {
    // Before the first settings there's nothing to keep running.
    match app.state::<App>().config().map(|c| c.on_close) {
        Some(1) => go_away(app),
        None | Some(2) => quit(app),
        // Keep the close preference untouched until the window is unlocked.
        Some(_) if crate::gate::shut() => go_away(app),
        Some(_) => {
            come_back(app);
            UNHEARD.store(true, Ordering::SeqCst);
            let _ = app.emit("closing", ());
            let app = app.clone();
            std::thread::spawn(move || {
                // A page that stopped working must not keep the window open for ever.
                std::thread::sleep(Duration::from_secs(5));
                if UNHEARD.swap(false, Ordering::SeqCst) {
                    quit(&app);
                }
            });
        }
    }
}

pub fn heard() {
    UNHEARD.store(false, Ordering::SeqCst);
}

// ---------- the icon ----------

fn picture(grey: bool) -> Image<'static> {
    #[link(name = "user32")]
    extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
    }
    const SM_CXSMICON: i32 = 49;
    let i = match unsafe { GetSystemMetrics(SM_CXSMICON) } {
        ..=16 => tauri::include_image!("icons/tray-16.png"),
        17..=24 => tauri::include_image!("icons/tray-24.png"),
        _ => tauri::include_image!("icons/tray-32.png"),
    };
    if !grey {
        return i;
    }
    let mut p = i.rgba().to_vec();
    for c in p.chunks_exact_mut(4) {
        let l = ((c[0] as u32 * 30 + c[1] as u32 * 59 + c[2] as u32 * 11) / 100) as u8;
        c[..3].fill(l);
    }
    Image::new_owned(p, i.width(), i.height())
}

fn speed(b: i64) -> String {
    let b = b.max(0) as f64;
    let (n, unit) = match b {
        ..1e6 => (format!("{:.0}", b / 1e3), tr("kB")),
        ..1e7 => (format!("{:.1}", b / 1e6), tr("MB")),
        _ => (format!("{:.0}", b / 1e6), tr("MB")),
    };
    // German, Spanish and Russian write 3,2.
    let n = if (1..=3).contains(&words::now()) { n.replace('.', ",") } else { n };
    words::fill("{amount}/s||a speed", "amount", &format!("{n} {unit}"))
}

/// What it says, and whether it's grey.
fn says(v: &View) -> (String, bool) {
    let what = match v.light.state {
        // Locked, it says no more than the light: not even how fast it goes.
        "up" | "silent" if crate::gate::shut() => tr("Working"),
        "up" | "silent" => {
            let (down, up) = v.rows.values().fold((0, 0), |(d, u), r| (d + r.down, u + r.up));
            return (format!("Honryuu\n↓ {}   ↑ {}", speed(down), speed(up)), false);
        }
        "connecting" => tr("Connecting…"),
        "no-vpn" => tr("No VPN, everything stands still"),
        "vpn-replaced" => tr("Your VPN was replaced. Choose it again in Settings"),
        "failed" => tr("Can't get through, trying again"),
        "broken" => tr("Can't start. Open it to see why"),
        _ => tr("Starting…"),
    };
    (format!("Honryuu\n{what}"), true)
}

/// The same as the turtle in the window.
fn turtle(app: &AppHandle) {
    let Ok(_change) = crate::PREFERENCES.try_lock() else { return };
    if crate::gate::shut() {
        return;
    }
    let state = app.state::<App>();
    let Some(mut c) = state.config() else { return };
    if lock(&state.view).light.slow && !c.slow_on {
        return; // the clock switched it on
    }
    c.slow_on = !c.slow_on;
    let _ = state.keep(c);
}

fn put_up(app: &AppHandle, menu: &Menu<Wry>, (tip, grey): &(String, bool)) -> tauri::Result<()> {
    TrayIconBuilder::with_id(ID)
        .icon(picture(*grey))
        .tooltip(tip)
        .menu(menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                come_back(t.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// Puts the icon there and keeps it right. Without one, starting Honryuu again brings the window back.
pub fn start(app: &AppHandle) -> tauri::Result<()> {
    let slow = CheckMenuItem::with_id(app, "slow", tr("Slower speed"), !crate::gate::shut(), false, None::<&str>)?;
    let vpn = MenuItem::with_id(app, "vpn", tr("Choose your VPN again…"), false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", tr("Open Honryuu"), true, None::<&str>)?;
    let close = MenuItem::with_id(app, "quit", tr("Close Honryuu completely"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &vpn, &slow, &PredefinedMenuItem::separator(app)?, &close])?;
    app.on_menu_event(|app, e| match e.id().as_ref() {
        "open" => come_back(app),
        "vpn" => {
            come_back(app);
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.emit("choose-vpn", ());
            }
        }
        "slow" => turtle(app),
        "quit" => quit(app),
        _ => {}
    });
    let mut shown = says(&lock(&app.state::<App>().view));
    put_up(app, &menu, &shown)?;
    let app = app.clone();
    std::thread::spawn(move || {
        let mut told = false;
        let mut language = words::now();
        loop {
            std::thread::sleep(Duration::from_secs(2));
            // Another one was chosen in the settings.
            if language != words::now() {
                language = words::now();
                let _ = (open.set_text(tr("Open Honryuu")), vpn.set_text(tr("Choose your VPN again…")), slow.set_text(tr("Slower speed")), close.set_text(tr("Close Honryuu completely")));
            }
            let state = app.state::<App>();
            if state.closing.load(Ordering::SeqCst) {
                return;
            }
            let (now, is_slow, replaced) = {
                let v = lock(&state.view);
                (says(&v), v.light.slow, v.light.state == "vpn-replaced")
            };
            let enabled = !crate::gate::shut();
            if vpn.is_enabled().is_ok_and(|on| on != (enabled && replaced)) {
                let _ = vpn.set_enabled(enabled && replaced);
            }
            if slow.is_enabled().is_ok_and(|on| on != enabled) {
                let _ = slow.set_enabled(enabled);
            }
            let is_slow = enabled && is_slow;
            // A click ticks it by itself, also when nothing changed.
            if slow.is_checked().is_ok_and(|c| c != is_slow) {
                let _ = slow.set_checked(is_slow);
            }
            if now == shown {
                continue;
            }
            let fits = app.tray_by_id(ID).is_some_and(|t| t.set_tooltip(Some(&now.0)).is_ok() && (now.1 == shown.1 || t.set_icon(Some(picture(now.1))).is_ok()));
            // Windows doesn't know the icon: right after signing in, the taskbar may not have been there yet.
            if fits {
                shown = now;
            } else if !state.closing.load(Ordering::SeqCst) {
                // The same one signs in again, and the next round writes on it. Never a new one in its
                // place: Tauri keeps a removed one alive, and every new taskbar would show that too.
                if let Some(t) = app.tray_by_id(ID) {
                    let _ = (t.set_visible(false), t.set_visible(true));
                } else if put_up(&app, &menu, &now).is_err() && !told {
                    told = true;
                    note(Problem::ClockIcon, Detail::None);
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_hidden_by_others_comes_back() {
        use std::ffi::c_void;
        #[link(name = "user32")]
        extern "system" {
            fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: *mut c_void, menu: *mut c_void, instance: *mut c_void, param: *mut c_void) -> *mut c_void;
            fn DestroyWindow(hwnd: *mut c_void) -> i32;
        }
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let none = std::ptr::null_mut();
        // Off every screen, never in the taskbar, never in front: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP.
        let w = unsafe { CreateWindowExW(0x0800_0080, class.as_ptr(), std::ptr::null(), 0x8000_0000, -30000, -30000, 1, 1, none, none, none, none) };
        assert!(!w.is_null() && unsafe { super::IsWindowVisible(w) } == 0);
        super::show_hidden(w);
        assert!(unsafe { super::IsWindowVisible(w) } != 0);
        unsafe { DestroyWindow(w) };
    }

    #[test]
    fn speeds_in_few_words() {
        assert_eq!([-5, 0, 88_400, 3_240_000, 15_700_000].map(super::speed), ["0 kB/s", "0 kB/s", "88 kB/s", "3.2 MB/s", "16 MB/s"]);
    }
}
