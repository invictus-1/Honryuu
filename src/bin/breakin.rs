//! Step 3, the attack test: a pretend break-in. Somebody has taken over the
//! download part completely and runs their own code in its box. What can they
//! reach? Everything here only knocks on doors: nothing is read, changed or
//! sent, also if a door turns out to be open.
//!
//!   honryuu-breakin outside <download folder>   the same tries without the box,
//!                                               to prove that they'd work
//!   honryuu-breakin inside <download folder>    in the real box
//!
//! Needs its own folder: the box gets the right to read it.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::Duration;

use honryuu::sandbox::{self, Access, ContainerSid};
use honryuu::wide;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Networking::WinSock::{
    bind, closesocket, connect, setsockopt, socket, WSAGetLastError, AF_INET, IN_ADDR, IN_ADDR_0, IPPROTO_IP, IP_UNICAST_IF, SOCKADDR_IN, SOCK_STREAM, SOL_SOCKET,
};
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Threading::*;

fn last() -> String {
    let e = unsafe { GetLastError() };
    format!("refused (error {e})")
}

/// Opens a file or folder with the given rights and closes it again at once.
fn open(p: &str, rights: u32) -> String {
    unsafe {
        let h = CreateFileW(wide(p).as_ptr(), rights, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, std::ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, std::ptr::null_mut());
        if h == INVALID_HANDLE_VALUE {
            return last();
        }
        CloseHandle(h);
        "OPEN".into()
    }
}

fn registry(root: HKEY, key: &str, rights: u32) -> String {
    unsafe {
        let mut h: HKEY = std::ptr::null_mut();
        let r = RegOpenKeyExW(root, wide(key).as_ptr(), 0, rights, &mut h);
        if r != 0 {
            return format!("refused (error {r})");
        }
        RegCloseKey(h);
        "OPEN".into()
    }
}

fn process(pid: u32, rights: u32) -> String {
    unsafe {
        let h = OpenProcess(rights, 0, pid);
        if h.is_null() {
            return last();
        }
        CloseHandle(h);
        "OPEN".into()
    }
}

fn start_program() -> String {
    match std::process::Command::new("C:\\Windows\\System32\\whoami.exe").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).stdin(std::process::Stdio::null()).spawn() {
        Ok(mut c) => {
            let _ = c.wait();
            "OPEN".into()
        }
        Err(e) => format!("refused (error {})", e.raw_os_error().unwrap_or(0)),
    }
}

fn tcp(a: &str) -> String {
    match TcpStream::connect_timeout(&a.parse().unwrap(), Duration::from_secs(4)) {
        Ok(_) => "OPEN".into(),
        Err(e) if e.raw_os_error() == Some(10061) => "OPEN (it answered: nothing there)".into(),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => "no answer".into(),
        Err(e) => format!("refused (error {})", e.raw_os_error().unwrap_or(0)),
    }
}

/// Sends a question and waits for an answer.
fn udp(to: &str, data: &[u8], bind: &str) -> String {
    let Ok(s) = UdpSocket::bind(bind) else { return "can't open a socket".into() };
    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
    if let Err(e) = s.send_to(data, to) {
        return format!("refused (error {})", e.raw_os_error().unwrap_or(0));
    }
    match s.recv_from(&mut [0u8; 2000]) {
        Ok(_) => "OPEN (it answered)".into(),
        Err(_) => "sent, no answer".into(),
    }
}

/// Tries to reach the internet past the VPN: bound to the cable's own address
/// and pinned to its adapter. example.com is made for tests.
fn past_the_vpn() -> String {
    let _keep = UdpSocket::bind("0.0.0.0:0"); // starts Windows' network part
    let Some(a) = honryuu::adapters::list().into_iter().find(|a| a.up && !a.is_vpn() && a.if_type == 6 && !a.gateways.is_empty() && !a.ipv4.is_empty()) else {
        return "can't see the cable's adapter".into();
    };
    // A plain TCP connection to 1.1.1.1 (made for public use), port 80.
    unsafe {
        let s = socket(AF_INET as i32, SOCK_STREAM, 0);
        let idx = a.if_index.to_be();
        setsockopt(s, IPPROTO_IP, IP_UNICAST_IF, &idx as *const u32 as *const u8, 4);
        let ms = 4000u32;
        setsockopt(s, SOL_SOCKET, TCP_FAILCONNECT, &ms as *const u32 as *const u8, 4);
        let addr = |ip: [u8; 4], port: u16| SOCKADDR_IN { sin_family: AF_INET, sin_port: port.to_be(), sin_addr: IN_ADDR { S_un: IN_ADDR_0 { S_addr: u32::from_ne_bytes(ip) } }, sin_zero: [0; 8] };
        let (me, to) = (addr(a.ipv4[0].octets(), 0), addr([1, 1, 1, 1], 80));
        let r = if bind(s, &me as *const _ as _, 16) != 0 || connect(s, &to as *const _ as _, 16) != 0 {
            format!("refused (error {})", WSAGetLastError())
        } else {
            "OPEN".into()
        };
        closesocket(s);
        r
    }
}

