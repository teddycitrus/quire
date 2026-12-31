//! Comics: archives of pictures. Zip is read directly. RAR, 7z and tar go through the
//! archive library that ships with Windows, so nothing has to be bundled.

use super::epub::ZipImages;
use super::{Error, Result};
use crate::doc::*;
use crate::enc;
use crate::xml::{Lexer, Tok, local};
use crate::zip::Zip;
use std::cmp::Ordering;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::Win32::System::LibraryLoader::*;
use windows::core::*;

pub fn is_picture(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    let file = l.rsplit('/').next().unwrap_or(&l);
    !file.starts_with("._") && !l.contains("__macosx") && [".jpg", ".jpeg", ".png", ".gif", ".webp", ".bmp", ".avif", ".jxl", ".tif", ".tiff"].iter().any(|e| l.ends_with(e))
}

/// "page 2" before "page 10".
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let run = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
                let (n, m) = (run(a), run(b));
                let trim = |s: &[u8]| s.iter().position(|c| *c != b'0').unwrap_or(s.len());
                let (p, q) = (&a[trim(&a[..n])..n], &b[trim(&b[..m])..m]);
                let o = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
                if o != Ordering::Equal {
                    return o;
                }
                (a, b) = (&a[n..], &b[m..]);
            }
            (Some(x), Some(y)) => {
                let o = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                (a, b) = (&a[1..], &b[1..]);
            }
        }
    }
}

fn info(x: Option<String>, d: &mut Doc) {
    let Some(x) = x else { return };
    let mut lx = Lexer::new(&x);
    let (mut title, mut series, mut number) = (String::new(), String::new(), String::new());
    while let Some(t) = lx.next() {
        if let Tok::Open { name, empty: false, .. } = t {
            match local(name) {
                "Title" => title = lx.text_of(name),
                "Series" => series = lx.text_of(name),
                "Number" => number = lx.text_of(name),
                "Writer" => d.author = lx.text_of(name),
                _ => {}
            }
        }
    }
    d.title = match (series.is_empty(), number.is_empty(), title.is_empty()) {
        (false, false, true) => format!("{series} {number}"),
        (false, false, false) => format!("{series} {number}: {title}"),
        (false, true, true) => series,
        _ => title,
    };
}

fn build(names: Vec<String>, format: &'static str) -> Result<(Assembly, Vec<String>)> {
    if names.is_empty() {
        return Err(Error::Damaged("it contains no pictures"));
    }
    let mut b = Builder::default();
    // Folders inside the archive are chapters.
    let folder = |n: &str| n.rsplit_once('/').map_or(String::new(), |f| f.0.rsplit('/').next().unwrap_or("").to_string());
    let mut toc: Vec<Toc> = Vec::new();
    let mut last = None;
    for (i, n) in names.into_iter().enumerate() {
        let f = folder(&n);
        if last.as_ref() != Some(&f) {
            toc.push(Toc { title: if f.is_empty() { "Start".into() } else { f.clone() }, depth: 0, pos: b.pos() });
            last = Some(f);
        }
        b.images.push(n);
        b.page(i as u32);
    }
    let mut a = Assembly::new(format, vec![b]);
    if toc.len() > 1 {
        a.doc.toc = toc;
    }
    a.doc.cover = Some(0);
    let keys = std::mem::take(&mut a.image_keys);
    Ok((a, keys))
}

pub fn zip(z: Zip) -> Result<Doc> {
    let mut names: Vec<String> = z.entries.iter().map(|e| e.name.clone()).filter(|n| is_picture(n)).collect();
    names.sort_by(|a, b| natural(a, b));
    let (mut a, keys) = build(names, "Comic")?;
    info(z.entries.iter().find(|e| e.name.ends_with("ComicInfo.xml")).and_then(|e| z.read(&e.name)).map(enc::decode), &mut a.doc);
    Ok(a.finish(Box::new(ZipImages { zip: z, keys })))
}

struct One(crate::file::Source);
impl Resources for One {
    fn image(&self, _: u32) -> Option<Vec<u8>> {
        self.0.all().ok()
    }
}

/// One picture on its own.
pub fn single(src: crate::file::Source) -> Result<Doc> {
    if crate::gfx::image_size(&src.all()?).is_none() {
        return Err(Error::Damaged("the picture cannot be read"));
    }
    let (a, _) = build(vec!["1".into()], "Picture")?;
    Ok(a.finish(Box::new(One(src))))
}

type Handle = *mut c_void;

/// The handful of libarchive functions needed here.
struct Api {
    new: unsafe extern "C" fn() -> Handle,
    free: unsafe extern "C" fn(Handle) -> c_int,
    filters: unsafe extern "C" fn(Handle) -> c_int,
    formats: unsafe extern "C" fn(Handle) -> c_int,
    open: unsafe extern "C" fn(Handle, *const u16, usize) -> c_int,
    next: unsafe extern "C" fn(Handle, *mut Handle) -> c_int,
    name_w: unsafe extern "C" fn(Handle) -> *const u16,
    name: unsafe extern "C" fn(Handle) -> *const c_char,
    size: unsafe extern "C" fn(Handle) -> i64,
    data: unsafe extern "C" fn(Handle, *mut c_void, usize) -> isize,
    error: unsafe extern "C" fn(Handle) -> *const c_char,
}

