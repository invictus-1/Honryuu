//! The worker: libtorrent inside the box. It reads commands on its own input
//! pipe and writes events on its output pipe. It refuses to run outside the box.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{BufReader, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenIsAppContainer, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::fetch::{self, Way};
use crate::proto::{read_line, FromWorker, ToWorker, MAX_LINE};
use crate::tls::Trust;
use crate::wall::{self, NameServer, Session};

pub fn in_box() -> bool {
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let mut v: u32 = 0;
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TokenIsAppContainer, &mut v as *mut u32 as _, 4, &mut len);
        CloseHandle(tok);
        ok != 0 && v != 0
    }
}

fn send(out: &mut impl Write, m: FromWorker) {
    // If the supervisor is gone there's nobody to work for.
    if writeln!(out, "{}", m.encode()).and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

fn probe_read(p: &str) -> String {
    match std::fs::File::open(p) {
        Ok(_) => "read: allowed".into(),
        Err(e) => format!("read: refused ({})", e.kind()),
    }
}

fn probe_write(p: &str) -> String {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(p) {
        Ok(_) => "write: allowed".into(),
        Err(e) => format!("write: refused ({})", e.kind()),
    }
}

fn probe_connect(a: &str) -> String {
    let Ok(addr) = a.parse::<std::net::SocketAddr>() else { return "connect: bad address".into() };
    match std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)) {
        Ok(_) => "connect: allowed".into(),
        Err(e) => format!("connect: refused ({})", e.kind()),
    }
}

fn added(out: &mut impl Write, folders: &mut HashMap<String, String>, token: u32, folder: String, r: Result<String, String>) {
    match r {
        Ok(id) => {
            folders.insert(id.clone(), folder);
            send(out, FromWorker::Added(token, id));
        }
        Err(e) => send(out, FromWorker::AddFailed(token, e)),
    }
}

#[derive(Debug, PartialEq)]
enum Mark {
    /// Marked now or before. A mark that was there already stays as it is.
    Done,
    /// The file isn't there (yet).
    NotThere,
    /// Windows didn't take the mark: a drive like FAT32 or exFAT can't keep it.
    Refused,
}

/// Tells Windows that a file came from the internet, as a browser does, so
/// that its own checks work when somebody opens it.
fn mark(folder: &str, path: &str) -> Mark {
    mark_with(folder, path, &mut |stream| std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n"))
}

fn mark_with(folder: &str, path: &str, write: &mut dyn FnMut(&OsStr) -> std::io::Result<()>) -> Mark {
    let rel = Path::new(path);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Mark::Done;
    }
    let file = Path::new(folder).join(rel);
    if !file.is_file() {
        return Mark::NotThere;
    }
    let mut stream = file.into_os_string();
    stream.push(":Zone.Identifier");
    if std::fs::metadata(&stream).is_ok() {
        return Mark::Done;
    }
    match write(&stream) {
        Ok(()) => Mark::Done,
        Err(_) => Mark::Refused,
    }
}

/// The drive of a folder, only that: "E:". Never a name or a path.
fn drive_of(folder: &str) -> String {
    match Path::new(folder).components().next() {
        Some(Component::Prefix(p)) => p.as_os_str().to_string_lossy().chars().take(3).collect::<String>().to_uppercase(),
        _ => "?".into(),
    }
}

/// A complete file that isn't marked yet. Its last piece may still be on the
/// way to the disk, or it's being renamed, so it's tried a few times.
struct Unmarked {
    id: String,
    file: u32,
    tries: u32,
    at: Instant,
}

/// Files the mark was refused for, and the drives that refuse it. Each drive is
/// said once only (event "unmarked"), and on such a drive a file is tried once.
#[derive(Default)]
struct Refusals {
    drives: HashSet<String>,
    new: Vec<String>,
}

impl Refusals {
    /// How often one is tried again after a refusal, after 2, 4 and 8 seconds.
    const TRIES: u32 = 3;

