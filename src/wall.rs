//! The Rust side of the wall around libtorrent (engine/wall.h).

use std::ffi::{c_char, c_int, c_void, CStr, CString};

#[repr(C)]
pub struct RawSession {
    _private: [u8; 0],
}

type EventFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const u8, usize);

extern "C" {
    fn hr_session_new(settings: *const c_char, err: *mut c_char, errlen: usize) -> *mut RawSession;
    fn hr_apply_settings(s: *mut RawSession, settings: *const c_char, err: *mut c_char, errlen: usize) -> c_int;
    fn hr_add_torrent(
        s: *mut RawSession,
        torrent: *const u8,
        len: usize,
        resume: *const u8,
        resume_len: usize,
        save_path: *const c_char,
        flags: u32,
        prio: *const u8,
        prio_len: usize,
        names: *const c_char,
        id_out: *mut c_char,
        err: *mut c_char,
        errlen: usize,
    ) -> c_int;
    fn hr_add_magnet(s: *mut RawSession, uri: *const c_char, save_path: *const c_char, flags: u32, id_out: *mut c_char, err: *mut c_char, errlen: usize) -> c_int;
    fn hr_inspect(torrent: *const u8, len: usize, f: EventFn, ctx: *mut c_void, err: *mut c_char, errlen: usize) -> c_int;
    fn hr_details(s: *mut RawSession, id: *const c_char, what: *const c_char, f: EventFn, ctx: *mut c_void) -> c_int;
    fn hr_paths(s: *mut RawSession, id: *const c_char, files: *const u32, count: usize, f: EventFn, ctx: *mut c_void) -> c_int;
    fn hr_command(s: *mut RawSession, id: *const c_char, what: *const c_char, arg: u32) -> c_int;
    fn hr_set_priorities(s: *mut RawSession, id: *const c_char, prio: *const u8, len: usize) -> c_int;
    fn hr_block_special_addresses(s: *mut RawSession, test_exception: *const c_char) -> c_int;
    fn hr_set_lookup(f: unsafe extern "C" fn(u64, *const c_char));
    fn hr_finish_lookup(token: u64, ipv4: *const u8, count: usize);
    fn hr_pause(s: *mut RawSession);
    fn hr_resume(s: *mut RawSession);
    fn hr_reannounce(s: *mut RawSession);
    fn hr_save_resume(s: *mut RawSession, only_if_needed: c_int);
    fn hr_report(s: *mut RawSession);
    fn hr_poll(s: *mut RawSession, wait_ms: c_int, f: EventFn, ctx: *mut c_void) -> c_int;
    fn hr_remove_torrent(s: *mut RawSession, id: *const c_char) -> c_int;
    fn hr_connect_peer(s: *mut RawSession, id: *const c_char, ip: *const c_char, port: c_int) -> c_int;
    fn hr_session_free(s: *mut RawSession);
    fn hr_make_torrent(path: *const c_char, piece_size: c_int, out: *mut *mut u8, out_len: *mut usize, err: *mut c_char, errlen: usize) -> c_int;
    fn hr_free_buf(p: *mut u8);
    fn hr_blocked(s: *mut RawSession, addr: *const c_char) -> c_int;
    fn hr_block_addresses(s: *mut RawSession, test_exception: *const c_char, v4: *const u8, n4: usize, v6: *const u8, n6: usize) -> c_int;
    fn hr_make_torrent_for(
        path: *const c_char,
        trackers: *const c_char,
        web_seeds: *const c_char,
        is_private: c_int,
        progress: Option<unsafe extern "C" fn(*mut c_void, u32, u32) -> c_int>,
        ctx: *mut c_void,
        out: *mut *mut u8,
        out_len: *mut usize,
        err: *mut c_char,
        errlen: usize,
    ) -> c_int;
}

/// One event from libtorrent: a kind, a line of text, maybe some bytes.
pub struct Event {
    pub kind: String,
    pub text: String,
    pub blob: Option<Vec<u8>>,
}

unsafe extern "C" fn collect(ctx: *mut c_void, kind: *const c_char, text: *const c_char, blob: *const u8, len: usize) {
    let out = &mut *(ctx as *mut Vec<Event>);
    out.push(Event {
        kind: CStr::from_ptr(kind).to_string_lossy().into_owned(),
        text: CStr::from_ptr(text).to_string_lossy().into_owned(),
        blob: if blob.is_null() { None } else { Some(std::slice::from_raw_parts(blob, len).to_vec()) },
    });
}

