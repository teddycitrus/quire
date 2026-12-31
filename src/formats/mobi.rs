//! MOBI, PRC, AZW and AZW3 (KF8), plus the simpler PalmDoc databases.

use super::{Error, Result};
use crate::css::Sheet;
use crate::doc::*;
use crate::file::{Source, u16be, u32be};
use crate::html::{self, Context};
use crate::xml::{Lexer, Tok, attr};
use crate::{enc, zip};
use std::sync::Arc;

pub struct Pdb {
    src: Source,
    offs: Vec<u32>,
    pub name: String,
    pub kind: [u8; 8],
}

impl Pdb {
    pub fn open(src: Source) -> Option<Pdb> {
        let head = src.read(0, 78).ok()?;
        let n = u16be(&head, 76);
        let list = src.read(78, n * 8).ok()?;
        let end = src.len() as u32;
        let mut offs: Vec<u32> = (0..n).map(|i| (u32be(&list, i * 8) as u32).min(end)).collect();
        offs.push(end);
        let name = head.get(..32)?.iter().take_while(|c| **c != 0).map(|c| enc::cp1252(*c)).collect::<String>().replace('_', " ");
        (n > 0 && offs.is_sorted()).then_some(Pdb { src, offs, name, kind: head.get(60..68)?.try_into().ok()? })
    }
    pub fn len(&self) -> usize {
        self.offs.len() - 1
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn rec(&self, i: usize) -> Option<Vec<u8>> {
        let (a, b) = (*self.offs.get(i)?, *self.offs.get(i + 1)?);
        self.src.read(a as u64, (b - a) as usize).ok()
    }
}

/// PalmDoc LZ77.
pub fn palmdoc(b: &[u8], out: &mut Vec<u8>) {
    let base = out.len();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        i += 1;
        match c {
            1..=8 => {
                let n = (i + c as usize).min(b.len());
                out.extend_from_slice(&b[i..n]);
                i = n;
            }
            0 | 9..=0x7F => out.push(c),
            0xC0.. => out.extend_from_slice(&[b' ', c ^ 0x80]),
            _ => {
                let Some(&d) = b.get(i) else { break };
                i += 1;
                let v = (c as usize) << 8 | d as usize;
                let (dist, len) = ((v >> 3) & 0x7FF, (v & 7) + 3);
                if dist == 0 || dist > out.len() - base {
                    break;
                }
                for _ in 0..len {
                    out.push(out[out.len() - dist]);
                }
            }
        }
    }
}

/// Huffman coding with a shared phrase dictionary, used by larger store books.
struct Huff {
    dict1: Vec<(u8, bool, u32)>,
    min: [u64; 33],
    max: [u64; 33],
    /// Phrase and whether it is already fully expanded.
    phrases: Vec<(Vec<u8>, bool)>,
}

impl Huff {
    fn new(p: &Pdb, first: usize, count: usize) -> Option<Huff> {
        let h = p.rec(first)?;
        if !h.starts_with(b"HUFF\0\0\0\x18") {
            return None;
        }
        let (o1, o2) = (u32be(&h, 8), u32be(&h, 12));
        let mut dict1 = Vec::with_capacity(256);
        for i in 0..256 {
            let v = u32be(&h, o1 + i * 4) as u32;
            let len = (v & 0x1F) as u8;
            if len == 0 {
                return None;
            }
            // Widened so that the comparison below is always on 32 bits.
            dict1.push((len, v & 0x80 != 0, ((((v >> 8) as u64 + 1) << (32 - len as u32)) - 1) as u32));
        }
        let (mut min, mut max) = ([0u64; 33], [0u64; 33]);
        for l in 1..=32 {
            min[l] = (u32be(&h, o2 + (l - 1) * 8) as u64) << (32 - l);
            max[l] = ((u32be(&h, o2 + (l - 1) * 8 + 4) as u64 + 1) << (32 - l)) - 1;
        }
        let mut phrases = Vec::new();
        for r in first + 1..first + count {
            let c = p.rec(r)?;
            if !c.starts_with(b"CDIC\0\0\0\x10") {
                return None;
            }
            let (total, bits) = (u32be(&c, 8), u32be(&c, 12));
            let n = (1usize << bits.min(16)).min(total.saturating_sub(phrases.len()));
            for i in 0..n {
                let o = 16 + u16be(&c, 16 + i * 2);
                let v = u16be(&c, o);
                phrases.push((c.get(o + 2..o + 2 + (v & 0x7FFF)).unwrap_or(&[]).to_vec(), v & 0x8000 != 0));
            }
        }
        Some(Huff { dict1, min, max, phrases })
    }

