//! Lays out one block at a time with DirectWrite.

use crate::doc::*;
use crate::hyphen::Hyphenator;
use crate::look::Look;
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::*;

/// A hyphen and the places it goes.
pub type Dashes = (IDWriteTextLayout, Box<[(f32, f32)]>);

/// A run of laid out text: a paragraph, or one table cell.
pub struct Part {
    pub layout: IDWriteTextLayout,
    pub x: f32,
    /// Position and height inside the block. Long paragraphs are stacks of parts.
    pub y: f32,
    pub h: f32,
    pub w: f32,
    /// Document range.
    pub start: u32,
    pub end: u32,
    /// Offsets (relative to `start`) before which a soft hyphen was inserted.
    shy: Box<[u32]>,
    /// Inline pictures: layout offset, image index, width, height.
    pub pics: Box<[(u32, u32, f32, f32)]>,
    /// Hyphens to draw at line ends. DirectWrite breaks at soft hyphens but never shows
    /// them, so they are drawn separately and hang slightly into the margin.
    pub dashes: Option<Dashes>,
}

impl Part {
    /// Document position to layout position.
    pub fn to_layout(&self, pos: u32) -> u32 {
        let p = pos.clamp(self.start, self.end) - self.start;
        p + self.shy.partition_point(|s| *s <= p) as u32
    }
    pub fn to_doc(&self, at: u32) -> u32 {
        // `shy[i] + i` is where the i-th inserted hyphen sits in the layout.
        let (mut lo, mut hi) = (0, self.shy.len());
        while lo < hi {
            let m = (lo + hi) / 2;
            if self.shy[m] + (m as u32) < at { lo = m + 1 } else { hi = m }
        }
        (self.start + at - lo as u32).min(self.end)
    }
    /// Selection rectangles relative to the part's origin.
    pub fn rects(&self, a: u32, b: u32, out: &mut Vec<DWRITE_HIT_TEST_METRICS>) {
        out.clear();
        let (a, b) = (self.to_layout(a), self.to_layout(b));
        if a >= b {
            return;
        }
        unsafe {
            let mut n = 0;
            out.resize(8, DWRITE_HIT_TEST_METRICS::default());
            if self.layout.HitTestTextRange(a, b - a, 0.0, 0.0, Some(out), &mut n).is_err() && n > out.len() as u32 {
                out.resize(n as usize, DWRITE_HIT_TEST_METRICS::default());
                let _ = self.layout.HitTestTextRange(a, b - a, 0.0, 0.0, Some(out), &mut n);
            }
            out.truncate(n as usize);
        }
    }
    /// Nearest text position to a point, and whether the point is really on text.
    pub fn hit(&self, x: f32, y: f32) -> (u32, bool, bool) {
        let (mut trail, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = self.layout.HitTestPoint(x, y, &mut trail, &mut inside, &mut m);
        }
        (self.to_doc(m.textPosition), trail.as_bool(), inside.as_bool())
    }
}

/// Paragraphs beyond twice this many UTF-16 units are split for drawing.
const CHUNK: u32 = 1200;

pub enum Body {
    Text(Box<[Part]>),
    Picture { image: u32, w: f32, h: f32, x: f32 },
    Rule,
}

pub struct Laid {
    /// Space above, already scaled to the current text size.
    pub gap: f32,
    pub inset: f32,
    pub w: f32,
    pub h: f32,
    /// Top of every line plus the bottom of the last.
    pub lines: Box<[f32]>,
    pub body: Body,
    pub marker: Option<(IDWriteTextLayout, f32)>,
    pub used: Cell<u32>,
}

impl Laid {
    pub fn line_count(&self) -> usize {
        self.lines.len() - 1
    }
    pub fn parts(&self) -> &[Part] {
        match &self.body {
            Body::Text(p) => p,
            _ => &[],
        }
    }
    /// The table cell or stretch of text under a point.
    pub fn part_at(&self, x: f32, y: f32) -> Option<&Part> {
        self.parts().iter().rev().find(|p| p.x <= x && p.y <= y).or(self.parts().iter().rev().find(|p| p.y <= y)).or(self.parts().first())
    }