/// Where and how names are looked up: always through the VPN's own server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameServer {
    pub server: std::net::Ipv4Addr,
    pub local: std::net::Ipv4Addr,
    pub if_index: u32,
}

static NAME_SERVER: std::sync::Mutex<Option<NameServer>> = std::sync::Mutex::new(None);
static LOOKUPS: std::sync::OnceLock<std::sync::mpsc::SyncSender<(u64, String)>> = std::sync::OnceLock::new();

/// None = every lookup fails (the VPN is away).
pub fn set_name_server(n: Option<NameServer>) {
    *NAME_SERVER.lock().unwrap_or_else(|e| e.into_inner()) = n;
}

/// The VPN's name server now. None while the VPN is away.
pub fn name_server() -> Option<NameServer> {
    *NAME_SERVER.lock().unwrap_or_else(|e| e.into_inner())
}

fn finish_lookup(token: u64, ips: &[std::net::Ipv4Addr]) {
    let b: Vec<u8> = ips.iter().take(16).flat_map(|i| i.octets()).collect();
    unsafe { hr_finish_lookup(token, b.as_ptr(), b.len() / 4) }
}

unsafe extern "C" fn lookup(token: u64, host: *const c_char) {
    let host = CStr::from_ptr(host).to_string_lossy().into_owned();
    // A full queue (somebody floods us with names) means "not found".
    let queued = LOOKUPS.get().map(|q| q.try_send((token, host)).is_ok()).unwrap_or(false);
    if !queued {
        finish_lookup(token, &[]);
    }
}

/// Keeps name questions to the VPN's gateway at a polite pace, because the same
/// gateway also gives us our port. This alone does NOT stop it from going quiet
/// when 400 torrents start at once (seen 2026-12-12, cause not known yet).
struct Pace {
    free: f64,
    last: std::time::Instant,
}

impl Pace {
    const BURST: f64 = 20.0;
    const PER_SECOND: f64 = 5.0;

    fn new(now: std::time::Instant) -> Pace {
        Pace { free: Self::BURST, last: now }
    }

    /// How long this question has to wait. Its place is taken at once.
    fn wait(&mut self, now: std::time::Instant) -> std::time::Duration {
        self.free = (self.free + now.saturating_duration_since(self.last).as_secs_f64() * Self::PER_SECOND).min(Self::BURST) - 1.0;
        self.last = now;
        std::time::Duration::from_secs_f64((-self.free).max(0.0) / Self::PER_SECOND)
    }
}

/// Gives libtorrent our own name lookups. Without this every lookup fails.
pub fn start_lookups() {
    let (tx, rx) = std::sync::mpsc::sync_channel::<(u64, String)>(256);
    if LOOKUPS.set(tx).is_err() {
        return;
    }
    let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
    let pace = std::sync::Arc::new(std::sync::Mutex::new(Pace::new(std::time::Instant::now())));
    for _ in 0..4 {
        let rx = rx.clone();
        let pace = pace.clone();
        std::thread::spawn(move || loop {
            let next = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
            let Ok((token, host)) = next else { return };
            if !crate::dns::valid_name(&host) {
                finish_lookup(token, &[]);
                continue;
            }
            let wait = pace.lock().unwrap_or_else(|e| e.into_inner()).wait(std::time::Instant::now());
            std::thread::sleep(wait);
            let ns = *NAME_SERVER.lock().unwrap_or_else(|e| e.into_inner());
            let ips = ns.and_then(|n| crate::dns::resolve(&host, n.server, n.local, n.if_index, &crate::view::Leaving::default()).ok()).unwrap_or_default();
            finish_lookup(token, &ips);
        });
    }
    unsafe { hr_set_lookup(lookup) }
}

fn cstr(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| "text contains a zero byte".to_string())
}