    fn unpack(&mut self, b: &[u8], out: &mut Vec<u8>, depth: u32) {
        if depth > 32 {
            return;
        }
        let word = |i: usize| {
            let mut v = [0u8; 8];
            let t = b.get(i..).unwrap_or(&[]);
            let n = t.len().min(8);
            v[..n].copy_from_slice(&t[..n]);
            u64::from_be_bytes(v)
        };
        let mut left = b.len() as i64 * 8;
        let mut pos = 0usize;
        let mut x = word(0);
        let mut n = 32i32;
        loop {
            if n <= 0 {
                pos += 4;
                x = word(pos);
                n += 32;
            }
            let code = (x >> n) as u32;
            let (mut len, term, mut max) = self.dict1[(code >> 24) as usize];
            if !term {
                while len < 32 && (code as u64) < self.min[len as usize] {
                    len += 1;
                }
                max = self.max[len as usize] as u32;
            }
            n -= len as i32;
            left -= len as i64;
            if left < 0 {
                return;
            }
            let r = (max.wrapping_sub(code) >> (32 - len as u32)) as usize;
            let Some((s, done)) = self.phrases.get_mut(r) else { return };
            if !*done {
                // Phrases may themselves be compressed. Expand each only once.
                let raw = std::mem::take(s);
                let mut full = Vec::new();
                self.unpack(&raw, &mut full, depth + 1);
                self.phrases[r] = (full, true);
            }
            out.extend_from_slice(&self.phrases[r].0);
            if out.len() > 1 << 28 {
                return;
            }
        }
    }
}

/// Size of the bookkeeping bytes at the end of a text record.
fn trailing(b: &[u8], flags: usize) -> usize {
    let mut n = 0;
    for bit in 1..16 {
        if flags >> bit & 1 == 0 {
            continue;
        }
        // A backwards variable-length number that includes its own size.
        let (mut v, mut shift) = (0usize, 0);
        let mut i = b.len() - n;
        while i > 0 && shift < 28 {
            i -= 1;
            v |= (b[i] as usize & 0x7F) << shift;
            shift += 7;
            if b[i] & 0x80 != 0 {
                break;
            }
        }
        n = (n + v).min(b.len());
    }
    if flags & 1 != 0 && n < b.len() {
        n += (b[b.len() - n - 1] as usize & 3) + 1;
    }
    n.min(b.len())
}

struct Header {
    version: usize,
    codepage: u32,
    title: String,
    author: String,
    lang: String,
    cover: Option<usize>,
    first_image: usize,
    ncx: usize,
    fdst: usize,
    frag: usize,
    skel: usize,
    boundary: Option<usize>,
}

