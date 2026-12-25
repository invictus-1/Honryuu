//! honryuu-testpeer: a test helper, not part of Honryuu.
//!
//! It plays "someone else on the internet" for the step 1 test. It runs on
//! the ordinary connection (it is not in the VPN's list) and connects to the
//! engine through the VPN's public address and forwarded port, the same way a
//! stranger would. It only ever uses dummy torrents made here from random data.
//! It doesn't listen (so no firewall question), and has DHT, local search and
//! router port opening off, so it announces itself nowhere.
//!
//!   honryuu-testpeer make-data <file> <MB>
//!   honryuu-testpeer make-torrent <file or folder> <out.torrent>
//!   honryuu-testpeer run <state folder> <endpoint file> [upload KB/s]
//!   honryuu-testpeer move-check <folder of make-old.py>
//!       moves the made-up torrents in and lets them finish, on this PC only.
//!   honryuu-testpeer limit-check <new folder> <how many>
//!       how many of them run at once? Offline: it opens no connection at all.
//!   honryuu-testpeer look-check <new folder>
//!       new torrents whose names are taken already: nothing may be written.
//!       And a magnet link, fetched from a second one on this PC (127.0.0.1).
//!   honryuu-testpeer chain-check <new folder> <honryuu-engine.exe> <adapter>
//!       the same with everything together: taken names, files two torrents
//!       have, files that are gone. <adapter>: the id of one that stays on this PC.
//!   honryuu-testpeer port-check <new folder> <honryuu-engine.exe> <adapter>
//!       a VPN that never answers when it's asked for a port: does the window hear back at
//!       once, and does closing wait? <adapter>: the id of one that stays on this PC.
//!   honryuu-testpeer caller-check <seconds>
//!       others call and hang up at once, while the ports open and close.
//!   honryuu-testpeer close-check <new folder> <honryuu-engine.exe> <how many>
//!       closes the real download part in its box, also frozen, also in a
//!       hurry. With a VPN that doesn't exist, so nothing is ever sent.
//!   honryuu-testpeer relocate-check <new folder> <honryuu-engine.exe> <folder on another drive> <adapter>
//!       moves and renames made-up torrents with the real download part in its
//!       box. <adapter>: "none", or the id of one. With one, each is also checked completely, read by the box itself.
//!   honryuu-testpeer reopen-check <new folder> <honryuu-engine.exe> <seconds>
//!       opens and closes the ports of the real download part in its box, again
//!       and again, on this PC only. It must still be there at the end.
//!   honryuu-testpeer feeds-check <new folder> <honryuu-engine.exe> <adapter or none>
//!       made-up nasty feeds on this PC (127.0.0.1): read by the box's own code,
//!       checked again, then the real download part in its box must refuse them.
//!   honryuu-testpeer layers-check <new folder> <data folder> <name> <.torrent> <magnet>...
//!       on this PC only (127.0.0.1): fetches each from a magnet link, restarts right after
//!       the metadata and again when complete, and writes every .torrent it saves into
//!       <new folder> to be looked at. Nothing may need its metadata twice.
//!   honryuu-testpeer files-check <new folder> <honryuu-engine.exe> <adapter>
//!       the real download part in its box, beside files that aren't its own: two torrents
//!       sharing a file through nested folders, two added at once, a zero-byte file, a hard
//!       link, a junction, a folder it can't read, a missing record. Nothing else may change.
//!   honryuu-testpeer pull-check <new folder> <honryuu-engine.exe> <folder on the test drive> <adapter> <flag folder>
//!       moves a torrent to a drive that is pulled out halfway (by an administrator helper
//!       watching <flag folder> for "detach" and "attach"), restarts without it and with it.
//!   honryuu-testpeer hangup-check <seconds>
//!       calls people on this PC (127.0.0.1) and hangs up in the same moment,
//!       with the strict handle checks of the box on. It must get to the end.
//!   honryuu-testpeer cycles <log file> <awake seconds> <sleep seconds>...
//!       put the PC to sleep and wake it again, once per <sleep seconds> given.
//!       Needs wake timers allowed in the power plan. Waits until nobody has
//!       used the PC for a minute. A file "<log file>.stop" ends it.
//!
//! In <state folder>: seed\*.torrent with their data in seed-data\ are shared
//! to the engine; fetch\*.torrent are downloaded from the engine again and
//! again, each time into a new fetch-data\round-N folder.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use honryuu::config::Config;
use honryuu::supervisor::{grant_box, queue, Supervisor};
use honryuu::store::Prefs;
use honryuu::view::{Act, Command, Leaving, Row, Shared};
use honryuu::wall::{make_torrent, Session};

#[path = "testpeer/feeds_check.rs"]
mod feeds_check;

