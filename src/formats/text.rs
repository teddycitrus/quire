//! Plain text, Markdown, HTML files and saved web pages.

use super::epub::{base64, data_uri, inline_svg};
use super::{Error, Result};
use crate::css::Sheet;
use crate::doc::*;
use crate::hash::{Map, Set};
use crate::html::{self, Context, resolve};
use crate::xml::{Lexer, Tok, attr};
use crate::{enc, file::Source};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Pictures that sit next to the document on disk.
struct Folder {
    dir: PathBuf,
    keys: Vec<String>,
    source: String,
}

impl Resources for Folder {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        let k = self.keys.get(i as usize)?;
        if let Some(d) = k.strip_prefix("data:") {
            return data_uri(d);
        }
        if let Some(r) = k.strip_prefix("svg:") {
            let mut p = r.rsplitn(3, ':');
            let to = p.next()?.parse().ok()?;
            return inline_svg(&self.source, p.next()?.parse().ok()?, to);
        }
        Source::open(&local_file(&self.dir, k)?).ok()?.all().ok()
    }
}

/// A picture path that stays on this machine. A network path hidden in a document could
/// otherwise make Windows send the user's credentials somewhere.
fn local_file(dir: &Path, k: &str) -> Option<PathBuf> {
    if is_external(k) {
        return None;
    }
    let p = dir.join(k.replace('/', "\\"));
    let remote = |p: &Path| p.to_string_lossy().starts_with(r"\\");
    (!remote(&p) || remote(dir)).then_some(p)
}

pub fn file(s: String, path: Option<&Path>, format: &'static str) -> Doc {
    let dir = path.and_then(|p| p.parent()).map(Path::to_path_buf).unwrap_or_default();
    let css: Vec<Arc<Sheet>> = Lexer::new(&s[..s.find("</head>").unwrap_or(0)])
        .filter_map(|t| match t {
            Tok::Open { name, attrs, .. } if name.eq_ignore_ascii_case("link") && attr(attrs, "rel").is_some_and(|r| r.eq_ignore_ascii_case("stylesheet")) => {
                let h = resolve("", &attr(attrs, "href")?);
                if is_external(&h) || path.is_none() {
                    return None;
                }
                let mut sh = Sheet::default();
                sh.parse(&enc::decode(Source::open(&dir.join(h)).ok()?.all().ok()?));
                Some(Arc::new(sh))
            }
            _ => None,
        })
        .collect();
    let mut b = Builder::default();
    // Pages can hold hundreds of pictures. Listing their folder once is much cheaper than
    // asking the disk about each.
    let seen: Mutex<Map<PathBuf, Set<std::ffi::OsString>>> = Mutex::default();
    let has = |k: &str| {
        let Some(p) = local_file(&dir, k) else { return false };
        let (Some(d), Some(n)) = (p.parent(), p.file_name()) else { return false };
        let mut seen = seen.lock().unwrap();
        let list = seen.entry(d.to_path_buf()).or_insert_with(|| std::fs::read_dir(d).map_or(Set::default(), |r| r.flatten().map(|e| e.file_name().to_ascii_lowercase()).collect()));
        list.contains(&n.to_ascii_lowercase())
    };
    html::parse(&s, &Context { sheets: &css, has: Some(&has), ..Context::plain("") }, &mut b);
    let mut a = Assembly::new(format, vec![b]);
    let keys = std::mem::take(&mut a.image_keys);
    let keep = keys.iter().any(|k| k.starts_with("svg:"));
    a.finish(Box::new(Folder { dir, keys, source: if keep { s } else { String::new() } }))
}

pub fn html(s: &str, format: &'static str) -> Doc {
    file(s.to_string(), None, format)
}