fn err_text(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

pub struct Session(*mut RawSession);

// libtorrent's session object is safe to use from any one thread at a time.
unsafe impl Send for Session {}

impl Session {
    pub fn new(settings: &str) -> Result<Session, String> {
        let c = cstr(settings)?;
        let mut err = [0u8; 512];
        let p = unsafe { hr_session_new(c.as_ptr(), err.as_mut_ptr() as _, err.len()) };
        if p.is_null() {
            Err(err_text(&err))
        } else {
            Ok(Session(p))
        }
    }

    pub fn apply(&self, settings: &str) -> Result<(), String> {
        let c = cstr(settings)?;
        let mut err = [0u8; 512];
        if unsafe { hr_apply_settings(self.0, c.as_ptr(), err.as_mut_ptr() as _, err.len()) } == 0 {
            Ok(())
        } else {
            Err(err_text(&err))
        }
    }

    pub fn add(&self, torrent: &[u8], resume: Option<&[u8]>, save_path: &str, flags: u32, prio: &[u8], names: &str) -> Result<String, String> {
        let sp = cstr(save_path)?;
        let nm = cstr(names)?;
        let mut id = [0u8; 80];
        let mut err = [0u8; 512];
        let (rp, rl) = resume.map_or((std::ptr::null(), 0), |r| (r.as_ptr(), r.len()));
        let pp = if prio.is_empty() { std::ptr::null() } else { prio.as_ptr() };
        let r = unsafe {
            hr_add_torrent(
                self.0, torrent.as_ptr(), torrent.len(), rp, rl, sp.as_ptr(), flags, pp, prio.len(), nm.as_ptr(),
                id.as_mut_ptr() as _, err.as_mut_ptr() as _, err.len(),
            )
        };
        if r == 0 { Ok(err_text(&id)) } else { Err(err_text(&err)) }
    }

    pub fn add_magnet(&self, uri: &str, save_path: &str, flags: u32) -> Result<String, String> {
        let (u, sp) = (cstr(uri)?, cstr(save_path)?);
        let mut id = [0u8; 80];
        let mut err = [0u8; 512];
        let r = unsafe { hr_add_magnet(self.0, u.as_ptr(), sp.as_ptr(), flags, id.as_mut_ptr() as _, err.as_mut_ptr() as _, err.len()) };
        if r == 0 { Ok(err_text(&id)) } else { Err(err_text(&err)) }
    }

    /// "files", "trackers" or "people" of one torrent.
    pub fn details(&self, id: &str, what: &str) -> Vec<Event> {
        let mut v: Vec<Event> = Vec::new();
        if let (Ok(i), Ok(w)) = (cstr(id), cstr(what)) {
            unsafe { hr_details(self.0, i.as_ptr(), w.as_ptr(), collect, &mut v as *mut _ as *mut c_void) };
        }
        v
    }

    /// Where these files are now, in their order. Empty if the torrent is gone.
    pub fn paths(&self, id: &str, files: &[u32]) -> Vec<String> {
        let mut v: Vec<Event> = Vec::new();
        if let Ok(i) = cstr(id) {
            unsafe { hr_paths(self.0, i.as_ptr(), files.as_ptr(), files.len(), collect, &mut v as *mut _ as *mut c_void) };
        }
        let list = v.pop().and_then(|e| e.blob).unwrap_or_default();
        String::from_utf8_lossy(&list).lines().map(String::from).collect()
    }

    pub fn command(&self, id: &str, what: &str, arg: u32) -> bool {
        let (Ok(i), Ok(w)) = (cstr(id), cstr(what)) else { return false };
        unsafe { hr_command(self.0, i.as_ptr(), w.as_ptr(), arg) == 0 }
    }

    pub fn set_priorities(&self, id: &str, prio: &[u8]) -> bool {
        let Ok(i) = cstr(id) else { return false };
        unsafe { hr_set_priorities(self.0, i.as_ptr(), prio.as_ptr(), prio.len()) == 0 }
    }

    /// `test_exception`: one address that stays allowed, for test runs only.
    pub fn block_special_addresses(&self, test_exception: Option<std::net::Ipv4Addr>) -> bool {
        let c = test_exception.and_then(|a| CString::new(a.to_string()).ok());
        unsafe { hr_block_special_addresses(self.0, c.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null())) == 0 }
    }
    /// The same, and a block list (`blocklist.rs`).
    pub fn block_addresses(&self, test_exception: Option<std::net::Ipv4Addr>, list: &crate::blocklist::List) -> bool {
        let c = test_exception.and_then(|a| CString::new(a.to_string()).ok());
        let v4: Vec<u8> = list.v4.iter().flat_map(|(a, b)| a.to_be_bytes().into_iter().chain(b.to_be_bytes())).collect();
        let v6: Vec<u8> = list.v6.iter().flat_map(|(a, b)| a.to_be_bytes().into_iter().chain(b.to_be_bytes())).collect();
        unsafe { hr_block_addresses(self.0, c.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null()), v4.as_ptr(), list.v4.len(), v6.as_ptr(), list.v6.len()) == 0 }
    }
    /// Whether libtorrent refuses this address.
    pub fn blocked(&self, addr: &str) -> Option<bool> {
        let c = cstr(addr).ok()?;
        match unsafe { hr_blocked(self.0, c.as_ptr()) } {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }
    pub fn pause(&self) {
        unsafe { hr_pause(self.0) }
    }
    pub fn resume(&self) {
        unsafe { hr_resume(self.0) }
    }
    pub fn reannounce(&self) {
        unsafe { hr_reannounce(self.0) }
    }
    pub fn save_resume(&self, only_if_needed: bool) {
        unsafe { hr_save_resume(self.0, only_if_needed as c_int) }
    }

    /// The news arrives with the next polls.
    pub fn report(&self) {
        unsafe { hr_report(self.0) }
    }

    pub fn poll(&self, wait_ms: i32) -> Vec<Event> {
        let mut v: Vec<Event> = Vec::new();
        unsafe { hr_poll(self.0, wait_ms, collect, &mut v as *mut _ as *mut c_void) };
        v
    }

    pub fn remove(&self, id: &str) -> bool {
        let Ok(i) = cstr(id) else { return false };
        unsafe { hr_remove_torrent(self.0, i.as_ptr()) == 0 }
    }

    pub fn connect_peer(&self, id: &str, ip: &str, port: u16) -> bool {
        let (Ok(i), Ok(a)) = (cstr(id), cstr(ip)) else { return false };
        unsafe { hr_connect_peer(self.0, i.as_ptr(), a.as_ptr(), port as c_int) == 0 }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { hr_session_free(self.0) }
    }
}

