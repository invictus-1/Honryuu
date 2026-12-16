//! AES-256-GCM and the key's lock, both Windows' own.
//!
//! The key is random and never leaves this PC in the clear: Windows locks it
//! to the user's account (DPAPI). So nobody can read the file on another PC,
//! from another account or from a stolen disk. A program that already runs as
//! the user could still ask Windows to open the lock; only a password of the
//! user's own would keep that out.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::*;

const NONCE: usize = 12;
const TAG: usize = 16;

pub struct Key([u8; 32]);

impl Key {
    pub fn new() -> Key {
        let mut k = [0u8; 32];
        crate::rand::fill(&mut k);
        Key(k)
    }

    /// Locked to this Windows account, to keep in a file.
    pub fn lock(&self) -> Option<Vec<u8>> {
        dpapi(&self.0, true)
    }

    pub fn unlock(locked: &[u8]) -> Option<Key> {
        dpapi(locked, false)?.try_into().ok().map(Key)
    }

    /// `what` is checked, not hidden: a file can't be passed off as another.
    pub fn encrypt(&self, what: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
        let mut out = vec![0u8; NONCE + TAG + plain.len()];
        crate::rand::fill(&mut out[..NONCE]);
        let (head, body) = out.split_at_mut(NONCE + TAG);
        let (nonce, tag) = head.split_at_mut(NONCE);
        self.run(what, nonce, tag, plain, body, true).then_some(out)
    }

    /// None if anything about it was changed.
    pub fn decrypt(&self, what: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
        if sealed.len() < NONCE + TAG {
            return None;
        }
        let (nonce, rest) = sealed.split_at(NONCE);
        let (tag, body) = rest.split_at(TAG);
        let mut out = vec![0u8; body.len()];
        self.run(what, nonce, &mut tag.to_vec(), body, &mut out, false).then_some(out)
    }

    fn run(&self, what: &[u8], nonce: &[u8], tag: &mut [u8], from: &[u8], to: &mut [u8], seal: bool) -> bool {
        let (Ok(n), Ok(w)) = (u32::try_from(from.len()), u32::try_from(what.len())) else { return false };
        unsafe {
            let mut k: BCRYPT_KEY_HANDLE = null_mut();
            if BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut k, null_mut(), 0, self.0.as_ptr(), 32, 0) < 0 {
                return false;
            }
            let mut info: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of_val(&info) as u32;
            info.dwInfoVersion = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION;
            info.pbNonce = nonce.as_ptr() as *mut u8;
            info.cbNonce = nonce.len() as u32;
            info.pbAuthData = what.as_ptr() as *mut u8;
            info.cbAuthData = w;
            info.pbTag = tag.as_mut_ptr();
            info.cbTag = tag.len() as u32;
            let pad = &info as *const _ as *const core::ffi::c_void;
            let mut done = 0u32;
            let r = if seal {
                BCryptEncrypt(k, from.as_ptr(), n, pad, null_mut(), 0, to.as_mut_ptr(), n, &mut done, 0)
            } else {
                BCryptDecrypt(k, from.as_ptr(), n, pad, null_mut(), 0, to.as_mut_ptr(), n, &mut done, 0)
            };
            BCryptDestroyKey(k);
            r >= 0 && done == n
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

fn dpapi(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    // Not a secret: only keeps other programs' locked data and ours apart.
    protect(data, lock, b"Honryuu records 1")
}

pub(crate) fn protect(data: &[u8], lock: bool, own: &[u8]) -> Option<Vec<u8>> {
    if data.len() > u32::MAX as usize { return None; }
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
    let (input, own) = (blob(data), blob(own));
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        let ok = if lock {
            CryptProtectData(&input, null(), &own, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), &own, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let s = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let v = s.to_vec();
        for b in s {
            std::ptr::write_volatile(b, 0);
        }
        LocalFree(out.pbData as _);
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The known answer for AES-256-GCM with an all-zero key (test case 14 of
    /// the GCM specification): proves it's really AES-256 and not something else.
    #[test]
    fn its_aes_256() {
        let mut tag = [0u8; 16];
        let mut out = [0u8; 16];
        assert!(Key([0; 32]).run(b"", &[0; 12], &mut tag, &[0; 16], &mut out, true));
        assert_eq!(crate::hex::encode(&out), "cea7403d4d606b6e074ec5d3baf39d18");
        assert_eq!(crate::hex::encode(&tag), "d0d1c8a799996bf0265b98b5d48ab919");
    }

    #[test]
    fn locked_and_changed() {
        let k = Key::new();
        let k2 = Key::unlock(&k.lock().unwrap()).unwrap();
        for plain in [&b""[..], b"x", &[7u8; 100_000]] {
            let sealed = k.encrypt(b"a", plain).unwrap();
            assert_eq!(k2.decrypt(b"a", &sealed).unwrap(), plain);
            assert!(k.decrypt(b"b", &sealed).is_none() && Key::new().decrypt(b"a", &sealed).is_none());
            for i in [0, 13, sealed.len() - 1] {
                let mut bad = sealed.clone();
                bad[i] ^= 1;
                assert!(k.decrypt(b"a", &bad).is_none());
            }
            assert!(k.decrypt(b"a", &sealed[..sealed.len() - 1]).is_none());
        }
        assert!(Key::unlock(b"nonsense").is_none());
    }
}
