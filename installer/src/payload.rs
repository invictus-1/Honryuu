//! Honryuu's files, packed onto the end of the setup by `pack.mjs`:
//!   [this program][zstd of all files, one after another][list, JSON][length of the program, 8 bytes][length of the list, 4 bytes][HONRYUP1]
//! A Windows code signature (Authenticode) goes after all that, with up to 7 zero bytes before it, and
//! covers everything before it: the files are signed too.

use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"HONRYUP1";
/// Far more than Honryuu needs. What says it needs more is broken.
const MOST: u64 = 400 << 20;

#[derive(Deserialize)]
pub struct Packed {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

pub struct Payload {
    file: File,
    /// Where the program ends and its files begin.
    pub start: u64,
    len: u64,
    /// Where a Windows code signature ends, so the whole file: None if it has none.
    pub signed: Option<u64>,
    pub files: Vec<Packed>,
}

fn bad(why: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, format!("This setup file is damaged ({why}). Download it again."))
}

/// Inside the program's folder, and nowhere else.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.contains([':', '\\']) && Path::new(name).components().all(|c| matches!(c, Component::Normal(_)))
}

/// Where a Windows program's code signature starts and how long it is, if it has one at its very end.
/// Anything that isn't such a program has none.
fn signature(file: &mut File, size: u64) -> io::Result<Option<(u64, u64)>> {
    let mut head = vec![0u8; size.min(4096) as usize];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut head)?;
    let u16_at = |i: usize| head.get(i..i + 2).map(|b| u16::from_le_bytes(b.try_into().unwrap()));
    let u32_at = |i: usize| head.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if head.get(..2) != Some(b"MZ") {
        return Ok(None);
    }
    let Some(pe) = u32_at(0x3c).map(|p| p as usize) else { return Ok(None) };
    if head.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Ok(None);
    }
    // The table of directories: the fifth one is the signature's, as a place in the file.
    let dirs = match u16_at(pe + 24) {
        Some(0x10b) => pe + 24 + 96,
        Some(0x20b) => pe + 24 + 112,
        _ => return Ok(None),
    };
    let (Some(count), Some(at), Some(len)) = (u32_at(dirs - 4), u32_at(dirs + 32), u32_at(dirs + 36)) else { return Ok(None) };
    let (at, len) = (at as u64, len as u64);
    if count < 5 || len == 0 {
        return Ok(None);
    }
    // Signing tools put it at the very end. Anywhere else, this file isn't what it claims.
    if at + len != size || at < 20 {
        return Err(bad("signature"));
    }
    Ok(Some((at, len)))
}

