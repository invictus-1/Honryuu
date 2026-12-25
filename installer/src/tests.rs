//! Installs and removes a made-up Honryuu, in a folder and a corner of the registry of its own.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use honryuu::sandbox::{self, ContainerSid};
use sha2::{Digest, Sha256};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

use crate::payload::Payload;
use crate::place::*;
use crate::steps::*;

struct Made {
    root: PathBuf,
    p: Place,
    setup: PathBuf,
}

impl Made {
    fn new(name: &str) -> Made {
        let root = std::env::temp_dir().join(format!("hr-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let setup = root.join("Honryuu Setup.exe");
        fs::write(&setup, pack(&[(EXE, b"the window"), (ENGINE, b"the download part"), ("licenses/a.txt", b"text")])).unwrap();
        Made { p: Place::made_up(&root), setup, root }
    }
    fn install(&self) {
        install(&self.p, &self.setup, Some(true), false, &|_| ()).unwrap();
    }
    fn fill(&self) -> PathBuf {
        let dl = self.root.join("elsewhere").join("Torrents");
        fs::create_dir_all(dl.join("Film")).unwrap();
        fs::write(dl.join("Film").join("film.mkv"), "mine").unwrap();
        for d in ["torrents", "webview", "update", "Problems", "mine"] {
            fs::create_dir_all(self.p.home.join(d)).unwrap();
            fs::write(self.p.home.join(d).join("x.torrent"), "x").unwrap();
        }
        for f in [
            "records.bin", "records.key", "order.txt", "order.txt.tmp", "records.bin.unreadable-1797230000", "feeds.conf", "feeds-found.txt", "feeds-done.txt", "search.conf",
            "search.conf.tmp", "window password", "firewall lock.txt", "block list", "block list.txt", "language",
        ] {
            fs::write(self.p.home.join(f), "x").unwrap();
        }
        fs::write(self.p.home.join("box-folders.txt"), format!("{}\n{}\n", dl.display(), self.root.join("deleted since").display())).unwrap();
        fs::create_dir_all(&self.p.window).unwrap();
        fs::write(self.p.window.join(".window-state.json"), "{}").unwrap();
        sandbox::grant(&dl, &ContainerSid::known().unwrap(), sandbox::Access::Modify).unwrap();
        dl
    }
}
impl Drop for Made {
    fn drop(&mut self) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(format!("Software\\Honryuu-test-setup-{}", self.root.file_name().unwrap().to_string_lossy()));
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// One raw block after another: zstd without squeezing, so no packer is needed here.
fn zstd(data: &[u8]) -> Vec<u8> {
    let mut v = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 0x58];
    v.extend(((data.len() as u32) << 3 | 1).to_le_bytes()[..3].iter());
    v.extend(data);
    v
}

fn pack(files: &[(&str, &[u8])]) -> Vec<u8> {
    pack_as(b"the setup itself", files)
}

fn pack_as(own: &[u8], files: &[(&str, &[u8])]) -> Vec<u8> {
    let list: Vec<_> = files.iter().map(|(n, d)| serde_json::json!({ "name": n, "size": d.len(), "sha256": Sha256::digest(d).iter().map(|b| format!("{b:02x}")).collect::<String>() })).collect();
    let list = serde_json::to_vec(&list).unwrap();
    let mut v = own.to_vec();
    v.extend(zstd(&files.iter().flat_map(|f| f.1).copied().collect::<Vec<u8>>()));
    v.extend(&list);
    v.extend((own.len() as u64).to_le_bytes());
    v.extend((list.len() as u32).to_le_bytes());
    v.extend(b"HONRYUP1");
    v
}

fn rights(p: &Path) -> String {
    String::from_utf8_lossy(&std::process::Command::new("icacls").arg(p).output().unwrap().stdout).into_owned()
}
/// Windows shows the box by its name or, once it's gone, by its number.
fn box_may(p: &Path) -> bool {
    let r = rights(p);
    r.contains("S-1-15-2-") || r.contains("Honryuu download part") || r.to_lowercase().contains("honryuu.engine")
}

#[test]
fn installed_updated_and_removed_with_the_list_kept() {
    let m = Made::new("keep");
    assert_eq!(installed(&m.p), None);
    m.install();
    m.install(); // again, over itself
    assert_eq!(fs::read(m.p.exe()).unwrap(), b"the window");
    assert_eq!(fs::read(m.p.program.join("licenses/a.txt")).unwrap(), b"text");
    assert_eq!(fs::read(m.p.program.join(UNINSTALLER)).unwrap(), b"the setup itself");
    assert_eq!(installed(&m.p).unwrap(), VERSION);
    assert!(!newer(&m.p));
    let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&m.p.uninstall_key).unwrap();
    k.set_value("DisplayVersion", &"99.0.0").unwrap();
    assert_eq!(install(&m.p, &m.setup, None, false, &|_| ()), Err(Stop::Newer));
    k.set_value("DisplayVersion", &"0.0.9").unwrap();
    assert!(!newer(&m.p));
    assert!(m.p.start_menu.is_file() && m.p.desktop.as_ref().unwrap().is_file());
    // An update leaves the shortcut as it is.
    fs::remove_file(m.p.desktop.as_ref().unwrap()).unwrap();
    install(&m.p, &m.setup, None, false, &|_| ()).unwrap();
    assert!(!m.p.desktop.as_ref().unwrap().is_file());

    let dl = m.fill();
    m.p.opens().add(&m.p.exe()).unwrap();
    m.p.startup().add(&m.p.exe()).unwrap();
    assert!(box_may(&dl) && box_may(&dl.join("Film")));
    assert_eq!(uninstall(&m.p, false, false, &|_| ()).unwrap(), Left::default());
    step_aside(&m.p);
    assert!(!m.p.program.exists() && !m.p.start_menu.exists());
    assert!(!m.p.opens().is_on() && !m.p.startup().state().on);
    assert!(RegKey::predef(HKEY_CURRENT_USER).open_subkey(&m.p.uninstall_key).is_err());
    assert!(!box_may(&dl) && !box_may(&dl.join("Film").join("film.mkv")), "{}", rights(&dl));
    assert_eq!(fs::read(dl.join("Film").join("film.mkv")).unwrap(), b"mine");
    assert!(m.p.home.join("records.bin").is_file() && m.p.home.join("torrents").is_dir() && !m.p.home.join("Problems").exists());
    assert!(fs::read_to_string(m.p.home.join("box-again.txt")).unwrap().contains("Torrents"));
}

#[test]
fn removed_with_everything() {
    let m = Made::new("all");
    m.install();
    let dl = m.fill();
    fs::write(m.p.home.join("torrents").join("a.moving"), "").unwrap();
    assert_eq!(uninstall(&m.p, true, false, &|_| ()), Err(Stop::Moving));
    assert!(m.p.exe().is_file() && box_may(&dl), "nothing has happened yet");
    fs::remove_file(m.p.home.join("torrents").join("a.moving")).unwrap();
    uninstall(&m.p, true, false, &|_| ()).unwrap();
    step_aside(&m.p);
    assert!(!m.p.program.exists() && !m.p.window.exists() && dl.join("Film").join("film.mkv").is_file() && !box_may(&dl));
    // Somebody else's folder in there stays.
    let left: Vec<_> = fs::read_dir(&m.p.home).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["mine"]);
    uninstall(&m.p, true, false, &|_| ()).unwrap(); // twice: also fine
}

