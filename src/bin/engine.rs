//! honryuu-engine: the download part of Honryuu, without a window.
//!
//! In a version people get it can only be the boxed worker. The rest is for
//! tests ("--features testing"): it prints and logs names of VPNs and torrents.
//!
//!   honryuu-engine adapters            list network adapters (VPNs first)
//!   honryuu-engine choose <n> <folder> choose VPN number n and the download folder
//!   honryuu-engine run [--test-endpoint]   run (supervisor + boxed worker)
//!   honryuu-engine box-test            show what the box lets the worker do
//!   honryuu-engine port-test [port]    can others reach us? (no libtorrent, no box)
//!   honryuu-engine stop                ask a running engine to stop
//!
//! --home <folder> picks where settings, torrents and logs live
//! (default: %LOCALAPPDATA%\Honryuu).

use std::path::PathBuf;

use honryuu::adapters::{self, Fingerprint};
use honryuu::config::Config;
use honryuu::sandbox;
use honryuu::supervisor::{self, grant_box, Supervisor};

fn home(args: &mut Vec<String>) -> PathBuf {
    if let Some(i) = args.iter().position(|a| a == "--home") {
        if i + 1 < args.len() {
            let h = PathBuf::from(args.remove(i + 1));
            args.remove(i);
            return h;
        }
    }
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into())).join("Honryuu")
}

fn flag(args: &mut Vec<String>, name: &str) -> bool {
    if let Some(i) = args.iter().position(|a| a == name) {
        args.remove(i);
        true
    } else {
        false
    }
}

fn ordered() -> Vec<adapters::Adapter> {
    let mut all = adapters::list();
    all.retain(|a| a.if_type != 24); // loopback
    all.sort_by_key(|a| (!a.is_vpn(), !a.up));
    all
}

