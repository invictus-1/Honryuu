//! The watched folder: torrent files that land in it are added by themselves.
//!
//! Off until somebody chooses a folder. What's in it at that moment stays out; afterwards every new
//! file counts once, also one that came while Honryuu was closed. The files themselves are never
//! changed, moved or deleted.
//!
//! The download part in its box isn't trusted, so it must never be able to put a torrent in here:
//! a folder it may write into can't be watched, and neither does a file it may write to count.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::moving::no_links;
use crate::opens::is_torrent;
use crate::store;
use crate::supervisor::box_places;

const FIRST: &str = "Honryuu watched folder, format 1";
/// How many come out of one look. The rest comes with the next ones.
const AT_ONCE: usize = 50;

/// Whether `p` is this folder, or somewhere in it.
pub fn within(folder: &Path, p: &Path) -> bool {
    let low = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let (folder, p) = (low(folder), low(p));
    !folder.is_empty() && (p == folder || p.starts_with(&format!("{folder}\\")))
}

/// Whether the box may write to this file or into this folder.
pub fn open_to_box(home: &Path, download_dir: &Path, p: &Path) -> bool {
    within(download_dir, p) || box_places(home).iter().any(|k| within(k, p))
}

/// Whether this folder can be watched. Looks at the path first: even asking whether a folder on
/// another computer exists would go past the VPN.
pub fn allowed(home: &Path, download_dir: &Path, folder: &Path) -> Result<PathBuf, String> {
    let folder = store::tidy(folder);
    let no = |why: &str| Err(why.to_string());
    if store::on_the_network(&folder.to_string_lossy()) {
        return no("Folders on the network can't be watched: that would go past your VPN.");
    }
    if !folder.is_absolute() || folder.components().any(|c| c == std::path::Component::ParentDir) {
        return no("It isn't clear which folder that is.");
    }
    if !no_links(&folder, &mut HashSet::new()) {
        return no("That folder is a link to another place. Choose the real one.");
    }
    if !folder.is_dir() {
        return no("That folder isn't there. Is its drive connected?");
    }
    // It can have a second, short name.
    let real = fs::canonicalize(&folder).map_err(|_| "That folder can't be opened.")?;
    let real = real.to_string_lossy();
    let real = real.strip_prefix("\\\\?\\").unwrap_or(&real);
    if store::on_the_network(real) {
        return no("Folders on the network can't be watched: that would go past your VPN.");
    }
    if [folder.as_path(), Path::new(real)].iter().any(|f| open_to_box(home, download_dir, f)) {
        return no("Downloads are saved in that folder, and a download could bring its own torrents. Choose another one.");
    }
    Ok(folder)
}

/// The same for the same file, and another one when it's written again.
/// Our own sum: the one in Rust may change with the next version, and then everything would look new.
fn sum(parts: &[&[u8]]) -> u64 {
    parts.iter().flat_map(|p| p.iter().chain(&[0])).fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3))
}

/// A torrent file that's new and completely there.
#[derive(Debug, Clone)]
pub struct New {
    pub path: PathBuf,
    key: u64,
    time: u64,
}

pub struct Watch {
    folder: PathBuf,
    note: PathBuf,
    /// What isn't new any more. None: not known yet, then the first look decides.
    seen: Option<BTreeSet<u64>>,
    /// What the last look found. Only a file that looks the same twice is complete.
    last: HashSet<u64>,
    tries: HashMap<u64, u32>,
}

impl Watch {
    fn note(home: &Path) -> PathBuf {
        home.join("watched.txt")
    }

    /// Goes on with the folder that was watched before.
    pub fn open(home: &Path, folder: &Path) -> Watch {
        let note = Self::note(home);
        let seen = fs::read_to_string(&note).ok().and_then(|t| {
            let mut l = t.lines();
            (l.next()? == FIRST && l.next()? == Self::mark(folder)).then_some(())?;
            l.map(|x| u64::from_str_radix(x, 16).ok()).collect()
        });
        Watch { folder: folder.into(), note, seen, last: HashSet::new(), tries: HashMap::new() }
    }

    /// Starts with a folder: everything that's in it now stays out.
    pub fn begin(home: &Path, folder: &Path) -> io::Result<Watch> {
        let mut w = Watch { folder: folder.into(), note: Self::note(home), seen: None, last: HashSet::new(), tries: HashMap::new() };
        w.look()?;
        // Without the note the next start would take today's files for old ones, and that's harmless.
        Ok(w)
    }

