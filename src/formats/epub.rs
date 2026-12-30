//! EPUB 2 and 3.

use super::{Error, Result};
use crate::css::Sheet;
use crate::doc::*;
use crate::html::{self, Context, resolve};
use crate::xml::{Lexer, Tok, attr, attr_local, local};
use crate::{enc, zip::Zip};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Item {
    href: String,
    kind: String,
    props: String,
}

#[derive(Default)]
struct Package {
    title: String,
    lang: String,
    authors: Vec<String>,
    cover_id: Option<String>,
    items: HashMap<String, Item>,
    spine: Vec<String>,
    ncx: Option<String>,
}

fn package(xml: &str, base: &str) -> Package {
    let mut p = Package::default();
    let mut lx = Lexer::new(xml);
    while let Some(t) = lx.next() {
        let Tok::Open { name, attrs, empty } = t else { continue };
        match local(name) {
            "title" if !empty => {
                let t = lx.text_of(name);
                if p.title.is_empty() {
                    p.title = t.split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
            "language" if !empty && p.lang.is_empty() => p.lang = lx.text_of(name).trim().to_ascii_lowercase(),
            "creator" if !empty => {
                // Illustrators and translators are listed as creators too.
                let author = attr_local(attrs, "role").is_none_or(|r| r == "aut");
                let t = lx.text_of(name).split_whitespace().collect::<Vec<_>>().join(" ");
                if author && !t.is_empty() && !p.authors.contains(&t) {
                    p.authors.push(t);
                }
            }
            "meta" if attr(attrs, "name").is_some_and(|n| n == "cover") => p.cover_id = attr(attrs, "content").map(|c| c.into_owned()),
            "item" => {
                if let (Some(id), Some(href)) = (attr(attrs, "id"), attr(attrs, "href")) {
                    p.items.insert(
                        id.into_owned(),
                        Item { href: resolve(base, &href), kind: attr(attrs, "media-type").unwrap_or_default().into_owned(), props: attr(attrs, "properties").unwrap_or_default().into_owned() },
                    );
                }
            }
            "spine" => p.ncx = attr(attrs, "toc").map(|t| t.into_owned()),
            "itemref" => {
                if let Some(id) = attr(attrs, "idref") {
                    p.spine.push(id.into_owned());
                }
            }
            _ => {}
        }
    }
    p
}

/// Title and author from an OPF file.
pub fn names(opf: &str) -> (String, String) {
    let p = package(opf, "");
    (p.title, p.authors.join(", "))
}

/// Encrypted book text means DRM. Encrypted fonts are normal and harmless.
fn is_locked(z: &Zip, spine: &[String]) -> Option<&'static str> {
    let x = enc::decode(z.read("META-INF/encryption.xml")?);
    let mut method = String::new();
    for t in Lexer::new(&x) {
        let Tok::Open { name, attrs, .. } = t else { continue };
        match local(name) {
            "EncryptionMethod" => method = attr(attrs, "Algorithm").unwrap_or_default().into_owned(),
            "CipherReference" => {
                let uri = resolve("", &attr(attrs, "URI").unwrap_or_default());
                if !method.contains("embedding") && !method.contains("enc#RC") && spine.iter().any(|s| s.eq_ignore_ascii_case(&uri)) {
                    return Some(if z.find("META-INF/sinf.xml").is_some() {
                        "Apple"
                    } else if z.find("META-INF/license.lcpl").is_some() {
                        "Readium LCP"
                    } else {
                        "Adobe"
                    });
                }
            }
            _ => {}
        }
    }
    None
}

fn stylesheets(html: &str, base: &str) -> Vec<String> {
    let head = html.find("</head>").or_else(|| html.find("<body")).unwrap_or(html.len().min(4096));
    let head = html.get(..head).unwrap_or(html);
    Lexer::new(head)
        .filter_map(|t| match t {
            Tok::Open { name, attrs, .. }
                if local(name).eq_ignore_ascii_case("link") && attr(attrs, "rel").is_some_and(|r| r.to_ascii_lowercase().contains("stylesheet") && !r.contains("alternate")) =>
            {
                attr(attrs, "href").map(|h| resolve(base, &h))
            }
            _ => None,
        })
        .collect()
}

/// Runs `f` for every index, spreading the work over the available cores. Results keep
/// their order.
pub fn parallel<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8).min(n);
    if threads < 2 {
        return (0..n).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    let r = f(i);
                    done.lock().unwrap().push((i, r));
                }
            });
        }
    });
    let mut v = done.into_inner().unwrap();
    v.sort_unstable_by_key(|t| t.0);
    v.into_iter().map(|t| t.1).collect()
}

pub struct ZipImages {
    pub zip: Zip,
    pub keys: Vec<String>,
}

