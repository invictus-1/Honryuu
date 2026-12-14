//! How much went up and down, and every torrent that was ever in the list.
//! One file, encrypted as a whole (see crypto.rs). Numbers and names come from
//! the boxed worker, so nothing in here trusts them.

use std::collections::BTreeMap;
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
        let mut r = Records { home: home.into(), key: None, traffic: BTreeMap::new(), vpns: vec![], history: BTreeMap::new(), before: [0; 3], changed: false, problem: None };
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
        let e = self.history.entry(id.to_string()).or_default();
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
        self.changed |= before != (e.size, e.down, e.up, e.finished);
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
        }
    }

    /// Everything that isn't in the list any more.
    pub fn forget_history(&mut self) {
        self.history.retain(|_, e| e.removed == 0);
        self.changed = true;
    }

    pub fn forget_traffic(&mut self) {
        self.traffic.clear();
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
}
