//! Opening torrent files and magnet links with Honryuu: what Windows is told, what it answers, and
//! what arrives when Windows starts us for one.
//!
//! Only ever on request, and only for this account: nothing here needs administrator rights. Which
//! program really opens them is the user's choice in Windows' own settings. Windows guards that
//! choice, and we don't touch it.
//!
//! What arrives comes from strangers. A magnet link is whatever a website wrote, and one with a
//! quotation mark in it could end early and go on as further options for us. So our own mark comes
//! first (`--open-magnet "%1"`), only the one thing right after it counts, and everything behind
//! that is ignored.

use std::io;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};
use windows_sys::Win32::UI::Shell::{AssocQueryStringW, SHChangeNotify, ShellExecuteW, ASSOCF_IS_PROTOCOL, ASSOCF_NONE, ASSOCSTR_PROGID, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::{from_wide, wide};

const TORRENT: &str = "Honryuu.Torrent";
const MAGNET: &str = "Honryuu.Magnet";
const OPEN_TORRENT: &str = "--open-torrent";
const OPEN_MAGNET: &str = "--open-magnet";
/// Started together with Windows: without opening the window.
pub const QUIET: &str = "--quiet";
/// The installer and uninstaller ask: save, and close completely.
pub const QUIT: &str = "--quit";
/// The longest link we take. Windows itself stops at half of that.
pub const LONGEST: usize = 64 * 1024;

// ---------- what we're started with ----------

#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    File(PathBuf),
    Link(String),
}

#[derive(Debug, Default, PartialEq)]
pub struct Start {
    /// `--home <folder>`: a separate copy with its own data, for tests.
    pub home: Option<PathBuf>,
    pub opened: Vec<Opened>,
    pub quiet: bool,
    pub quit: bool,
}

/// `args` without the program's own name.
pub fn read(args: &[String]) -> Start {
    let (home, rest) = match args {
        [a, folder, rest @ ..] if a == "--home" => (Some(PathBuf::from(folder)), rest),
        _ => (None, args),
    };
    let opened = match rest {
        [a, file, ..] if a == OPEN_TORRENT => Some(PathBuf::from(file)).filter(|f| f.is_absolute()).map(Opened::File).into_iter().collect(),
        [a, link, ..] if a == OPEN_MAGNET => tidy_link(link).map(Opened::Link).into_iter().collect(),
        // Dropped on the program's icon, or chosen by hand under "Open with". Only files on a drive:
        // a link has no business here, and neither has a folder somewhere in the network.
        files => files.iter().take(1000).map(PathBuf::from).filter(|f| on_a_drive(f) && is_torrent(f)).map(Opened::File).collect(),
    };
    Start { home, opened, quiet: rest == [QUIET], quit: rest == [QUIT] }
}

pub fn is_torrent(p: &Path) -> bool {
    p.extension().is_some_and(|x| x.eq_ignore_ascii_case("torrent"))
}

fn on_a_drive(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    p.is_absolute() && matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)))
}

/// Some programs hand over names with spaces in them. Anything else odd isn't a link.
fn tidy_link(link: &str) -> Option<String> {
    let link = link.trim().replace(' ', "%20");
    let starts = link.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("magnet:?"));
    (starts && link.len() <= LONGEST && !link.contains(|c: char| c.is_control() || c.is_whitespace())).then_some(link)
}

// ---------- what Windows knows ----------

/// Where in the account's part of the registry. Tests have a corner of their own.
pub struct Entries {
    root: String,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct State {
    /// Windows may offer Honryuu.
    pub on: bool,
    /// The user chose it in Windows.
    pub torrents: bool,
    pub magnets: bool,
}

impl Default for Entries {
    fn default() -> Self {
        Entries { root: "Software".into() }
    }
}

impl Entries {
    /// Somewhere else than in the real list: for the installer's tests.
    pub fn at(root: &str) -> Entries {
        Entries { root: root.into() }
    }

    fn key(&self, k: &str) -> String {
        format!("{}\\{k}", self.root)
    }

