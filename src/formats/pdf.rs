//! PDF. Pages are drawn by the PDF engine built into Windows. For reading as flowing text,
//! the words are pulled out and put back into paragraphs.

use super::{Error, Result};
use crate::doc::*;
use crate::geom::rgb;
use crate::gfx::{self, Canvas, Pixels};
use pdf_extract::{Document, MediaBox, OutputDev, OutputError, Transform};
use std::path::Path;
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use windows::Data::Pdf::*;
use windows::Storage::Streams::*;
use windows::Win32::Graphics::Direct2D::Common::D2D_COLOR_F;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::WinRT::Pdf::{IPdfRendererNative, PDF_RENDER_PARAMS};
use windows::Win32::System::WinRT::*;
use windows::core::*;

pub const AS_TEXT: &str = "PDF text";

enum Ask {
    Size(u32, Sender<(f32, f32)>),
    Render(u32, u32, u32, Sender<Option<Pixels>>),
}

/// An open PDF. Windows renders blank pages, without any error, once the thread that
/// opened a document has ended, so every document gets a thread that lives as long as it.
pub struct Pdf {
    ask: Mutex<Sender<Ask>>,
    pub pages: u32,
}

fn open(p: &Path) -> windows::core::Result<PdfDocument> {
    let s: IRandomAccessStream = unsafe { CreateRandomAccessStreamOnFile(&HSTRING::from(p), 0)? };
    PdfDocument::LoadFromStreamAsync(&s)?.join()
}

/// Draws pages directly with Direct2D. Several times faster than the public API, which
/// goes through an encoded picture file.
struct Fast {
    canvas: Canvas,
    pdf: IPdfRendererNative,
}

impl Fast {
    fn new() -> Option<Fast> {
        let canvas = Canvas::new()?;
        unsafe {
            // Looked up here so the PDF library is not loaded until a PDF is opened.
            let m = LoadLibraryExW(w!("windows.data.pdf.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let create: unsafe extern "system" fn(*mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> HRESULT = std::mem::transmute(GetProcAddress(m, s!("PdfCreateRenderer"))?);
            let mut out = std::ptr::null_mut();
            create(canvas.device.as_raw(), &mut out).ok().ok()?;
            Some(Fast { pdf: IPdfRendererNative::from_raw(out), canvas })
        }
    }
    fn render(&self, doc: &PdfDocument, i: u32, w: u32, h: u32) -> Option<Pixels> {
        let page = doc.GetPage(i).ok()?;
        let white = rgb(0xFFFFFF);
        self.canvas.draw(w, h, Some(white), |dc| unsafe {
            let p = PDF_RENDER_PARAMS { DestinationWidth: w, DestinationHeight: h, BackgroundColor: D2D_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, IgnoreHighContrast: 1, ..Default::default() };
            self.pdf.RenderPageToDeviceContext(&page, dc, Some(&p))
        })
    }
}

fn render(doc: &PdfDocument, i: u32, w: u32, h: u32) -> windows::core::Result<Vec<u8>> {
    let page = doc.GetPage(i)?;
    let o = PdfPageRenderOptions::new()?;
    o.SetDestinationWidth(w)?;
    o.SetDestinationHeight(h)?;
    // An uncompressed bitmap skips a needless round of PNG encoding.
    o.SetBitmapEncoderId(GUID::from_u128(0x69be8bb4_d66d_47c8_865a_ed1589433782))?;
    let out = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&out, &o)?.join()?;
    let n = out.Size()? as u32;
    let r = DataReader::CreateDataReader(&out.GetInputStreamAt(0)?)?;
    r.LoadAsync(n)?.join()?;
    let mut b = vec![0u8; n as usize];
    r.ReadBytes(&mut b)?;
    Ok(b)
}

impl Pdf {
    fn open(p: &Path) -> Result<Pdf> {
        let (ask, asked) = channel::<Ask>();
        let (ready, opened) = channel();
        let path = p.to_path_buf();
        std::thread::Builder::new().name("pdf".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let doc = match open(&path).and_then(|d| Ok((d.PageCount()?, d))) {
                Ok((n, d)) => {
                    let _ = ready.send(Ok(n));
                    d
                }
                Err(e) => {
                    let _ = ready.send(Err(e.code()));
                    return;
                }
            };
            let mut fast = None;
            // Ends when the document is dropped and the channel closes.
            for a in asked {
                match a {
                    Ask::Size(i, to) => {
                        let _ = to.send(doc.GetPage(i).and_then(|p| p.Size()).map_or((600.0, 800.0), |s| (s.Width.max(1.0), s.Height.max(1.0))));
                    }
                    Ask::Render(i, w, h, to) => {
                        let f = fast.get_or_insert_with(Fast::new);
                        let p = f.as_ref().and_then(|f| f.render(&doc, i, w, h));
                        let _ = to.send(p.or_else(|| gfx::decode(&render(&doc, i, w, h).ok()?, |_, _| (w, h))));
                    }
                }
            }
        })?;
        match opened.recv() {
            Ok(Ok(pages)) => Ok(Pdf { ask: Mutex::new(ask), pages }),
            // The system reports a missing password as "wrong password".
            Ok(Err(HRESULT(e))) if e as u32 == 0x8007_052B => Err(Error::Drm("password")),
            _ => Err(Error::Damaged("Windows cannot read this PDF")),
        }
    }