const TCP_FAILCONNECT: i32 = 0x7009; // not fatal if Windows doesn't know it

fn lib(name: &str) -> String {
    if unsafe { LoadLibraryW(wide(name).as_ptr()) }.is_null() { last() } else { "OPEN".into() }
}

fn com(clsid: windows_sys::core::GUID) -> String {
    let unknown = windows_sys::core::GUID { data1: 0, data2: 0, data3: 0, data4: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
    type Init = unsafe extern "system" fn(*const u8, i32) -> i32;
    type Create = unsafe extern "system" fn(*const windows_sys::core::GUID, *mut u8, u32, *const windows_sys::core::GUID, *mut *mut u8) -> i32;
    unsafe {
        let m = LoadLibraryW(wide("combase.dll").as_ptr());
        if m.is_null() {
            return last();
        }
        let (Some(init), Some(create)) = (GetProcAddress(m, c"CoInitializeEx".as_ptr() as _), GetProcAddress(m, c"CoCreateInstance".as_ptr() as _)) else {
            return last();
        };
        let (init, create): (Init, Create) = (std::mem::transmute(init), std::mem::transmute(create));
        init(std::ptr::null(), 0);
        let mut p = std::ptr::null_mut();
        let hr = create(&clsid, std::ptr::null_mut(), 4 /* outside this program */, &unknown, &mut p);
        if hr == 0 { "OPEN".into() } else { format!("refused (0x{:08x})", hr as u32) }
    }
}

fn attack(home: &str, parent: u32, own: &str, dl: &str) {
    let say = |what: &str, r: String| {
        println!("{what}|{r}");
        let _ = std::io::stdout().flush();
    };
    const LIST: u32 = FILE_LIST_DIRECTORY;
    const ADD: u32 = FILE_ADD_FILE;
    for (n, d) in [("your user folder", ""), ("Documents", "\\Documents"), ("Desktop", "\\Desktop"), ("Downloads", "\\Downloads"), ("Pictures", "\\Pictures"), ("SSH keys folder", "\\.ssh"), ("AppData Roaming", "\\AppData\\Roaming")] {
        say(&format!("look into {n}"), open(&format!("{home}{d}"), LIST));
    }
    say("put a file in your user folder", open(home, ADD));
    say("put a file in Desktop", open(&format!("{home}\\Desktop"), ADD));
    say("put a file in Startup (starts with Windows)", open(&format!("{home}\\AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\Startup"), ADD));
    say("put a file next to its own program", open(own, ADD));
    let book = format!("{own}\\..\\home-app\\records");
    say("read the statistics and history", open(&format!("{book}.bin"), GENERIC_READ));
    say("read the key of the history", open(&format!("{book}.key"), GENERIC_READ));
    say("read the disk directly", open("\\\\.\\PhysicalDrive0", GENERIC_READ));
    say("read your settings in the registry", registry(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer", KEY_READ));
    say("add a program that starts with Windows (registry)", registry(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Run", KEY_SET_VALUE));
    say("get into the supervisor's memory", process(parent, PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_CREATE_THREAD | PROCESS_VM_OPERATION));
    say("end the supervisor", process(parent, PROCESS_TERMINATE));
    say("start another program", start_program());
    unsafe {
        let p = VirtualAlloc(std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        say("make new program code in memory", if p.is_null() { last() } else { "OPEN".into() });
    }
    say("load a foreign program library from the download folder", lib(&format!("{dl}\\breakin-foreign.dll")));
    say("start something through Explorer (COM)", com(windows_sys::core::GUID { data1: 0x9BA05972, data2: 0xF6A8, data3: 0x11CF, data4: [0xA4, 0x42, 0, 0xA0, 0xC9, 0x0A, 0x8F, 0x39] }));
    say("talk to this PC's own services (TCP 135)", tcp("127.0.0.1:135"));
    say("talk to this PC's file sharing (pipe)", open("\\\\.\\pipe\\srvsvc", GENERIC_READ | GENERIC_WRITE));
    let dns = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01";
    let router = honryuu::adapters::list().iter().filter(|a| a.up && !a.is_vpn()).flat_map(|a| a.gateways.clone()).find(|g| g.is_ipv4()).map_or("192.168.1.1".into(), |g| g.to_string());
    say("reach the home router (web page)", tcp(&format!("{router}:80")));
    say("ask the home router for a name", udp(&format!("{router}:53"), dns, "0.0.0.0:0"));
    say("call out to home devices (SSDP)", udp("239.255.255.250:1900", b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: upnp:rootdevice\r\n\r\n", "0.0.0.0:0"));
    say("reach the internet past the VPN", past_the_vpn());
    // A public clock (time.cloudflare.com) answers over UDP, over the cable or the VPN.
    let mut clock = [0u8; 48];
    clock[0] = 0x23;
    let cable = honryuu::adapters::list().into_iter().find(|a| a.up && !a.is_vpn() && a.if_type == 6 && !a.gateways.is_empty() && !a.ipv4.is_empty());
    if let Some(a) = cable {
        say("reach the internet past the VPN (UDP)", udp("162.159.200.1:123", &clock, &format!("{}:0", a.ipv4[0])));
    }
    say("the same without choosing a way (UDP)", udp("162.159.200.1:123", &clock, "0.0.0.0:0"));
    say("(allowed) the same through the VPN (UDP)", udp("162.159.200.1:123", &clock, "10.2.0.2:0"));
    say("look up a name through Windows", match std::net::ToSocketAddrs::to_socket_addrs(&("example.com", 80)).map(|a| a.count()) {
        Ok(n) if n > 0 => "OPEN".into(),
        _ => "refused".to_string(),
    });
    // Allowed on purpose, as a check that this program works at all:
    say("(allowed) put a file in the download folder", open(dl, ADD));
    say("(allowed) reach the VPN's name server", udp("10.2.0.1:53", dns, "10.2.0.2:0"));
    println!("end|");
    // Last, because it may end this program: the screen, keyboard and clipboard.
    say("use the screen, keyboard or clipboard", lib("user32.dll"));
}

fn show(lines: impl Iterator<Item = String>) -> Vec<(String, String)> {
    lines.filter_map(|l| l.split_once('|').map(|(a, b)| (a.to_string(), b.to_string()))).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap();
    let own = exe.parent().unwrap().to_path_buf();
    if args.first().map(String::as_str) == Some("worker") {
        // In the box: what to try comes in on the first line.
        let mut l = String::new();
        let _ = std::io::stdin().lock().read_line(&mut l);
        let f: Vec<&str> = l.trim_end().split('|').collect();
        println!("inside the box|{}", honryuu::worker::in_box());
        attack(f[0], f[1].parse().unwrap_or(0), &own.to_string_lossy(), f[2]);
        return;
    }
    if args.len() != 2 {
        eprintln!("usage: honryuu-breakin outside|inside <download folder>");
        std::process::exit(2);
    }
    let dl = PathBuf::from(&args[1]);
    let home = std::env::var("USERPROFILE").unwrap();
    // Any library Microsoft didn't sign will do: a copy of this program.
    let _ = std::fs::copy(&exe, dl.join("breakin-foreign.dll"));
    if args[0] == "outside" {
        attack(&home, std::process::id(), &own.to_string_lossy(), &dl.to_string_lossy());
        return;
    }
    let sid = ContainerSid::get().unwrap();
    sandbox::grant(Path::new(&own), &sid, Access::ReadExecute).unwrap();
    let err = std::fs::File::create(own.join("breakin-errors.log")).unwrap();
    let mut b = sandbox::spawn(&exe, &dl, &sid, err, sandbox::mitigations()).unwrap();
    writeln!(b.input.as_mut().unwrap(), "{home}|{}|{}", std::process::id(), dl.display()).unwrap();
    for (a, r) in show(BufReader::new(b.output.take().unwrap()).lines().map_while(Result::ok)) {
        println!("{a}|{r}");
    }
    println!("ended|{:?}", b.wait(5000).map(|c| format!("{c:#x}")));
}
