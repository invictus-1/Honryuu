//! Moving in from qBittorrent. It keeps two small files per torrent in
//! "BT_backup": "<id>.torrent" and "<id>.fastresume" (how far it is, its folder,
//! its labels). They're only ever read, into memory; nothing is written there.
//!
//! The .fastresume is read here and not in the box, because it decides which
//! folders the box gets into. This reader can't overrun anything, and what it
//! finds is checked like everything else that comes from outside. The .torrent
//! itself is still looked into by the box only.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use crate::store::{self, NotOk, Prefs};

/// No torrent or progress file is bigger than this.
const BIGGEST: u64 = 32 * 1024 * 1024;
/// For all of them together, in memory.
const MOST: usize = 512 * 1024 * 1024;
const MOST_TORRENTS: usize = 20_000;
/// qBittorrent's ending for files that aren't complete yet.
pub const UNFINISHED: &str = ".!qB";

// ---------- the format: numbers, texts, lists and dictionaries ----------

#[derive(Debug)]
enum Kind<'a> {
    Int(i64),
    Text(&'a [u8]),
    List(Vec<Value<'a>>),
    Dict(Vec<(&'a [u8], Value<'a>)>),
}

#[derive(Debug)]
struct Value<'a> {
    kind: Kind<'a>,
    /// Where it stands, to copy it unchanged.
    at: Range<usize>,
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    /// How many values may still come, so a small file can't fill the memory.
    left: usize,
}

impl<'a> Reader<'a> {
    fn all(b: &'a [u8]) -> Option<Value<'a>> {
        let mut r = Reader { b, at: 0, left: 1_000_000 };
        let v = r.value(0)?;
        (r.at == b.len()).then_some(v)
    }

    fn number(&mut self, end: u8) -> Option<i64> {
        let from = self.at;
        let n = self.b.get(from..)?.iter().take(21).position(|c| *c == end)?;
        self.at = from + n + 1;
        let t = std::str::from_utf8(&self.b[from..from + n]).ok()?;
        t.bytes().all(|c| c.is_ascii_digit() || c == b'-').then(|| t.parse().ok()).flatten()
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let n = usize::try_from(self.number(b':')?).ok()?;
        let t = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(t)
    }

    fn value(&mut self, depth: u32) -> Option<Value<'a>> {
        self.left = self.left.checked_sub(1)?;
        if depth > 50 {
            return None;
        }
        let from = self.at;
        let kind = match self.b.get(from)? {
            b'i' => {
                self.at += 1;
                Kind::Int(self.number(b'e')?)
            }
            b'l' => {
                self.at += 1;
                let mut l = Vec::new();
                while *self.b.get(self.at)? != b'e' {
                    l.push(self.value(depth + 1)?);
                }
                self.at += 1;
                Kind::List(l)
            }
            b'd' => {
                self.at += 1;
                let mut d = Vec::new();
                while *self.b.get(self.at)? != b'e' {
                    let k = self.text()?;
                    d.push((k, self.value(depth + 1)?));
                }
                self.at += 1;
                Kind::Dict(d)
            }
            b'0'..=b'9' => Kind::Text(self.text()?),
            _ => return None,
        };
        Some(Value { kind, at: from..self.at })
    }
}

impl<'a> Value<'a> {
    fn get(&self, key: &str) -> Option<&Value<'a>> {
        let Kind::Dict(d) = &self.kind else { return None };
        d.iter().find(|(k, _)| *k == key.as_bytes()).map(|(_, v)| v)
    }

    fn int(&self, key: &str) -> i64 {
        if let Some(Kind::Int(n)) = self.get(key).map(|v| &v.kind) { *n } else { 0 }
    }

    fn bytes(&self, key: &str) -> &'a [u8] {
        if let Some(Kind::Text(t)) = self.get(key).map(|v| &v.kind) { t } else { &[] }
    }

    fn text(&self, key: &str) -> String {
        String::from_utf8_lossy(self.bytes(key)).into_owned()
    }

    fn list(&self, key: &str) -> &[Value<'a>] {
        if let Some(Kind::List(l)) = self.get(key).map(|v| &v.kind) { l } else { &[] }
    }
}

/// A text as it stands in such a file.
fn put(out: &mut Vec<u8>, t: &[u8]) {
    out.extend_from_slice(format!("{}:", t.len()).as_bytes());
    out.extend_from_slice(t);
}

// ---------- one torrent ----------

/// What qBittorrent knows about one torrent.
#[derive(Debug)]
pub struct Old {
    /// The torrent with the trackers it has now. Empty for a magnet link that
    /// doesn't know its files yet.
    pub torrent: Vec<u8>,
    pub magnet: String,
    /// For libtorrent, which made it and checks that it belongs to the torrent.
    pub resume: Vec<u8>,
    pub prefs: Prefs,
    /// Files with another name than in the torrent, empty = the same.
    pub names: Vec<String>,
    /// Its own name, if nobody gave it another one.
    pub called: String,
    /// How many pieces are there, in ppm.
    pub ppm: u32,
    /// Its files as libtorrent sees them, with their numbers, fillers left out.
    pub listed: Option<Vec<(usize, String)>>,
    /// What was read, to see later whether it's still the same.
    seen: Vec<u8>,
    file: PathBuf,
}

/// Why one can't come along, in plain words for the page.
pub type Why = &'static str;

const UNREADABLE: Why = "Its files in qBittorrent can't be read.";
const ELSEWHERE: Why = "One of its files is kept in another place than the rest.";

fn read(path: &Path) -> Result<Vec<u8>, Why> {
    let m = fs::metadata(path).ok().filter(|m| m.is_file()).ok_or(UNREADABLE)?;
    if m.len() > BIGGEST {
        return Err("What qBittorrent noted about it is too big for Honryuu.");
    }
    fs::read(path).map_err(|_| UNREADABLE)
}

