//! Word (DOCX) and OpenDocument (ODT) files.

use super::epub::ZipImages;
use super::{Error, Result};
use crate::css::Decl;
use crate::doc::*;
use crate::enc;
use crate::html::resolve;
use crate::xml::{Lexer, Tok, attr_local, local, unescape};
use crate::zip::Zip;
use std::collections::HashMap;

/// Current formatting, folded from styles and direct properties.
fn inline(d: &Decl, link: u32) -> Inline {
    let mut f = 0;
    for (v, b) in [(d.bold, BOLD), (d.italic, ITALIC), (d.under, UNDER), (d.strike, STRIKE), (d.mono, MONO), (d.smallcaps, SMALLCAPS)] {
        if v == Some(true) {
            f |= b;
        }
    }
    match d.vert {
        Some(1) => f |= SUP,
        Some(2) => f |= SUB,
        _ => {}
    }
    // Underlined links are drawn as links.
    if link != NONE {
        f &= !UNDER;
    }
    Inline { flags: f, scale: scale(d), link }
}

fn scale(d: &Decl) -> u8 {
    (d.size.map_or(1.0, f32::abs) * SCALE_ONE as f32).round().clamp(24.0, 255.0) as u8
}

fn block(d: &Decl, kind: Kind) -> Block {
    let q = |v: Option<f32>, k: f32, lo: f32, hi: f32| (v.unwrap_or(0.0) * k).round().clamp(lo, hi);
    let top = q(d.top, 4.0, 0.0, 40.0) as u8;
    Block {
        kind,
        align: d.align.unwrap_or(Align::Auto),
        level: q(d.left, 4.0, 0.0, 60.0) as u8,
        indent: d.indent.map_or(INDENT_UNSET, |v| (v * 8.0).round().clamp(-100.0, 100.0) as i8),
        gap: if matches!(kind, Kind::Heading(_)) {
            top.max(4)
        } else if top > 6 {
            top - 2
        } else {
            0
        },
        scale: scale(d),
        flags: if d.rtl == Some(true) { F_RTL } else { 0 },
        ..Block::default()
    }
}

#[derive(Default, Clone)]
struct Style {
    decl: Decl,
    parent: String,
    outline: Option<u8>,
    num: Option<(String, usize)>,
}

fn chain(styles: &HashMap<String, Style>, name: &str) -> Style {
    let mut names = Vec::new();
    let mut n = name;
    while let Some(s) = styles.get(n) {
        if names.len() > 12 || names.contains(&s as &&Style) {
            break;
        }
        names.push(s);
        n = &s.parent;
    }
    let mut out = Style::default();
    for s in names.into_iter().rev() {
        out.decl.apply(&s.decl);
        out.outline = s.outline.or(out.outline);
        out.num = s.num.clone().or(out.num);
    }
    out
}

impl PartialEq for Style {
    fn eq(&self, o: &Style) -> bool {
        std::ptr::eq(self, o)
    }
}

fn val<'a>(attrs: &'a str) -> std::borrow::Cow<'a, str> {
    attr_local(attrs, "val").unwrap_or_default()
}

