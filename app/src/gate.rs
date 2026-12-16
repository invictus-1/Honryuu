//! A password for the window, as in Hizou. While it's locked the page gets nothing out of Honryuu:
//! every command but the few in `OPEN` is refused in one place (main.rs), so a new one can't be
//! forgotten. It locks when Honryuu starts, when the window goes away to the icon next to the clock,
//! and when nobody has used it for a while.
//!
//! It keeps people out of the window, nothing more: downloads go on, and nothing is encrypted. The
//! window says so. Only a hash of the password is kept (Argon2), in a file of its own.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use tauri::{AppHandle, Manager};

/// What the page may ask for while it's locked. None of these say anything about the torrents.
const OPEN: [&str; 6] = ["gate_shut", "gate_enter", "show", "backdrop", "heard", "page_problem"];
/// Where the hash is kept, beside the settings.
const FILE: &str = "window password";
pub const WRONG: &str = "That's not it.";
const SHORTEST: usize = 6;

static HOME: OnceLock<PathBuf> = OnceLock::new();
/// A password is set.
static HAS: AtomicBool = AtomicBool::new(false);
/// It was given since the window last locked.
static INSIDE: AtomicBool = AtomicBool::new(false);
/// Wrong tries in a row, and when the last one was (ms).
static TRIES: Mutex<(u32, i64)> = Mutex::new((0, 0));

fn file() -> Option<PathBuf> {
    HOME.get().map(|h| h.join(FILE))
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// When Honryuu starts: locked if there's a password. One that can't be read locks too.
pub fn start(home: &Path) {
    let _ = HOME.set(home.to_path_buf());
    HAS.store(file().is_none_or(|f| f.try_exists().unwrap_or(true)), Ordering::SeqCst);
    INSIDE.store(false, Ordering::SeqCst);
}

pub fn has() -> bool {
    HAS.load(Ordering::SeqCst)
}

pub fn shut() -> bool {
    has() && !INSIDE.load(Ordering::SeqCst)
}

pub fn refuses(command: &str) -> bool {
    // Window buttons and events are fine; a file dialog would show folders.
    shut() && !OPEN.contains(&command) && !(command.starts_with("plugin:") && !command.starts_with("plugin:dialog"))
}

/// Locks it, and the page starts again from nothing, so no name stays behind in it.
pub fn lock(app: &AppHandle) {
    if !has() || !INSIDE.swap(false, Ordering::SeqCst) {
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.eval("location.reload()");
    }
}

/// Each wrong try after the fifth makes the wait twice as long, up to five minutes.
fn wait_for(tries: u32) -> i64 {
    if tries < 5 {
        0
    } else {
        (5000 << (tries - 5).min(6)).min(300_000)
    }
}

fn fits(secret: &str) -> Result<bool, String> {
    let f = file().ok_or("Honryuu isn't ready yet.")?;
    let text = std::fs::read_to_string(&f).map_err(|_| "The password file can't be read. Try again in a moment.".to_string())?;
    let hash = PasswordHash::new(text.trim()).map_err(|_| "The password file is damaged.".to_string())?;
    Ok(Argon2::default().verify_password(secret.as_bytes(), &hash).is_ok())
}

/// Is this the password? Guessing gets slower and slower.
fn check(secret: &str) -> Result<(), String> {
    // Held throughout, so many guesses at once don't get around the wait.
    let mut wrong = TRIES.lock().unwrap_or_else(|e| e.into_inner());
    let left = wrong.1 + wait_for(wrong.0) - now();
    // A clock that was set back mustn't shut anyone out for longer than the wait.
    if wrong.0 >= 5 && left > 0 && left <= 300_000 {
        return Err(format!("Too many tries. Wait {} seconds.", (left + 999) / 1000));
    }
    if fits(secret)? {
        *wrong = (0, 0);
        return Ok(());
    }
    *wrong = (wrong.0 + 1, now());
    Err(WRONG.into())
}

fn write(hash: Option<&str>) -> Result<(), String> {
    let f = file().ok_or("Honryuu isn't ready yet.")?;
    let saved = match hash {
        Some(h) => {
            let tmp = f.with_extension("tmp");
            std::fs::write(&tmp, h).and_then(|_| std::fs::rename(&tmp, &f))
        }
        None => std::fs::remove_file(&f).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }),
    };
    saved.map_err(|e| format!("The password couldn't be saved: {e}"))
}

