//! How much went up and down, and every torrent that was ever in the list.
//! One file, encrypted as a whole (see crypto.rs). Numbers and names come from
//! the boxed worker, so nothing in here trusts them.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::crypto::Key;
use crate::proto::clean;
use crate::store::write_whole;

/// In and out: TCP, uTP, DHT, trackers; then the part of it that was files.
pub const KINDS: usize = 10;
pub type Traffic = [u64; KINDS];

const WHAT: &[u8] = b"Honryuu records, format 1";
/// Hours are kept this long; older ones are added up to days.
const HOURS_KEPT: u64 = 100 * 24;
/// More than any home connection does in a second (80 Gbit/s).
const FASTEST: u64 = 10_000_000_000;
const MOST_ENTRIES: usize = 200_000;
/// Hours (or folded days) of single torrents kept at most; the oldest go first.
const MOST_TORRENT_HOURS: usize = 300_000;

pub type Book = Arc<Mutex<Records>>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// Unix seconds, 0 = didn't happen.
    pub added: u64,
    pub finished: u64,
    pub removed: u64,
    pub size: u64,
    pub down: u64,
    pub up: u64,
    /// What was there before it was added again.
    down_before: u64,
    up_before: u64,
    pub private: bool,
    pub name: String,
    pub link: String,
}

pub struct Records {
    home: PathBuf,
    key: Option<Key>,
    /// (hour since 1970, VPN) -> bytes.
    pub traffic: BTreeMap<(u64, u16), Traffic>,
    pub vpns: Vec<String>,
    pub history: BTreeMap<String, Entry>,
    /// (hour since 1970, torrent) -> [down, up]: what each torrent moved, for
    /// "most downloaded / uploaded" in a time range. Folded to days like `traffic`.
    pub torrents: BTreeMap<(u64, String), [u64; 2]>,
    /// Not kept: when each torrent's counters were last seen in this run. The
    /// first look only sets the start, so totals brought from another app, or
    /// counted before a restart, never land in one hour.
    seen: HashMap<String, u64>,
    /// Down, up and since when we know it: what the app they came from had
    /// counted in all. Only a sum, so it isn't in any hour.
    pub before: [u64; 3],
    changed: bool,
    /// Something to tell the user once.
    pub problem: Option<&'static str>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Records {
    pub fn open(home: &Path) -> Records {
        let mut r = Records { home: home.into(), key: None, traffic: BTreeMap::new(), vpns: vec![], history: BTreeMap::new(), torrents: BTreeMap::new(), seen: HashMap::new(), before: [0; 3], changed: false, problem: None };
        let (key_file, file) = (r.key_file(), r.file());
        let locked = fs::read(&key_file).ok();
        r.key = locked.as_deref().and_then(Key::unlock);
        let mut lost = locked.is_some() && r.key.is_none();
        if let (Some(k), false) = (&r.key, lost) {
            // The copy from before the last save, if the newest is damaged.
            let read = |p: &Path| fs::read(p).ok().map(|b| k.decrypt(WHAT, &b));
            let text = match read(&file) {
                Some(Some(t)) => Some(t),
                None => read(&file.with_extension("old")).flatten(),
                Some(None) => {
                    let old = read(&file.with_extension("old")).flatten();
                    lost = old.is_none();
                    old
                }
            };
            if let Some(t) = text {
                r.parse(&String::from_utf8_lossy(&t));
            }
        }
        if r.key.is_none() && locked.is_none() && file.exists() {
            lost = true;
        }
        if lost {
            // Never thrown away: maybe a backup of the key turns up.
            for p in [&key_file, &file, &file.with_extension("old")] {
                let _ = fs::rename(p, format!("{}.unreadable-{}", p.display(), now()));
            }
            r.key = None;
            r.problem = Some("Your statistics and history can't be opened any more, so new ones were started. This happens when Windows was installed again. The old files are still there.");
        }
        if r.key.is_none() {
            let k = Key::new();
            if k.lock().is_some_and(|l| write_whole(&r.key_file(), &l)) {
                r.key = Some(k);
            } else {
                r.problem = Some("The key for your statistics and history couldn't be saved. They won't be kept.");
            }
        }
        r
    }

    /// False: there's no key, so nothing can be saved.
    pub fn keeps(&self) -> bool {
        self.key.is_some()
    }

    fn file(&self) -> PathBuf {
        self.home.join("records.bin")
    }