/// A relative path that stays below its folder and that Windows takes literally.
pub fn name_ok(rel: &str) -> bool {
    let odd = |c: char| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*' | '/') || c.is_control();
    let device = |part: &str| {
        let stem = part.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || (stem.strip_prefix("COM").or(stem.strip_prefix("LPT"))).is_some_and(|n| n.chars().count() == 1 && n.contains(|c: char| c.is_ascii_digit() || "¹²³".contains(c)))
    };
    !rel.is_empty()
        && rel.len() <= 2000
        && !rel.contains(odd)
        && rel.split('\\').all(|p| !p.is_empty() && !p.ends_with([' ', '.']) && !device(p))
        && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
}

/// Whether libtorrent's note says that at least one piece had arrived.
pub(crate) fn has_pieces(resume: &[u8]) -> bool {
    Reader::all(resume).is_some_and(|r| r.bytes("pieces").iter().any(|b| b & 1 == 1))
}

pub(crate) fn reserved_top(torrent: &[u8]) -> Option<String> {
    let t = Reader::all(torrent)?;
    let info = t.get("info")?;
    let name = std::str::from_utf8(info.bytes("name")).ok()?;
    (name_ok(name) && !name.contains('\\') && !name.contains(crate::proto::is_hidden)
        && name.chars().count() <= 200 && info.get("name.utf-8").is_none()).then(|| name.to_string())
}

impl Old {
    fn from(file: PathBuf, seen: Vec<u8>, stored: Option<Vec<u8>>) -> Result<Old, Why> {
        let torrent: Vec<u8>;
        let (magnet, prefs, names, ppm, called);
        {
            let r = Reader::all(&seen).filter(|r| matches!(r.kind, Kind::Dict(_))).ok_or(UNREADABLE)?;
            let trackers: Vec<Vec<&[u8]>> = r
                .list("trackers")
                .iter()
                .take(100)
                .filter_map(|t| if let Kind::List(l) = &t.kind { Some(l) } else { None })
                .map(|l| l.iter().take(100).filter_map(|t| if let Kind::Text(t) = t.kind { Some(t) } else { None }).filter(|t| !t.is_empty() && t.len() < 4000).collect())
                .filter(|l: &Vec<_>| !l.is_empty())
                .collect();
            let mut made = when(&r, "creation date");
            torrent = match stored {
                Some(t) => {
                    made = Reader::all(&t).map_or(0, |t| when(&t, "creation date"));
                    with_trackers(&t, &seen, &r, &trackers).ok_or(UNREADABLE)?
                }
                // It can also be in the one file.
                None if r.get("info").is_some() => with_trackers(&seen, &seen, &r, &trackers).ok_or(UNREADABLE)?,
                None => Vec::new(),
            };
            let name = clean_name(&r.text("qBt-name"));
            magnet = if torrent.is_empty() { magnet_link(&r, &name, &trackers).ok_or(UNREADABLE)? } else { String::new() };
            (names, prefs) = (names_of(&r)?, Prefs { created: made, ..prefs_of(&r, name) });
            called = clean_name(&r.text("name"));
            let p = r.bytes("pieces");
            let (have, all) = if r.int("file-version") >= 2 {
                // Eight to a byte, and the last byte may be half used.
                let all = Reader::all(&torrent).and_then(|t| t.get("info").map(|i| i.bytes("pieces").len() / 20)).filter(|n| *n > 0);
                let have = p.iter().map(|b| b.count_ones() as usize).sum::<usize>();
                (have, all.unwrap_or(p.len() * 8).max(have))
            } else {
                (p.iter().filter(|b| **b & 1 == 1).count(), p.len())
            };
            ppm = if all == 0 { 0 } else { (have as u64 * 1_000_000 / all as u64) as u32 };
        }
        let resume = if torrent.is_empty() { Vec::new() } else { seen.clone() };
        Ok(Old { torrent, magnet, resume, prefs, names, called, ppm, listed: None, seen, file })
    }

    /// Another name than the one in the torrent.
    fn renamed(&self, n: usize) -> Option<String> {
        self.names.get(n).filter(|n| !n.is_empty()).cloned()
    }

    /// False once qBittorrent has written its file again.
    pub fn same(&self) -> bool {
        read(&self.file).is_ok_and(|b| b == self.seen)
    }
}

fn clean_name(n: &str) -> String {
    crate::proto::clean(n.trim().into(), 300)
}

/// The torrent again, but with the trackers and web seeds it has now: what's in
/// the stored .torrent can be older, or missing after a magnet link.
fn with_trackers(torrent: &[u8], seen: &[u8], r: &Value, trackers: &[Vec<&[u8]>]) -> Option<Vec<u8>> {
    let t = Reader::all(torrent)?;
    let info = t.get("info").filter(|i| matches!(i.kind, Kind::Dict(_)))?;
    let mut out = b"d".to_vec();
    if let Some(first) = trackers.first().and_then(|l| l.first()) {
        put(&mut out, b"announce");
        put(&mut out, first);
        put(&mut out, b"announce-list");
        out.push(b'l');
        for tier in trackers {
            out.push(b'l');
            tier.iter().for_each(|t| put(&mut out, t));
            out.push(b'e');
        }
        out.push(b'e');
    }
    put(&mut out, b"info");
    out.extend_from_slice(&torrent[info.at.clone()]);
    if let Some(l) = t.get("piece layers") {
        put(&mut out, b"piece layers");
        out.extend_from_slice(&torrent[l.at.clone()]);
    }
    if let Some(u) = r.get("url-list").filter(|u| matches!(&u.kind, Kind::List(l) if !l.is_empty())) {
        put(&mut out, b"url-list");
        out.extend_from_slice(&seen[u.at.clone()]);
    }
    out.push(b'e');
    Some(out)
}

