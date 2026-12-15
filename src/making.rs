//! Making a torrent to share your own files.
//!
//! What may be shared is checked here before the boxed part reads anything: only something
//! inside the download folder (the only place the box may read), no links, not endlessly many
//! files. Trackers and web seeds are checked too, because the .torrent carries them to everyone
//! who gets it. The box then reads the files and computes the pieces (`hr_make_torrent_for`).

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// More files than any sensible torrent has, and fewer than would make its list huge.
pub const MOST_FILES: u64 = 100_000;
/// The .torrent itself: one too big for others to open is no use.
pub const MOST_TORRENT: usize = 20 << 20;
/// Trackers or web seeds.
pub const MOST_ADDRESSES: usize = 30;
const REPARSE_POINT: u32 = 0x400;

#[derive(Debug, PartialEq)]
pub struct Size {
    pub files: u64,
    pub bytes: u64,
}

/// `path` lies inside `folder` (both as they really are on the disk), and is not the folder
/// itself. Then where it really is, as a plain path on a drive.
pub fn within(folder: &Path, path: &Path) -> Option<PathBuf> {
    let root = fs::canonicalize(folder).ok()?;
    let real = fs::canonicalize(path).ok()?;
    if real == root || !real.starts_with(&root) {
        return None;
    }
    real.to_string_lossy().strip_prefix(r"\\?\").filter(|r| r.as_bytes().get(1) == Some(&b':')).map(PathBuf::from)
}

/// What would be shared, counted: a file, or a folder with everything in it.
pub fn look(path: &Path) -> Result<Size, String> {
    let mut size = Size { files: 0, bytes: 0 };
    let mut todo = vec![path.to_path_buf()];
    while let Some(p) = todo.pop() {
        let m = fs::symlink_metadata(&p).map_err(|_| "Part of it can't be read. Check that nothing else has it open.".to_string())?;
        if m.file_attributes() & REPARSE_POINT != 0 {
            return Err("It holds a link to somewhere else. Honryuu only shares real files: copy them in instead.".into());
        }
        if m.is_dir() {
            for e in fs::read_dir(&p).map_err(|_| "A folder in it can't be read.".to_string())? {
                todo.push(e.map_err(|_| "A folder in it can't be read.".to_string())?.path());
            }
        } else {
            size.files += 1;
            size.bytes += m.len();
            if size.files > MOST_FILES {
                return Err(format!("It has more than {MOST_FILES} files. Share it in smaller parts, or pack it first."));
            }
        }
    }
    if size.bytes == 0 {
        return Err("There's nothing in it to share: every file is empty.".into());
    }
    Ok(size)
}

/// Trackers (`web` false) or web seeds (`web` true): one address per line, empty lines
/// left out, each one checked. They go to everyone who gets the torrent, so nothing odd.
pub fn addresses(text: &str, web: bool) -> Result<Vec<String>, String> {
    let what = if web { "web seed" } else { "tracker" };
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !address_ok(line, web) {
            let shown: String = line.chars().take(60).collect();
            return Err(format!("“{shown}” isn't a {what} address. It starts with {}, and has no spaces.", if web { "http:// or https://" } else { "udp://, http:// or https://" }));
        }
        if !out.iter().any(|o| o.eq_ignore_ascii_case(line)) {
            out.push(line.to_string());
        }
    }
    if out.len() > MOST_ADDRESSES {
        return Err(format!("At most {MOST_ADDRESSES} {what}s."));
    }
    Ok(out)
}

fn address_ok(a: &str, web: bool) -> bool {
    let Some((scheme, rest)) = a.split_once("://") else { return false };
    let scheme = scheme.to_ascii_lowercase();
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    // "[v6]" or a name, then maybe ":port".
    let (name, port) = match host.strip_prefix('[') {
        Some(r) => match r.split_once(']') {
            Some((v6, port)) if v6.contains(':') && v6.chars().all(|c| c.is_ascii_hexdigit() || c == ':') => (v6, port),
            _ => return false,
        },
        None => host.find(':').map_or((host, ""), |i| (&host[..i], &host[i..])),
    };
    let port_ok = port.is_empty() || port.strip_prefix(':').is_some_and(|p| p.parse::<u16>().is_ok_and(|p| p > 0));
    a.len() <= 500
        && port_ok
        && (scheme == "http" || scheme == "https" || (!web && scheme == "udp"))
        && a.chars().all(|c| c.is_ascii_graphic())
        && !host.contains('@')
        && !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-.:".contains(c))
}

/// "Name.torrent" for what's shared.
pub fn file_name(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
    format!("{}.torrent", if name.trim().is_empty() { "Shared" } else { name.trim() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_addresses_go_in() {
        assert_eq!(addresses("udp://tracker.example.org:6969/announce\n\n https://t.example.net/a \n", false).unwrap().len(), 2);
        assert_eq!(addresses("https://a.example/x\nHTTPS://A.EXAMPLE/X", false).unwrap().len(), 1);
        for bad in ["javascript:alert(1)", "file:///C:/Windows", "udp://", "http://user:pw@example.org/", "http://exa mple.org/", "http://exa\u{202e}mple.org/", "ftp://example.org/", "http://.example.org/", "http://example.org:0/", "http://example.org:99999/"] {
            assert!(addresses(bad, false).is_err(), "{bad}");
        }
        assert!(addresses("udp://example.org:6969", true).is_err());
        assert!(addresses("udp://[2001:db8::1]:6969/announce", false).is_ok());
        assert!(addresses("udp://[evil.org]:6969/", false).is_err());
        assert!(addresses("https://mirror.example.org/files/", true).is_ok());
        let many: String = (0..31).map(|i| format!("https://t{i}.example.org/\n")).collect();
        assert!(addresses(&many, false).is_err());
    }

    #[test]
    fn what_is_shared_is_counted_and_stays_inside() {
        let dir = std::env::temp_dir().join(format!("honryuu-making-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("show/sub")).unwrap();
        fs::write(dir.join("show/a.txt"), b"hello").unwrap();
        fs::write(dir.join("show/sub/b.txt"), b"world!").unwrap();
        fs::write(dir.join("empty.txt"), b"").unwrap();
        assert_eq!(look(&dir.join("show")), Ok(Size { files: 2, bytes: 11 }));
        assert!(look(&dir.join("empty.txt")).is_err());
        assert!(within(&dir, &dir.join("show/sub")).is_some());
        assert!(within(&dir.join("show"), &dir.join("show/../empty.txt")).is_none());
        assert!(within(&dir, &dir).is_none());
        assert_eq!(file_name(&dir.join("show")), "show.torrent");
        let _ = fs::remove_dir_all(&dir);
    }
}