    pub fn size(&self, i: u32) -> (f32, f32) {
        let (to, back) = channel();
        let _ = self.ask.lock().unwrap().send(Ask::Size(i, to));
        back.recv().unwrap_or((600.0, 800.0))
    }

    pub fn render(&self, i: u32, w: u32, h: u32) -> Option<Pixels> {
        let (to, back) = channel();
        self.ask.lock().unwrap().send(Ask::Render(i, w, h, to)).ok()?;
        back.recv().ok()?
    }
}

struct Pages(Pdf);
impl Resources for Pages {
    fn image(&self, _: u32) -> Option<Vec<u8>> {
        None
    }
    fn pdf(&self) -> Option<&Pdf> {
        Some(&self.0)
    }
}

pub fn pages(path: &Path) -> Result<Doc> {
    let pdf = Pdf::open(path)?;
    let mut b = Builder::default();
    for i in 0..pdf.pages {
        b.images.push(format!("{i}"));
        b.page(i);
    }
    let mut a = Assembly::new("PDF", vec![b]);
    a.doc.cover = Some(0);
    if let Ok(d) = Document::load(path) {
        (a.doc.title, a.doc.author) = meta(&d);
        a.doc.toc = outline(&d).into_iter().filter(|t| (t.pos as usize) < a.doc.blocks.len()).map(|t| Toc { pos: a.doc.blocks[t.pos as usize].start, ..t }).collect();
    }
    Ok(a.finish(Box::new(Pages(pdf))))
}

fn pdf_string(b: &[u8]) -> String {
    let s = if b.starts_with(&[0xFE, 0xFF]) { crate::enc::decode(b.to_vec()) } else { std::str::from_utf8(b).map_or_else(|_| crate::enc::codepage(b, 1252), str::to_string) };
    s.trim_matches(|c: char| c.is_whitespace() || c == '\0').to_string()
}

fn meta(d: &Document) -> (String, String) {
    let info = d.trailer.get(b"Info").ok().and_then(|o| d.dereference(o).ok()).and_then(|o| o.1.as_dict().ok());
    let get = |k: &[u8]| info.and_then(|i| i.get(k).ok()).and_then(|o| d.dereference(o).ok()).and_then(|o| o.1.as_str().ok()).map(pdf_string).unwrap_or_default();
    let t = get(b"Title");
    // Many tools store the source file name here instead of a title.
    (if t.contains('\\') || t.ends_with(".doc") || t.ends_with(".docx") || t.starts_with("Microsoft Word") { String::new() } else { t }, get(b"Author"))
}