fn magnet_link(r: &Value, name: &str, trackers: &[Vec<&[u8]>]) -> Option<String> {
    let safe = |b: &[u8]| b.iter().map(|c| if c.is_ascii_alphanumeric() { (*c as char).to_string() } else { format!("%{c:02X}") }).collect::<String>();
    let (v1, v2) = (r.bytes("info-hash"), r.bytes("info-hash2"));
    let mut ids = Vec::new();
    if v1.len() == 20 && v1.iter().any(|b| *b != 0) {
        ids.push(format!("xt=urn:btih:{}", crate::hex::encode(v1)));
    }
    if v2.len() == 32 && v2.iter().any(|b| *b != 0) {
        ids.push(format!("xt=urn:btmh:1220{}", crate::hex::encode(v2)));
    }
    if ids.is_empty() {
        return None;
    }
    let mut m = format!("magnet:?{}", ids.join("&"));
    if !name.is_empty() {
        m += &format!("&dn={}", safe(name.as_bytes()));
    }
    for t in trackers.iter().flatten().take(50) {
        m += &format!("&tr={}", safe(t));
    }
    Some(m)
}

fn names_of(r: &Value) -> Result<Vec<String>, Why> {
    let mut names = Vec::new();
    for n in r.list("mapped_files") {
        let Kind::Text(n) = n.kind else { return Err(UNREADABLE) };
        let n = std::str::from_utf8(n).map_err(|_| UNREADABLE)?.replace('/', "\\");
        if !n.is_empty() && !name_ok(&n) {
            return Err(ELSEWHERE);
        }
        names.push(n);
    }
    Ok(if names.iter().all(String::is_empty) { Vec::new() } else { names })
}

fn when(v: &Value, key: &str) -> u64 {
    u64::try_from(v.int(key)).unwrap_or(0).min(crate::unix_now())
}

fn prefs_of(r: &Value, name: String) -> Prefs {
    let paused = r.int("paused") != 0;
    let auto = r.int("auto_managed") != 0;
    let mut folder = r.text("save_path");
    if folder.is_empty() {
        folder = r.text("qBt-savePath");
    }
    let mut labels: Vec<String> = std::iter::once(r.text("qBt-category"))
        .chain(r.list("qBt-tags").iter().filter_map(|t| if let Kind::Text(t) = t.kind { Some(String::from_utf8_lossy(t).into_owned()) } else { None }))
        .filter_map(|l| store::label(&l))
        .take(20)
        .collect();
    labels.sort();
    labels.dedup();
    let prio: Vec<u8> = r.list("file_priority").iter().map(|p| if let Kind::Int(n) = p.kind { n.clamp(0, 7) as u8 } else { 4 }).collect();
    Prefs {
        added: when(r, "added_time"),
        finished: when(r, "completed_time"),
        folder: store::tidy(Path::new(&folder.replace('/', "\\"))),
        // Paused and left to the queue means that it's only waiting.
        paused: paused && !auto,
        forced: !paused && !auto,
        in_order: r.int("sequential_download") != 0,
        had: (u64::try_from(r.int("total_downloaded")).unwrap_or(0), u64::try_from(r.int("total_uploaded")).unwrap_or(0)),
        prio: if prio.iter().all(|p| *p == 4) { Vec::new() } else { prio },
        labels,
        name,
        ..Prefs::default()
    }
}

// ---------- what it counted in all ----------

/// Down and up since it was first used, also of torrents removed long ago.
pub fn totals(file: &Path) -> Option<(u64, u64)> {
    if store::on_the_network(&file.to_string_lossy()) {
        return None;
    }
    totals_in(&read(file).ok()?)
}

/// `[Stats] AllStats=@Variant(...)`: a table as Qt writes it, with every byte
/// that isn't a plain letter as \0 or \x1c.
fn totals_in(ini: &[u8]) -> Option<(u64, u64)> {
    let mut here = false;
    let mut found = None;
    for line in ini.split(|b| *b == b'\n') {
        let line = line.trim_ascii();
        if line.starts_with(b"[") {
            here = line == b"[Stats]";
        } else if let (true, Some(v)) = (here, line.strip_prefix(b"AllStats=")) {
            found = Some(v);
        }
    }
    let v = unescape(found?)?;
    let mut b = v.strip_prefix(b"@Variant(")?.strip_suffix(b")")?;
    let mut take = |n: usize| {
        let (a, rest) = b.split_at_checked(n)?;
        b = rest;
        Some(a)
    };
    let mut number = |n: usize| Some(take(n)?.iter().fold(0u64, |a, x| a << 8 | *x as u64));
    // Kind 28 or 8: a table, sorted or not. Each name in UTF-16, then its value.
    if !matches!(number(4)?, 28 | 8) {
        return None;
    }
    let (mut down, mut up) = (None, None);
    for _ in 0..number(4)?.min(100) {
        let long = number(4)? as usize;
        if long > 1000 || long % 2 != 0 {
            return None;
        }
        let mut name = String::new();
        for _ in 0..long / 2 {
            name.push(char::from_u32(number(2)? as u32)?);
        }
        let value = match number(4)? {
            2 | 3 => number(4)?, // 32 bits
            4 | 5 => number(8)?, // 64 bits
            _ => return None,
        };
        // Less than zero or more than anybody ever had (1 EiB) isn't a count.
        let value = Some(value).filter(|v| *v < 1 << 60);
        match name.as_str() {
            "AlltimeDL" => down = value,
            "AlltimeUL" => up = value,
            _ => {}
        }
    }
    Some((down?, up?)).filter(|t| *t != (0, 0))
}

