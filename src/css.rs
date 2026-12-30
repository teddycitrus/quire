//! The small part of CSS that matters once the reader controls fonts and colours:
//! emphasis, alignment, indents, spacing, visibility and page breaks.

use crate::doc::Align;
use std::collections::HashMap;

/// Declared values. `None` means the rule does not mention the property.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Decl {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub under: Option<bool>,
    pub strike: Option<bool>,
    pub mono: Option<bool>,
    pub smallcaps: Option<bool>,
    pub upper: Option<bool>,
    pub hidden: Option<bool>,
    pub block: Option<bool>,
    pub pre: Option<u8>,
    pub align: Option<Align>,
    /// Multiplier on the parent size when positive, on the root size when negative.
    pub size: Option<f32>,
    pub indent: Option<f32>,
    pub top: Option<f32>,
    pub bottom: Option<f32>,
    pub left: Option<f32>,
    pub breaks: Option<bool>,
    pub vert: Option<u8>,
    pub no_marker: Option<bool>,
    pub rtl: Option<bool>,
}

impl Decl {
    pub fn apply(&mut self, o: &Decl) {
        macro_rules! m { ($($f:ident)*) => { $(if o.$f.is_some() { self.$f = o.$f; })* } }
        m!(bold italic under strike mono smallcaps upper hidden block pre align size indent top bottom left breaks vert no_marker rtl);
    }
}

#[derive(Debug, Default)]
struct Compound {
    tag: Option<Box<str>>,
    id: Option<Box<str>>,
    classes: Vec<Box<str>>,
    first_child: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Comb {
    Descendant,
    Child,
    Next,
}

#[derive(Debug)]
struct Rule {
    /// Rightmost compound first.
    parts: Vec<(Compound, Comb)>,
    spec: u32,
    decl: Decl,
}

#[derive(Default, Debug)]
pub struct Sheet {
    rules: Vec<Rule>,
    /// Rules by the class, id or tag of their rightmost part.
    by_key: HashMap<Box<str>, Vec<u32>>,
    any: Vec<u32>,
}

/// What the matcher needs to know about an element.
#[derive(Clone, Copy, Default, Debug)]
pub struct Node<'a> {
    pub tag: &'a str,
    pub class: &'a str,
    pub id: &'a str,
    pub first: bool,
    /// Previous sibling.
    pub prev_tag: &'a str,
    pub prev_class: &'a str,
}

fn hit(c: &Compound, tag: &str, class: &str, id: &str, first: bool) -> bool {
    c.tag.as_deref().is_none_or(|t| t.eq_ignore_ascii_case(tag))
        && c.id.as_deref().is_none_or(|i| i == id)
        && (!c.first_child || first)
        && c.classes.iter().all(|k| class.split_ascii_whitespace().any(|x| x == &**k))
}

fn matches(parts: &[(Compound, Comb)], path: &[Node]) -> bool {
    let Some(((c, _), rest)) = parts.split_first() else { return true };
    let Some((n, up)) = path.split_last() else { return false };
    if !hit(c, n.tag, n.class, n.id, n.first) {
        return false;
    }
    tail(rest, n, up)
}

fn tail(rest: &[(Compound, Comb)], n: &Node, up: &[Node]) -> bool {
    let Some((c, comb)) = rest.first() else { return true };
    match comb {
        Comb::Next => hit(c, n.prev_tag, n.prev_class, "", false) && !n.prev_tag.is_empty() && tail(&rest[1..], &Node::default(), up),
        Comb::Child => matches(rest, up),
        Comb::Descendant => (1..=up.len()).rev().any(|k| matches(rest, &up[..k])),
    }
}

impl Sheet {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Declarations for the last node of `path`, in cascade order.
    pub fn collect(&self, path: &[Node], found: &mut Vec<(u32, u32, Decl)>, layer: u32) {
        let Some(n) = path.last() else { return };
        let mut try_all = |list: &[u32]| {
            for &i in list {
                let r = &self.rules[i as usize];
                if matches(&r.parts, path) {
                    found.push((r.spec, layer + i, r.decl));
                }
            }
        };
        try_all(&self.any);
        if let Some(l) = self.by_key.get(n.tag) {
            try_all(l);
        }
        for c in n.class.split_ascii_whitespace() {
            if let Some(l) = self.by_key.get(c) {
                try_all(l);
            }
        }
        if !n.id.is_empty()
            && let Some(l) = self.by_key.get(n.id)
        {
            try_all(l);
        }
    }

    pub fn parse(&mut self, css: &str) {
        let css = strip_comments(css);
        self.block(&css);
    }

