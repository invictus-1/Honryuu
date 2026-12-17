//! Feeds with rules: which feeds, which rules, what was read and found, and
//! what the window sees of it. Off until it's switched on.
//!
//! The box reads the feeds (worker.rs, fetch.rs, feedxml.rs); this side never
//! opens a connection. What the box sends back is checked again here entry by
//! entry (`Entry::checked`), because the box isn't trusted. A feed's address
//! can hold a personal key: it stays in `feeds.conf` and is never written to a
//! log, a problem entry or a notice. The window only ever sees the site's name.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub use crate::feedxml::Entry;
use crate::feedxml::{self, host_of, magnet_hash, one_line, parse_https, torrent_link};

pub const MOST_FEEDS: usize = 20;
pub const MOST_RULES: usize = 50;
/// A feed is read at most this big.
pub const FEED_BYTES: usize = 2 * 1024 * 1024;
/// A .torrent from a feed, like one added by hand.
pub const TORRENT_BYTES: usize = 32 * 1024 * 1024;
/// Everything of one reading together, redirects included.
pub const SECONDS: u64 = 20;
pub const REDIRECTS: usize = 3;
pub const MINUTES: u32 = 30;
pub const FEWEST_MINUTES: u32 = 15;
/// Found ones that wait for an OK. Older ones make room.
pub const MOST_WAITING: usize = 100;
/// All rules together never take more in a day, whatever each says.
pub const MOST_A_DAY: usize = 50;
/// How many are read at the same time.
pub const AT_ONCE: usize = 3;

const DAY: u64 = 86_400;
const MIB: u64 = 1024 * 1024;

// ---------- the settings: feeds.conf ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feed {
    pub id: u32,
    pub on: bool,
    /// Never shown, never logged: it can hold a personal key.
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub id: u32,
    pub on: bool,
    pub name: String,
    /// Every one of these words must be in the title.
    pub must: String,
    /// None of these may be.
    pub must_not: String,
    /// "Hi" is only "Hi", not "Hiking".
    pub whole: bool,
    /// Which feeds count. Empty = all.
    pub feeds: Vec<u32>,
    /// In MB (as the window counts them, 1024 × 1024 bytes). 0 = no limit.
    pub min_mb: u64,
    pub max_mb: u64,
    /// At most so many in 24 hours. 0 = only the limit for all rules together.
    pub per_day: u32,
    /// Never the same torrent twice, nor the same title.
    pub no_doubles: bool,
    /// When the rule was made: only entries newer than this count.
    pub since: u64,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { id: 0, on: false, name: String::new(), must: String::new(), must_not: String::new(), whole: true, feeds: Vec::new(), min_mb: 0, max_mb: 0, per_day: 5, no_doubles: true, since: 0 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conf {
    /// Feeds as a whole. Off from the start.
    pub on: bool,
    /// A match starts at once instead of waiting in "Found by feeds".
    pub start: bool,
    pub minutes: u32,
    pub feeds: Vec<Feed>,
    pub rules: Vec<Rule>,
    pub next: u32,
}

impl Default for Conf {
    fn default() -> Self {
        Conf { on: false, start: false, minutes: MINUTES, feeds: Vec::new(), rules: Vec::new(), next: 1 }
    }
}

fn flag(v: &str) -> bool {
    v == "1"
}

/// Text the user typed, for one line of the file.
fn typed(s: &str, max: usize) -> String {
    one_line(s, max).replace('\t', " ")
}

impl Conf {
    pub fn path(home: &Path) -> PathBuf {
        home.join("feeds.conf")
    }

    /// A missing or odd file costs only what can't be read. Everything that
    /// can't be read is off.
    pub fn load(home: &Path) -> Conf {
        let mut c = Conf::default();
        let Ok(text) = fs::read_to_string(Self::path(home)) else { return c };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k {
                "on" => c.on = flag(v),
                "start" => c.start = flag(v),
                "minutes" => c.minutes = v.parse().unwrap_or(MINUTES).clamp(FEWEST_MINUTES, 1440),
                "next" => c.next = v.parse().unwrap_or(1),
                "feed" => {
                    let f: Vec<&str> = v.splitn(3, '\t').collect();
                    if let [id, on, url] = f[..] {
                        if let (Ok(id), true) = (id.parse(), parse_https(url).is_ok()) {
                            if c.feeds.len() < MOST_FEEDS && !c.feeds.iter().any(|x| x.id == id) {
                                c.feeds.push(Feed { id, on: flag(on), url: url.to_string() });
                            }
                        }
                    }
                }
                "rule" => {
                    let f: Vec<&str> = v.split('\t').collect();
                    if let [id, on, since, whole, doubles, min, max, per_day, feeds, name, must, must_not] = f[..] {
                        let Ok(id) = id.parse() else { continue };
                        if c.rules.len() >= MOST_RULES || c.rules.iter().any(|r| r.id == id) {
                            continue;
                        }
                        c.rules.push(Rule {
                            id,
                            on: flag(on),
                            since: since.parse().unwrap_or(u64::MAX),
                            whole: flag(whole),
                            no_doubles: doubles != "0",
                            min_mb: min.parse().unwrap_or(0),
                            max_mb: max.parse().unwrap_or(0),
                            per_day: per_day.parse::<u32>().unwrap_or(1).min(MOST_A_DAY as u32),
                            feeds: feeds.split(',').filter_map(|x| x.parse().ok()).take(MOST_FEEDS).collect(),
                            name: typed(name, 100),
                            must: typed(must, 300),
                            must_not: typed(must_not, 300),
                        });
                    }
                }
                _ => {}
            }
        }
        c.next = c.next.max(c.feeds.iter().map(|f| f.id).chain(c.rules.iter().map(|r| r.id)).max().unwrap_or(0) + 1);
        c
    }

    pub fn save(&self, home: &Path) -> std::io::Result<()> {
        let b = |x: bool| if x { "1" } else { "0" };
        let mut t = format!("# Honryuu feeds. A feed's address may hold a personal key: don't share this file.\non={}\nstart={}\nminutes={}\nnext={}\n", b(self.on), b(self.start), self.minutes, self.next);
        for f in &self.feeds {
            t.push_str(&format!("feed={}\t{}\t{}\n", f.id, b(f.on), f.url));
        }
        for r in &self.rules {
            let feeds: Vec<String> = r.feeds.iter().map(|f| f.to_string()).collect();
            t.push_str(&format!(
                "rule={}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                r.id, b(r.on), r.since, b(r.whole), b(r.no_doubles), r.min_mb, r.max_mb, r.per_day, feeds.join(","), typed(&r.name, 100), typed(&r.must, 300), typed(&r.must_not, 300)
            ));
        }
        fs::create_dir_all(home)?;
        let tmp = home.join("feeds.conf.tmp");
        let mut f = fs::File::create(&tmp)?;
        f.write_all(t.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, Self::path(home))
    }
}