pub fn is_chapter(l: &str) -> bool {
    let t = l.trim();
    if t.is_empty() || t.chars().count() > 70 {
        return false;
    }
    let low = t.to_lowercase();
    let mut w = low.split_whitespace();
    let first = w.next().unwrap_or("").trim_end_matches(['.', ':']);
    let second = w.next().unwrap_or("").trim_end_matches(['.', ':', ',', '\u{2014}', '-']);
    let numeral = |s: &str| {
        !s.is_empty() && (s.bytes().all(|c| c.is_ascii_digit()) || s.bytes().all(|c| b"ivxlc".contains(&c)))
            || matches!(s, "one" | "two" | "three" | "four" | "five" | "six" | "seven" | "eight" | "nine" | "ten" | "eleven" | "twelve" | "the" | "first" | "second" | "third" | "last")
    };
    match first {
        "chapter"
        | "part"
        | "book"
        | "volume"
        | "act"
        | "scene"
        | "section"
        | "canto"
        | "letter"
        | "stave"
        | "appendix"
        | "kapitel"
        | "chapitre"
        | "cap\u{ed}tulo"
        | "capitolo"
        | "\u{433}\u{43b}\u{430}\u{432}\u{430}" => numeral(second),
        "prologue" | "epilogue" | "preface" | "introduction" | "foreword" | "afterword" | "contents" | "acknowledgements" | "acknowledgments" => second.is_empty(),
        _ => {
            // Chinese and Japanese chapters: "第十二章".
            let mut c = t.chars();
            c.next() == Some('\u{7B2C}') && c.by_ref().take(7).any(|c| matches!(c, '\u{7AE0}' | '\u{56DE}' | '\u{8282}' | '\u{5377}' | '\u{7BC0}' | '\u{8A71}'))
        }
    }
}

fn is_rule(l: &str) -> bool {
    let t = l.trim();
    let n = t.chars().filter(|c| !c.is_whitespace()).count();
    (3..=80).contains(&n) && t.chars().all(|c| c.is_whitespace() || matches!(c, '*' | '-' | '_' | '=' | '~' | '#' | '\u{2014}' | '\u{2013}'))
}

/// Text with `_emphasis_`, the usual convention in transcribed books.
fn emphasised(b: &mut Builder, s: &str) {
    let mut st = Inline::default();
    let mut from = 0;
    let by = s.as_bytes();
    for (i, _) in s.match_indices('_') {
        let word = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric());
        let (before, after) = (i.checked_sub(1).and_then(|k| by.get(k)), by.get(i + 1));
        let ok = if st.flags == 0 { !word(before) && after.is_some_and(|c| !c.is_ascii_whitespace() && *c != b'_') && s[i + 1..].contains('_') } else { !word(after) };
        if ok {
            b.push(&s[from..i], st);
            st.flags ^= ITALIC;
            from = i + 1;
        }
    }
    b.push(&s[from..], st);
}

pub fn plain(s: &str, format: &'static str) -> Doc {
    let lines: Vec<&str> = s.lines().map(|l| l.trim_end().trim_start_matches('\u{FEFF}')).collect();
    // Decide whether line ends are real. Files wrapped by hand have many lines of nearly
    // the same moderate length, and blank lines between paragraphs.
    let mut lens: Vec<usize> = lines.iter().filter(|l| !l.is_empty()).map(|l| l.chars().count()).collect();
    lens.sort_unstable();
    let n = lens.len();
    let blanks = lines.len() - n;
    let p90 = lens.get(n * 9 / 10).copied().unwrap_or(0);
    let near = lens.iter().filter(|l| **l * 10 >= p90 * 7 && **l <= p90 + 8).count();
    let wrapped = n > 8 && (40..=110).contains(&p90) && near * 2 > n && blanks * 25 > n;
    let indented = !wrapped && lines.iter().filter(|l| l.starts_with([' ', '\t', '\u{3000}'])).count() * 3 > n;

    let mut b = Builder::default();
    let mut i = 0;
    let mut gap = 2;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            gap += 1;
            i += 1;
            continue;
        }
        let mut j = i + 1;
        if wrapped {
            while j < lines.len() && !lines[j].trim().is_empty() {
                j += 1;
            }
        }
        let group = &lines[i..j];
        let head = is_chapter(group[0]) && group.len() <= 3 && group.iter().all(|l| l.chars().count() < 72);
        if head {
            b.page_break();
            b.begin(Block { kind: Kind::Heading(2), align: Align::Center, scale: 90, gap: 6, ..Block::default() });
            for (k, l) in group.iter().enumerate() {
                if k > 0 {
                    b.line_break();
                }
                b.push(l.trim(), Inline { flags: BOLD, scale: 90, link: NONE });
            }
            b.end();
            b.add_gap(4);
        } else if group.len() == 1 && is_rule(group[0]) {
            b.rule();
        } else {
            if gap >= 3 && b.pos() > 0 {
                b.add_gap(6);
            }
            let ind = |l: &str| l.len() - l.trim_start().len();
            let short = group.len() > 1 && group.iter().filter(|l| l.chars().count() * 10 < p90 * 8).count() * 4 >= group.len() * 3;
            let base = group.iter().map(|l| ind(l)).min().unwrap_or(0);
            let centered = wrapped && base > 12;
            b.begin(Block {
                align: if centered { Align::Center } else { Align::Auto },
                level: if short && !centered { (base.min(12) * 2) as u8 } else { 0 },
                indent: if short { 0 } else { INDENT_UNSET },
                ..Block::default()
            });
            for (k, l) in group.iter().enumerate() {
                if k > 0 {
                    if short { b.line_break() } else { b.push(" ", Inline::default()) }
                }
                if short && !centered && ind(l) > base {
                    b.push_raw(&"\u{2003}".repeat((ind(l) - base).div_ceil(2).min(8)), Inline::default());
                }
                emphasised(&mut b, l.trim());
            }
            b.end();
        }
        gap = 0;
        i = j;
    }
    b.finish();
    let mut a = Assembly::new(format, vec![b]);
    a.doc.indented |= indented;
    a.finish(Box::new(NoResources))
}