    /// Line containing a document position.
    pub fn line_of(&self, pos: u32) -> usize {
        let Some(p) = self.parts().iter().rev().find(|p| p.start <= pos).or(self.parts().first()) else { return 0 };
        let (mut x, mut y) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = p.layout.HitTestTextPosition(p.to_layout(pos), false, &mut x, &mut y, &mut m);
        }
        self.line_at(p.y + m.top + m.height / 2.0)
    }
    pub fn line_at(&self, y: f32) -> usize {
        self.lines.partition_point(|t| *t <= y).saturating_sub(1).min(self.line_count() - 1)
    }
    /// First document position on a line.
    pub fn line_start(&self, l: usize) -> Option<u32> {
        if l == 0 {
            return Some(self.parts().first()?.start);
        }
        let y = (self.lines[l] + self.lines[l + 1]) / 2.0;
        let p = self.part_at(0.0, y)?;
        Some(p.hit(0.0, y - p.y).0)
    }
}

/// Raised or lowered small text, drawn as a single inline object so that it never
/// disturbs the line spacing.
#[implement(IDWriteInlineObject)]
struct Script {
    layout: IDWriteTextLayout,
    w: f32,
    h: f32,
    base: f32,
    shift: f32,
}

impl IDWriteInlineObject_Impl for Script_Impl {
    fn Draw(&self, cx: *const core::ffi::c_void, r: Ref<IDWriteTextRenderer>, x: f32, y: f32, _: BOOL, _: BOOL, fx: Ref<IUnknown>) -> Result<()> {
        unsafe {
            if let Some(f) = fx.as_ref() {
                self.layout.SetDrawingEffect(f, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX })?;
            }
            self.layout.Draw(Some(cx), r.as_ref(), x, y - self.shift)
        }
    }
    fn GetMetrics(&self) -> Result<DWRITE_INLINE_OBJECT_METRICS> {
        Ok(DWRITE_INLINE_OBJECT_METRICS { width: self.w, height: self.h, baseline: self.base, supportsSideways: false.into() })
    }
    fn GetOverhangMetrics(&self) -> Result<DWRITE_OVERHANG_METRICS> {
        Ok(DWRITE_OVERHANG_METRICS { top: self.shift.max(0.0), bottom: (-self.shift).max(0.0), ..Default::default() })
    }
    fn GetBreakConditions(&self, before: *mut DWRITE_BREAK_CONDITION, after: *mut DWRITE_BREAK_CONDITION) -> Result<()> {
        unsafe {
            // A note mark stays attached to the word before it.
            *before = DWRITE_BREAK_CONDITION_MAY_NOT_BREAK;
            *after = DWRITE_BREAK_CONDITION_NEUTRAL;
        }
        Ok(())
    }
}

/// Reserves room for an inline picture. The view draws the picture itself.
#[implement(IDWriteInlineObject)]
struct Hole {
    w: f32,
    h: f32,
    base: f32,
}