fn header(r: &[u8], p: &Pdb) -> Header {
    let len = u32be(r, 20);
    let version = u32be(r, 36);
    let codepage = u32be(r, 28) as u32;
    let text = |b: &[u8]| enc::codepage(b, codepage);
    let mut h = Header {
        version,
        codepage,
        title: r.get(u32be(r, 84)..u32be(r, 84) + u32be(r, 88)).map(text).unwrap_or_default(),
        author: String::new(),
        lang: String::new(),
        cover: None,
        first_image: u32be(r, 108),
        ncx: if len >= 0xE4 { u32be(r, 244) } else { NONE as usize },
        fdst: if len >= 0xB4 { u32be(r, 192) } else { NONE as usize },
        frag: if len >= 0xF8 { u32be(r, 248) } else { NONE as usize },
        skel: if len >= 0xFC { u32be(r, 252) } else { NONE as usize },
        boundary: None,
    };
    if h.title.is_empty() {
        h.title = p.name.clone();
    }
    let x = 16 + len;
    if u32be(r, 128) & 0x40 != 0 && r.get(x..x + 4) == Some(b"EXTH") {
        let mut i = x + 12;
        for _ in 0..u32be(r, x + 8).min(500) {
            let (k, n) = (u32be(r, i), u32be(r, i + 4));
            let Some(v) = r.get(i + 8..i + n.max(8)) else { break };
            match k {
                100 => {
                    if !h.author.is_empty() {
                        h.author += ", ";
                    }
                    h.author += &text(v);
                }
                503 => h.title = text(v),
                524 => h.lang = text(v).to_ascii_lowercase(),
                201 => h.cover = Some(u32be(v, 0)).filter(|c| *c != NONE as usize),
                121 => h.boundary = Some(u32be(v, 0)).filter(|b| *b != NONE as usize && *b < p.len()),
                _ => {}
            }
            i += n.max(8);
        }
    }
    h
}

/// Tag values of one index entry, keyed by tag number.
struct Entry {
    name: Vec<u8>,
    tags: Vec<(u8, Vec<usize>)>,
}

impl Entry {
    fn tag(&self, t: u8) -> &[usize] {
        self.tags.iter().find(|x| x.0 == t).map_or(&[], |x| &x.1)
    }
}

fn varint(b: &[u8], i: &mut usize) -> usize {
    let mut v = 0usize;
    for _ in 0..4 {
        let Some(&c) = b.get(*i) else { break };
        *i += 1;
        v = v << 7 | (c & 0x7F) as usize;
        if c & 0x80 != 0 {
            break;
        }
    }
    v
}

/// Read an INDX table and the label strings that follow it.
fn index(p: &Pdb, at: usize) -> Option<(Vec<Entry>, Vec<Vec<u8>>)> {
    if at >= p.len() {
        return None;
    }
    let head = p.rec(at)?;
    if !head.starts_with(b"INDX") {
        return None;
    }
    let (n, labels) = (u32be(&head, 24), u32be(&head, 52));
    let t = u32be(&head, 4);
    if head.get(t..t + 4) != Some(b"TAGX") {
        return None;
    }
    let (tl, control) = (u32be(&head, t + 4), u32be(&head, t + 8));
    let tagx: Vec<[u8; 4]> = head.get(t + 12..t + tl)?.as_chunks::<4>().0.to_vec();
    let mut out = Vec::new();
    for k in 1..=n {
        let r = p.rec(at + k)?;
        let (idxt, count) = (u32be(&r, 20), u32be(&r, 24));
        for e in 0..count.min(r.len() / 2) {
            let a = u16be(&r, idxt + 4 + e * 2);
            let b = if e + 1 < count { u16be(&r, idxt + 6 + e * 2) } else { idxt };
            let Some(d) = r.get(a..b.min(r.len())) else { continue };
            let Some((&nl, d)) = d.split_first() else { continue };
            let name = d.get(..nl as usize)?.to_vec();
            let d = &d[nl as usize..];
            let mut ctl = 0;
            let mut i = control;
            // First pass: how many values each tag has. Second pass: the values.
            let mut plan: Vec<(u8, usize, usize, bool)> = Vec::new();
            for [tag, per, mask, end] in &tagx {
                if *end == 1 {
                    ctl += 1;
                    continue;
                }
                let v = *d.get(ctl)? & mask;
                if v == 0 {
                    continue;
                }
                if v == *mask && mask.count_ones() > 1 {
                    plan.push((*tag, *per as usize, varint(d, &mut i), true));
                } else {
                    plan.push((*tag, *per as usize, (v >> mask.trailing_zeros()) as usize, false));
                }
            }
            let mut tags = Vec::new();
            for (tag, per, n, bytes) in plan {
                let mut v = Vec::new();
                if bytes {
                    let stop = i + n;
                    while i < stop && i < d.len() {
                        v.push(varint(d, &mut i));
                    }
                } else {
                    // Counts come from the file, so stop where its data does.
                    for _ in 0..n.saturating_mul(per) {
                        if i >= d.len() {
                            break;
                        }
                        v.push(varint(d, &mut i));
                    }
                }
                tags.push((tag, v));
            }
            out.push(Entry { name, tags });
        }
    }
    let strings = (0..labels.min(p.len())).filter_map(|k| p.rec(at + n + 1 + k)).collect();
    Some((out, strings))
}