fn unescape(v: &[u8]) -> Option<Vec<u8>> {
    // Newer versions write letters above 127 as UTF-8, older ones never do.
    let v: Vec<char> = std::str::from_utf8(v).map_or_else(|_| v.iter().map(|b| *b as char).collect(), |s| s.chars().collect());
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(c) = v.get(at) {
        at += 1;
        if *c == '"' {
            continue;
        }
        if *c != '\\' {
            out.push(u8::try_from(*c as u32).ok()?);
            continue;
        }
        let c = *v.get(at)?;
        // A number starts here if it's octal, else one further.
        at += !('0'..='7').contains(&c) as usize;
        let mut digits = |base: u32| {
            let mut n = 0u32;
            while let Some(d) = v.get(at).and_then(|c| c.to_digit(base)) {
                n = n.checked_mul(base)?.checked_add(d)?;
                at += 1;
            }
            u8::try_from(n).ok()
        };
        out.push(match c {
            'x' => digits(16)?,
            '0'..='7' => digits(8)?,
            'a' => 7,
            'b' => 8,
            't' => 9,
            'n' => 10,
            'v' => 11,
            'f' => 12,
            'r' => 13,
            '"' | '\\' => c as u8,
            _ => return None,
        });
    }
    Some(out)
}

// ---------- all of them ----------

pub enum Found {
    /// No qBittorrent here, or nothing in it.
    Nothing,
    /// Its newer way of keeping the list, in one database.
    Database,
    List(Vec<Result<Old, (String, Why)>>),
}

/// Everything in qBittorrent's folder, in the order of its queue.
pub fn look(folder: &Path, mut step: impl FnMut(usize, usize)) -> Found {
    let dir = folder.join("BT_backup");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .map(|rd| rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("fastresume"))).take(MOST_TORRENTS).collect())
        .unwrap_or_default();
    // After switching to the database, the old files stay where they were.
    let age = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    if files.iter().filter_map(|f| age(f)).max() < age(&folder.join("torrents.db")) {
        return Found::Database;
    }
    if files.is_empty() {
        return if folder.join("torrents.db").is_file() { Found::Database } else { Found::Nothing };
    }
    let order = read(&dir.join("queue")).map_or_else(|_| String::new(), |b| String::from_utf8_lossy(&b).into_owned());
    let place: HashMap<&str, usize> = order.lines().enumerate().map(|(n, l)| (l.trim(), n)).collect();
    files.sort_by_cached_key(|f| {
        let stem = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        (place.get(stem.as_str()).copied().unwrap_or(usize::MAX), f.clone())
    });
    let all = files.len();
    let mut bytes = 0;
    Found::List(
        files
            .into_iter()
            .enumerate()
            .map(|(n, f)| {
                step(n, all);
                let file = f.file_stem().unwrap_or_default().to_string_lossy().chars().take(8).collect::<String>();
                let torrent = f.with_extension("torrent");
                let mut called = format!("Unknown ({file}…)");
                let r = read(&f).and_then(|seen| {
                    if let Some(r) = Reader::all(&seen) {
                        let names = [r.text("qBt-name"), r.text("name")];
                        called = names.iter().map(|n| clean_name(n)).find(|n| !n.is_empty()).unwrap_or(called.clone());
                    }
                    // There but unreadable isn't the same as a magnet link without one.
                    let t = if torrent.exists() { Some(read(&torrent)?) } else { None };
                    Old::from(f, seen, t)
                });
                if let Ok(o) = &r {
                    bytes += o.torrent.len() + o.resume.len() + o.seen.len();
                }
                r.and_then(|o| if bytes > MOST { Err("There are too many at once. Move the others first, then look again.") } else { Ok(o) }).map_err(|e| (called, e))
            })
            .collect(),
    )
}

/// For each folder (in small letters), what the torrents saved there have put
/// into it: names at the top only.
pub type Tops = HashMap<String, HashSet<String>>;

pub fn tops<'a>(all: impl Iterator<Item = &'a Old>) -> Tops {
    let mut t = Tops::new();
    for old in all {
        let mine = t.entry(old.prefs.folder.to_string_lossy().to_lowercase()).or_default();
        for f in files_of(&old.torrent).unwrap_or_default().into_iter().enumerate().filter(|(_, f)| !f.filler).map(|(n, f)| old.renamed(n).unwrap_or(f.path)) {
            let top = f.split('\\').next().unwrap_or("").to_lowercase();
            if !mine.contains(&top) {
                mine.insert(format!("{top}{}", UNFINISHED.to_lowercase()));
                mine.insert(top);
            }
        }
    }
    t
}

/// No part of it is a link to another place. Asked from the drive down, and
/// the first link ends it, so nothing behind one is ever touched: it could be
/// on the network. `known` are folders that were looked at before.
pub fn no_links(path: &Path, known: &mut HashSet<PathBuf>) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let mut at = PathBuf::new();
    for c in path.components() {
        at.push(c);
        if !matches!(c, Component::Normal(_)) || known.contains(&at) {
            continue;
        }
        match fs::symlink_metadata(&at) {
            Ok(m) if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => return false,
            Ok(m) if m.is_dir() => drop(known.insert(at.clone())),
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => return false,
        }
    }
    true
}

/// What the box gets for a torrent that moves in: its whole folder if only
/// torrents are in there, otherwise only the torrent's own files. Which files
/// those are is worked out here: the box mustn't be able to ask for others.
/// Nothing touches the folder before it's clear that it isn't on the network:
/// even asking whether it exists would go past the VPN.
pub fn places(old: &Old, tops: &Tops) -> Result<Vec<PathBuf>, String> {
    let folder = &old.prefs.folder;
    if !folder.is_absolute() || folder.components().any(|c| c == Component::ParentDir) {
        return Err("It isn't clear in which folder it is.".into());
    }
    let check = |f: &Path| match store::folder_check(f) {
        Ok(()) => Ok(true),
        Err(NotOk::Drive | NotOk::Shared) => Ok(false),
        Err(NotOk::Network) => Err("Its folder is on the network. Honryuu's download part can't get there."),
        Err(NotOk::System) => Err("Its folder belongs to Windows or your programs."),
    };
    let whole = check(folder)?;
    if !no_links(folder, &mut HashSet::new()) {
        return Err(LINK.into());
    }
    if !folder.is_dir() {
        return Err("Its folder isn't there. Is the drive connected?".into());
    }
    // The same folder can have a second, short name.
    let real = fs::canonicalize(folder).map_err(|_| "Its folder can't be opened.")?;
    let real = real.to_string_lossy();
    let whole = check(Path::new(real.strip_prefix("\\\\?\\").unwrap_or(&real)))? && whole;
    if whole && only_torrents(folder, tops) {
        return Ok(vec![folder.clone()]);
    }
    own_files(old)
}