    /// Forgets everything about it.
    pub fn end(home: &Path) {
        let _ = fs::remove_file(Self::note(home));
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn mark(folder: &Path) -> String {
        format!("{:016x}", sum(&[folder.to_string_lossy().to_lowercase().as_bytes()]))
    }

    fn save(&self) -> bool {
        let mut t = format!("{FIRST}\n{}\n", Self::mark(&self.folder));
        self.seen.iter().flatten().for_each(|k| t += &format!("{k:016x}\n"));
        store::write_whole(&self.note, t.as_bytes())
    }

    fn there(&self) -> io::Result<Vec<New>> {
        // The letter can belong to another computer by now.
        if store::on_the_network(&self.folder.to_string_lossy()) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let mut all = Vec::new();
        for e in fs::read_dir(&self.folder)? {
            let e = e?;
            let path = e.path();
            // What it says about a link is about the link itself, so links stay out.
            let Some(m) = is_torrent(&path).then(|| e.metadata().ok()).flatten().filter(|m| m.is_file()) else { continue };
            let time = m.last_write_time();
            let key = sum(&[e.file_name().to_string_lossy().to_lowercase().as_bytes(), &m.len().to_le_bytes(), &time.to_le_bytes()]);
            all.push(New { path, key, time });
        }
        all.sort_by(|a, b| (a.time, &a.path).cmp(&(b.time, &b.path)));
        Ok(all)
    }

    /// The new ones, oldest first. An error: the folder can't be read right now.
    pub fn look(&mut self) -> io::Result<Vec<New>> {
        let all = self.there()?;
        let now: HashSet<u64> = all.iter().map(|n| n.key).collect();
        let Some(seen) = &mut self.seen else {
            self.seen = Some(now.iter().copied().collect());
            self.last = now;
            self.save();
            return Ok(Vec::new());
        };
        // What's gone is forgotten: if it comes back, somebody put it there again.
        let before = seen.len();
        seen.retain(|k| now.contains(k));
        let fewer = seen.len() < before;
        self.tries.retain(|k, _| now.contains(k));
        let new = all.into_iter().filter(|n| !seen.contains(&n.key) && self.last.contains(&n.key)).take(AT_ONCE).collect();
        self.last = now;
        if fewer {
            self.save();
        }
        Ok(new)
    }

    /// These are dealt with. False if that couldn't be written down.
    pub fn done(&mut self, some: &[New]) -> bool {
        if some.is_empty() {
            return true;
        }
        self.seen.get_or_insert_with(BTreeSet::new).extend(some.iter().map(|n| n.key));
        self.save()
    }

    /// It didn't work with this one. True the `most`th time: then it isn't worth another try.
    pub fn failed(&mut self, n: &New, most: u32) -> bool {
        let t = self.tries.entry(n.key).or_default();
        *t += 1;
        *t >= most
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own. Not the temp folder: that one is inside AppData.
    fn place(name: &str) -> (PathBuf, PathBuf) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("watch-tests").join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (home, folder) = (root.join("home"), root.join("Torrents 水"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&folder).unwrap();
        (home, folder)
    }
    fn clear(home: &Path) {
        fs::remove_dir_all(home.parent().unwrap()).unwrap();
    }
    fn names(w: &mut Watch) -> Vec<String> {
        w.look().unwrap().iter().map(|n| n.path.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn only_new_ones_and_each_once() {
        let (home, dir) = place("once");
        fs::write(dir.join("old.torrent"), "d1").unwrap();
        let mut w = Watch::begin(&home, &dir).unwrap();
        assert!(names(&mut w).is_empty() && names(&mut w).is_empty());
        fs::write(dir.join("new.TORRENT"), "d2").unwrap();
        fs::write(dir.join("film.mkv"), "d2").unwrap();
        fs::create_dir(dir.join("folder.torrent")).unwrap();
        assert!(names(&mut w).is_empty(), "it could still be growing");
        assert_eq!(names(&mut w), ["new.TORRENT"]);
        // Still growing: it has to stand still first.
        fs::write(dir.join("new.TORRENT"), "d2 and more").unwrap();
        assert!(names(&mut w).is_empty());
        let n = w.look().unwrap();
        assert!(n.len() == 1 && w.done(&n) && names(&mut w).is_empty());
        // Closed and opened again: only what came meanwhile.
        fs::write(dir.join("later.torrent"), "d3").unwrap();
        let mut w = Watch::open(&home, &dir);
        assert!(names(&mut w).is_empty());
        assert_eq!(names(&mut w), ["later.torrent"]);
        // Taken away and put back: wanted again. The note keeps nothing about it meanwhile.
        fs::remove_file(dir.join("new.TORRENT")).unwrap();
        assert_eq!(names(&mut w), ["later.torrent"]);
        assert_eq!(fs::read_to_string(home.join("watched.txt")).unwrap().lines().count(), 3);
        fs::write(dir.join("new.TORRENT"), "d2 and more").unwrap();
        w.look().unwrap();
        assert_eq!(names(&mut w).len(), 2);
        clear(&home);
    }

    /// Whatever happens to the note, a folder full of old torrents is never added all at once.
    #[test]
    fn a_lost_note_adds_nothing() {
        let (home, dir) = place("note");
        let other = home.parent().unwrap().join("other");
        fs::create_dir(&other).unwrap();
        for d in [&dir, &other] {
            fs::write(d.join("a.torrent"), "d1").unwrap();
        }
        let good = {
            Watch::begin(&home, &dir).unwrap();
            fs::read_to_string(home.join("watched.txt")).unwrap()
        };
        for bad in [None, Some(String::new()), Some("nonsense".into()), Some(format!("{good}not a number\n"))] {
            match bad {
                None => fs::remove_file(home.join("watched.txt")).unwrap(),
                Some(t) => fs::write(home.join("watched.txt"), t).unwrap(),
            }
            let mut w = Watch::open(&home, &dir);
            assert!(names(&mut w).is_empty() && names(&mut w).is_empty());
        }
        // The note is about another folder.
        let mut w = Watch::open(&home, &other);
        assert!(names(&mut w).is_empty() && names(&mut w).is_empty());
        // The drive is away for a while, and then back with everything as it was.
        let mut w = Watch::begin(&home, &dir).unwrap();
        let away = home.parent().unwrap().join("away");
        fs::rename(&dir, &away).unwrap();
        assert!(w.look().is_err() && Watch::open(&home, &dir).look().is_err());
        fs::rename(&away, &dir).unwrap();
        assert!(names(&mut w).is_empty() && names(&mut w).is_empty());
        Watch::end(&home);
        assert!(!home.join("watched.txt").exists());
        clear(&home);
    }

    #[test]
    fn never_where_the_box_can_write() {
        let (home, dir) = place("box");
        let root = home.parent().unwrap().to_path_buf();
        let down = root.join("Downloads here");
        let inner = down.join("inner");
        fs::create_dir_all(&inner).unwrap();
        assert_eq!(allowed(&home, &down, &dir).unwrap(), dir);
        assert!(allowed(&home, &down, &root).is_ok(), "only what's right in it counts, not the folders in it");
        for no in [&down, &inner, &root.join("not there"), &PathBuf::from("\\\\server\\share"), &PathBuf::from("somewhere"), &dir.join("..").join("Downloads here")] {
            assert!(allowed(&home, &down, no).is_err(), "{}", no.display());
        }
        assert!(within(&root, &dir) && within(&dir, &PathBuf::from(dir.to_string_lossy().to_uppercase())) && !within(&dir, &root) && !within(Path::new(""), &dir));
        // Torrents that were moved: one has a whole folder, one only its own file.
        let file = dir.join("mine.torrent");
        crate::supervisor::note_places(&home, &[inner.clone(), file.clone()]).unwrap();
        assert!(open_to_box(&home, Path::new(""), &inner.join("x.torrent")) && open_to_box(&home, Path::new(""), &file));
        assert!(!open_to_box(&home, Path::new(""), &dir) && !open_to_box(&home, Path::new(""), &dir.join("mine.torrent2")));
        clear(&home);
    }

    #[test]
    fn gives_up_in_the_end() {
        let (home, dir) = place("tries");
        let mut w = Watch::begin(&home, &dir).unwrap();
        fs::write(dir.join("a.torrent"), "d").unwrap();
        w.look().unwrap();
        let n = w.look().unwrap();
        assert_eq!((1..).find(|_| w.failed(&n[0], 5)), Some(5));
        clear(&home);
    }
}
