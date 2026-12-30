//! FictionBook 2.

use super::epub::base64;
use super::{Error, Result};
use crate::doc::*;
use crate::html::{self, Context};
use crate::xml::{Lexer, Tok, attr, attr_local, local};

struct Binaries {
    data: Vec<(String, Vec<u8>)>,
    keys: Vec<String>,
}

impl Resources for Binaries {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        let k = self.keys.get(i as usize)?;
        self.data.iter().find(|d| d.0 == *k).map(|d| d.1.clone())
    }
}

pub fn load(s: String) -> Result<Doc> {
    let (mut title, mut authors, mut cover, mut lang) = (String::new(), Vec::<String>::new(), None, String::new());
    let mut data = Vec::new();
    let mut lx = Lexer::new(&s);
    let mut info = false;
    let words = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
    while let Some(t) = lx.next() {
        match t {
            Tok::Open { name, .. } if local(name) == "title-info" => info = true,
            Tok::Close(n) if local(n) == "title-info" => info = false,
            Tok::Open { name, empty: false, .. } if info => match local(name) {
                "book-title" => title = words(lx.text_of(name)),
                "lang" => lang = lx.text_of(name).trim().to_ascii_lowercase(),
                // The parts are separate elements. Contact details are left out.
                "author" => {
                    let mut parts = Vec::new();
                    while let Some(t) = lx.next() {
                        match t {
                            Tok::Open { name: n, empty: false, .. } if matches!(local(n), "first-name" | "middle-name" | "last-name" | "nickname") => {
                                let p = words(lx.text_of(n));
                                if !p.is_empty() && (local(n) != "nickname" || parts.is_empty()) {
                                    parts.push(p);
                                }
                            }
                            Tok::Close(n) if local(n) == "author" => break,
                            _ => {}
                        }
                    }
                    if !parts.is_empty() {
                        authors.push(parts.join(" "));
                    }
                }
                _ => {}
            },
            Tok::Open { name, attrs, .. } if info && local(name) == "image" => cover = attr_local(attrs, "href").map(|h| h.trim_start_matches('#').to_string()),
            Tok::Open { name, attrs, empty: false } if local(name) == "body" => {
                // Nothing of interest until the pictures at the end.
                let _ = (name, attrs);
                lx.skip_element("body");
            }
            Tok::Open { name, attrs, empty: false } if local(name) == "binary" => {
                let id = attr(attrs, "id").unwrap_or_default().into_owned();
                data.push((id, base64(lx.raw_until_close("binary").as_bytes())));
            }
            _ => {}
        }
    }
    let mut b = Builder::default();
    html::parse(&s, &Context { fb2: true, ..Context::plain("") }, &mut b);
    if b.blocks.is_empty() {
        return Err(Error::Damaged("it has no text"));
    }
    let mut a = Assembly::new("FB2", vec![b]);
    a.doc.title = title;
    a.doc.author = authors.join(", ");
    a.doc.lang = lang;
    let mut keys = std::mem::take(&mut a.image_keys);
    if let Some(c) = cover.filter(|c| data.iter().any(|d| d.0 == *c)) {
        a.doc.cover = Some(keys.iter().position(|k| *k == c).unwrap_or_else(|| {
            keys.push(c);
            keys.len() - 1
        }) as u32);
    }
    a.doc.images = keys.len() as u32;
    Ok(a.finish(Box::new(Binaries { data, keys })))
}