#[test]
fn a_damaged_setup_costs_nothing() {
    let m = Made::new("bad");
    m.install();
    let good = fs::read(&m.setup).unwrap();
    for (n, change) in [(0usize, "cut"), (30, "byte"), (40, "byte")] {
        let mut b = good.clone();
        if change == "cut" { b.truncate(b.len() - 9) } else { b[n] ^= 1 }
        fs::write(&m.setup, b).unwrap();
        assert!(matches!(install(&m.p, &m.setup, None, false, &|_| ()), Err(Stop::Other(_))), "{n}");
        assert_eq!(fs::read(m.p.exe()).unwrap(), b"the window");
        assert!(!fs::read_dir(&m.p.program).unwrap().flatten().any(|f| f.path().extension().is_some_and(|x| x == "new")));
    }
    for bad in ["../x.exe", "C:/x.exe", "a\\..\\b", "/x", "", "x:y"] {
        fs::write(&m.setup, pack(&[(bad, b"x")])).unwrap();
        assert!(Payload::open(&m.setup).is_err(), "{bad}");
    }
}

/// A made-up program with a Windows code signature after the files, the way signing tools add one:
/// zero bytes up to a whole number of 8, then the signature, and the program's header pointing at it.
fn signed(files: &[(&str, &[u8])], sig_at: Option<usize>) -> (Vec<u8>, usize) {
    let mut own = vec![0u8; 512];
    own[..2].copy_from_slice(b"MZ");
    own[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    own[0x80..0x84].copy_from_slice(b"PE\0\0");
    let opt = 0x80 + 24;
    own[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
    own[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
    let mut v = pack_as(&own, files);
    v.extend(b"\0"); // so the padding can't be a whole number of 8 by chance
    while v.len() % 8 != 0 {
        v.push(0);
    }
    let at = sig_at.unwrap_or(v.len());
    let sig = b"\x20\0\0\0\0\x02\x02\0 not a real signature..";
    v.extend(sig);
    let dir = opt + 112 + 4 * 8;
    v[dir..dir + 4].copy_from_slice(&(at as u32).to_le_bytes());
    let len = (v.len() - at) as u32;
    v[dir + 4..dir + 8].copy_from_slice(&len.to_le_bytes());
    (v, own.len())
}

#[test]
fn a_signed_setup_still_finds_its_files() {
    let m = Made::new("signed");
    let (setup, own) = signed(&[(EXE, b"the window"), (ENGINE, b"the download part"), ("licenses/a.txt", b"text")], None);
    fs::write(&m.setup, &setup).unwrap();
    let payload = Payload::open(&m.setup).unwrap();
    assert_eq!((payload.start, payload.signed), (own as u64, Some(setup.len() as u64)));
    m.install();
    assert_eq!(fs::read(m.p.exe()).unwrap(), b"the window");
    // The uninstaller keeps the whole signed setup, so its signature stays whole too.
    assert_eq!(fs::read(m.p.program.join(UNINSTALLER)).unwrap(), setup);
    // Unsigned, the same program finds no signature, and the uninstaller is only the program.
    let mut head = setup[..own].to_vec();
    head[0x80 + 24 + 112 + 32..0x80 + 24 + 112 + 40].fill(0);
    let plain = pack_as(&head, &[(EXE, b"the window")]);
    fs::write(&m.setup, &plain).unwrap();
    assert_eq!(Payload::open(&m.setup).unwrap().signed, None);
    // A signature that isn't at the end: something was added after signing.
    let (moved, _) = signed(&[(EXE, b"the window")], Some(600));
    fs::write(&m.setup, moved).unwrap();
    assert!(Payload::open(&m.setup).is_err());
}

#[test]
fn an_open_honryuu_is_never_replaced() {
    let m = Made::new("open");
    m.install();
    let mut held = fs::OpenOptions::new().append(true).open(m.p.exe()).unwrap();
    held.write_all(b"!").unwrap();
    use std::os::windows::fs::OpenOptionsExt;
    drop(held);
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(m.p.exe()).unwrap();
    assert_eq!(install(&m.p, &m.setup, None, false, &|_| ()), Err(Stop::Open));
    assert_eq!(uninstall(&m.p, true, false, &|_| ()), Err(Stop::Open));
    drop(held);
    assert!(!fs::read_dir(&m.p.program).unwrap().flatten().any(|f| f.path().extension().is_some_and(|x| x == "new" || x == "old")));
    // One file can't be replaced: the others are put back too.
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(m.p.program.join("licenses/a.txt")).unwrap();
    assert!(matches!(install(&m.p, &m.setup, None, false, &|_| ()), Err(Stop::Other(_))));
    assert_eq!((fs::read(m.p.exe()).unwrap(), fs::read(m.p.program.join(ENGINE)).unwrap()), (b"the window!".to_vec(), b"the download part".to_vec()));
    drop(held);
    install(&m.p, &m.setup, None, false, &|_| ()).unwrap();
    assert_eq!(fs::read(m.p.exe()).unwrap(), b"the window");
    // A copy from another folder that uses the same list.
    fs::create_dir_all(&m.p.home).unwrap();
    let other = Held::get(&honryuu::lock_name(&m.p.home)).unwrap();
    assert!(running(&m.p) && Held::get(&honryuu::lock_name(&m.p.home)).is_none());
    assert_eq!(uninstall(&m.p, true, false, &|_| ()), Err(Stop::Open));
    drop(other);
    assert!(!running(&m.p));
}

#[test]
fn a_held_setup_cant_be_swapped_but_still_installs() {
    let m = Made::new("held");
    let held = hold(&m.setup).unwrap();
    assert!(fs::write(&m.setup, "another").is_err() && fs::rename(&m.setup, m.root.join("away.exe")).is_err() && fs::remove_file(&m.setup).is_err());
    let again = hold(&m.setup).unwrap(); // as `firewall::ask` does
    m.install();
    assert_eq!(fs::read(m.p.program.join(UNINSTALLER)).unwrap(), b"the setup itself");
    drop((held, again));
    fs::rename(&m.setup, m.root.join("away.exe")).unwrap();
}

#[test]
fn a_shortcut_to_another_copy_stays() {
    let m = Made::new("lnk");
    m.install();
    let d = m.p.desktop.clone().unwrap();
    mslnk::ShellLink::new(&m.setup).unwrap().create_lnk(&d).unwrap();
    uninstall(&m.p, false, false, &|_| ()).unwrap();
    assert!(d.is_file() && !m.p.start_menu.exists());
}

#[test]
fn a_power_cut_while_replacing_is_put_right() {
    let m = Made::new("cut");
    m.install();
    fs::rename(m.p.exe(), m.p.program.join(format!("{EXE}.old"))).unwrap();
    fs::write(m.p.program.join(format!("{EXE}.new")), "half").unwrap();
    sweep(&m.p);
    assert_eq!(fs::read(m.p.exe()).unwrap(), b"the window");
    // Shortcuts that Windows doesn't allow: installed all the same, and in Windows' list.
    let d = m.p.desktop.clone().unwrap();
    fs::remove_file(&d).unwrap();
    fs::create_dir(&d).unwrap();
    RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&m.p.uninstall_key).unwrap();
    assert!(!install(&m.p, &m.setup, Some(true), false, &|_| ()).unwrap());
    assert_eq!(installed(&m.p).unwrap(), VERSION);
    assert!(!m.p.program.join(format!("{EXE}.new")).exists());
}

#[test]
fn the_box_leaves_the_folder_it_was_started_from_before() {
    let m = Made::new("before");
    let before = m.root.join("bin");
    fs::create_dir_all(&before).unwrap();
    fs::create_dir_all(&m.p.home).unwrap();
    sandbox::grant(&before, &ContainerSid::known().unwrap(), sandbox::Access::ReadExecute).unwrap();
    fs::write(m.p.home.join("box-granted.txt"), format!("{}\nC:\\x\n", before.display())).unwrap();
    m.install();
    assert!(!box_may(&before) && !m.p.home.join("box-granted.txt").exists());
}

#[test]
fn an_administrator_takes_no_detour() {
    let m = Made::new("link");
    let other = m.root.join("somebody");
    fs::create_dir_all(other.join("Problems")).unwrap();
    fs::write(other.join("Problems").join("theirs.txt"), "x").unwrap();
    let link = |at: &Path| assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(&other).output().unwrap().status.success());
    link(&m.p.home);
    assert_eq!(uninstall(&m.p, false, false, &|_| ()), Err(Stop::Link));
    assert_eq!(install(&m.p, &m.setup, None, false, &|_| ()), Err(Stop::Link));
    assert_eq!(install(&m.p, &m.setup, None, true, &|_| ()), Err(Stop::Link));
    assert_eq!(uninstall(&m.p, true, true, &|_| ()), Err(Stop::Link));
    fs::remove_dir(&m.p.home).unwrap();
    // A link in place of one of our own folders is never followed, whoever asks.
    fs::create_dir_all(&m.p.home).unwrap();
    link(&m.p.home.join("Problems"));
    link(&m.p.home.join("torrents"));
    for admin in [false, true] {
        assert_eq!(uninstall(&m.p, true, admin, &|_| ()), Err(Stop::Link));
    }
    assert!(other.join("Problems").join("theirs.txt").is_file());
    let _ = (fs::remove_dir(m.p.home.join("Problems")), fs::remove_dir(m.p.home.join("torrents")));
}

#[test]
fn the_firewall_can_be_asked_without_rights() {
    // Only looks. Whether the rules are there depends on this PC.
    let _ = crate::firewall::is_on();
    assert!(crate::firewall::some() || !crate::firewall::is_on());
}