fn only_torrents(folder: &Path, tops: &Tops) -> bool {
    let none = HashSet::new();
    let known = tops.get(&folder.to_string_lossy().to_lowercase()).unwrap_or(&none);
    let Ok(mut rd) = fs::read_dir(folder) else { return false };
    rd.all(|e| {
        let Ok(e) = e else { return false };
        let name = e.file_name().to_string_lossy().to_lowercase();
        let ours = known.contains(&name) || (name.starts_with('.') && name.ends_with(".parts")) || [".unwanted", "desktop.ini", "thumbs.db"].contains(&name.as_str());
        ours && e.file_type().is_ok_and(|t| !t.is_symlink())
    })
}

const MIXED: &str = "It isn't complete, and its folder has other things in it. In qBittorrent, move it to a folder of its own first.";
const ODD: &str = "Its files are listed in an unusual way, and its folder has other things in it. In qBittorrent, move it to a folder of its own first.";
const LINK: &str = "Its folder is a link to another place. In qBittorrent, move it to a normal folder first.";

/// Only for complete ones: a file that isn't may be somebody else's that just
/// has the same name. With all its pieces there, its content was compared.
fn own_files(old: &Old) -> Result<Vec<PathBuf>, String> {
    let folder = &old.prefs.folder;
    if old.ppm != 1_000_000 {
        return Err(MIXED.into());
    }
    let mut files = files_of(&old.torrent).ok_or(ODD)?;
    // libtorrent must see the same files as we do.
    let same = |(a, f): (usize, &OwnFile), (b, path): &(usize, String)| a == *b && f.path == *path;
    let real = files.iter().enumerate().filter(|(_, f)| !f.filler);
    if !old.listed.as_ref().is_some_and(|l| l.len() == real.clone().count() && real.zip(l).all(|(a, b)| same(a, b))) {
        return Err(ODD.into());
    }
    for (n, f) in files.iter_mut().enumerate() {
        if let Some(new) = old.renamed(n) {
            f.path = new;
        }
    }
    let real: Vec<_> = files.iter().enumerate().filter(|(_, f)| !f.filler).collect();
    if real.is_empty() || real.iter().any(|(_, f)| !name_ok(&f.path)) {
        return Err("One of its files has a name that Honryuu doesn't take.".into());
    }
    let mut seen = HashSet::new();
    if !real.iter().all(|(_, f)| no_links(&folder.join(&f.path), &mut seen)) {
        return Err(LINK.into());
    }
    // Its own folder, if nothing else is in it.
    let top = real[0].1.path.split_once('\\').map(|x| x.0);
    if let Some(top) = top.filter(|t| real.iter().all(|(_, f)| f.path.split_once('\\').is_some_and(|x| x.0.eq_ignore_ascii_case(t)))) {
        let known: HashSet<String> = real.iter().map(|(_, f)| folder.join(&f.path).to_string_lossy().to_lowercase()).collect();
        if let Some(top) = store::inside(folder, top).filter(|t| t.is_dir() && store::folder_check(t).is_ok() && store::only_ours(t, &known, 0)) {
            return Ok(vec![top]);
        }
    }
    let mut own = Vec::new();
    for (n, f) in real {
        match store::inside(folder, &f.path) {
            Some(p) if fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() == f.size) => own.push(p),
            _ if old.prefs.prio.get(n) == Some(&0) => {}
            _ => return Err("Its files aren't in their folder any more.".into()),
        }
    }
    Ok(own)
}

#[derive(Debug)]
pub(crate) struct OwnFile {
    pub path: String,
    pub size: u64,
    pub filler: bool,
}

/// The files of a torrent, in their order. None if anything about them isn't
/// quite usual: then libtorrent may call them something else.
/// How many files a .torrent has, fillers counted: one priority each.
pub fn file_count(torrent: &[u8]) -> Option<usize> {
    files_of(torrent).map(|f| f.len())
}

pub(crate) fn files_of(torrent: &[u8]) -> Option<Vec<OwnFile>> {
    let t = Reader::all(torrent)?;
    let info = t.get("info")?;
    let text = |b: &[u8]| std::str::from_utf8(b).ok().map(String::from);
    let name = text(info.bytes("name"))?;
    if info.get("name.utf-8").is_some_and(|n| !matches!(n.kind, Kind::Text(b) if b == name.as_bytes())) {
        return None;
    }
    let size = |v: &Value| u64::try_from(v.int("length")).ok();
    // BitComet marks its fillers by their name only.
    let filler = |attr: &[u8], path: &str| attr.contains(&b'p') || path.contains("_____padding_file_");
    if info.get("length").is_some() {
        let odd = info.get("files").is_some() || !info.bytes("attr").is_empty() || filler(b"", &name);
        return (!odd).then(|| Some(vec![OwnFile { path: name, size: size(info)?, filler: false }]))?;
    }
    let files = info.list("files");
    if files.is_empty() {
        return None;
    }
    let parts = |l: &[Value]| l.iter().map(|p| if let Kind::Text(p) = p.kind { text(p) } else { None }).collect::<Option<Vec<_>>>();
    files
        .iter()
        .map(|f| {
            let path = parts(f.list("path")).filter(|p| !p.is_empty())?;
            let attr = f.bytes("attr");
            if attr.contains(&b'l') || f.get("symlink path").is_some() || (f.get("path.utf-8").is_some() && parts(f.list("path.utf-8")).as_ref() != Some(&path)) {
                return None;
            }
            let path = std::iter::once(name.clone()).chain(path).collect::<Vec<_>>().join("\\");
            Some(OwnFile { filler: filler(attr, &path), path, size: size(f)? })
        })
        .collect()
}