// ---------- rules ----------

fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.to_lowercase()).filter(|w| !w.is_empty()).take(30).collect()
}

/// `w` in `hay` (both in small letters). Whole: not part of a longer word.
fn has(hay: &str, w: &str, whole: bool) -> bool {
    if !whole {
        return hay.contains(w);
    }
    let edge = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric());
    let mut from = 0;
    while let Some(i) = hay[from..].find(w) {
        let at = from + i;
        let end = at + w.len();
        if edge(hay[..at].chars().next_back()) && edge(hay[end..].chars().next()) {
            return true;
        }
        from = at + hay[at..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

impl Rule {
    /// The title, size and feed fit. Whether it's new enough, a double or one
    /// too many is decided by `Feeds::decide`.
    pub fn fits(&self, feed: u32, e: &Entry) -> bool {
        if e.link.is_empty() || (!self.feeds.is_empty() && !self.feeds.contains(&feed)) {
            return false;
        }
        let title = e.title.to_lowercase();
        if !words(&self.must).iter().all(|w| has(&title, w, self.whole)) || words(&self.must_not).iter().any(|w| has(&title, w, self.whole)) {
            return false;
        }
        // Without a size, a rule with sizes can't know: it's left out.
        if (self.min_mb > 0 || self.max_mb > 0) && e.size == 0 {
            return false;
        }
        (self.min_mb == 0 || e.size >= self.min_mb.saturating_mul(MIB)) && (self.max_mb == 0 || e.size <= self.max_mb.saturating_mul(MIB))
    }
}

// ---------- what the box sends, and checking it again ----------

/// One line per entry, its fields separated by tabs. The box never puts a tab
/// or line break into a field (`one_line`); a line that has one is dropped.
pub fn encode(entries: &[Entry]) -> Vec<u8> {
    let mut out = String::new();
    for e in entries.iter().take(feedxml::ENTRIES) {
        let seeders = e.seeders.map(|s| s.to_string()).unwrap_or_default();
        let f = [e.title.as_str(), &e.link, &e.page, &e.size.to_string(), &e.date.to_string(), &e.hash, &e.id, &seeders];
        out.push_str(&f.map(|x| x.replace(['\t', '\n', '\r'], " ")).join("\t"));
        out.push('\n');
    }
    out.into_bytes()
}

/// What the box sent, checked as if a stranger had written it.
pub fn decode(blob: &[u8], now: u64) -> Vec<Entry> {
    decode_from(blob, now, None)
}

/// The same for a search source on this PC (`here`: its origin): links back to it count too.
pub fn decode_from(blob: &[u8], now: u64, here: Option<&str>) -> Vec<Entry> {
    String::from_utf8_lossy(blob)
        .split('\n')
        .take(feedxml::ENTRIES)
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let (title, link, page, size, date, hash, id, seeders) = match f[..] {
                [title, link, page, size, date, hash, id] => (title, link, page, size, date, hash, id, ""),
                [title, link, page, size, date, hash, id, seeders] => (title, link, page, size, date, hash, id, seeders),
                _ => return None,
            };
            Entry { title: title.into(), link: link.into(), page: page.into(), size: size.parse().unwrap_or(0), date: date.parse().unwrap_or(0), hash: hash.into(), id: id.into(), seeders: seeders.parse().ok() }.checked_from(now, here)
        })
        .collect()
}

impl Entry {
    /// Lengths, hidden signs and links, again. None if nothing is left of it.
    pub fn checked(self, now: u64) -> Option<Entry> {
        self.checked_from(now, None)
    }

    /// The same, and for a search source on this PC (`here`) its links back to it.
    pub fn checked_from(self, now: u64, here: Option<&str>) -> Option<Entry> {
        let title = one_line(&self.title, feedxml::TITLE);
        let link = torrent_link(&self.link, true).or_else(|| here.and_then(|o| crate::search::here_link(&self.link, o))).unwrap_or_default();
        let page = one_line(&self.page, 500);
        let page = if page == link { String::new() } else { page };
        if title.is_empty() && link.is_empty() {
            return None;
        }
        let hash = magnet_hash(&link).or_else(|| (self.hash.len() == 40 && self.hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| self.hash.to_ascii_lowercase())).unwrap_or_default();
        Some(Entry {
            title,
            link,
            page,
            size: if self.size <= 1 << 50 { self.size } else { 0 },
            // Not from the future (a day is left for clocks that are wrong).
            date: if self.date <= now + DAY && self.date > 946_684_800 { self.date } else { 0 },
            hash,
            id: one_line(&self.id, 300),
            seeders: self.seeders.filter(|s| *s < 100_000_000),
        })
    }