fn label(strings: &[Vec<u8>], off: usize, cp: u32) -> String {
    let Some(r) = strings.get(off >> 16) else { return String::new() };
    let mut i = off & 0xFFFF;
    let n = varint(r, &mut i);
    r.get(i..i + n).map(|b| enc::codepage(b, cp)).unwrap_or_default()
}

struct Images {
    pdb: Pdb,
    /// Record number per image.
    recs: Vec<usize>,
    inline: Vec<Option<Vec<u8>>>,
}

impl Resources for Images {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        if let Some(Some(v)) = self.inline.get(i as usize) {
            return Some(v.clone());
        }
        self.pdb.rec(*self.recs.get(i as usize)?)
    }
}

fn is_image(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8]) || b.starts_with(b"\x89PNG") || b.starts_with(b"GIF8") || b.starts_with(b"BM") || b.get(8..12) == Some(b"WEBP")
}

pub fn load(src: Source) -> Result<Doc> {
    let p = Pdb::open(src).ok_or(Error::Damaged("its record list is broken"))?;
    match &p.kind {
        b"BOOKMOBI" => {}
        b"TEXtREAd" => return plain(p),
        b"zTXTGPlm" => return ztxt(p),
        b"PNRdPPrs" => return super::ereader::load(p),
        _ => return Err(Error::Unsupported),
    }
    let r0 = p.rec(0).ok_or(Error::Damaged("it is cut short"))?;
    let h = header(&r0, &p);
    // Combined files hold an old and a new book. The new one is far better.
    let start = if h.version == 8 { 0 } else { h.boundary.unwrap_or(0) };
    let (r0, h) = if start > 0 {
        let r = p.rec(start).ok_or(Error::Damaged("it is cut short"))?;
        let new = header(&r, &p);
        (r, Header { cover: h.cover.or(new.cover), first_image: h.first_image, ..new })
    } else {
        (r0, h)
    };
    if u16be(&r0, 12) != 0 {
        return Err(Error::Drm("Kindle"));
    }
    let flags = if u32be(&r0, 20) >= 0xE4 && h.version >= 5 { u16be(&r0, 242) } else { 0 };
    let raw = text(&p, &r0, start, flags)?;
    if h.version == 8 { kf8(p, h, raw, start) } else { mobi6(p, h, raw) }
}

fn text(p: &Pdb, r0: &[u8], start: usize, flags: usize) -> Result<Vec<u8>> {
    let kind = u16be(r0, 0);
    let count = u16be(r0, 8);
    let mut out = Vec::with_capacity(u32be(r0, 4).min(1 << 28));
    let mut huff = match kind {
        17480 => Some(Huff::new(p, start + u32be(r0, 112), u32be(r0, 116).min(4096)).ok_or(Error::Damaged("its dictionary is broken"))?),
        1 | 2 => None,
        _ => return Err(Error::Unsupported),
    };
    for i in 1..=count {
        let Some(b) = p.rec(start + i) else { break };
        let b = &b[..b.len() - trailing(&b, flags)];
        match (&mut huff, kind) {
            (Some(h), _) => h.unpack(b, &mut out, 0),
            (_, 2) => palmdoc(b, &mut out),
            _ => out.extend_from_slice(b),
        }
    }
    Ok(out)
}

