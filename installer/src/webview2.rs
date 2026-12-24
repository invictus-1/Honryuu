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
    if let Some(checked) = download(&exe).then(|| publisher::check(&exe)).flatten() {
        let mut run = Command::new(&checked.path);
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
    if say(crate::words::tr("This PC is missing Microsoft WebView2, which draws the window.\n\nGet it from Microsoft now? It is free and takes about a minute."), 0x41) != 1 {
        return false;
    }
    if fetch_and_run(false) {
        return true;
    }
    say(crate::words::tr("WebView2 couldn't be installed. Check your internet connection, then run this setup again."), 0x30);
    false
}

// Verify the signer of the open file, not a second copy or the timestamp authority.
mod publisher {
    use std::fs::{File, OpenOptions};
    use std::os::windows::{ffi::OsStrExt, fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle};
    use std::path::{Path, PathBuf};
    use std::mem::size_of;
    use windows_sys::Win32::Security::{Cryptography::*, WinTrust::*};

    fn microsoft_root(chain: *const CERT_CHAIN_CONTEXT) -> bool {
        if chain.is_null() { return false; }
        unsafe {
            let mut params: CERT_CHAIN_POLICY_PARA = std::mem::zeroed();
            params.cbSize = size_of::<CERT_CHAIN_POLICY_PARA>() as u32;
            // Production Microsoft application root. The default policy checks a different root.
            params.dwFlags = MICROSOFT_ROOT_CERT_CHAIN_POLICY_CHECK_APPLICATION_ROOT_FLAG;
            let mut status: CERT_CHAIN_POLICY_STATUS = std::mem::zeroed();
            status.cbSize = size_of::<CERT_CHAIN_POLICY_STATUS>() as u32;
            CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_MICROSOFT_ROOT, chain, &params, &mut status) != 0
                && status.dwError == 0
        }
    }

    // The provider owns these pointers until WTD_STATEACTION_CLOSE.
    unsafe fn publisher(data: &WINTRUST_DATA) -> bool {
        let p = WTHelperProvDataFromStateData(data.hWVTStateData);
        if p.is_null() { return false; }
        let Some(s) = WTHelperGetProvSignerFromChain(p, 0, 0, 0).as_ref() else { return false };
        if s.dwError != 0 || s.csCertChain == 0 || s.pasCertChain.is_null()
            || !microsoft_root(s.pChainContext) {
            return false;
        }
        let cert = (*s.pasCertChain).pCert;
        if cert.is_null() { return false; }
        let mut name = [0u16; 128];
        let len = CertGetNameStringW(cert, CERT_NAME_ATTR_TYPE, 0, szOID_ORGANIZATION_NAME.cast(),
                                     name.as_mut_ptr(), name.len() as u32) as usize;
        len > 1 && len < name.len() && name[..len-1].iter().copied().eq("Microsoft Corporation".encode_utf16())
    }

    fn trusted(path: &Path, file: &File) -> bool {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let mut f: WINTRUST_FILE_INFO = std::mem::zeroed();
            f.cbStruct = size_of::<WINTRUST_FILE_INFO>() as u32;
            f.pcwszFilePath = wide.as_ptr();
            f.hFile = file.as_raw_handle();
            let mut d: WINTRUST_DATA = std::mem::zeroed();
            d.cbStruct = size_of::<WINTRUST_DATA>() as u32;
            d.dwUIChoice = WTD_UI_NONE;
            d.dwUnionChoice = WTD_CHOICE_FILE;
            d.Anonymous.pFile = &mut f;
            d.dwStateAction = WTD_STATEACTION_VERIFY;
            d.dwProvFlags = WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_DISABLE_MD2_MD4;
            let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
            let status = WinVerifyTrust(-1isize as _, &mut action, (&mut d as *mut WINTRUST_DATA).cast());
            let ok = status == 0 && !d.hWVTStateData.is_null() && publisher(&d);
            d.dwStateAction = WTD_STATEACTION_CLOSE;
            WinVerifyTrust(-1isize as _, &mut action, (&mut d as *mut WINTRUST_DATA).cast());
            ok
        }
    }

    // Hold the actual directory and file through process creation. Do not follow a link
    // substituted for either one. No writes or replacement while the file is trusted.
    pub(super) struct Checked {
        pub(super) path: PathBuf,
        _file: File,
        _dir: File,
    }

    fn lock(path: &Path) -> Option<Checked> {
        const OPEN_REPARSE_POINT: u32 = 0x00200000;
        const BACKUP_SEMANTICS: u32 = 0x02000000;
        const REPARSE_POINT: u32 = 0x400;
        let parent = path.parent()?;
        let dir = OpenOptions::new().access_mode(0).share_mode(3)
            .custom_flags(OPEN_REPARSE_POINT | BACKUP_SEMANTICS).open(parent).ok()?;
        let md = dir.metadata().ok()?;
        if !md.is_dir() || md.file_attributes() & REPARSE_POINT != 0 { return None; }
        let path = parent.canonicalize().ok()?.join(path.file_name()?);
        let file = OpenOptions::new().read(true).share_mode(1)
            .custom_flags(OPEN_REPARSE_POINT).open(&path).ok()?;
        let md = file.metadata().ok()?;
        if !md.is_file() || md.file_attributes() & REPARSE_POINT != 0 { return None; }
        Some(Checked { path, _file: file, _dir: dir })
    }

    pub(super) fn check(path: &Path) -> Option<Checked> {
        lock(path).filter(|held| trusted(&held.path, &held._file))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn refuses_unsigned_or_missing_before_launch() {
            let exe = std::env::current_exe().unwrap();
            assert!(check(&exe).is_none());
            assert!(check(&exe.join("missing")).is_none());
        }
        #[test]
        fn file_cannot_be_reopened_for_writing_while_checked() {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
            let held = lock(&path).unwrap();
            let err = OpenOptions::new().write(true).open(&held.path).unwrap_err();
            assert_eq!(err.raw_os_error(), Some(32));
        }
    }
}