// ---- Markdown ----

fn esc(s: &str, o: &mut String) {
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
}

/// Inline Markdown to HTML.
fn md_inline(s: &str, o: &mut String, depth: u32) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut plain = 0;
    macro_rules! flush {
        () => {
            // HTML entities and tags are allowed to pass through.
            md_text(&s[plain..i], o);
        };
    }
    while i < b.len() {
        let c = b[i];
        match c {
            b'\\' if b.get(i + 1).is_some_and(|c| c.is_ascii_punctuation()) => {
                flush!();
                esc(&s[i + 1..i + 2], o);
                i += 2;
                plain = i;
            }
            b'`' => {
                let n = b[i..].iter().take_while(|c| **c == b'`').count();
                let fence = &s[i..i + n];
                if let Some(e) = s[i + n..].find(fence) {
                    flush!();
                    o.push_str("<code>");
                    esc(s[i + n..i + n + e].trim(), o);
                    o.push_str("</code>");
                    i += n + e + n;
                    plain = i;
                } else {
                    i += n;
                }
            }
            b'<' => {
                if let Some(e) = s[i..].find('>') {
                    let t = &s[i + 1..i + e];
                    if is_external(t) {
                        flush!();
                        let _ = write!(o, "<a href=\"");
                        esc(t, o);
                        o.push_str("\">");
                        esc(t, o);
                        o.push_str("</a>");
                        i += e + 1;
                        plain = i;
                        continue;
                    }
                    if t.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
                        flush!();
                        o.push_str(&s[i..i + e + 1]);
                        i += e + 1;
                        plain = i;
                        continue;
                    }
                }
                i += 1;
            }
            b'!' | b'[' if depth < 6 && (c == b'[' || b.get(i + 1) == Some(&b'[')) => {
                let at = i + (c == b'!') as usize;
                // Find the matching bracket, then "(target)".
                let mut d = 0;
                let close = b[at..].iter().position(|c| {
                    d += (*c == b'[') as i32 - (*c == b']') as i32;
                    d == 0
                });
                if let Some(e) = close.map(|e| at + e)
                    && b.get(e + 1) == Some(&b'(')
                    && let Some(z) = s[e + 2..].find(')')
                {
                    flush!();
                    let text = &s[at + 1..e];
                    let url = s[e + 2..e + 2 + z].split_whitespace().next().unwrap_or("").trim_matches(['<', '>']);
                    if c == b'!' {
                        o.push_str("<img src=\"");
                        esc(url, o);
                        o.push_str("\" alt=\"");
                        esc(text, o);
                        o.push_str("\"/>");
                    } else {
                        o.push_str("<a href=\"");
                        esc(url, o);
                        o.push_str("\">");
                        md_inline(text, o, depth + 1);
                        o.push_str("</a>");
                    }
                    i = e + 3 + z;
                    plain = i;
                } else {
                    i = at + 1;
                }
            }
            b'*' | b'_' | b'~' if depth < 6 => {
                let n = b[i..].iter().take_while(|k| **k == c).count();
                let left = i == 0 || !b[i - 1].is_ascii_alphanumeric() || c == b'*';
                let opens = b.get(i + n).is_some_and(|c| !c.is_ascii_whitespace()) && left;
                let (k, tags): (usize, &[&str]) = match (c, n) {
                    (b'~', 2) => (2, &["s"]),
                    (b'~', _) => (0, &[]),
                    (_, 1) => (1, &["em"]),
                    (_, 2) => (2, &["strong"]),
                    (_, 3) => (3, &["strong", "em"]),
                    _ => (0, &[]),
                };
                let mark = &s[i..i + k];
                let end = if opens && k > 0 {
                    let mut from = i + n;
                    loop {
                        let Some(e) = s[from..].find(mark).map(|e| from + e) else { break None };
                        let run = b[e..].iter().take_while(|k| **k == c).count();
                        let closes = !b[e - 1].is_ascii_whitespace() && (c == b'*' || b.get(e + run).is_none_or(|c| !c.is_ascii_alphanumeric()));
                        if closes && (run == k || run > k && run - k != k) {
                            break Some(e + run - k);
                        }
                        from = e + run;
                    }
                } else {
                    None
                };
                if let Some(e) = end {
                    flush!();
                    tags.iter().for_each(|t| _ = write!(o, "<{t}>"));
                    md_inline(&s[i + k..e], o, depth + 1);
                    tags.iter().rev().for_each(|t| _ = write!(o, "</{t}>"));
                    i = e + k;
                    plain = i;
                } else {
                    i += n;
                }
            }
            _ => i += 1,
        }
    }
    flush!();
}