/// Convert to UTF-8, moving byte offsets along with the text.
fn to_utf8(raw: Vec<u8>, cp: u32, offs: &mut [u32]) -> String {
    if cp == 65001 {
        return match String::from_utf8(raw) {
            Ok(s) => s,
            // Replacement characters would shift offsets, so patch bad bytes in place.
            Err(e) => {
                let mut b = e.into_bytes();
                while let Err(e) = std::str::from_utf8(&b) {
                    let at = e.valid_up_to();
                    b[at] = b'?';
                }
                String::from_utf8(b).unwrap_or_default()
            }
        };
    }
    let mut s = String::with_capacity(raw.len() + raw.len() / 8);
    let mut k = 0;
    for (i, &c) in raw.iter().enumerate() {
        while k < offs.len() && offs[k] as usize <= i {
            offs[k] = s.len() as u32;
            k += 1;
        }
        s.push(enc::cp1252(c));
    }
    for o in &mut offs[k..] {
        *o = s.len() as u32;
    }
    s
}

/// Image records start at `first`. References are 1-based from there.
fn images(p: Pdb, first: usize, keys: &[String], cover: Option<usize>, doc: &mut Doc, index: impl Fn(&str) -> Option<usize>) -> Images {
    let mut recs: Vec<usize> = keys.iter().map(|k| index(k).map_or(usize::MAX - 1, |n| first + n)).collect();
    doc.cover = match cover {
        Some(c) if p.rec(first + c).is_some_and(|b| is_image(&b)) => Some(recs.iter().position(|r| *r == first + c).unwrap_or_else(|| {
            recs.push(first + c);
            recs.len() - 1
        }) as u32),
        _ => doc.blocks.iter().take(12).find(|b| b.kind == Kind::Image).map(|b| b.data),
    };
    doc.images = recs.len() as u32;
    Images { pdb: p, recs, inline: Vec::new() }
}

fn mobi6(p: Pdb, h: Header, raw: Vec<u8>) -> Result<Doc> {
    // Links are byte offsets into the text.
    let mut targets: Vec<u32> = Vec::new();
    let find = memchr::memmem::Finder::new(b"filepos=");
    let mut at = 0;
    while let Some(n) = find.find(&raw[at..]) {
        at += n + 8;
        let d: String = raw[at..].iter().skip_while(|c| matches!(c, b'"' | b'\'')).take_while(|c| c.is_ascii_digit()).map(|c| *c as char).collect();
        targets.extend(d.parse::<u32>().ok());
    }
    let toc = index(&p, h.ncx);
    if let Some((e, _)) = &toc {
        targets.extend(e.iter().filter_map(|e| e.tag(1).first()).map(|v| *v as u32));
    }
    targets.sort_unstable();
    targets.dedup();
    let old = targets.clone();
    let mut moved = targets;
    let s = to_utf8(raw, h.codepage, &mut moved);
    let mut b = Builder::default();
    html::parse(&s, &Context { offsets: &moved, mobi: true, ..Context::plain("") }, &mut b);
    // The parser names anchors after converted offsets. Links use the original ones.
    if old != moved {
        let map: std::collections::HashMap<String, u32> = old.iter().zip(&moved).map(|(o, m)| (format!("@{o}"), *m)).collect();
        for l in &mut b.links {
            if let Some(m) = map.get(l) {
                *l = format!("@{m}");
            }
        }
    }
    let mut a = Assembly::new("MOBI", vec![b]);
    a.doc.title = h.title;
    a.doc.author = h.author;
    a.doc.lang = h.lang;
    if let Some((e, names)) = &toc {
        for e in e {
            if let Some(o) = e.tag(1).first() {
                let i = old.partition_point(|t| (*t as usize) < *o);
                let key = format!("@{}", moved.get(i).copied().unwrap_or(0));
                a.add_toc(&label(names, e.tag(3).first().copied().unwrap_or(0), h.codepage), e.tag(4).first().copied().unwrap_or(0) as u8, &key);
            }
        }
    }
    let keys = std::mem::take(&mut a.image_keys);
    let im = images(p, h.first_image, &keys, h.cover, &mut a.doc, |k| k.trim_start_matches('0').parse::<usize>().ok()?.checked_sub(1));
    Ok(a.finish(Box::new(im)))
}