/// Bookmarks as (title, depth, page index in `pos`).
fn outline(d: &Document) -> Vec<Toc> {
    let Ok(t) = d.get_toc() else { return Vec::new() };
    t.toc.iter().map(|e| Toc { title: e.title.trim().to_string(), depth: e.level.saturating_sub(1).min(8) as u8, pos: e.page.saturating_sub(1) as u32 }).filter(|t| !t.title.is_empty()).collect()
}

// ---- text ----

#[derive(Clone, Debug)]
struct Line {
    x: f64,
    x1: f64,
    y: f64,
    size: f64,
    text: String,
}

#[derive(Default)]
struct Collect {
    pages: Vec<Vec<Line>>,
    height: f64,
    cur: Option<Line>,
    end: f64,
}

impl Collect {
    fn flush(&mut self) {
        if let Some(l) = self.cur.take()
            && !l.text.trim().is_empty()
            && let Some(p) = self.pages.last_mut()
        {
            p.push(l);
        }
    }
}

impl OutputDev for Collect {
    fn begin_page(&mut self, _: u32, m: &MediaBox, _: Option<(f64, f64, f64, f64)>) -> std::result::Result<(), OutputError> {
        self.pages.push(Vec::new());
        self.height = m.ury - m.lly;
        Ok(())
    }
    fn end_page(&mut self) -> std::result::Result<(), OutputError> {
        self.flush();
        Ok(())
    }
    fn output_character(&mut self, t: &Transform, width: f64, _: f64, size: f64, c: &str) -> std::result::Result<(), OutputError> {
        let k = (t.m11 * t.m22 - t.m12 * t.m21).abs().sqrt();
        let size = (size * k).max(0.1);
        let (x, y) = (t.m31, self.height - t.m32);
        let w = width * size;
        let same = self.cur.as_ref().is_some_and(|l| (l.y - y).abs() < l.size.max(size) * 0.45 && x > self.end - l.size * 1.3 && x < self.end + l.size * 6.0);
        if !same {
            // Raised note numbers belong to the line they interrupt.
            self.flush();
            self.cur = Some(Line { x, x1: x, y, size, text: String::new() });
        }
        let l = self.cur.as_mut().unwrap();
        if x > self.end + l.size * 0.17 && !l.text.is_empty() && !l.text.ends_with(' ') && !c.starts_with(' ') {
            l.text.push(' ');
        }
        for c in c.chars() {
            match c {
                '\u{FB00}' => l.text.push_str("ff"),
                '\u{FB01}' => l.text.push_str("fi"),
                '\u{FB02}' => l.text.push_str("fl"),
                '\u{FB03}' => l.text.push_str("ffi"),
                '\u{FB04}' => l.text.push_str("ffl"),
                c if c.is_control() => {}
                c => l.text.push(c),
            }
        }
        l.size = l.size.max(size);
        self.end = x + w;
        l.x1 = l.x1.max(self.end);
        Ok(())
    }
    fn begin_word(&mut self) -> std::result::Result<(), OutputError> {
        Ok(())
    }
    fn end_word(&mut self) -> std::result::Result<(), OutputError> {
        Ok(())
    }
    fn end_line(&mut self) -> std::result::Result<(), OutputError> {
        Ok(())
    }
}

/// Join pieces of the same printed line that were drawn separately.
fn tidy(p: &mut Vec<Line>) {
    let mut out: Vec<Line> = Vec::with_capacity(p.len());
    for l in p.drain(..) {
        if let Some(o) = out.last_mut()
            && (o.y - l.y).abs() < o.size.max(l.size) * 0.5
            && l.x >= o.x1 - o.size * 1.3
            && l.x < o.x1 + o.size * 3.0
        {
            if l.x > o.x1 + o.size * 0.15 && !o.text.ends_with(' ') {
                o.text.push(' ');
            }
            o.text += &l.text;
            o.x1 = l.x1;
            o.size = o.size.max(l.size);
        } else {
            out.push(l);
        }
    }
    *p = out;
}