/// libtorrent takes invisible signs out of names, and older ones took out
/// fewer. Where the file has the name as the torrent says it, it keeps that.
/// Only for a folder that was found to be on this PC.
pub fn keep_names(old: &mut Old) {
    let Some(listed) = &old.listed else { return };
    let files = files_of(&old.torrent).unwrap_or_default();
    let mut seen = HashSet::new();
    let mut keep = Vec::new();
    for (n, now) in listed {
        let Some(f) = files.get(*n).filter(|f| f.path != *now && name_ok(&f.path) && old.renamed(*n).is_none()) else { continue };
        let there = old.prefs.folder.join(&f.path);
        if no_links(&there, &mut seen) && there.is_file() {
            keep.push((*n, f.path.clone()));
        }
    }
    for (n, name) in keep {
        old.names.resize(old.names.len().max(n + 1), String::new());
        old.names[n] = name;
    }
}

/// Once everything had arrived, libtorrent may have taken the ending off
/// without our noting it: then the name that's really there counts.
pub fn really_there(folder: &Path, names: &mut [String]) {
    let mut seen = HashSet::new();
    for n in names {
        if let Some(done) = n.strip_suffix(UNFINISHED) {
            if name_ok(done) && no_links(&folder.join(&*n), &mut seen) && !folder.join(&*n).exists() && folder.join(done).is_file() {
                *n = done.into();
            }
        }
    }
}