fn md_text(s: &str, o: &mut String) {
    // Bare "&" and "<" that are not part of markup.
    let mut r = s;
    while let Some(i) = r.find(['&', '<']) {
        o.push_str(&r[..i]);
        let t = &r[i..];
        let entity = t.starts_with('&') && t[1..].find(';').is_some_and(|e| (1..10).contains(&e) && t[1..1 + e].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'#'));
        o.push_str(if t.starts_with('<') {
            "&lt;"
        } else if entity {
            "&"
        } else {
            "&amp;"
        });
        r = &t[1..];
    }
    o.push_str(r);
}

fn list_mark(l: &str) -> Option<(bool, usize, Option<u32>)> {
    let t = l.trim_start();
    let ind = l.len() - t.len();
    let b = t.as_bytes();
    if b.len() > 1 && matches!(b[0], b'-' | b'*' | b'+') && matches!(b[1], b' ' | b'\t') {
        return Some((false, ind + 2, None));
    }
    let n = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if (1..=9).contains(&n) && matches!(b.get(n), Some(b'.' | b')')) && matches!(b.get(n + 1), Some(b' ')) {
        return Some((true, ind + n + 2, t[..n].parse().ok()));
    }
    None
}

fn dedent(l: &str, n: usize) -> &str {
    let k = l.bytes().take(n).take_while(|c| *c == b' ').count();
    l.strip_prefix('\t').unwrap_or(&l[k..])
}

