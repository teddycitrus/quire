//! Rich Text Format.

use super::{Error, Result};
use crate::doc::*;
use crate::enc;
use std::collections::HashMap;

#[derive(Clone)]
struct State {
    st: Inline,
    size: i32,
    upper: bool,
    hidden: bool,
    /// Inside a destination that holds no document text.
    skip: bool,
    dest: Dest,
    uc: usize,
    font: i32,
    align: Align,
    left: i32,
    first: i32,
    before: i32,
    outline: Option<u8>,
    table: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Dest {
    Body,
    Fonts,
    Styles,
    Pict,
    FieldInst,
    Title,
    Author,
    Bookmark,
}

struct Pictures(Vec<Vec<u8>>);
impl Resources for Pictures {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        self.0.get(i as usize).cloned()
    }
}

fn charset(c: i32) -> u32 {
    match c {
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        77 => 10000,
        _ => 0,
    }
}

struct Reader {
    b: Builder,
    s: State,
    stack: Vec<State>,
    cp: u32,
    fonts: HashMap<i32, (u32, bool)>,
    font_name: String,
    /// Style number to heading level.
    heads: HashMap<i32, u8>,
    style: i32,
    style_name: String,
    style_outline: Option<u8>,
    bytes: Vec<u8>,
    pics: Vec<Vec<u8>>,
    pict: Vec<u8>,
    nibble: Option<u8>,
    pict_ok: bool,
    field: String,
    title: String,
    author: String,
    base: HashMap<i32, usize>,
    in_table: bool,
    started: bool,
    page: bool,
    high: u16,
}

impl Reader {
    fn flush(&mut self) {
        if self.bytes.is_empty() {
            return;
        }
        let b = std::mem::take(&mut self.bytes);
        let cp = self.fonts.get(&self.s.font).map_or(0, |f| f.0);
        let s = enc::codepage(&b, if cp != 0 { cp } else { self.cp });
        self.text(&s);
    }

    fn text(&mut self, t: &str) {
        match self.s.dest {
            Dest::Fonts => self.font_name.push_str(t),
            Dest::Styles => self.style_name.push_str(t),
            Dest::FieldInst => self.field.push_str(t),
            Dest::Title => self.title.push_str(t),
            Dest::Author => self.author.push_str(t),
            Dest::Bookmark => self.field.push_str(t),
            Dest::Pict => {}
            Dest::Body => {
                if self.s.skip || self.s.hidden {
                    return;
                }
                if !self.started {
                    self.begin();
                }
                if self.fonts.get(&self.s.font).is_some_and(|f| f.1) {
                    self.s.st.flags |= MONO;
                } else {
                    self.s.st.flags &= !MONO;
                }
                *self.base.entry(self.s.size).or_default() += t.len();
                let up;
                let t = if self.s.upper {
                    up = t.to_uppercase();
                    &up
                } else {
                    t
                };
                self.b.push(t, self.s.st);
            }
        }
    }

    fn begin(&mut self) {
        self.started = true;
        if std::mem::take(&mut self.page) {
            self.b.page_break();
        }
        if self.s.table {
            if !self.in_table {
                self.in_table = true;
                self.b.table_begin();
                self.b.row_begin();
            }
            if !self.b.in_table() {
                self.b.cell_begin(false, 1);
            }
            return;
        }
        if std::mem::take(&mut self.in_table) {
            self.b.table_end();
        }
        let kind = self.s.outline.map_or(Kind::Para, |o| Kind::Heading(o + 1));
        // 240 twips to an em at the usual 12 points.
        self.b.begin(Block {
            kind,
            align: self.s.align,
            level: (self.s.left / 60).clamp(0, 60) as u8,
            indent: (self.s.first / 30).clamp(-100, 100) as i8,
            gap: if self.s.before > 300 { (self.s.before / 60).min(14) as u8 } else { 0 },
            scale: self.s.st.scale,
            ..Block::default()
        });
    }

    fn par(&mut self) {
        self.flush();
        if self.s.dest == Dest::Body && !self.s.skip {
            if !self.started {
                self.b.add_gap(4);
            }
            self.b.end();
            self.started = false;
        }
    }

    fn char(&mut self, c: &str) {
        self.flush();
        self.text(c);
    }