    fn command(exe: &Path, mark: &str) -> String {
        format!("\"{}\" {mark} \"%1\"", exe.display())
    }

    /// Offers Honryuu to Windows. Doing it twice is fine.
    pub fn add(&self, exe: &Path) -> io::Result<()> {
        let icon = format!("\"{}\",0", exe.display());
        let class = |id: &str, what: &str, mark: &str| {
            let k = self.key(&format!("Classes\\{id}"));
            set(&k, "", what)?;
            set(&format!("{k}\\DefaultIcon"), "", &icon)?;
            set(&format!("{k}\\shell\\open\\command"), "", &Self::command(exe, mark))
        };
        class(TORRENT, "Torrent", OPEN_TORRENT)?;
        set(&self.key("Classes\\.torrent\\OpenWithProgids"), TORRENT, "")?;
        set(&self.key(&format!("Classes\\{MAGNET}")), "URL Protocol", "")?;
        class(MAGNET, "URL:Magnet link", OPEN_MAGNET)?;
        // Without any program for them, Windows doesn't know that magnet links exist at all.
        if get(HKEY_CLASSES_ROOT, "magnet", "URL Protocol").is_none() {
            set(&self.key("Classes\\magnet"), "URL Protocol", "")?;
            class("magnet", "URL:Magnet link", OPEN_MAGNET)?;
        }
        let can = self.key("Honryuu\\Capabilities");
        set(&can, "ApplicationName", "Honryuu")?;
        set(&can, "ApplicationDescription", "Torrents, only ever through your VPN")?;
        set(&can, "ApplicationIcon", &icon)?;
        set(&format!("{can}\\FileAssociations"), ".torrent", TORRENT)?;
        set(&format!("{can}\\URLAssociations"), "magnet", MAGNET)?;
        // Last: from here on Windows looks at the rest.
        set(&self.key("RegisteredApplications"), "Honryuu", &can)?;
        tell_windows();
        Ok(())
    }

    /// Takes all of it back, also for the uninstaller. Windows asks again the next time.
    pub fn remove(&self) -> io::Result<()> {
        let mut r = unset(&self.key("RegisteredApplications"), "Honryuu");
        let mut also = |x: io::Result<()>| {
            if r.is_ok() {
                r = x;
            }
        };
        // Only ours: another program may have taken magnet links since.
        if self.get("Classes\\magnet\\shell\\open\\command").is_some_and(|c| c.contains(OPEN_MAGNET)) {
            also(drop_tree(&self.key("Classes\\magnet")));
        }
        also(unset(&self.key("Classes\\.torrent\\OpenWithProgids"), TORRENT));
        for k in ["Honryuu\\Capabilities", &format!("Classes\\{TORRENT}"), &format!("Classes\\{MAGNET}")] {
            also(drop_tree(&self.key(k)));
        }
        // Goes only if it's empty.
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&self.key("Honryuu")).as_ptr()) };
        tell_windows();
        r
    }

    fn get(&self, k: &str) -> Option<String> {
        get(HKEY_CURRENT_USER, &self.key(k), "")
    }

    pub fn is_on(&self) -> bool {
        get(HKEY_CURRENT_USER, &self.key("RegisteredApplications"), "Honryuu").is_some()
    }

    /// Switched on, but for a program that has moved since.
    pub fn is_old(&self, exe: &Path) -> bool {
        self.is_on() && [(TORRENT, OPEN_TORRENT), (MAGNET, OPEN_MAGNET)].iter().any(|(id, mark)| self.get(&format!("Classes\\{id}\\shell\\open\\command")).as_deref() != Some(&Self::command(exe, mark)))
    }

    pub fn state(&self) -> State {
        let on = self.is_on();
        State { on, torrents: on && chosen(".torrent", false) == TORRENT, magnets: on && chosen("magnet", true) == MAGNET }
    }
}

/// Windows' own page where the user chooses Honryuu. False if it didn't open.
pub fn show_settings() -> bool {
    let page = wide("ms-settings:defaultapps?registeredAppUser=Honryuu");
    unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), page.as_ptr(), null(), null(), SW_SHOWNORMAL) as usize > 32 }
}