/// Block-level Markdown to HTML.
fn md_blocks(lines: &[&str], o: &mut String, depth: u32) {
    let mut i = 0;
    let heading = |o: &mut String, n: usize, s: &str| {
        let slug: String = s
            .to_lowercase()
            .chars()
            .filter_map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    Some(c)
                } else if c == ' ' {
                    Some('-')
                } else {
                    None
                }
            })
            .collect();
        let _ = write!(o, "<h{n} id=\"{slug}\">");
        md_inline(s, o, 0);
        let _ = writeln!(o, "</h{n}>");
    };
    while i < lines.len() {
        let l = lines[i];
        let t = l.trim();
        if t.is_empty() {
            i += 1;
            continue;
        }
        let ind = l.len() - l.trim_start().len();
        let fence = if t.starts_with("```") {
            "```"
        } else if t.starts_with("~~~") {
            "~~~"
        } else {
            ""
        };
        if !fence.is_empty() {
            o.push_str("<pre>");
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with(fence) {
                esc(dedent(lines[i], ind), o);
                o.push('\n');
                i += 1;
            }
            o.push_str("</pre>\n");
            i += 1;
            continue;
        }
        if ind >= 4 || l.starts_with('\t') {
            o.push_str("<pre>");
            while i < lines.len() && (lines[i].starts_with("    ") || lines[i].starts_with('\t') || lines[i].trim().is_empty()) {
                esc(dedent(lines[i], 4), o);
                o.push('\n');
                i += 1;
            }
            o.push_str("</pre>\n");
            continue;
        }
        let h = t.bytes().take_while(|c| *c == b'#').count();
        if (1..=6).contains(&h) && t[h..].starts_with([' ', '\t']) {
            heading(o, h, t[h..].trim().trim_end_matches('#').trim());
            i += 1;
            continue;
        }
        if list_mark(l).is_none() && is_rule(l) && !t.starts_with('=') || matches!(t.replace(' ', "").as_str(), "***" | "---" | "___") {
            o.push_str("<hr/>\n");
            i += 1;
            continue;
        }
        if t.starts_with('>') && depth < 8 {
            let mut inner = Vec::new();
            while i < lines.len() && !lines[i].trim().is_empty() {
                let q = lines[i].trim_start();
                let q = q.strip_prefix('>').unwrap_or(q);
                inner.push(q.strip_prefix(' ').unwrap_or(q));
                i += 1;
            }
            o.push_str("<blockquote>\n");
            md_blocks(&inner, o, depth + 1);
            o.push_str("</blockquote>\n");
            continue;
        }
        if let Some((ordered, _, start)) = list_mark(l)
            && depth < 12
        {
            let base = ind;
            let _ = if ordered { write!(o, "<ol start=\"{}\">", start.unwrap_or(1)) } else { write!(o, "<ul>") };
            while i < lines.len() {
                let Some((k, w, _)) = list_mark(lines[i]).filter(|m| m.0 == ordered && lines[i].len() - lines[i].trim_start().len() <= base + 1) else { break };
                let _ = k;
                let mut item = vec![lines[i].get(w..).unwrap_or("").trim_start()];
                let mut blank = false;
                i += 1;
                while i < lines.len() {
                    let m = lines[i];
                    let mi = m.len() - m.trim_start().len();
                    if m.trim().is_empty() {
                        blank = true;
                        item.push("");
                    } else if mi >= w.min(base + 2) || m.starts_with('\t') {
                        item.push(dedent(m, w));
                    } else if !blank && list_mark(m).is_none() {
                        item.push(m.trim_start());
                    } else {
                        break;
                    }
                    i += 1;
                }
                o.push_str("<li>");
                // Tight items hold plain text, loose ones hold paragraphs.
                let first = item.iter().position(|l| l.trim().is_empty() || list_mark(l).is_some() || l.trim_start().starts_with("```")).unwrap_or(item.len());
                if first > 0 && list_mark(item[0]).is_none() {
                    md_inline(&item[..first].join("\n"), o, 0);
                    md_blocks(&item[first..], o, depth + 1);
                } else {
                    md_blocks(&item, o, depth + 1);
                }
                o.push_str("</li>\n");
            }
            o.push_str(if ordered { "</ol>\n" } else { "</ul>\n" });
            continue;
        }
        if t.contains('|') && lines.get(i + 1).is_some_and(|n| n.contains('-') && n.contains('|') && n.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '))) {
            let cells = |l: &str| l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect::<Vec<_>>();
            o.push_str("<table>");
            let mut k = 0;
            while i < lines.len() && lines[i].contains('|') {
                if k != 1 {
                    let tag = if k == 0 { "th" } else { "td" };
                    o.push_str("<tr>");
                    for c in cells(lines[i]) {
                        let _ = write!(o, "<{tag}>");
                        md_inline(&c, o, 0);
                        let _ = write!(o, "</{tag}>");
                    }
                    o.push_str("</tr>");
                }
                k += 1;
                i += 1;
            }
            o.push_str("</table>\n");
            continue;
        }
        if t.starts_with('<') && t[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') && !is_external(&t[1..]) {
            // Raw HTML runs until a blank line.
            while i < lines.len() && !lines[i].trim().is_empty() {
                o.push_str(lines[i]);
                o.push('\n');
                i += 1;
            }
            continue;
        }
        let from = i;
        i += 1;
        let mut level = 0;
        while i < lines.len() {
            let n = lines[i].trim();
            if n.len() > 1 && (n.bytes().all(|c| c == b'=') || n.bytes().all(|c| c == b'-')) {
                level = if n.starts_with('=') { 1 } else { 2 };
                break;
            }
            if n.is_empty() || n.starts_with(['#', '>']) || n.starts_with("```") || list_mark(lines[i]).is_some() || is_rule(n) {
                break;
            }
            i += 1;
        }
        let mut text = String::new();
        for (k, l) in lines[from..i].iter().enumerate() {
            if k > 0 {
                text.push('\n');
            }
            text.push_str(l.trim_start().trim_end());
            if l.ends_with("  ") || l.ends_with('\\') {
                text = text.trim_end_matches('\\').to_string() + "<br/>";
            }
        }
        if level > 0 {
            heading(o, level, &text);
            i += 1;
        } else {
            o.push_str("<p>");
            md_inline(&text, o, 0);
            o.push_str("</p>\n");
        }
    }
}

