//! feeds-check: made-up nasty feeds, served on this PC (127.0.0.1) only.
//!
//! First the box's own reading code (fetch.rs) reads each of them here, then
//! what it gives back is checked again by the download part's code, as in the
//! real app. Each must end harmlessly and in time. Then one round with the
//! real download part in its box: with a VPN that doesn't exist nothing may be
//! read at all; with a stand-in adapter the box must refuse this PC's address.
//! In both, the download part must still answer and close in time.

use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use honryuu::config::Config;
use honryuu::feeds::{self, Answer, Ask, Entry, Feeds, Rule};
use honryuu::fetch::{self, test_server, Way};
use honryuu::supervisor::grant_box;
use honryuu::tls::{Tls, Trust};
use honryuu::view::Command;

/// Signs that must never reach the window: they hide or turn text around.
fn hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}' | '\u{FFF9}'..='\u{FFFB}')
}

fn head(t: &mut Tls, status: &str, more: &str) {
    let _ = t.write_all(format!("HTTP/1.1 {status}\r\n{more}Connection: close\r\n\r\n").as_bytes());
}

fn rss(items: &str) -> Vec<u8> {
    format!("<?xml version=\"1.0\"?><rss version=\"2.0\"><channel><title>t</title>{items}</channel></rss>").into_bytes()
}

fn item(title: &str, link: &str, guid: &str) -> String {
    format!("<item><title>{title}</title><link>{link}</link><guid>{guid}</guid><enclosure url=\"{link}\" length=\"1048576\" type=\"application/x-bittorrent\"/></item>")
}

const MAGNET: &str = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&amp;dn=x";