/// Which program Windows opens these with right now, by its name in the registry.
fn chosen(what: &str, link: bool) -> String {
    let mut name = [0u16; 260];
    let mut n = name.len() as u32;
    let r = unsafe { AssocQueryStringW(if link { ASSOCF_IS_PROTOCOL } else { ASSOCF_NONE }, ASSOCSTR_PROGID, wide(what).as_ptr(), null(), name.as_mut_ptr(), &mut n) };
    name[name.len() - 1] = 0;
    if r == 0 { unsafe { from_wide(name.as_ptr()) } } else { String::new() }
}

fn tell_windows() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
}

fn checked(r: u32) -> io::Result<()> {
    const GONE: u32 = 2; // not there: also fine when taking away
    if r == 0 || r == GONE { Ok(()) } else { Err(io::Error::from_raw_os_error(r as i32)) }
}

pub(crate) fn set(key: &str, name: &str, value: &str) -> io::Result<()> {
    let v = wide(value);
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), REG_SZ, v.as_ptr().cast(), v.len() as u32 * 2) };
    if r == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(r as i32)) }
}

pub(crate) fn get(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut v = vec![0u16; 2048];
    let mut n = v.len() as u32 * 2;
    let r = unsafe { RegGetValueW(root, wide(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), v.as_mut_ptr().cast(), &mut n) };
    (r == 0).then(|| unsafe { from_wide(v.as_ptr()) })
}

pub(crate) fn unset(key: &str, name: &str) -> io::Result<()> {
    checked(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) })
}