    /// "m" a magnet link, "t" a torrent file, "" nothing to download.
    pub fn kind(&self) -> &'static str {
        if self.link.is_empty() {
            ""
        } else if self.link.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("magnet:")) {
            "m"
        } else {
            "t"
        }
    }
}

/// A short, fixed reason for what the box said went wrong. Its own words are
/// never shown: it isn't trusted.
pub fn reason(code: &str) -> String {
    let (word, more) = code.split_once(':').unwrap_or((code, ""));
    match word {
        "novpn" => "Your VPN is off, so it wasn't read.".into(),
        "https" => "Only https addresses are read.".into(),
        "home" => "It leads to this PC or your home network, and that's never read.".into(),
        "name" => "Its site's name couldn't be looked up.".into(),
        "connect" => "Its site couldn't be reached.".into(),
        "tls" => "Its site couldn't prove who it is (its certificate isn't right).".into(),
        "slow" => format!("It took longer than {SECONDS} seconds."),
        "big" => "It's too big.".into(),
        "redirects" => format!("Its site sent Honryuu on more than {REDIRECTS} times."),
        "packed" => "It came packed (compressed), and Honryuu doesn't unpack feeds.".into(),
        "status" => match more.parse::<u16>().unwrap_or(0) {
            404 | 410 => "Its site says it isn't there (404).".into(),
            n @ (401 | 403) => format!("Its site refused ({n}). Some sites refuse programs or VPNs; if the address holds a key, is it still right?"),
            429 => "Its site asks to be read less often (429).".into(),
            n @ 100..=599 => format!("Its site answered with an error ({n})."),
            _ => "Its site's answer was broken.".into(),
        },
        "feed" => {
            // Only the reader's own fixed reasons are passed on.
            const KNOWN: &[&str] = &[
                "it has a DTD, which Honryuu doesn't read",
                "it's cut off",
                "it isn't proper XML",
                "it isn't a feed",
                "it's empty",
                "its elements sit too deep inside each other",
                "an element has too many attributes",
                "it's RSS 1.0; Honryuu reads RSS 2.0 and Atom",
                "it's written in UTF-16, which Honryuu doesn't read",
                "it's written in an encoding Honryuu doesn't read",
            ];
            match KNOWN.iter().find(|k| **k == more) {
                Some(k) => format!("It isn't a feed Honryuu can read: {k}."),
                None => "It isn't a feed Honryuu can read.".into(),
            }
        }
        "torrent" => "What came isn't a torrent file.".into(),
        "busy" => "Honryuu is reading too much at the moment. It tries again later.".into(),
        _ => "It couldn't be read.".into(),
    }
}

// ---------- what was read and found ----------