fn api() -> Option<&'static Api> {
    static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
    API.get_or_init(|| unsafe {
        let m = LoadLibraryExW(w!("archiveint.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        // SAFETY: names and signatures follow libarchive's stable C interface.
        macro_rules! f {
            ($n:literal) => {
                std::mem::transmute(GetProcAddress(m, s!($n))?)
            };
        }
        Some(Api {
            new: f!("archive_read_new"),
            free: f!("archive_read_free"),
            filters: f!("archive_read_support_filter_all"),
            formats: f!("archive_read_support_format_all"),
            open: f!("archive_read_open_filename_w"),
            next: f!("archive_read_next_header"),
            name_w: f!("archive_entry_pathname_w"),
            name: f!("archive_entry_pathname"),
            size: f!("archive_entry_size"),
            data: f!("archive_read_data"),
            error: f!("archive_error_string"),
        })
    })
    .as_ref()
}

/// Archives like RAR can only be read front to back, so the reader is kept open and
/// restarted only when an earlier page is wanted.
struct Stream {
    api: &'static Api,
    h: Handle,
    entry: Handle,
    /// Index of the entry `entry` describes, or -1 before the first.
    at: i64,
}

// SAFETY: a libarchive handle may move between threads as long as uses do not overlap,
// which the mutex around it guarantees.
unsafe impl Send for Stream {}

impl Stream {
    fn open(p: &Path) -> Option<Stream> {
        let api = api()?;
        unsafe {
            let h = (api.new)();
            if h.is_null() {
                return None;
            }
            let s = Stream { api, h, entry: std::ptr::null_mut(), at: -1 };
            (api.filters)(h);
            (api.formats)(h);
            let w = HSTRING::from(p);
            ((api.open)(h, w.as_ptr(), 1 << 17) == 0).then_some(s)
        }
    }

    fn next(&mut self) -> bool {
        // ARCHIVE_WARN (-20) still yields a usable entry.
        let r = unsafe { (self.api.next)(self.h, &mut self.entry) };
        self.at += 1;
        r == 0 || r == -20
    }

    fn name(&self) -> String {
        unsafe {
            let w = (self.api.name_w)(self.entry);
            if !w.is_null() {
                return PCWSTR(w).to_string().unwrap_or_default().replace('\\', "/");
            }
            let n = (self.api.name)(self.entry);
            if n.is_null() { String::new() } else { CStr::from_ptr(n).to_string_lossy().replace('\\', "/") }
        }
    }

    fn data(&mut self) -> Option<Vec<u8>> {
        let hint = unsafe { (self.api.size)(self.entry) }.clamp(0, 256 << 20) as usize;
        let mut out = Vec::with_capacity(hint);
        let mut buf = vec![0u8; 256 << 10];
        loop {
            let n = unsafe { (self.api.data)(self.h, buf.as_mut_ptr().cast(), buf.len()) };
            if n < 0 {
                return None;
            }
            if n == 0 {
                return Some(out);
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > 512 << 20 {
                return None;
            }
        }
    }

    fn message(&self) -> String {
        unsafe {
            let e = (self.api.error)(self.h);
            if e.is_null() { String::new() } else { CStr::from_ptr(e).to_string_lossy().to_lowercase() }
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            (self.api.free)(self.h);
        }
    }
}

struct Packed {
    path: PathBuf,
    /// Archive entry number of every page.
    order: Vec<i64>,
    open: Mutex<Option<Stream>>,
}

impl Resources for Packed {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        let want = *self.order.get(i as usize)?;
        let mut g = self.open.lock().unwrap();
        if g.as_ref().is_none_or(|s| s.at >= want) {
            *g = Stream::open(&self.path);
        }
        let s = g.as_mut()?;
        while s.at < want {
            if !s.next() {
                *g = None;
                return None;
            }
        }
        s.data()
    }
}

pub fn packed(path: &Path) -> Result<Doc> {
    let mut s = Stream::open(path).ok_or(Error::Damaged("the archive cannot be read"))?;
    let mut names: Vec<(String, i64)> = Vec::new();
    let mut xml = None;
    while s.next() {
        let n = s.name();
        if n.ends_with("ComicInfo.xml") {
            xml = s.data().map(enc::decode);
        } else if is_picture(&n) {
            names.push((n, s.at));
        }
    }
    let why = s.message();
    if names.is_empty() && (why.contains("encrypt") || why.contains("passphrase")) {
        return Err(Error::Drm("password"));
    }
    names.sort_by(|a, b| natural(&a.0, &b.0));
    let order = names.iter().map(|n| n.1).collect();
    let (mut a, _) = build(names.into_iter().map(|n| n.0).collect(), "Comic")?;
    info(xml, &mut a.doc);
    Ok(a.finish(Box::new(Packed { path: path.into(), order, open: Mutex::new(None) })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_order() {
        let mut v = ["p10.jpg", "p2.jpg", "P1.jpg", "b/1.jpg", "p002b.jpg"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(v, ["b/1.jpg", "P1.jpg", "p2.jpg", "p002b.jpg", "p10.jpg"]);
        assert!(is_picture("a/B.JPG") && !is_picture("__MACOSX/._a.jpg") && !is_picture("x.txt"));
    }
}