/// Looks into a .torrent without adding it.
pub fn inspect(torrent: &[u8]) -> Result<Vec<u8>, String> {
    let mut v: Vec<Event> = Vec::new();
    let mut err = [0u8; 512];
    let r = unsafe { hr_inspect(torrent.as_ptr(), torrent.len(), collect, &mut v as *mut _ as *mut c_void, err.as_mut_ptr() as _, err.len()) };
    if r != 0 {
        return Err(err_text(&err));
    }
    v.pop().and_then(|e| e.blob).ok_or_else(|| "nothing inside".into())
}

/// Makes a .torrent file's bytes for a file or folder (no trackers).
pub fn make_torrent(path: &str, piece_size: i32) -> Result<Vec<u8>, String> {
    let p = cstr(path)?;
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut len: usize = 0;
    let mut err = [0u8; 512];
    let r = unsafe { hr_make_torrent(p.as_ptr(), piece_size, &mut out, &mut len, err.as_mut_ptr() as _, err.len()) };
    if r != 0 {
        return Err(err_text(&err));
    }
    let v = unsafe { std::slice::from_raw_parts(out, len).to_vec() };
    unsafe { hr_free_buf(out) };
    Ok(v)
}

unsafe extern "C" fn on_piece(ctx: *mut c_void, done: u32, total: u32) -> c_int {
    let f = &mut *(ctx as *mut &mut dyn FnMut(u32, u32) -> bool);
    // A panic mustn't cross into C++.
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(done, total))) {
        Ok(true) => 0,
        _ => 1,
    }
}

