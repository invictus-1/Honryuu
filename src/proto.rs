//! Messages between the supervisor and the boxed worker, one per line over
//! the worker's own pipes. No network port is ever opened for this.
//!
//! Every field that could contain spaces or bytes is hex-encoded. The
//! supervisor treats everything the worker says as possibly hostile: a
//! worker that has been broken into can only lie about its status, and the
//! supervisor checks the important things (sockets) with Windows itself.

use crate::hex;

/// Longest line accepted (a 32 MB torrent in hex, or a big torrent's resume data).
pub const MAX_LINE: usize = 72 * 1024 * 1024;

#[derive(Debug)]
pub enum ToWorker {
    /// Test runs only, before the first settings: one address the filter for
    /// private addresses lets through (the VPN's gateway).
    TestAllow(std::net::Ipv4Addr),
    /// The VPN's name server, our address on the VPN and the adapter number;
    /// None while the VPN is away: every name lookup then fails.
    Names(Option<(std::net::Ipv4Addr, std::net::Ipv4Addr, u32)>),
    /// libtorrent settings, "name=value" lines. The first one starts libtorrent.
    Settings(String),
    /// token: comes back with the answer. flags: the HR_ flags of wall.h.
    /// names: one line per file, empty = its own name. All empty = "".
    Add { token: u32, torrent: Vec<u8>, resume: Option<Vec<u8>>, save_path: String, flags: u32, prio: Vec<u8>, names: String },
    AddMagnet { token: u32, uri: String, save_path: String, flags: u32 },
    /// Look into a .torrent without adding it.
    Inspect { token: u32, torrent: Vec<u8> },
    /// "files", "trackers" or "people" of one torrent.
    Details { id: String, what: String },
    /// See hr_command in wall.h.
    Command { id: String, what: String, arg: u32 },
    Priorities { id: String, prio: Vec<u8> },
    Remove { id: String },
    Pause,
    Resume,
    Reannounce,
    SaveResume { only_if_needed: bool },
    Report,
    /// Read a feed (`feed` true) or fetch a .torrent from one, over https
    /// through the VPN. The address can hold a personal key: never logged.
    Fetch { token: u32, feed: bool, url: String },
    /// Read what a search source on this PC answered (`origin`, see search.rs). The
    /// supervisor fetched it, unread: it's read in the box, like a feed.
    Read { token: u32, origin: String, body: Vec<u8> },
    /// Box tests: try to read or write a file, or reach an address.
    ProbeRead(String),
    ProbeWrite(String),
    ProbeConnect(String),
    /// A .torrent for a file or folder inside the download folder. Trackers and web seeds:
    /// one per line, checked before (`making.rs`).
    Make { token: u32, path: String, trackers: String, web_seeds: String, private: bool },
    StopMaking(u32),
    /// The user's block list (`blocklist::encode`), empty for none.
    BlockList(Vec<u8>),
    Quit,
}

impl ToWorker {
    pub fn encode(&self) -> String {
        match self {
            ToWorker::TestAllow(a) => format!("test_allow {a}"),
            ToWorker::Names(None) => "names -".into(),
            ToWorker::Names(Some((s, l, i))) => format!("names {s} {l} {i}"),
            ToWorker::Settings(s) => format!("settings {}", hex::encode(s.as_bytes())),
            ToWorker::Add { token, torrent, resume, save_path, flags, prio, names } => format!(
                "add {token} {} {} {} {flags} {} {}",
                hex::encode(torrent),
                resume.as_ref().map(|r| hex::encode(r)).unwrap_or_else(|| "-".into()),
                hex::encode(save_path.as_bytes()),
                some(prio),
                some(names.as_bytes())
            ),
            ToWorker::AddMagnet { token, uri, save_path, flags } => {
                format!("add_magnet {token} {} {} {flags}", hex::encode(uri.as_bytes()), hex::encode(save_path.as_bytes()))
            }
            ToWorker::Inspect { token, torrent } => format!("inspect {token} {}", some(torrent)),
            ToWorker::Details { id, what } => format!("details {id} {what}"),
            ToWorker::Command { id, what, arg } => format!("command {id} {what} {arg}"),
            ToWorker::Priorities { id, prio } => format!("priorities {id} {}", some(prio)),
            ToWorker::Remove { id } => format!("remove {id}"),
            ToWorker::Pause => "pause".into(),
            ToWorker::Resume => "resume".into(),
            ToWorker::Reannounce => "reannounce".into(),
            ToWorker::SaveResume { only_if_needed } => format!("save_resume {}", *only_if_needed as u8),
            ToWorker::Report => "report".into(),
            ToWorker::Fetch { token, feed, url } => format!("fetch {token} {} {}", *feed as u8, hex::encode(url.as_bytes())),
            ToWorker::Read { token, origin, body } => format!("read {token} {} {}", hex::encode(origin.as_bytes()), some(body)),
            ToWorker::ProbeRead(p) => format!("probe_read {}", hex::encode(p.as_bytes())),
            ToWorker::ProbeWrite(p) => format!("probe_write {}", hex::encode(p.as_bytes())),
            ToWorker::ProbeConnect(a) => format!("probe_connect {}", hex::encode(a.as_bytes())),
            ToWorker::Make { token, path, trackers, web_seeds, private } => format!(
                "make {token} {} {} {} {}",
                hex::encode(path.as_bytes()),
                some(trackers.as_bytes()),
                some(web_seeds.as_bytes()),
                *private as u8
            ),
            ToWorker::StopMaking(t) => format!("stop_making {t}"),
            ToWorker::BlockList(b) => format!("block_list {}", some(b)),
            ToWorker::Quit => "quit".into(),
        }
    }