impl IDWriteInlineObject_Impl for Hole_Impl {
    fn Draw(&self, _: *const core::ffi::c_void, _: Ref<IDWriteTextRenderer>, _: f32, _: f32, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
    fn GetMetrics(&self) -> Result<DWRITE_INLINE_OBJECT_METRICS> {
        Ok(DWRITE_INLINE_OBJECT_METRICS { width: self.w, height: self.h, baseline: self.base, supportsSideways: false.into() })
    }
    fn GetOverhangMetrics(&self) -> Result<DWRITE_OVERHANG_METRICS> {
        Ok(DWRITE_OVERHANG_METRICS::default())
    }
    fn GetBreakConditions(&self, before: *mut DWRITE_BREAK_CONDITION, after: *mut DWRITE_BREAK_CONDITION) -> Result<()> {
        unsafe {
            *before = DWRITE_BREAK_CONDITION_NEUTRAL;
            *after = DWRITE_BREAK_CONDITION_NEUTRAL;
        }
        Ok(())
    }
}

/// Everything about the current look that block layout needs, resolved once per change.
pub struct Typesetter {
    dw: IDWriteFactory3,
    format: IDWriteTextFormat,
    mono: HSTRING,
    /// Ascent and descent as a fraction of the font size.
    ascent: f32,
    descent: f32,
    line_gap: f32,
    pub link: ID2D1SolidColorBrush,
    pub hyphens: Option<Rc<Hyphenator>>,
    text: Vec<u16>,
    /// Device pixels per DIP.
    scale: f32,
    dash: Option<(u8, IDWriteTextLayout)>,
}

fn family_metrics(dw: &IDWriteFactory3, family: &HSTRING) -> Option<(f32, f32, f32)> {
    unsafe {
        let mut fonts: Option<IDWriteFontCollection> = None;
        dw.cast::<IDWriteFactory>().ok()?.GetSystemFontCollection(&mut fonts, false).ok()?;
        let fonts = fonts?;
        let (mut i, mut ok) = (0, BOOL(0));
        fonts.FindFamilyName(family, &mut i, &mut ok).ok()?;
        if !ok.as_bool() {
            return None;
        }
        let f = fonts.GetFontFamily(i).ok()?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).ok()?;
        let mut m = DWRITE_FONT_METRICS::default();
        f.GetMetrics(&mut m);
        let u = m.designUnitsPerEm as f32;
        Some((m.ascent as f32 / u, m.descent as f32 / u, m.lineGap as f32 / u))
    }
}

pub fn has_font(dw: &IDWriteFactory3, family: &str) -> bool {
    family_metrics(dw, &HSTRING::from(family)).is_some()
}

fn is_rtl(t: &[u16]) -> bool {
    // The first strong character decides, as in the Unicode bidi algorithm.
    for &c in t.iter().take(200) {
        if matches!(c, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFC) {
            return true;
        }
        if matches!(c, 0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x370..=0x52F) || c > 0x3000 {
            return false;
        }
    }
    false
}