/// FNV-1a: to know things again without keeping their names.
fn key_of(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// The same entry when it's read again.
pub fn entry_key(feed: u32, e: &Entry) -> u64 {
    let what = if !e.id.is_empty() { &e.id } else if !e.link.is_empty() { &e.link } else { &e.title };
    key_of(&format!("{feed}\u{1}{what}"))
}

/// The same title, written a little differently.
fn title_key(t: &str) -> u64 {
    let w: Vec<String> = t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    key_of(&w.join(" "))
}

/// Something decided once: found, added or skipped. Kept without names.
#[derive(Clone, Debug, PartialEq)]
struct Done {
    at: u64,
    rule: u32,
    key: u64,
    hash: String,
    title: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Waits for the user's OK.
    Waiting,
    /// On its way into the list.
    Adding,
    /// Didn't work, and why.
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Found {
    pub n: u64,
    pub feed: u32,
    pub rule: u32,
    pub at: u64,
    pub entry: Entry,
    pub state: State,
}

#[derive(Clone, Debug, Default)]
pub struct Live {
    pub entries: Vec<Entry>,
    first_seen: HashMap<u64, u64>,
    /// The first successful reading since the start. Entries without a date that
    /// were there then are older than any rule that exists.
    first_read: u64,
    pub last_ok: u64,
    pub last_try: u64,
    pub busy: bool,
    pub next_at: u64,
    /// What went wrong the last time. Empty = it worked.
    pub said: String,
}

/// What the window asks for.
#[derive(Clone, Debug)]
pub enum Ask {
    Switch(bool),
    Start(bool),
    Minutes(u32),
    AddFeed(String),
    RemoveFeed(u32),
    FeedOn(u32, bool),
    ReadNow(u32),
    /// id 0 = a new one.
    SaveRule(Rule),
    RemoveRule(u32),
    /// What a rule would have taken from what's there now.
    Preview(Rule),
    Take(u64),
    Skip(u64),
    /// Failed ones leave the list.
    Clear,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub feed: u32,
    pub host: String,
    pub entry: Entry,
}

#[derive(Debug)]
pub enum Answer {
    Done,
    Preview(Vec<Shown>),
}

/// What the supervisor has to do after a change.
#[derive(Debug, PartialEq)]
pub enum Then {
    /// Add this found one to the list. `by_itself`: it starts unless a file can run something.
    Add(u64, bool),
}

/// For the window: everything without links (they can hold personal keys).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub rev: u64,
    /// The download part runs: changes can be made.
    pub ready: bool,
    pub on: bool,
    pub start: bool,
    pub minutes: u32,
    /// "up", "no-vpn", or "unguarded" ("Only download through a VPN" is off: feeds aren't read).
    /// Without a VPN by choice: "direct", or "offline".
    pub vpn: &'static str,
    pub feeds: Vec<FeedRow>,
    pub rules: Vec<Rule>,
    pub found: Vec<FoundRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedRow {
    pub id: u32,
    pub on: bool,
    pub host: String,
    pub busy: bool,
    pub last_ok: u64,
    pub said: String,
    pub entries: Vec<EntryRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EntryRow {
    pub title: String,
    pub size: u64,
    pub date: u64,
    pub kind: &'static str,
    pub page: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FoundRow {
    pub n: u64,
    pub host: String,
    pub rule: String,
    pub at: u64,
    pub title: String,
    pub size: u64,
    pub date: u64,
    pub kind: &'static str,
    /// "waiting", "adding", "failed".
    pub state: &'static str,
    pub said: String,
}

pub struct Feeds {
    home: PathBuf,
    pub conf: Conf,
    pub live: HashMap<u32, Live>,
    pub found: Vec<Found>,
    done: Vec<Done>,
    next_found: u64,
    /// Changes, for the window.
    pub rev: u64,
}

const DONE_FILE: &str = "feeds-done.txt";
const FOUND_FILE: &str = "feeds-found.txt";

impl Feeds {
    pub fn open(home: &Path) -> Feeds {
        let conf = Conf::load(home);
        let mut f = Feeds { home: home.to_path_buf(), conf, live: HashMap::new(), found: Vec::new(), done: Vec::new(), next_found: 1, rev: 1 };
        let now = crate::unix_now();
        for l in fs::read_to_string(home.join(DONE_FILE)).unwrap_or_default().lines().take(20_000) {
            let p: Vec<&str> = l.split(' ').collect();
            if let [at, rule, key, hash, title] = p[..] {
                if let (Ok(at), Ok(rule), Ok(key), Ok(title)) = (at.parse(), rule.parse(), u64::from_str_radix(key, 16), u64::from_str_radix(title, 16)) {
                    f.done.push(Done { at, rule, key, hash: if hash == "-" { String::new() } else { hash.chars().take(40).collect() }, title });
                }
            }
        }
        for l in fs::read_to_string(home.join(FOUND_FILE)).unwrap_or_default().lines().take(MOST_WAITING) {
            let p: Vec<&str> = l.split(' ').collect();
            if let [feed, rule, at, entry] = p[..] {
                let e = crate::hex::decode(entry).map(|b| decode(&b, now)).unwrap_or_default();
                if let (Ok(feed), Ok(rule), Ok(at), Some(entry)) = (feed.parse(), rule.parse(), at.parse(), e.into_iter().next()) {
                    let n = f.next_found;
                    f.next_found += 1;
                    f.found.push(Found { n, feed, rule, at, entry, state: State::Waiting });
                }
            }
        }
        f
    }

    fn save_conf(&mut self) -> Result<(), String> {
        self.rev += 1;
        self.conf.save(&self.home).map_err(|_| "The feeds' settings couldn't be saved. Is the disk full?".to_string())
    }

    fn save_lists(&self) {
        let cut = crate::unix_now().saturating_sub(90 * DAY);
        let mut t = String::new();
        for d in self.done.iter().filter(|d| d.at >= cut).rev().take(5000).collect::<Vec<_>>().into_iter().rev() {
            t.push_str(&format!("{} {} {:016x} {} {:016x}\n", d.at, d.rule, d.key, if d.hash.is_empty() { "-" } else { &d.hash }, d.title));
        }
        let _ = crate::store::write_whole(&self.home.join(DONE_FILE), t.as_bytes());
        let mut w = String::new();
        for f in self.found.iter().filter(|f| f.state != State::Adding) {
            w.push_str(&format!("{} {} {} {}\n", f.feed, f.rule, f.at, crate::hex::encode(&encode(std::slice::from_ref(&f.entry)))));
        }
        let _ = crate::store::write_whole(&self.home.join(FOUND_FILE), w.as_bytes());
    }

    /// Feeds to read now: on, due, not being read, and not too many at once.
    pub fn due(&mut self, now: u64) -> Vec<(u32, String)> {
        if !self.conf.on {
            return Vec::new();
        }
        let mut busy = self.live.values().filter(|l| l.busy).count();
        let mut out = Vec::new();
        for f in self.conf.feeds.iter().filter(|f| f.on) {
            let l = self.live.entry(f.id).or_default();
            if busy >= AT_ONCE || l.busy || l.next_at > now {
                continue;
            }
            l.busy = true;
            l.last_try = now;
            busy += 1;
            out.push((f.id, f.url.clone()));
        }
        if !out.is_empty() {
            self.rev += 1;
        }
        out
    }

    /// The VPN went: what's being read now isn't coming back.
    pub fn forget_busy(&mut self) {
        for l in self.live.values_mut().filter(|l| l.busy) {
            l.busy = false;
            l.next_at = 0;
        }
        for f in self.found.iter_mut().filter(|f| f.state == State::Adding) {
            f.state = State::Waiting;
        }
        self.rev += 1;
    }

    /// A reading came back: the entries, or the box's code word for what went wrong.
    /// `have`: whether a torrent with this id is in the list.
    /// Returns found ones to add at once (when matches start by themselves).
    pub fn read(&mut self, feed: u32, r: Result<Vec<Entry>, String>, now: u64, have: &dyn Fn(&str) -> bool) -> (usize, Vec<Then>) {
        let every = u64::from(self.conf.minutes.max(FEWEST_MINUTES)) * 60;
        let Some(l) = self.live.get_mut(&feed) else { return (0, Vec::new()) };
        l.busy = false;
        l.next_at = now + every;
        self.rev += 1;
        let entries = match r {
            Err(code) => {
                // Without the VPN, or too busy: soon again, not in half an hour.
                if matches!(code.as_str(), "novpn" | "busy") {
                    l.next_at = now + 60;
                }
                l.said = reason(&code);
                return (0, Vec::new());
            }
            Ok(e) => e,
        };
        l.said.clear();
        l.last_ok = now;
        if l.first_read == 0 {
            l.first_read = now;
        }
        let mut seen = HashMap::new();
        for e in &entries {
            let k = entry_key(feed, e);
            seen.insert(k, l.first_seen.get(&k).copied().unwrap_or(now));
        }
        l.first_seen = seen;
        l.entries = entries;
        if !self.conf.on || !self.conf.feeds.iter().any(|f| f.id == feed && f.on) {
            return (0, Vec::new());
        }
        let (first_read, first_seen, entries) = (l.first_read, l.first_seen.clone(), l.entries.clone());
        let mut new = 0;
        let mut then = Vec::new();
        for e in &entries {
            let k = entry_key(feed, e);
            if self.done.iter().any(|d| d.key == k) || self.found.iter().any(|f| entry_key(f.feed, &f.entry) == k) {
                continue;
            }
            let seen = first_seen.get(&k).copied().unwrap_or(now);
            let Some(rule) = self.conf.rules.iter().find(|r| r.on && r.fits(feed, e) && self.allowed(r, e, seen, first_read, now, have)).cloned() else { continue };
            self.done.push(Done { at: now, rule: rule.id, key: k, hash: e.hash.clone(), title: title_key(&e.title) });
            let n = self.next_found;
            self.next_found += 1;
            let state = if self.conf.start { State::Adding } else { State::Waiting };
            if self.conf.start {
                then.push(Then::Add(n, true));
            }
            self.found.push(Found { n, feed, rule: rule.id, at: now, entry: e.clone(), state });
            new += 1;
        }
        // The oldest waiting ones make room.
        while self.found.len() > MOST_WAITING {
            match self.found.iter().position(|f| f.state != State::Adding) {
                Some(i) => {
                    self.found.remove(i);
                }
                None => break,
            }
        }
        if new > 0 {
            self.save_lists();
        }
        (new, then)
    }

    /// New enough, not a double, and not one too many today.
    fn allowed(&self, r: &Rule, e: &Entry, seen: u64, first_read: u64, now: u64, have: &dyn Fn(&str) -> bool) -> bool {
        let newer = if e.date > 0 { e.date > r.since } else { seen > r.since.max(first_read) };
        if !newer {
            return false;
        }
        if r.no_doubles {
            let t = title_key(&e.title);
            let same = |hash: &str, title: u64| (!e.hash.is_empty() && hash == e.hash) || title == t;
            if (!e.hash.is_empty() && have(&e.hash)) || self.done.iter().any(|d| same(&d.hash, d.title)) || self.found.iter().any(|f| same(&f.entry.hash, title_key(&f.entry.title))) {
                return false;
            }
        }
        let today = |rule: Option<u32>| self.done.iter().filter(|d| d.at + DAY > now && rule.is_none_or(|x| x == d.rule)).count();
        (r.per_day == 0 || today(Some(r.id)) < r.per_day as usize) && today(None) < MOST_A_DAY
    }

    /// The window's changes. `now` makes a new rule's "only newer entries".
    pub fn apply(&mut self, ask: Ask, now: u64) -> Result<(Answer, Vec<Then>), String> {
        let mut then = Vec::new();
        match ask {
            Ask::Switch(on) => {
                self.conf.on = on;
                if !on {
                    self.forget_busy();
                }
                self.save_conf()?;
            }
            Ask::Start(on) => {
                self.conf.start = on;
                self.save_conf()?;
            }
            Ask::Minutes(m) => {
                self.conf.minutes = m.clamp(FEWEST_MINUTES, 1440);
                self.save_conf()?;
            }
            Ask::AddFeed(url) => {
                let u = parse_https(url.trim()).map_err(|e| format!("That feed can't be used: {e}."))?;
                if self.conf.feeds.len() >= MOST_FEEDS {
                    return Err(format!("At most {MOST_FEEDS} feeds. Remove one first."));
                }
                let text = url.trim().to_string();
                if self.conf.feeds.iter().any(|f| parse_https(&f.url).is_ok_and(|x| x == u)) {
                    return Err("That feed is in the list already.".into());
                }
                let id = self.conf.next;
                self.conf.next += 1;
                self.conf.feeds.push(Feed { id, on: true, url: text });
                self.save_conf()?;
            }
            Ask::RemoveFeed(id) => {
                self.conf.feeds.retain(|f| f.id != id);
                self.live.remove(&id);
                for r in &mut self.conf.rules {
                    let had = !r.feeds.is_empty();
                    r.feeds.retain(|f| *f != id);
                    // A rule for that feed only would take from all now: it's switched off.
                    if had && r.feeds.is_empty() {
                        r.on = false;
                    }
                }
                self.save_conf()?;
            }
            Ask::FeedOn(id, on) => {
                let f = self.conf.feeds.iter_mut().find(|f| f.id == id).ok_or("That feed isn't there any more.")?;
                f.on = on;
                self.save_conf()?;
            }
            Ask::ReadNow(id) => {
                let l = self.live.entry(id).or_default();
                // Not more often than once a minute, also when somebody keeps clicking.
                if !l.busy && l.last_try + 60 <= now {
                    l.next_at = 0;
                }
                self.rev += 1;
            }
            Ask::SaveRule(mut r) => {
                r.name = typed(&r.name, 100);
                r.must = typed(&r.must, 300);
                r.must_not = typed(&r.must_not, 300);
                r.per_day = r.per_day.min(MOST_A_DAY as u32);
                r.feeds.retain(|f| self.conf.feeds.iter().any(|x| x.id == *f));
                if r.max_mb > 0 && r.min_mb > r.max_mb {
                    return Err("The smallest size is bigger than the largest.".into());
                }
                if r.id == 0 {
                    if self.conf.rules.len() >= MOST_RULES {
                        return Err(format!("At most {MOST_RULES} rules."));
                    }
                    r.id = self.conf.next;
                    self.conf.next += 1;
                    r.since = now;
                    self.conf.rules.push(r);
                } else {
                    let old = self.conf.rules.iter_mut().find(|x| x.id == r.id).ok_or("That rule isn't there any more.")?;
                    // Switched on: only what comes from now on.
                    r.since = if r.on && !old.on { now } else { old.since };
                    *old = r;
                }
                self.save_conf()?;
            }
            Ask::RemoveRule(id) => {
                self.conf.rules.retain(|r| r.id != id);
                self.save_conf()?;
            }
            Ask::Preview(r) => return Ok((Answer::Preview(self.preview(&r)), then)),
            Ask::Take(n) => {
                let f = self.found.iter_mut().find(|f| f.n == n).ok_or("It isn't in the list any more.")?;
                if f.state != State::Adding {
                    f.state = State::Adding;
                    then.push(Then::Add(n, false));
                }
                self.rev += 1;
            }
            Ask::Skip(n) => {
                self.found.retain(|f| f.n != n || f.state == State::Adding);
                self.rev += 1;
                self.save_lists();
            }
            Ask::Clear => {
                self.found.retain(|f| !matches!(f.state, State::Failed(_)));
                self.rev += 1;
                self.save_lists();
            }
        }
        Ok((Answer::Done, then))
    }

    /// What a rule would have taken from what's in the feeds now, before it's
    /// switched on: its words, sizes, feeds and doubles. Not the day's limit.
    pub fn preview(&self, r: &Rule) -> Vec<Shown> {
        let mut titles = HashSet::new();
        let mut hashes = HashSet::new();
        let mut out = Vec::new();
        for f in &self.conf.feeds {
            let Some(l) = self.live.get(&f.id) else { continue };
            for e in &l.entries {
                if !r.fits(f.id, e) {
                    continue;
                }
                if r.no_doubles && (!titles.insert(title_key(&e.title)) || (!e.hash.is_empty() && !hashes.insert(e.hash.clone()))) {
                    continue;
                }
                out.push(Shown { feed: f.id, host: host_of(&f.url), entry: e.clone() });
                if out.len() >= 500 {
                    return out;
                }
            }
        }
        out
    }

    pub fn get(&self, n: u64) -> Option<&Found> {
        self.found.iter().find(|f| f.n == n)
    }

    /// The end of one that was being added.
    pub fn added(&mut self, n: u64, r: Result<(), String>) {
        match r {
            Ok(()) => self.found.retain(|f| f.n != n),
            Err(why) => {
                if let Some(f) = self.found.iter_mut().find(|f| f.n == n) {
                    f.state = State::Failed(why);
                }
            }
        }
        self.rev += 1;
        self.save_lists();
    }

    /// It couldn't be added now (no download part): it waits for an OK again.
    pub fn back(&mut self, n: u64) {
        if let Some(f) = self.found.iter_mut().find(|f| f.n == n) {
            f.state = State::Waiting;
        }
        self.rev += 1;
        self.save_lists();
    }

    /// Goes up with every change the window should see.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    pub fn waiting(&self) -> usize {
        self.found.iter().filter(|f| f.state == State::Waiting).count()
    }

    pub fn board(&self, ready: bool, vpn: &'static str) -> Board {
        let host = |id: u32| self.conf.feeds.iter().find(|f| f.id == id).map(|f| host_of(&f.url)).unwrap_or_else(|| "a feed that was removed".into());
        let row = |e: &Entry| EntryRow { title: e.title.clone(), size: e.size, date: e.date, kind: e.kind(), page: feedxml::display_page(&e.page) };
        Board {
            rev: self.rev,
            ready,
            on: self.conf.on,
            start: self.conf.start,
            minutes: self.conf.minutes,
            vpn,
            feeds: self
                .conf
                .feeds
                .iter()
                .map(|f| {
                    let l = self.live.get(&f.id).cloned().unwrap_or_default();
                    FeedRow { id: f.id, on: f.on, host: host_of(&f.url), busy: l.busy, last_ok: l.last_ok, said: l.said.clone(), entries: l.entries.iter().map(row).collect() }
                })
                .collect(),
            rules: self.conf.rules.clone(),
            found: self
                .found
                .iter()
                .map(|f| FoundRow {
                    n: f.n,
                    host: host(f.feed),
                    rule: self.conf.rules.iter().find(|r| r.id == f.rule).map(|r| r.name.clone()).unwrap_or_default(),
                    at: f.at,
                    title: f.entry.title.clone(),
                    size: f.entry.size,
                    date: f.entry.date,
                    kind: f.entry.kind(),
                    state: match f.state {
                        State::Waiting => "waiting",
                        State::Adding => "adding",
                        State::Failed(_) => "failed",
                    },
                    said: if let State::Failed(w) = &f.state { w.clone() } else { String::new() },
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("honryuu-feeds-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn e(title: &str, n: u32, size: u64, date: u64) -> Entry {
        Entry { title: title.into(), link: format!("magnet:?xt=urn:btih:{:040x}", n), size, date, id: format!("id{n}"), hash: format!("{:040x}", n), ..Entry::default() }
    }

    #[test]
    fn words_whole_or_not() {
        let r = Rule { must: "Hi".into(), whole: true, ..Rule::default() };
        assert!(r.fits(1, &e("Hi there", 1, 0, 0)) && r.fits(1, &e("say hi!", 1, 0, 0)) && !r.fits(1, &e("Hiking", 1, 0, 0)));
        let r = Rule { whole: false, ..r };
        assert!(r.fits(1, &e("Hiking", 1, 0, 0)));
        let r = Rule { must: "river 2026".into(), must_not: "cam".into(), whole: true, ..Rule::default() };
        assert!(r.fits(1, &e("River Survey 2026", 1, 0, 0)) && !r.fits(1, &e("River 2026 CAM", 1, 0, 0)) && !r.fits(1, &e("River 2025", 1, 0, 0)));
        // 水 is a word of its own between other signs.
        let r = Rule { must: "水".into(), ..Rule::default() };
        assert!(r.fits(1, &e("音.水.mkv", 1, 0, 0)) && !r.fits(1, &e("水道", 1, 0, 0)));
        let sized = Rule { min_mb: 100, max_mb: 800, ..Rule::default() };
        assert!(sized.fits(1, &e("a", 1, 700 * MIB, 0)) && !sized.fits(1, &e("a", 1, 900 * MIB, 0)) && !sized.fits(1, &e("a", 1, 0, 0)));
        let only = Rule { feeds: vec![2], ..Rule::default() };
        assert!(!only.fits(1, &e("a", 1, 0, 0)) && only.fits(2, &e("a", 1, 0, 0)));
        assert!(!Rule::default().fits(1, &Entry { title: "no link".into(), ..Entry::default() }));
    }

    #[test]
    fn settings_survive_and_odd_lines_cost_little() {
        let h = home("conf");
        let mut c = Conf { on: true, start: true, minutes: 45, ..Conf::default() };
        c.feeds.push(Feed { id: 3, on: true, url: "https://example.org/rss?passkey=abc".into() });
        c.rules.push(Rule { id: 4, on: true, name: "A\tB".into(), must: "x y".into(), feeds: vec![3], min_mb: 1, max_mb: 2, per_day: 7, since: 99, ..Rule::default() });
        c.save(&h).unwrap();
        let d = Conf::load(&h);
        assert_eq!((d.on, d.start, d.minutes, d.feeds.len(), d.next), (true, true, 45, 1, 5));
        assert_eq!(d.rules[0].name, "A B");
        assert_eq!((d.rules[0].per_day, d.rules[0].since, d.rules[0].feeds.clone()), (7, 99, vec![3]));
        fs::write(Conf::path(&h), "on=1\nminutes=1\nfeed=1\t1\tfile:///C:/x\nfeed=2\t1\thttp://a/\nrule=broken\nfeed=x\n").unwrap();
        let d = Conf::load(&h);
        assert!(d.on && d.minutes == FEWEST_MINUTES && d.feeds.is_empty() && d.rules.is_empty());
        let _ = fs::remove_dir_all(h);
    }

    #[test]
    fn the_box_is_checked_again() {
        let now = 1_800_000_000;
        let blob = "Evil\u{202e}exe.mp4\tjavascript:alert(1)\tfile:///C:/\t99999999999999999999\t9999999999\tZZ\tid\n\
                    Fine\tmagnet:?xt=urn:btih:0123456789ABCDEF0123456789ABCDEF01234567\t\t5\t1700000000\t\t\n\
                    too\tmany\tfields\there\t1\t2\t3\t4\t5\n\
                    \t\t\t0\t0\t\t\n";
        let d = decode(blob.as_bytes(), now);
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].title.as_str(), d[0].link.as_str(), d[0].size, d[0].date, d[0].hash.as_str()), ("Evil?exe.mp4", "", 0, 0, ""));
        assert_eq!(d[1].hash, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(d[1].kind(), "m");
        let long = format!("{}\t\t\t0\t0\t\t\n", "x".repeat(100_000));
        assert_eq!(decode(long.as_bytes(), now)[0].title.chars().count(), feedxml::TITLE);
        let many: String = (0..5000).map(|i| format!("t{i}\t\t\t0\t0\t\t\n")).collect();
        assert_eq!(decode(many.as_bytes(), now).len(), feedxml::ENTRIES);
        // Round trip.
        let x = vec![e(&"a".repeat(10), 7, 5, 1_700_000_000), Entry { seeders: Some(12), ..e("b", 8, 6, 1_700_000_000) }];
        assert_eq!(decode(&encode(&x), now), x);
    }

    #[test]
    fn reasons_are_our_own_words() {
        assert!(reason("feed:<script>alert(1)</script>").ends_with("can read."));
        assert!(reason("feed:it's cut off").contains("cut off"));
        assert!(reason("status:403").contains("key"));
        assert_eq!(reason("nonsense\u{202e}"), "It couldn't be read.");
    }

    #[test]
    fn rules_take_only_whats_new_once_and_not_too_many() {
        let h = home("rules");
        let mut f = Feeds::open(&h);
        let t0 = 1_800_000_000;
        f.apply(Ask::Switch(true), t0).unwrap();
        f.apply(Ask::AddFeed("https://example.org/rss?passkey=SECRET".into()), t0).unwrap();
        let feed = f.conf.feeds[0].id;
        f.apply(Ask::SaveRule(Rule { on: true, must: "river".into(), per_day: 3, ..Rule::default() }), t0).unwrap();
        let none = |_: &str| false;
        assert_eq!(f.due(t0).len(), 1);
        assert!(f.due(t0).is_empty(), "read twice at once");
        // The first reading: an old dated one, and undated ones that were there before.
        let first = vec![e("River old", 1, 0, t0 - 100), e("River undated", 2, 0, 0), e("Lake new", 3, 0, t0 + 10)];
        assert_eq!(f.read(feed, Ok(first.clone()), t0 + 20, &none).0, 0);
        // Later: new ones come, with and without a date, and doubles.
        let mut second = first.clone();
        second.extend([e("River new", 4, 0, t0 + 30), e("River fresh", 5, 0, 0), e("river  NEW", 6, 0, t0 + 40), e("River in list", 7, 0, t0 + 50)]);
        let have = |h: &str| h == format!("{:040x}", 7);
        let (n, then) = f.read(feed, Ok(second.clone()), t0 + 2000, &have);
        assert_eq!((n, then.len()), (2, 0));
        assert_eq!(f.waiting(), 2);
        let titles: Vec<&str> = f.found.iter().map(|x| x.entry.title.as_str()).collect();
        assert_eq!(titles, ["River new", "River fresh"]);
        // Read again: nothing is found twice.
        assert_eq!(f.read(feed, Ok(second), t0 + 4000, &have).0, 0);
        // At most 3 a day: of four more, one comes.
        let more: Vec<Entry> = (10..14).map(|i| e(&format!("River {i}"), i, 0, t0 + 5000)).collect();
        assert_eq!(f.read(feed, Ok(more.clone()), t0 + 6000, &none).0, 1);
        // The next day, more again.
        let later: Vec<Entry> = (20..30).map(|i| e(&format!("River {i}"), i, 0, t0 + DAY + 10)).collect();
        assert_eq!(f.read(feed, Ok(later), t0 + DAY + 7000, &none).0, 3);
        // What the window sees has no links, so no keys.
        let b = f.board(true, "up");
        assert_eq!(b.feeds[0].host, "example.org");
        assert!(!format!("{b:?}").contains("SECRET") && !format!("{b:?}").contains("magnet:"));
        // A restart remembers what was decided.
        let mut g = Feeds::open(&h);
        assert_eq!(g.waiting(), 6);
        g.apply(Ask::Switch(true), t0).unwrap();
        assert_eq!(g.read(feed, Ok(more), t0 + DAY + 8000, &none).0, 0);
        let _ = fs::remove_dir_all(h);
    }

    #[test]
    fn found_ones_start_or_wait() {
        let h = home("start");
        let mut f = Feeds::open(&h);
        let t0 = 1_800_000_000;
        f.apply(Ask::Switch(true), t0).unwrap();
        f.apply(Ask::AddFeed("https://example.org/a".into()), t0).unwrap();
        f.apply(Ask::SaveRule(Rule { on: true, per_day: 0, ..Rule::default() }), t0).unwrap();
        f.apply(Ask::Start(true), t0).unwrap();
        let feed = f.conf.feeds[0].id;
        f.due(t0);
        f.read(feed, Ok(vec![]), t0 + 1, &|_| false);
        let (n, then) = f.read(feed, Ok(vec![e("x", 1, 0, t0 + 5)]), t0 + 10, &|_| false);
        assert_eq!((n, then), (1, vec![Then::Add(1, true)]));
        f.added(1, Err("Couldn't save it.".into()));
        assert_eq!(f.board(true, "up").found[0].state, "failed");
        f.apply(Ask::Clear, t0).unwrap();
        assert!(f.found.is_empty());
        f.apply(Ask::Start(false), t0).unwrap();
        f.read(feed, Ok(vec![e("x", 1, 0, t0 + 5), e("y", 2, 0, t0 + 6)]), t0 + 20, &|_| false);
        let n = f.found[0].n;
        let (_, then) = f.apply(Ask::Take(n), t0).unwrap();
        assert_eq!(then, vec![Then::Add(n, false)]);
        assert!(f.apply(Ask::Take(n), t0).unwrap().1.is_empty(), "added twice");
        f.added(n, Ok(()));
        assert!(f.found.is_empty());
        // A preview shows what's there, a feed that's gone switches its rules off.
        assert_eq!(f.preview(&Rule { must: "y".into(), ..Rule::default() }).len(), 1);
        f.apply(Ask::SaveRule(Rule { on: true, feeds: vec![feed], ..Rule::default() }), t0).unwrap();
        f.apply(Ask::RemoveFeed(feed), t0).unwrap();
        assert!(!f.conf.rules.last().unwrap().on);
        for bad in ["http://example.org/", "file:///C:/feed.xml", "javascript:alert(1)", "https://user:pw@example.org/"] {
            assert!(f.apply(Ask::AddFeed(bad.into()), t0).is_err(), "{bad}");
        }
        for i in 0..MOST_FEEDS {
            f.apply(Ask::AddFeed(format!("https://example.org/{i}")), t0).unwrap();
        }
        assert!(f.apply(Ask::AddFeed("https://example.org/one-more".into()), t0).is_err());
        let _ = fs::remove_dir_all(h);
    }
}
