//! The worker: libtorrent inside the box. It reads commands on its own input
//! pipe and writes events on its output pipe. It refuses to run outside the box.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Write};
use std::path::{Component, Path};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenIsAppContainer, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::proto::{read_line, FromWorker, ToWorker, MAX_LINE};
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

/// Tells Windows that a file came from the internet, as a browser does, so
/// that its own checks work when somebody opens it. False: it isn't there.
fn mark(folder: &str, path: &str) -> bool {
    let rel = Path::new(path);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return true;
    }
    let file = Path::new(folder).join(rel);
    if !file.is_file() {
        return false;
    }
    let mut stream = file.into_os_string();
    stream.push(":Zone.Identifier");
    if std::fs::metadata(&stream).is_err() {
        let _ = std::fs::write(&stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    true
}

/// A complete file that isn't marked yet. Its last piece may still be on the
/// way to the disk, or it's being renamed, so it's tried a few times.
struct Unmarked {
    id: String,
    file: u32,
    tries: u32,
    at: Instant,
}

/// All files of a torrent that just finished.
fn mark_all(s: &Session, id: &str, folder: &str, unmarked: &mut Vec<Unmarked>) {
    let list = s.details(id, "files").pop().and_then(|e| e.blob).unwrap_or_default();
    if list.is_empty() {
        return;
    }
    unmarked.retain(|u| u.id != id);
    for (n, line) in String::from_utf8_lossy(&list).lines().enumerate() {
        let mut f = line.splitn(4, ' ');
        let (Some(size), Some(_), Some(prio), Some(path)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        if size != "-1" && prio != "0" && !mark(folder, path) {
            unmarked.push(Unmarked { id: id.into(), file: n as u32, tries: 0, at: Instant::now() });
        }
    }
}

/// Single files that are complete, whether or not the rest ever will be. Not
/// too many at once: the messages wait meanwhile.
fn mark_some(s: &Session, folders: &HashMap<String, String>, unmarked: &mut Vec<Unmarked>) {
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
            // 2 seconds, then 4, and so on for about 8 minutes.
            if !mark(folder, &path) && tries < 8 {
                unmarked.push(Unmarked { id: id.clone(), file, tries: tries + 1, at: now + Duration::from_secs(2 << tries) });
            }
        }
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
    send(&mut out, FromWorker::Ready);
    let mut ses: Option<Session> = None;

    let mut test_allow = None;
    let mut folders: HashMap<String, String> = HashMap::new();
    let mut unmarked: Vec<Unmarked> = Vec::new();
    let mut last_marks = Instant::now();
    let mut last_command = Instant::now();
    loop {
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
                            mark_all(s, &ev.text, dir, &mut unmarked);
                        }
                    }
                    send(&mut out, FromWorker::Event { kind: ev.kind, text: ev.text, blob: ev.blob });
                }
                if last_marks.elapsed() >= Duration::from_secs(1) {
                    last_marks = Instant::now();
                    mark_some(s, &folders, &mut unmarked);
                }
            }
            None => std::thread::sleep(Duration::from_millis(50)),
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
                            if !s.block_special_addresses(test_allow) {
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
                ToWorker::ProbeRead(p) => send(&mut out, FromWorker::Probe(probe_read(&p))),
                ToWorker::ProbeWrite(p) => send(&mut out, FromWorker::Probe(probe_write(&p))),
                ToWorker::ProbeConnect(a) => send(&mut out, FromWorker::Probe(probe_connect(&a))),
                ToWorker::Quit => {
                    // Stop libtorrent; the supervisor ends us anyway after a few seconds.
                    drop(ses.take());
                    return 0;
                }
            }
        }
    }
}
