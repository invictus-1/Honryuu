//! Block lists from a file: addresses nobody in a torrent may come from or be reached at.
//!
//! The file is read here, by the main part, strictly: plain text only (packed files are
//! refused), at most 50 MB and a million ranges, lines of the usual kinds, and never a list
//! that would block half the internet. What's read is kept in Honryuu's own folder as plain
//! ranges (`encode`), so the file itself may go. The boxed part gets only these ranges and
//! adds them to the addresses it refuses anyway (home networks and the like, wall.cpp).
//!
//! Lines it understands, `#`, `;` and `//` start a comment:
//! - one address, a range `a - b`, or `a/bits`, IPv4 or IPv6;
//! - P2P lists: `description:1.2.3.0-1.2.3.255`;
//! - eMule's ipfilter.dat: `001.002.003.000 - 001.002.003.255 , 000 , description`
//!   (a level of 128 or more means allowed: that line blocks nothing).

use std::net::Ipv6Addr;
use std::path::Path;

pub const MOST_BYTES: u64 = 50 << 20;
pub const MOST_RANGES: usize = 1_000_000;
const MOST_LINE: usize = 1000;
/// Honryuu's own copy, in its folder.
pub const FILE: &str = "block list";
const MAGIC: &[u8] = b"HRBL1\n";

#[derive(Debug, Default, PartialEq)]
pub struct List {
    pub v4: Vec<(u32, u32)>,
    pub v6: Vec<(u128, u128)>,
    /// Lines that couldn't be read and were left out.
    pub skipped: usize,
}

impl List {
    pub fn ranges(&self) -> usize {
        self.v4.len() + self.v6.len()
    }
}

/// "001.2.3.40": four numbers up to 255, leading zeros allowed (eMule writes them).
fn v4(s: &str) -> Option<u32> {
    let mut n: u32 = 0;
    let mut parts = 0;
    for p in s.split('.') {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let v: u32 = p.parse().ok()?;
        if v > 255 {
            return None;
        }
        n = n << 8 | v;
        parts += 1;
    }
    (parts == 4).then_some(n)
}

enum Ip {
    V4(u32),
    V6(u128),
}

fn ip(s: &str) -> Option<Ip> {
    let s = s.trim();
    if let Some(a) = v4(s) {
        return Some(Ip::V4(a));
    }
    // Only plain addresses: no zone ("%eth0"), no brackets.
    s.parse::<Ipv6Addr>().ok().map(|a| Ip::V6(u128::from(a)))
}

enum Range {
    V4(u32, u32),
    V6(u128, u128),
}

/// One address, `a - b`, or `a/bits`.
fn range(s: &str) -> Option<Range> {
    let s = s.trim();
    if let Some((a, bits)) = s.split_once('/') {
        let bits: u32 = bits.trim().parse().ok()?;
        return match ip(a)? {
            Ip::V4(a) if bits <= 32 => {
                let host = if bits == 0 { u32::MAX } else { (1u32 << (32 - bits)) - 1 };
                Some(Range::V4(a & !host, a | host))
            }
            Ip::V6(a) if bits <= 128 => {
                let host = if bits == 0 { u128::MAX } else { (1u128 << (128 - bits)) - 1 };
                Some(Range::V6(a & !host, a | host))
            }
            _ => None,
        };
    }
    // IPv6 has no '-', so the first one splits.
    if let Some((a, b)) = s.split_once('-') {
        return match (ip(a)?, ip(b)?) {
            (Ip::V4(a), Ip::V4(b)) if a <= b => Some(Range::V4(a, b)),
            (Ip::V6(a), Ip::V6(b)) if a <= b => Some(Range::V6(a, b)),
            _ => None,
        };
    }
    match ip(s)? {
        Ip::V4(a) => Some(Range::V4(a, a)),
        Ip::V6(a) => Some(Range::V6(a, a)),
    }
}

