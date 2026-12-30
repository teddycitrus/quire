//! A forgiving tokenizer shared by HTML, XHTML, OPF, NCX, FB2, DOCX and ODT.
//! It never fails: malformed markup degrades to text.

use std::borrow::Cow;

pub enum Tok<'a> {
    Open {
        name: &'a str,
        attrs: &'a str,
        empty: bool,
    },
    Close(&'a str),
    /// Still escaped.
    Text(&'a str),
    /// Literal.
    CData(&'a str),
}

pub struct Lexer<'a> {
    s: &'a str,
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(s: &'a str) -> Self {
        Lexer { s, pos: 0 }
    }

    /// Jump past everything up to `</name`, returning what was skipped.
    pub fn raw_until_close(&mut self, name: &str) -> &'a str {
        let b = self.s.as_bytes();
        let from = self.pos;
        let mut i = from;
        while let Some(n) = memchr::memmem::find(&b[i..], b"</") {
            i += n;
            if b.get(i + 2..i + 2 + name.len()).is_some_and(|t| t.eq_ignore_ascii_case(name.as_bytes())) {
                self.pos = i;
                return &self.s[from..i];
            }
            i += 2;
        }
        self.pos = b.len();
        &self.s[from..]
    }

    /// Skip the rest of an element that was just opened, including nested elements of
    /// the same name.
    pub fn skip_element(&mut self, name: &str) {
        let mut depth = 1;
        while let Some(t) = self.next() {
            match t {
                Tok::Open { name: n, empty: false, .. } if n.eq_ignore_ascii_case(name) => depth += 1,
                Tok::Close(n) if n.eq_ignore_ascii_case(name) => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// Collect the text content of an element that was just opened.
    pub fn text_of(&mut self, name: &str) -> String {
        let mut out = String::new();
        let mut depth = 1;
        while let Some(t) = self.next() {
            match t {
                Tok::Open { name: n, empty: false, .. } if n.eq_ignore_ascii_case(name) => depth += 1,
                Tok::Close(n) if n.eq_ignore_ascii_case(name) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Text(t) => out.push_str(&unescape(t)),
                Tok::CData(t) => out.push_str(t),
                _ => {}
            }
        }
        out
    }
}

impl<'a> Iterator for Lexer<'a> {
    type Item = Tok<'a>;
    fn next(&mut self) -> Option<Tok<'a>> {
        let b = self.s.as_bytes();
        loop {
            let at = self.pos;
            if at >= b.len() {
                return None;
            }
            if b[at] != b'<' {
                let end = memchr::memchr(b'<', &b[at..]).map_or(b.len(), |n| at + n);
                self.pos = end;
                return Some(Tok::Text(&self.s[at..end]));
            }
            let skip_to = |pat: &str, from: usize| memchr::memmem::find(&b[from.min(b.len())..], pat.as_bytes()).map_or(b.len(), |n| from + n + pat.len());
            match b.get(at + 1) {
                Some(b'!') if self.s[at..].starts_with("<!--") => self.pos = skip_to("-->", at + 4),
                Some(b'!') if self.s[at..].starts_with("<![CDATA[") => {
                    let end = skip_to("]]>", at + 9);
                    self.pos = end;
                    let stop = if self.s[..end].ends_with("]]>") { end - 3 } else { end };
                    return Some(Tok::CData(&self.s[(at + 9).min(stop)..stop]));
                }
                Some(b'!') => {
                    // A doctype may contain an internal subset with its own brackets.
                    let end = skip_to(">", at);
                    self.pos = if self.s[at..end].contains('[') { skip_to("]>", at) } else { end };
                }
                Some(b'?') => self.pos = skip_to(">", at),
                Some(b'/') => {
                    let end = skip_to(">", at);
                    self.pos = end;
                    return Some(Tok::Close(self.s[at + 2..end].trim_end_matches('>').trim()));
                }
                Some(c) if c.is_ascii_alphabetic() || *c == b'_' => {
                    let mut i = at + 1;
                    while i < b.len() && !matches!(b[i], b' ' | b'\n' | b'\t' | b'\r' | b'>' | b'/' | 12) {
                        i += 1;
                    }
                    let name = &self.s[at + 1..i];
                    let from = i;
                    let mut quote = 0;
                    while i < b.len() {
                        let c = b[i];
                        if quote != 0 {
                            if c == quote {
                                quote = 0;
                            }
                        } else if c == b'>' {
                            break;
                        } else if (c == b'"' || c == b'\'') && b[from..i].iter().rev().find(|c| !c.is_ascii_whitespace()) == Some(&b'=') {
                            quote = c;
                        }
                        i += 1;
                    }
                    let mut attrs = &self.s[from..i.min(b.len())];
                    self.pos = (i + 1).min(b.len());
                    let empty = attrs.ends_with('/');
                    if empty {
                        attrs = &attrs[..attrs.len() - 1];
                    }
                    return Some(Tok::Open { name, attrs, empty });
                }
                _ => {
                    // A stray "<" is text.
                    let end = memchr::memchr(b'<', &b[at + 1..]).map_or(b.len(), |n| at + 1 + n);
                    self.pos = end;
                    return Some(Tok::Text(&self.s[at..end]));
                }
            }
        }
    }
}

pub struct Attrs<'a>(pub &'a str);

impl<'a> Iterator for Attrs<'a> {
    type Item = (&'a str, &'a str);
    fn next(&mut self) -> Option<Self::Item> {
        let s = self.0.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if s.is_empty() {
            return None;
        }
        let n = s.find(|c: char| c == '=' || c.is_ascii_whitespace()).unwrap_or(s.len());
        let name = &s[..n];
        let rest = s[n..].trim_start();
        let Some(v) = rest.strip_prefix('=') else {
            self.0 = if n == 0 { "" } else { rest };
            return Some((name, ""));
        };
        let v = v.trim_start();
        let q = v.as_bytes().first().copied().unwrap_or(b' ');
        if q == b'"' || q == b'\'' {
            let end = v[1..].find(q as char).map_or(v.len(), |e| e + 1);
            self.0 = v.get(end + 1..).unwrap_or("");
            Some((name, &v[1..end]))
        } else {
            let end = v.find(|c: char| c.is_ascii_whitespace()).unwrap_or(v.len());
            self.0 = &v[end..];
            Some((name, &v[..end]))
        }
    }
}

pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, l)| l)
}