    pub fn decode(line: &str) -> Option<ToWorker> {
        let mut it = line.split(' ');
        let cmd = it.next()?;
        let m = match cmd {
            "test_allow" => ToWorker::TestAllow(it.next()?.parse().ok()?),
            "names" => match it.next()? {
                "-" => ToWorker::Names(None),
                s => ToWorker::Names(Some((s.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?))),
            },
            "settings" => ToWorker::Settings(hex::decode_str(it.next()?)?),
            "add" => {
                let token = it.next()?.parse().ok()?;
                let torrent = hex::decode(it.next()?)?;
                let r = it.next()?;
                let resume = if r == "-" { None } else { Some(hex::decode(r)?) };
                let save_path = hex::decode_str(it.next()?)?;
                ToWorker::Add { token, torrent, resume, save_path, flags: it.next()?.parse().ok()?, prio: unsome(it.next()?)?, names: String::from_utf8(unsome(it.next()?)?).ok()? }
            }
            "add_magnet" => ToWorker::AddMagnet {
                token: it.next()?.parse().ok()?,
                uri: hex::decode_str(it.next()?)?,
                save_path: hex::decode_str(it.next()?)?,
                flags: it.next()?.parse().ok()?,
            },
            "inspect" => ToWorker::Inspect { token: it.next()?.parse().ok()?, torrent: unsome(it.next()?)? },
            "details" => ToWorker::Details { id: id(it.next()?.into())?, what: it.next()?.into() },
            "command" => ToWorker::Command { id: id(it.next()?.into())?, what: it.next()?.into(), arg: it.next()?.parse().ok()? },
            "priorities" => ToWorker::Priorities { id: id(it.next()?.into())?, prio: unsome(it.next()?)? },
            "remove" => ToWorker::Remove { id: id(it.next()?.into())? },
            "pause" => ToWorker::Pause,
            "resume" => ToWorker::Resume,
            "reannounce" => ToWorker::Reannounce,
            "save_resume" => ToWorker::SaveResume { only_if_needed: it.next()? == "1" },
            "report" => ToWorker::Report,
            "read" => ToWorker::Read { token: it.next()?.parse().ok()?, origin: hex::decode_str(it.next()?)?, body: unsome(it.next()?)? },
            "fetch" => ToWorker::Fetch { token: it.next()?.parse().ok()?, feed: it.next()? == "1", url: hex::decode_str(it.next()?)? },
            "probe_read" => ToWorker::ProbeRead(hex::decode_str(it.next()?)?),
            "probe_write" => ToWorker::ProbeWrite(hex::decode_str(it.next()?)?),
            "probe_connect" => ToWorker::ProbeConnect(hex::decode_str(it.next()?)?),
            "make" => ToWorker::Make {
                token: it.next()?.parse().ok()?,
                path: hex::decode_str(it.next()?)?,
                trackers: String::from_utf8(unsome(it.next()?)?).ok()?,
                web_seeds: String::from_utf8(unsome(it.next()?)?).ok()?,
                private: it.next()? == "1",
            },
            "stop_making" => ToWorker::StopMaking(it.next()?.parse().ok()?),
            "block_list" => ToWorker::BlockList(unsome(it.next()?)?),
            "quit" => ToWorker::Quit,
            _ => return None,
        };
        if it.next().is_some() {
            return None;
        }
        Some(m)
    }
}

#[derive(Debug)]
pub enum FromWorker {
    /// With the version it was built as: a download part from another version mustn't run.
    Ready(String),
    Started,
    Added(u32, String),
    AddFailed(u32, String),
    Inspected(u32, Result<Vec<u8>, String>),
    /// Pieces done of all.
    Making(u32, u32, u32),
    Made(u32, Result<Vec<u8>, String>),
    /// A feed's entries (`feeds::encode`) or a .torrent's bytes; or a short code word why not.
    Fetched(u32, Result<Vec<u8>, String>),
    Event { kind: String, text: String, blob: Option<Vec<u8>> },
    Probe(String),
    Error(String),
}