/// None: the line can't be read. Some(None): it blocks nothing (an eMule "allowed" line).
fn line(l: &str) -> Option<Option<Range>> {
    // eMule: range, level, description.
    // A P2P line whose description has a comma ("Foo, Inc:1.2.3.0-1.2.3.255") isn't one.
    if let Some((r, rest)) = l.split_once(',') {
        if let (Some(level), Some(r)) = (rest.split(',').next().and_then(|v| v.trim().parse::<u32>().ok()), range(r)) {
            return Some((level < 128).then_some(r));
        }
    }
    if let Some(r) = range(l) {
        return Some(Some(r));
    }
    // P2P: a description, then the IPv4 range after the last ':'.
    let (_, r) = l.rsplit_once(':')?;
    match range(r)? {
        Range::V4(a, b) => Some(Some(Range::V4(a, b))),
        Range::V6(..) => None,
    }
}

fn merge<T: Ord + Copy>(mut v: Vec<(T, T)>, next: impl Fn(T) -> Option<T>) -> Vec<(T, T)> {
    v.sort_unstable();
    let mut out: Vec<(T, T)> = Vec::with_capacity(v.len());
    for (a, b) in v {
        match out.last_mut() {
            Some(last) if next(last.1).is_none_or(|n| a <= n) => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// Reads a block list. The error says in plain words why it isn't taken.
pub fn read(bytes: &[u8]) -> Result<List, String> {
    if bytes.len() as u64 > MOST_BYTES {
        return Err("It's over 50 MB. Block lists are smaller: is it the right file?".into());
    }
    for packed in [&b"PK\x03\x04"[..], b"\x1f\x8b", b"7z\xbc\xaf", b"Rar!", b"BZh", b"\xfd7zXZ"] {
        if bytes.starts_with(packed) {
            return Err("It's packed. Unpack it first, then choose the text file inside.".into());
        }
    }
    if bytes.contains(&0) {
        return Err("It isn't a text file.".into());
    }
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
    let (mut v4s, mut v6s, mut skipped, mut read_ok) = (Vec::new(), Vec::new(), 0usize, 0usize);
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') || l.starts_with("//") {
            continue;
        }
        match (l.len() <= MOST_LINE).then(|| line(l)).flatten() {
            Some(r) => {
                read_ok += 1;
                match r {
                    Some(Range::V4(a, b)) => v4s.push((a, b)),
                    Some(Range::V6(a, b)) => v6s.push((a, b)),
                    None => {}
                }
            }
            None => skipped += 1,
        }
        if v4s.len() + v6s.len() > 4 * MOST_RANGES {
            return Err("It has more than a million ranges. Honryuu takes lists up to that size.".to_string());
        }
    }
    if read_ok == 0 {
        return Err("No addresses could be read in it. Is it a block list?".into());
    }
    if skipped > read_ok / 10 + 10 {
        return Err(format!("{skipped} of its lines couldn't be read, so it was left as it is. Is it a block list?"));
    }
    let list = List { v4: merge(v4s, |x: u32| x.checked_add(1)), v6: merge(v6s, |x: u128| x.checked_add(1)), skipped };
    if list.ranges() > MOST_RANGES {
        return Err("It has more than a million ranges. Honryuu takes lists up to that size.".to_string());
    }
    let v4_count: u64 = list.v4.iter().map(|(a, b)| (b - a) as u64 + 1).sum();
    let v6_count = list.v6.iter().fold(0u128, |n, (a, b)| n.saturating_add(b - a).saturating_add(1));
    if v4_count >= 1 << 31 || v6_count >= 1 << 127 {
        return Err("It would block half of all addresses or more, and with that nearly every torrent.".into());
    }
    if list.ranges() == 0 {
        return Err("Every line in it allows, none blocks.".into());
    }
    Ok(list)
}

/// Honryuu's own copy, and what goes to the box: "HRBL1", the two counts, then the ranges,
/// each as first and last address, big-endian.
pub fn encode(l: &List) -> Vec<u8> {
    let mut out = Vec::with_capacity(MAGIC.len() + 8 + l.v4.len() * 8 + l.v6.len() * 32);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(l.v4.len() as u32).to_be_bytes());
    out.extend_from_slice(&(l.v6.len() as u32).to_be_bytes());
    for (a, b) in &l.v4 {
        out.extend_from_slice(&a.to_be_bytes());
        out.extend_from_slice(&b.to_be_bytes());
    }
    for (a, b) in &l.v6 {
        out.extend_from_slice(&a.to_be_bytes());
        out.extend_from_slice(&b.to_be_bytes());
    }
    out
}