/// Attribute by exact name.
pub fn attr<'a>(attrs: &'a str, name: &str) -> Option<Cow<'a, str>> {
    Attrs(attrs).find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| unescape(v))
}

/// Attribute by name, ignoring any namespace prefix.
pub fn attr_local<'a>(attrs: &'a str, name: &str) -> Option<Cow<'a, str>> {
    Attrs(attrs).find(|(k, _)| local(k).eq_ignore_ascii_case(name)).map(|(_, v)| unescape(v))
}

pub fn unescape(s: &str) -> Cow<'_, str> {
    let Some(first) = memchr::memchr(b'&', s.as_bytes()) else {
        return Cow::Borrowed(s);
    };
    let mut out = String::with_capacity(s.len());
    out.push_str(&s[..first]);
    let mut rest = &s[first..];
    while let Some(i) = memchr::memchr(b'&', rest.as_bytes()) {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = rest.bytes().take(12).position(|c| !(c.is_ascii_alphanumeric() || c == b'#')).unwrap_or(rest.len().min(12));
        let name = &rest[..end];
        let ch = if let Some(n) = name.strip_prefix('#') {
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok(),
                None => n.parse().ok(),
            };
            v.and_then(|v| if (0x80..0xA0).contains(&v) { Some(crate::enc::CP1252[v as usize - 0x80]) } else { char::from_u32(v) }).filter(|c| *c != '\0')
        } else {
            entity(name)
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end..];
                rest = rest.strip_prefix(';').unwrap_or(rest);
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn entity(n: &str) -> Option<char> {
    ENTITIES.binary_search_by(|(k, _)| k.as_bytes().cmp(n.as_bytes())).ok().map(|i| ENTITIES[i].1)
}

include!("entities.rs");