    fn word(&mut self, w: &str, n: Option<i32>) {
        let on = n != Some(0);
        let v = n.unwrap_or(0);
        let flag = |s: &mut State, f: u16, on: bool| s.st.flags = if on { s.st.flags | f } else { s.st.flags & !f };
        self.flush();
        match w {
            "ansicpg" => self.cp = if v > 0 { v as u32 } else { 1252 },
            "mac" => self.cp = 10000,
            "fonttbl" => self.s.dest = Dest::Fonts,
            "stylesheet" => self.s.dest = Dest::Styles,
            "colortbl" | "listtable" | "listoverridetable" | "generator" | "revtbl" | "rsidtbl" | "themedata" | "colorschememapping" | "datastore" | "latentstyles" | "xmlnstbl" | "header"
            | "footer" | "headerl" | "headerr" | "headerf" | "footerl" | "footerr" | "footerf" | "nonshppict" | "operator" | "company" | "comment" | "doccomm" | "subject" | "keywords"
            | "listtext" | "pntext" | "objdata" | "fontemb" | "falt" | "panose" | "wgrffmtfilter" | "mmathPr" | "xe" | "tc" => self.s.skip = true,
            "title" => self.s.dest = Dest::Title,
            "author" => self.s.dest = Dest::Author,
            "info" => {}
            "pict" => {
                self.s.dest = Dest::Pict;
                self.pict.clear();
                (self.nibble, self.pict_ok) = (None, false);
            }
            "pngblip" | "jpegblip" => self.pict_ok = true,
            "fldinst" => {
                self.s.dest = Dest::FieldInst;
                self.field.clear();
            }
            "fldrslt" => {
                self.s.dest = Dest::Body;
                self.s.skip = false;
                let f = self.field.trim();
                if let Some(r) = f.strip_prefix("HYPERLINK") {
                    let local = r.contains("\\l");
                    let to = r.split('"').nth(1).unwrap_or("");
                    self.b.links.push(if local { format!("#{to}") } else { to.to_string() });
                    self.s.st.link = self.b.links.len() as u32 - 1;
                }
            }
            "bkmkstart" => {
                self.s.dest = Dest::Bookmark;
                self.field.clear();
            }
            "bkmkend" => self.s.skip = true,
            "f" => {
                self.s.font = v;
                if self.s.dest == Dest::Fonts {
                    self.font_name.clear();
                    self.fonts.insert(v, (0, false));
                }
            }
            "fcharset" if self.s.dest == Dest::Fonts => {
                self.fonts.entry(self.s.font).or_default().0 = charset(v);
            }
            "fmodern" if self.s.dest == Dest::Fonts => self.fonts.entry(self.s.font).or_default().1 = true,
            "s" => {
                if self.s.dest == Dest::Styles {
                    self.style = v;
                } else if let Some(h) = self.heads.get(&v) {
                    self.s.outline = Some(*h);
                }
            }
            "outlinelevel" => {
                let o = Some(v as u8).filter(|_| (0..9).contains(&v));
                if self.s.dest == Dest::Styles { self.style_outline = o } else { self.s.outline = o }
            }
            _ if self.s.dest == Dest::Styles => {}
            "par" | "sect" => self.par(),
            "line" => {
                if !self.started {
                    self.begin();
                }
                self.b.line_break();
            }
            "page" => {
                self.par();
                self.page = true;
            }
            "pagebb" => self.page = true,
            "pard" => {
                self.s.align = Align::Auto;
                (self.s.left, self.s.first, self.s.before, self.s.outline, self.s.table) = (0, 0, 0, None, false);
            }
            "plain" => {
                let link = self.s.st.link;
                self.s.st = Inline { link, ..Inline::default() };
                (self.s.upper, self.s.hidden, self.s.size) = (false, false, 24);
            }
            "b" => flag(&mut self.s, BOLD, on),
            "i" => flag(&mut self.s, ITALIC, on),
            "ul" => {
                let on = on && self.s.st.link == NONE;
                flag(&mut self.s, UNDER, on);
            }
            "ulnone" => flag(&mut self.s, UNDER, false),
            "strike" => flag(&mut self.s, STRIKE, on),
            "scaps" => flag(&mut self.s, SMALLCAPS, on),
            "caps" => self.s.upper = on,
            "v" => self.s.hidden = on,
            "super" => flag(&mut self.s, SUP, on),
            "sub" => flag(&mut self.s, SUB, on),
            "nosupersub" => flag(&mut self.s, SUP | SUB, false),
            "up" => flag(&mut self.s, SUP, v > 0),
            "dn" => flag(&mut self.s, SUB, v > 0),
            "fs" => {
                self.s.size = v;
                self.s.st.scale = (v as f32 / 24.0 * SCALE_ONE as f32).round().clamp(24.0, 255.0) as u8;
            }
            "qc" => self.s.align = Align::Center,
            "qr" => self.s.align = Align::Right,
            "ql" | "qj" => self.s.align = Align::Auto,
            "li" => self.s.left = v,
            "fi" => self.s.first = v,
            "sb" => self.s.before = v,
            "intbl" => self.s.table = true,
            "cell" => {
                if !self.started {
                    self.s.table = true;
                    self.begin();
                }
                self.b.cell_end();
                self.started = false;
            }
            "row" => {
                self.b.row_end();
                self.started = false;
                if self.in_table {
                    self.b.row_begin();
                }
            }
            "tab" => self.char(" "),
            "emdash" => self.char("\u{2014}"),
            "endash" => self.char("\u{2013}"),
            "lquote" => self.char("\u{2018}"),
            "rquote" => self.char("\u{2019}"),
            "ldblquote" => self.char("\u{201C}"),
            "rdblquote" => self.char("\u{201D}"),
            "bullet" => self.char("\u{2022}"),
            "emspace" | "enspace" | "qmspace" => self.char(" "),
            "uc" => self.s.uc = v.max(0) as usize,
            "u" => {
                let u = v as i16 as u16;
                match u {
                    0xD800..=0xDBFF => self.high = u,
                    _ => {
                        let pair = [std::mem::take(&mut self.high), u];
                        let t = if (0xDC00..0xE000).contains(&u) { String::from_utf16_lossy(&pair) } else { String::from_utf16_lossy(&pair[1..]) };
                        self.text(&t);
                    }
                }
            }
            _ => {}
        }
    }

