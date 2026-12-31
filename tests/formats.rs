//! Every format, from the same small book, plus thousands of broken files.

use quire::doc::*;
use quire::formats;
use std::path::{Path, PathBuf};

fn sample(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples").join(n)
}

fn open(n: &str) -> Doc {
    formats::open(&sample(n), false).unwrap_or_else(|e| panic!("{n}: {e}"))
}

/// Things that must hold for any document, or drawing it could go wrong.
fn check(d: &Doc, what: &str) {
    let len = d.len();
    let mut at = 0;
    for (i, b) in d.blocks.iter().enumerate() {
        assert!(b.start >= at && b.end > b.start && b.end <= len, "{what}: block {i} is {}..{} after {at}", b.start, b.end);
        at = b.end;
        for s in d.spans_of(i) {
            assert!(s.start >= b.start && s.end <= b.end && s.start < s.end, "{what}: span {s:?} outside block {i} {}..{}", b.start, b.end);
            if s.link != NONE {
                assert!(if s.flags & IMAGE != 0 { s.link < d.images } else { (s.link as usize) < d.links.len() }, "{what}: dangling link");
            }
        }
        match b.kind {
            Kind::Image | Kind::Page => assert!(b.data < d.images, "{what}: picture {} of {}", b.data, d.images),
            Kind::Row => {
                let r = d.rows[b.data as usize];
                let w = &d.tables[r.table as usize];
                for c in &d.cells[r.cell0 as usize..r.cell0 as usize + r.cells as usize] {
                    assert!(c.start >= b.start && c.end <= b.end && c.start <= c.end, "{what}: cell outside its row");
                    assert!((c.col as usize) < w.len(), "{what}: cell in column {} of {}", c.col, w.len());
                }
            }
            Kind::Para if b.data != NONE => assert!((b.data as usize) < d.markers.len(), "{what}: missing list marker"),
            _ => {}
        }
    }
    for t in &d.toc {
        assert!(t.pos < len.max(1), "{what}: contents entry past the end");
    }
    for l in &d.links {
        if let Link::Pos(p) = l {
            assert!(*p < len.max(1), "{what}: link past the end");
        }
    }
}

fn text(d: &Doc) -> String {
    d.string(0, d.len())
}

#[test]
fn every_format_keeps_the_text() {
    for n in [
        "sample.epub",
        "sample.mobi",
        "sample.azw3",
        "sample.fb2",
        "sample.docx",
        "sample.odt",
        "sample.rtf",
        "sample.md",
        "sample.txt",
        "sample.htmlz",
        "sample.txtz",
        "sample.pmlz",
        "sample.pdb",
        "sample-ztxt.pdb",
        "sample-ereader.pdb",
        "sample.tcr",
    ] {
        let d = open(n);
        check(&d, n);
        let t = text(&d).split_whitespace().collect::<Vec<_>>().join(" ");
        for want in
            ["Chapter 1. The Harbour", "It began with emphasis, then something strong", "the same grey cat followed him from the first lamp to the last.", "First item", "North pier", "The end."]
        {
            assert!(t.contains(want), "{n} lost {want:?}");
        }
        assert!(!t.contains("never be shown"), "{n} shows hidden text");
        assert!(d.toc.len() >= 2, "{n} has {} contents entries", d.toc.len());
        assert!(t.matches("the same grey cat").count() >= 24, "{n} lost part of the long paragraph");
    }
}