impl Resources for ZipImages {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        let k = self.keys.get(i as usize)?;
        // Inline drawings are addressed as "svg:<file>:<from>:<to>".
        if let Some(r) = k.strip_prefix("svg:") {
            let mut p = r.rsplitn(3, ':');
            let to: usize = p.next()?.parse().ok()?;
            let from: usize = p.next()?.parse().ok()?;
            return inline_svg(&enc::decode(self.zip.read(p.next()?)?), from, to);
        }
        if let Some(d) = k.strip_prefix("data:") {
            return data_uri(d);
        }
        self.zip.read(k)
    }
}

pub fn inline_svg(html: &str, from: usize, to: usize) -> Option<Vec<u8>> {
    let s = html.get(from..to)?;
    // The system renderer insists on the namespace, which HTML lets authors omit.
    let tag_end = s.find('>')?;
    Some(if s[..tag_end].contains("xmlns=") { s.to_string() } else { s.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1) }.into_bytes())
}

pub fn data_uri(d: &str) -> Option<Vec<u8>> {
    let (head, body) = d.split_once(',')?;
    if head.contains("base64") { Some(base64(body.as_bytes())) } else { Some(html::percent(body).into_bytes()) }
}

static SIXBIT: [u8; 256] = {
    let mut t = [0xFFu8; 256];
    let set = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut i = 0;
    while i < 64 {
        t[set[i] as usize] = i as u8;
        i += 1;
    }
    (t[b'-' as usize], t[b'_' as usize]) = (62, 63);
    t
};

/// Tolerates line breaks and either alphabet. Stops at padding.
pub fn base64(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() / 4 * 3 + 3);
    let mut i = 0;
    let (mut acc, mut n) = (0u32, 0);
    while i < b.len() {
        // Whole groups between line breaks take the short way.
        while n == 0 && i + 4 <= b.len() {
            let v = [SIXBIT[b[i] as usize], SIXBIT[b[i + 1] as usize], SIXBIT[b[i + 2] as usize], SIXBIT[b[i + 3] as usize]];
            if (v[0] | v[1] | v[2] | v[3]) & 0xC0 != 0 {
                break;
            }
            let w = (v[0] as u32) << 18 | (v[1] as u32) << 12 | (v[2] as u32) << 6 | v[3] as u32;
            out.extend_from_slice(&[(w >> 16) as u8, (w >> 8) as u8, w as u8]);
            i += 4;
        }
        let Some(&c) = b.get(i) else { break };
        i += 1;
        if c == b'=' {
            break;
        }
        let v = SIXBIT[c as usize];
        if v == 0xFF {
            continue;
        }
        acc = acc << 6 | v as u32;
        n += 1;
        if n == 4 {
            out.extend_from_slice(&[(acc >> 16) as u8, (acc >> 8) as u8, acc as u8]);
            (acc, n) = (0, 0);
        }
    }
    match n {
        2 => out.push((acc >> 4) as u8),
        3 => out.extend_from_slice(&[(acc >> 10) as u8, (acc >> 2) as u8]),
        _ => {}
    }
    out
}