    fn key_file(&self) -> PathBuf {
        self.home.join("records.key")
    }

    /// Adds what came and went in the last `seconds`.
    pub fn add_traffic(&mut self, vpn: &str, seconds: u64, t: &Traffic) {
        if t.iter().all(|x| *x == 0) {
            return;
        }
        let most = FASTEST.saturating_mul(seconds.clamp(1, 3600));
        let vpn = clean(vpn.replace('\t', " "), 100);
        let n = match self.vpns.iter().position(|v| *v == vpn) {
            Some(n) => n,
            None if self.vpns.len() < 500 => {
                self.vpns.push(vpn);
                self.vpns.len() - 1
            }
            None => 0,
        };
        let b = self.traffic.entry((now() / 3600, n as u16)).or_default();
        for (to, from) in b.iter_mut().zip(t) {
            *to = to.saturating_add(*from.min(&most));
        }
        self.changed = true;
    }

    /// Its counters only ever grow, so moving in twice doesn't count twice.
    pub fn counted_before(&mut self, down: u64, up: u64) {
        let b = self.before;
        self.before = [b[0].max(down), b[1].max(up), now()];
        self.changed = true;
    }

    /// `id` is in the list now. `had`: what its own counters start with, if
    /// another app had it before.
    pub fn here(&mut self, id: &str, added: u64, name: &str, had: (u64, u64)) {
        if self.history.len() >= MOST_ENTRIES && !self.history.contains_key(id) {
            return;
        }
        let new = !self.history.contains_key(id);
        let e = self.history.entry(id.to_string()).or_default();
        // Just added (not brought from another app, not one that was there
        // while the history was off): all it has moved is from now, so the
        // first look counts too.
        if (new || e.removed > 0) && had == (0, 0) && now().saturating_sub(added) < 600 {
            self.seen.entry(id.to_string()).or_insert_with(now);
        }
        if e.removed > 0 {
            // Back again: it counts from zero, we go on from before.
            (e.down_before, e.up_before) = (e.down.saturating_sub(had.0), e.up.saturating_sub(had.1));
            e.removed = 0;
            e.added = added;
            self.changed = true;
        }
        if e.added == 0 {
            e.added = added;
        }
        if !name.is_empty() && e.name != name {
            e.name = clean(name.into(), 300);
            self.changed = true;
        }
    }

    pub fn about(&mut self, id: &str, private: bool, link: &str) {
        let Some(e) = self.history.get_mut(id) else { return };
        e.private = private;
        // Saved before it was known to be private: it can hold a personal key.
        if private && !e.link.is_empty() {
            e.link.clear();
            self.changed = true;
        }
        let good = link.starts_with("magnet:?") && link.len() <= 8192 && !link.contains(char::is_whitespace);
        let link = if private || !good { String::new() } else { clean(link.into(), 8192) };
        if !link.is_empty() && e.link != link {
            e.link = link;
            self.changed = true;
        }
    }

    pub fn progress(&mut self, id: &str, size: i64, down: i64, up: i64, finished: u64) {
        let Some(e) = self.history.get_mut(id) else { return };
        let n = |x: i64| u64::try_from(x).unwrap_or(0);
        let (down, up) = (e.down_before.saturating_add(n(down)), e.up_before.saturating_add(n(up)));
        let before = (e.size, e.down, e.up, e.finished);
        if size > 0 {
            e.size = n(size);
        }
        // Progress that was lost (a crash) doesn't undo what was counted.
        e.down = e.down.max(down);
        e.up = e.up.max(up);
        if finished > 0 {
            e.finished = finished;
        }
        let moved = [e.down - before.1, e.up - before.2];
        self.changed |= before != (e.size, e.down, e.up, e.finished);
        let t = now();
        if let Some(last) = self.seen.insert(id.to_string(), t) {
            // A lying worker can't make one torrent faster than any line.
            let most = FASTEST.saturating_mul(t.saturating_sub(last).clamp(1, 3600));
            let moved = moved.map(|x| x.min(most));
            if moved != [0, 0] {
                self.count_torrent(t / 3600, id, moved);
            }
        }
    }

