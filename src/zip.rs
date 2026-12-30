//! Minimal zip reader. Entries are inflated one at a time, from any thread.

use crate::file::{Source, u16le, u32le};
use crate::hash::Map;

const MAX_ENTRY: u64 = 1 << 30;

pub struct Entry {
    pub name: String,
    off: u64,
    packed: u64,
    pub size: u64,
    method: u16,
    pub encrypted: bool,
}

pub struct Zip {
    src: Source,
    pub entries: Vec<Entry>,
    index: Map<String, u32>,
}

impl Zip {
    pub fn open(src: Source) -> Option<Zip> {
        let entries = central(&src).filter(|e| !e.is_empty()).or_else(|| scan(&src))?;
        let mut index = Map::with_capacity_and_hasher(entries.len(), Default::default());
        for (i, e) in entries.iter().enumerate() {
            index.insert(e.name.to_ascii_lowercase(), i as u32);
        }
        Some(Zip { src, entries, index })
    }

    /// Case-insensitive, because many books are packed on case-insensitive systems.
    pub fn find(&self, name: &str) -> Option<u32> {
        self.index.get(&name.to_ascii_lowercase()).copied()
    }

    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        self.get(self.find(name)?)
    }

    pub fn get(&self, i: u32) -> Option<Vec<u8>> {
        let e = self.entries.get(i as usize)?;
        if e.size > MAX_ENTRY || e.packed > MAX_ENTRY || e.encrypted {
            return None;
        }
        let head = self.src.read(e.off, 30).ok()?;
        if u32le(&head, 0) != 0x0403_4b50 {
            return None;
        }
        let data = e.off + 30 + u16le(&head, 26) as u64 + u16le(&head, 28) as u64;
        let raw = self.src.read(data, e.packed as usize).ok()?;
        match e.method {
            0 => Some(raw),
            8 => inflate(&raw, e.size as usize),
            _ => None,
        }
    }
}

/// Raw deflate. `hint` is the expected size; a wrong hint only costs a retry.
pub fn inflate(raw: &[u8], hint: usize) -> Option<Vec<u8>> {
    let mut d = libdeflater::Decompressor::new();
    let mut cap = hint.max(64);
    loop {
        let mut out = vec![0; cap];
        match d.deflate_decompress(raw, &mut out) {
            Ok(n) => {
                out.truncate(n);
                return Some(out);
            }
            Err(libdeflater::DecompressionError::InsufficientSpace) if (cap as u64) < MAX_ENTRY => cap = cap * 4 + 4096,
            Err(_) => return None,
        }
    }
}

fn u64le(b: &[u8], i: usize) -> u64 {
    b.get(i..i + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap()))
}

fn name(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b).into_owned();
    if s.contains('\\') { s.replace('\\', "/") } else { s }
}

fn central(src: &Source) -> Option<Vec<Entry>> {
    let len = src.len();
    let tail_at = len.saturating_sub(65_557);
    let tail = src.read(tail_at, 65_557).ok()?;
    let e = (0..tail.len().saturating_sub(21)).rev().find(|&i| tail[i..].starts_with(b"PK\x05\x06"))?;
    let mut size = u32le(&tail, e + 12) as u64;
    let mut off = u32le(&tail, e + 16) as u64;
    if off == 0xFFFF_FFFF && e >= 20 && tail[e - 20..].starts_with(b"PK\x06\x07") {
        let z = src.read(u64le(&tail, e - 20 + 8), 56).ok()?;
        if z.starts_with(b"PK\x06\x06") {
            size = u64le(&z, 40);
            off = u64le(&z, 48);
        }
    }
    // Some files have junk prepended, which shifts every stored offset.
    let end = tail_at + e as u64;
    let shift = if off + size <= end && src.read(off, 4).ok()?.starts_with(b"PK\x01\x02") { 0 } else { end.checked_sub(size)?.checked_sub(off)? };
    let dir = src.read(off + shift, size.min(MAX_ENTRY) as usize).ok()?;
    let mut out = Vec::new();
    let mut i = 0;
    while dir.len() >= i + 46 && dir[i..].starts_with(b"PK\x01\x02") {
        let (n, x, c) = (u16le(&dir, i + 28), u16le(&dir, i + 30), u16le(&dir, i + 32));
        let nm = dir.get(i + 46..i + 46 + n)?;
        let mut en = Entry {
            name: name(nm),
            off: u32le(&dir, i + 42) as u64,
            packed: u32le(&dir, i + 20) as u64,
            size: u32le(&dir, i + 24) as u64,
            method: u16le(&dir, i + 10) as u16,
            encrypted: u16le(&dir, i + 8) & 1 != 0,
        };
        // Zip64 extra field: only the saturated values are present, in this order.
        let extra = dir.get(i + 46 + n..i + 46 + n + x).unwrap_or(&[]);
        let mut j = 0;
        while j + 4 <= extra.len() {
            let sz = u16le(extra, j + 2);
            if u16le(extra, j) == 1 {
                let mut k = j + 4;
                for v in [&mut en.size, &mut en.packed, &mut en.off] {
                    if *v == 0xFFFF_FFFF {
                        *v = u64le(extra, k);
                        k += 8;
                    }
                }
            }
            j += 4 + sz;
        }
        en.off += shift;
        if !en.name.ends_with('/') {
            out.push(en);
        }
        i += 46 + n + x + c;
    }
    Some(out)
}

/// Rebuild the listing of a truncated archive from its local headers.
fn scan(src: &Source) -> Option<Vec<Entry>> {
    if src.len() > 512 << 20 {
        return None;
    }
    let b = src.all().ok()?;
    let sig = memchr::memmem::Finder::new(b"PK\x03\x04");
    let mut out: Vec<Entry> = Vec::new();
    let mut at = sig.find(&b)?;
    loop {
        let data = at + 30 + u16le(&b, at + 26) + u16le(&b, at + 28);
        if data > b.len() {
            break;
        }
        let mut packed = u32le(&b, at + 18);
        let next = |from: usize| b.get(from..).and_then(|t| sig.find(t)).map(|n| n + from);
        if packed == 0 || data + packed > b.len() {
            packed = next(data).unwrap_or(b.len()) - data;
        }
        let nm = name(&b[at + 30..at + 30 + u16le(&b, at + 26)]);
        if !nm.ends_with('/') {
            out.push(Entry { name: nm, off: at as u64, packed: packed as u64, size: u32le(&b, at + 22) as u64, method: u16le(&b, at + 8) as u16, encrypted: u16le(&b, at + 6) & 1 != 0 });
        }
        match next(data + packed) {
            Some(n) => at = n,
            None => break,
        }
    }
    (!out.is_empty()).then_some(out)
}