fn base32(s: &str) -> usize {
    s.bytes().fold(0, |v, c| v * 32 + (c as char).to_digit(32).unwrap_or(0) as usize)
}

fn kf8(p: Pdb, h: Header, raw: Vec<u8>, start: usize) -> Result<Doc> {
    // The text is split into flows: the first holds all pages, others are styles and SVG.
    let mut flows: Vec<(usize, usize)> = Vec::new();
    if h.fdst != NONE as usize
        && let Some(f) = p.rec(start + h.fdst).filter(|f| f.starts_with(b"FDST"))
    {
        for i in 0..u32be(&f, 8).min(f.len() / 8) {
            let (a, b) = (u32be(&f, 12 + i * 8), u32be(&f, 16 + i * 8));
            flows.push((a.min(raw.len()), b.clamp(a.min(raw.len()), raw.len())));
        }
    }
    if flows.is_empty() {
        flows.push((0, raw.len()));
    }
    let main = &raw[flows[0].0..flows[0].1];

    // Pages are stored as skeletons with their contents cut out. Put them back together.
    let skel = index(&p, start.wrapping_add(h.skel)).filter(|_| h.skel != NONE as usize).map(|s| s.0).unwrap_or_default();
    let frag = index(&p, start.wrapping_add(h.frag)).filter(|_| h.frag != NONE as usize).map(|s| s.0).unwrap_or_default();
    let mut parts: Vec<Vec<u8>> = Vec::new();
    // For each fragment: page, position inside the page.
    let mut place: Vec<(usize, usize)> = Vec::with_capacity(frag.len());
    let mut fi = 0;
    for s in &skel {
        let n = s.tag(1).first().copied().unwrap_or(0);
        let [pos, len, ..] = s.tag(6) else { continue };
        let mut base = pos + len;
        let mut page = main.get(*pos..base).unwrap_or(&[]).to_vec();
        for _ in 0..n {
            let Some(f) = frag.get(fi) else { break };
            fi += 1;
            let insert: usize = String::from_utf8_lossy(&f.name).parse().unwrap_or(0);
            let flen = f.tag(6).get(1).copied().unwrap_or(0);
            let body = main.get(base..base + flen).unwrap_or(&[]);
            let at = insert.saturating_sub(*pos).min(page.len());
            page.splice(at..at, body.iter().copied());
            place.push((parts.len(), at));
            base += flen;
        }
        parts.push(page);
    }
    if parts.is_empty() {
        parts.push(main.to_vec());
    }

    // Collect link targets per page: "kindle:pos:fid:XXXX:off:XXXXXXXXXX".
    let mut offs: Vec<Vec<u32>> = vec![Vec::new(); parts.len()];
    let spot = |fid: usize, off: usize| place.get(fid).map(|(pg, at)| (*pg, (at + off) as u32));
    let parse = |s: &str| -> Option<(usize, u32)> {
        let r = s.split("kindle:pos:fid:").nth(1)?;
        spot(base32(r.get(..4)?), base32(r.get(9..19)?))
    };
    let find = memchr::memmem::Finder::new(b"kindle:pos:fid:");
    for pg in &parts {
        let mut at = 0;
        while let Some(n) = find.find(&pg[at..]) {
            at += n;
            if let Some((t, o)) = pg.get(at..at + 34).and_then(|b| std::str::from_utf8(b).ok()).and_then(parse) {
                offs[t].push(o);
            }
            at += 15;
        }
    }
    let toc = if h.ncx == NONE as usize { None } else { index(&p, start + h.ncx) };
    if let Some((e, _)) = &toc {
        for e in e {
            if let [fid, off, ..] = e.tag(6)
                && let Some((t, o)) = spot(*fid, *off)
            {
                offs[t].push(o);
            }
        }
    }
    offs.iter_mut().for_each(|o| {
        o.sort_unstable();
        o.dedup();
    });

    let sheets: Vec<Option<Arc<Sheet>>> = flows
        .iter()
        .map(|(a, b)| {
            let t = &raw[*a..*b];
            let head = &t[..t.len().min(300)];
            (*a != flows[0].0 && !head.trim_ascii_start().starts_with(b"<")).then(|| {
                let mut s = Sheet::default();
                s.parse(&String::from_utf8_lossy(t));
                Arc::new(s)
            })
        })
        .collect();

    let texts: Vec<String> = parts.into_iter().map(|b| to_utf8(b, 65001, &mut [])).collect();
    let mut built = super::epub::parallel(texts.len(), |i| {
        let mut b = Builder::default();
        b.page_break();
        let t = &texts[i];
        let head = &t[..t.find("</head>").unwrap_or(0)];
        let css: Vec<Arc<Sheet>> = Lexer::new(head)
            .filter_map(|t| match t {
                Tok::Open { name: "link", attrs, .. } => {
                    let h = attr(attrs, "href")?;
                    sheets.get(base32(h.strip_prefix("kindle:flow:")?.get(..4)?))?.clone()
                }
                _ => None,
            })
            .collect();
        let base = format!("p{i}");
        html::parse(t, &Context { sheets: &css, offsets: &offs[i], ..Context::plain(&base) }, &mut b);
        // Offsets are only unique within a page.
        for (k, _) in b.anchors.iter_mut().filter(|(k, _)| k.starts_with('@')) {
            *k = format!("{base}{k}");
        }
        for l in &mut b.links {
            if let Some((t, o)) = parse(l) {
                *l = format!("p{t}@{o}");
            }
        }
        b
    });
    built.retain(|b| !b.blocks.is_empty() || !b.anchors.is_empty());
    let mut a = Assembly::new("AZW3", built);
    a.doc.title = h.title;
    a.doc.author = h.author;
    a.doc.lang = h.lang;
    if let Some((e, names)) = &toc {
        for e in e {
            if let [fid, off, ..] = e.tag(6)
                && let Some((t, o)) = spot(*fid, *off)
            {
                a.add_toc(&label(names, e.tag(3).first().copied().unwrap_or(0), h.codepage), e.tag(4).first().copied().unwrap_or(0) as u8, &format!("p{t}@{o}"));
            }
        }
    }
    let keys = std::mem::take(&mut a.image_keys);
    let embed = |k: &str, w: &str| k.split(w).nth(1).and_then(|r| r.get(..4)).map(base32);
    let inline: Vec<Option<Vec<u8>>> = keys
        .iter()
        .map(|k| {
            if let Some((a, b)) = embed(k, "kindle:flow:").and_then(|f| flows.get(f)) {
                return Some(raw[*a..*b].to_vec());
            }
            let mut r = k.strip_prefix("svg:p")?.split(':');
            let t = texts.get(r.next()?.parse::<usize>().ok()?)?;
            super::epub::inline_svg(t, r.next()?.parse().ok()?, r.next()?.parse().ok()?)
        })
        .collect();
    let mut im = images(p, h.first_image, &keys, h.cover, &mut a.doc, |k| embed(k, "kindle:embed:")?.checked_sub(1));
    im.inline = inline;
    Ok(a.finish(Box::new(im)))
}