#[test]
fn epub_details() {
    let d = open("sample.epub");
    assert_eq!((d.title.as_str(), d.author.as_str(), d.lang.as_str()), ("The Lamplighter", "teddycitrus", "en-us"));
    assert_eq!(d.toc.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Chapter 1. The Harbour", "Chapter 2. The Letter", "Chapter 3. The Last Lamp", "Notes"]);
    let find = |s: &str| {
        let w: Vec<u16> = s.encode_utf16().collect();
        let p = d.text.windows(w.len()).position(|x| x == w).unwrap() as u32;
        let i = d.block_at(p);
        (p, i, d.spans_of(i).iter().find(|s| s.start <= p && p < s.end).copied())
    };
    assert_eq!(find("emphasis").2.unwrap().flags, ITALIC);
    assert_eq!(find("strong").2.unwrap().flags, BOLD);
    assert_eq!(find("Small Capitals").2.unwrap().flags, SMALLCAPS);
    // The note mark links to the note, and the note links back.
    let note = d.links.iter().filter_map(|l| if let Link::Pos(p) = l { Some(*p) } else { None }).collect::<Vec<_>>();
    assert_eq!(d.block_at(note[0]), find("The note about the harbour").1);
    assert_eq!(d.block_at(note[1]), find("It began with").1);
    assert!(d.blocks[find("code keeps  its spaces").1].kind == Kind::Pre);
    assert!(d.blocks[find("a quoted paragraph").1].flags & F_QUOTE != 0);
    assert!(d.blocks[find("\u{0643}\u{0627}\u{0646}").1].flags & F_RTL != 0);
    assert_eq!(d.tables.len(), 1);
    let marks: Vec<&str> = d.blocks.iter().filter(|b| b.kind == Kind::Para && b.data != NONE).map(|b| &*d.markers[b.data as usize]).collect();
    assert_eq!(marks, ["\u{2022}", "\u{2022}", "1.", "2."]);
    // Cover, gradient, drawing.
    assert_eq!(d.images, 3);
    for i in 0..d.images {
        assert!(quire::gfx::image_size(&d.res.image(i).unwrap()).is_some());
    }
    assert!(d.indented);
}

#[test]
fn links_survive_in_kindle_files() {
    for n in ["sample.mobi", "sample.azw3"] {
        let d = open(n);
        let live = d.links.iter().filter(|l| matches!(l, Link::Pos(_))).count();
        assert!(live >= 2, "{n} has {live} working links");
        assert_eq!(d.links.iter().filter(|l| **l == Link::Dead).count(), 0, "{n} has dead links");
        assert_eq!((d.title.as_str(), d.author.as_str()), ("The Lamplighter", "teddycitrus"));
        assert!(d.cover.and_then(|c| d.res.image(c)).is_some(), "{n} lost its cover");
    }
}

#[test]
fn comics_are_in_page_order() {
    for n in ["sample.cbz", "sample.cb7", "sample.cbt"] {
        let d = open(n);
        check(&d, n);
        assert!(d.is_paged() && d.blocks.len() == 3, "{n}");
        // The first pixel of page k is (20 k, 0, 0): order must be 1, 2, 10. Read backwards
        // as well, which forces a restart of archives that only stream forward.
        for (i, k) in [(0, 1), (1, 2), (2, 10), (0, 1), (2, 10)] {
            let p = quire::gfx::decode(&d.res.image(i).unwrap(), |w, h| (w as u32, h as u32)).unwrap();
            assert_eq!((p.w, p.h, p.data[2]), (80, 120, k * 20), "{n} page {i}");
        }
    }
}

#[test]
fn pdf_pages_and_text() {
    let d = open("sample.pdf");
    check(&d, "pdf");
    let pdf = d.res.pdf().unwrap();
    assert!(pdf.pages > 3 && d.toc.len() >= 3);
    // Opened here, drawn on another thread, after a wait. Pages used to come out blank.
    let ink =
        std::thread::scope(|s| s.spawn(|| (0..pdf.pages).map(|i| pdf.render(i, 300, 400).unwrap().data.as_chunks::<4>().0.iter().filter(|c| c[0] < 100).count()).collect::<Vec<_>>()).join().unwrap());
    assert!(ink.iter().filter(|n| **n > 200).count() * 10 >= ink.len() * 7, "blank pages: {ink:?}");
    let t = formats::open(&sample("sample.pdf"), true).unwrap();
    check(&t, "pdf text");
    let s = text(&t);
    assert!(s.contains("the same grey cat followed him from the first lamp to the last.") && s.contains("The end."));
}

#[test]
fn unreadable_files_explain_themselves() {
    let dir = std::env::temp_dir().join(format!("quire-odd-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let case = |name: &str, data: &[u8]| {
        let p = dir.join(name);
        std::fs::write(&p, data).unwrap();
        formats::open(&p, false).err().map(|e| e.to_string()).unwrap_or_default()
    };
    assert!(case("empty.epub", b"").contains("nothing to read"));
    assert!(case("old.doc", &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]).contains("DOCX"));
    assert!(case("scan.djvu", b"AT&TFORM\0\0\0\0DJVU").contains("DjVu"));
    assert!(case("book.lit", b"ITOLITLS").contains("LIT"));
    assert!(case("prog.exe", &[0x4D, 0x5A, 0, 0, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0]).contains("not supported"));
    assert!(formats::open(&dir.join("missing.epub"), false).err().unwrap().to_string().contains("moved or deleted"));
    // One book in a zip opens, a zip inside a zip inside a zip does not go on forever.
    let zip = |name: &str, inner: &str, data: &[u8]| {
        // The simplest valid archive: one stored entry.
        let (n, crc) = (inner.as_bytes(), 0u32.to_le_bytes());
        let size = (data.len() as u32).to_le_bytes();
        let mut z = b"PK\x03\x04\x14\0\0\0\0\0\0\0\0\0".to_vec();
        z.extend([crc, size, size].concat());
        z.extend((n.len() as u32).to_le_bytes());
        z.extend([n, data].concat());
        let at = z.len() as u32;
        z.extend(b"PK\x01\x02\x14\0\x14\0\0\0\0\0\0\0\0\0");
        z.extend([crc, size, size].concat());
        z.extend((n.len() as u32).to_le_bytes());
        z.extend([0; 14]);
        z.extend(n);
        let len = z.len() as u32 - at;
        z.extend(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        z.extend([len.to_le_bytes(), at.to_le_bytes()].concat());
        z.extend([0, 0]);
        std::fs::write(dir.join(name), &z).unwrap();
        z
    };
    let once = zip("sent.zip", "book.rtf", &std::fs::read(sample("sample.rtf")).unwrap());
    assert_eq!(formats::open(&dir.join("sent.zip"), false).unwrap().format, "RTF");
    let twice = zip("twice.zip", "sent.epub", &once);
    zip("thrice.zip", "twice.epub", &twice);
    assert!(formats::open(&dir.join("thrice.zip"), false).is_err());
    // A misnamed file still opens, because contents decide.
    std::fs::copy(sample("sample.epub"), dir.join("wrong.mobi")).unwrap();
    assert_eq!(formats::open(&dir.join("wrong.mobi"), false).unwrap().format, "EPUB");
    let _ = std::fs::remove_dir_all(dir);
}

/// Repeatable random numbers.
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

#[test]
fn broken_files_never_crash_or_hang() {
    let dir = std::env::temp_dir().join(format!("quire-broken-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut names: Vec<_> = std::fs::read_dir(sample("")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let rounds: usize = std::env::var("QUIRE_FUZZ").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
    let seed: u64 = std::env::var("QUIRE_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut opened = 0;
    for n in &names {
        let good = std::fs::read(sample(n)).unwrap();
        let mut r = Rng(0x9E37_79B9_7F4A_7C15 ^ seed.wrapping_mul(0xA24B_AED4_963E_E407) ^ n.len() as u64 ^ (good.len() as u64) << 20);
        // The system PDF engine is slow to reject files and is not ours to test.
        let rounds = if n.ends_with(".pdf") { rounds / 6 } else { rounds };
        let (began, mut worst) = (std::time::Instant::now(), std::time::Duration::ZERO);
        for k in 0..rounds {
            let mut b = good.clone();
            match k % 5 {
                0 => b.truncate(r.next(good.len())),
                1 => (0..1 + r.next(6)).for_each(|_| {
                    let i = r.next(b.len());
                    b[i] = r.next(256) as u8;
                }),
                2 => (0..200).for_each(|_| {
                    let i = r.next(b.len());
                    b[i] ^= 1 << r.next(8);
                }),
                3 => {
                    // Damage headers in particular.
                    (0..12).for_each(|_| {
                        let i = r.next(b.len().min(600));
                        b[i] = [0, 0xFF, 0x7F, 0x80][r.next(4)];
                    })
                }
                _ => {
                    let (a, z) = (r.next(b.len()), r.next(b.len()));
                    let cut: Vec<u8> = b[a.min(z)..a.max(z)].to_vec();
                    let at = r.next(b.len());
                    b.splice(at..at, cut.into_iter().take(5000));
                }
            }
            // A new name each time: the PDF engine holds on to a file for a moment.
            let p = dir.join(format!("{k}-{n}"));
            std::fs::write(&p, &b).unwrap();
            let t = std::time::Instant::now();
            let got = std::panic::catch_unwind(|| {
                for as_text in [false, true] {
                    if as_text && !n.ends_with(".pdf") {
                        break;
                    }
                    if let Ok(d) = formats::open(&p, as_text) {
                        check(&d, &format!("{n} round {k}"));
                        for i in 0..d.images.min(4) {
                            if d.res.pdf().is_none() {
                                d.res.image(i).and_then(|b| quire::gfx::image_size(&b));
                            }
                        }
                        return true;
                    }
                }
                false
            });
            match got {
                Ok(ok) => opened += ok as usize,
                Err(_) => {
                    let keep = std::env::temp_dir().join(format!("quire-crash-{k}-{n}"));
                    let _ = std::fs::copy(&p, &keep);
                    panic!("{n} round {k} crashed, kept as {}", keep.display());
                }
            }
            assert!(t.elapsed().as_secs() < 10, "{n} round {k} took {:?}", t.elapsed());
            worst = worst.max(t.elapsed());
            let _ = std::fs::remove_file(&p);
        }
        println!("{n:<20} {rounds} rounds in {:.1?}, slowest {worst:.1?}", began.elapsed());
    }
    // Damage is often small, so many files should still be readable.
    assert!(opened > rounds, "only {opened} opened");
    let _ = std::fs::remove_dir_all(dir);
}