    fn close(&mut self) {
        self.flush();
        let Some(p) = self.stack.pop() else { return };
        match self.s.dest {
            Dest::Pict if p.dest != Dest::Pict => {
                if self.pict_ok && !self.pict.is_empty() && !p.skip {
                    let k = format!("pict{}", self.pics.len());
                    self.pics.push(std::mem::take(&mut self.pict));
                    if !self.started {
                        self.begin();
                    }
                    self.b.image(k, Inline::default());
                }
            }
            Dest::Bookmark if p.dest != Dest::Bookmark => {
                let k = format!("#{}", self.field.trim());
                self.b.anchor(k);
                self.field.clear();
            }
            Dest::Fonts => {
                let n = std::mem::take(&mut self.font_name).to_lowercase();
                if n.contains("courier") || n.contains("mono") || n.contains("consolas") {
                    self.fonts.entry(self.s.font).or_default().1 = true;
                }
            }
            Dest::Styles => {
                let n = std::mem::take(&mut self.style_name).to_lowercase();
                let named = n.trim_end_matches(';').trim().strip_prefix("heading ").and_then(|v| v.parse::<u8>().ok()).map(|v| v.max(1) - 1);
                if let Some(o) = self.style_outline.take().or(named) {
                    self.heads.insert(self.style, o);
                }
            }
            _ => {}
        }
        self.s = p;
    }
}