/// Sets, changes or (with an empty `new`) takes off the password. Changing or taking it off needs the old one.
pub fn set(old: &str, new: &str) -> Result<(), String> {
    if has() {
        check(old)?;
    }
    if new.is_empty() {
        write(None)?;
        HAS.store(false, Ordering::SeqCst);
        return Ok(());
    }
    if new.chars().count() < SHORTEST {
        return Err(format!("Use at least {SHORTEST} characters."));
    }
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default().hash_password(new.as_bytes(), &salt).map_err(|e| e.to_string())?.to_string();
    write(Some(&hash))?;
    HAS.store(true, Ordering::SeqCst);
    INSIDE.store(true, Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn gate_shut() -> bool {
    shut()
}

#[tauri::command(async)]
pub fn gate_enter(password: String) -> Result<(), String> {
    if !has() {
        return Ok(());
    }
    check(&password)?;
    INSIDE.store(true, Ordering::SeqCst);
    Ok(())
}

/// Locks it now: the page asks after a while without use.
#[tauri::command]
pub fn gate_close(app: AppHandle) {
    lock(&app);
}

#[tauri::command(async)]
pub fn gate_set(old: String, new: String) -> Result<(), String> {
    set(&old, &new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_password_keeps_people_out() {
        let home = std::env::temp_dir().join(format!("honryuu-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        start(&home);
        assert!(!shut() && !refuses("news"));
        assert!(set("", "short").is_err());
        set("", "open sesame").unwrap();
        assert!(!shut(), "whoever set it is inside");
        // Honryuu starts again.
        start(&home);
        assert!(shut());
        for c in ["news", "details", "settings", "set", "gate_set", "close_how", "opened", "add_magnet", "plugin:dialog|open", "history"] {
            assert!(refuses(c), "{c}");
        }
        for c in ["gate_enter", "gate_shut", "show", "plugin:window|minimize"] {
            assert!(!refuses(c), "{c}");
        }
        // Only a hash is kept.
        assert!(!std::fs::read_to_string(home.join(FILE)).unwrap().contains("sesame"));
        assert_eq!(gate_enter("Open sesame".into()).unwrap_err(), WRONG);
        gate_enter("open sesame".into()).unwrap();
        assert!(!shut() && !refuses("news"));
        // Changing it needs the old one.
        assert!(set("wrong", "another one").is_err());
        set("open sesame", "another one").unwrap();
        start(&home);
        assert!(gate_enter("open sesame".into()).is_err());
        gate_enter("another one".into()).unwrap();
        // Guessing
        start(&home);
        for _ in 0..4 {
            assert_eq!(gate_enter("guess".into()).unwrap_err(), WRONG);
        }
        assert!(gate_enter("another one".into()).is_ok(), "four wrong ones cost nothing yet");
        start(&home);
        for _ in 0..5 {
            assert_eq!(gate_enter("guess".into()).unwrap_err(), WRONG);
        }
        assert!(gate_enter("another one".into()).unwrap_err().starts_with("Too many tries"), "even the right one waits");
        assert_eq!((wait_for(4), wait_for(5), wait_for(6), wait_for(40)), (0, 5000, 10000, 300_000));
        *TRIES.lock().unwrap() = (0, 0);
        // Taken off, with the right one.
        gate_enter("another one".into()).unwrap();
        set("another one", "").unwrap();
        start(&home);
        assert!(!shut() && !home.join(FILE).exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}