    fn block(&mut self, css: &str) {
        let b = css.as_bytes();
        let mut i = 0;
        while i < b.len() {
            let Some(n) = memchr::memchr2(b'{', b';', &b[i..]) else { return };
            let head = css[i..i + n].trim();
            if b[i + n] == b';' {
                i += n + 1;
                continue;
            }
            let open = i + n;
            let mut depth = 1;
            let mut j = open + 1;
            while j < b.len() && depth > 0 {
                match b[j] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            let body = &css[open + 1..if depth == 0 { j - 1 } else { j }];
            i = j;
            if let Some(at) = head.strip_prefix('@') {
                // Only unconditional screen media is relevant.
                let at = at.to_ascii_lowercase();
                if at.starts_with("media") && !at.contains("amzn-mobi") && !at.contains("print") && !at.contains("not") && !at.contains("width") && !at.contains("prefers") {
                    self.block(body);
                }
                continue;
            }
            let d = declarations(body);
            if d == Decl::default() {
                continue;
            }
            for sel in head.split(',') {
                if let Some((parts, spec)) = selector(sel) {
                    let idx = self.rules.len() as u32;
                    let c = &parts[0].0;
                    let key = c.id.clone().or_else(|| c.classes.first().cloned()).or_else(|| c.tag.clone());
                    match key {
                        Some(k) => self.by_key.entry(k).or_default().push(idx),
                        None => self.any.push(idx),
                    }
                    self.rules.push(Rule { parts, spec, decl: d });
                }
            }
        }
    }
}

fn strip_comments(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.contains("/*") {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut r = s;
    while let Some(i) = r.find("/*") {
        out.push_str(&r[..i]);
        r = r[i + 2..].find("*/").map_or("", |e| &r[i + 2 + e + 2..]);
    }
    out.push_str(r);
    out.into()
}

fn selector(s: &str) -> Option<(Vec<(Compound, Comb)>, u32)> {
    let spaced;
    let s = if s.contains(['>', '+']) {
        spaced = s.replace('>', " > ").replace('+', " + ");
        &spaced
    } else {
        s
    };
    let mut parts: Vec<(Compound, Comb)> = Vec::new();
    let mut spec = 0;
    let mut comb = Comb::Descendant;
    for w in s.split_ascii_whitespace() {
        match w {
            ">" => comb = Comb::Child,
            "+" => comb = Comb::Next,
            _ => {
                let c = compound(w, &mut spec)?;
                // The combinator is stored on the left-hand side it leads to.
                if let Some(l) = parts.last_mut() {
                    l.1 = comb;
                }
                parts.push((c, Comb::Descendant));
                comb = Comb::Descendant;
            }
        }
    }
    parts.reverse();
    (!parts.is_empty() && parts.len() < 9).then_some((parts, spec))
}

fn compound(w: &str, spec: &mut u32) -> Option<Compound> {
    let mut c = Compound::default();
    let end = w.find(['.', '#', ':', '[']).unwrap_or(w.len());
    let tag = &w[..end];
    let tag = tag.rsplit_once('|').map_or(tag, |t| t.1);
    if !tag.is_empty() && tag != "*" {
        c.tag = Some(tag.to_ascii_lowercase().into());
        *spec += 1;
    }
    let mut r = &w[end..];
    while !r.is_empty() {
        let k = r.as_bytes()[0];
        let e = r[1..].find(['.', '#', ':', '[']).map_or(r.len(), |e| e + 1);
        let v = &r[1..e];
        match k {
            b'.' if !v.is_empty() => {
                c.classes.push(v.into());
                *spec += 100;
            }
            b'#' if !v.is_empty() => {
                c.id = Some(v.into());
                *spec += 10_000;
            }
            b':' if v == "first-child" => {
                c.first_child = true;
                *spec += 100;
            }
            // Anything else would match too broadly if ignored, so drop the rule.
            _ => return None,
        }
        r = &r[e..];
    }
    Some(c)
}

pub fn length(v: &str) -> Option<f32> {
    let v = v.trim();
    if v == "0" {
        return Some(0.0);
    }
    let n = v.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))?;
    let x: f32 = v[..n].parse().ok()?;
    Some(match &v[n..] {
        "em" | "rem" => x,
        "px" => x / 16.0,
        "pt" => x / 12.0,
        "%" => x * 0.3,
        "ex" | "ch" => x * 0.5,
        "in" => x * 6.0,
        "cm" => x * 2.36,
        "mm" => x * 0.236,
        "pc" => x,
        "vh" | "vw" => x * 0.4,
        _ => return None,
    })
}

fn size(v: &str) -> Option<f32> {
    Some(match v {
        "xx-small" => -0.6,
        "x-small" => -0.75,
        "small" => -0.89,
        "medium" => -1.0,
        "large" => -1.2,
        "x-large" => -1.5,
        "xx-large" => -2.0,
        "smaller" => 0.83,
        "larger" => 1.2,
        "inherit" | "initial" => return None,
        _ => {
            let n = v.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
            let x: f32 = v[..n].parse().ok()?;
            match &v[n..] {
                "em" => x,
                "%" => x / 100.0,
                "rem" => -x,
                "px" => -x / 16.0,
                "pt" => -x / 12.0,
                _ => return None,
            }
        }
    })
    .filter(|v| *v != 0.0)
}