impl FromWorker {
    pub fn encode(&self) -> String {
        match self {
            FromWorker::Ready(v) => format!("ready {v}"),
            FromWorker::Started => "started".into(),
            FromWorker::Added(t, id) => format!("added {t} {}", hex::encode(id.as_bytes())),
            FromWorker::AddFailed(t, e) => format!("add_failed {t} {}", hex::encode(e.as_bytes())),
            FromWorker::Inspected(t, Ok(b)) => format!("inspected {t} ok {}", some(b)),
            FromWorker::Inspected(t, Err(e)) => format!("inspected {t} bad {}", some(e.as_bytes())),
            FromWorker::Making(t, done, all) => format!("making {t} {done} {all}"),
            FromWorker::Made(t, Ok(b)) => format!("made {t} ok {}", some(b)),
            FromWorker::Made(t, Err(e)) => format!("made {t} bad {}", some(e.as_bytes())),
            FromWorker::Fetched(t, Ok(b)) => format!("fetched {t} ok {}", some(b)),
            FromWorker::Fetched(t, Err(e)) => format!("fetched {t} bad {}", some(e.as_bytes())),
            FromWorker::Event { kind, text, blob } => format!(
                "ev {} {} {}",
                hex::encode(kind.as_bytes()),
                hex::encode(text.as_bytes()),
                blob.as_ref().map(|b| hex::encode(b)).unwrap_or_else(|| "-".into())
            ),
            FromWorker::Probe(r) => format!("probe {}", hex::encode(r.as_bytes())),
            FromWorker::Error(e) => format!("error {}", hex::encode(e.as_bytes())),
        }
    }

    pub fn decode(line: &str) -> Option<FromWorker> {
        let mut it = line.split(' ');
        let m = match it.next()? {
            // Older ones said no version at all.
            "ready" => FromWorker::Ready(it.next().filter(|v| v.len() <= 20 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))).unwrap_or("").to_string()),
            "started" => FromWorker::Started,
            "added" => FromWorker::Added(it.next()?.parse().ok()?, id(hex::decode_str(it.next()?)?)?),
            "add_failed" => FromWorker::AddFailed(it.next()?.parse().ok()?, clean(hex::decode_str(it.next()?)?, 500)),
            "inspected" => {
                let token = it.next()?.parse().ok()?;
                let good = it.next()? == "ok";
                let b = unsome(it.next()?)?;
                FromWorker::Inspected(token, if good { Ok(b) } else { Err(clean(String::from_utf8_lossy(&b).into_owned(), 500)) })
            }
            "making" => FromWorker::Making(it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?),
            "made" => {
                let token = it.next()?.parse().ok()?;
                let good = it.next()? == "ok";
                let b = unsome(it.next()?)?;
                FromWorker::Made(token, if good { Ok(b) } else { Err(clean(String::from_utf8_lossy(&b).into_owned(), 500)) })
            }
            "fetched" => {
                let token = it.next()?.parse().ok()?;
                let good = it.next()? == "ok";
                let b = unsome(it.next()?)?;
                FromWorker::Fetched(token, if good { Ok(b) } else { Err(clean(String::from_utf8_lossy(&b).into_owned(), 100)) })
            }
            "ev" => {
                let kind = hex::decode_str(it.next()?)?;
                let text = hex::decode_str(it.next()?)?;
                let b = it.next()?;
                let blob = if b == "-" { None } else { Some(hex::decode(b)?) };
                if kind.len() > 32 || text.len() > 4096 {
                    return None;
                }
                FromWorker::Event { kind: clean(kind, 32), text: clean(text, 4096), blob }
            }
            "probe" => FromWorker::Probe(clean(hex::decode_str(it.next()?)?, 500)),
            "error" => FromWorker::Error(clean(hex::decode_str(it.next()?)?, 500)),
            _ => return None,
        };
        if it.next().is_some() {
            return None;
        }
        Some(m)
    }
}

/// What the worker says may end up in the log and the window: no line breaks,
/// no control characters, none of the invisible signs that turn text around,
/// and not endlessly long.
pub fn clean(s: String, max: usize) -> String {
    let bad = is_hidden;
    if s.len() <= max && !s.contains(bad) {
        return s;
    }
    s.chars().take(max).map(|c| if bad(c) { '?' } else { c }).collect()
}

/// Signs nobody sees: control characters and the ones that turn text around.
pub fn is_hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Bytes as hex, "-" for none (an empty field would be lost).
fn some(b: &[u8]) -> String {
    if b.is_empty() { "-".into() } else { hex::encode(b) }
}

fn unsome(s: &str) -> Option<Vec<u8>> {
    if s == "-" { Some(Vec::new()) } else { hex::decode(s) }
}