/// What the nasty server says, by path.
fn answer(path: &str, t: &mut Tls, port: u16, changes: &AtomicU64) {
    let p = path.split('?').next().unwrap_or("");
    match p {
        "/huge" => {
            head(t, "200 OK", "Content-Type: application/rss+xml\r\nContent-Length: 50000000\r\n");
            let chunk = vec![b'<'; 1 << 20];
            for _ in 0..50 {
                if t.write_all(&chunk).is_err() {
                    return;
                }
            }
        }
        "/endless" => {
            head(t, "200 OK", "Content-Type: application/rss+xml\r\n");
            let _ = t.write_all(b"<rss><channel>");
            let chunk = "<item><title>again</title></item>".repeat(30_000);
            for _ in 0..200 {
                if t.write_all(chunk.as_bytes()).is_err() {
                    return;
                }
            }
        }
        "/drip" => {
            head(t, "200 OK", "Content-Type: application/rss+xml\r\nContent-Length: 100000\r\n");
            for _ in 0..80 {
                if t.write_all(b"<").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        "/drip-head" => {
            for b in b"HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nX-Slow: ".iter().chain(std::iter::repeat(&b'a').take(60)) {
                if t.write_all(&[*b]).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
        "/loop" => head(t, "302 Found", "Location: /loop\r\n"),
        "/to-localhost" => head(t, "302 Found", &format!("Location: https://localhost:{port}/ugly\r\n")),
        "/to-private" => head(t, "301 Moved", "Location: https://192.168.1.1/feed\r\n"),
        "/to-link-local" => head(t, "307 Temporary", "Location: https://169.254.169.254/latest/meta-data\r\n"),
        "/to-other-loopback" => head(t, "308 Permanent", &format!("Location: https://127.0.0.2:{port}/ugly\r\n")),
        "/to-this-pc-by-name" => head(t, "302 Found", &format!("Location: https://my-pc:{port}/ugly\r\n")),
        "/to-http" => head(t, "302 Found", &format!("Location: http://127.0.0.1:{port}/ugly\r\n")),
        "/to-file" => head(t, "302 Found", "Location: file:///C:/Windows/win.ini\r\n"),
        "/to-javascript" => head(t, "302 Found", "Location: javascript:alert(1)\r\n"),
        "/bomb" => {
            let mut b = String::from("<?xml version=\"1.0\"?><!DOCTYPE lolz [<!ENTITY lol \"lol\">");
            for i in 1..10 {
                b += &format!("<!ENTITY lol{i} \"{}\">", format!("&lol{};", if i == 1 { String::new() } else { (i - 1).to_string() }).repeat(10));
            }
            b += "]><rss version=\"2.0\"><channel><item><title>&lol9;</title></item></channel></rss>";
            test_server::ok(t, "application/rss+xml", b.as_bytes());
        }
        "/entities" => test_server::ok(t, "application/rss+xml", &rss(&item("&amp;&lt;&gt;&quot;&apos;&#65;&#x42;&#0;&#x110000;&nbsp;&unknown;&#xD800;", MAGNET, "e"))),
        "/deep" => {
            let b = format!("<rss version=\"2.0\"><channel>{}", "<item>".repeat(100_000));
            test_server::ok(t, "application/rss+xml", b.as_bytes());
        }
        "/gzip" => {
            // What a small "gzip bomb" starts with; never unpacked.
            let mut b = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
            b.extend(std::iter::repeat(0).take(10_000));
            let _ = t.write_all(format!("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len()).as_bytes());
            let _ = t.write_all(&b);
        }
        "/broken-utf8" => {
            let mut b = rss(&item("AAAA", MAGNET, "u"));
            let at = b.windows(4).position(|w| w == b"AAAA").unwrap_or(0);
            b.splice(at..at + 4, [0xff, 0xfe, 0xc3, b'(', 0xe2, 0x82, 0xed, 0xa0, 0x80, b'x']);
            test_server::ok(t, "application/rss+xml", &b);
        }
        "/utf16" => test_server::ok(t, "application/rss+xml", b"\xff\xfe<\x00r\x00s\x00s\x00>\x00"),
        "/ugly" => {
            let titles = [
                "Movie \u{202E}4pm.exe",
                "Bell\u{7}\u{1b}[31mred\u{1b}[0m",
                "<script>alert(1)</script>",
                "&lt;img src=x onerror=alert(1)&gt;",
                "zero\u{200B}width\u{FEFF}and\u{2066}isolates\u{2069}",
                "<![CDATA[<b>cdata</b>]]>",
                "line\nbreaks\r\nand\ttabs",
            ];
            let links = ["javascript:alert(1)", "file:///C:/Windows/win.ini", "data:text/html,<b>x</b>", "http://example.org/a.torrent", "https://example.org/a.torrent", MAGNET, "vbscript:x", "\\\\server\\share\\a.torrent"];
            let mut items = String::new();
            for (i, title) in titles.iter().enumerate() {
                for (j, link) in links.iter().enumerate() {
                    let link = if link.contains('<') || link.contains('\\') { link.replace('<', "&lt;") } else { link.to_string() };
                    items += &item(title, &link, &format!("g{i}-{j}"));
                }
            }
            test_server::ok(t, "application/rss+xml", &rss(&items));
        }
        "/many" => {
            // Small ones, so that all 10,000 fit in the 2 MB.
            let items: String = (0..10_000).map(|i| format!("<item><title>Entry {i}</title><link>{MAGNET}</link></item>")).collect();
            test_server::ok(t, "application/rss+xml", &rss(&items));
        }
        "/doubles" => {
            let items: String = (0..50).map(|i| item("The same one", MAGNET, &format!("d{i}"))).collect();
            test_server::ok(t, "application/rss+xml", &rss(&items));
        }
        "/changing" => {
            let n = changes.fetch_add(1, Ordering::SeqCst);
            let items: String = (0..50).map(|i| item(&format!("New {n} {i}"), &format!("magnet:?xt=urn:btih:{:040x}", n * 1000 + i), &format!("c{n}-{i}"))).collect();
            test_server::ok(t, "application/rss+xml", &rss(&items));
        }
        "/atom" => {
            let b = format!("<feed xmlns=\"http://www.w3.org/2005/Atom\"><entry><title type=\"html\">&lt;b&gt;Atom&lt;/b&gt;</title><id>a</id><link rel=\"enclosure\" href=\"{}\"/></entry></feed>", MAGNET);
            test_server::ok(t, "application/atom+xml", b.as_bytes());
        }
        "/not-a-feed" => test_server::ok(t, "text/html", b"<html><body>Hello</body></html>"),
        "/status" => head(t, "500 Internal Server Error", "Content-Length: 0\r\n"),
        "/torrent-huge" => head(t, "200 OK", "Content-Type: application/x-bittorrent\r\nContent-Length: 40000000\r\n"),
        "/torrent-html" => test_server::ok(t, "application/x-bittorrent", b"<html>not a torrent</html>"),
        "/hang-up" => {}
        _ => head(t, "404 Not Found", "Content-Length: 0\r\n"),
    }
}

/// What each one must end with: an error code (or its start), or entries.
#[derive(Clone, Copy)]
enum Want {
    Error(&'static str),
    Entries(usize, usize),
}

const CASES: &[(&str, bool, Want)] = &[
    ("/huge", true, Want::Error("big")),
    ("/endless", true, Want::Error("big")),
    ("/drip", true, Want::Error("slow")),
    ("/drip-head", true, Want::Error("slow")),
    ("/loop", true, Want::Error("redirects")),
    ("/to-localhost", true, Want::Error("home")),
    ("/to-private", true, Want::Error("home")),
    ("/to-link-local", true, Want::Error("home")),
    ("/to-other-loopback", true, Want::Error("home")),
    ("/to-this-pc-by-name", true, Want::Error("home")),
    ("/to-http", true, Want::Error("https")),
    ("/to-file", true, Want::Error("https")),
    ("/to-javascript", true, Want::Error("https")),
    ("/bomb", true, Want::Error("feed:")),
    ("/entities", true, Want::Entries(1, 1)),
    ("/deep", true, Want::Error("feed:")),
    ("/gzip", true, Want::Error("packed")),
    ("/broken-utf8", true, Want::Entries(1, 1)),
    ("/utf16", true, Want::Error("feed:")),
    // 7 titles with 8 links each. A raw <script> in a title leaves no text: those
    // without a usable link have nothing left to show and are left out.
    ("/ugly", true, Want::Entries(50, 56)),
    ("/many", true, Want::Entries(200, 200)),
    ("/doubles", true, Want::Entries(50, 50)),
    ("/atom", true, Want::Entries(1, 1)),
    ("/not-a-feed", true, Want::Error("feed:")),
    ("/status", true, Want::Error("status:500")),
    ("/hang-up", true, Want::Error("")),
    ("/torrent-huge", false, Want::Error("big")),
    ("/torrent-html", false, Want::Error("torrent")),
];

/// Everything the window could get from these entries is harmless.
fn harmless(e: &[Entry]) -> Result<(), String> {
    if e.len() > 200 {
        return Err(format!("{} entries", e.len()));
    }
    for x in e {
        if x.title.chars().any(hidden) || x.page.chars().any(hidden) || x.title.chars().count() > 300 {
            return Err(format!("a title with hidden signs or too long: {:?}", x.title.escape_debug().to_string().chars().take(80).collect::<String>()));
        }
        let l = x.link.to_ascii_lowercase();
        if !(l.is_empty() || l.starts_with("magnet:?") || (l.starts_with("https://") && !l.contains('\\'))) {
            return Err(format!("a link that mustn't be used: {:?}", l.chars().take(40).collect::<String>()));
        }
    }
    Ok(())
}

pub fn feeds_check(dir: &Path, exe: &Path, adapter: &str) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(dir.join("rules")).map_err(text)?;
    let lo = Ipv4Addr::LOCALHOST;
    let hits = Arc::new(AtomicUsize::new(0));
    let changes = Arc::new(AtomicU64::new(0));
    let port = Arc::new(AtomicUsize::new(0));
    let (h2, c2, p2) = (hits.clone(), changes.clone(), port.clone());
    let srv = test_server::serve(lo, move |path, t| {
        h2.fetch_add(1, Ordering::SeqCst);
        answer(path, t, p2.load(Ordering::SeqCst) as u16, &c2);
    })?;
    port.store(srv.port as usize, Ordering::SeqCst);
    let base = format!("https://127.0.0.1:{}", srv.port);
    let way = Arc::new(Way { via: None, resolve: Box::new(|_| Ok(vec![Ipv4Addr::LOCALHOST])), allow: Some(lo), own: vec![], trust: Trust::Only(srv.der.clone()) });
    let mut bad = 0;

    // 1. The box's reading code, all at once, as the box does it at most three at a time.
    let start = Instant::now();
    let runs: Vec<_> = CASES
        .iter()
        .map(|&(path, is_feed, want)| {
            let (url, way) = (format!("{base}{path}"), way.clone());
            std::thread::spawn(move || {
                let t0 = Instant::now();
                let r = if is_feed { fetch::feed(&url, &way) } else { fetch::torrent(&url, &way) };
                (path, want, r, t0.elapsed())
            })
        })
        .collect();
    let now = honryuu::unix_now();
    for run in runs {
        let (path, want, r, took) = run.join().map_err(|_| "a reading crashed")?;
        let in_time = took <= Duration::from_secs(feeds::SECONDS + 3);
        let (fine, what) = match (&r, want) {
            (Err(code), Want::Error(w)) => (code.starts_with(w) && code.len() <= 100, format!("refused: {}", feeds::reason(code))),
            (Ok(blob), Want::Entries(least, most)) => {
                let e = feeds::decode(blob, now);
                let checked = harmless(&e);
                let count = (least..=most).contains(&e.len());
                let ids: Vec<&str> = e.iter().map(|x| x.id.as_str()).collect();
                let missing = if count || most > 100 { String::new() } else { format!(" (there: {ids:?})") };
                (checked.is_ok() && count, format!("{} entries, {}{missing}", e.len(), checked.err().unwrap_or_else(|| "all harmless".into())))
            }
            (Ok(blob), Want::Error(w)) => (false, format!("READ ({} bytes), but should be refused with {w}", blob.len())),
            (Err(code), Want::Entries(..)) => (false, format!("REFUSED ({code}), but should be read")),
        };
        let fine = fine && in_time;
        bad += !fine as i32;
        println!("{}: {path}: {what}, in {:.1} s", if fine { "ok" } else { "BAD" }, took.as_secs_f32());
    }
    println!("all readings together: {:.1} s", start.elapsed().as_secs_f32());

    // 2. The download part's side: rules, doubles, a feed that changes all the time.
    let home = dir.join("rules");
    let mut f = Feeds::open(&home);
    let ask = |f: &mut Feeds, a: Ask, at: u64| f.apply(a, at).map(|_| ()).map_err(|e| format!("feeds: {e}"));
    let t0 = honryuu::unix_now();
    ask(&mut f, Ask::Switch(true), t0)?;
    ask(&mut f, Ask::Start(true), t0)?;
    ask(&mut f, Ask::AddFeed(format!("{base}/changing")), t0)?;
    ask(&mut f, Ask::AddFeed(format!("{base}/doubles?passkey=0123456789abcdef")), t0)?;
    let (changing, doubles) = (f.conf.feeds[0].id, f.conf.feeds[1].id);
    ask(&mut f, Ask::SaveRule(Rule { on: true, name: "all".into(), per_day: 0, ..Rule::default() }), t0 - 1)?;
    let mut at = t0;
    let mut first_day = 0;
    let started = Instant::now();
    for round in 0..120 {
        at += u64::from(feeds::FEWEST_MINUTES) * 60 + 1;
        let due = f.due(at);
        for (id, url) in due {
            let r = fetch::feed(&url, &way).map(|b| feeds::decode(&b, at));
            if let Ok(e) = &r {
                if let Err(e) = harmless(e) {
                    println!("BAD: rules round {round}: {e}");
                    bad += 1;
                }
            }
            let (new, then) = f.read(id, r, at, &|_| false);
            if at < t0 + 86_400 {
                first_day += new;
            }
            for feeds::Then::Add(n, _) in then {
                f.added(n, Ok(()));
            }
            if id == doubles && new > 1 {
                println!("BAD: the same title was taken {new} times");
                bad += 1;
            }
        }
    }
    let (_, f_changing) = (changing, f.live.get(&changing).map(|l| l.entries.len()).unwrap_or(0));
    let done_size = std::fs::metadata(home.join("feeds-done.txt")).map(|m| m.len()).unwrap_or(0);
    let conf = std::fs::read_to_string(home.join("feeds.conf")).unwrap_or_default();
    let fine = first_day <= feeds::MOST_A_DAY && f.found.len() <= feeds::MOST_WAITING && f_changing <= 200 && done_size < 1 << 20 && conf.contains("passkey=");
    bad += !fine as i32;
    println!(
        "{}: a feed that changes every time, read 120 times: {first_day} taken in the first day (at most {}), {} waiting, done list {done_size} bytes, in {:.1} s",
        if fine { "ok" } else { "BAD" },
        feeds::MOST_A_DAY,
        f.found.len(),
        started.elapsed().as_secs_f32()
    );
    let board = format!("{:?}", f.board(true, "up"));
    let hidden_key = !board.contains("passkey") && !board.contains("0123456789abcdef");
    bad += !hidden_key as i32;
    println!("{}: what the window gets holds no address, only the site's name", if hidden_key { "ok" } else { "BAD" });

    // 3. The real download part in its box.
    bad += boxed_round(dir, exe, adapter, &base, &hits)?;
    drop(srv);
    if bad > 0 { Err(format!("{bad} things went wrong")) } else { Ok(()) }
}

fn boxed_round(dir: &Path, exe: &Path, adapter: &str, base: &str, hits: &AtomicUsize) -> Result<i32, String> {
    let text = |e: std::io::Error| e.to_string();
    let home = dir.join("home");
    std::fs::create_dir_all(home.join("torrents")).map_err(text)?;
    let mut cfg = Config { download_dir: dir.join("downloads"), natpmp: false, manual_port: 41_997, dht: false, ..Config::default() };
    let stand_in = adapter != "none";
    if stand_in {
        cfg.vpn = honryuu::adapters::list().iter().find(|a| a.guid.eq_ignore_ascii_case(adapter)).map(honryuu::adapters::Fingerprint::of).ok_or("that adapter isn't there")?;
    } else {
        (cfg.vpn.guid, cfg.vpn.friendly_name, cfg.vpn.description) = ("{00000000-0000-0000-0000-00000000dead}".into(), "No such VPN".into(), "Made up for a test".into());
        if honryuu::adapters::find(&cfg.vpn).is_some() {
            return Err("the made-up VPN fits a real adapter".into());
        }
    }
    cfg.save(&home).map_err(text)?;
    grant_box(&home, &cfg, exe)?;
    {
        let mut f = Feeds::open(&home);
        let now = honryuu::unix_now();
        for a in [Ask::Switch(true), Ask::AddFeed(format!("{base}/ugly")), Ask::AddFeed(format!("{base}/drip"))] {
            f.apply(a, now).map_err(|e| format!("feeds: {e}"))?;
        }
    }
    let before = hits.load(Ordering::SeqCst);
    let r = super::Running::start(&home, &cfg, exe);
    let board = |r: &super::Running| r.view.lock().unwrap().feeds.clone();
    let mut bad = 0;
    let waited = if stand_in {
        // The box refuses this PC's own address: it never even connects.
        r.until("both feeds refused by the box", 90, |r| {
            let b = board(r);
            b.vpn == "up" && b.feeds.len() == 2 && b.feeds.iter().all(|f| f.said == feeds::reason("home") && !f.busy)
        })
    } else {
        r.until("the window told there's no VPN", 60, |r| board(r).vpn == "no-vpn").map(|_| std::thread::sleep(Duration::from_secs(5)))
    };
    let b = board(&r);
    let said: Vec<String> = b.feeds.iter().map(|f| f.said.clone()).collect();
    let fine = waited.is_ok() && hits.load(Ordering::SeqCst) == before && b.feeds.iter().all(|f| f.entries.is_empty());
    bad += !fine as i32;
    println!(
        "{}: in the box, {}: the window says VPN \"{}\", feeds say {:?}, {} connections to this PC{}",
        if fine { "ok" } else { "BAD" },
        if stand_in { "with a stand-in VPN" } else { "without a VPN" },
        b.vpn,
        said,
        hits.load(Ordering::SeqCst) - before,
        waited.err().map(|e| format!(" ({e})")).unwrap_or_default()
    );
    // It still answers at once.
    let (tx, rx) = std::sync::mpsc::channel();
    let t0 = Instant::now();
    let _ = r.tx.send(Command::Feeds { ask: Ask::Preview(Rule::default()), reply: tx });
    let answered = matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Ok(Answer::Preview(_))));
    bad += !answered as i32;
    println!("{}: the download part answers, in {} ms", if answered { "ok" } else { "BAD" }, t0.elapsed().as_millis());
    let t0 = Instant::now();
    r.end(false);
    let quick = t0.elapsed() < Duration::from_secs(10);
    bad += !quick as i32;
    println!("{}: closed in {} ms", if quick { "ok" } else { "BAD" }, t0.elapsed().as_millis());
    Ok(bad)
}