/// One WordprocessingML property element.
fn word_prop(d: &mut Decl, name: &str, attrs: &str, base: f32) {
    let on = || Some(!matches!(&*val(attrs), "0" | "false" | "none" | "off"));
    let twips = |k: &str| attr_local(attrs, k).and_then(|v| v.parse::<f32>().ok()).map(|v| v / 20.0 / (base / 2.0));
    match name {
        "b" => d.bold = on(),
        "i" => d.italic = on(),
        "u" => d.under = Some(!matches!(&*val(attrs), "none" | "")),
        "strike" | "dstrike" => d.strike = on(),
        "smallCaps" => d.smallcaps = on(),
        "caps" => d.upper = on(),
        "vanish" => d.hidden = on(),
        "rtl" | "bidi" => d.rtl = on(),
        "vertAlign" => {
            d.vert = Some(match &*val(attrs) {
                "superscript" => 1,
                "subscript" => 2,
                _ => 0,
            })
        }
        "sz" => d.size = val(attrs).parse::<f32>().ok().map(|v| -(v / base)),
        "rFonts" => d.mono = attr_local(attrs, "ascii").map(|f| f.contains("Courier") || f.contains("Mono") || f.contains("Consolas")),
        "jc" => {
            d.align = Some(match &*val(attrs) {
                "center" => Align::Center,
                "right" | "end" => Align::Right,
                _ => Align::Auto,
            })
        }
        "ind" => {
            // East Asian Word measures in hundredths of a character instead.
            let chars = |k: &str| attr_local(attrs, k).and_then(|v| v.parse::<f32>().ok()).filter(|v| *v != 0.0).map(|v| v / 100.0);
            d.left = chars("leftChars").or(twips("left")).or(twips("start")).or(d.left);
            d.indent = chars("firstLineChars").or(chars("hangingChars").map(|v| -v)).or(twips("firstLine")).or(twips("hanging").map(|v| -v)).or(d.indent);
        }
        "spacing" => d.top = attr_local(attrs, "beforeLines").and_then(|v| v.parse::<f32>().ok()).map(|v| v / 100.0).or(twips("before")).or(d.top),
        "pageBreakBefore" => d.breaks = on(),
        _ => {}
    }
}

#[derive(Default, Clone)]
struct Level {
    bullet: bool,
    text: String,
    fmt: String,
    start: i32,
    left: Option<f32>,
}

fn number(n: i32, fmt: &str) -> String {
    let letters = |a: u8| {
        let (mut n, mut s) = (n.max(1), String::new());
        while n > 0 {
            s.insert(0, (a + ((n - 1) % 26) as u8) as char);
            n = (n - 1) / 26;
        }
        s
    };
    let roman = || {
        let mut n = n.clamp(1, 3999);
        let mut s = String::new();
        for (v, r) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
            while n >= v {
                s += r;
                n -= v;
            }
        }
        s
    };
    match fmt {
        "lowerLetter" | "a" => letters(b'a'),
        "upperLetter" | "A" => letters(b'A'),
        "lowerRoman" | "i" => roman(),
        "upperRoman" | "I" => roman().to_uppercase(),
        _ => n.to_string(),
    }
}

fn relations(z: &Zip, part: &str) -> HashMap<String, (String, bool)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(raw) = z.read(&format!("{dir}/_rels/{file}.rels")) else { return HashMap::new() };
    let x = enc::decode(raw);
    Lexer::new(&x)
        .filter_map(|t| match t {
            Tok::Open { name, attrs, .. } if local(name) == "Relationship" => {
                let ext = attr_local(attrs, "TargetMode").is_some_and(|m| m == "External");
                let t = attr_local(attrs, "Target")?;
                Some((attr_local(attrs, "Id")?.into_owned(), (if ext { t.into_owned() } else { resolve(part, &t) }, ext)))
            }
            _ => None,
        })
        .collect()
}

fn core_props(z: &Zip, file: &str) -> (String, String) {
    let Some(x) = z.read(file).map(enc::decode) else { return Default::default() };
    let mut lx = Lexer::new(&x);
    let (mut t, mut a) = (String::new(), String::new());
    while let Some(k) = lx.next() {
        if let Tok::Open { name, empty: false, .. } = k {
            match local(name) {
                "title" => t = lx.text_of(name).trim().into(),
                "creator" | "initial-creator" if a.is_empty() => a = lx.text_of(name).trim().into(),
                _ => {}
            }
        }
    }
    (t, a)
}

struct Word<'a> {
    styles: HashMap<String, Style>,
    base: f32,
    rels: HashMap<String, (String, bool)>,
    levels: HashMap<String, Vec<Level>>,
    counters: HashMap<String, Vec<i32>>,
    notes: Vec<String>,
    b: &'a mut Builder,
}