    fn count_torrent(&mut self, hour: u64, id: &str, moved: [u64; 2]) {
        let key = (hour, id.to_string());
        if self.torrents.len() >= MOST_TORRENT_HOURS && !self.torrents.contains_key(&key) {
            let Some(oldest) = self.torrents.keys().next().cloned() else { return };
            self.torrents.remove(&oldest);
        }
        let b = self.torrents.entry(key).or_default();
        b[0] = b[0].saturating_add(moved[0]);
        b[1] = b[1].saturating_add(moved[1]);
        self.changed = true;
    }

    /// The torrents that moved the most from hour `from` to before hour `to`:
    /// (id, down) and (id, up), largest first, at most `n` each.
    pub fn tops(&self, from: u64, to: u64, n: usize) -> [Vec<(String, u64)>; 2] {
        let mut sum: HashMap<&str, [u64; 2]> = HashMap::new();
        for ((_, id), m) in self.torrents.range((from, String::new())..(to, String::new())) {
            let s = sum.entry(id).or_default();
            s[0] = s[0].saturating_add(m[0]);
            s[1] = s[1].saturating_add(m[1]);
        }
        [0, 1].map(|i| {
            let mut v: Vec<(String, u64)> = sum.iter().filter(|(_, m)| m[i] > 0).map(|(id, m)| (id.to_string(), m[i])).collect();
            v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            v.truncate(n);
            v
        })
    }

    /// It was in the list once, and isn't now.
    pub fn had(&self, id: &str) -> bool {
        self.history.get(id).is_some_and(|e| e.removed > 0)
    }

    pub fn removed(&mut self, id: &str) {
        if let Some(e) = self.history.get_mut(id) {
            e.removed = now();
            self.changed = true;
        }
    }

    pub fn forget(&mut self, ids: &[String]) {
        for id in ids {
            self.changed |= self.history.remove(id).is_some();
            self.seen.remove(id);
        }
        self.torrents.retain(|(_, id), _| !ids.contains(id));
    }

    /// Everything that isn't in the list any more.
    pub fn forget_history(&mut self) {
        self.history.retain(|_, e| e.removed == 0);
        let h = &self.history;
        self.torrents.retain(|(_, id), _| h.contains_key(id));
        self.changed = true;
    }

    pub fn forget_traffic(&mut self) {
        self.traffic.clear();
        self.torrents.clear();
        self.vpns.clear();
        self.before = [0; 3];
        self.changed = true;
    }

    /// Old hours become days (at noon, so every time zone puts it on the same
    /// day).
    fn fold(&mut self, now_hour: u64) {
        let edge = now_hour.saturating_sub(HOURS_KEPT);
        let edge = edge - edge % 24;
        let old: Vec<_> = self.traffic.range(..(edge, 0)).filter(|((h, _), _)| h % 24 != 12).map(|(k, v)| (*k, *v)).collect();
        for ((h, vpn), t) in old {
            self.traffic.remove(&(h, vpn));
            let b = self.traffic.entry((h - h % 24 + 12, vpn)).or_default();
            for (to, from) in b.iter_mut().zip(t) {
                *to = to.saturating_add(from);
            }
        }
        let old: Vec<_> = self.torrents.range(..(edge, String::new())).filter(|((h, _), _)| h % 24 != 12).map(|(k, v)| (k.clone(), *v)).collect();
        for ((h, id), m) in old {
            self.torrents.remove(&(h, id.clone()));
            let b = self.torrents.entry((h - h % 24 + 12, id)).or_default();
            b[0] = b[0].saturating_add(m[0]);
            b[1] = b[1].saturating_add(m[1]);
        }
    }

    /// Forgotten things must be gone from the copy too.
    pub fn save_clean(&mut self) -> bool {
        self.save() && {
            let _ = fs::remove_file(self.file().with_extension("old"));
            true
        }
    }

    pub fn save(&mut self) -> bool {
        if !self.changed {
            return true;
        }
        self.fold(now() / 3600);
        let Some(sealed) = self.key.as_ref().and_then(|k| k.encrypt(WHAT, self.text().as_bytes())) else { return false };
        let file = self.file();
        let _ = fs::rename(&file, file.with_extension("old"));
        let ok = write_whole(&file, &sealed);
        self.changed = !ok;
        ok
    }