pub fn decode(b: &[u8]) -> Option<List> {
    let b = b.strip_prefix(MAGIC)?;
    let n4 = u32::from_be_bytes(b.get(0..4)?.try_into().ok()?) as usize;
    let n6 = u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    if n4 + n6 > MOST_RANGES || b.len() != 8 + n4 * 8 + n6 * 32 {
        return None;
    }
    let mut l = List::default();
    let mut at = 8;
    for _ in 0..n4 {
        let a = u32::from_be_bytes(b[at..at + 4].try_into().ok()?);
        let z = u32::from_be_bytes(b[at + 4..at + 8].try_into().ok()?);
        if a > z {
            return None;
        }
        l.v4.push((a, z));
        at += 8;
    }
    for _ in 0..n6 {
        let a = u128::from_be_bytes(b[at..at + 16].try_into().ok()?);
        let z = u128::from_be_bytes(b[at + 16..at + 32].try_into().ok()?);
        if a > z {
            return None;
        }
        l.v6.push((a, z));
        at += 32;
    }
    Some(l)
}

const NOTE: &str = "block list.txt";

/// Keeps Honryuu's own copy, and a note of where it came from for the window.
pub fn keep(home: &Path, l: &List, name: &str) -> Result<(), String> {
    let name: String = name.chars().filter(|c| !crate::proto::is_hidden(*c)).take(200).collect();
    if !crate::store::write_whole(&home.join(FILE), &encode(l)) || !crate::store::write_whole(&home.join(NOTE), format!("{name}\n{}\n", l.ranges()).as_bytes()) {
        let _ = forget(home);
        return Err("It couldn't be kept in Honryuu's folder. Is the drive full?".into());
    }
    Ok(())
}

/// No block list any more.
pub fn forget(home: &Path) -> Result<(), String> {
    for f in [FILE, NOTE] {
        match std::fs::remove_file(home.join(f)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err("It couldn't be taken away. Try again.".into()),
            _ => {}
        }
    }
    Ok(())
}

/// The file's name and how many ranges, as noted when it was taken.
pub fn load_note(home: &Path) -> Option<(String, usize)> {
    if !home.join(FILE).exists() {
        return None;
    }
    let text = std::fs::read_to_string(home.join(NOTE)).ok().filter(|t| t.len() < 2000)?;
    let mut l = text.lines();
    Some((l.next()?.to_string(), l.next()?.parse().ok()?))
}

