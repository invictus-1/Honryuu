//! Random numbers from Windows' own generator.

use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

pub fn fill(buf: &mut [u8]) {
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    // Never go on with predictable numbers.
    assert!(status >= 0, "Windows random generator failed");
}

/// A port for ourselves: above the well-known ones and below 49152, where
/// Windows starts handing out (and reserving) ports for any program.
pub fn local_port() -> u16 {
    20000 + u16() % 29000
}

pub fn u16() -> u16 {
    let mut b = [0u8; 2];
    fill(&mut b);
    u16::from_le_bytes(b)
}

/// A file name nobody can guess: 16 hex letters.
pub fn name() -> String {
    let mut b = [0u8; 8];
    fill(&mut b);
    crate::hex::encode(&b)
}
