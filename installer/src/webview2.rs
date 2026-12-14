//! WebView2 draws this setup and the app. Windows 11 has it, but some Windows 10 PCs do not, and
//! without it nothing would open. This gets it from Microsoft first. The same file is in every
//! 生活 Suite setup that is built with Tauri.

use std::ffi::c_void;
use std::path::Path;
use std::process::Command;

/// Microsoft's small WebView2 installer. It installs for this user and needs no administrator.
const BOOTSTRAPPER: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(owner: *mut c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
}

#[link(name = "urlmon")]
extern "system" {
    fn URLDownloadToFileW(caller: *mut c_void, url: *const u16, file: *const u16, reserved: u32, callback: *mut c_void) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn installed() -> bool {
    tauri::webview_version().is_ok_and(|v| !v.is_empty() && v != "0.0.0.0")
}

fn download(to: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    let file: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    let url = wide(BOOTSTRAPPER);
    let got = unsafe { URLDownloadToFileW(std::ptr::null_mut(), url.as_ptr(), file.as_ptr(), 0, std::ptr::null_mut()) };
    got == 0 && to.metadata().is_ok_and(|m| m.len() > 100_000)
}

fn fetch_and_run(quiet: bool) -> bool {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    // A new folder of its own, so nothing already in Temp can be run by mistake.
    let dir = std::env::temp_dir().join(format!("webview2-{}-{stamp}", std::process::id()));
    if std::fs::create_dir(&dir).is_err() {
        return false;
    }
    let exe = dir.join("MicrosoftEdgeWebview2Setup.exe");
    if download(&exe) {
        let mut run = Command::new(&exe);
        if quiet {
            run.arg("/silent");
        }
        let _ = run.arg("/install").status();
    }
    let _ = std::fs::remove_dir_all(&dir);
    installed()
}

/// Makes sure WebView2 is there. `false` means the setup can't show its window.
/// With `quiet`, nothing is asked and nothing is shown.
pub fn ensure(title: &str, quiet: bool) -> bool {
    if installed() {
        return true;
    }
    if quiet {
        return fetch_and_run(true);
    }
    let say = |text: &str, kind: u32| unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), kind) };
    // OK and Cancel, with the information icon
    if say("This PC is missing Microsoft WebView2, which draws the window.\n\nGet it from Microsoft now? It is free and takes about a minute.", 0x41) != 1 {
        return false;
    }
    if fetch_and_run(false) {
        return true;
    }
    say("WebView2 couldn't be installed. Check your internet connection, then run this setup again.", 0x30);
    false
}