    fn text(&self) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for v in &self.vpns {
            let _ = writeln!(s, "v\t{v}");
        }
        for ((h, v), t) in &self.traffic {
            let _ = write!(s, "t\t{h}\t{v}");
            for x in t {
                let _ = write!(s, "\t{x}");
            }
            s.push('\n');
        }
        for ((h, id), m) in &self.torrents {
            let _ = writeln!(s, "p\t{h}\t{}\t{}\t{id}", m[0], m[1]);
        }
        if self.before != [0; 3] {
            let _ = writeln!(s, "b\t{}\t{}\t{}", self.before[0], self.before[1], self.before[2]);
        }
        for (id, e) in &self.history {
            let _ = writeln!(
                s,
                "h\t{id}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                e.added, e.finished, e.removed, e.size, e.down, e.up, e.down_before, e.up_before, e.private as u8, e.link, e.name
            );
        }
        s
    }

    fn parse(&mut self, text: &str) {
        for l in text.split('\n') {
            let f: Vec<&str> = l.split('\t').collect();
            let n = |i: usize| f.get(i).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
            match f[0] {
                "v" if f.len() == 2 => self.vpns.push(f[1].into()),
                "t" if f.len() == 3 + KINDS => {
                    self.traffic.insert((n(1), n(2) as u16), std::array::from_fn(|i| n(3 + i)));
                }
                "b" if f.len() == 4 => self.before = [n(1), n(2), n(3)],
                "p" if f.len() == 5 && !f[4].is_empty() && self.torrents.len() < MOST_TORRENT_HOURS => {
                    self.torrents.insert((n(1), f[4].into()), [n(2), n(3)]);
                }
                "h" if f.len() == 13 => {
                    self.history.insert(
                        f[1].into(),
                        Entry {
                            added: n(2),
                            finished: n(3),
                            removed: n(4),
                            size: n(5),
                            down: n(6),
                            up: n(7),
                            down_before: n(8),
                            up_before: n(9),
                            private: n(10) == 1,
                            link: f[11].into(),
                            name: f[12].into(),
                        },
                    );
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("honryuu-records-{n}-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn kept_and_unreadable() {
        let d = home("kept");
        let mut r = Records::open(&d);
        assert!(r.problem.is_none());
        r.here("aa", 5, "A secret name\twith\na trap 水", (0, 0));
        r.about("aa", false, "magnet:?xt=urn:btih:aa&dn=secretname");
        r.progress("aa", 100, 50, 7, 9);
        r.add_traffic("My VPN", 1, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        assert!(r.save());
        for f in fs::read_dir(&d).unwrap() {
            let b = fs::read(f.unwrap().path()).unwrap();
            for secret in [&b"secret"[..], b"magnet", b"VPN"] {
                assert!(!b.windows(secret.len()).any(|w| w == secret));
            }
        }
        let s = Records::open(&d);
        assert_eq!((&s.history, &s.traffic, &s.vpns), (&r.history, &r.traffic, &r.vpns));
        assert!(s.history["aa"].name.contains("水") && s.history["aa"].down == 50);

        // Damaged: the copy from before is used.
        r.progress("aa", 100, 60, 7, 9);
        assert!(r.save());
        fs::write(d.join("records.bin"), b"broken").unwrap();
        let s = Records::open(&d);
        assert!(s.problem.is_none() && s.history["aa"].down == 50);

        // Another Windows: says so, starts new, keeps the old files.
        fs::write(d.join("records.key"), b"somebody else's").unwrap();
        let s = Records::open(&d);
        assert!(s.problem.is_some() && s.history.is_empty());
        assert!(fs::read_dir(&d).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().contains("unreadable")).count() >= 2);
        assert!(Records::open(&d).problem.is_none());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn added_again_goes_on_counting() {
        let d = home("again");
        let mut r = Records::open(&d);
        r.here("a", 1, "x", (0, 0));
        r.progress("a", 10, 10, 30, 2);
        assert!(!r.had("a") && !r.had("b"));
        r.removed("a");
        assert!(r.had("a"));
        r.here("a", 8, "x", (0, 0));
        assert!(!r.had("a"));
        r.progress("a", 10, 4, 1, 0);
        let e = &r.history["a"];
        assert_eq!((e.down, e.up, e.finished, e.removed, e.added), (14, 31, 2, 0, 8));
        // Private ones keep no link: it would hold a personal key.
        r.about("a", true, "magnet:?xt=urn:btih:a");
        assert!(r.history["a"].link.is_empty());
        // Nor one from before it was known to be private.
        r.about("a", false, "magnet:?xt=urn:btih:a&tr=https://t.example/key");
        assert!(!r.history["a"].link.is_empty() && r.save());
        r.about("a", true, "");
        assert!(r.save() && Records::open(&d).history["a"].link.is_empty());
        r.forget(&["a".into()]);
        assert!(r.history.is_empty());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn moved_in_twice_counts_once() {
        let d = home("twice");
        let mut r = Records::open(&d);
        r.here("a", 1, "x", (1000, 10_000));
        r.progress("a", 10, 1000, 12_000, 2);
        r.removed("a");
        // The other app knows nothing of the 2000 from here.
        r.here("a", 1, "x", (1000, 10_000));
        r.progress("a", 10, 1000, 10_005, 2);
        assert_eq!((r.history["a"].down, r.history["a"].up), (1000, 12_005));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn totals_of_before_count_once() {
        let d = home("before");
        let mut r = Records::open(&d);
        r.counted_before(1 << 50, 7);
        r.counted_before(5, 9);
        assert!(r.save());
        let mut r = Records::open(&d);
        assert_eq!(r.before[..2], [1 << 50, 9]);
        assert!(r.before[2] > 0 && r.traffic.is_empty());
        r.forget_traffic();
        assert!(r.save() && Records::open(&d).before == [0; 3]);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_hours_become_days_and_lies_are_capped() {
        let d = home("fold");
        let mut r = Records::open(&d);
        r.add_traffic("v", 1, &[u64::MAX; KINDS]);
        r.add_traffic("v", u64::MAX, &[u64::MAX; KINDS]);
        assert!(r.traffic.values().all(|t| t[0] <= FASTEST * 3601));
        r.traffic.clear();
        for h in 0..48 {
            r.traffic.insert((h, 0), [1; KINDS]);
        }
        r.traffic.insert((5000, 0), [3; KINDS]);
        r.fold(5000);
        r.fold(5000);
        assert_eq!(r.traffic.iter().map(|((h, _), t)| (*h, t[0])).collect::<Vec<_>>(), [(12, 24), (36, 24), (5000, 3)]);
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn each_torrent_counts_by_the_hour() {
        let d = home("tops");
        let mut r = Records::open(&d);
        let h = now() / 3600;
        // Just added: its first look counts.
        r.here("new", now(), "New", (0, 0));
        r.progress("new", 100, 50, 7, 0);
        // There before (or while the history was off): only what comes after the first look.
        r.here("old", 1, "Old", (0, 0));
        r.progress("old", 100, 1000, 0, 0);
        r.progress("old", 100, 1500, 30, 0);
        // Brought from another app: its old totals never land in an hour.
        r.here("moved", now(), "Moved", (9000, 9000));
        r.progress("moved", 100, 9000, 9000, 0);
        r.progress("moved", 100, 9010, 9000, 0);
        assert_eq!(r.tops(h, h + 1, 5), [vec![("old".into(), 500), ("new".into(), 50), ("moved".into(), 10)], vec![("old".into(), 30), ("new".into(), 7)]]);
        assert_eq!(r.tops(h, h + 1, 1)[0], [("old".to_string(), 500)]);
        assert!(r.tops(h + 1, h + 2, 5).iter().all(Vec::is_empty));
        // A lying worker is capped.
        r.progress("new", 100, i64::MAX, 7, 0);
        assert!(r.tops(h, h + 1, 1)[0][0].1 <= FASTEST * 3600);
        // Kept, folded like the rest, and forgotten with the torrent or the statistics.
        assert!(r.save());
        let mut r = Records::open(&d);
        assert_eq!(r.tops(h, h + 1, 5)[1], [("old".into(), 30), ("new".into(), 7)]);
        let day = (h - HOURS_KEPT - 72) - (h - HOURS_KEPT - 72) % 24;
        r.torrents.insert((day + 1, "old".into()), [1, 2]);
        r.torrents.insert((day + 20, "old".into()), [1, 2]);
        r.fold(h);
        assert_eq!(r.torrents.range(..(h - HOURS_KEPT, String::new())).map(|(_, m)| *m).collect::<Vec<_>>(), [[2, 4]]);
        r.forget(&["old".into()]);
        assert!(r.torrents.keys().all(|(_, id)| id != "old"));
        r.forget_traffic();
        assert!(r.torrents.is_empty() && r.save() && Records::open(&d).torrents.is_empty());
        fs::remove_dir_all(d).unwrap();
    }
}