pub fn markdown(s: &str, path: Option<&Path>) -> Doc {
    let mut body = s;
    let mut title = String::new();
    // Front matter.
    if let Some(r) = s.strip_prefix("---\n").or(s.strip_prefix("---\r\n"))
        && let Some(e) = r.find("\n---")
    {
        title = r[..e].lines().find_map(|l| l.strip_prefix("title:")).map(|t| t.trim().trim_matches(['"', '\'']).to_string()).unwrap_or_default();
        body = r[e + 4..].trim_start_matches('-');
    }
    let lines: Vec<&str> = body.lines().collect();
    let mut o = String::with_capacity(s.len() * 5 / 4);
    md_blocks(&lines, &mut o, 0);
    let mut d = file(o, path, "Markdown");
    if !title.is_empty() {
        d.title = title;
    } else if let Some(h) = d.blocks.iter().find(|b| b.kind == Kind::Heading(1)) {
        d.title = d.string(h.start, h.end);
    }
    d
}

// ---- saved web pages ----

struct Parts {
    parts: Vec<(String, Vec<u8>)>,
    keys: Vec<String>,
}

impl Resources for Parts {
    fn image(&self, i: u32) -> Option<Vec<u8>> {
        let k = self.keys.get(i as usize)?;
        if let Some(d) = k.strip_prefix("data:") {
            return data_uri(d);
        }
        self.parts.iter().find(|p| p.0 == *k).map(|p| p.1.clone())
    }
}

fn quoted_printable(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if b.get(i + 1) == Some(&b'\r') || b.get(i + 1) == Some(&b'\n') {
                i += if b.get(i + 2) == Some(&b'\n') && b[i + 1] == b'\r' { 3 } else { 2 };
                continue;
            }
            if let Some(v) = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    o
}

pub fn mhtml(b: &[u8]) -> Result<Doc> {
    let bad = Error::Damaged("the saved page cannot be read");
    let find = |b: &[u8], s: &[u8]| memchr::memmem::find(b, s);
    let head = String::from_utf8_lossy(&b[..b.len().min(8192)]).into_owned();
    let Some(at) = head.to_ascii_lowercase().find("boundary=") else { return Err(bad) };
    let mark: String = head[at + 9..].trim_start_matches('"').chars().take_while(|c| !matches!(c, '"' | ';' | '\r' | '\n')).collect();
    let mark = format!("--{mark}");
    let mut parts = Vec::new();
    let mut main: Option<(String, Vec<u8>)> = None;
    let mut r = b;
    while let Some(i) = find(r, mark.as_bytes()) {
        r = &r[i + mark.len()..];
        let end = find(r, mark.as_bytes()).unwrap_or(r.len());
        let p = &r[..end];
        let Some(h) = find(p, b"\r\n\r\n").map(|n| (n, 4)).or_else(|| find(p, b"\n\n").map(|n| (n, 2))) else { continue };
        let heads = String::from_utf8_lossy(&p[..h.0]).replace("\r\n ", " ").replace("\r\n\t", " ");
        let get = |k: &str| heads.lines().find_map(|l| l.split_once(':').filter(|e| e.0.trim().eq_ignore_ascii_case(k)).map(|e| e.1.trim().to_string())).unwrap_or_default();
        let body = &p[h.0 + h.1..];
        let data = match get("Content-Transfer-Encoding").to_ascii_lowercase().as_str() {
            "base64" => base64(body),
            "quoted-printable" => quoted_printable(body),
            _ => body.to_vec(),
        };
        let loc = get("Content-Location");
        let id = get("Content-ID");
        let key = if loc.is_empty() { format!("cid:{}", id.trim_matches(['<', '>'])) } else { loc };
        if main.is_none() && get("Content-Type").to_ascii_lowercase().starts_with("text/html") {
            main = Some((key, data));
        } else {
            parts.push((key, data));
        }
    }
    let Some((base, html)) = main else { return Err(bad) };
    let s = enc::decode(html);
    let sheets: Vec<Arc<Sheet>> = Vec::new();
    let mut bl = Builder::default();
    html::parse(&s, &Context { sheets: &sheets, ..Context::plain(&base) }, &mut bl);
    let mut a = Assembly::new("Web page", vec![bl]);
    let keys = std::mem::take(&mut a.image_keys);
    Ok(a.finish(Box::new(Parts { parts, keys })))
}