impl Payload {
    pub fn open(file: &Path) -> io::Result<Payload> {
        let mut file = File::open(file)?;
        let size = file.seek(SeekFrom::End(0))?;
        let signature = signature(&mut file, size)?;
        let mut last = signature.map_or(size, |(at, _)| at);
        // The padding before a signature
        if signature.is_some() {
            let back = last.min(7);
            let mut pad = vec![0u8; back as usize];
            file.seek(SeekFrom::Start(last - back))?;
            file.read_exact(&mut pad)?;
            last -= pad.iter().rev().take_while(|&&b| b == 0).count() as u64;
        }
        let end = last.checked_sub(20).ok_or_else(|| bad("too short"))?;
        let mut tail = [0u8; 20];
        file.seek(SeekFrom::Start(end))?;
        file.read_exact(&mut tail)?;
        let start = u64::from_le_bytes(tail[..8].try_into().unwrap());
        let list = u32::from_le_bytes(tail[8..12].try_into().unwrap()) as u64;
        if &tail[12..] != MAGIC || list > 1 << 20 || start.checked_add(list).is_none_or(|n| n > end) {
            return Err(bad("incomplete"));
        }
        file.seek(SeekFrom::Start(end - list))?;
        let mut json = vec![0; list as usize];
        file.read_exact(&mut json)?;
        let files: Vec<Packed> = serde_json::from_slice(&json).map_err(|_| bad("list"))?;
        if files.iter().any(|f| !plain(&f.name)) || files.iter().try_fold(0u64, |a, f| a.checked_add(f.size)).is_none_or(|n| n > MOST) {
            return Err(bad("names"));
        }
        Ok(Payload { file, start, len: end - list - start, files, signed: signature.map(|_| size) })
    }

    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Everything goes beside the old files first and is checked. Only `swap` lets it take their place,
    /// so a damaged download or a full disk never costs a working Honryuu.
    pub fn beside(mut self, dir: &Path, progress: &dyn Fn(f32)) -> io::Result<Ready> {
        let mut ready = Ready::default();
        self.file.seek(SeekFrom::Start(self.start))?;
        let total = self.total().max(1) as f32;
        let source = io::BufReader::with_capacity(1 << 20, (&mut self.file).take(self.len));
        let mut stream = ruzstd::decoding::StreamingDecoder::new(source).map_err(|_| bad("start"))?;
        let mut buf = vec![0u8; 1 << 18];
        let mut done = 0u64;
        for f in &self.files {
            let to = dir.join(&f.name);
            fs::create_dir_all(to.parent().unwrap_or(dir))?;
            let new = PathBuf::from(format!("{}.new", to.display()));
            let mut out = File::create(&new)?;
            ready.0.push((new, to));
            let mut hash = Sha256::new();
            let mut left = f.size;
            while left > 0 {
                let want = buf.len().min(left as usize);
                let n = stream.read(&mut buf[..want]).map_err(|_| bad("contents"))?;
                if n == 0 {
                    return Err(bad("ends early"));
                }
                hash.update(&buf[..n]);
                out.write_all(&buf[..n])?;
                left -= n as u64;
                done += n as u64;
                progress(done as f32 / total);
            }
            out.sync_all()?;
            if hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != f.sha256 {
                return Err(bad("checksum"));
            }
        }
        Ok(ready)
    }
}

/// New files that wait beside the ones they replace. Whatever wasn't used is gone afterwards.
#[derive(Default)]
pub struct Ready(Vec<(PathBuf, PathBuf)>);

impl Ready {
    /// The first `len` bytes of a file too.
    pub fn add(&mut self, from: &Path, len: u64, to: PathBuf) -> io::Result<()> {
        let new = PathBuf::from(format!("{}.new", to.display()));
        let mut out = File::create(&new)?;
        self.0.push((new, to));
        io::copy(&mut File::open(from)?.take(len), &mut out)?;
        out.sync_all()
    }

    /// All of them or none: if one can't be replaced, the others come back.
    pub fn swap(self) -> io::Result<()> {
        let old = |to: &Path| PathBuf::from(format!("{}.old", to.display()));
        let mut done: Vec<&Path> = Vec::new();
        for (new, to) in &self.0 {
            let had = to.exists();
            let r = if had { patient(|| fs::rename(to, old(to))) } else { Ok(()) }.and_then(|_| {
                patient(|| fs::rename(new, to)).inspect_err(|_| if had { let _ = patient(|| fs::rename(old(to), to)); })
            });
            if let Err(e) = r {
                for to in done {
                    let _ = fs::remove_file(to);
                    let _ = patient(|| if old(to).exists() { fs::rename(old(to), to) } else { Ok(()) });
                }
                return Err(e);
            }
            done.push(to);
        }
        done.iter().for_each(|to| drop(fs::remove_file(old(to))));
        Ok(())
    }
}

impl Drop for Ready {
    fn drop(&mut self) {
        self.0.iter().for_each(|(new, _)| drop(fs::remove_file(new)));
    }
}

/// An antivirus or the Explorer may hold a file for a moment.
pub fn patient<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for wait in [100, 250, 500, 1000, 2000] {
        match f() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33 | 145)) => std::thread::sleep(std::time::Duration::from_millis(wait)),
            r => return r,
        }
    }
    f()
}