fn make_data(path: &str, mb: u64) -> Result<(), String> {
    let mut f = fs::File::create(path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 20];
    for _ in 0..mb {
        honryuu::rand::fill(&mut buf);
        f.write_all(&buf).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn torrents_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().map(|x| x == "torrent").unwrap_or(false)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Both sides on this PC, over 127.0.0.1: does everything go on where the old
/// app stopped, under the right names, and only fetches what's missing?
fn move_check(old: &Path) -> Result<(), String> {
    let quiet = "enable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_utp=false\nenable_incoming_utp=false\nallow_multiple_connections_per_ip=true\nalert_mask=-1\n";
    let there = Session::new(&format!("listen_interfaces=127.0.0.1:0\n{quiet}"))?;
    let here = Session::new(&format!("listen_interfaces=\n{quiet}"))?;
    for t in torrents_in(&old.join("peer\\seed")) {
        there.add(&fs::read(&t).map_err(|e| e.to_string())?, None, &old.join("peer\\seed-data").to_string_lossy(), 2, &[], "")?;
    }
    let mut port = 0;
    while port == 0 {
        for e in there.poll(500) {
            if let ("listen_ok", Some(p)) = (e.kind.as_str(), e.text.strip_prefix("tcp 127.0.0.1 ")) {
                port = p.parse().unwrap_or(0);
            }
        }
    }
    let honryuu::moving::Found::List(list) = honryuu::moving::look(&old.join("qBittorrent"), |_, _| {}) else { return Err("nothing found".into()) };
    let mut mine = HashMap::new();
    let tops = honryuu::moving::tops(list.iter().flatten());
    for o in list.into_iter().filter_map(Result::ok).filter(|o| !o.torrent.is_empty() && honryuu::moving::places(o, &tops).is_ok()) {
        let mut names = o.names.clone();
        honryuu::moving::really_there(&o.prefs.folder, &mut names);
        match here.add(&o.torrent, Some(&o.resume), &o.prefs.folder.to_string_lossy(), 2, &o.prefs.prio, &names.join("\n")) {
            Ok(id) => drop(mine.insert(id, (o, None::<i64>, 0i64, false))),
            Err(e) => println!("{}: not taken: {e}", o.called),
        }
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(40) {
        here.report();
        there.poll(10);
        for e in here.poll(300) {
            let f: Vec<&str> = e.text.split(' ').collect();
            let Some((o, first, last, done)) = mine.get_mut(f[0]) else { continue };
            match e.kind.as_str() {
                "torrent" if f.len() > 18 => {
                    let got = f[18].parse().unwrap_or(0);
                    if first.is_none() {
                        println!("{}: was {} ppm, starts with {} ppm, state {}", o.called, o.ppm, f[2], f[1]);
                        *first = Some(got);
                        here.connect_peer(f[0], "127.0.0.1", port);
                    }
                    *last = got;
                }
                "finished" => {
                    *done = true;
                    here.command(f[0], "name", 0);
                }
                "torrent_error" | "file_error" | "tracker_error" => println!("{}: {}", o.called, e.kind),
                _ => {}
            }
        }
    }
    for (id, (o, first, last, done)) in &mine {
        let files: Vec<String> = here.details(id, "files").into_iter().filter_map(|e| e.blob).map(|b| String::from_utf8_lossy(&b).replace('\n', " / ")).collect();
        println!("{}: done {done}, fetched {} pieces, files {}", o.called, (last - first.unwrap_or(0)) as f64 / 262144.0, files.join(""));
    }
    Ok(())
}

/// Small files with random content, and a torrent for each.
fn make_many(data: &Path, torrents: &Path, n: usize) -> Result<(), String> {
    for d in [data, torrents] {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    for i in 0..n {
        let f = data.join(format!("made up {i:03}.bin"));
        let mut b = vec![0u8; 40_000];
        honryuu::rand::fill(&mut b);
        fs::write(&f, b).map_err(|e| e.to_string())?;
        fs::write(torrents.join(format!("t{i:03}.torrent")), make_torrent(&f.to_string_lossy(), 0)?).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The real settings of the queue, but nothing to connect with. Later 20 that wait are started
/// past the queue, in the same order as Honryuu does it.
fn limit_check(dir: &Path, n: usize) -> Result<(), String> {
    make_many(&dir.join("data"), &dir.join("torrents"), n)?;
    let offline = "listen_interfaces=\nenable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_utp=false\nenable_incoming_utp=false\nenable_outgoing_tcp=false\nenable_incoming_tcp=false\nalert_mask=64\n";
    let s = Session::new(&format!("{offline}{}", queue(&Config::default(), 0)))?;
    for t in torrents_in(&dir.join("torrents")) {
        s.add(&fs::read(&t).map_err(|e| e.to_string())?, None, &dir.join("data").to_string_lossy(), 0, &[], "")?;
    }
    let (mut running, mut whole) = (HashMap::new(), HashMap::new());
    let (start, mut most, mut said, mut since, mut past) = (Instant::now(), 0, usize::MAX, Instant::now(), false);
    while start.elapsed() < Duration::from_secs(900) && since.elapsed() < Duration::from_secs(120) {
        s.report();
        for e in s.poll(500) {
            let f: Vec<&str> = e.text.split(' ').collect();
            if e.kind == "torrent" && f.len() > 12 {
                whole.insert(f[0].to_string(), f[2] == "1000000");
                running.insert(f[0].to_string(), f[12] != "1");
            }
        }
        let now = running.values().filter(|r| **r).count();
        most = most.max(now);
        if !past && since.elapsed() > Duration::from_secs(80) {
            past = true;
            s.apply(&queue(&Config::default(), 20))?;
            let waits: Vec<&String> = running.iter().filter(|r| !*r.1).map(|r| r.0).take(20).collect();
            println!("{:4} s: {} started past the queue", start.elapsed().as_secs(), waits.iter().filter(|id| s.command(id, "flags", 2)).count());
            since = Instant::now();
        }
        if now != said {
            (said, since) = (now, Instant::now());
            println!("{:4} s: {now} run, {} of {n} checked and complete", start.elapsed().as_secs(), whole.values().filter(|w| **w).count());
        }
    }
    println!("most at once: {most}, at the end: {said}");
    Ok(())
}

const OFFLINE: &str = "listen_interfaces=\nenable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_utp=false\nenable_incoming_utp=false\nenable_outgoing_tcp=false\nenable_incoming_tcp=false\nalert_mask=64\n";

/// Every message about one torrent until `done` is content, or nothing for 15 seconds.
fn until(s: &Session, seen: &mut Vec<String>, mut done: impl FnMut(&[&str]) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        s.report();
        for e in s.poll(200) {
            let f: Vec<&str> = std::iter::once(e.kind.as_str()).chain(e.text.split(' ')).collect();
            seen.push(format!("{} {}", e.kind, f.get(1).unwrap_or(&"")));
            if done(&f) {
                return true;
            }
        }
    }
    false
}

fn look_check(dir: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let made = dir.join("made").join("t");
    fs::create_dir_all(&made).map_err(io)?;
    for (name, size) in [("a.bin", 50_000), ("b.bin", 70_000), ("empty.txt", 0)] {
        let mut b = vec![0u8; size];
        honryuu::rand::fill(&mut b);
        fs::write(made.join(name), b).map_err(io)?;
    }
    let torrent = make_torrent(&made.to_string_lossy(), 16384)?;
    let mut bad = 0;
    let mut check = |what: String, good: bool| {
        println!("{} {what}", if good { "ok  " } else { "BAD " });
        bad += !good as u32;
    };
    let s = Session::new(&format!("{OFFLINE}{}", queue(&Config::default(), 0)))?;
    for paused in [false, true] {
        for (case, a, b) in [("nothing there", None, None), ("other files there", Some(false), Some(false)), ("one right file", Some(true), None), ("all there", Some(true), Some(true))] {
            let to = dir.join(format!("{case}{paused}"));
            fs::create_dir_all(to.join("t")).map_err(io)?;
            for (name, right) in [("a.bin", a), ("b.bin", b)] {
                match right {
                    Some(true) => fs::copy(made.join(name), to.join("t").join(name)).map(|_| ()).map_err(io)?,
                    Some(false) => fs::write(to.join("t").join(name), "somebody else's").map_err(io)?,
                    None => {}
                }
            }
            let before = sums(&to);
            let id = s.add(&torrent, None, &to.to_string_lossy(), 8 + paused as u32, &[], "")?;
            let mut seen = Vec::new();
            let stopped = |f: &[&str]| f[0] == "torrent" && f[1] == id && matches!(f[2], "3" | "4" | "5") && f[13] == "1";
            let mut ready = until(&s, &mut seen, stopped);
            if paused && !ready {
                s.command(&id, "flags", 0);
                ready = until(&s, &mut seen, stopped);
            }
            let list = s.details(&id, "files").pop().and_then(|e| e.blob).unwrap_or_default();
            let list = String::from_utf8_lossy(&list).into_owned();
            let done: Vec<i64> = honryuu::view::parse_files(list.as_bytes(), 0, true).iter().filter(|f| f.size > 0).map(|f| f.done).collect();
            let right = match case { "one right file" => done[0] > 0 && done[1] < 70_000, "all there" => done == [50_000, 70_000], _ => done == [0, 0] };
            let mut after = sums(&to);
            after.retain(|k, _| before.contains_key(k) || !k.contains("empty"));
            check(format!("{case}, paused {paused}: stopped {ready}, has {done:?}"), ready && right && before == after);
            s.command(&id, "flags", 0);
            check("  then it starts".into(), until(&s, &mut seen, |f| f[0] == "torrent" && f[1] == id && f[13] == "0"));
            s.remove(&id);
            until(&s, &mut seen, |f| f[0] == "removed");
        }
    }
    // A magnet link with the older id of a torrent that has both.
    let here = |port: &str| format!("{}enable_outgoing_tcp=true\nenable_incoming_tcp=true\nallow_multiple_connections_per_ip=true\n", OFFLINE.replace("listen_interfaces=", &format!("listen_interfaces=127.0.0.1:{port}")).replace("enable_outgoing_tcp=false\n", "").replace("enable_incoming_tcp=false\n", ""));
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(io)?.port();
    let (giver, taker) = (Session::new(&here(&port.to_string()))?, Session::new(&here("0"))?);
    let full = giver.add(&torrent, None, &dir.join("made").to_string_lossy(), 2, &[], "")?;
    let mut seen = Vec::new();
    until(&giver, &mut seen, |f| f[0] == "torrent" && f[2] == "5");
    let v1 = v1_hash(&torrent).ok_or("no hash")?;
    let empty = dir.join("magnet");
    fs::create_dir_all(&empty).map_err(io)?;
    let id = taker.add_magnet(&format!("magnet:?xt=urn:btih:{v1}"), &empty.to_string_lossy(), 2)?;
    taker.connect_peer(&id, "127.0.0.1", port);
    seen.clear();
    let mut metadata = until(&taker, &mut seen, |f| f[0] == "metadata");
    metadata &= until(&taker, &mut seen, |f| f[0] == "torrent" && f[2] == "4") || true;
    std::thread::sleep(Duration::from_secs(3));
    let count = fs::read_dir(&empty).map_err(io)?.count();
    taker.command(&id, "torrent", 0);
    let file = until(&taker, &mut seen, |f| f[0] == "torrent_file");
    taker.remove(&id);
    let gone = until(&taker, &mut seen, |f| f[0] == "removed");
    let ids: std::collections::BTreeSet<&str> = seen.iter().filter_map(|l| l.split(' ').nth(1)).filter(|i| i.len() >= 40).collect();
    check(format!("magnet link: list {metadata}, .torrent {file}, removed {gone}, {} id, {count} files made, the id changes afterwards: {}", ids.len(), full != id), metadata && file && gone && ids.len() == 1 && count == 0);
    // Its files are known: it waits for the user's choice, paused and with every file left
    // out, as Honryuu adds it again. Nothing may be written, however often somebody calls.
    let chooser = Session::new(&here("0"))?;
    let chosen = dir.join("chosen");
    fs::create_dir_all(&chosen).map_err(io)?;
    let n = honryuu::moving::file_count(&torrent).unwrap_or(0);
    let id = chooser.add(&torrent, None, &chosen.to_string_lossy(), 1, &vec![0; n], "")?;
    seen.clear();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        chooser.connect_peer(&id, "127.0.0.1", port);
        until(&chooser, &mut seen, |_| start.elapsed() > Duration::from_secs(8));
    }
    let count = fs::read_dir(&chosen).map_err(io)?.count();
    check(format!("waiting for a choice: {count} files made in 8 seconds"), count == 0);
    // Chosen: the first file only.
    let mut prio = vec![0; n];
    prio[0] = 4;
    // As in Honryuu: first the files, then it may start.
    chooser.set_priorities(&id, &prio);
    chooser.command(&id, "flags", 0);
    chooser.connect_peer(&id, "127.0.0.1", port);
    let right = || fs::read(chosen.join("t").join("a.bin")).ok() == fs::read(made.join("a.bin")).ok();
    // Asked again: right after the choice it may not have wanted anybody yet.
    let got = until(&chooser, &mut seen, |f| {
        if f[0] == "torrent" && f[1] == id && f[4] == "0" {
            chooser.connect_peer(&id, "127.0.0.1", port);
        }
        right()
    });
    let a = right();
    let b = fs::metadata(chosen.join("t").join("b.bin")).map_or(0, |m| m.len());
    check(format!("then chosen: arrived {got}, the chosen file is right {a}, of the other one {b} bytes"), got && a && b < 70_000);
    chooser.remove(&id);
    println!("what it said: {:?}", seen.iter().filter_map(|l| l.split(' ').next()).collect::<std::collections::BTreeSet<_>>());
    if bad > 0 { Err(format!("{bad} bad")) } else { Ok(()) }
}

/// The older id of a .torrent.
fn v1_hash(torrent: &[u8]) -> Option<String> {
    let at = torrent.windows(6).position(|w| w == b"4:info")? + 6;
    fn end(b: &[u8], i: usize) -> Option<usize> {
        match *b.get(i)? {
            b'i' => Some(i + b[i..].iter().position(|c| *c == b'e')? + 1),
            b'd' | b'l' => {
                let mut i = i + 1;
                while *b.get(i)? != b'e' {
                    i = end(b, i)?;
                }
                Some(i + 1)
            }
            _ => {
                let colon = i + b[i..].iter().position(|c| *c == b':')?;
                Some(colon + 1 + std::str::from_utf8(&b[i..colon]).ok()?.parse::<usize>().ok()?)
            }
        }
    }
    let file = std::env::temp_dir().join(format!("honryuu-info-{}", std::process::id()));
    fs::write(&file, torrent.get(at..end(torrent, at)?)?).ok()?;
    let out = std::process::Command::new("certutil").arg("-hashfile").arg(&file).arg("SHA1").output().ok()?;
    let _ = fs::remove_file(&file);
    String::from_utf8_lossy(&out.stdout).lines().map(str::trim).find(|l| l.len() == 40 && l.bytes().all(|b| b.is_ascii_hexdigit())).map(String::from)
}

/// The other way round than `hangup_check`: others call us and hang up at once, while
/// our own ports close. The box's strict handle checks are on.
fn caller_check(seconds: u64) -> Result<(), String> {
    use windows_sys::Win32::System::Threading::{ProcessStrictHandleCheckPolicy, SetProcessMitigationPolicy};
    let strict: u32 = 3;
    if unsafe { SetProcessMitigationPolicy(ProcessStrictHandleCheckPolicy, &strict as *const _ as *const _, 4) } == 0 {
        return Err("the strict checks can't be switched on".into());
    }
    let free: Vec<u16> = (0..8).filter_map(|_| std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).ok()).map(|a| a.port()).collect();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    for port in free.clone() {
        for _ in 0..2 {
            let calls = calls.clone();
            std::thread::spawn(move || loop {
                let to = std::net::SocketAddr::from(([127, 0, 0, 1], port));
                match std::net::TcpStream::connect_timeout(&to, Duration::from_millis(20)) {
                    // Dropped at once.
                    Ok(_) => { calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            });
        }
    }
    let base = OFFLINE.replace("enable_incoming_tcp=false", "enable_incoming_tcp=true");
    let s = Session::new(&base)?;
    let all = free.iter().map(|p| format!("127.0.0.1:{p}")).collect::<Vec<_>>().join(",");
    let (start, mut rounds) = (Instant::now(), 0u32);
    while start.elapsed() < Duration::from_secs(seconds) {
        s.apply(&format!("listen_interfaces={all}\n"))?;
        std::thread::sleep(Duration::from_millis(60 + (rounds % 17) as u64));
        s.apply("listen_interfaces=\n")?;
        std::thread::sleep(Duration::from_millis(15));
        s.poll(1);
        rounds += 1;
    }
    let calls = calls.load(std::sync::atomic::Ordering::Relaxed);
    println!("still there after {rounds} rounds and {calls} calls");
    if calls < 500 { Err("hardly any call came through: that tests nothing".into()) } else { Ok(()) }
}

/// Freezes (or ends) the download part we started, and only that one.
fn our_worker() -> Option<u32> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of_val(&e) as u32;
        let (mut more, mut found) = (Process32FirstW(snap, &mut e), None);
        while more != 0 {
            if e.th32ParentProcessID == std::process::id() && honryuu::from_wide(e.szExeFile.as_ptr()).eq_ignore_ascii_case("honryuu-engine.exe") {
                found = Some(e.th32ProcessID);
            }
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
        found
    }
}

fn freeze(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SUSPEND_RESUME};
    #[link(name = "ntdll")]
    extern "system" {
        fn NtSuspendProcess(process: *mut core::ffi::c_void) -> i32;
    }
    unsafe {
        let p = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
        let ok = !p.is_null() && NtSuspendProcess(p) == 0;
        CloseHandle(p);
        ok
    }
}

fn close_check(dir: &Path, exe: &Path, n: usize) -> Result<(), String> {
    let home = dir.join("home");
    let mut cfg = Config { download_dir: dir.join("downloads"), natpmp: false, dht: false, ..Config::default() };
    (cfg.vpn.guid, cfg.vpn.friendly_name, cfg.vpn.description) = ("{00000000-0000-0000-0000-00000000dead}".into(), "No such VPN".into(), "Made up for a test".into());
    if honryuu::adapters::find(&cfg.vpn).is_some() {
        return Err("the made-up VPN fits a real adapter".into());
    }
    make_many(&cfg.download_dir, &home.join("torrents"), n)?;
    cfg.save(&home).map_err(|e| e.to_string())?;
    grant_box(&home, &cfg, exe)?;
    let order = || fs::read_to_string(home.join("order.txt")).unwrap_or_default();
    let mut bad = 0;
    let mut first_order = String::new();
    // What happens, in a hurry or not, and how long closing may take.
    let rounds: [(&str, bool, u64); 8] = [
        ("normal", false, 5000),
        ("normal", true, 2500),
        ("frozen", false, 7000),
        ("frozen", true, 2500),
        ("frozen, and its pipe is full", true, 2500),
        ("closed at once after the start", true, 2500),
        ("closing, then Windows shuts down", false, 2500),
        ("frozen and left alone", true, 2500),
    ];
    for (what, hurry, most) in rounds {
        let (tx, rx) = std::sync::mpsc::channel();
        let (view, leaving) = (Shared::default(), Leaving::default());
        let book = std::sync::Arc::new(std::sync::Mutex::new(honryuu::records::Records::open(&home)));
        let (home2, cfg2, exe2, view2, leaving2) = (home.clone(), cfg.clone(), exe.to_path_buf(), view.clone(), leaving.clone());
        let t = std::thread::spawn(move || {
            let mut s = Supervisor::new(home2, cfg2, exe2, false, None)?;
            s.connect(rx, view2, book, leaving2);
            Ok::<i32, String>(s.run())
        });
        // Without a VPN everything is paused, so nothing is checked on the disk yet:
        // "there" means that the download part has told us about it.
        let ready = || view.lock().unwrap().rows.values().filter(|r| r.size == 40_000 && r.has_files).count();
        let mut note = String::new();
        if what.starts_with("closed at once") {
            std::thread::sleep(Duration::from_millis(150));
        } else {
            let start = Instant::now();
            while ready() < n && start.elapsed() < Duration::from_secs(60) {
                std::thread::sleep(Duration::from_millis(50));
            }
            note = format!("{} of {n} there, ", ready());
            // Once, so that there is something to save.
            std::thread::sleep(Duration::from_secs(2));
            bad += (ready() < n) as i32;
        }
        let pid = our_worker();
        if what.starts_with("frozen") {
            let ok = pid.is_some_and(freeze);
            note += if ok { "frozen, " } else { "COULDN'T FREEZE IT, " };
            bad += !ok as i32;
        }
        if what.contains("pipe is full") {
            for _ in 0..4 {
                let (reply, _) = std::sync::mpsc::channel();
                let _ = tx.send(Command::Inspect { torrent: vec![b'd'; 3 << 20], reply });
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        if what.contains("left alone") {
            let start = Instant::now();
            while (our_worker() == pid || our_worker().is_none()) && start.elapsed() < Duration::from_secs(90) {
                std::thread::sleep(Duration::from_millis(200));
            }
            let new = our_worker().is_some_and(|p| Some(p) != pid);
            note += &format!("{} after {:.0} s, ", if new { "a new one" } else { "NO NEW ONE" }, start.elapsed().as_secs_f32());
            bad += !new as i32;
            std::thread::sleep(Duration::from_secs(3));
        }
        leaving.say(hurry);
        let _ = tx.send(Command::Quit);
        let mut start = Instant::now();
        if what.starts_with("closing, then") {
            std::thread::sleep(Duration::from_millis(100));
            leaving.say(true);
            start = Instant::now();
        }
        while !t.is_finished() && start.elapsed() < Duration::from_secs(40) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let took = start.elapsed().as_millis() as u64;
        std::thread::sleep(Duration::from_millis(300));
        let left = our_worker().is_some();
        if first_order.is_empty() {
            first_order = order();
        }
        let kept = order() == first_order && first_order.lines().count() == n;
        // Their progress, written down by the first round at the latest.
        let saved = torrents_in(&home.join("torrents")).iter().filter(|t| t.with_extension("resume").exists()).count();
        let half = fs::read_dir(home.join("torrents")).map_err(|e| e.to_string())?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "tmp")).count();
        let fine = t.is_finished() && took <= most && !left && kept && half == 0 && saved == n;
        bad += !fine as i32;
        println!(
            "{}: {what}{}: {note}closed in {took} ms (allowed {most}), download part {}, order {}, progress of {saved} saved, {half} half-written files",
            if fine { "ok" } else { "BAD" },
            if hurry { ", in a hurry" } else { "" },
            if left { "STILL THERE" } else { "gone" },
            if kept { "kept" } else { "LOST" },
        );
    }
    if bad > 0 { Err(format!("{bad} things went wrong")) } else { Ok(()) }
}

/// One running Honryuu without a window.
struct Running {
    tx: std::sync::mpsc::Sender<Command>,
    view: Shared,
    leaving: Leaving,
    t: std::thread::JoinHandle<Result<i32, String>>,
}

impl Running {
    fn start(home: &Path, cfg: &Config, exe: &Path) -> Running {
        let (tx, rx) = std::sync::mpsc::channel();
        let (view, leaving) = (Shared::default(), Leaving::default());
        let book = std::sync::Arc::new(std::sync::Mutex::new(honryuu::records::Records::open(home)));
        let (home, cfg, exe, v, l) = (home.to_path_buf(), cfg.clone(), exe.to_path_buf(), view.clone(), leaving.clone());
        let t = std::thread::spawn(move || {
            let mut s = Supervisor::new(home, cfg, exe, false, None)?;
            s.connect(rx, v, book, l);
            Ok(s.run())
        });
        Running { tx, view, leaving, t }
    }
    fn row(&self, id: &str) -> Row {
        self.view.lock().unwrap().rows.get(id).cloned().unwrap_or_default()
    }
    fn said(&self) -> String {
        self.view.lock().unwrap().notices.back().map(|n| n.text.clone()).unwrap_or_default()
    }
    fn until(&self, what: &str, most: u64, f: impl Fn(&Running) -> bool) -> Result<(), String> {
        let start = Instant::now();
        while !f(self) {
            if start.elapsed() > Duration::from_secs(most) {
                return Err(format!("{what}: didn't happen in {most} s. Last said: {}", self.said()));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
    fn end(self, hurry: bool) {
        self.leaving.say(hurry);
        let _ = self.tx.send(Command::Quit);
        let _ = self.t.join();
    }
}

fn sums(dir: &Path) -> std::collections::BTreeMap<String, u64> {
    use std::hash::{DefaultHasher, Hasher};
    let mut all = std::collections::BTreeMap::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if p.is_dir() {
            all.extend(sums(&p).into_iter().map(|(n, s)| (format!("{name}\\{n}"), s)));
        } else {
            let mut h = DefaultHasher::new();
            h.write(&fs::read(&p).unwrap_or_default());
            all.insert(name, h.finish());
        }
    }
    all
}

/// Windows ends whoever uses a closed handle in the box. libtorrent's own
/// threads must not trip over a port that is closed while they wait on it.
fn reopen_check(dir: &Path, exe: &Path, seconds: u64) -> Result<(), String> {
    use honryuu::proto::{read_line, FromWorker, ToWorker, MAX_LINE};
    let text = |e: std::io::Error| e.to_string();
    let home = dir.join("home");
    fs::create_dir_all(&home).map_err(text)?;
    let cfg = Config { download_dir: dir.join("downloads"), ..Config::default() };
    grant_box(&home, &cfg, exe)?;
    let nowhere = fs::OpenOptions::new().write(true).open("NUL").map_err(text)?;
    let mut b = honryuu::sandbox::spawn(exe, &cfg.download_dir, &honryuu::sandbox::ContainerSid::get()?, nowhere, honryuu::sandbox::mitigations())?;
    let (mut input, output) = (b.input.take().unwrap(), b.output.take().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut r = std::io::BufReader::new(output);
        while let Ok(Some(l)) = read_line(&mut r, MAX_LINE) {
            if let Some(FromWorker::Event { kind, text, .. }) = FromWorker::decode(&l) {
                let _ = tx.send((kind, text));
            }
        }
    });
    // Many at once: what goes wrong only does so in a tiny moment.
    const PORTS: u32 = 40;
    let all: Vec<String> = (2..2 + PORTS).map(|n| format!("127.0.0.{n}:0")).collect();
    let settings = |on: bool| {
        let at = if on { all.join(",") } else { String::new() };
        format!("listen_interfaces={at}\nenable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_tcp=false\nalert_mask=-1\n")
    };
    let (start, mut times) = (Instant::now(), 0u32);
    while start.elapsed() < Duration::from_secs(seconds) {
        let before = times;
        let _ = writeln!(input, "{}", ToWorker::Settings(settings(true)).encode()).and_then(|_| input.flush());
        // Wait until they're open, then close them at once.
        let until = Instant::now() + Duration::from_millis(1500);
        while times - before < PORTS {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok((k, t)) if k == "listen_ok" && t.starts_with("utp") => times += 1,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let _ = writeln!(input, "{}", ToWorker::Settings(settings(false)).encode()).and_then(|_| input.flush());
        if let Some(code) = b.wait(0) {
            return Err(format!("it ended with code {code:#010x} after ports were opened {times} times, {} s", start.elapsed().as_secs()));
        }
    }
    let _ = writeln!(input, "{}", ToWorker::Quit.encode());
    let end = b.wait(5000);
    println!("still there after ports were opened {times} times; then closed with code {end:?}");
    if times < 1000 || end != Some(0) { Err("not good".into()) } else { Ok(()) }
}

/// A connection that succeeds in the same moment everything is paused: its
/// socket is closed already when the good news arrives.
fn hangup_check(seconds: u64) -> Result<(), String> {
    use windows_sys::Win32::System::Threading::{ProcessStrictHandleCheckPolicy, SetProcessMitigationPolicy};
    let strict: u32 = 3; // end at a closed handle, and for good
    if unsafe { SetProcessMitigationPolicy(ProcessStrictHandleCheckPolicy, &strict as *const _ as *const _, 4) } == 0 {
        return Err("the strict checks can't be switched on".into());
    }
    let people = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = people.local_addr().map_err(|e| e.to_string())?.port();
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let heard = calls.clone();
    std::thread::spawn(move || people.incoming().for_each(|_| { heard.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }));
    let s = Session::new("listen_interfaces=127.0.0.1:0\nenable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_utp=false\nenable_incoming_utp=false\nallow_multiple_connections_per_ip=true\nconnection_speed=2000\nalert_mask=1\n")?;
    let (start, mut rounds) = (Instant::now(), 0u32);
    while start.elapsed() < Duration::from_secs(seconds) {
        let mut ids = Vec::new();
        for _ in 0..50 {
            let mut h = [0u8; 20];
            honryuu::rand::fill(&mut h);
            let h: String = h.iter().map(|b| format!("{b:02x}")).collect();
            let id = s.add_magnet(&format!("magnet:?xt=urn:btih:{h}"), ".", 2)?;
            s.connect_peer(&id, "127.0.0.1", port);
            ids.push(id);
        }
        // Pausing doesn't wait until the calls that came through are dealt with.
        // Taking a torrent out does, and would never meet this moment.
        let until = Instant::now() + Duration::from_millis(1100);
        while Instant::now() < until {
            s.pause();
            s.resume();
            std::thread::sleep(Duration::from_micros(300));
        }
        ids.iter().for_each(|i| { s.remove(i); });
        s.poll(1);
        rounds += 1;
        if rounds % 10 == 0 {
            println!("{rounds} rounds, {} calls came through", calls.load(std::sync::atomic::Ordering::Relaxed));
        }
    }
    if calls.load(std::sync::atomic::Ordering::Relaxed) < 100 { Err("hardly any call came through: that tests nothing".into()) } else { println!("still there after {rounds} rounds"); Ok(()) }
}

/// The real download part in its box, and a gateway that never answers (the adapter's own address, so nothing leaves
/// the PC): the window hears back at once all the time, it goes on without a port, and closing waits for nothing.
fn port_check(dir: &Path, exe: &Path, adapter: &str) -> Result<(), String> {
    let home = dir.join("home");
    fs::create_dir_all(home.join("torrents")).map_err(|e| e.to_string())?;
    let a = honryuu::adapters::list().into_iter().find(|a| a.guid.eq_ignore_ascii_case(adapter)).ok_or("that adapter isn't there")?;
    if !a.gateways.is_empty() {
        return Err("that adapter leads out of this PC: only one without a gateway".into());
    }
    let own = *a.ipv4.first().ok_or("that adapter has no address")?;
    let mut cfg = Config { download_dir: dir.join("downloads"), natpmp: true, natpmp_gateway: Some(own), dht: false, ..Config::default() };
    cfg.vpn = honryuu::adapters::Fingerprint::of(&a);
    cfg.save(&home).map_err(|e| e.to_string())?;
    grant_box(&home, &cfg, exe)?;
    // Asks like the window does, for a torrent nobody has: the longest time until it lets go of the question.
    let ask = |r: &Running| {
        let (tx, rx) = std::sync::mpsc::channel();
        let from = Instant::now();
        let _ = r.tx.send(Command::Files { id: "nobody".into(), reply: tx });
        let _ = rx.recv_timeout(Duration::from_secs(20));
        from.elapsed()
    };
    let light = |r: &Running| r.view.lock().unwrap().light.state;
    let r = Running::start(&home, &cfg, exe);
    r.until("the box is there", 60, |r| light(r) == "connecting")?;
    let (start, mut longest, mut n) = (Instant::now(), Duration::ZERO, 0);
    while light(&r) != "silent" {
        if start.elapsed() > Duration::from_secs(90) {
            return Err(format!("it doesn't go on without a port: {}", light(&r)));
        }
        longest = longest.max(ask(&r));
        n += 1;
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("on without a port after {:?}; {n} questions meanwhile, the slowest answer after {longest:?}", start.elapsed());
    if longest > Duration::from_secs(1) {
        return Err("the window had to wait".into());
    }
    r.end(false);
    for hurry in [false, true] {
        let r = Running::start(&home, &cfg, exe);
        r.until("the box is there", 60, |r| light(r) == "connecting")?;
        std::thread::sleep(Duration::from_millis(1500));
        let from = Instant::now();
        r.end(hurry);
        println!("closed in the middle of asking after {:?}{}", from.elapsed(), if hurry { ", in a hurry" } else { "" });
        if from.elapsed() > Duration::from_secs(4) {
            return Err("closing took too long".into());
        }
    }
    Ok(())
}

fn chain_check(dir: &Path, exe: &Path, adapter: &str) -> Result<(), String> {
    use honryuu::view::Source;
    let text = |e: std::io::Error| e.to_string();
    let (home, down, made) = (dir.join("home"), dir.join("downloads"), dir.join("made"));
    fs::create_dir_all(home.join("torrents")).map_err(text)?;
    for d in [down.join("t"), made.join("t"), dir.join("elsewhere")] {
        fs::create_dir_all(d).map_err(text)?;
    }
    make_data(&made.join("t\\a.bin").to_string_lossy(), 1)?;
    make_data(&made.join("t\\b.bin").to_string_lossy(), 2)?;
    make_data(&made.join("one.bin").to_string_lossy(), 2)?;
    let torrent = |p: &str, size| make_torrent(&made.join(p).to_string_lossy(), size);
    let (folder, one, twin) = (torrent("t", 0)?, torrent("one.bin", 16384)?, torrent("one.bin", 65536)?);
    fs::write(down.join("t\\a.bin"), "somebody else's").map_err(text)?;
    fs::write(down.join("t\\mine.txt"), "mine").map_err(text)?;
    fs::copy(made.join("one.bin"), down.join("one.bin")).map_err(text)?;
    let mut cfg = Config { download_dir: down.clone(), natpmp: false, manual_port: 41_998, dht: false, ..Config::default() };
    cfg.vpn = honryuu::adapters::list().iter().find(|a| a.guid.eq_ignore_ascii_case(adapter)).map(honryuu::adapters::Fingerprint::of).ok_or("that adapter isn't there")?;
    cfg.save(&home).map_err(text)?;
    grant_box(&home, &cfg, exe)?;
    let theirs = sums(&down);
    let add = |r: &Running, b: &[u8]| -> Result<String, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = r.tx.send(Command::Add { source: Source::Torrent(b.to_vec()), paused: false, in_order: false, prio: Vec::new(), choose: false, labels: Vec::new(), reply: tx });
        rx.recv_timeout(Duration::from_secs(20)).map_err(|e| e.to_string())?
    };
    let files = |r: &Running, i: &str| -> Vec<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = r.tx.send(Command::Files { id: i.into(), reply: tx });
        rx.recv_timeout(Duration::from_secs(5)).ok().and_then(Result::ok).unwrap_or_default().into_iter().map(|f| f.path).collect()
    };
    let r = Running::start(&home, &cfg, exe);
    let before_up = add(&r, &folder);
    r.until("it's up", 60, |r| r.view.lock().unwrap().light.state == "silent")?;
    let a = match before_up {
        Ok(a) => a,
        Err(e) => { println!("too early for the first one ({e}), again"); add(&r, &folder)? }
    };
    r.until("taken names get a place beside", 60, |r| files(r, &a).iter().any(|f| f.starts_with("t (2)\\")) && matches!(r.row(&a).state, "asking" | "downloading" | "queued"))?;
    println!("ok: {}", r.said());
    if sums(&down).into_iter().filter(|(n, _)| !n.starts_with("t (2)")).collect::<std::collections::BTreeMap<_, _>>() != theirs {
        return Err("the other files were changed".into());
    }
    let whole = |r: &Running, i: &str| r.row(i).ppm == 1_000_000 && matches!(r.row(i).state, "sharing" | "queued");
    let (b, c) = (add(&r, &one)?, add(&r, &twin)?);
    r.until("what's there already is used", 60, |r| whole(r, &b) && whole(r, &c))?;
    if fs::metadata(down.join("one (2).bin")).is_ok() || b == c {
        return Err("it got a second copy".into());
    }
    println!("ok: what's there already is used, by two torrents");
    let _ = r.tx.send(Command::Move { ids: vec![b.clone()], folder: dir.join("elsewhere") });
    r.until("a move is refused", 20, |r| r.said().contains("same files"))?;
    println!("ok: {}", r.said());
    let _ = r.tx.send(Command::Remove { ids: vec![c.clone(), a.clone()], files: true });
    r.until("both are removed", 20, |r| { let v = r.view.lock().unwrap(); !v.rows.contains_key(&a) && !v.rows.contains_key(&c) })?;
    std::thread::sleep(Duration::from_secs(6));
    if sums(&down) != theirs {
        return Err(format!("not only its own files went away: {:?}", sums(&down).keys()));
    }
    println!("ok: removed with their files, and nothing else is gone");
    r.end(false);
    fs::rename(down.join("one.bin"), dir.join("away.bin")).map_err(text)?;
    let r = Running::start(&home, &cfg, exe);
    r.until("missing files are noticed", 60, |r| r.view.lock().unwrap().light.state == "silent" && r.row(&b).state == "error")?;
    std::thread::sleep(Duration::from_secs(5));
    if down.join("one.bin").exists() {
        return Err("it made the missing file again".into());
    }
    let _ = r.tx.send(Command::Act { ids: vec![b.clone()], act: Act::Resume });
    r.until("Start says why not", 10, |r| r.said().contains("wasn't started"))?;
    fs::rename(dir.join("away.bin"), down.join("one.bin")).map_err(text)?;
    let _ = r.tx.send(Command::Act { ids: vec![b.clone()], act: Act::Resume });
    r.until("the files are back", 60, |r| whole(r, &b))?;
    println!("ok: missing files are noticed, and it goes on when they're back");
    fs::rename(down.join("one.bin"), dir.join("away.bin")).map_err(text)?;
    r.end(true);
    let r = Running::start(&home, &cfg, exe);
    r.until("missing again", 60, |r| r.view.lock().unwrap().light.state == "silent" && r.row(&b).state == "error")?;
    let _ = r.tx.send(Command::Act { ids: vec![b.clone()], act: Act::Recheck });
    r.until("starts from nothing", 60, |r| r.row(&b).ppm == 0 && matches!(r.row(&b).state, "asking" | "downloading" | "queued"))?;
    println!("ok: “Check its files again” starts it from nothing");
    r.end(false);
    Ok(())
}

fn relocate_check(dir: &Path, exe: &Path, other: &Path, adapter: &str) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let (home, down) = (dir.join("home"), dir.join("downloads"));
    fs::create_dir_all(down.join("Set\\sub")).map_err(text)?;
    fs::create_dir_all(home.join("torrents")).map_err(text)?;
    let path = |p: &str| down.join(p).to_string_lossy().into_owned();
    for (f, mb) in [("Set\\one.bin", 6), ("Set\\sub\\two.bin", 3), ("single.bin", 5), ("half.bin", 8), ("big.bin", 1500)] {
        make_data(&path(f), mb)?;
    }
    // Looked at once without any network, as if they had arrived long ago.
    let quiet = "listen_interfaces=\nenable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_utp=false\nenable_incoming_utp=false\nenable_outgoing_tcp=false\nenable_incoming_tcp=false\nalert_mask=-1\n";
    let s = Session::new(quiet)?;
    let mut ids = HashMap::new();
    for f in ["Set", "single.bin", "half.bin", "big.bin"] {
        let t = make_torrent(&path(f), 0)?;
        if f == "half.bin" {
            use std::io::{Seek, SeekFrom};
            let mut h = fs::OpenOptions::new().write(true).open(path(f)).map_err(text)?;
            h.seek(SeekFrom::Start(3 << 20)).and_then(|_| h.write_all(&vec![0; 2 << 20])).map_err(text)?;
        }
        let at = home.join("torrents").join(f.replace('.', "-")).with_extension("torrent");
        fs::write(&at, &t).map_err(text)?;
        Prefs { added: 1_700_000_000, finished: if f == "half.bin" { 0 } else { 1_700_000_100 }, folder: down.clone(), ..Prefs::default() }.save(&at);
        ids.insert(s.add(&t, None, &down.to_string_lossy(), 2, &[], "")?, at);
    }
    let start = Instant::now();
    while ids.values().any(|t| !t.with_extension("resume").exists()) {
        if start.elapsed() > Duration::from_secs(60) {
            return Err("they weren't checked in time".into());
        }
        s.report();
        for e in s.poll(200) {
            let f: Vec<&str> = e.text.split(' ').collect();
            // Looked at, whether complete or not.
            if e.kind == "torrent" && f.len() > 2 && matches!(f[1], "3" | "4" | "5") {
                s.command(f[0], "torrent", 0);
            }
            if let ("resume", Some(b)) = (e.kind.as_str(), e.blob) {
                fs::write(ids[&e.text].with_extension("resume"), b).map_err(text)?;
            }
        }
    }
    drop(s);
    let id = |n: &str| ids.iter().find(|(_, t)| t.file_stem().is_some_and(|s| s == n)).map(|(i, _)| i.clone()).unwrap();
    let (set, single, half, big) = (id("Set"), id("single-bin"), id("half-bin"), id("big-bin"));

    let mut cfg = Config { download_dir: down.clone(), natpmp: false, manual_port: 41_999, dht: false, ..Config::default() };
    let offline = adapter == "none";
    if offline {
        (cfg.vpn.guid, cfg.vpn.friendly_name, cfg.vpn.description) = ("{00000000-0000-0000-0000-00000000dead}".into(), "No such VPN".into(), "Made up for a test".into());
    } else {
        cfg.vpn = honryuu::adapters::list().iter().find(|a| a.guid.eq_ignore_ascii_case(adapter)).map(honryuu::adapters::Fingerprint::of).ok_or("that adapter isn't there")?;
    }
    cfg.save(&home).map_err(text)?;
    grant_box(&home, &cfg, exe)?;
    let before = sums(&down);
    let mut r = Running::start(&home, &cfg, exe);
    let rests = |r: &Running, i: &str| !matches!(r.row(i).state, "" | "checking" | "moving" | "error");
    r.until("starting", 60, |r| ids.keys().all(|i| rests(r, i) && r.row(i).has_files))?;
    let progress = r.row(&half).ppm;
    println!("started: {} there, half of one at {progress}", ids.len());
    let go = |r: &Running, i: &str, to: &Path| r.tx.send(Command::Move { ids: vec![i.to_string()], folder: to.to_path_buf() });
    // There, with all its pieces, and the box reads all of it again.
    let fine = |r: &Running, what: &str, i: &str, to: &Path, files: &[(&str, &str)]| -> Result<(), String> {
        let ppm = if i == half { progress } else { 1_000_000 };
        r.until(what, 120, |r| rests(r, i) && r.row(i).folder == to && r.row(i).ppm == ppm)?;
        for (now, was) in files {
            let f = sums(&to.join(now).parent().unwrap().to_path_buf());
            let name = Path::new(now).file_name().unwrap().to_string_lossy().into_owned();
            if f.get(&name) != before.get(*was) {
                return Err(format!("{what}: {now} isn't what it was"));
            }
        }
        // The box may write into each of its files there.
        for (now, _) in files {
            let out = std::process::Command::new("icacls").arg(to.join(now)).output().map_err(text)?;
            let out = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if !out.lines().any(|l| (l.contains("honryuu") || l.contains("s-1-15-2-")) && (l.contains("(m") || l.contains("w,") || l.contains("(f"))) {
                return Err(format!("{what}: the box has no right to {now}: {out}"));
            }
        }
        if offline {
            println!("ok: {what}");
            return Ok(());
        }
        let _ = r.tx.send(Command::Act { ids: vec![i.into()], act: Act::Recheck });
        // A small one is checked before anybody sees it. That it really
        // happens shows at the end, with a broken one.
        std::thread::sleep(Duration::from_secs(4));
        r.until(&format!("{what}: checked"), 120, |r| rests(r, i))?;
        if r.row(i).ppm != ppm {
            return Err(format!("{what}: after checking it's at {} and not {ppm}", r.row(i).ppm));
        }
        println!("ok: {what}");
        Ok(())
    };
    let (new, mixed) = (dir.join("new"), dir.join("mixed"));
    for d in [&new, &mixed] {
        fs::create_dir_all(d).map_err(text)?;
    }
    fs::write(mixed.join("something of mine.txt"), "mine").map_err(text)?;
    let set_files = [("Set\\one.bin", "Set\\one.bin"), ("Set\\sub\\two.bin", "Set\\sub\\two.bin")];

    let _ = go(&r, &set, &new);
    fine(&r, "a folder, to an empty one", &set, &new, &set_files)?;
    let _ = go(&r, &set, &mixed);
    fine(&r, "a folder, beside other things", &set, &mixed, &set_files)?;
    let _ = go(&r, &single, &mixed);
    fine(&r, "a file, beside other things", &single, &mixed, &[("single.bin", "single.bin")])?;
    let _ = go(&r, &half, &mixed);
    r.until("half of one is refused there", 20, |r| r.said().contains("isn't complete yet"))?;
    println!("ok: half of one is refused beside other things");
    let _ = go(&r, &half, &new);
    fine(&r, "half of one, to a folder of ours", &half, &new, &[("half.bin", "half.bin")])?;
    for (name, disk) in [("My set 水", "My set 水"), ("", "Set")] {
        let _ = r.tx.send(Command::Rename { id: set.clone(), name: name.into(), disk: true });
        r.until("new name on the disk", 60, |_| mixed.join(disk).join("sub\\two.bin").exists())?;
        fine(&r, &format!("a folder called {disk}"), &set, &mixed, &[(&format!("{disk}\\sub\\two.bin"), "Set\\sub\\two.bin")])?;
    }
    let _ = r.tx.send(Command::Rename { id: single.clone(), name: "better".into(), disk: true });
    r.until("new name of a file", 60, |_| mixed.join("better.bin").exists())?;
    fine(&r, "a file with another name", &single, &mixed, &[("better.bin", "single.bin")])?;

    fs::create_dir_all(other).map_err(text)?;
    let _ = r.tx.send(Command::Move { ids: vec![set.clone(), single.clone(), half.clone()], folder: other.into() });
    fine(&r, "a folder, to another drive", &set, other, &set_files)?;
    fine(&r, "a renamed file, to another drive", &single, other, &[("better.bin", "single.bin")])?;
    fine(&r, "half of one, to another drive", &half, other, &[("half.bin", "half.bin")])?;

    // Stopped in the middle, closed in the middle, cut off in the middle.
    let copying = |r: &Running| r.row(&big).state == "moving" && r.row(&big).ppm > 50_000;
    let nothing_left = || !sums(other).keys().any(|k| k.contains("big.bin"));
    let _ = go(&r, &big, other);
    r.until("copying", 60, copying)?;
    let _ = r.tx.send(Command::StopMoving);
    fine(&r, "stopped in the middle", &big, &down, &[("big.bin", "big.bin")])?;
    let mut bad = !nothing_left();
    for hurry in [false, true] {
        let _ = go(&r, &big, other);
        r.until("copying", 60, copying)?;
        let start = Instant::now();
        r.end(hurry);
        println!("closed in the middle{} in {} ms", if hurry { ", in a hurry," } else { "" }, start.elapsed().as_millis());
        // A real end takes the thread with it; here it may still be at it.
        std::thread::sleep(Duration::from_secs(15));
        r = Running::start(&home, &cfg, exe);
        r.until("starting again", 60, |r| ids.keys().all(|i| rests(r, i) && r.row(i).has_files))?;
        fine(&r, "closed in the middle", &big, &down, &[("big.bin", "big.bin")])?;
        bad |= !nothing_left();
    }
    let _ = go(&r, &big, other);
    fine(&r, "a big one, to another drive", &big, other, &[("big.bin", "big.bin")])?;
    r.end(false);
    r = Running::start(&home, &cfg, exe);
    r.until("starting again", 60, |r| ids.keys().all(|i| rests(r, i) && r.row(i).has_files))?;
    for i in ids.keys() {
        fine(&r, "still there after a new start", i, other, &[])?;
    }
    if !offline {
        fs::write(other.join("better.bin"), vec![7; 5 << 20]).map_err(text)?;
        let _ = r.tx.send(Command::Act { ids: vec![single.clone()], act: Act::Recheck });
        r.until("a broken one is noticed", 60, |r| rests(r, &single) && r.row(&single).ppm == 0)?;
        println!("ok: a broken one is noticed, so the checks are real");
    }
    r.end(false);
    let left = sums(&down).len() + sums(&new).len() + sums(&mixed).len() - 1;
    let notes = fs::read_dir(home.join("torrents")).map_err(text)?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "moving" || x == "tmp")).count();
    println!("left behind: {left} files, {notes} notes, half copies: {bad}. Empty folders gone: {}", !down.join("Set").exists() && !mixed.join("Set").exists());
    if left + notes > 0 || bad {
        return Err("something was left behind".into());
    }
    if std::env::var_os("HONRYUU_TP_CUTS").is_none() {
        return Ok(());
    }
    // Round 2, guest step 10: big.bin is on the other drive now. Back and forth, cut off at
    // other moments, and once with its original changed by one byte while it's copied.
    r = Running::start(&home, &cfg, exe);
    r.until("starting again", 120, |r| ids.keys().all(|i| rests(r, i) && r.row(i).has_files))?;
    let home_of = |r: &Running| r.row(&big).folder.clone();
    let mut cut_bad = 0;
    for (moment, hurry) in [("before copying", true), ("after copying, before the original goes", true), ("after copying, before the original goes", false), ("after copying, and the original changed", true)] {
        let from = home_of(&r);
        let to = if from == other { down.clone() } else { other.to_path_buf() };
        let original = from.join("big.bin");
        let _ = go(&r, &big, &to);
        if moment == "before copying" {
            r.until("moving", 30, |r| r.row(&big).state == "moving")?;
        } else {
            r.until("copied", 300, |r| r.row(&big).state != "moving" || r.row(&big).ppm >= 990_000)?;
        }
        r.end(hurry);
        std::thread::sleep(Duration::from_secs(15));
        if moment.ends_with("changed") {
            let both = original.exists() && to.join("big.bin").exists();
            if !both {
                // Closing, even in a hurry, undoes the move first. Only a power cut leaves both.
                println!("     not reached: closing undid the move before it ended, so there's no second copy to doubt");
                r = Running::start(&home, &cfg, exe);
                r.until("starting again", 120, |r| ids.keys().all(|i| rests(r, i) && r.row(i).has_files))?;
                continue;
            }
            let flipped = (|| -> std::io::Result<()> {
                use std::io::{Seek, SeekFrom};
                let mut f = fs::OpenOptions::new().write(true).open(&original)?;
                f.seek(SeekFrom::Start(7))?;
                f.write_all(&[0x5a])
            })();
            println!("     closed with both copies there: {both}; one byte of the original changed: {}", flipped.is_ok());
            r = Running::start(&home, &cfg, exe);
            r.until("starting again", 120, |r| ids.keys().all(|i| rests(r, i)))?;
            std::thread::sleep(Duration::from_secs(10));
            let kept = original.exists();
            let good = !both || flipped.is_err() || kept;
            println!("{} cut off {moment}: the changed original kept {kept}, the torrent in {} at {} ppm, said: {}", if good { "ok  " } else { "BAD " }, if home_of(&r) == other { "the other drive" } else { "the first folder" }, r.row(&big).ppm, r.said());
            cut_bad += !good as u32;
            continue;
        }
        r = Running::start(&home, &cfg, exe);
        r.until("starting again", 120, |r| ids.keys().all(|i| rests(r, i) && r.row(i).has_files))?;
        let now = home_of(&r);
        let there = now.join("big.bin");
        let good = there.exists() && fs::metadata(&there).map(|m| m.len()).ok() == before.get("big.bin").map(|_| 1500u64 << 20)
            && sums(&now).get("big.bin") == before.get("big.bin") && r.row(&big).ppm == 1_000_000;
        let stray = if now == other { down.join("big.bin") } else { other.join("big.bin") };
        println!("{} cut off {moment}{}: it's in {}, complete and unchanged {good}, a second copy left: {}", if good { "ok  " } else { "BAD " }, if hurry { " in a hurry" } else { "" }, if now == other { "the other drive" } else { "the first folder" }, stray.exists());
        cut_bad += !good as u32;
        let _ = original;
    }
    // One byte of the original changed while it's copied, the size the same.
    let from = home_of(&r);
    let to = if from == other { down.clone() } else { other.to_path_buf() };
    let original = from.join("big.bin");
    let _ = go(&r, &big, &to);
    r.until("copying", 60, |r| r.row(&big).state == "moving" && r.row(&big).ppm > 100_000)?;
    let changed = (|| -> std::io::Result<()> {
        use std::io::{Seek, SeekFrom};
        let mut f = fs::OpenOptions::new().write(true).open(&original)?;
        f.seek(SeekFrom::Start(7))?;
        f.write_all(&[0x5a])
    })();
    println!("     one byte of the original changed while copying: {}", changed.as_ref().map_or_else(|e| format!("couldn't ({e})"), |_| "done".into()));
    r.until("the move ends", 300, |r| r.row(&big).state != "moving")?;
    std::thread::sleep(Duration::from_secs(5));
    let kept = original.exists();
    println!("{} after a changed original: the original kept {kept}, the torrent now in {}, said: {}", if changed.is_err() || kept { "ok  " } else { "BAD " }, if home_of(&r) == other { "the other drive" } else { "the first folder" }, r.said());
    cut_bad += (changed.is_ok() && !kept) as u32;
    r.end(false);
    if cut_bad > 0 { Err(format!("{cut_bad} bad after cuts")) } else { Ok(()) }
}

/// Starts a test copy, presses Start on what has an error, and says how each one is after a minute.
fn resume_check(home: &Path, exe: &Path) -> Result<(), String> {
    let cfg = Config::load(home)?;
    let r = Running::start(home, &cfg, exe);
    r.until("up", 900, |r| { let v = r.view.lock().unwrap(); !v.rows.is_empty() && v.rows.values().all(|w| !matches!(w.state, "" | "checking" | "moving")) })?;
    let ids: Vec<String> = r.view.lock().unwrap().rows.keys().cloned().collect();
    for i in &ids {
        let w = r.row(i);
        println!("     at the start: {} at {} ppm, error {:?}", w.state, w.ppm, w.error);
        if std::env::var_os("HONRYUU_TP_PAUSE").is_some() {
            let _ = r.tx.send(Command::Act { ids: vec![i.clone()], act: Act::Pause });
        } else if w.state == "error" {
            let _ = r.tx.send(Command::Act { ids: vec![i.clone()], act: Act::Resume });
        }
    }
    std::thread::sleep(Duration::from_secs(std::env::var("HONRYUU_TP_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(60)));
    for i in &ids {
        let w = r.row(i);
        println!("     after Start and a minute: {} at {} ppm, error {:?}, said: {}", w.state, w.ppm, w.error, r.said());
    }
    r.end(false);
    Ok(())
}

/// Round 2, guest step 10: the drive a torrent is moved to is pulled out in the middle, and put
/// back after a restart. Nothing may be lost, and it's whole in one place in the end.
fn pull_check(dir: &Path, exe: &Path, other: &Path, adapter: &str, flags: &Path) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let (home, down) = (dir.join("home"), dir.join("downloads"));
    fs::create_dir_all(&down).map_err(text)?;
    fs::create_dir_all(home.join("torrents")).map_err(text)?;
    make_data(&down.join("pulled.bin").to_string_lossy(), std::env::var("HONRYUU_TP_PULL_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(700))?;
    let t = make_torrent(&down.join("pulled.bin").to_string_lossy(), 0)?;
    let at = home.join("torrents").join("pulled-bin.torrent");
    fs::write(&at, &t).map_err(text)?;
    Prefs { added: 1_700_000_000, finished: 1_700_000_100, folder: down.clone(), ..Prefs::default() }.save(&at);
    // Looked at once without any network, as if it had arrived long ago.
    let quiet = "listen_interfaces=\nenable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\nenable_outgoing_utp=false\nenable_incoming_utp=false\nenable_outgoing_tcp=false\nenable_incoming_tcp=false\nalert_mask=64\n";
    let s = Session::new(quiet)?;
    let id = s.add(&t, None, &down.to_string_lossy(), 2, &[], "")?;
    let start = Instant::now();
    while !at.with_extension("resume").exists() {
        if start.elapsed() > Duration::from_secs(120) {
            return Err("it wasn't checked in time".into());
        }
        s.report();
        for e in s.poll(200) {
            let f: Vec<&str> = e.text.split(' ').collect();
            if e.kind == "torrent" && f.len() > 2 && matches!(f[1], "3" | "4" | "5") {
                s.command(f[0], "torrent", 0);
            }
            if let ("resume", Some(b)) = (e.kind.as_str(), e.blob) {
                fs::write(at.with_extension("resume"), b).map_err(text)?;
            }
        }
    }
    drop(s);
    // A real drive: whoever runs this unplugs it and plugs it back in, when "pull-now" and "plug-in-now" appear.
    let root = other.ancestors().last().unwrap_or(other).to_path_buf();
    let real = std::env::var_os("HONRYUU_TP_REAL").is_some();
    let flag = |what: &str| -> Result<(), String> {
        if real {
            let (word, want) = if what == "detach" { ("pull-now", false) } else { ("plug-in-now", true) };
            fs::write(flags.join(word), "").map_err(text)?;
            println!("     waiting for the drive to be {}", if want { "plugged back in" } else { "pulled out" });
            let start = Instant::now();
            while root.exists() != want {
                if start.elapsed() > Duration::from_secs(1200) {
                    return Err(format!("nobody did {word}"));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            let _ = fs::rename(flags.join(word), flags.join(format!("{word}-done-{}", start.elapsed().as_secs())));
            if want { std::thread::sleep(Duration::from_secs(10)); }
            return Ok(());
        }
        fs::write(flags.join(what), "").map_err(text)?;
        let done = flags.join(format!("{what}-done"));
        let start = Instant::now();
        while !done.exists() {
            if start.elapsed() > Duration::from_secs(60) || flags.join("failed").exists() {
                return Err(format!("the helper didn't {what}"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::rename(&done, flags.join(format!("{what}-done-{}", start.elapsed().as_nanos())));
        Ok(())
    };
    let mut cfg = Config { download_dir: down.clone(), natpmp: false, manual_port: 41_996, dht: false, ..Config::default() };
    cfg.vpn = honryuu::adapters::list().iter().find(|a| a.guid.eq_ignore_ascii_case(adapter)).map(honryuu::adapters::Fingerprint::of).ok_or("that adapter isn't there")?;
    cfg.save(&home).map_err(text)?;
    fs::create_dir_all(other).map_err(text)?;
    grant_box(&home, &cfg, exe)?;
    let before = sums(&down);
    let rests = |r: &Running| !matches!(r.row(&id).state, "" | "checking" | "moving");
    let r = Running::start(&home, &cfg, exe);
    r.until("starting", 60, |r| rests(r) && r.row(&id).has_files)?;
    let _ = r.tx.send(Command::Move { ids: vec![id.clone()], folder: other.to_path_buf() });
    let pull_at: i64 = std::env::var("HONRYUU_TP_PULL_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(150_000);
    r.until("copying", 900, |r| r.row(&id).state == "moving" && r.row(&id).ppm >= pull_at)?;
    let at_ppm = r.row(&id).ppm;
    flag("detach")?;
    println!("     pulled out at {} %", at_ppm / 10_000);
    let ended = r.until("the move ends", 600, |r| r.row(&id).state != "moving");
    std::thread::sleep(Duration::from_secs(3));
    println!("     with the drive gone: move ended {}, state {}, error {:?}, said: {}", ended.is_ok(), r.row(&id).state, r.row(&id).error, r.said());
    let original_ok = sums(&down).get("pulled.bin") == before.get("pulled.bin");
    r.end(false);
    std::thread::sleep(Duration::from_secs(10));
    let r = Running::start(&home, &cfg, exe);
    let _ = r.until("restarted without the drive", 60, |r| rests(r));
    std::thread::sleep(Duration::from_secs(5));
    println!("     restarted without the drive: state {}, in {}, error {:?}, said: {}", r.row(&id).state, if r.row(&id).folder == down { "the first folder" } else { "the pulled drive" }, r.row(&id).error, r.said());
    r.end(false);
    flag("attach")?;
    std::thread::sleep(Duration::from_secs(3));
    let r = Running::start(&home, &cfg, exe);
    r.until("restarted with the drive back", 120, |r| rests(r))?;
    // As the notice says: the drive is back, so press Start.
    if r.row(&id).state == "error" {
        let _ = r.tx.send(Command::Act { ids: vec![id.clone()], act: Act::Resume });
        println!("     the drive is back, Start pressed");
    }
    let _ = r.until("whole again", 120, |r| rests(r) && r.row(&id).ppm == 1_000_000);
    std::thread::sleep(Duration::from_secs(5));
    let folder = r.row(&id).folder.clone();
    let whole = r.row(&id).ppm == 1_000_000 && sums(&folder).get("pulled.bin") == before.get("pulled.bin");
    let elsewhere = if folder == down { other.join("pulled.bin") } else { down.join("pulled.bin") };
    let notes = fs::read_dir(home.join("torrents")).map_err(text)?.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "moving" || x == "tmp")).count();
    println!("     with the drive back: in {}, complete and unchanged {whole}, a half copy left elsewhere {}, notes left {notes}", if folder == down { "the first folder" } else { "the test drive" }, elsewhere.exists());
    // If it's still in the first folder: once more, to the drive that's back.
    let again = if folder == other {
        whole
    } else {
        let _ = r.tx.send(Command::Move { ids: vec![id.clone()], folder: other.to_path_buf() });
        r.until("moved after all", 1800, |r| rests(r) && r.row(&id).folder == other && r.row(&id).ppm == 1_000_000).is_ok()
            && sums(other).get("pulled.bin") == before.get("pulled.bin") && !down.join("pulled.bin").exists()
    };
    println!("     moved there again once it was back: {again}");
    r.end(false);
    // A copy that couldn't be compared keeps its original: that's the rule, not a leftover.
    let kept = elsewhere.exists() && sums(elsewhere.parent().unwrap()).get("pulled.bin") == before.get("pulled.bin");
    println!("     the other copy, whole and kept because it couldn't be compared: {kept}");
    let good = original_ok && whole && (!elsewhere.exists() || kept) && notes == 0 && again;
    println!("{} drive pulled out halfway: the original untouched {original_ok}, whole in one place afterwards {whole}", if good { "ok  " } else { "BAD " });
    if good { Ok(()) } else { Err("not as it should be".into()) }
}

/// Round 2, guest step 9: every file that isn't Honryuu's stays as it was.
fn files_check(dir: &Path, exe: &Path, adapter: &str) -> Result<(), String> {
    use honryuu::view::Source;
    let text = |e: std::io::Error| e.to_string();
    let (home, down, made, outside) = (dir.join("home"), dir.join("downloads"), dir.join("made"), dir.join("outside"));
    for d in [home.join("torrents"), down.join("t"), down.join("notes"), down.join("z"), down.join("h"), down.join("locked"), outside.join("jdir")] {
        fs::create_dir_all(d).map_err(text)?;
    }
    for f in ["t\\a.bin", "t\\b.bin", "one\\same\\x.bin", "two\\same\\x.bin", "z\\zz.bin", "h\\hh.bin", "j\\jj.bin", "lk.bin"] {
        fs::create_dir_all(made.join(f).parent().unwrap()).map_err(text)?;
        make_data(&made.join(f).to_string_lossy(), 1)?;
    }
    fs::copy(made.join("t\\a.bin"), made.join("a.bin")).map_err(text)?;
    let torrent = |p: &str| make_torrent(&made.join(p).to_string_lossy(), 16384);
    let (t, a, same1, same2, z, hl, j, lk) = (torrent("t")?, torrent("a.bin")?, torrent("one\\same")?, torrent("two\\same")?, torrent("z")?, torrent("h")?, torrent("j")?, torrent("lk.bin")?);
    // What's there before: the torrent "t" complete, and things of somebody else's.
    for f in ["t\\a.bin", "t\\b.bin"] {
        fs::copy(made.join(f), down.join(f)).map_err(text)?;
    }
    fs::write(down.join("mine.txt"), "mine").map_err(text)?;
    fs::write(down.join("notes\\x.txt"), "notes").map_err(text)?;
    fs::write(down.join("z\\zz.bin"), "").map_err(text)?;
    make_data(&outside.join("keep.bin").to_string_lossy(), 1)?;
    fs::hard_link(outside.join("keep.bin"), down.join("h\\hh.bin")).map_err(text)?;
    make_data(&outside.join("jdir\\jj.bin").to_string_lossy(), 1)?;
    let junction = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(down.join("j")).arg(outside.join("jdir")).output().map_err(text)?;
    if !junction.status.success() {
        return Err("no junction".into());
    }
    fs::write(down.join("locked\\mine.txt"), "locked").map_err(text)?;
    fs::write(down.join("locked\\lk.bin"), "somebody else's, with the same name").map_err(text)?;
    let mut cfg = Config { download_dir: down.clone(), natpmp: false, manual_port: 41_997, dht: false, label_folders: vec!["t".into(), "locked".into()], ..Config::default() };
    cfg.vpn = honryuu::adapters::list().iter().find(|a| a.guid.eq_ignore_ascii_case(adapter)).map(honryuu::adapters::Fingerprint::of).ok_or("that adapter isn't there")?;
    cfg.save(&home).map_err(text)?;
    grant_box(&home, &cfg, exe)?;
    let deny = |on: bool| std::process::Command::new("icacls").arg(down.join("locked")).args(if on { ["/deny", "*S-1-1-0:(OI)(CI)(RX)"] } else { ["/remove:d", "*S-1-1-0"] }).output().map(|o| o.status.success()).unwrap_or(false);
    let others = |down: &Path| {
        let mut all = sums(down);
        all.retain(|k, _| !k.starts_with("t\\") && !k.contains(" (2)") && !k.starts_with("same"));
        all.extend(sums(&outside).into_iter().map(|(k, v)| (format!("outside\\{k}"), v)));
        all
    };
    let theirs = others(&down);
    println!("before: {} files that aren't Honryuu's (counted through the junction too)", theirs.len());
    if !deny(true) {
        return Err("couldn't lock the folder".into());
    }
    let mut bad = 0;
    let mut check = |what: &str, good: bool| {
        println!("{} {what}", if good { "ok  " } else { "BAD " });
        bad += !good as u32;
    };
    let add = |r: &Running, b: &[u8], labels: &[&str]| -> Result<String, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = r.tx.send(Command::Add { source: Source::Torrent(b.to_vec()), paused: false, in_order: false, prio: Vec::new(), choose: false, labels: labels.iter().map(|l| l.to_string()).collect(), reply: tx });
        rx.recv_timeout(Duration::from_secs(20)).map_err(|e| e.to_string())?
    };
    let files = |r: &Running, i: &str| -> Vec<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = r.tx.send(Command::Files { id: i.into(), reply: tx });
        rx.recv_timeout(Duration::from_secs(5)).ok().and_then(Result::ok).unwrap_or_default().into_iter().map(|f| f.path).collect()
    };
    let whole = |r: &Running, i: &str| r.row(i).ppm == 1_000_000 && matches!(r.row(i).state, "sharing" | "queued");
    let r = Running::start(&home, &cfg, exe);
    r.until("it's up", 60, |r| r.view.lock().unwrap().light.state == "silent")?;
    let ta = add(&r, &t, &[]).or_else(|_| add(&r, &t, &[]))?;
    r.until("the one that's there", 60, |r| whole(r, &ta))?;
    let tb = add(&r, &a, &["t"])?;
    check("nested folders: a torrent in a label folder inside the download folder uses the file that's there", r.until("shared", 60, |r| whole(r, &tb)).is_ok());
    // Two with the same name, added in the same moment.
    let (tx1, rx1) = std::sync::mpsc::channel();
    let (tx2, rx2) = std::sync::mpsc::channel();
    for (b, tx) in [(&same1, tx1), (&same2, tx2)] {
        let _ = r.tx.send(Command::Add { source: Source::Torrent(b.clone()), paused: false, in_order: false, prio: Vec::new(), choose: false, labels: Vec::new(), reply: tx });
    }
    let s1 = rx1.recv_timeout(Duration::from_secs(20)).map_err(|e| e.to_string())??;
    let s2 = rx2.recv_timeout(Duration::from_secs(20)).map_err(|e| e.to_string())??;
    std::thread::sleep(Duration::from_secs(5));
    let (f1, f2) = (files(&r, &s1), files(&r, &s2));
    check(&format!("two at once: {f1:?} and {f2:?}"), !f1.is_empty() && !f2.is_empty() && f1.iter().all(|f| !f2.contains(f)));
    for (name, b, labels) in [("a zero-byte file", &z, &[][..]), ("a hard link to a file elsewhere", &hl, &[][..]), ("a junction to a folder elsewhere", &j, &[][..]), ("a folder it can't read", &lk, &["locked"][..])] {
        let i = add(&r, b, labels);
        std::thread::sleep(Duration::from_secs(5));
        let (state, f) = i.as_ref().map(|i| (r.row(i).state.to_string(), files(&r, i))).unwrap_or_default();
        let why = i.as_ref().map(|i| r.row(i).error.clone()).unwrap_or_default();
        println!("     {name}: {} {state} {f:?}. Its error: {why:?}. Said: {}", if i.is_ok() { "added" } else { "refused" }, r.said());
    }
    let _ = r.tx.send(Command::Remove { ids: vec![ta.clone()], files: true });
    r.until("removed", 20, |r| !r.view.lock().unwrap().rows.contains_key(&ta))?;
    std::thread::sleep(Duration::from_secs(6));
    check(&format!("removed with its files: the shared one stays ({}), its own goes ({})", down.join("t\\a.bin").exists(), !down.join("t\\b.bin").exists()), down.join("t\\a.bin").exists() && !down.join("t\\b.bin").exists() && whole(&r, &tb));
    r.end(false);
    // Its record goes missing.
    let away = dir.join("records away");
    fs::create_dir_all(&away).map_err(text)?;
    let mut moved = 0;
    for e in fs::read_dir(home.join("torrents")).map_err(text)?.flatten() {
        if e.path().extension().is_some_and(|x| x == "resume") {
            fs::rename(e.path(), away.join(e.file_name())).map_err(text)?;
            moved += 1;
        }
    }
    let r = Running::start(&home, &cfg, exe);
    let back = r.until("records missing", 90, |r| whole(r, &tb));
    check(&format!("{moved} records missing: the shared file is found again"), back.is_ok());
    r.end(false);
    let unlocked = deny(false);
    let now = others(&down);
    let changed: Vec<_> = theirs.iter().filter(|(k, v)| now.get(*k) != Some(v)).map(|(k, _)| k.clone()).collect();
    check(&format!("nothing that isn't Honryuu's changed or went away (unlocked again: {unlocked}): {changed:?}"), changed.is_empty() && unlocked);
    check("the junction is still a junction, the hard link still one file", fs::symlink_metadata(down.join("j")).is_ok_and(|m| !m.is_dir() || m.file_type().is_symlink() || fs::read_link(down.join("j")).is_ok()) && fs::read(outside.join("keep.bin")).ok() == fs::read(down.join("h\\hh.bin")).ok());
    if bad > 0 { Err(format!("{bad} bad")) } else { Ok(()) }
}

/// Patch 0019: a v2-only magnet must not be saved as a .torrent before its piece layers are
/// all there, and once saved, a restart may not need the metadata again.
fn layers_check(dir: &Path, data: &Path, cases: &[String]) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    fs::create_dir_all(dir).map_err(io)?;
    let here = |port: &str| format!("{}enable_outgoing_tcp=true\nenable_incoming_tcp=true\nallow_multiple_connections_per_ip=true\n", OFFLINE.replace("listen_interfaces=", &format!("listen_interfaces=127.0.0.1:{port}")).replace("enable_outgoing_tcp=false\n", "").replace("enable_incoming_tcp=false\n", ""));
    // Every message until `done`, keeping the .torrent files it saves.
    let watch = |s: &Session, name: &str, secs: u64, saved: &mut Vec<Vec<u8>>, said: &mut Vec<String>, done: &mut dyn FnMut(&[&str]) -> bool| -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            s.report();
            for e in s.poll(200) {
                let f: Vec<&str> = std::iter::once(e.kind.as_str()).chain(e.text.split(' ')).collect();
                said.push(e.kind.clone());
                if e.kind == "torrent_file" {
                    if let Some(b) = &e.blob {
                        let at = dir.join(format!("{name}-{}.torrent", saved.len() + 1));
                        let _ = fs::write(at, b);
                        saved.push(b.clone());
                    }
                }
                if done(&f) {
                    return true;
                }
            }
        }
        false
    };
    let mut bad = 0;
    for case in cases.chunks(3) {
        let [name, torrent, magnet] = case else { return Err("give name, .torrent and magnet for each".into()) };
        let torrent = fs::read(torrent).map_err(io)?;
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(io)?.port();
        let giver = Session::new(&here(&port.to_string()))?;
        giver.add(&torrent, None, &data.to_string_lossy(), 2, &[], "")?;
        let (mut saved, mut said) = (Vec::new(), Vec::new());
        if !watch(&giver, "giver", 60, &mut Vec::new(), &mut said, &mut |f| f[0] == "torrent" && f[2] == "5") {
            return Err(format!("{name}: the giver doesn't have it all"));
        }
        let to = dir.join(format!("{name}-data"));
        fs::create_dir_all(&to).map_err(io)?;
        // 1. Restarted right after the metadata came.
        let taker = Session::new(&here("0"))?;
        let id = taker.add_magnet(magnet, &to.to_string_lossy(), 2)?;
        taker.connect_peer(&id, "127.0.0.1", port);
        said.clear();
        let mut asked = 0;
        let got = watch(&taker, name, 30, &mut saved, &mut said, &mut |f| {
            if f[0] == "torrent" && f.get(4) == Some(&"0") && asked < 50 {
                asked += 1;
                taker.connect_peer(&id, "127.0.0.1", port);
            }
            f[0] == "metadata"
        });
        taker.command(&id, "torrent", 0);
        watch(&taker, name, 1, &mut saved, &mut said, &mut |_| false);
        let early = saved.len();
        drop(taker);
        println!("{name}: metadata {got}, saved right after it: {early}");
        if !got {
            println!("  id {id}, it said: {:?}", said.iter().collect::<std::collections::BTreeSet<_>>());
        }
        // 2. Started again: from the saved .torrent if there is one, else from the link again.
        let taker = Session::new(&here("0"))?;
        let id = match saved.last() {
            Some(t) => taker.add(t, None, &to.to_string_lossy(), 2, &[], "")?,
            None => taker.add_magnet(magnet, &to.to_string_lossy(), 2)?,
        };
        taker.connect_peer(&id, "127.0.0.1", port);
        said.clear();
        // As Honryuu does after the metadata: every file chosen, then it may start.
        let all = || {
            taker.set_priorities(&id, &[4; 16]);
            taker.command(&id, "flags", 0);
        };
        if !saved.is_empty() {
            all();
        }
        let mut asked = 0;
        let whole = watch(&taker, name, 120, &mut saved, &mut said, &mut |f| {
            if f[0] == "metadata" {
                all();
            }
            if f[0] == "torrent" && f.get(1) == Some(&id.as_str()) && f.get(4) == Some(&"0") && asked < 50 {
                asked += 1;
                taker.connect_peer(&id, "127.0.0.1", port);
            }
            f[0] == "torrent" && f.get(1) == Some(&id.as_str()) && f[2] == "5"
        });
        let again = said.iter().filter(|k| *k == "metadata").count();
        taker.command(&id, "torrent", 0);
        watch(&taker, name, 20, &mut saved, &mut said, &mut |f| f[0] == "torrent_file");
        let last = saved.last().cloned();
        drop(taker);
        println!("{name}: complete {whole}, metadata asked for again: {again} (from the link again: {}), saved in all: {}", early == 0, saved.len());
        // 3. Started again from what was saved last: no metadata, and all of it is there.
        let Some(last) = last else {
            println!("BAD  {name}: nothing was saved");
            bad += 1;
            continue;
        };
        let taker = Session::new(&here("0"))?;
        let id = taker.add(&last, None, &to.to_string_lossy(), 2, &[], "")?;
        said.clear();
        let back = watch(&taker, name, 60, &mut Vec::new(), &mut said, &mut |f| f[0] == "torrent" && f.get(1) == Some(&id.as_str()) && f[2] == "5");
        let third = said.iter().filter(|k| *k == "metadata").count();
        let good = got && whole && back && third == 0 && (early > 0 || again <= 1) && (early == 0 || again == 0);
        println!("{} {name}: from the saved .torrent alone: complete {back}, metadata asked for: {third}", if good { "ok  " } else { "BAD " });
        bad += !good as u32;
        drop(taker);
        drop(giver);
    }
    if bad > 0 { Err(format!("{bad} bad")) } else { Ok(()) }
}

fn log_line(state: &Path, msg: &str) {
    let l = format!("{} {msg}", honryuu::log::stamp());
    println!("{l}");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(state.join("testpeer.log")) {
        let _ = writeln!(f, "{l}");
    }
}

fn run(state: &Path, endpoint_file: &Path, rate_kb: u64) -> Result<(), String> {
    let settings = format!(
        "listen_interfaces=\n\
         enable_upnp=false\nenable_natpmp=false\nenable_lsd=false\nenable_dht=false\n\
         enable_outgoing_utp=false\nenable_incoming_utp=false\n\
         anonymous_mode=true\nallow_multiple_connections_per_ip=true\n\
         min_reconnect_time=3\nmax_failcount=100000\npeer_connect_timeout=7\nhandshake_timeout=7\n\
         download_rate_limit=300000\nupload_rate_limit={}\nalert_mask={}\n",
        rate_kb * 1024,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40
    );
    let ses = Session::new(&settings)?;
    let seed_data = state.join("seed-data");
    for t in torrents_in(&state.join("seed")) {
        let b = fs::read(&t).map_err(|e| e.to_string())?;
        let id = ses.add(&b, None, &seed_data.to_string_lossy(), 2, &[], "")?;
        log_line(state, &format!("sharing {} ({})", &id[..8], t.file_name().unwrap().to_string_lossy()));
    }
    let fetch: Vec<(PathBuf, Vec<u8>)> = torrents_in(&state.join("fetch"))
        .into_iter()
        .filter_map(|t| fs::read(&t).ok().map(|b| (t, b)))
        .collect();
    let mut round = fs::read_dir(state.join("fetch-data")).map(|rd| rd.count()).unwrap_or(0) + 1;
    let mut fetch_ids: HashMap<String, (usize, Instant)> = HashMap::new();
    let start_round = |ses: &Session, round: usize, fetch_ids: &mut HashMap<String, (usize, Instant)>| {
        let dir = state.join("fetch-data").join(format!("round-{round}"));
        let _ = fs::create_dir_all(&dir);
        for (_, b) in &fetch {
            if let Ok(id) = ses.add(b, None, &dir.to_string_lossy(), 2, &[], "") {
                fetch_ids.insert(id, (round, Instant::now()));
            }
        }
    };
    if !fetch.is_empty() {
        start_round(&ses, round, &mut fetch_ids);
        log_line(state, &format!("download round {round} started"));
    }

    let mut last_connect = Instant::now() - Duration::from_secs(60);
    let mut last_log = Instant::now() - Duration::from_secs(60);
    let mut status: HashMap<String, Vec<String>> = HashMap::new();
    let mut endpoint_seen = String::new();
    loop {
        for ev in ses.poll(500) {
            if ev.kind == "finished" {
                if let Some((r, t0)) = fetch_ids.remove(&ev.text) {
                    log_line(state, &format!("download round {r} of {} finished in {:.0} s", &ev.text[..8], t0.elapsed().as_secs_f32()));
                    ses.remove(&ev.text);
                    if fetch_ids.is_empty() {
                        round += 1;
                        start_round(&ses, round, &mut fetch_ids);
                        log_line(state, &format!("download round {round} started"));
                    }
                }
            } else if ev.kind == "torrent" {
                let f: Vec<String> = ev.text.split(' ').map(String::from).collect();
                if f.len() >= 11 {
                    status.insert(f[0].clone(), f);
                }
            } else if ev.kind == "peer_end" {
                log_line(state, &format!("connection ended: {}", ev.text));
            } else if ev.kind == "torrent_error" || ev.kind == "file_error" {
                log_line(state, &format!("{}: {}", ev.kind, ev.text));
            }
        }
        if last_connect.elapsed() > Duration::from_secs(10) {
            last_connect = Instant::now();
            ses.report();
            // The engine's public address and port: read, used, never printed.
            if let Ok(ep) = fs::read_to_string(endpoint_file) {
                let ep = ep.trim().to_string();
                if ep != endpoint_seen {
                    log_line(state, "the engine's address or port changed; connecting there now");
                    endpoint_seen = ep.clone();
                }
                if let Some((ip, port)) = ep.rsplit_once(':') {
                    if let Ok(port) = port.parse::<u16>() {
                        for id in status.keys() {
                            ses.connect_peer(id, ip, port);
                        }
                    }
                }
            }
        }
        if last_log.elapsed() > Duration::from_secs(30) {
            last_log = Instant::now();
            let mut parts = Vec::new();
            let mut ids: Vec<&String> = status.keys().collect();
            ids.sort();
            for id in ids {
                let f = &status[id];
                let pct = f[2].parse::<f64>().unwrap_or(0.0) / 10000.0;
                let role = if fetch_ids.contains_key(id) { "fetch" } else { "share" };
                parts.push(format!(
                    "{role} {} {:.1}% peers={} down={}kB/s up={}kB/s uploaded={}MB",
                    &id[..8],
                    pct,
                    f[3],
                    f[5].parse::<i64>().unwrap_or(0) / 1024,
                    f[6].parse::<i64>().unwrap_or(0) / 1024,
                    f[9].parse::<i64>().unwrap_or(0) >> 20
                ));
            }
            log_line(state, &parts.join(" | "));
        }
    }
}

fn cycles(log_file: &str, awake_s: u64, sleeps: &[u64]) -> Result<(), String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, LUID};
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Power::{SetSuspendState, SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::System::Threading::{CreateWaitableTimerW, GetCurrentProcess, OpenProcessToken, SetWaitableTimer};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    let log = |m: &str| {
        let l = format!("{} {m}", honryuu::log::stamp());
        println!("{l}");
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log_file) {
            let _ = writeln!(f, "{l}");
        }
    };
    // 0 = no wake timer: the PC sleeps until somebody wakes it.
    if sleeps.is_empty() || sleeps.iter().any(|s| *s != 0 && !(30..=36000).contains(s)) {
        return Err("sleep seconds must be 0 or 30..36000".into());
    }
    let stop = PathBuf::from(format!("{log_file}.stop"));
    let idle_s = || unsafe {
        let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        GetLastInputInfo(&mut li);
        GetTickCount().wrapping_sub(li.dwTime) / 1000
    };
    unsafe {
        // Putting the PC to sleep needs this right switched on for this program.
        let mut tok: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 {
            return Err("can't open own token".into());
        }
        let mut luid = LUID { LowPart: 0, HighPart: 0 };
        LookupPrivilegeValueW(std::ptr::null(), honryuu::wide("SeShutdownPrivilege").as_ptr(), &mut luid);
        let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
        AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        let e = GetLastError();
        CloseHandle(tok);
        if e != 0 {
            return Err(format!("not allowed to put the PC to sleep ({e})"));
        }
        // While this runs, the PC only sleeps when we say so.
        SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);

        let timer = CreateWaitableTimerW(std::ptr::null(), 1, std::ptr::null());
        if timer.is_null() {
            return Err("can't make a timer".into());
        }
        for (i, secs) in sleeps.iter().enumerate() {
            let n = i + 1;
            let mut told = false;
            while idle_s() < 60 {
                if stop.exists() {
                    break;
                }
                if !told {
                    log(&format!("round {n}: waiting until nobody has used the PC for a minute"));
                    told = true;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            if stop.exists() {
                log("stopped on request");
                break;
            }
            if *secs != 0 {
            let due: i64 = -(*secs as i64) * 10_000_000; // relative, in 100 ns
            if SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 1) == 0 {
                return Err(format!("can't set a wake timer: {}", std::io::Error::last_os_error()));
            }
            // ERROR_NOT_SUPPORTED here would mean the PC can't wake by timer.
            if GetLastError() == 50 {
                return Err("this PC can't wake itself by timer".into());
            }
            }
            log(&format!("round {n} of {}: sleeping for {secs} s", sleeps.len()));
            let before = honryuu::power::asleep_ms();
            if !SetSuspendState(false, false, false) {
                return Err(format!("Windows refused to sleep: {}", std::io::Error::last_os_error()));
            }
            // The call can come back just before the PC really sleeps.
            for _ in 0..30 {
                if honryuu::power::asleep_ms() > before + 2000 {
                    break;
                }
                std::thread::sleep(Duration::from_secs(1));
            }
            let slept = (honryuu::power::asleep_ms() - before) / 1000;
            log(&format!("round {n}: awake, really slept {slept} s"));
            if slept < 5 {
                return Err("the PC didn't really sleep; stopping".into());
            }
            std::thread::sleep(Duration::from_secs(awake_s));
        }
        CloseHandle(timer);
        SetThreadExecutionState(ES_CONTINUOUS);
    }
    log("all rounds done");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("make-data") if args.len() == 3 => make_data(&args[1], args[2].parse().unwrap_or(1)),
        Some("make-torrent") if args.len() == 3 => {
            make_torrent(&args[1], 0).and_then(|b| fs::write(&args[2], b).map_err(|e| e.to_string()))
        }
        // Takes a port the way another program might, so the engine can't have it.
        Some("squat") if args.len() == 3 => {
            let (port, secs) = (args[1].parse::<u16>().unwrap_or(0), args[2].parse::<u64>().unwrap_or(60));
            match std::net::UdpSocket::bind(("0.0.0.0", port)) {
                Ok(_s) => {
                    println!("holding UDP port {port} for {secs} s");
                    std::thread::sleep(Duration::from_secs(secs));
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            }
        }
        // Leaks on purpose, outside the VPN, to prove the checker sees it:
        // a name lookup through Windows, a torrent greeting and a DHT question,
        // all to example.com (made for tests).
        Some("leak") if args.len() == 2 => {
            use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
            println!("process {}", std::process::id());
            let _ = (args[1].as_str(), 80).to_socket_addrs();
            let to: Vec<_> = ("example.com", 80).to_socket_addrs().map(|a| a.filter(|a| a.is_ipv4()).collect()).unwrap_or_default();
            if let Some(a) = to.first() {
                if let Ok(mut s) = TcpStream::connect_timeout(a, Duration::from_secs(5)) {
                    let mut hello = b"\x13BitTorrent protocol".to_vec();
                    hello.extend_from_slice(&[0u8; 48]);
                    println!("tcp sent: {}", s.write_all(&hello).is_ok());
                }
                if let Ok(u) = UdpSocket::bind("0.0.0.0:0") {
                    let ask = b"d1:ad2:id20:honryuu-leak-test-00e1:q4:ping1:t2:aa1:y1:qe";
                    println!("udp sent: {}", u.send_to(ask, (a.ip(), 6881)).is_ok());
                }
            }
            std::thread::sleep(Duration::from_secs(1));
            Ok(())
        }
        Some("cycles") if args.len() >= 4 => {
            let v: Vec<u64> = args[2..].iter().map(|x| x.parse().unwrap_or(0)).collect();
            cycles(&args[1], v[0], &v[1..])
        }
        Some("limit-check") if args.len() == 3 => limit_check(Path::new(&args[1]), args[2].parse().unwrap_or(55)),
        Some("look-check") if args.len() == 2 => look_check(Path::new(&args[1])),
        Some("chain-check") if args.len() == 4 => chain_check(Path::new(&args[1]), Path::new(&args[2]), &args[3]),
        Some("port-check") if args.len() == 4 => port_check(Path::new(&args[1]), Path::new(&args[2]), &args[3]),
        Some("caller-check") if args.len() == 2 => caller_check(args[1].parse().unwrap_or(60)),
        Some("close-check") if args.len() == 4 => close_check(Path::new(&args[1]), Path::new(&args[2]), args[3].parse().unwrap_or(40)),
        Some("relocate-check") if args.len() == 5 => relocate_check(Path::new(&args[1]), Path::new(&args[2]), Path::new(&args[3]), &args[4]),
        Some("reopen-check") if args.len() == 4 => reopen_check(Path::new(&args[1]), Path::new(&args[2]), args[3].parse().unwrap_or(60)),
        Some("feeds-check") if args.len() == 4 => feeds_check::feeds_check(Path::new(&args[1]), Path::new(&args[2]), &args[3]),
        Some("resume-check") if args.len() == 3 => resume_check(Path::new(&args[1]), Path::new(&args[2])),
        Some("pull-check") if args.len() == 6 => pull_check(Path::new(&args[1]), Path::new(&args[2]), Path::new(&args[3]), &args[4], Path::new(&args[5])),
        Some("files-check") if args.len() == 4 => files_check(Path::new(&args[1]), Path::new(&args[2]), &args[3]),
        Some("layers-check") if args.len() >= 6 => layers_check(Path::new(&args[1]), Path::new(&args[2]), &args[3..]),
        Some("hangup-check") if args.len() == 2 => hangup_check(args[1].parse().unwrap_or(60)),
        Some("move-check") if args.len() == 2 => move_check(Path::new(&args[1])),
        Some("run") if args.len() >= 3 => run(Path::new(&args[1]), Path::new(&args[2]), args.get(3).and_then(|x| x.parse().ok()).unwrap_or(0)),
        _ => Err("usage: honryuu-testpeer make-data <file> <MB> | make-torrent <path> <out.torrent> | run <state> <endpoint file> [KB/s]".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