/// PalmDoc text without markup.
fn plain(p: Pdb) -> Result<Doc> {
    let r0 = p.rec(0).ok_or(Error::Damaged("it is cut short"))?;
    if u16be(&r0, 12) != 0 && r0.len() > 16 {
        return Err(Error::Drm("Mobipocket"));
    }
    let b = text(&p, &r0, 0, 0)?;
    let s = enc::decode(b);
    let mut d = if s.trim_start().to_ascii_lowercase().starts_with("<html") { super::text::html(&s, "PalmDoc") } else { super::text::plain(&s, "PalmDoc") };
    d.title = p.name;
    Ok(d)
}

fn ztxt(p: Pdb) -> Result<Doc> {
    let r0 = p.rec(0).ok_or(Error::Damaged("it is cut short"))?;
    let mut z = Vec::new();
    for i in 1..=u16be(&r0, 2) {
        z.extend(p.rec(i).unwrap_or_default());
    }
    // One zlib stream cut into records, flushed at each boundary. Many writers never end
    // the stream, so an empty final block is added when it is missing.
    let size = u32be(&r0, 4);
    let b = z.get(2..).and_then(|b| {
        zip::inflate(b, size).or_else(|| {
            let mut b = b.to_vec();
            b.extend([1, 0, 0, 0xFF, 0xFF]);
            zip::inflate(&b, size)
        })
    });
    let b = b.ok_or(Error::Damaged("its text cannot be unpacked"))?;
    let mut d = super::text::plain(&enc::decode(b), "zTXT");
    d.title = p.name;
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palmdoc_references() {
        let mut o = Vec::new();
        // "abc", then copy 6 from distance 3, then space + "d".
        palmdoc(&[b'a', b'b', b'c', 0x80, 3 << 3 | 3, 0xE4], &mut o);
        assert_eq!(o, b"abcabcabc d");
        // A broken distance stops instead of panicking.
        palmdoc(&[0x80, 0xFF], &mut o);
    }

    #[test]
    fn trailing_entries() {
        // One entry of 3 bytes (0x83 = last byte, value 3), then a multibyte count of 1.
        assert_eq!(trailing(&[b'x', b'y', 1, 1, 1, 0x83], 0b11), 5);
        assert_eq!(trailing(b"plain", 0), 0);
        assert_eq!(trailing(&[0xFF], 0b10), 1);
    }

    #[test]
    fn huffman_with_nested_phrases() {
        // Every code is 8 bits: symbol index = 255 - code. Phrase 2 expands to 0, 1.
        let mut huff = b"HUFF\0\0\0\x18".to_vec();
        huff.extend(24u32.to_be_bytes());
        huff.extend((24u32 + 1024).to_be_bytes());
        huff.extend([0; 8]);
        for _ in 0..256 {
            huff.extend(((255u32 << 8) | 0x80 | 8).to_be_bytes());
        }
        for _ in 0..32 {
            huff.extend([0; 8]);
        }
        let mut cdic = b"CDIC\0\0\0\x10".to_vec();
        cdic.extend(3u32.to_be_bytes());
        cdic.extend(2u32.to_be_bytes());
        for o in [6u16, 11, 15] {
            cdic.extend(o.to_be_bytes());
        }
        cdic.extend(0x8003u16.to_be_bytes());
        cdic.extend(b"foo");
        cdic.extend(0x8002u16.to_be_bytes());
        cdic.extend(b"ba");
        cdic.extend(2u16.to_be_bytes());
        cdic.extend([255, 254]);
        let mut f = vec![0u8; 78];
        f[60..68].copy_from_slice(b"BOOKMOBI");
        f[77] = 2;
        let base = 78 + 16;
        for o in [base, base + huff.len()] {
            f.extend((o as u32).to_be_bytes());
            f.extend([0; 4]);
        }
        f.extend(&huff);
        f.extend(&cdic);
        let p = Pdb::open(Source::Mem(f)).unwrap();
        let mut h = Huff::new(&p, 0, 2).unwrap();
        let mut o = Vec::new();
        h.unpack(&[253, 254, 255, 253, 253], &mut o, 0);
        assert_eq!(String::from_utf8_lossy(&o), "foobabafoofoobafooba");
    }
}
