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

use honryuu::wall::{make_torrent, Session};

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
        let id = ses.add(&b, None, &seed_data.to_string_lossy(), 2, &[])?;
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
            if let Ok(id) = ses.add(b, None, &dir.to_string_lossy(), 2, &[]) {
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
        Some("run") if args.len() >= 3 => run(Path::new(&args[1]), Path::new(&args[2]), args.get(3).and_then(|x| x.parse().ok()).unwrap_or(0)),
        _ => Err("usage: honryuu-testpeer make-data <file> <MB> | make-torrent <path> <out.torrent> | run <state> <endpoint file> [KB/s]".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