/// Makes a .torrent to share a file or folder (v1 and v2). `progress(done, all)` after each
/// piece; false stops it, with the error "stopped".
pub fn make_torrent_for(path: &str, trackers: &str, web_seeds: &str, private: bool, mut progress: impl FnMut(u32, u32) -> bool) -> Result<Vec<u8>, String> {
    let (p, t, w) = (cstr(path)?, cstr(trackers)?, cstr(web_seeds)?);
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut len: usize = 0;
    let mut err = [0u8; 512];
    let mut f: &mut dyn FnMut(u32, u32) -> bool = &mut progress;
    let ctx = &mut f as *mut &mut dyn FnMut(u32, u32) -> bool as *mut c_void;
    let r = unsafe { hr_make_torrent_for(p.as_ptr(), t.as_ptr(), w.as_ptr(), private as c_int, Some(on_piece), ctx, &mut out, &mut len, err.as_mut_ptr() as _, err.len()) };
    if r != 0 {
        return Err(err_text(&err));
    }
    let v = unsafe { std::slice::from_raw_parts(out, len).to_vec() };
    unsafe { hr_free_buf(out) };
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::{Pace, Session};
    use std::time::{Duration, Instant};

    #[test]
    fn peer_exchange_is_a_setting_of_ours() {
        let quiet = "listen_interfaces=\nenable_dht=false\nenable_lsd=false\nenable_upnp=false\nenable_natpmp=false\n";
        let s = Session::new(&format!("{quiet}honryuu_pex=0\n")).unwrap();
        s.apply("honryuu_pex=1\n").unwrap();
        s.apply("honryuu_pex=0\ndownload_rate_limit=0\n").unwrap();
        // Anything else is refused, like a misspelt setting.
        assert!(s.apply("honryuu_pex=maybe\n").is_err());
        assert!(s.apply("honryuu_pexx=0\n").is_err());
    }

    #[test]
    fn names_are_asked_at_a_polite_pace() {
        let t = Instant::now();
        let mut p = Pace::new(t);
        for _ in 0..20 {
            assert_eq!(p.wait(t), Duration::ZERO);
        }
        assert_eq!(p.wait(t), Duration::from_millis(200));
        assert_eq!(p.wait(t), Duration::from_millis(400));
        // After a quiet while the first ones are free again, but never more than the burst.
        let later = t + Duration::from_secs(3600);
        let free = (0..100).filter(|_| p.wait(later).is_zero()).count();
        assert_eq!(free, 20);
    }

    #[test]
    fn a_block_list_comes_on_top_of_what_is_always_refused() {
        let quiet = "listen_interfaces=\nenable_dht=false\nenable_lsd=false\nenable_upnp=false\nenable_natpmp=false\n";
        let s = Session::new(quiet).unwrap();
        let list = crate::blocklist::read(b"203.0.113.0/24\n2001:db8::/32\n10.0.0.0/8\n").unwrap();
        assert!(s.block_addresses(Some("192.168.1.1".parse().unwrap()), &list));
        for (a, refused) in [
            ("203.0.113.7", true),
            ("2001:db8::5", true),
            ("198.51.100.1", false),
            ("2001:db9::1", false),
            ("64:ff9b::a00:1", true),
            ("64:ff9b:1:1234::1", true),
            ("2002:c0a8:101::", true),
            ("2001:0::1", true),
            ("::a00:1", true),
            // Always refused, with or without a list; the test's one exception stays open.
            ("192.168.1.2", true),
            ("192.168.1.1", false),
            ("127.0.0.1", true),
            ("::ffff:203.0.113.7", true),
        ] {
            assert_eq!(s.blocked(a), Some(refused), "{a}");
        }
        // Taken away again: only what's always refused.
        assert!(s.block_addresses(None, &crate::blocklist::List::default()));
        assert_eq!(s.blocked("203.0.113.7"), Some(false));
        assert_eq!(s.blocked("10.1.2.3"), Some(true));
        assert_eq!(s.blocked("not an address"), None);
    }

    #[test]
    fn a_torrent_is_made_with_what_was_asked_and_can_be_stopped() {
        let dir = std::env::temp_dir().join(format!("honryuu-make-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("show/sub")).unwrap();
        std::fs::write(dir.join("show/a.txt"), vec![7u8; 100_000]).unwrap();
        std::fs::write(dir.join("show/sub/b.txt"), b"world").unwrap();
        let path = dir.join("show").to_string_lossy().into_owned();
        let mut seen = 0;
        let t = super::make_torrent_for(&path, "udp://tracker.example.org:6969/announce\nhttps://t.example.net/a", "https://mirror.example.org/", true, |done, all| {
            assert!(done >= 1 && done <= all);
            seen = done;
            true
        })
        .unwrap();
        assert!(seen >= 1);
        let info = String::from_utf8(super::inspect(&t).unwrap()).unwrap();
        let lines: Vec<&str> = info.lines().collect();
        assert_eq!(lines[1], "show");
        // With the padding between files that v1 and v2 together need.
        assert!(lines[2].parse::<u64>().unwrap() >= 100_005);
        assert!(lines.iter().any(|l| *l == "100000 show\\a.txt" || *l == "100000 show/a.txt"), "{info}");
        assert_eq!(lines[3], "1");
        assert!(lines.iter().any(|l| l.ends_with("sub\\b.txt") || l.ends_with("sub/b.txt")), "{info}");
        // Both trackers, each in a tier of its own, and the web seed, are in it.
        let text = String::from_utf8_lossy(&t);
        assert!(text.contains("tracker.example.org") && text.contains("t.example.net") && text.contains("mirror.example.org"));
        assert!(text.contains("piece layers"), "v2 too");
        // Without anything to do with this PC: no creator, no paths.
        assert!(!text.contains(&*dir.to_string_lossy()) && !text.contains("created by"));
        // Stopped at every piece and many times: its disk threads are busy with the next pieces then,
        // and they used to be left without what they read with (the program ended).
        for i in 0..100 {
            let (at, mut asked) = (i % seen + 1, 0);
            let r = super::make_torrent_for(&path, "", "", false, |done, _| {
                asked = done;
                done < at
            });
            assert_eq!(r, Err("stopped".into()));
            assert_eq!(asked, at, "not asked again after the stop");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