/// qBittorrent must be closed: both would write into the same files.
pub fn running(exe: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if s == INVALID_HANDLE_VALUE {
            return true; // can't tell
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(s, &mut e);
        let mut found = false;
        while more != 0 && !found {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            found = String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(exe);
            more = Process32NextW(s, &mut e);
        }
        CloseHandle(s);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Qt writes a table: every byte on its own, and a letter after a
    /// number as a number too, so that it isn't taken for a part of it.
    fn ini(values: &[(&str, u32, i64)]) -> Vec<u8> {
        let mut b = vec![0, 0, 0, 28];
        b.extend((values.len() as u32).to_be_bytes());
        for (k, kind, n) in values {
            b.extend((k.len() as u32 * 2).to_be_bytes());
            k.encode_utf16().for_each(|c| b.extend(c.to_be_bytes()));
            b.extend(kind.to_be_bytes());
            if *kind < 4 { b.extend((*n as i32).to_be_bytes()) } else { b.extend(n.to_be_bytes()) }
        }
        let mut s = String::new();
        let mut number = false;
        for c in b {
            let was = std::mem::replace(&mut number, true);
            match c {
                0 => s += "\\0",
                b'\n' => (s, number) = (s + "\\n", false),
                b'"' | b'\\' => (s, number) = (s + "\\" + &(c as char).to_string(), false),
                c if !(32..127).contains(&c) || (was && c.is_ascii_hexdigit()) => s += &format!("\\x{c:x}"),
                c => (s, number) = (s + &(c as char).to_string(), false),
            }
        }
        format!("[Other]\r\nAllStats=no\r\n\r\n[Stats]\r\nAllStats=\"@Variant({s})\"\r\n\r\n[Later]\r\nAllStats=no\r\n").into_bytes()
    }

    #[test]
    fn what_qbittorrent_counted() {
        for (d, u) in [(1, 2), (123_456_789_012_345, 987_654_321_098_765), (0x5c22_0a0d_3b2c, 0x7f80_ff41_2931), (0, 7)] {
            assert_eq!(totals_in(&ini(&[("AlltimeUL", 4, u), ("AlltimeDL", 4, d)])), Some((d as u64, u as u64)));
        }
        assert_eq!(totals_in(&ini(&[("AlltimeDL", 2, 5), ("New", 5, 1), ("AlltimeUL", 5, 6)])), Some((5, 6)));
        // Written by hand, after how Qt is known to do it.
        let real = br"[Stats]
AllStats=@Variant(\0\0\0\x1c\0\0\0\x2\0\0\0\x12\0\x41\0l\0l\0t\0i\0m\0\x65\0\x44\0L\0\0\0\x4\0\0\0\x1\0\0\0\0\0\0\0\x12\0\x41\0l\0l\0t\0i\0m\0\x65\0U\0L\0\0\0\x4\0\0\0\x2\0\0\0\0)";
        assert_eq!(totals_in(real), Some((1 << 32, 2 << 32)));
        for (d, u) in [(-1, 5), (5, i64::MAX), (0, 0)] {
            assert_eq!(totals_in(&ini(&[("AlltimeUL", 4, u), ("AlltimeDL", 4, d)])), None);
        }
        assert_eq!(totals_in(&ini(&[("AlltimeDL", 4, 5)])), None);
        assert_eq!(totals_in(b""), None);
        // Damaged in every way: never a crash.
        let good = ini(&[("AlltimeUL", 4, 77), ("AlltimeDL", 4, 88)]);
        let mut seed = 7u32;
        for _ in 0..60_000 {
            let mut b = good.clone();
            for _ in 0..3 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (seed >> 8) as usize % b.len();
                b[at] = (seed >> 3) as u8;
            }
            b.truncate(b.len() - (seed >> 20) as usize % 40);
            let _ = totals_in(&b);
        }
    }

    const TORRENT: &[u8] = b"d8:announce3:old4:infod6:lengthi5e4:name1:a12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaa7:privatei1eee";

    fn old(resume: &[u8]) -> Result<Old, Why> {
        Old::from("x.fastresume".into(), resume.to_vec(), Some(TORRENT.to_vec()))
    }

    #[test]
    fn reads_what_belongs_to_a_torrent() {
        let o = old(
            b"d10:added_timei1700000000e12:auto_managedi0e14:completed_timei0e13:file_priorityli4ei0ee12:mapped_filesl0:9:d/b.!qBxxe6:pausedi1e6:pieces4:\x01\x00\x01\x0112:qBt-category5:Films8:qBt-name4:Mine8:qBt-tagsl1:a5:Filmse9:save_path9:D:/T/Here8:trackersll3:newe0:lee8:url-listl1:wee",
        )
        .unwrap();
        assert_eq!(o.prefs.folder, PathBuf::from("D:\\T\\Here"));
        assert_eq!((o.prefs.paused, o.prefs.forced, o.prefs.added, o.prefs.name.as_str()), (true, false, 1_700_000_000, "Mine"));
        assert_eq!(o.prefs.labels, ["Films", "a"]);
        assert_eq!(o.prefs.prio, [4, 0]);
        assert_eq!(o.names, ["", "d\\b.!qBxx"]);
        assert_eq!(o.ppm, 750_000);
        let t = String::from_utf8(o.torrent).unwrap();
        assert!(t.starts_with("d8:announce3:new13:announce-listll3:newee4:infod6:length") && t.ends_with("7:privatei1ee8:url-listl1:wee"), "{t}");
    }

    #[test]
    fn states() {
        let s = |p: u8, a: u8| {
            let o = old(format!("d12:auto_managedi{a}e6:pausedi{p}e9:save_path4:D:\\xe").as_bytes()).unwrap();
            (o.prefs.paused, o.prefs.forced)
        };
        assert_eq!([s(1, 0), s(0, 0), s(0, 1), s(1, 1)], [(true, false), (false, true), (false, false), (false, false)]);
    }

    #[test]
    fn a_magnet_link_without_files() {
        let mut r = b"d9:info-hash20:".to_vec();
        r.extend([0xab; 20]);
        r.extend(b"8:qBt-name3:a&b9:save_path4:D:\\x8:trackersll6:u://t?eee");
        let o = Old::from("x".into(), r, None).unwrap();
        assert_eq!(o.magnet, format!("magnet:?xt=urn:btih:{}&dn=a%26b&tr=u%3A%2F%2Ft%3F", "ab".repeat(20)));
        assert!(o.torrent.is_empty() && o.resume.is_empty());
        assert!(Old::from("x".into(), b"d9:save_path4:D:\\xe".to_vec(), None).is_err());
    }

    #[test]
    fn nonsense_is_refused() {
        let deep = [vec![b'l'; 100_000], vec![b'e'; 100_000]].concat();
        let many = [b"l".to_vec(), b"le".repeat(4_000_000), b"e".to_vec()].concat();
        for bad in [
            &b""[..], b"d", b"i5e", b"de ", b"d1:ae", b"d1:a5:bbe", b"d99999999999999999999:a", b"d-1:ae", b"d1:ai--5ee", b"d1:ai5", b"l", b"d18446744073709551615:", b"d9223372036854775807:aa", b"\x00\xff", &deep, &many,
        ] {
            assert!(old(bad).is_err(), "{:?}", &bad[..bad.len().min(30)]);
        }
        assert!(with_trackers(b"d4:info3:abce", b"", &Reader::all(b"de").unwrap(), &[]).is_none());
        // Every cut and every changed byte: no panic.
        let good = b"d12:mapped_filesl1:ae9:save_path4:D:\\x8:trackersll3:neweee";
        for n in 0..good.len() {
            let _ = old(&good[..n]);
            for c in [0u8, b'e', b'9', b'l', 255] {
                let mut g = good.to_vec();
                g[n] = c;
                let _ = old(&g);
                let _ = Old::from("x".into(), good.to_vec(), Some(g));
            }
        }
    }

    /// Random damage, many times over: refused or read, never a panic.
    #[test]
    fn odd_bytes_dont_crash_it() {
        let good = b"d10:added_timei1700000000e13:file_priorityli4ei0ee9:info-hash20:aaaaaaaaaaaaaaaaaaaa12:mapped_filesl0:3:d\\be6:pausedi1e6:pieces4:\x01\x00\x01\x018:qBt-name4:Mine8:qBt-tagsl1:ae9:save_path9:D:/T/Here8:trackersll3:newe0:lee8:url-listl1:wee";
        let mut r = [0u8; 9];
        for _ in 0..60_000 {
            crate::rand::fill(&mut r);
            let (mut a, mut t) = (good.to_vec(), TORRENT.to_vec());
            for k in 0..1 + r[0] as usize % 3 {
                let (x, y) = (r[1 + k] as usize % a.len(), r[4 + k] as usize % t.len());
                match r[7] % 3 {
                    0 => a[x] = r[8],
                    1 => drop(a.remove(x)),
                    _ => a.insert(x, b"0123456789eild:-\\"[r[8] as usize % 17]),
                }
                t[y] = r[8].wrapping_add(k as u8);
            }
            if let Ok(o) = Old::from("x".into(), a, Some(t)) {
                assert!(o.names.iter().all(|n| n.is_empty() || name_ok(n)));
                let _ = files_of(&o.torrent);
            }
        }
    }

    #[test]
    fn names_stay_below_the_folder() {
        for ok in ["a", "a\\b.mkv", "水\\火.txt", "a.!qB", "console.txt", ".unwanted\\x", "COMA.txt"] {
            assert!(name_ok(ok), "{ok}");
        }
        for bad in ["", "..\\a", "a\\..\\b", "\\a", "C:\\a", "a:b", "a\\\\b", "a/b", "a ", "a.\\b", "NUL", "x\\con.txt", "com1", "COM¹.txt", "a\nb", "\\\\s\\x", "a*", "."] {
            assert!(!name_ok(bad), "{bad}");
        }
        assert_eq!(old(b"d12:mapped_filesl7:../../ae9:save_path4:D:\\xe").unwrap_err(), ELSEWHERE);
        assert_eq!(old(b"d12:mapped_filesl6:C:\\a\\be9:save_path4:D:\\xe").unwrap_err(), ELSEWHERE);
    }

    fn at(folder: &Path, torrent: &[u8], more: &str) -> Old {
        let f = folder.to_string_lossy();
        Old::from("x".into(), format!("d{more}9:save_path{}:{f}e", f.len()).into_bytes(), Some(torrent.to_vec())).unwrap()
    }

    #[test]
    fn folders_on_the_network_are_never_touched() {
        for f in ["\\\\192.0.2.1\\x\\y", "//192.0.2.1/x/y", "\\\\?\\UNC\\192.0.2.1\\x\\y", "\\\\.\\x\\y\\z", "", "here", "\\a\\b", "C:a\\b"] {
            let t = std::time::Instant::now();
            assert!(places(&at(Path::new(f), TORRENT, ""), &Tops::new()).is_err(), "{f}");
            assert!(t.elapsed().as_millis() < 500, "{f} took too long");
        }
    }

    /// In a folder with other things in it, the box only gets the torrent's files.
    #[test]
    fn only_its_own_files() {
        // Not the temp folder: that one belongs to Windows.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target\\test-own-{}", std::process::id()));
        fs::create_dir_all(dir.join("Set\\sub")).unwrap();
        for f in ["a", "taxes.pdf", "Set\\x", "Set\\sub\\y"] {
            fs::write(dir.join(f), b"12345").unwrap();
        }
        let set = b"d4:infod5:filesld6:lengthi5e4:pathl1:xeed6:lengthi5e4:pathl3:sub1:yeee4:name3:Set12:piece lengthi16384eee";
        let set_files = [(0, "Set\\x".to_string()), (1, "Set\\sub\\y".to_string())];
        let made = |t: &[u8], more: &str| {
            let mut o = at(&dir, t, more);
            o.listed = Some(if t.windows(4).any(|w| w == b":Set") { set_files.to_vec() } else { vec![(0, files_of(t).map_or("odd".into(), |f| f[0].path.clone()))] });
            o
        };
        let own = |t: &[u8], more: &str| own_files(&made(t, more)).map(|v| v.iter().map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>());
        let all = "6:pieces1:\u{1}";
        assert_eq!(own(TORRENT, all).unwrap(), ["a"]);
        assert_eq!(own(set, all).unwrap(), ["Set"]);
        // Not complete: what's there may be somebody else's with the same name.
        assert!(own(set, "6:pieces2:\u{1}\u{0}").is_err() && own(TORRENT, "6:pieces1:\u{0}").is_err());
        // libtorrent says something else than we read.
        assert!(own_files(&at(&dir, TORRENT, all)).is_err());
        let mut o = made(TORRENT, all);
        o.listed = Some(vec![(0, "movie.mkv".into())]);
        assert!(own_files(&o).is_err());
        // Two names for one file, in every way that libtorrent knows.
        for odd in [
            &b"d4:infod6:lengthi5e4:name9:taxes.pdf10:name.utf-89:movie.mkvee"[..],
            b"d4:infod5:filesld6:lengthi5e4:pathl1:aeee6:lengthi5e4:name9:taxes.pdfee",
            b"d4:infod5:filesld6:lengthi5e4:pathl1:xe10:path.utf-8l1:zeee4:name3:Setee",
            b"d4:infod5:filesld4:attr1:l6:lengthi5e4:pathl1:x12:symlink path1:aeee4:name3:Setee",
            b"d4:infod4:attr1:l6:lengthi5e4:name9:taxes.pdfee",
        ] {
            assert!(files_of(odd).is_none(), "{}", String::from_utf8_lossy(odd));
        }
        assert!(files_of(b"d4:infod6:lengthi5e4:name1:a10:name.utf-81:aee").is_some());
        // The whole folder only if nothing but torrents is in it.
        let both = [made(TORRENT, all), made(set, all)];
        let get = |o: &Old| places(o, &tops(both.iter())).unwrap();
        assert_eq!(get(&both[0]), [dir.join("a")]);
        fs::rename(dir.join("taxes.pdf"), dir.join("..").join(format!("taxes-{}", std::process::id()))).unwrap();
        assert_eq!(get(&both[0]), [dir.clone()]);
        assert_eq!(get(&made(TORRENT, "6:pieces1:\u{0}")), [dir.clone()]);
        fs::rename(dir.join("..").join(format!("taxes-{}", std::process::id())), dir.join("taxes.pdf")).unwrap();
        // Something else is in its folder: file by file, and only if it's complete.
        fs::write(dir.join("Set\\diary.txt"), b"1").unwrap();
        assert_eq!(own(set, all).unwrap(), ["Set\\x", "Set\\sub\\y"]);
        fs::remove_file(dir.join("Set\\x")).unwrap();
        assert!(own(set, all).is_err() && own(set, "6:pieces2:\u{1}\u{0}").is_err());
        // Behind a link: never followed.
        fs::create_dir_all(dir.join("real\\Set\\sub")).unwrap();
        let link = dir.join("link");
        let made_link = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(dir.join("real")).output().is_ok_and(|o| o.status.success());
        assert!(made_link && !no_links(&link, &mut HashSet::new()) && !no_links(&link.join("Set"), &mut HashSet::new()) && no_links(&dir.join("real\\Set\\no"), &mut HashSet::new()));
        let mut o = made(TORRENT, all);
        o.prefs.folder = link.join("Set");
        assert_eq!(places(&o, &Tops::new()).unwrap_err(), LINK);
        fs::remove_dir(&link).unwrap();
        // Names that lead elsewhere, or to a file that's too big to be it.
        assert!(own(b"d4:infod6:lengthi5e4:name12:..\\taxes.pdfee", all).is_err());
        assert!(own(b"d4:infod6:lengthi3e4:name9:taxes.pdfee", all).is_err());
        assert!(own(b"d4:infod6:lengthi5e4:name7:missingee", all).is_err());
        // A torrent called like a folder of yours.
        assert!(store::folder_check(Path::new(&std::env::var("USERPROFILE").unwrap()).join("Documents").as_path()).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