pub fn declarations(body: &str) -> Decl {
    let mut d = Decl::default();
    for item in body.split(';') {
        let Some((k, v)) = item.split_once(':') else { continue };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim().to_ascii_lowercase();
        let v = v.strip_suffix("!important").unwrap_or(&v).trim();
        match k.as_str() {
            "font-weight" => d.bold = Some(v.starts_with("bold") || v.parse::<u32>().is_ok_and(|n| n >= 600)),
            "font-style" => d.italic = Some(v == "italic" || v.starts_with("oblique")),
            "font-variant" | "font-variant-caps" => d.smallcaps = Some(v.contains("small-caps")),
            "font-family" => d.mono = Some(v.contains("mono") || v.contains("courier") || v.contains("consolas")),
            "font-size" => d.size = size(v),
            "font" => {
                if v.contains("italic") {
                    d.italic = Some(true);
                }
                if v.contains("bold") {
                    d.bold = Some(true);
                }
                if v.contains("small-caps") {
                    d.smallcaps = Some(true);
                }
            }
            "text-decoration" | "text-decoration-line" => {
                d.under = Some(v.contains("underline"));
                d.strike = Some(v.contains("line-through"));
            }
            "text-transform" => d.upper = Some(v == "uppercase"),
            "text-align" => {
                d.align = match v {
                    "center" | "-webkit-center" => Some(Align::Center),
                    "right" | "end" => Some(Align::Right),
                    "left" | "justify" | "start" => Some(Align::Auto),
                    _ => None,
                }
            }
            "text-indent" => d.indent = length(v),
            "margin-top" | "padding-top" => d.top = length(v).or(d.top),
            "margin-bottom" | "padding-bottom" => d.bottom = length(v).or(d.bottom),
            "margin-left" => d.left = length(v),
            "margin" => {
                let p: Vec<&str> = v.split_ascii_whitespace().collect();
                if let Some(t) = p.first() {
                    d.top = length(t);
                    d.bottom = length(p.get(2).unwrap_or(t));
                    if let Some(l) = p.get(3).or(p.get(1)).or(p.first())
                        && *l != "auto"
                    {
                        d.left = length(l);
                    }
                }
            }
            "display" => {
                d.hidden = Some(v == "none");
                d.block = match v {
                    "block" | "flex" | "grid" | "list-item" => Some(true),
                    "inline" | "inline-block" => Some(false),
                    _ => None,
                };
            }
            "visibility" if v == "hidden" => d.hidden = Some(true),
            "white-space" => {
                d.pre = Some(match v {
                    "pre" | "pre-wrap" | "break-spaces" => 1,
                    "pre-line" => 2,
                    _ => 0,
                })
            }
            "page-break-before" | "break-before" => d.breaks = Some(matches!(v, "always" | "page" | "left" | "right" | "recto" | "verso")),
            "vertical-align" => {
                d.vert = Some(match v {
                    "super" | "top" | "text-top" => 1,
                    "sub" => 2,
                    _ => 0,
                })
            }
            "list-style" | "list-style-type" => d.no_marker = Some(v.contains("none")),
            "direction" => d.rtl = Some(v == "rtl"),
            _ => {}
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(css: &str, path: &[Node]) -> Decl {
        let mut s = Sheet::default();
        s.parse(css);
        let mut v = Vec::new();
        s.collect(path, &mut v, 0);
        v.sort_by_key(|t| (t.0, t.1));
        let mut d = Decl::default();
        v.iter().for_each(|t| d.apply(&t.2));
        d
    }

    #[test]
    fn cascade_and_combinators() {
        let css = "/* x */ p { text-indent: 1.5em } .a p { text-align:center } div > p.b { font-weight: 700 } h2 + p { text-indent: 0 }
                   @media print { p { display:none } } p:hover { display: none } #z { font-style: italic }";
        let div = Node { tag: "div", class: "a", ..Default::default() };
        let p = Node { tag: "p", class: "b c", ..Default::default() };
        let d = get(css, &[div, p]);
        assert_eq!((d.indent, d.align, d.bold, d.hidden), (Some(1.5), Some(Align::Center), Some(true), None));
        let d = get(css, &[Node { tag: "p", prev_tag: "h2", ..Default::default() }]);
        assert_eq!(d.indent, Some(0.0));
        assert_eq!(get(css, &[Node { tag: "i", id: "z", ..Default::default() }]).italic, Some(true));
        assert_eq!(get(css, &[Node { tag: "p", ..Default::default() }]).bold, None);
    }
}