/// Running heads and page numbers repeat at the same height with nearly the same words.
fn drop_running(pages: &mut [Vec<Line>]) {
    let key = |l: &Line| (l.text.chars().filter(|c| !c.is_ascii_digit() && !c.is_whitespace()).take(40).collect::<String>().to_lowercase(), (l.y / 6.0).round() as i64);
    let mut seen = std::collections::HashMap::<_, u32>::new();
    let edges = |p: &Vec<Line>| -> Vec<usize> {
        let mut by: Vec<usize> = (0..p.len()).collect();
        by.sort_by(|a, b| p[*a].y.total_cmp(&p[*b].y));
        let n = by.len();
        if n < 3 { by } else { vec![by[0], by[1], by[n - 2], by[n - 1]] }
    };
    for p in pages.iter() {
        let mut k: Vec<_> = edges(p).into_iter().map(|i| key(&p[i])).collect();
        k.sort();
        k.dedup();
        for k in k {
            *seen.entry(k).or_default() += 1;
        }
    }
    let need = (pages.len() as u32 / 5).clamp(3, 12);
    for p in pages.iter_mut() {
        let mut gone: Vec<usize> = edges(p).into_iter().filter(|i| seen.get(&key(&p[*i])).is_some_and(|n| *n >= need)).collect();
        gone.sort_unstable();
        gone.dedup();
        for i in gone.into_iter().rev() {
            p.remove(i);
        }
    }
}

pub fn text(path: &Path) -> Result<Doc> {
    let d = Document::load(path).map_err(|_| Error::Damaged("its text cannot be read"))?;
    let mut c = Collect::default();
    // Keep whatever was read before a problem.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pdf_extract::output_doc(&d, &mut c)));
    c.flush();
    let mut pages = c.pages;
    pages.iter_mut().for_each(tidy);
    drop_running(&mut pages);
    let (b, starts) = paragraphs(&pages);
    if b.text.len() < 20 {
        return Err(Error::Damaged("it is made of scanned pages, so it has no text to read"));
    }
    let mut a = Assembly::new(AS_TEXT, vec![b]);
    (a.doc.title, a.doc.author) = meta(&d);
    a.doc.toc = outline(&d).into_iter().filter_map(|t| Some(Toc { pos: *starts.get(t.pos as usize)?, ..t })).collect();
    a.doc.toc.dedup_by(|b, a| a.pos == b.pos && a.depth == b.depth);
    Ok(a.finish(Box::new(NoResources)))
}