/// Honryuu's own copy in its folder, if there is one and it's sound.
pub fn load(home: &Path) -> Option<List> {
    let path = home.join(FILE);
    if std::fs::metadata(&path).ok()?.len() > 8 + MOST_RANGES as u64 * 32 + 16 {
        return None;
    }
    decode(&std::fs::read(path).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_kinds_are_read() {
        let text = "# comment\n\
            ; another\n\
            Some company:1.2.3.0-1.2.3.255\n\
            Foo, Inc:1.2.5.0-1.2.5.255\n\
            001.002.004.000 - 001.002.004.255 , 000 , eMule line\n\
            009.009.009.000 - 009.009.009.255 , 200 , allowed, blocks nothing\n\
            5.6.7.8\n\
            10.0.0.0/8\n\
            2001:db8::/32\n\
            2001:db9::1 - 2001:db9::ff\n\r\n";
        let l = read(text.as_bytes()).unwrap();
        // 1.2.3.0-255, 1.2.4.0-255 and 1.2.5.0-255 lie side by side: one range.
        assert_eq!(l.v4, vec![(0x01020300, 0x010205ff), (0x05060708, 0x05060708), (0x0a000000, 0x0affffff)]);
        assert_eq!(l.v6.len(), 2);
        assert_eq!(l.skipped, 0);
        assert_eq!(decode(&encode(&l)), Some(l));
    }

    #[test]
    fn odd_files_are_refused() {
        assert!(read(b"PK\x03\x04rest").unwrap_err().contains("packed"));
        assert!(read(b"\x1f\x8b\x08").unwrap_err().contains("packed"));
        assert!(read(b"1.2.3.4\n\0\n").is_err());
        assert!(read(b"<html>not a list</html>").is_err());
        assert!(read(b"").is_err());
        // Half the internet.
        assert!(read(b"0.0.0.0-255.255.255.255\n").is_err());
        assert!(read(b"0.0.0.0/1\n").is_err());
        assert!(read(b"0.0.0.0/2\n").is_ok());
        // Backwards, out of range, too many parts.
        let mut bad = String::new();
        for l in ["1.2.3.9-1.2.3.1", "256.1.1.1", "1.2.3.4.5", "1.2.3.0/33", "fe80::1%eth0", "1.2.3.4 - ::1"] {
            bad.push_str(l);
            bad.push('\n');
        }
        bad.push_str("8.8.8.8\n");
        assert!(read(bad.as_bytes()).is_ok_and(|l| l.skipped == 6 && l.v4.len() == 1));
        // Mostly unreadable: refused as a whole.
        let mostly: String = (0..50).map(|_| "nonsense\n").collect::<String>() + "1.2.3.4\n";
        assert!(read(mostly.as_bytes()).is_err());
        // A copy that was changed isn't trusted.
        let mut e = encode(&read(b"1.2.3.4\n").unwrap());
        e.push(0);
        assert!(decode(&e).is_none());
        let mut e = encode(&List { v4: vec![(5, 1)], ..List::default() });
        assert!(decode(&e).is_none());
        e.truncate(3);
        assert!(decode(&e).is_none());
    }

    #[test]
    fn the_own_copy_is_kept_and_forgotten() {
        let home = std::env::temp_dir().join(format!("honryuu-blocks-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let l = read(b"1.2.3.4\n2001:db8::/32\n").unwrap();
        keep(&home, &l, "level1\u{202e}.p2p").unwrap();
        assert_eq!(load(&home), Some(l));
        assert_eq!(load_note(&home), Some(("level1.p2p".into(), 2)));
        forget(&home).unwrap();
        assert_eq!((load(&home), load_note(&home)), (None, None));
        forget(&home).unwrap();
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The attack test from the plan: huge, broken, overlapping and endless.
    #[test]
    fn huge_broken_overlapping_and_endless_lists_do_no_harm() {
        let t = std::time::Instant::now();
        // Endless: one line of 40 MB, nothing else.
        assert!(read(&vec![b'1'; 40 << 20]).is_err());
        // Over 50 MB.
        assert!(read(&vec![b'\n'; (50 << 20) + 1]).unwrap_err().contains("50 MB"));
        // Over a million ranges that don't touch, and exactly a million.
        let ranges = |n: u32| (0..n).map(|i| format!("{}\n", std::net::Ipv4Addr::from(0x0100_0000 + i * 2))).collect::<String>();
        assert!(read(ranges(MOST_RANGES as u32 + 1).as_bytes()).unwrap_err().contains("million"));
        let l = read(ranges(MOST_RANGES as u32).as_bytes()).unwrap();
        assert_eq!(l.ranges(), MOST_RANGES);
        assert!(encode(&l).len() * 2 < crate::proto::MAX_LINE);
        // A million overlapping ones become one.
        let nested: String = (0..1_000_000u32).map(|i| format!("1.{}.0.0-1.{}.255.255\n", i % 100, 199 - i % 100)).collect();
        assert_eq!(read(nested.as_bytes()).unwrap().v4.len(), 1);
        // IPv6: half of it, or all of it.
        assert!(read(b"::/1\n").is_err() && read(b"::-ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff\n").is_err());
        // Broken: odd bytes of every kind, never a panic.
        let mut x: u64 = 0x2545_f491_4f6c_dd1d;
        let signs = b"0123456789abcdef.:-/, #;\t\r\n%[]\xff\xc3";
        for _ in 0..200 {
            let junk: Vec<u8> = (0..5000)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    signs[(x % signs.len() as u64) as usize]
                })
                .collect();
            let _ = read(&junk);
            let _ = decode(&junk);
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(60), "{:?}", t.elapsed());
    }

    #[test]
    fn ranges_are_merged_and_counted() {
        let l = read(b"1.0.0.0-1.0.0.10\n1.0.0.5-1.0.0.20\n1.0.0.21\n255.255.255.255\n255.255.255.254\n").unwrap();
        assert_eq!(l.v4, vec![(0x01000000, 0x01000015), (0xfffffffe, 0xffffffff)]);
        assert_eq!(l.ranges(), 2);
    }
}
