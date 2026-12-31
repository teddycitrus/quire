//! Converts HTML-like markup into blocks. Also handles FictionBook, whose tags map
//! closely onto HTML ones.

use crate::css::{Decl, Node, Sheet, declarations};
use crate::doc::*;
use crate::xml::{Attrs, Lexer, Tok, attr, attr_local, local, unescape};
use std::sync::Arc;

pub struct Context<'a> {
    /// Path of this file inside the book. Links and images resolve against it.
    pub base: &'a str,
    pub sheets: &'a [Arc<Sheet>],
    /// Byte offsets in the source that something links to (MOBI). Must be sorted.
    pub offsets: &'a [u32],
    pub fb2: bool,
    /// Old Kindle markup, which puts the indent in `width` and the space above in `height`.
    pub mobi: bool,
    /// Whether a picture exists. Missing ones are replaced by their description.
    pub has: Option<&'a (dyn Fn(&str) -> bool + Sync)>,
}

impl<'a> Context<'a> {
    pub fn plain(base: &'a str) -> Self {
        Context { base, sheets: &[], offsets: &[], fb2: false, mobi: false, has: None }
    }
}

/// Resolve a relative reference inside a book to a normalized path plus fragment.
pub fn resolve(base: &str, href: &str) -> String {
    let href = href.trim();
    if is_external(href) || href.starts_with("data:") {
        return href.to_string();
    }
    let (path, frag) = href.split_once('#').map_or((href, None), |(p, f)| (p, Some(f)));
    let mut out = if path.is_empty() {
        base.to_string()
    } else {
        let path = percent(path);
        let mut segs: Vec<&str> = if path.starts_with('/') { Vec::new() } else { base.rsplit_once('/').map_or(Vec::new(), |(d, _)| d.split('/').collect()) };
        for s in path.split('/') {
            match s {
                "" | "." => {}
                ".." => {
                    segs.pop();
                }
                s => segs.push(s),
            }
        }
        segs.join("/")
    };
    if let Some(f) = frag
        && !f.is_empty()
    {
        out.push('#');
        out.push_str(&percent(f));
    }
    out
}

pub fn percent(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Clone, Copy)]
struct Style {
    flags: u16,
    scale: f32,
    link: u32,
    align: Align,
    pre: u8,
    level: f32,
    indent: Option<f32>,
    upper: bool,
    hidden: bool,
    quote: bool,
    rtl: bool,
    no_marker: bool,
}

struct Elem<'a> {
    tag: &'a str,
    class: &'a str,
    id: &'a str,
    first: bool,
    prev_tag: &'a str,
    prev_class: &'a str,
    /// Last child seen so far, for sibling selectors.
    last_tag: &'a str,
    last_class: &'a str,
    st: Style,
    block: bool,
    bottom: u8,
    /// Ordered list counter, or -1 for bullets.
    counter: i32,
}

/// Tag names in lower case without allocating for the usual all-lowercase markup.
fn canonical(name: &str) -> &'static str {
    const TAGS: &[&str] = &[
        "a",
        "abbr",
        "address",
        "article",
        "aside",
        "b",
        "big",
        "blockquote",
        "body",
        "br",
        "caption",
        "center",
        "cite",
        "code",
        "dd",
        "del",
        "details",
        "dfn",
        "div",
        "dl",
        "dt",
        "em",
        "figcaption",
        "figure",
        "font",
        "footer",
        "form",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "head",
        "header",
        "hr",
        "html",
        "i",
        "image",
        "img",
        "ins",
        "kbd",
        "li",
        "link",
        "main",
        "mark",
        "math",
        "nav",
        "ol",
        "option",
        "p",
        "pagebreak",
        "pre",
        "q",
        "rp",
        "rt",
        "ruby",
        "s",
        "samp",
        "script",
        "section",
        "select",
        "small",
        "span",
        "strike",
        "strong",
        "style",
        "sub",
        "summary",
        "sup",
        "svg",
        "table",
        "tbody",
        "td",
        "template",
        "textarea",
        "tfoot",
        "th",
        "thead",
        "title",
        "tr",
        "tt",
        "u",
        "ul",
        "var",
        "video",
        "audio",
        "wbr",
        "object",
        "iframe",
        "noscript",
        "guide",
        "metadata",
        // FictionBook
        "emphasis",
        "strikethrough",
        "empty-line",
        "v",
        "subtitle",
        "epigraph",
        "annotation",
        "text-author",
        "poem",
        "stanza",
        "binary",
        "description",
        "date",
    ];
    static INDEX: std::sync::OnceLock<crate::hash::Set<&'static str>> = std::sync::OnceLock::new();
    let ix = INDEX.get_or_init(|| TAGS.iter().copied().collect());
    let n = local(name);
    if let Some(t) = ix.get(n) {
        return t;
    }
    if n.bytes().any(|c| c.is_ascii_uppercase()) { ix.get(n.to_ascii_lowercase().as_str()).copied().unwrap_or("") } else { "" }
}