impl Word<'_> {
    fn run(&mut self, x: &str, part: &str) {
        let mut lx = Lexer::new(x);
        let mut para = Decl::default();
        let mut run = Decl::default();
        let (mut in_ppr, mut in_rpr) = (false, false);
        let mut link = NONE;
        let mut outline: Option<u8> = None;
        let mut num: Option<(String, usize)> = None;
        let mut started = false;
        let mut depth = 0;
        let mut skip_text = false;
        while let Some(t) = lx.next() {
            match t {
                Tok::Open { name, attrs, empty } => match local(name) {
                    "p" if name.starts_with("w:") || !name.contains(':') => {
                        self.b.end();
                        (para, run) = (chain(&self.styles, "").decl, Decl::default());
                        (outline, num, started) = (None, None, false);
                    }
                    "pPr" => in_ppr = !empty,
                    "rPr" => {
                        in_rpr = !empty;
                        if !in_ppr {
                            run = Decl::default();
                        }
                    }
                    "pStyle" => {
                        let s = chain(&self.styles, &val(attrs));
                        para.apply(&s.decl);
                        outline = s.outline;
                        num = s.num;
                    }
                    "rStyle" if in_rpr && !in_ppr => run.apply(&chain(&self.styles, &val(attrs)).decl),
                    "outlineLvl" if in_ppr => outline = val(attrs).parse().ok().filter(|v| *v < 9),
                    "ilvl" if in_ppr => num.get_or_insert_default().1 = val(attrs).parse().unwrap_or(0),
                    "numId" if in_ppr => num.get_or_insert_default().0 = val(attrs).into_owned(),
                    n if in_ppr && !in_rpr => word_prop(&mut para, n, attrs, self.base),
                    n if in_rpr && !in_ppr => word_prop(&mut run, n, attrs, self.base),
                    _ if in_ppr || in_rpr => {}
                    "r" => run = Decl::default(),
                    "t" if !empty => {
                        let text = lx.raw_until_close(name);
                        let mut d = para;
                        d.apply(&run);
                        if d.hidden == Some(true) || skip_text {
                            continue;
                        }
                        if !started && !self.b.in_table() {
                            self.begin(&para, outline, num.take());
                        }
                        started = true;
                        let s = unescape(text);
                        let s = if d.upper == Some(true) { s.to_uppercase().into() } else { s };
                        self.b.push(&s, inline(&d, link));
                    }
                    "tab" => self.b.push(" ", Inline::default()),
                    "br" | "cr" => {
                        if attr_local(attrs, "type").is_some_and(|t| t == "page") {
                            self.b.page_break();
                            started = false;
                        } else {
                            self.b.line_break();
                        }
                    }
                    "noBreakHyphen" => self.b.push("\u{2011}", Inline::default()),
                    "hyperlink" => {
                        let to = attr_local(attrs, "anchor").map(|a| format!("#{a}")).or_else(|| self.rels.get(&*attr_local(attrs, "id")?).map(|r| r.0.clone()));
                        link = to.map_or(NONE, |t| {
                            self.b.links.push(t);
                            self.b.links.len() as u32 - 1
                        });
                    }
                    "bookmarkStart" => {
                        if let Some(n) = attr_local(attrs, "name") {
                            self.b.anchor(format!("#{n}"));
                        }
                    }
                    "footnoteReference" | "endnoteReference" => {
                        if let Some(i) = attr_local(attrs, "id") {
                            let key = format!("#{}{i}", if name.contains("foot") { "fn" } else { "en" });
                            self.notes.push(key.clone());
                            self.b.links.push(key);
                            let l = self.b.links.len() as u32 - 1;
                            self.b.push(&self.notes.len().to_string(), Inline { flags: SUP, scale: scale(&para), link: l });
                        }
                    }
                    "footnote" | "endnote" => {
                        self.b.end();
                        // Negative and typed notes are separators, not text.
                        skip_text = attr_local(attrs, "type").is_some();
                        let key = format!("#{}{}", if name.contains("foot") { "fn" } else { "en" }, attr_local(attrs, "id").unwrap_or_default());
                        self.b.anchor(key.clone());
                        if let Some(n) = self.notes.iter().position(|k| *k == key) {
                            self.b.begin(Block { indent: 0, ..Block::default() });
                            self.b.push(&format!("{}. ", n + 1), Inline { flags: BOLD, ..Inline::default() });
                            started = true;
                        }
                    }
                    "blip" | "imagedata" => {
                        let id = attr_local(attrs, "embed").or_else(|| attr_local(attrs, "id"));
                        if let Some((k, false)) = id.and_then(|i| self.rels.get(&*i).cloned()) {
                            if !started && !self.b.in_table() {
                                self.begin(&para, outline, num.take());
                                started = true;
                            }
                            self.b.image(k, Inline::default());
                        }
                    }
                    // The same drawing again for older versions of Word.
                    "Fallback" if !empty => lx.skip_element(name),
                    "del" | "instrText" | "delText" if !empty => lx.skip_element(name),
                    "tbl" => {
                        depth += 1;
                        if depth == 1 {
                            self.b.table_begin();
                        }
                    }
                    "tr" if depth == 1 => self.b.row_begin(),
                    "tc" if depth == 1 => self.b.cell_begin(false, 1),
                    _ => {}
                },
                Tok::Close(n) => match local(n) {
                    "pPr" => in_ppr = false,
                    "rPr" => in_rpr = false,
                    "p" => self.b.end(),
                    "hyperlink" => link = NONE,
                    "tc" if depth == 1 => self.b.cell_end(),
                    "tr" if depth == 1 => self.b.row_end(),
                    "tbl" => {
                        if depth == 1 {
                            self.b.table_end();
                        }
                        depth = (depth - 1).max(0);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        let _ = part;
        self.b.finish();
    }

    fn begin(&mut self, d: &Decl, outline: Option<u8>, num: Option<(String, usize)>) {
        if d.breaks == Some(true) {
            self.b.page_break();
        }
        let kind = outline.map_or(Kind::Para, |o| Kind::Heading(o + 1));
        let mut bl = block(d, kind);
        if let Some((id, lvl)) = num
            && let Some(levels) = self.levels.get(&id)
            && let Some(l) = levels.get(lvl)
        {
            let c = self.counters.entry(id).or_insert_with(|| levels.iter().map(|l| l.start - 1).collect());
            c[lvl] += 1;
            for (k, v) in c.iter_mut().enumerate().skip(lvl + 1) {
                *v = levels[k].start - 1;
            }
            let mark = if l.bullet {
                "\u{2022}".to_string()
            } else {
                // Text such as "%1.%2." refers to the counters of the levels above.
                let mut s = l.text.clone();
                for (k, n) in c.iter().enumerate() {
                    s = s.replace(&format!("%{}", k + 1), &number((*n).max(levels[k].start), &levels[k].fmt));
                }
                s
            };
            if kind == Kind::Para {
                self.b.markers.push(mark.into());
                bl.data = self.b.markers.len() as u32 - 1;
                bl.level = (d.left.or(l.left).unwrap_or((lvl + 1) as f32 * 1.75) * 4.0).clamp(6.0, 60.0) as u8;
                bl.indent = 0;
            }
        }
        self.b.begin(bl);
    }
}

pub fn docx(z: Zip) -> Result<Doc> {
    let part = "word/document.xml";
    let x = enc::decode(z.read(part).ok_or(Error::Damaged("the document inside is missing"))?);

    let mut styles: HashMap<String, Style> = HashMap::new();
    let mut base = 22.0;
    if let Some(s) = z.read("word/styles.xml").map(enc::decode) {
        let mut cur = String::new();
        let mut defaults = false;
        for t in Lexer::new(&s) {
            match t {
                Tok::Open { name, attrs, .. } => match local(name) {
                    "docDefaults" => defaults = true,
                    "sz" if defaults => base = val(attrs).parse().unwrap_or(22.0),
                    "style" => {
                        cur = attr_local(attrs, "styleId").unwrap_or_default().into_owned();
                        // The default paragraph style applies to paragraphs without one.
                        let default = attr_local(attrs, "default").is_some_and(|d| d == "1" || d == "true") && attr_local(attrs, "type").is_some_and(|t| t == "paragraph");
                        styles.insert(cur.clone(), Style::default());
                        if default {
                            styles.insert(String::new(), Style { parent: cur.clone(), ..Style::default() });
                        }
                    }
                    n if !cur.is_empty() => {
                        let s = styles.get_mut(&cur).unwrap();
                        match n {
                            "basedOn" => s.parent = val(attrs).into_owned(),
                            "outlineLvl" => s.outline = val(attrs).parse().ok().filter(|v| *v < 9),
                            "name" => {
                                let n = val(attrs).to_lowercase();
                                if let Some(k) = n.strip_prefix("heading ").and_then(|k| k.parse::<u8>().ok()) {
                                    s.outline = Some(k.max(1) - 1);
                                } else if n == "title" {
                                    s.outline = Some(0);
                                }
                            }
                            "numId" => s.num.get_or_insert_default().0 = val(attrs).into_owned(),
                            "ilvl" => s.num.get_or_insert_default().1 = val(attrs).parse().unwrap_or(0),
                            n => word_prop(&mut s.decl, n, attrs, base),
                        }
                    }
                    _ => {}
                },
                Tok::Close(n) if local(n) == "docDefaults" => defaults = false,
                Tok::Close(n) if local(n) == "style" => cur.clear(),
                _ => {}
            }
        }
    }

    let mut abs: HashMap<String, Vec<Level>> = HashMap::new();
    let mut levels: HashMap<String, Vec<Level>> = HashMap::new();
    if let Some(s) = z.read("word/numbering.xml").map(enc::decode) {
        let (mut a, mut n) = (String::new(), String::new());
        for t in Lexer::new(&s) {
            let Tok::Open { name, attrs, .. } = t else { continue };
            match local(name) {
                "abstractNum" => {
                    a = attr_local(attrs, "abstractNumId").unwrap_or_default().into_owned();
                    abs.insert(a.clone(), Vec::new());
                }
                "lvl" if n.is_empty() => abs.entry(a.clone()).or_default().push(Level { start: 1, ..Level::default() }),
                "num" => n = attr_local(attrs, "numId").unwrap_or_default().into_owned(),
                "abstractNumId" if !n.is_empty() => {
                    if let Some(l) = abs.get(&*val(attrs)) {
                        levels.insert(n.clone(), l.clone());
                    }
                }
                k if n.is_empty() => {
                    if let Some(l) = abs.get_mut(&a).and_then(|l| l.last_mut()) {
                        match k {
                            "start" => l.start = val(attrs).parse().unwrap_or(1),
                            "numFmt" => {
                                l.fmt = val(attrs).into_owned();
                                l.bullet = l.fmt == "bullet";
                            }
                            "lvlText" => l.text = val(attrs).into_owned(),
                            "ind" => l.left = attr_local(attrs, "left").and_then(|v| v.parse::<f32>().ok()).map(|v| v / 20.0 / (base / 2.0)),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut b = Builder::default();
    let mut w = Word { styles, base, rels: relations(&z, part), levels, counters: HashMap::new(), notes: Vec::new(), b: &mut b };
    w.run(&x, part);
    if !w.notes.is_empty() {
        w.b.page_break();
        for f in ["word/footnotes.xml", "word/endnotes.xml"] {
            if let Some(x) = z.read(f).map(enc::decode) {
                w.rels = relations(&z, f);
                w.run(&x, f);
            }
        }
    }
    let mut a = Assembly::new("Word", vec![b]);
    (a.doc.title, a.doc.author) = core_props(&z, "docProps/core.xml");
    let keys = std::mem::take(&mut a.image_keys);
    a.doc.cover = a.doc.blocks.iter().take(4).find(|b| b.kind == Kind::Image).map(|b| b.data);
    Ok(a.finish(Box::new(ZipImages { zip: z, keys })))
}

fn odf_styles(x: &str, out: &mut HashMap<String, Style>, lists: &mut HashMap<String, Vec<Level>>) {
    let mut cur = String::new();
    let mut list = String::new();
    for t in Lexer::new(x) {
        let Tok::Open { name, attrs, .. } = t else { continue };
        let get = |k: &str| attr_local(attrs, k);
        let em = |k: &str| {
            let v = get(k)?;
            let n = v.find(|c: char| c.is_ascii_alphabetic() || c == '%')?;
            let x: f32 = v[..n].parse().ok()?;
            Some(match &v[n..] {
                "cm" => x * 2.36,
                "mm" => x * 0.236,
                "in" => x * 6.0,
                "pt" => x / 12.0,
                _ => return None,
            })
        };
        match local(name) {
            "body" => break,
            "style" | "default-style" => {
                let fam = get("family").unwrap_or_default();
                cur = format!("{fam}/{}", get("name").unwrap_or_default());
                let parent = get("parent-style-name").map_or(String::new(), |p| format!("{fam}/{p}"));
                let outline = get("default-outline-level").and_then(|l| l.parse::<u8>().ok()).filter(|l| *l > 0).map(|l| l - 1);
                out.insert(cur.clone(), Style { parent: if parent.is_empty() && !cur.ends_with('/') { format!("{fam}/") } else { parent }, outline, ..Style::default() });
            }
            "list-style" => {
                list = get("name").unwrap_or_default().into_owned();
                lists.insert(list.clone(), Vec::new());
            }
            "list-level-style-bullet" | "list-level-style-number" if !list.is_empty() => {
                let bullet = name.ends_with("bullet");
                lists.get_mut(&list).unwrap().push(Level {
                    bullet,
                    fmt: get("num-format").unwrap_or_default().into_owned(),
                    text: get("num-suffix").unwrap_or(".".into()).into_owned(),
                    start: get("start-value").and_then(|v| v.parse().ok()).unwrap_or(1),
                    left: None,
                });
            }
            "text-properties" => {
                if let Some(s) = out.get_mut(&cur) {
                    let d = &mut s.decl;
                    d.bold = get("font-weight").map(|w| w == "bold" || w.parse::<u32>().is_ok_and(|w| w >= 600)).or(d.bold);
                    d.italic = get("font-style").map(|w| w != "normal").or(d.italic);
                    d.under = get("text-underline-style").map(|w| w != "none").or(d.under);
                    d.strike = get("text-line-through-style").map(|w| w != "none").or(d.strike);
                    d.smallcaps = get("font-variant").map(|w| w == "small-caps").or(d.smallcaps);
                    d.size = get("font-size").and_then(|v| match v.strip_suffix("pt") {
                        Some(p) => p.parse::<f32>().ok().map(|p| -p / 12.0),
                        None => v.strip_suffix('%')?.parse::<f32>().ok().map(|p| p / 100.0),
                    });
                    d.vert = get("text-position").map(|p| {
                        if p.starts_with("super") || p.starts_with(|c: char| c.is_ascii_digit() && c != '0') {
                            1
                        } else if p.starts_with("sub") || p.starts_with('-') {
                            2
                        } else {
                            0
                        }
                    });
                }
            }
            "paragraph-properties" => {
                if let Some(s) = out.get_mut(&cur) {
                    let d = &mut s.decl;
                    d.align = get("text-align").map(|a| match &*a {
                        "center" => Align::Center,
                        "end" | "right" => Align::Right,
                        _ => Align::Auto,
                    });
                    d.left = em("margin-left");
                    d.indent = em("text-indent");
                    d.top = em("margin-top");
                    d.breaks = get("break-before").map(|b| b == "page");
                    d.rtl = get("writing-mode").map(|w| w == "rl-tb");
                }
            }
            _ => {}
        }
    }
}

pub fn odt(z: Zip) -> Result<Doc> {
    let x = enc::decode(z.read("content.xml").ok_or(Error::Damaged("the document inside is missing"))?);
    if z.read("META-INF/manifest.xml").is_some_and(|m| memchr::memmem::find(&m, b"encryption-data").is_some()) {
        return Err(Error::Drm("password"));
    }
    let (mut styles, mut lists) = (HashMap::new(), HashMap::new());
    if let Some(s) = z.read("styles.xml").map(enc::decode) {
        odf_styles(&s, &mut styles, &mut lists);
    }
    odf_styles(&x, &mut styles, &mut lists);
    let mut b = Builder::default();
    let mut lx = Lexer::new(&x);
    let mut stack: Vec<(&str, Decl, u32)> = Vec::new();
    let mut list: Vec<(String, i32)> = Vec::new();
    let mut marker: Option<Box<str>> = None;
    let mut notes: Vec<(String, String)> = Vec::new();
    let (mut depth, mut body) = (0, false);
    // Sub-documents such as footnote bodies are converted after the main text.
    while let Some(t) = lx.next() {
        match t {
            Tok::Open { name, attrs, empty } => {
                let get = |k: &str| attr_local(attrs, k);
                let (mut d, mut link) = stack.last().map_or((Decl::default(), NONE), |s| (s.1, s.2));
                let n = local(name);
                match n {
                    "body" => body = true,
                    _ if !body => continue,
                    "p" | "h" => {
                        b.end();
                        let s = chain(&styles, &format!("paragraph/{}", get("style-name").unwrap_or_default()));
                        d = s.decl;
                        let lvl = if n == "h" { get("outline-level").and_then(|l| l.parse::<u8>().ok()).or(Some(1)) } else { s.outline.map(|o| o + 1) };
                        if d.breaks == Some(true) {
                            b.page_break();
                        }
                        let mut bl = block(&d, lvl.map_or(Kind::Para, Kind::Heading));
                        if !list.is_empty() && bl.kind == Kind::Para {
                            bl.level = bl.level.max((list.len() * 7) as u8);
                            bl.indent = 0;
                            if let Some(m) = marker.take() {
                                b.markers.push(m);
                                bl.data = b.markers.len() as u32 - 1;
                            }
                        }
                        b.begin(bl);
                    }
                    "span" => d.apply(&chain(&styles, &format!("text/{}", get("style-name").unwrap_or_default())).decl),
                    "a" => {
                        if let Some(h) = get("href") {
                            b.links.push(h.trim_end_matches("|outline").to_string());
                            link = b.links.len() as u32 - 1;
                        }
                    }
                    "s" => b.push_raw(&" ".repeat(get("c").and_then(|c| c.parse().ok()).unwrap_or(1).min(40)), inline(&d, link)),
                    "tab" => b.push(" ", inline(&d, link)),
                    "line-break" => b.line_break(),
                    "soft-page-break" => {}
                    "bookmark" | "bookmark-start" | "reference-mark-start" => {
                        if let Some(n) = get("name") {
                            b.anchor(format!("#{n}"));
                        }
                    }
                    "list" => {
                        let s = get("style-name").map(|s| s.into_owned()).or_else(|| list.last().map(|l| l.0.clone())).unwrap_or_default();
                        let start = lists.get(&s).and_then(|l| l.get(list.len())).map_or(1, |l| l.start);
                        list.push((s, start));
                    }
                    "list-item" => {
                        let lv = list.len().saturating_sub(1);
                        if let Some(l) = list.last_mut() {
                            let lvl = lists.get(&l.0).and_then(|v| v.get(lv));
                            marker = Some(match lvl {
                                Some(v) if !v.bullet => format!("{}{}", number(l.1, &v.fmt), v.text).into(),
                                _ => "\u{2022}".into(),
                            });
                            l.1 += 1;
                        }
                    }
                    "image" => {
                        if let Some(h) = get("href") {
                            b.image(resolve("content.xml", &h), Inline::default());
                        }
                    }
                    "note" if !empty => {
                        let id = format!("#note{}", notes.len());
                        let from = lx.pos;
                        lx.skip_element(name);
                        notes.push((id.clone(), x[from..lx.pos].to_string()));
                        b.links.push(id);
                        let l = b.links.len() as u32 - 1;
                        b.push(&notes.len().to_string(), Inline { flags: SUP, scale: scale(&d), link: l });
                        continue;
                    }
                    "annotation" | "tracked-changes" | "sequence-decls" | "desc" | "title" if !empty => {
                        lx.skip_element(name);
                        continue;
                    }
                    "table" => {
                        depth += 1;
                        if depth == 1 {
                            b.table_begin();
                        }
                    }
                    "table-row" if depth == 1 => b.row_begin(),
                    "table-cell" if depth == 1 => {
                        b.cell_begin(false, get("number-columns-spanned").and_then(|c| c.parse().ok()).unwrap_or(1));
                        if empty {
                            b.cell_end();
                        }
                    }
                    _ => {}
                }
                if !empty {
                    stack.push((n, d, link));
                }
            }
            Tok::Close(n) => {
                let n = local(n);
                if let Some(i) = stack.iter().rposition(|s| s.0 == n) {
                    stack.truncate(i);
                }
                match n {
                    "p" | "h" => b.end(),
                    "list" => {
                        list.pop();
                    }
                    "table-cell" if depth == 1 => b.cell_end(),
                    "table-row" if depth == 1 => b.row_end(),
                    "table" => {
                        if depth == 1 {
                            b.table_end();
                        }
                        depth = (depth - 1).max(0);
                    }
                    _ => {}
                }
            }
            Tok::Text(t) if body && stack.iter().any(|s| matches!(s.0, "p" | "h")) => {
                let (d, l) = stack.last().map(|s| (s.1, s.2)).unwrap();
                if d.hidden != Some(true) {
                    b.push(&unescape(t), inline(&d, l));
                }
            }
            _ => {}
        }
    }
    if !notes.is_empty() {
        b.page_break();
        for (i, (id, x)) in notes.iter().enumerate() {
            b.end();
            b.anchor(id.clone());
            b.begin(Block { indent: 0, ..Block::default() });
            b.push(&format!("{}. ", i + 1), Inline { flags: BOLD, ..Inline::default() });
            let mut lx = Lexer::new(x);
            while let Some(t) = lx.next() {
                match t {
                    Tok::Open { name, empty: false, .. } if local(name) == "note-citation" => lx.skip_element(name),
                    Tok::Text(t) => b.push(&unescape(t), Inline::default()),
                    Tok::Close(n) if local(n) == "p" => b.push(" ", Inline::default()),
                    _ => {}
                }
            }
        }
    }
    b.finish();
    let mut a = Assembly::new("OpenDocument", vec![b]);
    (a.doc.title, a.doc.author) = core_props(&z, "meta.xml");
    let keys = std::mem::take(&mut a.image_keys);
    a.doc.cover = a.doc.blocks.iter().take(4).find(|b| b.kind == Kind::Image).map(|b| b.data);
    Ok(a.finish(Box::new(ZipImages { zip: z, keys })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_numbers() {
        assert_eq!(number(4, "decimal"), "4");
        assert_eq!(number(28, "lowerLetter"), "ab");
        assert_eq!(number(1994, "upperRoman"), "MCMXCIV");
    }
}
