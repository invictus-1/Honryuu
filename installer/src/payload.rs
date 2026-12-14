//! Honryuu's files, packed onto the end of the setup by `pack.mjs`:
//!   [this program][zstd of all files, one after another][list, JSON][length of the program, 8 bytes][length of the list, 4 bytes][HONRYUP1]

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
    pub files: Vec<Packed>,
}

fn bad(why: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, format!("This setup file is damaged ({why}). Download it again."))
}

/// Inside the program's folder, and nowhere else.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.contains([':', '\\']) && Path::new(name).components().all(|c| matches!(c, Component::Normal(_)))
}

impl Payload {
    pub fn open(file: &Path) -> io::Result<Payload> {
        let mut file = File::open(file)?;
        let end = file.seek(SeekFrom::End(-20)).map_err(|_| bad("too short"))?;
        let mut tail = [0u8; 20];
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
        Ok(Payload { file, start, len: end - list - start, files })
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