impl Typesetter {
    pub fn new(dw: &IDWriteFactory3, look: &Look, link: ID2D1SolidColorBrush, lang: &str, scale: f32) -> Result<Typesetter> {
        let family = HSTRING::from(look.font.as_str());
        let (family, (ascent, descent, line_gap)) = match family_metrics(dw, &family) {
            Some(m) => (family, m),
            None => (HSTRING::from("Georgia"), (0.917, 0.219, 0.0)),
        };
        let locale = HSTRING::from(if lang.is_empty() { "en-us" } else { lang });
        let format = unsafe { dw.CreateTextFormat(&family, None, DWRITE_FONT_WEIGHT(look.weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, look.size, &locale)? };
        let mono = HSTRING::from(if has_font(dw, "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" });
        let hyphens = if look.hyphenate { Hyphenator::for_language(lang) } else { None };
        Ok(Typesetter { dw: dw.clone(), format, mono, ascent, descent, line_gap, link, hyphens, text: Vec::new(), scale, dash: None })
    }

    /// Whole device pixels, so lines keep even gaps while scrolling.
    fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    /// Lay out `start..end` of block `i` in a column `w` wide.
    fn part(&mut self, d: &Doc, look: &Look, i: usize, start: u32, end: u32, x: f32, w: f32, indent: f32, bold: bool, pic: &dyn Fn(u32) -> (f32, f32)) -> Result<Part> {
        let b = &d.blocks[i];
        let size = look.size * b.scale as f32 / SCALE_ONE as f32;
        let src = d.slice(start, end);
        let spans = d.spans_of(i);
        let rtl = b.flags & F_RTL != 0 || is_rtl(src);
        let body = matches!(b.kind, Kind::Para) && b.align == Align::Auto;
        let all = DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX };

        // Hyphenation and small capitals need an edited copy; other text is used in place.
        let mut shy: Vec<u32> = Vec::new();
        let caps = spans.iter().any(|s| s.flags & SMALLCAPS != 0);
        let hy = self.hyphens.clone().filter(|_| body && src.len() > 20);
        self.text.clear();
        if hy.is_some() || caps {
            self.text.extend_from_slice(src);
        }
        let mut small: Vec<(u32, u32)> = Vec::new();
        if caps {
            for s in spans.iter().filter(|s| s.flags & SMALLCAPS != 0) {
                for k in s.start.max(start)..s.end.min(end) {
                    let j = (k - start) as usize;
                    let c = self.text[j];
                    if let Some(l) = char::from_u32(c as u32).filter(|c| c.is_lowercase()) {
                        let mut u = l.to_uppercase();
                        if let (Some(u), None) = (u.next(), u.next())
                            && (u as u32) < 0x1_0000
                        {
                            self.text[j] = u as u16;
                        }
                        match small.last_mut() {
                            Some(r) if r.1 == j as u32 => r.1 += 1,
                            _ => small.push((j as u32, j as u32 + 1)),
                        }
                    }
                }
            }
        }
        if let Some(h) = &hy {
            h.points(src, &mut shy);
            if !shy.is_empty() {
                let mut out = Vec::with_capacity(src.len() + shy.len());
                let mut from = 0;
                for &p in &shy {
                    out.extend_from_slice(&self.text[from..p as usize]);
                    out.push(0xAD);
                    from = p as usize;
                }
                out.extend_from_slice(&self.text[from..]);
                self.text = out;
            }
        }
        let text: &[u16] = if self.text.is_empty() { src } else { &self.text };
        let mut part =
            unsafe { Part { layout: self.dw.CreateTextLayout(text, &self.format, w.max(8.0), 1e7)?, x, y: 0.0, h: f32::MAX, w, start, end, shy: shy.into(), pics: Box::default(), dashes: None } };
        let l = &part.layout;
        let mut pics: Vec<(u32, u32, f32, f32)> = Vec::new();
        unsafe {
            if b.scale != SCALE_ONE {
                l.SetFontSize(size, all)?;
            }
            if bold {
                l.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, all)?;
            }
            if rtl {
                l.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
            }
            l.SetTextAlignment(match b.align {
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right if rtl => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Align::Auto if body && look.justify => DWRITE_TEXT_ALIGNMENT_JUSTIFIED,
                _ => DWRITE_TEXT_ALIGNMENT_LEADING,
            })?;
            let letter = look.letter * size;
            let l1: IDWriteTextLayout1 = l.cast()?;
            if letter != 0.0 {
                l1.SetCharacterSpacing(0.0, letter, 0.0, all)?;
            }
            // DirectWrite has no first line indent, but space before the first letter
            // looks and measures exactly the same.
            if indent > 0.0 && !rtl {
                l1.SetCharacterSpacing(indent, letter, 0.0, DWRITE_TEXT_RANGE { startPosition: 0, length: 1 })?;
            }
            let mut uneven = false;
            let weight = DWRITE_FONT_WEIGHT((look.weight as i32 + 300).clamp(600, 900));
            for s in spans {
                let (a, z) = (s.start.max(start), s.end.min(end));
                if a >= z {
                    continue;
                }
                let r0 = part.to_layout(a);
                let r = DWRITE_TEXT_RANGE { startPosition: r0, length: part.to_layout(z) - r0 };
                if s.flags & IMAGE != 0 {
                    let (nw, nh) = pic(s.link);
                    let k = (w * 0.9 / nw).min(look.size * 12.0 / nh).min(1.0);
                    // Tiny pictures stand in for characters, so let them follow the text size.
                    let k = if nh < 40.0 { (look.size / 16.0).min(w * 0.9 / nw) } else { k };
                    let (pw, ph) = (nw * k, nh * k);
                    uneven |= ph > size * look.line;
                    let o: IDWriteInlineObject = Hole { w: pw, h: ph, base: (ph * 0.5 + size * 0.3).min(ph) }.into();
                    l.SetInlineObject(&o, r)?;
                    pics.push((r0, s.link, pw, ph));
                    continue;
                }
                let fs = look.size * s.scale as f32 / SCALE_ONE as f32;
                if s.flags & (SUP | SUB) != 0 {
                    self.script(d, look, s, a, z, fs, l, r)?;
                    continue;
                }
                if s.scale != b.scale {
                    l.SetFontSize(fs, r)?;
                    uneven |= fs > size * 1.15;
                }
                if s.flags & BOLD != 0 {
                    l.SetFontWeight(weight, r)?;
                }
                if s.flags & ITALIC != 0 {
                    l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r)?;
                }
                if s.flags & MONO != 0 {
                    l.SetFontFamilyName(&self.mono, r)?;
                }
                if s.flags & UNDER != 0 {
                    l.SetUnderline(true, r)?;
                }
                if s.flags & STRIKE != 0 {
                    l.SetStrikethrough(true, r)?;
                }
                if s.link != NONE && !matches!(d.links[s.link as usize], Link::Dead) {
                    l.SetDrawingEffect(&self.link, r)?;
                }
            }
            for (a, z) in small {
                let (a, z) = (part.to_layout(start + a), part.to_layout(start + z));
                l.SetFontSize(size * 0.8, DWRITE_TEXT_RANGE { startPosition: a, length: z - a })?;
            }
            // Headings read better set tighter than body text.
            let ratio = if matches!(b.kind, Kind::Heading(_)) { look.line.min(1.3) } else { look.line };
            if uneven {
                // Lines without anything oversized come out as tall as everywhere else.
                let k = (ratio / (self.ascent + self.descent + self.line_gap)).max(1.0);
                l.cast::<IDWriteTextLayout3>()?.SetLineSpacing(&DWRITE_LINE_SPACING { method: DWRITE_LINE_SPACING_METHOD_PROPORTIONAL, height: k, baseline: k, ..Default::default() })?;
            } else {
                let lh = self.snap(size * ratio);
                l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, (lh - (self.ascent + self.descent) * size) / 2.0 + self.ascent * size)?;
            }
        }
        part.pics = pics.into();
        if !part.shy.is_empty() {
            part.dashes = self.dashes(&part, size, b.scale, look);
        }
        Ok(part)
    }

    fn dashes(&mut self, p: &Part, size: f32, scale: u8, look: &Look) -> Option<Dashes> {
        let mut out = Vec::new();
        let (mut at, mut y, mut k) = (0u32, 0.0, 0usize);
        let lh = self.snap(size * look.line);
        let base = (lh - (self.ascent + self.descent) * size) / 2.0 + self.ascent * size;
        with_lines(&p.layout, |lines| {
            for l in &lines[..lines.len() - 1] {
                at += l.length;
                // Only a line that was split inside a word ends with an inserted hyphen.
                while p.shy.get(k).is_some_and(|s| s + (k as u32) + 1 < at) {
                    k += 1;
                }
                if p.shy.get(k).is_some_and(|s| s + (k as u32) + 1 == at) {
                    let (mut x, mut ty) = (0.0, 0.0);
                    let mut m = DWRITE_HIT_TEST_METRICS::default();
                    if unsafe { p.layout.HitTestTextPosition(at - 1, false, &mut x, &mut ty, &mut m) }.is_ok() {
                        out.push((x, y + l.baseline - base));
                    }
                }
                y += l.height;
            }
        });
        if out.is_empty() {
            return None;
        }
        if self.dash.as_ref().is_none_or(|d| d.0 != scale) {
            let l = unsafe { self.dw.CreateTextLayout(&[0x2D], &self.format, 100.0, 100.0).ok()? };
            unsafe {
                l.SetFontSize(size, DWRITE_TEXT_RANGE { startPosition: 0, length: 1 }).ok()?;
                l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, base).ok()?;
            }
            self.dash = Some((scale, l));
        }
        Some((self.dash.as_ref()?.1.clone(), out.into()))
    }

    unsafe fn script(&self, d: &Doc, look: &Look, s: &Span, a: u32, z: u32, fs: f32, l: &IDWriteTextLayout, r: DWRITE_TEXT_RANGE) -> Result<()> {
        unsafe {
            let t = self.dw.CreateTextLayout(d.slice(a, z), &self.format, 400.0, 1e4)?;
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX };
            t.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            t.SetFontSize(fs * 0.68, all)?;
            if s.flags & BOLD != 0 {
                t.SetFontWeight(DWRITE_FONT_WEIGHT((look.weight as i32 + 300).clamp(600, 900)), all)?;
            }
            if s.flags & ITALIC != 0 {
                t.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, all)?;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            t.GetMetrics(&mut m)?;
            let mut lm = [DWRITE_LINE_METRICS::default(); 1];
            let mut n = 0;
            let _ = t.GetLineMetrics(Some(&mut lm), &mut n);
            let shift = if s.flags & SUP != 0 { fs * 0.36 } else { -fs * 0.14 };
            let o: IDWriteInlineObject = Script { layout: t, w: m.widthIncludingTrailingWhitespace, h: m.height, base: lm[0].baseline, shift }.into();
            l.SetInlineObject(&o, r)?;
            if s.link != NONE && !matches!(d.links[s.link as usize], Link::Dead) {
                l.SetDrawingEffect(&self.link, r)?;
            }
            Ok(())
        }
    }

    /// Lay out block `i` for a column of width `col` on a page `page_h` tall.
    pub fn block(&mut self, d: &Doc, look: &Look, i: usize, col: f32, page_h: f32, pic: &dyn Fn(u32) -> (f32, f32)) -> Laid {
        let mut l = self.measure(d, look, i, col, page_h, pic);
        l.gap = self.snap(l.gap);
        l.h = self.snap(l.h);
        l.lines.iter_mut().for_each(|t| *t = self.snap(*t));
        l
    }

    fn measure(&mut self, d: &Doc, look: &Look, i: usize, col: f32, page_h: f32, pic: &dyn Fn(u32) -> (f32, f32)) -> Laid {
        let b = d.blocks[i];
        let em = look.size;
        let prev = i.checked_sub(1).map(|p| d.blocks[p]);
        let mut gap = b.gap.min(14) as f32 * em / 4.0;
        let mut inset = (b.level as f32 * em / 4.0).min(col * 0.35);
        let right = if b.flags & F_QUOTE != 0 { (em * 1.5).min(col * 0.1) } else { 0.0 };
        if b.kind == Kind::Para && prev.is_some_and(|p| matches!(p.kind, Kind::Para | Kind::Image | Kind::Row | Kind::Pre)) {
            let verse = b.level > 0 && prev.is_some_and(|p| p.level == b.level && p.data == NONE) && b.data == NONE && b.end - b.start < 70;
            let k = if b.data != NONE || verse { 0.5 } else { 1.0 };
            gap = gap.max(look.para(d) * em * k);
        }
        if matches!(b.kind, Kind::Heading(_)) && prev.is_some_and(|p| !matches!(p.kind, Kind::Heading(_))) {
            // Some books rely on headings being bold and leave no room above them.
            gap = gap.max(em);
        }
        if prev.is_some_and(|p| matches!(p.kind, Kind::Heading(_))) {
            gap = gap.max(em * 0.6);
        }
        if matches!(b.kind, Kind::Image) || prev.is_some_and(|p| p.kind == Kind::Image) {
            gap = gap.max(em * 0.75);
        }
        if b.kind == Kind::Row {
            gap = gap.max(if prev.is_some_and(|p| p.kind == Kind::Row) { 0.0 } else { em * 0.5 });
        } else if prev.is_some_and(|p| p.kind == Kind::Row) {
            gap = gap.max(em * 0.75);
        }
        let mut laid = Laid { gap, inset, w: col, h: em, lines: Box::new([0.0, em]), body: Body::Rule, marker: None, used: Cell::new(0) };
        match b.kind {
            Kind::Rule => {
                laid.gap = laid.gap.max(em * 0.5);
                laid.h = em * 1.5;
            }
            Kind::Page => {
                let (nw, nh) = pic(b.data);
                let mut k = col * look.zoom / nw;
                if look.paged {
                    k = k.min(page_h * look.zoom / nh);
                }
                let (w, h) = (nw * k, nh * k);
                laid.gap = if i == 0 || look.paged { 0.0 } else { 8.0 };
                laid.h = h;
                laid.body = Body::Picture { image: b.data, w, h, x: ((col - w) / 2.0).round() };
            }
            Kind::Image => {
                let (nw, nh) = pic(b.data);
                let next_breaks = d.blocks.get(i + 1).is_none_or(|n| n.flags & F_BREAK != 0);
                // A picture alone between page breaks is a cover or a plate.
                let plate = b.flags & F_BREAK != 0 && next_breaks;
                let most = if plate { 2.5 } else { 1.0 };
                let avail = col - inset;
                let k = (avail / nw).min(page_h * if plate { 1.0 } else { 0.92 } / nh).min(most);
                let (w, h) = (nw * k, nh * k);
                let x = if b.align == Align::Center || plate || w > avail * 0.5 { inset + (avail - w) / 2.0 } else { inset };
                laid.h = h;
                laid.body = Body::Picture { image: b.data, w, h, x: x.round() };
            }
            Kind::Row => {
                let row = d.rows[b.data as usize];
                let w = &d.tables[row.table as usize];
                let total: f32 = w.iter().map(|v| *v as f32).sum();
                let pad = em * 0.5;
                let mut parts = Vec::with_capacity(row.cells as usize);
                let mut best: Vec<f32> = vec![0.0, em * look.line];
                for c in &d.cells[row.cell0 as usize..row.cell0 as usize + row.cells as usize] {
                    let left: f32 = w[..(c.col as usize).min(w.len())].iter().map(|v| *v as f32).sum::<f32>() / total * col;
                    let span: f32 = w.iter().skip(c.col as usize).take(c.span as usize).map(|v| *v as f32).sum::<f32>() / total * col;
                    if c.end > c.start
                        && let Ok(mut p) = self.part(d, look, i, c.start, c.end, left + pad / 2.0, span - pad, 0.0, c.header, pic)
                    {
                        let l = line_tops(&p.layout);
                        if l.last() > best.last() {
                            best = l;
                        }
                        p.w = span - pad;
                        parts.push(p);
                    }
                }
                let pad = (em * 0.35).round();
                best.iter_mut().skip(1).for_each(|v| *v += pad);
                *best.last_mut().unwrap() += pad;
                laid.h = *best.last().unwrap();
                laid.lines = best.into();
                laid.inset = 0.0;
                laid.body = Body::Text(parts.into());
                return laid;
            }
            _ => {
                let mut indent = 0.0;
                if b.kind == Kind::Para && b.align == Align::Auto && b.data == NONE {
                    let own = look.indent(d) * em;
                    indent = match b.indent {
                        // The book says how this one differs from its neighbours.
                        n if n != INDENT_UNSET && d.indented => {
                            if n > 2 {
                                own
                            } else {
                                0.0
                            }
                        }
                        _ if b.flags & F_FIRST != 0 || b.level > 0 => 0.0,
                        _ => own,
                    };
                }
                let mut pad = 0.0;
                if b.kind == Kind::Pre {
                    pad = (em * 0.75).round();
                    inset += pad;
                }
                let w = (col - inset - right - pad).max(em * 4.0);
                if b.end - b.start > CHUNK * 2
                    && let Ok((parts, mut tops)) = self.long(d, look, i, inset, w, indent, pic)
                {
                    if pad > 0.0 {
                        tops.iter_mut().skip(1).for_each(|v| *v += pad);
                        *tops.last_mut().unwrap() += pad;
                    }
                    laid.h = *tops.last().unwrap();
                    laid.lines = tops.into();
                    if b.data != NONE && b.kind == Kind::Para {
                        laid.marker = self.marker(d, look, &b);
                    }
                    laid.body = Body::Text(parts.into());
                } else if let Ok(p) = self.part(d, look, i, b.start, b.end, inset, w, indent, false, pic) {
                    let mut tops = line_tops(&p.layout);
                    if pad > 0.0 {
                        tops.iter_mut().skip(1).for_each(|v| *v += pad);
                        *tops.last_mut().unwrap() += pad;
                    }
                    laid.h = *tops.last().unwrap();
                    laid.lines = tops.into();
                    if b.data != NONE && b.kind == Kind::Para {
                        laid.marker = self.marker(d, look, &b);
                    }
                    laid.body = Body::Text(Box::new([p]));
                }
                laid.inset = inset;
                laid.w = w;
                return laid;
            }
        }
        laid.lines = Box::new([0.0, laid.h]);
        laid
    }

    /// A very long paragraph as a stack of shorter layouts, so that only the visible ones
    /// have to be drawn. Each is cut at the start of its last line, which the next one
    /// lays out again in full, so the result is identical to a single layout.
    fn long(&mut self, d: &Doc, look: &Look, i: usize, x: f32, w: f32, indent: f32, pic: &dyn Fn(u32) -> (f32, f32)) -> Result<(Vec<Part>, Vec<f32>)> {
        let b = d.blocks[i];
        let mut parts = Vec::with_capacity(((b.end - b.start) / CHUNK) as usize + 1);
        let mut tops = vec![0.0];
        let (mut at, mut y) = (b.start, 0.0);
        while at < b.end {
            let mut end = at.saturating_add(CHUNK).min(b.end);
            // Never cut a surrogate pair.
            if end < b.end && (0xDC00..0xE000).contains(&d.text[end as usize]) {
                end += 1;
            }
            let mut p = self.part(d, look, i, at, end, x, w, if at == b.start { indent } else { 0.0 }, false, pic)?;
            p.y = y;
            let mut cut = None;
            with_lines(&p.layout, |lines| {
                let keep = if end == b.end || lines.len() < 2 { lines.len() } else { lines.len() - 1 };
                for l in &lines[..keep] {
                    y += l.height.max(1.0);
                    tops.push(y);
                }
                if keep < lines.len() {
                    cut = Some(lines[..keep].iter().map(|l| l.length).sum::<u32>());
                }
            });
            if let Some(c) = cut {
                p.end = p.to_doc(c);
            }
            p.h = y - p.y;
            if let Some((_, at)) = &mut p.dashes {
                let h = p.h;
                *at = at.iter().filter(|d| d.1 < h - 1.0).copied().collect();
            }
            at = p.end.max(at + 1);
            parts.push(p);
        }
        Ok((parts, tops))
    }

    fn marker(&self, d: &Doc, look: &Look, b: &Block) -> Option<(IDWriteTextLayout, f32)> {
        unsafe {
            let t: Vec<u16> = d.markers.get(b.data as usize)?.encode_utf16().collect();
            let l = self.dw.CreateTextLayout(&t, &self.format, 1000.0, 1000.0).ok()?;
            let size = look.size * b.scale as f32 / SCALE_ONE as f32;
            let lh = self.snap(size * look.line);
            l.SetFontSize(size, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX }).ok()?;
            l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, (lh - (self.ascent + self.descent) * size) / 2.0 + self.ascent * size).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok()?;
            Some((l, m.width + size * 0.45))
        }
    }
}

fn with_lines(l: &IDWriteTextLayout, f: impl FnOnce(&[DWRITE_LINE_METRICS])) {
    let mut n = 0;
    let mut few = [DWRITE_LINE_METRICS::default(); 32];
    // SAFETY: the buffer length is passed along; a short buffer only reports the count.
    if unsafe { l.GetLineMetrics(Some(&mut few), &mut n) }.is_ok() {
        return f(&few[..(n as usize).max(1)]);
    }
    let mut many = vec![DWRITE_LINE_METRICS::default(); n.max(1) as usize];
    let _ = unsafe { l.GetLineMetrics(Some(&mut many), &mut n) };
    f(&many);
}

fn line_tops(l: &IDWriteTextLayout) -> Vec<f32> {
    let mut out = vec![0.0];
    with_lines(l, |lines| {
        out.reserve_exact(lines.len());
        let mut y = 0.0;
        for l in lines {
            y += l.height.max(1.0);
            out.push(y);
        }
    });
    out
}