/// TCR: a table of 256 strings followed by indexes into it.
pub fn tcr(b: &[u8]) -> Option<String> {
    let mut i = 9;
    let mut table: Vec<&[u8]> = Vec::with_capacity(256);
    for _ in 0..256 {
        let n = *b.get(i)? as usize;
        table.push(b.get(i + 1..i + 1 + n)?);
        i += 1 + n;
    }
    let mut o = Vec::with_capacity(b.len() * 2);
    b[i..].iter().for_each(|c| o.extend_from_slice(table[*c as usize]));
    Some(enc::decode(o))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(d: &Doc) -> Vec<String> {
        d.blocks.iter().map(|b| d.string(b.start, b.end)).collect()
    }

    #[test]
    fn wrapped_text_is_joined() {
        let para = "It was the best of times, it was the worst of times, it was the\nage of wisdom, it was the age of foolishness, it was the epoch of\nbelief, it was the epoch of incredulity, it was the season of Light,\nit was the _season_ of Darkness.\n\n";
        let s = format!("CHAPTER I.\nThe Period\n\n{}* * *\n\n{para}  Roses are red\n    violets are blue\n  and so\n", para.repeat(3));
        let d = plain(&s, "Text");
        let l = lines(&d);
        assert_eq!(l[0], "CHAPTER I.\nThe Period");
        assert!(l[1].starts_with("It was the best") && l[1].ends_with("the season of Darkness.") && !l[1].contains('\n'));
        assert_eq!(d.blocks[4].kind, Kind::Rule);
        assert_eq!(l[6], "Roses are red\n\u{2003}violets are blue\nand so");
        assert_eq!(d.spans_of(1).len(), 1);
    }

    #[test]
    fn unwrapped_text_keeps_lines() {
        let d = plain("First line here.\nSecond line here.\n\nThird.", "Text");
        assert_eq!(lines(&d), ["First line here.", "Second line here.", "Third."]);
    }

    #[test]
    fn chapters() {
        for s in ["Chapter 1", "CHAPTER XII. The End", "Part Two", "Prologue", "\u{7B2C}\u{5341}\u{4E8C}\u{7AE0} \u{6625}", "BOOK I"] {
            assert!(is_chapter(s), "{s}");
        }
        for s in ["Chapter by chapter he read on", "Part of the problem", "Introduction to the matter at hand", "Letter writing is dull", ""] {
            assert!(!is_chapter(s), "{s}");
        }
    }

    #[test]
    fn markdown_blocks() {
        let d = markdown(
            "# Title\n\nSome *em* and **strong** and `a<b` with [link](#two).\n\n- one\n- two\n  - nested\n\n1. first\n2. second\n\n> quote\n> more\n\n```\ncode  here\n```\n\nTwo\n---\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\nsnake_case_name & 2 < 3\n",
            None,
        );
        let l = lines(&d);
        assert_eq!(l, ["Title", "Some em and strong and a<b with link.", "one", "two", "nested", "first", "second", "quote more", "code  here", "Two", "A\tB", "1\t2", "snake_case_name & 2 < 3"]);
        assert_eq!(d.title, "Title");
        assert_eq!(d.links, [Link::Pos(d.blocks[9].start)]);
        assert_eq!(d.blocks[8].kind, Kind::Pre);
        assert_eq!(&*d.markers[d.blocks[6].data as usize], "2.");
        assert_eq!(d.blocks[7].flags & F_QUOTE, F_QUOTE);
    }

    #[test]
    fn saved_page() {
        let m = b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"XX\"\r\n\r\n--XX\r\nContent-Type: text/html\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Location: http://a.b/c.html\r\n\r\n<p>caf=C3=A9 long=\r\n er</p><img src=\"http://a.b/i.gif\">\r\n--XX\r\nContent-Type: image/gif\r\nContent-Transfer-Encoding: base64\r\nContent-Location: http://a.b/i.gif\r\n\r\nR0lGODlhAQABAAAAACw=\r\n--XX--";
        let d = mhtml(m).unwrap();
        assert_eq!(lines(&d)[0], "caf\u{e9} long er");
        assert!(d.res.image(0).unwrap().starts_with(b"GIF89a"));
    }
}