/// Finds out whether strangers can reach us through the VPN's port at all,
/// without libtorrent and without the box. Listens for 40 seconds on the VPN
/// address only and closes every connection at once.
fn port_test(home: &std::path::Path, local: u16) -> i32 {
    use honryuu::natpmp::{map, public_address, vpn_udp_socket, Proto};
    let Ok(cfg) = Config::load(home) else { return 1 };
    let Some(a) = adapters::find(&cfg.vpn).filter(|a| a.up && !a.ipv4.is_empty()) else {
        eprintln!("no VPN");
        return 1;
    };
    let gw = cfg.natpmp_gateway.unwrap_or(std::net::Ipv4Addr::new(10, 2, 0, 1));
    let never = honryuu::view::Leaving::default();
    let r = vpn_udp_socket(a.ipv4[0], a.if_index)
        .map_err(|e| e.to_string())
        .and_then(|s| {
            let u = map(&s, gw, Proto::Udp, local, &never).map_err(|e| e.to_string())?;
            let t = map(&s, gw, Proto::Tcp, local, &never).map_err(|e| e.to_string())?;
            let ip = public_address(&s, gw, &never).map_err(|e| e.to_string())?;
            let _ = std::fs::write(home.join("test-endpoint.txt"), format!("{ip}:{}", t.public_port));
            println!("private port in the answer: UDP {}, TCP {}; public UDP {}, TCP {}", u.private_port, t.private_port, u.public_port, t.public_port);
            Ok(if local == 0 { t.public_port } else { local })
        });
    let port = match r {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let l = match std::net::TcpListener::bind((a.ipv4[0], port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("can't listen: {e}");
            return 1;
        }
    };
    let _ = l.set_nonblocking(true);
    let Ok(u) = std::net::UdpSocket::bind((a.ipv4[0], port)) else {
        eprintln!("can't listen on UDP");
        return 1;
    };
    let _ = u.set_nonblocking(true);
    let (mut udp_test, mut udp_other) = (0, 0);
    println!("listening on the VPN, port {port}, TCP and UDP, without the box");
    let t0 = std::time::Instant::now();
    let mut n = 0;
    while t0.elapsed().as_secs() < 40 {
        if let Ok((_, from)) = l.accept() {
            n += 1;
            // What kind of sender, never the address itself.
            let kind = match from.ip() {
                std::net::IpAddr::V4(v) if v == gw => "the VPN's own gateway",
                std::net::IpAddr::V4(v) if v.is_private() => "another private address",
                _ => "a public address",
            };
            println!("connection {n} after {:.1} s from {kind}", t0.elapsed().as_secs_f32());
        }
        let mut b = [0u8; 2048];
        while let Ok((len, _)) = u.recv_from(&mut b) {
            if &b[..len] == b"honryuu-port-test" {
                udp_test += 1;
            } else {
                udp_other += 1;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    println!("in 40 s: TCP connections {n}, UDP from our own test {udp_test}, UDP from others {udp_other}");
    0
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("worker") {
        std::process::exit(honryuu::worker::run());
    }
    if !honryuu::log::TESTING {
        eprintln!("This is a part of Honryuu. Start Honryuu itself instead.");
        std::process::exit(2);
    }
    let home = home(&mut args);
    let exe = std::env::current_exe().expect("own path");
    let code = match args.first().map(String::as_str) {
        Some("adapters") => {
            let show_all = flag(&mut args, "--all");
            for (i, a) in ordered().iter().enumerate() {
                if !a.is_vpn() && !show_all {
                    continue;
                }
                println!(
                    "{:2}. {}{} — {} ({}){}",
                    i + 1,
                    if a.is_vpn() { "[VPN] " } else { "" },
                    a.friendly_name,
                    a.description,
                    if a.up { "connected" } else { "not connected" },
                    if a.ipv4.is_empty() { ", no address" } else { "" }
                );
            }
            if !show_all {
                println!("(Ordinary connections are only shown when \"Only download through a VPN\" is off.)");
            }
            0
        }
        Some("choose") if args.len() == 3 => {
            let list = ordered();
            let n: usize = args[1].parse().unwrap_or(0);
            match list.get(n.wrapping_sub(1)) {
                Some(a) if a.is_vpn() => {
                    let mut cfg = Config::load(&home).unwrap_or_default();
                    cfg.vpn = Fingerprint::of(a);
                    cfg.download_dir = PathBuf::from(&args[2]);
                    match cfg.save(&home) {
                        Ok(()) => {
                            println!("Chosen: {} — downloads go to {}", a.friendly_name, cfg.download_dir.display());
                            0
                        }
                        Err(e) => {
                            eprintln!("can't save: {e}");
                            1
                        }
                    }
                }
                Some(_) => {
                    eprintln!("That isn't a VPN. Only VPNs can be chosen while \"Only download through a VPN\" is on.");
                    1
                }
                None => {
                    eprintln!("No adapter with that number. See `honryuu-engine adapters`.");
                    1
                }
            }
        }
        Some("run") => {
            let test_endpoint = flag(&mut args, "--test-endpoint");
            // For the test "our port is taken": --first-port <number>
            let first_port = args.iter().position(|a| a == "--first-port").and_then(|i| args.get(i + 1)).and_then(|p| p.parse().ok());
            let cfg = match Config::load(&home) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            if let Err(e) = honryuu::log::open(&home.join("engine.log")) {
                eprintln!("can't open the log: {e}");
            }
            if let Err(e) = grant_box(&home, &cfg, &exe) {
                honryuu::log!("box: {e}");
                std::process::exit(1);
            }
            match Supervisor::new(home, cfg, exe, test_endpoint, first_port) {
                Ok(mut s) => s.run(),
                Err(e) => {
                    honryuu::log!("can't start: {e}");
                    1
                }
            }
        }
        Some("box-test") => {
            let cfg = match Config::load(&home) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            };
            if let Err(e) = grant_box(&home, &cfg, &exe) {
                eprintln!("box: {e}");
                std::process::exit(1);
            }
            // For finding out which protection a problem comes from:
            // box-test <hex word 1> <hex word 2> runs with only those.
            let mut m = sandbox::mitigations();
            if args.len() == 3 {
                m = [u64::from_str_radix(&args[1], 16).unwrap_or(0), u64::from_str_radix(&args[2], 16).unwrap_or(0)];
                println!("protections: {:x} {:x}", m[0], m[1]);
            }
            match supervisor::box_test(&home, &cfg, &exe, m) {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        Some("port-test") => port_test(&home, args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0)),
        Some("stop") => match std::fs::write(home.join("stop"), "") {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        _ => {
            eprintln!("usage: honryuu-engine [--home <folder>] adapters [--all] | choose <n> <download folder> | run | box-test | stop");
            2
        }
    };
    std::process::exit(code);
}