    /// Whether to try this one again.
    fn again(&mut self, folder: &str, tries: u32) -> bool {
        let drive = drive_of(folder);
        if self.drives.contains(&drive) {
            return false;
        }
        if tries < Self::TRIES {
            return true;
        }
        self.drives.insert(drive.clone());
        self.new.push(drive);
        false
    }
}

/// All files of a torrent that just finished.
fn mark_all(s: &Session, id: &str, folder: &str, unmarked: &mut Vec<Unmarked>, refused: &mut Refusals) {
    let list = s.details(id, "files").pop().and_then(|e| e.blob).unwrap_or_default();
    if list.is_empty() {
        return;
    }
    unmarked.retain(|u| u.id != id);
    for (n, line) in String::from_utf8_lossy(&list).lines().enumerate() {
        let mut f = line.splitn(4, ' ');
        let (Some(size), Some(_), Some(prio), Some(path)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        if size == "-1" || prio == "0" {
            continue;
        }
        let at = match mark(folder, path) {
            Mark::Done => continue,
            Mark::NotThere => Instant::now(),
            Mark::Refused if refused.again(folder, 0) => Instant::now() + Duration::from_secs(2),
            Mark::Refused => continue,
        };
        unmarked.push(Unmarked { id: id.into(), file: n as u32, tries: 0, at });
    }
}

/// Single files that are complete, whether or not the rest ever will be. Not
/// too many at once: the messages wait meanwhile.
fn mark_some(s: &Session, folders: &HashMap<String, String>, unmarked: &mut Vec<Unmarked>, refused: &mut Refusals) {
    let now = Instant::now();
    let mut due: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    let mut room = 300;
    unmarked.retain(|u| {
        if u.at > now || room == 0 {
            return true;
        }
        room -= 1;
        due.entry(u.id.clone()).or_default().push((u.file, u.tries));
        false
    });
    for (id, files) in due {
        let Some(folder) = folders.get(&id) else { continue };
        let numbers: Vec<u32> = files.iter().map(|f| f.0).collect();
        for ((file, tries), path) in files.into_iter().zip(s.paths(&id, &numbers)) {
            // Not there: 2 seconds, then 4, and so on for about 8 minutes. Refused: a few times only.
            let again = match mark(folder, &path) {
                Mark::Done => false,
                Mark::NotThere => tries < 8,
                Mark::Refused => refused.again(folder, tries + 1),
            };
            if again {
                unmarked.push(Unmarked { id: id.clone(), file, tries: tries + 1, at: now + Duration::from_secs(2 << tries) });
            }
        }
    }
}

/// Feeds and their .torrents are read on threads of their own, so that
/// libtorrent never waits for a slow site.
struct Fetcher {
    jobs: mpsc::SyncSender<(u32, bool, String)>,
    done: mpsc::Receiver<(u32, Result<Vec<u8>, String>)>,
}

impl Fetcher {
    /// `allow`: test runs only, the one address of the home network that may be reached.
    fn new(allow: Option<std::net::Ipv4Addr>) -> Fetcher {
        let (jobs, rx) = mpsc::sync_channel::<(u32, bool, String)>(64);
        let (tx, done) = mpsc::channel();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for _ in 0..crate::feeds::AT_ONCE {
            let (rx, tx) = (rx.clone(), tx.clone());
            std::thread::spawn(move || loop {
                let next = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                let Ok((token, feed, url)) = next else { return };
                // Asked once per reading: the VPN can have changed meanwhile.
                let r = match wall::name_server() {
                    None => Err("novpn".to_string()),
                    Some(ns) => {
                        let own = crate::adapters::list().into_iter().flat_map(|a| a.ipv4).collect();
                        let resolve = move |n: &str| crate::dns::resolve(n, ns.server, ns.local, ns.if_index, &crate::view::Leaving::default());
                        let way = Way { via: Some((ns.local, ns.if_index)), resolve: Box::new(resolve), allow, own, trust: Trust::Windows };
                        if feed { fetch::feed(&url, &way) } else { fetch::torrent(&url, &way) }
                    }
                };
                if tx.send((token, r)).is_err() {
                    return;
                }
            });
        }
        Fetcher { jobs, done }
    }
}

pub fn run() -> i32 {
    if !in_box() {
        eprintln!("The worker only runs inside its box. Start `honryuu-engine run` instead.");
        return 2;
    }
    let (tx, rx) = mpsc::channel::<Option<ToWorker>>();
    std::thread::spawn(move || {
        let mut input = BufReader::new(std::io::stdin().lock());
        loop {
            match read_line(&mut input, MAX_LINE) {
                Ok(Some(l)) => {
                    let _ = tx.send(ToWorker::decode(&l));
                }
                // Input closed or broken: the supervisor is gone.
                _ => {
                    let _ = tx.send(Some(ToWorker::Quit));
                    return;
                }
            }
        }
    });

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    wall::start_lookups();
    send(&mut out, FromWorker::Ready(env!("CARGO_PKG_VERSION").into()));
    let mut ses: Option<Session> = None;

    let mut test_allow = None;
    let mut block = crate::blocklist::List::default();
    let mut fetcher: Option<Fetcher> = None;
    let mut folders: HashMap<String, String> = HashMap::new();
    let mut unmarked: Vec<Unmarked> = Vec::new();
    let mut refused = Refusals::default();
    let mut last_marks = Instant::now();
    let mut last_command = Instant::now();
    // Making a torrent reads and hashes for a while: in a thread of its own, one at a time.
    let (made_tx, made_rx) = mpsc::channel::<FromWorker>();
    let mut making: Option<(u32, Arc<AtomicBool>)> = None;
    loop {
        while let Ok(m) = made_rx.try_recv() {
            if let FromWorker::Made(t, _) = &m {
                if making.as_ref().is_some_and(|(mt, _)| mt == t) {
                    making = None;
                }
            }
            send(&mut out, m);
        }
        // Wait for libtorrent events (or a short nap before it has started).
        match &ses {
            Some(s) => {
                // More commands often follow at once.
                for ev in s.poll(if last_command.elapsed() < Duration::from_millis(200) { 3 } else { 100 }) {
                    if ev.kind == "file_done" {
                        // Only for us.
                        if let Some((id, Ok(file))) = ev.text.split_once(' ').map(|(id, n)| (id, n.parse::<u32>())) {
                            unmarked.push(Unmarked { id: id.into(), file, tries: 0, at: Instant::now() });
                        }
                        continue;
                    }
                    if ev.kind == "finished" {
                        if let Some(dir) = folders.get(&ev.text) {
                            mark_all(s, &ev.text, dir, &mut unmarked, &mut refused);
                        }
                    }
                    send(&mut out, FromWorker::Event { kind: ev.kind, text: ev.text, blob: ev.blob });
                }
                if last_marks.elapsed() >= Duration::from_secs(1) {
                    last_marks = Instant::now();
                    mark_some(s, &folders, &mut unmarked, &mut refused);
                }
                for drive in refused.new.drain(..) {
                    send(&mut out, FromWorker::Event { kind: "unmarked".into(), text: drive, blob: None });
                }
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
        if let Some(f) = &fetcher {
            while let Ok((token, r)) = f.done.try_recv() {
                send(&mut out, FromWorker::Fetched(token, r));
            }
        }
        loop {
            let cmd = match rx.try_recv() {
                Ok(Some(c)) => c,
                Ok(None) => {
                    send(&mut out, FromWorker::Error("unreadable command".into()));
                    continue;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => ToWorker::Quit,
            };
            last_command = Instant::now();
            match cmd {
                ToWorker::TestAllow(a) => test_allow = Some(a),
                ToWorker::Names(n) => wall::set_name_server(n.map(|(server, local, if_index)| NameServer { server, local, if_index })),
                ToWorker::Settings(text) => match &ses {
                    Some(s) => {
                        if let Err(e) = s.apply(&text) {
                            send(&mut out, FromWorker::Error(format!("settings: {e}")));
                        }
                    }
                    None => match Session::new(&text) {
                        Ok(s) => {
                            if !s.block_addresses(test_allow, &block) {
                                send(&mut out, FromWorker::Error("start: can't block home-network addresses".into()));
                                return 3;
                            }
                            ses = Some(s);
                            send(&mut out, FromWorker::Started);
                        }
                        Err(e) => send(&mut out, FromWorker::Error(format!("start: {e}"))),
                    },
                },
                ToWorker::Add { token, torrent, resume, save_path, flags, prio, names } => {
                    let r = match &ses {
                        Some(s) => s.add(&torrent, resume.as_deref(), &save_path, flags, &prio, &names),
                        None => Err("not started".into()),
                    };
                    added(&mut out, &mut folders, token, save_path, r);
                }
                ToWorker::AddMagnet { token, uri, save_path, flags } => {
                    let r = match &ses {
                        Some(s) => s.add_magnet(&uri, &save_path, flags),
                        None => Err("not started".into()),
                    };
                    added(&mut out, &mut folders, token, save_path, r);
                }
                ToWorker::Inspect { token, torrent } => send(&mut out, FromWorker::Inspected(token, wall::inspect(&torrent))),
                ToWorker::Details { id, what } => {
                    if let Some(s) = &ses {
                        for ev in s.details(&id, &what) {
                            send(&mut out, FromWorker::Event { kind: ev.kind, text: ev.text, blob: ev.blob });
                        }
                    }
                }
                ToWorker::Command { id, what, arg } => {
                    if let Some(s) = &ses {
                        s.command(&id, &what, arg);
                    }
                }
                ToWorker::Priorities { id, prio } => {
                    if let Some(s) = &ses {
                        s.set_priorities(&id, &prio);
                    }
                }
                ToWorker::Remove { id } => {
                    if let Some(s) = &ses {
                        s.remove(&id);
                    }
                    folders.remove(&id);
                }
                ToWorker::Pause => {
                    if let Some(s) = &ses {
                        s.pause()
                    }
                }
                ToWorker::Resume => {
                    if let Some(s) = &ses {
                        s.resume()
                    }
                }
                ToWorker::Reannounce => {
                    if let Some(s) = &ses {
                        s.reannounce()
                    }
                }
                ToWorker::SaveResume { only_if_needed } => {
                    if let Some(s) = &ses {
                        s.save_resume(only_if_needed)
                    }
                }
                ToWorker::Report => {
                    if let Some(s) = &ses {
                        s.report()
                    }
                }
                ToWorker::Read { token, origin, body } => {
                    let r = if body.len() > crate::search::ANSWER_BYTES {
                        Err("big".to_string())
                    } else {
                        crate::feedxml::parse_from(&body, Some(&origin)).map(|e| crate::feeds::encode(&e)).map_err(|e| format!("feed:{e}"))
                    };
                    send(&mut out, FromWorker::Fetched(token, r));
                }
                ToWorker::Fetch { token, feed, url } => {
                    let f = fetcher.get_or_insert_with(|| Fetcher::new(test_allow));
                    if f.jobs.try_send((token, feed, url)).is_err() {
                        send(&mut out, FromWorker::Fetched(token, Err("busy".into())));
                    }
                }
                ToWorker::ProbeRead(p) => send(&mut out, FromWorker::Probe(probe_read(&p))),
                ToWorker::ProbeWrite(p) => send(&mut out, FromWorker::Probe(probe_write(&p))),
                ToWorker::ProbeConnect(a) => send(&mut out, FromWorker::Probe(probe_connect(&a))),
                ToWorker::Make { token, path, trackers, web_seeds, private } => {
                    if making.is_some() {
                        send(&mut out, FromWorker::Made(token, Err("busy".into())));
                        continue;
                    }
                    let stop = Arc::new(AtomicBool::new(false));
                    making = Some((token, stop.clone()));
                    let tx = made_tx.clone();
                    std::thread::spawn(move || {
                        let mut last = Instant::now();
                        let r = wall::make_torrent_for(&path, &trackers, &web_seeds, private, |done, all| {
                            if last.elapsed() >= Duration::from_millis(250) || done == all {
                                last = Instant::now();
                                let _ = tx.send(FromWorker::Making(token, done, all));
                            }
                            !stop.load(Ordering::Relaxed)
                        });
                        let r = r.and_then(|b| if b.len() > crate::making::MOST_TORRENT { Err("too big".into()) } else { Ok(b) });
                        let _ = tx.send(FromWorker::Made(token, r));
                    });
                }
                ToWorker::BlockList(b) => {
                    let Some(l) = (if b.is_empty() { Some(Default::default()) } else { crate::blocklist::decode(&b) }) else {
                        send(&mut out, FromWorker::Error("block list: unreadable".into()));
                        continue;
                    };
                    block = l;
                    if let Some(s) = &ses {
                        if !s.block_addresses(test_allow, &block) {
                            send(&mut out, FromWorker::Error("block list: not taken".into()));
                        }
                    }
                }
                ToWorker::StopMaking(token) => {
                    if let Some((t, stop)) = &making {
                        if *t == token {
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                }
                ToWorker::Quit => {
                    // Stop libtorrent; the supervisor ends us anyway after a few seconds.
                    drop(ses.take());
                    return 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> (std::path::PathBuf, String) {
        let d = std::env::temp_dir().join(format!("honryuu-mark-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("film.mkv"), "x").unwrap();
        let s = d.to_string_lossy().into_owned();
        (d, s)
    }

    #[test]
    fn a_refused_mark_is_tried_again() {
        let (d, f) = folder("again");
        let mut calls = 0;
        // Windows says no the first time, then yes.
        let mut flaky = |s: &OsStr| {
            calls += 1;
            if calls == 1 { Err(std::io::ErrorKind::PermissionDenied.into()) } else { std::fs::write(s, "[ZoneTransfer]\r\nZoneId=3\r\n") }
        };
        assert_eq!(mark_with(&f, "film.mkv", &mut flaky), Mark::Refused);
        let mut r = Refusals::default();
        assert!(r.again(&f, 1));
        assert_eq!(mark_with(&f, "film.mkv", &mut flaky), Mark::Done);
        assert!(r.new.is_empty());
        assert!(std::fs::read_to_string(d.join("film.mkv:Zone.Identifier")).unwrap().contains("ZoneId=3"));
        // A mark that is there stays as it is.
        let mut never = |_: &OsStr| -> std::io::Result<()> { panic!("written over") };
        assert_eq!(mark_with(&f, "film.mkv", &mut never), Mark::Done);
        assert_eq!(mark_with(&f, "gone.mkv", &mut never), Mark::NotThere);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_drive_that_never_takes_it_is_said_once() {
        let (d, f) = folder("never");
        let mut no = |_: &OsStr| -> std::io::Result<()> { Err(std::io::ErrorKind::Unsupported.into()) };
        let mut r = Refusals::default();
        // One file: tried, then again three times, then it's given up and said.
        let mut tries = 0;
        let mut attempts = 1;
        while mark_with(&f, "film.mkv", &mut no) == Mark::Refused && r.again(&f, tries) {
            tries += 1;
            attempts += 1;
            assert!(attempts < 10, "it doesn't stop");
        }
        assert_eq!((attempts, r.new.len()), (4, 1));
        assert!(!r.new[0].contains("honryuu") && r.new[0].len() <= 3, "{}", r.new[0]);
        // A thousand more files on that drive: tried once each, and nothing more is said.
        for _ in 0..1000 {
            assert_eq!(mark_with(&f, "film.mkv", &mut no), Mark::Refused);
            assert!(!r.again(&f, 0));
        }
        assert_eq!(r.new.len(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }
}