fn paragraphs(pages: &[Vec<Line>]) -> (Builder, Vec<u32>) {
    // The commonest size by characters is body text.
    let mut hist = std::collections::HashMap::<i64, usize>::new();
    for l in pages.iter().flatten() {
        *hist.entry((l.size * 4.0).round() as i64).or_default() += l.text.len();
    }
    let body = hist.iter().max_by_key(|h| *h.1).map_or(10.0, |h| *h.0 as f64 / 4.0);
    let mut b = Builder::default();
    let mut starts = Vec::with_capacity(pages.len());
    let mut para = String::new();
    let mut last: Option<(Line, f64, f64)> = None;
    let mut size = body;
    let emit = |b: &mut Builder, para: &mut String, size: f64| {
        let t = para.trim();
        if t.is_empty() {
            return;
        }
        let k = size / body;
        let head = k > 1.18 && t.chars().count() < 160;
        let scale = ((k.clamp(0.7, 1.8)) * SCALE_ONE as f64) as u8;
        let kind = if head {
            Kind::Heading(if k > 1.6 {
                1
            } else if k > 1.35 {
                2
            } else {
                3
            })
        } else {
            Kind::Para
        };
        b.begin(Block { kind, gap: if head { 5 } else { 0 }, scale: if head { scale } else { SCALE_ONE }, ..Block::default() });
        b.push(t, Inline { flags: if head { BOLD } else { 0 }, scale: if head { scale } else { SCALE_ONE }, link: NONE });
        b.end();
        para.clear();
    };
    for p in pages {
        // Column edges, from where most lines start and end.
        let mut xs: Vec<f64> = p.iter().map(|l| l.x).collect();
        let mut rs: Vec<f64> = p.iter().map(|l| l.x1).collect();
        xs.sort_by(f64::total_cmp);
        rs.sort_by(f64::total_cmp);
        let right = rs.get(rs.len() * 3 / 4).copied().unwrap_or(0.0);
        let left = xs.get(xs.len() / 4).copied().unwrap_or(0.0);
        // How far short of the margin a line may stop and still be a full line.
        let slack = (body * 3.5).max((right - left) * 0.2);
        let mut start = b.pos();
        let mut first = true;
        for l in p {
            let join = last.as_ref().is_some_and(|(o, _, r)| {
                let dy = l.y - o.y;
                let same = (l.size - o.size).abs() < body * 0.12;
                let full = o.x1 > *r;
                let big = |s: f64| s > body * 1.18;
                if big(l.size) && same && !first && dy > 0.0 && dy < o.size * 2.1 {
                    return true;
                }
                let ended = o.text.trim_end().ends_with(['.', '!', '?', ':', '\u{201D}', '"', '\u{2019}']);
                if first {
                    // Across a page break only continue an unfinished sentence.
                    same && (full || !ended) && !ended && l.text.trim_start().starts_with(|c: char| c.is_lowercase() || !o.text.trim_end().ends_with(['.', '!', '?']) && full)
                } else if dy < -body || dy > o.size * 2.1 {
                    // A new column: judge it like a page break.
                    dy < -body && same && !ended && full
                } else {
                    let indented = l.x > o.x + body * 0.8 && l.x < o.x + body * 6.0;
                    same && !(indented && ended) && full
                }
            });
            if !join {
                emit(&mut b, &mut para, size);
                size = l.size;
            }
            if first {
                start = b.pos();
            }
            let t = l.text.trim();
            if join && para.ends_with('-') && t.starts_with(|c: char| c.is_lowercase()) {
                // A word split at the end of a printed line.
                para.pop();
            } else if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(t);
            last = Some((l.clone(), l.x, right - slack));
            first = false;
        }
        starts.push(start);
    }
    emit(&mut b, &mut para, size);
    b.finish();
    (b, starts)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn l(x: f64, x1: f64, y: f64, size: f64, t: &str) -> Line {
        Line { x, x1, y, size, text: t.into() }
    }
    #[test]
    fn lines_become_paragraphs() {
        let p1 = vec![
            l(50.0, 200.0, 60.0, 18.0, "A Heading"),
            l(50.0, 400.0, 100.0, 10.0, "The first line of a para-"),
            l(50.0, 400.0, 112.0, 10.0, "graph goes on and on and"),
            l(50.0, 150.0, 124.0, 10.0, "stops here."),
            l(62.0, 400.0, 136.0, 10.0, "Second one runs over the"),
        ];
        let p2 = vec![l(50.0, 400.0, 60.0, 10.0, "page break without"), l(50.0, 120.0, 72.0, 10.0, "trouble.")];
        let (b, starts) = paragraphs(&[p1, p2]);
        let d = Assembly::new("x", vec![b]).finish(Box::new(NoResources));
        let v: Vec<_> = d.blocks.iter().map(|b| d.string(b.start, b.end)).collect();
        assert_eq!(v, ["A Heading", "The first line of a paragraph goes on and on and stops here.", "Second one runs over the page break without trouble."]);
        assert_eq!(starts.len(), 2);
    }
    #[test]
    fn running_heads_go() {
        let mut pages: Vec<Vec<Line>> =
            (0..8).map(|i| vec![l(0.0, 9.0, 20.0, 8.0, &format!("Title {i}")), l(0.0, 9.0, 100.0, 10.0, &format!("Text {}", "x".repeat(i + 1))), l(0.0, 9.0, 700.0, 8.0, &format!("{i}"))]).collect();
        drop_running(&mut pages);
        assert!(pages.iter().all(|p| p.len() == 1 && p[0].text.starts_with("Text")));
    }
}
