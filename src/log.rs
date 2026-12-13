//! A plain log file for our own tests. It names torrents and VPNs, so it only
//! exists in test builds: in a version people get, `log!` does nothing. What
//! goes wrong there is in the problem log (`problems.rs`).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub const TESTING: bool = cfg!(feature = "testing");

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// Everything test builds (and versions before 2026-12-12) wrote.
const FILES: [&str; 7] = ["test-endpoint.txt", "engine.log", "engine-old.log", "worker-errors.log", "wakes.log", "status.txt", "status.tmp"];

/// Deletes what older versions left. False if something is still there.
pub fn remove_old(home: &Path) -> bool {
    FILES.iter().all(|n| {
        let f: PathBuf = home.join(n);
        let _ = std::fs::remove_file(&f);
        std::fs::symlink_metadata(&f).is_err()
    })
}

/// Where the boxed worker's own error output goes: nowhere, outside of tests.
/// A crash message there can quote what it tripped over.
pub fn worker_errors(home: &Path) -> std::io::Result<File> {
    if TESTING {
        OpenOptions::new().create(true).append(true).open(home.join("worker-errors.log"))
    } else {
        OpenOptions::new().write(true).open("NUL")
    }
}

pub fn open(path: &Path) -> std::io::Result<()> {
    if !TESTING {
        return Ok(());
    }
    let f = OpenOptions::new().create(true).append(true).open(path)?;
    *LOG.lock().unwrap() = Some(f);
    Ok(())
}

pub fn stamp() -> String {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub fn line(msg: &str) {
    let l = format!("{} {}", stamp(), msg);
    println!("{l}");
    if let Some(f) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{l}");
        let _ = f.flush();
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        if $crate::log::TESTING {
            $crate::log::line(&format!($($arg)*))
        }
    };
}