pub fn load(d: &[u8]) -> Result<Doc> {
    let s = State {
        st: Inline::default(),
        size: 24,
        upper: false,
        hidden: false,
        skip: false,
        dest: Dest::Body,
        uc: 1,
        font: 0,
        align: Align::Auto,
        left: 0,
        first: 0,
        before: 0,
        outline: None,
        table: false,
    };
    let mut r = Reader {
        b: Builder::default(),
        s,
        stack: Vec::new(),
        cp: 1252,
        fonts: HashMap::new(),
        font_name: String::new(),
        heads: HashMap::new(),
        style: 0,
        style_name: String::new(),
        style_outline: None,
        bytes: Vec::new(),
        pics: Vec::new(),
        pict: Vec::new(),
        nibble: None,
        pict_ok: false,
        field: String::new(),
        title: String::new(),
        author: String::new(),
        base: HashMap::new(),
        in_table: false,
        started: false,
        page: false,
        high: 0,
    };
    let mut i = 0;
    // Characters to skip after \u, which are a fallback for old readers.
    let mut drop = 0usize;
    while i < d.len() {
        let c = d[i];
        i += 1;
        match c {
            b'{' => {
                r.flush();
                drop = 0;
                if r.stack.len() < 200 {
                    r.stack.push(r.s.clone());
                }
            }
            b'}' => {
                drop = 0;
                r.close();
            }
            b'\\' => {
                let Some(&k) = d.get(i) else { break };
                if k.is_ascii_alphabetic() {
                    let from = i;
                    while i < d.len() && d[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let w = std::str::from_utf8(&d[from..i]).unwrap_or("");
                    let from = i;
                    if d.get(i) == Some(&b'-') {
                        i += 1;
                    }
                    while i < d.len() && d[i].is_ascii_digit() {
                        i += 1;
                    }
                    let n = std::str::from_utf8(&d[from..i]).ok().and_then(|n| n.parse::<i32>().ok());
                    if d.get(i) == Some(&b' ') {
                        i += 1;
                    }
                    if w == "bin" {
                        let n = n.unwrap_or(0).max(0) as usize;
                        let e = (i + n).min(d.len());
                        if r.s.dest == Dest::Pict {
                            r.pict.extend_from_slice(&d[i..e]);
                        }
                        i = e;
                        continue;
                    }
                    r.word(w, n);
                    drop = if w == "u" { r.s.uc } else { 0 };
                } else {
                    i += 1;
                    match k {
                        b'\'' => {
                            let v = d.get(i..i + 2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                            i += 2;
                            if drop > 0 {
                                drop -= 1;
                            } else if let Some(v) = v {
                                r.bytes.push(v);
                            }
                        }
                        b'*' => {
                            // An optional destination: ignore unless it is one we know.
                            let known = [&b"\\shppict"[..], b"\\fldinst", b"\\bkmkstart"].iter().any(|k| d[i..].starts_with(k));
                            if !known {
                                r.flush();
                                r.s.skip = true;
                            }
                        }
                        b'~' => r.char("\u{A0}"),
                        b'_' => r.char("\u{2011}"),
                        b'-' => {}
                        b'\r' | b'\n' => r.par(),
                        c => r.bytes.push(c),
                    }
                }
            }
            b'\r' | b'\n' => {}
            _ if drop > 0 => drop -= 1,
            _ if r.s.dest == Dest::Pict => {
                if let Some(v) = (c as char).to_digit(16) {
                    match r.nibble.take() {
                        Some(h) => r.pict.push(h << 4 | v as u8),
                        None => r.nibble = Some(v as u8),
                    }
                }
            }
            c => r.bytes.push(c),
        }
    }
    r.flush();
    r.s.dest = Dest::Body;
    if r.in_table {
        r.b.table_end();
    }
    r.b.finish();
    if r.b.blocks.is_empty() {
        return Err(Error::Empty);
    }
    let mut a = Assembly::new("RTF", vec![r.b]);
    a.doc.title = r.title.trim().into();
    a.doc.author = r.author.trim().into();
    a.doc.cover = a.doc.blocks.iter().take(4).find(|b| b.kind == Kind::Image).map(|b| b.data);
    Ok(a.finish(Box::new(Pictures(r.pics))))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rtf_basics() {
        let s = br#"{\rtf1\ansi\ansicpg1252{\fonttbl{\f0\fswiss Arial;}{\f1\fmodern Courier New;}}{\stylesheet{\s1 heading 1;}}{\info{\title My Doc}{\author Me}}
{\*\generator Foo;}\pard\s1\b Head\b0\par\pard\fs24 Plain {\i ital} caf\'e9 \u8212? done\line next\par {\f1 code}\par
\trowd\pard\intbl A\cell B\cell\row \pard\intbl C\cell D\cell\row\pard After {\field{\*\fldinst HYPERLINK "http://x.y"}{\fldrslt link}}\par}"#;
        let d = load(s).unwrap();
        let l: Vec<_> = d.blocks.iter().map(|b| d.string(b.start, b.end)).collect();
        assert_eq!(l, ["Head", "Plain ital caf\u{e9} \u{2014} done\nnext", "code", "A\tB", "C\tD", "After link"]);
        assert_eq!(d.blocks[0].kind, Kind::Heading(1));
        assert_eq!((d.title.as_str(), d.author.as_str()), ("My Doc", "Me"));
        assert_eq!(d.links, [Link::Url("http://x.y".into())]);
        assert!(d.spans_of(2)[0].flags & MONO != 0);
    }
}
