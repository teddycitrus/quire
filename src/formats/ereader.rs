//! Palm eReader books and their markup language, PML.

use super::mobi::Pdb;
use super::{Error, Result};
use crate::doc::*;
use crate::file::u16be;
use crate::html::{self, Context};
use crate::{enc, zip};

/// Convert PML to HTML, which the main parser already understands.
pub fn pml_to_html(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 5 / 4);
    let mut open: Vec<char> = Vec::new();
    let mut it = s.char_indices().peekable();
    o.push_str("<p>");
    let arg = |i: usize| -> (&str, usize) {
        // Arguments look like ="value".
        let r = &s[i..];
        r.strip_prefix("=\"").and_then(|r| r.find('"').map(|e| (&r[..e], e + 3))).unwrap_or(("", 0))
    };
    while let Some((i, c)) = it.next() {
        if c != '\\' {
            match c {
                '\n' => o.push_str("</p><p>"),
                '\r' => {}
                '<' => o.push_str("&lt;"),
                '&' => o.push_str("&amp;"),
                c => o.push(c),
            }
            continue;
        }
        let Some((_, k)) = it.next() else { break };
        let at = i + 2;
        let mut skip = 0;
        let mut pair = |o: &mut String, tag: &str, attrs: &str| {
            if let Some(p) = open.iter().rposition(|x| *x == k) {
                open.remove(p);
                o.push_str(&format!("</{tag}>"));
            } else {
                open.push(k);
                o.push_str(&format!("<{tag}{attrs}>"));
            }
        };
        match k {
            'p' => o.push_str("</p><mbp:pagebreak/><p>"),
            'x' => pair(&mut o, "h1", ""),
            'X' => {
                // \X0 to \X4 are heading levels.
                let n = s[at..].chars().next().and_then(|c| c.to_digit(10)).unwrap_or(0) + 1;
                skip = 1;
                pair(&mut o, &format!("h{}", n.min(6)), "");
            }
            'c' => pair(&mut o, "div", " align=\"center\""),
            'r' => pair(&mut o, "div", " align=\"right\""),
            'i' => pair(&mut o, "i", ""),
            'b' | 'B' => pair(&mut o, "b", ""),
            'u' => pair(&mut o, "u", ""),
            'o' => pair(&mut o, "s", ""),
            'k' => pair(&mut o, "small", ""),
            'S' => {
                let sub = s[at..].starts_with('b');
                skip = 1;
                pair(&mut o, if sub { "sub" } else { "sup" }, "");
            }
            't' | 'T' => {
                skip = arg(at).1;
                if k == 't' {
                    pair(&mut o, "blockquote", "");
                }
            }
            'w' => {
                skip = arg(at).1;
                o.push_str("<hr/>");
            }
            'm' => {
                let (a, n) = arg(at);
                skip = n;
                o.push_str(&format!("<img src=\"{a}\"/>"));
            }
            'q' => {
                let (a, n) = arg(at);
                skip = n;
                pair(&mut o, "a", &format!(" href=\"{a}\""));
            }
            'Q' => {
                let (a, n) = arg(at);
                skip = n;
                o.push_str(&format!("<a id=\"{a}\"></a>"));
            }
            'C' => {
                // Invisible contents entry: \C0="Title".
                skip = 1 + arg(at + 1).1;
            }
            'F' | 'I' => skip = arg(at).1,
            'a' => {
                if let Some(v) = s.get(at..at + 3).and_then(|v| v.parse::<u8>().ok()) {
                    o.push(enc::cp1252(v));
                }
                skip = 3;
            }
            'U' => {
                if let Some(v) = s.get(at..at + 4).and_then(|v| u32::from_str_radix(v, 16).ok()).and_then(char::from_u32) {
                    o.push(v);
                }
                skip = 4;
            }
            '\\' => o.push('\\'),
            '-' => o.push('\u{AD}'),
            _ => {}
        }
        let stop = at + skip;
        while it.next_if(|(j, _)| *j < stop).is_some() {}
    }
    o.push_str("</p>");
    o
}

struct Pics {
    pdb: Pdb,
    recs: Vec<usize>,
}

impl Resources for Pics {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        // "PNG ", a 32 byte name, then the file at offset 62.
        Some(self.pdb.rec(*self.recs.get(i as usize)?)?.get(62..)?.to_vec())
    }
}

pub fn load(p: Pdb) -> Result<Doc> {
    let h = p.rec(0).ok_or(Error::Damaged("it is cut short"))?;
    let kind = u16be(&h, 0);
    match kind {
        2 | 10 => {}
        260 | 272 => return Err(Error::Drm("eReader")),
        _ => return Err(Error::Unsupported),
    }
    let end = u16be(&h, 12).max(2);
    let mut text = Vec::new();
    for i in 1..end {
        let r = p.rec(i).unwrap_or_default();
        if kind == 10 {
            text.extend(r.get(2..).and_then(|z| zip::inflate(z, 32 << 10)).unwrap_or_default());
        } else {
            // PalmDoc compression, scrambled with a constant.
            let r: Vec<u8> = r.iter().map(|b| b ^ 0xA5).collect();
            super::mobi::palmdoc(&r, &mut text);
        }
    }
    let mut b = Builder::default();
    html::parse(&pml_to_html(&enc::codepage(&text, 1252)), &Context::plain(""), &mut b);
    let mut a = Assembly::new("eReader", vec![b]);
    a.doc.title = p.name.clone();
    // Match pictures by the names stored in their records.
    let mut names: Vec<(String, usize)> = Vec::new();
    for i in end..p.len() {
        if let Some(r) = p.rec(i).filter(|r| r.starts_with(b"PNG ")) {
            names.push((r[4..r.len().min(36)].iter().take_while(|c| **c != 0).map(|c| *c as char).collect(), i));
        }
    }
    let recs = a.image_keys.iter().map(|k| names.iter().find(|n| n.0 == *k).map_or(usize::MAX - 1, |n| n.1)).collect();
    Ok(a.finish(Box::new(Pics { pdb: p, recs })))
}

#[cfg(test)]
mod tests {
    #[test]
    fn markup() {
        let d = super::super::text::html(&super::pml_to_html("\\xOne\\x\nHi \\ithere\\i \\a147q\\a148 \\U2014 <b>\n\\cmid\\c"), "PML");
        let l: Vec<_> = d.blocks.iter().map(|b| d.string(b.start, b.end)).collect();
        assert_eq!(l, ["One", "Hi there \u{201C}q\u{201D} \u{2014} <b>", "mid"]);
    }
}
