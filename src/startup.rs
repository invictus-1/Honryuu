//! Starting with Windows: one entry in this account's own list of programs to start, made and taken
//! back only when the user moves the switch.
//!
//! Windows has a switch of its own for the same list (Settings, Apps, Startup, or the Task Manager).
//! If Honryuu is switched off there, that counts. We read it, but never change it.

use std::io;
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

use crate::opens::{get, set, unset, QUIET};
use crate::wide;

const NAME: &str = "Honryuu";

/// Tests have a corner of their own.
pub struct Entry {
    root: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct State {
    pub on: bool,
    /// Switched off on Windows' side, so it doesn't start after all.
    pub blocked: bool,
}

impl Default for Entry {
    fn default() -> Self {
        Entry { root: "Software\\Microsoft\\Windows\\CurrentVersion".into() }
    }
}

impl Entry {
    /// Somewhere else than in the real list: for the installer's tests.
    pub fn at(root: &str) -> Entry {
        Entry { root: root.into() }
    }

    fn run(&self) -> String {
        format!("{}\\Run", self.root)
    }

    fn approved(&self) -> String {
        format!("{}\\Explorer\\StartupApproved\\Run", self.root)
    }

    fn command(exe: &Path) -> String {
        format!("\"{}\" {QUIET}", exe.display())
    }

    pub fn add(&self, exe: &Path) -> io::Result<()> {
        set(&self.run(), NAME, &Self::command(exe))
    }

    pub fn remove(&self) -> io::Result<()> {
        unset(&self.run(), NAME)
    }

    /// For the uninstaller: also what Windows itself noted about it.
    pub fn forget(&self) -> io::Result<()> {
        let _ = unset(&self.approved(), NAME);
        self.remove()
    }

    /// Switched on, but for a program that has moved since.
    pub fn is_old(&self, exe: &Path) -> bool {
        get(HKEY_CURRENT_USER, &self.run(), NAME).is_some_and(|c| c != Self::command(exe))
    }

    pub fn state(&self) -> State {
        let on = get(HKEY_CURRENT_USER, &self.run(), NAME).is_some();
        let mut v = [0u8; 64];
        let mut n = v.len() as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(&self.approved()).as_ptr(), wide(NAME).as_ptr(), RRF_RT_REG_BINARY, null_mut(), v.as_mut_ptr().cast(), &mut n) };
        // The first byte is even while it's allowed, and odd once it's switched off. No entry: allowed.
        State { on, blocked: on && r == 0 && n > 0 && v[0] & 1 == 1 }
    }
}

/// Windows' own page with the programs it starts. False if it didn't open.
pub fn show_settings() -> bool {
    unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide("ms-settings:startupapps").as_ptr(), null(), null(), SW_SHOWNORMAL) as usize > 32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opens::drop_tree;
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, REG_BINARY};

    #[test]
    fn switched_on_moved_blocked_and_off() {
        let e = Entry { root: format!("Software\\Honryuu-test-start-{}", std::process::id()) };
        let (here, there) = (Path::new("C:\\Some folder\\Honryuu.exe"), Path::new("D:\\Honryuu.exe"));
        let windows_says = |b: u8| {
            let v = [b, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
            assert_eq!(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(&e.approved()).as_ptr(), wide(NAME).as_ptr(), REG_BINARY, v.as_ptr().cast(), 12) }, 0);
        };
        assert!(e.state() == State::default() && !e.is_old(here));
        e.remove().unwrap(); // nothing there: also fine
        e.add(here).unwrap();
        assert_eq!(get(HKEY_CURRENT_USER, &e.run(), NAME).unwrap(), "\"C:\\Some folder\\Honryuu.exe\" --quiet");
        assert!(e.state() == State { on: true, blocked: false } && !e.is_old(here) && e.is_old(there));
        windows_says(3);
        assert!(e.state().blocked);
        e.add(there).unwrap();
        assert!(e.state().blocked, "switching it on here doesn't undo what was chosen in Windows");
        windows_says(2);
        assert_eq!(e.state(), State { on: true, blocked: false });
        windows_says(3);
        e.remove().unwrap();
        assert_eq!(e.state(), State::default());
        drop_tree(&e.root).unwrap();
    }
}