pub fn load(z: Zip) -> Result<Doc> {
    let opf = z
        .read("META-INF/container.xml")
        .and_then(|c| {
            let c = enc::decode(c);
            Lexer::new(&c).find_map(|t| match t {
                Tok::Open { name, attrs, .. } if local(name) == "rootfile" => attr(attrs, "full-path").map(|p| resolve("", &p)),
                _ => None,
            })
        })
        .filter(|p| z.find(p).is_some())
        .or_else(|| z.entries.iter().find(|e| e.name.ends_with(".opf")).map(|e| e.name.clone()));
    let pkg = opf.as_ref().and_then(|p| Some(package(&enc::decode(z.read(p)?), p))).unwrap_or_default();

    let mut spine: Vec<String> = pkg.spine.iter().filter_map(|id| pkg.items.get(id)).map(|i| i.href.clone()).filter(|h| z.find(h).is_some()).collect();
    if spine.is_empty() {
        // Broken package file: fall back to every page in name order.
        spine = z.entries.iter().map(|e| e.name.clone()).filter(|n| [".xhtml", ".html", ".htm"].iter().any(|x| n.to_ascii_lowercase().ends_with(x))).collect();
        spine.sort();
    }
    if spine.is_empty() {
        return Err(Error::Damaged("it has no pages"));
    }
    if let Some(who) = is_locked(&z, &spine) {
        return Err(Error::Drm(who));
    }

    let sheets: Mutex<HashMap<String, Arc<Sheet>>> = Mutex::default();
    let sheet = |href: String| -> Arc<Sheet> {
        if let Some(s) = sheets.lock().unwrap().get(&href) {
            return s.clone();
        }
        let mut s = Sheet::default();
        if let Some(b) = z.read(&href) {
            s.parse(&enc::decode(b));
        }
        let s = Arc::new(s);
        sheets.lock().unwrap().entry(href).or_insert(s).clone()
    };
    let has = |k: &str| z.find(k).is_some();
    let parts = parallel(spine.len(), |i| {
        let href = &spine[i];
        let mut b = Builder::default();
        let low = href.to_ascii_lowercase();
        b.page_break();
        if [".jpg", ".jpeg", ".png", ".gif", ".svg", ".webp"].iter().any(|x| low.ends_with(x)) {
            b.anchor(href.clone());
            b.begin(Block::default());
            b.image(href.clone(), Inline::default());
            b.finish();
        } else if let Some(raw) = z.read(href) {
            let src = enc::decode(raw);
            let css: Vec<Arc<Sheet>> = stylesheets(&src, href).into_iter().map(&sheet).collect();
            html::parse(&src, &Context { sheets: &css, has: Some(&has), ..Context::plain(href) }, &mut b);
        }
        b
    });
    let mut a = Assembly::new("EPUB", parts);
    a.doc.title = pkg.title.clone();
    a.doc.author = pkg.authors.join(", ");
    a.doc.lang = pkg.lang.clone();

    // Contents: the EPUB 3 navigation page first, then the EPUB 2 NCX.
    if let Some(nav) = pkg.items.values().find(|i| i.props.split_whitespace().any(|p| p == "nav"))
        && let Some(raw) = z.read(&nav.href)
    {
        read_nav(&enc::decode(raw), &nav.href, &mut a);
    }
    if a.doc.toc.is_empty() {
        let ncx = pkg.ncx.as_ref().and_then(|id| pkg.items.get(id)).or_else(|| pkg.items.values().find(|i| i.kind == "application/x-dtbncx+xml"));
        if let Some(ncx) = ncx
            && let Some(raw) = z.read(&ncx.href)
        {
            read_ncx(&enc::decode(raw), &ncx.href, &mut a);
        }
    }

    let cover = pkg
        .items
        .values()
        .find(|i| i.props.split_whitespace().any(|p| p == "cover-image"))
        .or_else(|| pkg.cover_id.as_ref().and_then(|id| pkg.items.get(id)))
        .filter(|i| i.kind.starts_with("image/"))
        .map(|i| i.href.clone());
    let mut keys = std::mem::take(&mut a.image_keys);
    a.doc.cover = match cover {
        Some(c) => Some(keys.iter().position(|k| *k == c).unwrap_or_else(|| {
            keys.push(c);
            keys.len() - 1
        }) as u32),
        // Otherwise the first picture near the front is nearly always the cover.
        None => a.doc.blocks.iter().take(12).find(|b| b.kind == Kind::Image).map(|b| b.data),
    };
    a.doc.images = keys.len() as u32;
    Ok(a.finish(Box::new(ZipImages { zip: z, keys })))
}

pub fn read_nav(src: &str, base: &str, a: &mut Assembly) {
    let mut lx = Lexer::new(src);
    let mut depth = 0u8;
    let mut active = false;
    while let Some(t) = lx.next() {
        match t {
            Tok::Open { name, attrs, .. } if name == "nav" => {
                active = a.doc.toc.is_empty() && attr_local(attrs, "type").is_none_or(|t| t.split_whitespace().any(|t| t == "toc"));
            }
            Tok::Close("nav") => active = false,
            Tok::Open { name: "ol", .. } if active => depth = depth.saturating_add(1),
            Tok::Close("ol") if active => depth = depth.saturating_sub(1),
            Tok::Open { name: "a", attrs, empty: false } if active => {
                let key = resolve(base, &attr(attrs, "href").unwrap_or_default());
                let t = lx.text_of("a");
                a.add_toc(&t, depth.saturating_sub(1), &key);
            }
            _ => {}
        }
    }
}

pub fn read_ncx(src: &str, base: &str, a: &mut Assembly) {
    let mut lx = Lexer::new(src);
    let mut depth = 0u8;
    let mut label = String::new();
    while let Some(t) = lx.next() {
        match t {
            Tok::Open { name, .. } if local(name) == "navPoint" => depth = depth.saturating_add(1),
            Tok::Close(n) if local(n) == "navPoint" => depth = depth.saturating_sub(1),
            Tok::Open { name, empty: false, .. } if local(name) == "text" && depth > 0 => label = lx.text_of(name),
            Tok::Open { name, attrs, .. } if local(name) == "content" && depth > 0 => {
                let key = resolve(base, &attr(attrs, "src").unwrap_or_default());
                a.add_toc(&std::mem::take(&mut label), depth - 1, &key);
            }
            Tok::Open { name, .. } if local(name) == "pageList" => break,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::base64;
    #[test]
    fn base64_variants() {
        for (e, d) in [("aGVsbG8gd29ybGQ=", "hello world"), ("aGVs\r\nbG8g\nd29y bGQ", "hello world"), ("aGk=", "hi"), ("", ""), ("YQ==junk", "a")] {
            assert_eq!(base64(e.as_bytes()), d.as_bytes(), "{e}");
        }
        assert_eq!(base64(b"-_-_"), base64(b"+/+/"));
    }
}
