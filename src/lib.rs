//! Honryuu 奔流: the download part.
//!
//! Two programs in one file: the supervisor (watches the VPN, gets the port,
//! checks that it works, keeps everything on the VPN) and the worker (runs
//! libtorrent inside a locked-down box and only does what it's told).

pub mod adapters;
pub mod blocklist;
pub mod config;
pub mod crypto;
pub mod dns;
pub mod feeds;
pub mod feedxml;
#[cfg(feature = "engine")]
pub mod fetch;
pub mod hex;
pub mod log;
pub mod making;
pub mod moving;
pub mod natpmp;
pub mod opens;
pub mod power;
pub mod problem_list;
pub mod problems;
pub mod proto;
pub mod rand;
pub mod records;
pub mod relocate;
pub mod sandbox;
pub mod search;
pub mod sockets;
pub mod startup;
pub mod store;
pub mod supervisor;
#[cfg(feature = "engine")]
pub mod tls;
pub mod view;
pub mod watch;
#[cfg(feature = "engine")]
pub mod wall;
#[cfg(feature = "engine")]
pub mod worker;

/// Seconds since 1970.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The name a running Honryuu holds in Windows while it uses this folder.
pub fn lock_name(home: &std::path::Path) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    std::fs::canonicalize(home).unwrap_or_else(|_| home.into()).to_string_lossy().to_lowercase().hash(&mut h);
    format!("Local\\Honryuu-{:016x}", h.finish())
}

/// Whether a Honryuu uses this folder right now, whichever copy of it.
pub fn is_open(home: &std::path::Path) -> bool {
    use windows_sys::Win32::{Foundation::{CloseHandle, GetLastError, ERROR_FILE_NOT_FOUND}, System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE}};
    unsafe {
        let m = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(&lock_name(home)).as_ptr());
        if m.is_null() {
            return GetLastError() != ERROR_FILE_NOT_FOUND;
        }
        CloseHandle(m);
        true
    }
}

/// Turns a Rust string into a null-terminated UTF-16 string for Windows.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads a null-terminated UTF-16 string from Windows.
///
/// # Safety
/// `p` must be null or point to a null-terminated UTF-16 string.
pub unsafe fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}
