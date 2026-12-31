//! Format detection and loading. Detection looks at content first, because book files
//! are often misnamed; the extension only breaks ties between text formats.

pub mod comic;
pub mod epub;
pub mod ereader;
pub mod fb2;
pub mod mobi;
pub mod office;
pub mod pdf;
pub mod rtf;
pub mod text;

use crate::doc::Doc;
use crate::enc;
use crate::file::Source;
use crate::zip::Zip;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Drm(&'static str),
    Unsupported,
    /// A known format that cannot be read, and what to do about it.
    Convert(&'static str),
    Damaged(&'static str),
    Empty,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound => write!(f, "This file has been moved or deleted."),
            Error::Io(e) if e.kind() == std::io::ErrorKind::PermissionDenied => write!(f, "Windows would not allow this file to be opened."),
            Error::Io(e) => write!(f, "This file could not be read: {e}"),
            Error::Drm("password") => write!(f, "This file is protected with a password. Remove the password first, then open it here."),
            Error::Drm(who) => write!(f, "This book is locked with {who} copy protection, so it only opens in the store's own app."),
            Error::Unsupported => write!(f, "This kind of file is not supported yet."),
            Error::Convert(how) => write!(f, "{how}"),
            Error::Damaged(what) => write!(f, "This file is damaged: {what}."),
            Error::Empty => write!(f, "There is nothing to read in this file."),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Extensions worth picking up when a whole folder is added.
pub const EXTENSIONS: &[&str] = &[
    "epub", "kepub", "mobi", "azw", "azw3", "prc", "pdb", "fb2", "fbz", "pdf", "cbz", "cbr", "cb7", "cbt", "docx", "odt", "rtf", "txt", "md", "markdown", "html", "htm", "xhtml", "mht", "mhtml",
    "htmlz", "txtz", "pmlz", "pml", "tcr",
];

pub fn is_book(p: &Path) -> bool {
    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    n.ends_with(".fb2.zip") || n.rsplit_once('.').is_some_and(|(_, e)| EXTENSIONS.contains(&e))
}

pub type Result<T> = std::result::Result<T, Error>;

/// Open a book. `as_text` turns a PDF into flowing text.
pub fn open(path: &Path, as_text: bool) -> Result<Doc> {
    let src = Source::open(path)?;
    if src.is_empty() {
        return Err(Error::Empty);
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut doc = load(src, path, &ext, as_text, true)?;
    if doc.blocks.is_empty() {
        return Err(Error::Empty);
    }
    if doc.title.trim().is_empty() {
        doc.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Ok(doc)
}

fn zipped(z: Zip, path: &Path, outer: bool) -> Result<Doc> {
    let has = |n: &str| z.find(n).is_some();
    let ends = |x: &str| z.entries.iter().find(|e| e.name.to_ascii_lowercase().ends_with(x)).map(|e| e.name.clone());
    if z.entries.iter().all(|e| e.encrypted) {
        return Err(Error::Drm("password"));
    }
    if has("word/document.xml") {
        return office::docx(z);
    }
    if has("content.xml") && !has("META-INF/container.xml") {
        return office::odt(z);
    }
    if let Some(n) = ends(".fb2") {
        return fb2::load(enc::decode(z.read(&n).ok_or(Error::Damaged("the book inside cannot be unpacked"))?));
    }
    let pages = z.entries.iter().filter(|e| comic::is_picture(&e.name)).count();
    let html = [".xhtml", ".html", ".htm"].iter().find_map(|x| ends(x));
    // HTMLZ carries an OPF too, but without a package layout.
    if has("META-INF/container.xml") || html.is_some() {
        return epub::load(z);
    }
    for (x, f) in [(".pml", 0), (".txt", 1), (".md", 2)] {
        if (f == 0 || pages * 2 < z.entries.len())
            && let Some(s) = ends(x).and_then(|n| z.read(&n)).map(enc::decode)
        {
            let mut d = match f {
                0 => text::html(&ereader::pml_to_html(&s), "PML"),
                1 => text::plain(&s, "Text"),
                _ => text::markdown(&s, None),
            };
            if let Some(m) = ends(".opf").and_then(|n| z.read(&n)) {
                (d.title, d.author) = epub::names(&enc::decode(m));
            }
            return Ok(d);
        }
    }
    // A single book of some other kind that was zipped for sending. One level only, so an
    // archive that contains itself cannot go on forever.
    let inside = |e: &crate::zip::Entry| {
        let x = e.name.rsplit_once('.').map_or(String::new(), |x| x.1.to_ascii_lowercase());
        matches!(x.as_str(), "epub" | "mobi" | "azw" | "azw3" | "prc" | "pdb" | "docx" | "odt" | "rtf" | "tcr" | "cbz").then_some(x)
    };
    let mut books = (0..z.entries.len()).filter_map(|i| Some((i, inside(&z.entries[i])?)));
    if let (true, Some((i, ext)), None) = (outer, books.next(), books.next()) {
        let data = z.get(i as u32).ok_or(Error::Damaged("the book inside cannot be unpacked"))?;
        return load(Source::Mem(data), path, &ext, false, false);
    }
    comic::zip(z)
}

fn load(src: Source, path: &Path, ext: &str, as_text: bool, outer: bool) -> Result<Doc> {
    let head = src.read(0, 4096)?;
    let has = |s: &[u8]| memchr::memmem::find(&head, s).is_some();
    if head.starts_with(b"PK") {
        return zipped(Zip::open(src).ok_or(Error::Damaged("the archive cannot be read"))?, path, outer);
    }
    if head.starts_with(b"Rar!") || head.starts_with(b"7z\xBC\xAF") || head.get(257..262) == Some(b"ustar") {
        return comic::packed(path);
    }
    if memchr::memmem::find(&head[..head.len().min(1024)], b"%PDF-").is_some() {
        return if as_text { pdf::text(path) } else { pdf::pages(path) };
    }
    if matches!(head.get(60..68), Some(b"BOOKMOBI" | b"TEXtREAd" | b"zTXTGPlm" | b"PNRdPPrs")) {
        return mobi::load(src);
    }
    if head.starts_with(b"{\\rtf") {
        return rtf::load(&src.all()?);
    }
    if head.starts_with(b"!!8-Bit!!") {
        let s = text::tcr(&src.all()?).ok_or(Error::Damaged("its word table is broken"))?;
        return Ok(text::plain(&s, "TCR"));
    }
    if head.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err(Error::Convert("This is an old Word document. Open it in Word and save it as DOCX, then it will open here."));
    }
    if head.starts_with(b"TPZ") || head.starts_with(b"\xEADRMION") {
        return Err(Error::Drm("Kindle"));
    }
    for (magic, name) in [
        (&b"AT&TFORM"[..], "DjVu scans are not supported yet. Converting the file to PDF will work."),
        (b"ITOLITLS", "Microsoft Reader (LIT) books are not supported. Calibre can convert them to EPUB."),
        (b"L\0R\0F\0", "Sony BBeB (LRF) books are not supported. Calibre can convert them to EPUB."),
        (b"ITSF", "Compiled help files (CHM) are not supported yet. Calibre can convert them to EPUB."),
    ] {
        if head.starts_with(magic) {
            return Err(Error::Convert(name));
        }
    }
    if comic::is_picture(&format!("x.{ext}")) {
        return comic::single(src);
    }
    let utf16 = head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) || head.starts_with(b"<\0") || head.starts_with(b"\0<");
    if !utf16 && head.iter().filter(|c| **c < 9 || (14..27).contains(*c)).count() * 50 > head.len() {
        return Err(Error::Unsupported);
    }
    if has(b"<FictionBook") {
        return fb2::load(enc::decode(src.all()?));
    }
    if matches!(ext, "mht" | "mhtml") || has(b"MIME-Version:") && has(b"boundary=") {
        return text::mhtml(&src.all()?);
    }
    let s = enc::decode(src.all()?);
    let start = s.trim_start_matches(['\u{FEFF}', ' ', '\r', '\n', '\t']);
    let start = start.get(..200.min(start.len())).unwrap_or("").to_ascii_lowercase();
    if start.starts_with("<!doctype html") || start.starts_with("<html") || matches!(ext, "html" | "htm" | "xhtml") {
        return Ok(text::file(s, Some(path), "HTML"));
    }
    Ok(match ext {
        "md" | "markdown" | "mdown" | "mkd" => text::markdown(&s, Some(path)),
        "pml" => text::html(&ereader::pml_to_html(&s), "PML"),
        _ => text::plain(&s, "Text"),
    })
}