fn is_block(t: &str) -> bool {
    matches!(
        t,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "ul"
            | "ol"
            | "li"
            | "dl"
            | "dt"
            | "dd"
            | "pre"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "nav"
            | "figure"
            | "figcaption"
            | "center"
            | "address"
            | "body"
            | "html"
            | "main"
            | "form"
            | "details"
            | "summary"
            | "caption"
            | "table"
            | "hr"
            | "v"
            | "subtitle"
            | "epigraph"
            | "annotation"
            | "text-author"
            | "poem"
            | "stanza"
            | "option"
            | "title"
    )
}

fn quarter(v: f32) -> u8 {
    (v * 4.0).round().clamp(0.0, 40.0) as u8
}

fn scale8(v: f32) -> u8 {
    (v * SCALE_ONE as f32).round().clamp(24.0, 255.0) as u8
}

pub fn parse(src: &str, cx: &Context, b: &mut Builder) {
    // One allocation instead of a dozen doublings.
    b.text.reserve(src.len() * 7 / 8);
    let mut lx = Lexer::new(src);
    let mut own = Sheet::default();
    let mut stack: Vec<Elem> = Vec::with_capacity(32);
    let root = Style { flags: 0, scale: 1.0, link: NONE, align: Align::Auto, pre: 0, level: 0.0, indent: None, upper: false, hidden: false, quote: false, rtl: false, no_marker: false };
    let mut off = cx.offsets.iter().copied().peekable();
    let mut found: Vec<(u32, u32, Decl)> = Vec::new();
    let mut in_table = 0;
    let mut marker: Option<Box<str>> = None;
    let mut sections = 0usize;
    // Set when the current block has to be re-described before more text arrives, for
    // example after a nested block closed.
    let mut stale = true;
    b.anchor(cx.base.to_string());

    macro_rules! ensure_block {
        () => {
            if stale || !b.is_open() {
                stale = false;
                if !b.in_table() {
                    let shape = describe(&stack, &root, b, &mut marker);
                    b.begin(shape);
                }
            }
        };
    }

    loop {
        let at = lx.pos as u32;
        while off.next_if(|o| *o <= at).map(|o| b.anchor(format!("@{o}"))).is_some() {}
        let Some(tok) = lx.next() else { break };
        match tok {
            Tok::Text(t) => {
                let st = stack.last().map_or(root, |e| e.st);
                if st.hidden {
                    continue;
                }
                let t = unescape(t);
                if t.bytes().any(|c| !c.is_ascii_whitespace()) {
                    ensure_block!();
                } else if stale || !b.is_open() {
                    continue;
                }
                put(b, &t, &st);
            }
            Tok::CData(t) => {
                let st = stack.last().map_or(root, |e| e.st);
                if !st.hidden && !t.trim().is_empty() {
                    ensure_block!();
                    b.push(t, inline(&st));
                }
            }
            Tok::Close(name) => {
                let tag = canonical(name);
                if tag.is_empty() && !cx.fb2 {
                    continue;
                }
                let Some(i) = stack.iter().rposition(|e| e.tag == tag) else {
                    if tag == "p" {
                        b.end();
                    }
                    continue;
                };
                // A stray close tag must not escape the table cell it sits in.
                if stack[i..].iter().skip(1).any(|e| matches!(e.tag, "td" | "th" | "table")) && !matches!(tag, "table" | "tr" | "td" | "th" | "tbody" | "body" | "html") {
                    continue;
                }
                while stack.len() > i {
                    let e = stack.pop().unwrap();
                    close(&e, b, &mut in_table, &mut sections, cx.fb2);
                    if e.block {
                        stale = true;
                    }
                }
            }
            Tok::Open { name, attrs, empty } => {
                let tag = canonical(name);
                match tag {
                    "style" if !empty => {
                        let css = lx.raw_until_close("style");
                        own.parse(css);
                        continue;
                    }
                    "script" | "template" | "metadata" | "math" | "iframe" | "audio" | "video" | "select" | "textarea" if !empty => {
                        // Alternative text is the best that can be done for formulas.
                        if tag == "math"
                            && let Some(alt) = attr(attrs, "alttext").filter(|a| !a.is_empty())
                        {
                            ensure_block!();
                            b.push(&alt, inline(&stack.last().map_or(root, |e| e.st)));
                        } else if tag == "math" {
                            let t = lx.text_of("math");
                            ensure_block!();
                            b.push(&t, inline(&stack.last().map_or(root, |e| e.st)));
                            continue;
                        }
                        lx.skip_element(name);
                        continue;
                    }
                    "head" if !empty => {
                        // Only the title and inline styles matter here.
                        while let Some(t) = lx.next() {
                            match t {
                                Tok::Open { name, empty: false, .. } if name.eq_ignore_ascii_case("title") => {
                                    let t = lx.text_of("title");
                                    if b.title.is_empty() {
                                        b.title = t.split_whitespace().collect::<Vec<_>>().join(" ");
                                    }
                                }
                                Tok::Open { name, empty: false, .. } if name.eq_ignore_ascii_case("style") => own.parse(lx.raw_until_close("style")),
                                Tok::Open { name, empty: false, .. } if name.eq_ignore_ascii_case("script") => {
                                    lx.raw_until_close("script");
                                }
                                Tok::Close(n) if n.eq_ignore_ascii_case("head") => break,
                                // Missing </head>.
                                Tok::Open { name, attrs, .. } if name.eq_ignore_ascii_case("body") => {
                                    lx.pos = attrs.as_ptr() as usize - src.as_ptr() as usize - name.len() - 1;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        continue;
                    }
                    "binary" | "description" if cx.fb2 => {
                        lx.skip_element(name);
                        continue;
                    }
                    "title" if !cx.fb2 => {
                        lx.skip_element(name);
                        continue;
                    }
                    "guide" | "link" | "wbr" => continue,
                    "pagebreak" => {
                        b.page_break();
                        stale = true;
                        continue;
                    }
                    _ => {}
                }
                let parent = stack.last().map_or(root, |e| e.st);

                // Implied end tags.
                let closes: &[&str] = match tag {
                    "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "table" | "blockquote" | "pre" | "hr" | "section" if !cx.fb2 => &["p"],
                    "li" => &["p", "li"],
                    "dt" | "dd" => &["p", "dt", "dd"],
                    "tr" => &["p", "td", "th", "tr"],
                    "td" | "th" => &["p", "td", "th"],
                    "option" => &["option"],
                    _ => &[],
                };
                for c in closes {
                    if let Some(i) = stack.iter().rposition(|e| e.tag == *c)
                        && !stack[i..].iter().skip(1).any(|e| matches!(e.tag, "table" | "ul" | "ol" | "dl" | "td" | "th") && !closes.contains(&e.tag))
                    {
                        while stack.len() > i {
                            let e = stack.pop().unwrap();
                            close(&e, b, &mut in_table, &mut sections, cx.fb2);
                            stale |= e.block;
                        }
                    }
                }
                let parent = stack.last().map_or(parent, |e| e.st);

                let (mut class, mut id, mut style, mut align, mut dir) = ("", "", "", "", "");
                for (k, v) in Attrs(attrs) {
                    match k {
                        "class" | "CLASS" => class = v,
                        "id" | "ID" | "xml:id" => id = v,
                        "name" | "NAME" if tag == "a" && id.is_empty() => id = v,
                        "style" | "STYLE" => style = v,
                        "align" | "ALIGN" => align = v,
                        "dir" => dir = v,
                        "hidden" if tag == "nav" => style = "display:none",
                        _ => {}
                    }
                }

                let (first, prev_tag, prev_class) = match stack.last_mut() {
                    Some(p) => {
                        let r = (p.last_tag.is_empty(), p.last_tag, p.last_class);
                        p.last_tag = if tag.is_empty() { "?" } else { tag };
                        p.last_class = class;
                        r
                    }
                    None => (true, "", ""),
                };

                let mut d = default_style(tag, cx.fb2, sections);
                if !cx.sheets.is_empty() || !own.is_empty() {
                    found.clear();
                    let mut path: Vec<Node> = Vec::with_capacity(stack.len() + 1);
                    path.extend(stack.iter().map(|e| Node { tag: e.tag, class: e.class, id: e.id, first: e.first, prev_tag: e.prev_tag, prev_class: e.prev_class }));
                    path.push(Node { tag, class, id, first, prev_tag, prev_class });
                    let mut layer = 0;
                    for s in cx.sheets {
                        s.collect(&path, &mut found, layer);
                        layer += 1 << 20;
                    }
                    own.collect(&path, &mut found, layer);
                    found.sort_by_key(|t| (t.0, t.1));
                    for f in &found {
                        d.apply(&f.2);
                    }
                }
                match align.to_ascii_lowercase().as_str() {
                    "center" | "middle" => d.align = Some(Align::Center),
                    "right" => d.align = Some(Align::Right),
                    _ => {}
                }
                if cx.mobi && matches!(tag, "p" | "div" | "blockquote") {
                    d.indent = attr(attrs, "width").and_then(|v| crate::css::length(&v)).or(d.indent);
                    d.top = attr(attrs, "height").and_then(|v| crate::css::length(&v)).or(d.top);
                }
                if !style.is_empty() {
                    d.apply(&declarations(&unescape(style)));
                }
                if dir.eq_ignore_ascii_case("rtl") {
                    d.rtl = Some(true);
                }

                let block = d.block.unwrap_or_else(|| is_block(tag)) && !matches!(tag, "a" | "img" | "br");
                let mut st = parent;
                let set = |st: &mut Style, f: u16, v: Option<bool>| {
                    if let Some(v) = v {
                        st.flags = if v { st.flags | f } else { st.flags & !f };
                    }
                };
                set(&mut st, BOLD, d.bold);
                set(&mut st, ITALIC, d.italic);
                // Decorations accumulate: a child cannot remove its parent's underline.
                set(&mut st, UNDER, d.under.filter(|v| *v));
                set(&mut st, STRIKE, d.strike.filter(|v| *v));
                set(&mut st, MONO, d.mono);
                set(&mut st, SMALLCAPS, d.smallcaps);
                if let Some(s) = d.size {
                    st.scale = if s < 0.0 { -s } else { parent.scale * s }.clamp(0.4, 3.0);
                }
                match d.vert {
                    Some(1) if !block && !matches!(tag, "img" | "image" | "svg") => {
                        st.flags |= SUP;
                        st.scale = parent.scale;
                    }
                    Some(2) if !block => {
                        st.flags |= SUB;
                        st.scale = parent.scale;
                    }
                    _ => {}
                }
                st.upper = d.upper.unwrap_or(st.upper);
                st.hidden |= d.hidden == Some(true);
                st.pre = d.pre.unwrap_or(st.pre);
                st.align = d.align.unwrap_or(st.align);
                st.rtl = d.rtl.unwrap_or(st.rtl);
                st.no_marker = d.no_marker.unwrap_or(st.no_marker);
                if d.indent.is_some() {
                    st.indent = d.indent;
                }
                if block {
                    // Small side margins are page margins, which the reader sets itself.
                    if let Some(l) = d.left.filter(|l| *l >= 0.9 && !matches!(tag, "body" | "html")) {
                        st.level += l.min(5.0);
                    }
                }
                if st.hidden {
                    if !empty && !matches!(tag, "br" | "hr" | "img") {
                        stack.push(Elem { tag, class, id, first, prev_tag, prev_class, last_tag: "", last_class: "", st, block, bottom: 0, counter: 0 });
                    }
                    continue;
                }

                if block {
                    b.end();
                    stale = true;
                    if d.breaks == Some(true) {
                        b.page_break();
                    }
                    let top = quarter(d.top.unwrap_or(0.0));
                    // Ordinary paragraph spacing belongs to the reader's settings. Only a
                    // larger gap carries meaning, such as a scene break.
                    if matches!(tag, "p" | "div" | "li" | "body" | "html" | "section" | "v") {
                        if top > 6 {
                            b.add_gap(top - 2);
                        }
                    } else if top > 0 {
                        b.add_gap(top);
                    }
                }
                if !id.is_empty() {
                    b.anchor(format!("{}#{}", cx.base, unescape(id)));
                }
                let mut counter = 0;
                match tag {
                    "a" => {
                        if let Some(h) = attr_local(attrs, "href").filter(|h| !h.is_empty()) {
                            st.link = b.links.len() as u32;
                            b.links.push(resolve(cx.base, &h));
                        } else if let Some(p) = attr(attrs, "filepos") {
                            st.link = b.links.len() as u32;
                            b.links.push(format!("@{}", p.trim_start_matches('0')));
                        }
                    }
                    "br" => {
                        if st.pre == 1 {
                            b.push_raw("\n", inline(&st));
                        } else {
                            b.line_break();
                        }
                        continue;
                    }
                    "empty-line" => {
                        b.end();
                        b.add_gap(5);
                        continue;
                    }
                    "hr" => {
                        b.rule();
                        stale = true;
                        continue;
                    }
                    "img" | "image" => {
                        let src = attr_local(attrs, "src").or_else(|| attr_local(attrs, "href")).or_else(|| attr(attrs, "recindex")).or_else(|| attr(attrs, "hirecindex")).filter(|s| !s.is_empty());
                        let key = src.map(|s| if cx.fb2 { s.trim_start_matches('#').to_string() } else { resolve(cx.base, &s) });
                        if let Some(key) = key.filter(|k| k.starts_with("data:") || cx.has.is_none_or(|h| h(k))) {
                            ensure_block!();
                            b.image(key, inline(&st));
                        } else if let Some(alt) = attr(attrs, "alt").filter(|a| !a.trim().is_empty()) {
                            ensure_block!();
                            b.push(&alt, inline(&st));
                        }
                        continue;
                    }
                    "svg" if !empty => {
                        // Covers are often a bitmap wrapped in SVG. Real drawings are kept
                        // as standalone images by source range.
                        let from = attrs.as_ptr() as usize - src.as_ptr() as usize - name.len() - 1;
                        let start = lx.pos;
                        lx.skip_element(name);
                        let body = &src[start..lx.pos];
                        let mut bitmap = false;
                        for t in Lexer::new(body) {
                            if let Tok::Open { name, attrs, .. } = t
                                && local(name) == "image"
                                && let Some(h) = attr_local(attrs, "href")
                            {
                                ensure_block!();
                                b.image(resolve(cx.base, &h), inline(&st));
                                bitmap = true;
                            }
                        }
                        if !bitmap && body.len() > 40 {
                            ensure_block!();
                            b.image(format!("svg:{}:{}:{}", cx.base, from, lx.pos), inline(&st));
                        }
                        continue;
                    }
                    "ul" => counter = -1,
                    "ol" => counter = attr(attrs, "start").and_then(|s| s.parse::<i32>().ok()).unwrap_or(1),
                    "li" => {
                        let depth = stack.iter().filter(|e| matches!(e.tag, "ul" | "ol")).count();
                        if let Some(l) = stack.iter_mut().rev().find(|e| matches!(e.tag, "ul" | "ol"))
                            && !st.no_marker
                        {
                            marker = Some(if l.counter < 0 {
                                ["\u{2022}", "\u{25E6}", "\u{25AA}"][(depth.max(1) - 1).min(2)].into()
                            } else {
                                if let Some(v) = attr(attrs, "value").and_then(|v| v.parse().ok()) {
                                    l.counter = v;
                                }
                                l.counter += 1;
                                format!("{}.", l.counter - 1).into()
                            });
                        }
                    }
                    "blockquote" | "epigraph" | "annotation" | "cite" if block => st.quote = true,
                    "q" => {
                        ensure_block!();
                        b.push("\u{201C}", inline(&st));
                    }
                    "rt" => b.push("(", inline(&st)),
                    "rp" => {
                        lx.skip_element(name);
                        continue;
                    }
                    "table" if !empty => {
                        in_table += 1;
                        if in_table == 1 {
                            b.table_begin();
                        }
                    }
                    "tr" if in_table == 1 => b.row_begin(),
                    "td" | "th" if in_table == 1 && !empty => {
                        let span = attr(attrs, "colspan").and_then(|v| v.parse().ok()).unwrap_or(1);
                        b.cell_begin(tag == "th", span);
                    }
                    "section" if cx.fb2 => {
                        sections += 1;
                        if sections <= 2 {
                            b.page_break();
                        }
                    }
                    _ => {}
                }
                if empty && (tag.is_empty() || cx.fb2 || matches!(tag, "a" | "p" | "div" | "span" | "td" | "th")) {
                    if tag == "p" || tag == "div" {
                        b.line_break();
                    }
                    continue;
                }
                let bottom = if matches!(tag, "p" | "div" | "li") { quarter(d.bottom.unwrap_or(0.0)).saturating_sub(6) } else { quarter(d.bottom.unwrap_or(0.0)) };
                stack.push(Elem { tag, class, id, first, prev_tag, prev_class, last_tag: "", last_class: "", st, block, bottom, counter });
            }
        }
    }
    while let Some(e) = stack.pop() {
        close(&e, b, &mut in_table, &mut sections, cx.fb2);
    }
    let len = src.len() as u32;
    for o in off.filter(|o| *o <= len) {
        b.anchor(format!("@{o}"));
    }
    b.finish();
}

fn put(b: &mut Builder, t: &str, st: &Style) {
    let upper;
    let t = if st.upper {
        upper = t.to_uppercase();
        &upper
    } else {
        t
    };
    match st.pre {
        1 => {
            // The newline right after <pre> is not content.
            let t = if b.is_open() { t } else { t.strip_prefix("\r\n").or(t.strip_prefix('\n')).unwrap_or(t) };
            b.push_raw(t, inline(st));
        }
        2 => {
            for (i, l) in t.split('\n').enumerate() {
                if i > 0 {
                    b.line_break();
                }
                b.push(l, inline(st));
            }
        }
        _ => b.push(t, inline(st)),
    }
}

fn inline(st: &Style) -> Inline {
    Inline { flags: st.flags, scale: scale8(st.scale), link: st.link }
}

fn close(e: &Elem, b: &mut Builder, in_table: &mut i32, sections: &mut usize, fb2: bool) {
    if e.st.hidden {
        return;
    }
    match e.tag {
        "q" => b.push("\u{201D}", inline(&e.st)),
        "rt" => b.push(")", inline(&e.st)),
        "td" | "th" if *in_table == 1 => b.cell_end(),
        "tr" if *in_table == 1 => b.row_end(),
        "table" => {
            if *in_table == 1 {
                b.table_end();
            }
            *in_table = (*in_table - 1).max(0);
        }
        "section" if fb2 => *sections = sections.saturating_sub(1),
        _ => {}
    }
    if e.block {
        b.end();
        if e.bottom > 0 {
            b.add_gap(e.bottom);
        }
    }
}

fn describe(stack: &[Elem], root: &Style, b: &mut Builder, marker: &mut Option<Box<str>>) -> Block {
    let st = stack.last().map_or(root, |e| &e.st);
    let mut kind = Kind::Para;
    let mut in_item = false;
    for e in stack.iter().rev().filter(|e| e.block) {
        match e.tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                kind = Kind::Heading(e.tag.as_bytes()[1] - b'0');
                break;
            }
            "title" => {
                let depth = stack.iter().filter(|e| e.tag == "section").count();
                kind = Kind::Heading(depth.clamp(1, 6) as u8);
                break;
            }
            "subtitle" => kind = Kind::Heading(5),
            "pre" => kind = Kind::Pre,
            "li" => in_item = true,
            _ => {}
        }
    }
    let data = match marker.take() {
        Some(m) if kind == Kind::Para => {
            b.markers.push(m);
            b.markers.len() as u32 - 1
        }
        _ => NONE,
    };
    // The block's size is that of its container, so inline changes stay visible as spans.
    let scale = stack.iter().rev().find(|e| e.block).map_or(1.0, |e| e.st.scale);
    Block {
        kind,
        data,
        align: st.align,
        level: quarter(st.level),
        indent: if in_item { 0 } else { st.indent.map_or(INDENT_UNSET, |v| (v * 8.0).round().clamp(-100.0, 100.0) as i8) },
        scale: scale8(scale),
        flags: if st.quote { F_QUOTE } else { 0 } | if st.rtl { F_RTL } else { 0 },
        ..Block::default()
    }
}

fn default_style(tag: &str, fb2: bool, depth: usize) -> Decl {
    let mut d = Decl::default();
    let heading = |d: &mut Decl, size: f32, top: f32| {
        d.bold = Some(true);
        d.size = Some(-size);
        d.top = Some(top);
        d.bottom = Some(0.75);
        d.indent = Some(0.0);
    };
    match tag {
        "h1" => heading(&mut d, 1.7, 1.5),
        "h2" => heading(&mut d, 1.45, 1.5),
        "h3" => heading(&mut d, 1.25, 1.25),
        "h4" => heading(&mut d, 1.1, 1.25),
        "h5" | "h6" => heading(&mut d, 1.0, 1.0),
        "title" if fb2 => {
            heading(&mut d, [1.7, 1.7, 1.45, 1.25][depth.min(3)], 1.5);
            d.align = Some(Align::Center);
        }
        "subtitle" => {
            heading(&mut d, 1.0, 1.0);
            d.align = Some(Align::Center);
        }
        "b" | "strong" | "th" => d.bold = Some(true),
        "i" | "em" | "dfn" | "var" | "address" | "emphasis" => d.italic = Some(true),
        "cite" if !fb2 => d.italic = Some(true),
        "cite" | "epigraph" | "annotation" => {
            d.block = Some(true);
            d.left = Some(2.0);
            d.top = Some(0.75);
            d.bottom = Some(0.75);
        }
        "text-author" => {
            d.align = Some(Align::Right);
            d.italic = Some(true);
        }
        "poem" => {
            d.left = Some(2.0);
            d.top = Some(0.75);
            d.bottom = Some(0.75);
            d.indent = Some(0.0);
        }
        "stanza" => d.bottom = Some(1.0),
        "u" | "ins" => d.under = Some(true),
        "s" | "strike" | "del" | "strikethrough" => d.strike = Some(true),
        "code" | "tt" | "kbd" | "samp" => {
            d.mono = Some(true);
            d.size = Some(0.9);
        }
        "pre" => {
            d.mono = Some(true);
            d.size = Some(0.88);
            d.pre = Some(1);
            d.top = Some(0.75);
            d.bottom = Some(0.75);
        }
        "small" => d.size = Some(0.85),
        "big" => d.size = Some(1.2),
        "sup" => d.vert = Some(1),
        "sub" => d.vert = Some(2),
        "rt" => d.size = Some(0.7),
        "center" => d.align = Some(Align::Center),
        "caption" | "figcaption" => {
            d.align = Some(Align::Center);
            d.size = Some(0.88);
        }
        "blockquote" => {
            d.left = Some(2.0);
            d.top = Some(0.75);
            d.bottom = Some(0.75);
        }
        "ul" | "ol" => {
            d.left = Some(1.75);
            d.top = Some(0.25);
            d.bottom = Some(0.25);
        }
        "dd" => d.left = Some(2.0),
        "dt" => {
            d.bold = Some(true);
            d.indent = Some(0.0);
        }
        "nav" => d.no_marker = Some(true),
        _ => {}
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(html: &str) -> Doc {
        let mut b = Builder::default();
        parse(html, &Context::plain("a/x.html"), &mut b);
        Assembly::new("HTML", vec![b]).finish(Box::new(NoResources))
    }

    fn lines(d: &Doc) -> Vec<String> {
        d.blocks.iter().map(|b| d.string(b.start, b.end)).collect()
    }

    #[test]
    fn whitespace_and_emphasis() {
        let d = doc("<p>  One <b>two</b>\n <i> three</i>four </p><p>&nbsp;</p><p>x&amp;y&hellip;</p>");
        assert_eq!(lines(&d), ["One two threefour", "x&y\u{2026}"]);
        assert_eq!(d.spans_of(0).iter().map(|s| (d.string(s.start, s.end), s.flags)).collect::<Vec<_>>(), [("two".into(), BOLD), ("three".into(), ITALIC)]);
        assert!(d.blocks[1].gap >= 4, "an empty paragraph becomes a gap");
    }

    #[test]
    fn nested_blocks_and_lists() {
        let d = doc("<div>lead<p>para</p>tail</div><ol><li>one<ul><li>in</li></ul></li><li>two</li></ol>");
        assert_eq!(lines(&d), ["lead", "para", "tail", "one", "in", "two"]);
        let m: Vec<_> = d.blocks[3..].iter().map(|b| &*d.markers[b.data as usize]).collect();
        assert_eq!(m, ["1.", "\u{25E6}", "2."]);
        assert!(d.blocks[4].level > d.blocks[3].level);
    }

    #[test]
    fn unclosed_tags() {
        let d = doc("<p>one<p>two<ul><li>a<li>b</ul><h1>H</h2><p>after < before & done");
        assert_eq!(lines(&d), ["one", "two", "a", "b", "H", "after < before & done"]);
    }

    #[test]
    fn links_resolve() {
        let d = doc("<p>go <a href='../a/x.html#n1'>1</a> <a href='http://e.org'>2</a> <a href='gone.html'>3</a></p><p id='n1'>note</p>");
        assert_eq!(d.links, [Link::Pos(d.blocks[1].start), Link::Url("http://e.org".into()), Link::Dead]);
    }

    #[test]
    fn tables() {
        let d = doc("<table><tr><th>A</th><th>B</th></tr><tr><td>one</td><td><p>two</p><p>three</p></td></tr></table><p>end</p>");
        assert_eq!(d.blocks.iter().map(|b| b.kind).collect::<Vec<_>>(), [Kind::Row, Kind::Row, Kind::Para]);
        assert_eq!(d.string(d.cells[3].start, d.cells[3].end), "two\nthree");
        assert_eq!(d.tables.len(), 1);
        // Sloppy tables: stray text in a row, rows without cells, cells without rows.
        let d = doc("<table><tr>stray<td>a</td><td>b</td></tr><tr></tr><tr><p>x</p></tr><td>c</td><td>d</td></table>end");
        assert_eq!(lines(&d), ["stray", "a\tb", "x", "c\td", "end"]);
        // A one-column table is just layout.
        let d = doc("<table><tr><td>one</td></tr><tr><td><p>two</p><p>three</p></td></tr></table>");
        assert_eq!(lines(&d), ["one", "two", "three"]);
        assert!(d.blocks.iter().all(|b| b.kind == Kind::Para));
    }

    #[test]
    fn images_split_out() {
        let d = doc("<p><img src='i.png'/></p><p>text <img src='i.png'/> more</p>");
        assert_eq!(d.blocks[0].kind, Kind::Image);
        assert_eq!(d.blocks[1].kind, Kind::Para);
        assert_eq!(d.images, 1, "the same file is stored once");
    }

    #[test]
    fn preformatted() {
        let d = doc("<pre>\na\n  b\n</pre>");
        assert_eq!(lines(&d), ["a\n  b"]);
    }

    #[test]
    fn fiction_book() {
        let mut b = Builder::default();
        let x = "<FictionBook><body><section><title><p>One</p></title><p>Hi <emphasis>you</emphasis></p><empty-line/><poem><stanza><v>l1</v><v>l2</v></stanza></poem></section></body></FictionBook>";
        parse(x, &Context { fb2: true, ..Context::plain("") }, &mut b);
        let d = Assembly::new("FB2", vec![b]).finish(Box::new(NoResources));
        assert_eq!(lines(&d), ["One", "Hi you", "l1", "l2"]);
        assert_eq!(d.blocks[0].kind, Kind::Heading(1));
    }

    #[test]
    fn dominant_size_becomes_one() {
        let d = doc("<style>body{font-size:0.8em}</style><body><p>The body text is long enough to dominate.</p><p style='font-size:2em'>Big</p></body>");
        assert_eq!(d.blocks[0].scale, SCALE_ONE);
        assert_eq!(d.blocks[1].scale, SCALE_ONE * 2);
    }
}