/// A torrent's id: 40 or 64 hex digits and nothing else.
fn id(s: String) -> Option<String> {
    (matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

/// Reads the next line of at most `max` bytes; a longer one is passed over.
/// Returns None at the end.
pub fn read_line<R: std::io::BufRead>(r: &mut R, max: usize) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = r.fill_buf()?;
        if chunk.is_empty() {
            return Ok(if buf.is_empty() { None } else { Some(String::from_utf8_lossy(&buf).into_owned()) });
        }
        let end = chunk.iter().position(|&b| b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        if too_long || buf.len() + part.len() > max {
            too_long = true;
            buf = Vec::new();
        } else {
            buf.extend_from_slice(part);
        }
        let n = part.len() + end.is_some() as usize;
        r.consume(n);
        if end.is_some() {
            if !too_long {
                if buf.last() == Some(&b'\r') {
                    buf.pop();
                }
                return Ok(Some(String::from_utf8_lossy(&buf).into_owned()));
            }
            too_long = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let m = ToWorker::Add { token: 7, torrent: vec![1, 2, 3], resume: None, save_path: "C:\\x y".into(), flags: 5, prio: vec![4, 0], names: "\nb 水".into() };
        match ToWorker::decode(&m.encode()).unwrap() {
            ToWorker::Add { token, torrent, resume, save_path, flags, prio, names } => {
                assert_eq!((token, flags, prio, names.as_str()), (7, 5, vec![4, 0], "\nb 水"));
                assert_eq!(torrent, vec![1, 2, 3]);
                assert!(resume.is_none());
                assert_eq!(save_path, "C:\\x y");
            }
            _ => panic!(),
        }
        assert!(FromWorker::decode("ev zz 00 -").is_none());
        assert!(FromWorker::decode("ready 1.0.0 extra").is_none());
        assert!(matches!(FromWorker::decode(&FromWorker::Ready("1.0.0".into()).encode()), Some(FromWorker::Ready(v)) if v == "1.0.0"));
        // An older one, and one that says something odd: both count as another version.
        assert!(matches!(FromWorker::decode("ready"), Some(FromWorker::Ready(v)) if v.is_empty()));
        assert!(matches!(FromWorker::decode("ready 1.0\u{202e}"), Some(FromWorker::Ready(v)) if v.is_empty()));
        let f = ToWorker::Fetch { token: 3, feed: true, url: "https://a.example/rss?key=x y".into() };
        assert!(matches!(ToWorker::decode(&f.encode()), Some(ToWorker::Fetch { token: 3, feed: true, url }) if url == "https://a.example/rss?key=x y"));
        let r = FromWorker::Fetched(4, Err("status:404".into()));
        assert!(matches!(FromWorker::decode(&r.encode()), Some(FromWorker::Fetched(4, Err(e))) if e == "status:404"));
        let r = FromWorker::Fetched(5, Ok(vec![]));
        assert!(matches!(FromWorker::decode(&r.encode()), Some(FromWorker::Fetched(5, Ok(b))) if b.is_empty()));
        let e = FromWorker::Event { kind: "listen_ok".into(), text: "tcp 1.2.3.4 5".into(), blob: Some(vec![9]) };
        assert!(matches!(FromWorker::decode(&e.encode()), Some(FromWorker::Event { .. })));
        let m = ToWorker::Make { token: 3, path: "D:\\水 x".into(), trackers: "udp://a.example:1\nhttps://b.example/".into(), web_seeds: String::new(), private: true };
        assert!(matches!(ToWorker::decode(&m.encode()), Some(ToWorker::Make { token: 3, path, trackers, web_seeds, private: true }) if path == "D:\\水 x" && trackers.lines().count() == 2 && web_seeds.is_empty()));
        assert!(matches!(ToWorker::decode("stop_making 3"), Some(ToWorker::StopMaking(3))));
        assert!(matches!(FromWorker::decode(&FromWorker::Making(3, 5, 9).encode()), Some(FromWorker::Making(3, 5, 9))));
        assert!(matches!(FromWorker::decode(&FromWorker::Made(3, Err("stopped\nx".into())).encode()), Some(FromWorker::Made(3, Err(e))) if e == "stopped?x"));
        assert!(matches!(FromWorker::decode(&FromWorker::Made(3, Ok(vec![1])).encode()), Some(FromWorker::Made(3, Ok(b))) if b == [1]));
    }

    #[test]
    fn too_long_lines_are_passed_over() {
        // Read in pieces of 3, so that lines end in and between them.
        let mut r = std::io::BufReader::with_capacity(3, &b"one\r\n12345678\n123456789\n\ntwo\n123456789012345\r\nthree\n1234567890"[..]);
        let lines: Vec<String> = std::iter::from_fn(|| read_line(&mut r, 8).unwrap()).collect();
        assert_eq!(lines, ["one", "12345678", "", "two", "three"]);
    }
}