/// Only ever called with the keys above, which are all our own.
pub(crate) fn drop_tree(key: &str) -> io::Result<()> {
    checked(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(args: &[&str]) -> Start {
        read(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }
    fn file(p: &str) -> Vec<Opened> {
        vec![Opened::File(p.into())]
    }
    fn link(l: &str) -> Vec<Opened> {
        vec![Opened::Link(l.into())]
    }

    #[test]
    fn what_windows_starts_us_with() {
        assert_eq!(start(&[]), Start::default());
        assert_eq!(start(&["--open-torrent", "C:\\a b\\水.torrent"]).opened, file("C:\\a b\\水.torrent"));
        assert_eq!(start(&["--open-torrent", "\\\\nas\\share\\x.torrent"]).opened, file("\\\\nas\\share\\x.torrent"));
        assert_eq!(start(&["--open-magnet", "magnet:?xt=urn:btih:abc&dn=a|b"]).opened, link("magnet:?xt=urn:btih:abc&dn=a|b"));
        assert_eq!(start(&["--open-magnet", " MAGNET:?xt=1&dn=some name "]).opened, link("MAGNET:?xt=1&dn=some%20name"));
        assert_eq!(start(&["C:\\a.torrent", "D:\\b.TORRENT", "C:\\c.exe"]).opened, [file("C:\\a.torrent"), file("D:\\b.TORRENT")].concat());
        assert_eq!(start(&["--quiet"]), Start { quiet: true, ..Start::default() });
        assert!(start(&["--home", "C:\\h", "--quiet"]).quiet && !start(&["--open-magnet", "magnet:?x", "--quiet"]).quiet && !start(&["--quiet", "C:\\a.torrent"]).quiet);
        assert!(start(&["--quit"]).quit && start(&["--home", "C:\\h", "--quit"]).quit && !start(&["--open-magnet", "magnet:?x", "--quit"]).quit && !start(&["--quit", "x"]).quit);
        let s = start(&["--home", "C:\\h", "--open-magnet", "magnet:?x"]);
        assert_eq!((s.home, s.opened), (Some("C:\\h".into()), link("magnet:?x")));
    }

    /// A website writes the link. With a quotation mark in it, Windows cuts it into several options.
    #[test]
    fn a_link_cant_bring_options_along() {
        let s = start(&["--open-magnet", "magnet:?x", "--home", "\\\\evil\\share", "--open-torrent", "\\\\evil\\share\\a.torrent"]);
        assert_eq!(s, Start { opened: link("magnet:?x"), ..Start::default() });
        for bad in ["", "--home", "http://x", "magnet:", "magnet:x?", "magnét:?x", "magnet:?a\nb", "magnet:?a\0b", "\\\\evil\\a.torrent", &format!("magnet:?{}", "a".repeat(LONGEST))] {
            assert_eq!(start(&["--open-magnet", bad, "C:\\x"]), Start::default(), "{bad:.40}");
        }
        for bad in ["", "x.torrent", "..\\x.torrent", "\\x.torrent", "C:x.torrent"] {
            assert_eq!(start(&["--open-torrent", bad]), Start::default(), "{bad}");
        }
        // Without our mark neither links nor the network.
        for bad in ["magnet:?x", "\\\\evil\\share\\x.torrent", "\\\\?\\UNC\\evil\\x.torrent", "\\\\.\\pipe\\x.torrent", "x.torrent", "--open-magnet", "--open-torrent", "--home"] {
            assert_eq!(start(&[bad]), Start::default(), "{bad}");
        }
        assert_eq!(start(&["C:\\a.torrent", "--home", "C:\\h"]).home, None);
    }

    #[test]
    fn added_moved_and_taken_back() {
        let corner = format!("Software\\Honryuu-test-{}", std::process::id());
        let e = Entries { root: corner.clone() };
        let (here, there) = (Path::new("C:\\Some folder\\Honryuu.exe"), Path::new("D:\\Honryuu.exe"));
        assert!(!e.is_on() && !e.is_old(here) && e.state() == State::default());
        e.remove().unwrap(); // nothing there: also fine
        e.add(here).unwrap();
        e.add(here).unwrap();
        assert!(e.is_on() && !e.is_old(here) && e.is_old(there));
        assert_eq!(e.get("Classes\\Honryuu.Torrent\\shell\\open\\command").unwrap(), "\"C:\\Some folder\\Honryuu.exe\" --open-torrent \"%1\"");
        assert_eq!(get(HKEY_CURRENT_USER, &e.key("RegisteredApplications"), "Honryuu").unwrap(), e.key("Honryuu\\Capabilities"));
        assert_eq!(get(HKEY_CURRENT_USER, &e.key("Honryuu\\Capabilities\\URLAssociations"), "magnet").unwrap(), MAGNET);
        assert_eq!(get(HKEY_CURRENT_USER, &e.key("Classes\\Honryuu.Magnet"), "URL Protocol").unwrap(), "");
        e.add(there).unwrap();
        assert!(!e.is_old(there));

        // Somebody else's entries stay.
        set(&e.key("RegisteredApplications"), "Other", "x").unwrap();
        set(&e.key("Classes\\.torrent\\OpenWithProgids"), "Other.Torrent", "").unwrap();
        set(&e.key("Classes\\magnet\\shell\\open\\command"), "", "other.exe").unwrap();
        e.remove().unwrap();
        assert!(!e.is_on() && e.get("Classes\\Honryuu.Torrent").is_none() && e.get("Classes\\Honryuu.Magnet").is_none());
        assert!(get(HKEY_CURRENT_USER, &e.key("Honryuu\\Capabilities"), "ApplicationName").is_none());
        assert_ne!(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide(&e.key("Honryuu")).as_ptr()) }, 0, "nothing of it is left");
        assert!(get(HKEY_CURRENT_USER, &e.key("Classes\\.torrent\\OpenWithProgids"), TORRENT).is_none());
        assert!(get(HKEY_CURRENT_USER, &e.key("Classes\\.torrent\\OpenWithProgids"), "Other.Torrent").is_some());
        assert!(get(HKEY_CURRENT_USER, &e.key("RegisteredApplications"), "Other").is_some());
        assert_eq!(e.get("Classes\\magnet\\shell\\open\\command").unwrap(), "other.exe");
        drop_tree(&corner).unwrap();
        assert!(get(HKEY_CURRENT_USER, &format!("{corner}\\RegisteredApplications"), "Other").is_none());
    }
}
