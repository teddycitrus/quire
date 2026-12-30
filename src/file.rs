//! Random access to book files without memory mapping, so a book can still be renamed or
//! deleted while it is open and a pulled USB stick is an error instead of a crash.

use std::fs::File;
use std::io;
use std::os::windows::fs::FileExt;
use std::path::Path;

pub enum Source {
    File(File, u64),
    Mem(Vec<u8>),
}

impl Source {
    pub fn open(p: &Path) -> io::Result<Source> {
        let f = File::open(p)?;
        let n = f.metadata()?.len();
        Ok(Source::File(f, n))
    }
    pub fn len(&self) -> u64 {
        match self {
            Source::File(_, n) => *n,
            Source::Mem(v) => v.len() as u64,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Reads up to `n` bytes at `at`. Short only at the end of the file.
    pub fn read(&self, at: u64, n: usize) -> io::Result<Vec<u8>> {
        let n = n.min(self.len().saturating_sub(at) as usize);
        match self {
            Source::Mem(v) => Ok(v[at.min(v.len() as u64) as usize..][..n].to_vec()),
            Source::File(f, _) => {
                let mut v = vec![0; n];
                let mut done = 0;
                while done < n {
                    match f.seek_read(&mut v[done..], at + done as u64)? {
                        0 => break,
                        k => done += k,
                    }
                }
                v.truncate(done);
                Ok(v)
            }
        }
    }
    pub fn all(&self) -> io::Result<Vec<u8>> {
        self.read(0, self.len() as usize)
    }
}

pub fn u16le(b: &[u8], i: usize) -> usize {
    b.get(i..i + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as usize)
}
pub fn u32le(b: &[u8], i: usize) -> usize {
    b.get(i..i + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
}
pub fn u16be(b: &[u8], i: usize) -> usize {
    b.get(i..i + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize)
}
pub fn u32be(b: &[u8], i: usize) -> usize {
    b.get(i..i + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}
