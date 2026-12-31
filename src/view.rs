//! The page: decides which blocks are visible, turns pages, and draws.
//!
//! Only blocks near the screen are ever laid out. Positions are document offsets, so
//! nothing here depends on the height of the whole book.

use crate::doc::*;
use crate::geom::*;
use crate::gfx::{self, Gfx};
use crate::hash::Map;
use crate::look::{Look, Palette};
use crate::pics::Pics;
use crate::store::Amount;
use crate::text::{Body, Laid, Typesetter};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use windows::Win32::Graphics::DirectWrite::*;

/// A line inside a block.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct At {
    pub block: u32,
    pub line: u32,
}

pub struct Frag {
    pub block: u32,
    pub laid: Rc<Laid>,
    /// Column left edge and top of line `l0`.
    pub x: f32,
    pub y: f32,
    pub l0: usize,
    pub l1: usize,
}

impl Frag {
    fn origin(&self) -> f32 {
        self.y - self.laid.lines[self.l0]
    }
    pub fn bottom(&self) -> f32 {
        self.origin() + self.laid.lines[self.l1]
    }
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Hit {
    pub pos: u32,
    pub on_text: bool,
    pub link: Option<u32>,
    pub picture: Option<u32>,
}

/// Ranges to emphasise while drawing.
#[derive(Default)]
pub struct Marks<'a> {
    pub select: Option<(u32, u32)>,
    pub found: &'a [(u32, u32)],
    pub current: Option<(u32, u32)>,
    pub sentence: Option<(u32, u32)>,
    pub word: Option<(u32, u32)>,
    pub hover_link: Option<u32>,
}

pub struct View {
    pub doc: Arc<Doc>,
    pub look: Look,
    dw: IDWriteFactory3,
    scale: f32,
    /// Scroll in fractions of a pixel, for slow automatic movement.
    pub smooth: bool,
    ts: RefCell<Typesetter>,
    cache: Map<u32, Rc<Laid>>,
    tick: u32,
    pub area: Rect,
    pub col: f32,
    cols: usize,
    gutter: f32,
    col_h: f32,
    /// Scrolling: top block and how far into it the screen starts.
    top: (u32, f32),
    /// Paging: first line shown and first line after the page.
    page: At,
    next: At,
    back: Vec<At>,
    /// Where each column has to end, when the page was built backwards from the next one.
    stops: Vec<At>,
    /// Where the reader is. Survives layout changes.
    pub anchor: u32,
    pub frags: Vec<Frag>,
    dirty: bool,
    sizes: RefCell<Map<u32, (f32, f32)>>,
    pub pan: f32,
    hits: Vec<DWRITE_HIT_TEST_METRICS>,
}

pub const MAX_PAGE_W: f32 = 920.0;

impl View {
    pub fn new(doc: Arc<Doc>, look: Look, g: &Gfx, pal: &Palette) -> windows::core::Result<View> {
        let ts = Typesetter::new(&g.dw, &look, g.new_brush(pal.accent)?, &doc.lang, g.scale)?;
        Ok(View {
            doc,
            look,
            dw: g.dw.clone(),
            scale: g.scale,
            smooth: false,
            ts: RefCell::new(ts),
            cache: Map::default(),
            tick: 0,
            area: rect(0.0, 0.0, 800.0, 600.0),
            col: 600.0,
            cols: 1,
            gutter: 0.0,
            col_h: 500.0,
            top: (0, 0.0),
            page: At::default(),
            next: At::default(),
            back: Vec::new(),
            stops: Vec::new(),
            anchor: 0,
            frags: Vec::new(),
            dirty: true,
            sizes: RefCell::default(),
            pan: 0.0,
            hits: Vec::new(),
        })
    }

    fn n(&self) -> u32 {
        self.doc.blocks.len() as u32
    }
    pub fn fixed(&self) -> bool {
        self.doc.is_paged()
    }

    pub fn set_area(&mut self, area: Rect) {
        if area != self.area {
            self.area = area;
            self.measure();
        }
    }

    pub fn set_look(&mut self, look: &Look, pal: &Palette) {
        let link = self.ts.borrow().link.clone();
        unsafe { link.SetColor(&pal.accent.f()) };
        if self.look.reflows(look) {
            if let Ok(ts) = Typesetter::new(&self.dw, look, link, &self.doc.lang, self.scale) {
                self.ts = RefCell::new(ts);
            }
            self.look = look.clone();
            self.col = 0.0;
            self.measure();
        } else {
            self.look = look.clone();
        }
    }

    /// The window moved to a monitor with a different scale.
    pub fn set_scale(&mut self, scale: f32) {
        if scale != self.scale {
            self.scale = scale;
            let link = self.ts.borrow().link.clone();
            if let Ok(ts) = Typesetter::new(&self.dw, &self.look, link, &self.doc.lang, scale) {
                self.ts = RefCell::new(ts);
            }
            self.col = 0.0;
            self.measure();
        }
    }

    /// Recreate device resources after the graphics driver restarted.
    pub fn new_device(&mut self, g: &Gfx, pal: &Palette) {
        if let Ok(b) = g.new_brush(pal.accent) {
            self.ts.get_mut().link = b;
        }
        self.cache.clear();
        self.goto(self.anchor);
    }

    fn measure(&mut self) {
        let em = self.look.size;
        let a = self.area;
        let side = (a.w * 0.06).clamp(20.0, 72.0);
        let room = a.w - side * 2.0;
        let (col, cols, gutter, col_h);
        if self.fixed() {
            col_h = a.h - 24.0;
            gutter = 12.0;
            // Two facing pages when both fit without shrinking them.
            let (w, h) = self.picture_size(self.doc.blocks[0].data);
            let two = self.look.paged && self.look.spread && self.n() > 1 && (w / h) * col_h * 2.0 + gutter <= a.w - 24.0;
            cols = 1 + two as usize;
            col = if self.look.paged { (a.w - 24.0 - gutter * (cols - 1) as f32) / cols as f32 } else { (a.w - 32.0).min(MAX_PAGE_W) };
        } else {
            gutter = (em * 3.0).max(40.0);
            let two = self.look.paged && self.look.spread && room >= em * 22.0 * 2.0 + gutter;
            cols = 1 + two as usize;
            col = ((room - gutter * (cols - 1) as f32) / cols as f32).min(self.look.width * em).max(em * 6.0).floor();
            col_h = (a.h - (em * 3.2).clamp(48.0, 88.0)).max(em * 4.0);
        }
        if (col, cols, col_h, gutter) != (self.col, self.cols, self.col_h, self.gutter) || self.frags.is_empty() {
            // Page height only affects pictures, so text survives a height change.
            if col != self.col {
                self.cache.clear();
            } else if col_h != self.col_h {
                self.cache.retain(|_, l| !matches!(l.body, Body::Picture { .. }));
            }
            // A bar opening below the text must not move the text.
            let stay = !self.look.paged && !self.frags.is_empty() && (col, cols, gutter) == (self.col, self.cols, self.gutter);
            (self.col, self.cols, self.col_h, self.gutter) = (col, cols, col_h, gutter);
            if !stay {
                self.goto(self.anchor);
            }
        }
        self.dirty = true;
    }

    fn picture_size(&self, i: u32) -> (f32, f32) {
        if let Some(s) = self.sizes.borrow().get(&i) {
            return *s;
        }
        let s = match self.doc.res.pdf() {
            Some(p) => p.size(i),
            None => self.doc.res.image(i).and_then(|d| gfx::image_size(&d)).unwrap_or((240.0, 160.0)),
        };
        self.sizes.borrow_mut().insert(i, s);
        s
    }

    fn laid(&mut self, b: u32) -> Rc<Laid> {
        if let Some(l) = self.cache.get(&b) {
            l.used.set(self.tick);
            return l.clone();
        }
        let l = self.ts.borrow_mut().block(&self.doc, &self.look, b as usize, self.col, self.col_h, &|i| self.picture_size(i));
        l.used.set(self.tick);
        let l = Rc::new(l);
        self.cache.insert(b, l.clone());
        l
    }

    fn breaks(&self, b: u32) -> bool {
        let k = &self.doc.blocks[b as usize];
        k.flags & F_BREAK != 0 || k.kind == Kind::Page
    }

    fn gap(&self, b: u32, l: &Laid) -> f32 {
        let em = self.look.size;
        if self.fixed() {
            if b == 0 { 12.0 } else { l.gap }
        } else if b == 0 {
            (em * 2.0).round()
        } else if self.breaks(b) {
            l.gap + (em * 3.0).round()
        } else {
            l.gap
        }
    }

    // ---- navigation ----

    pub fn goto(&mut self, pos: u32) {
        let pos = pos.min(self.doc.len().saturating_sub(1));
        self.anchor = pos;
        self.back.clear();
        self.stops.clear();
        if self.n() == 0 {
            return;
        }
        let b = self.doc.block_at(pos) as u32;
        let l = self.laid(b);
        let line = l.line_of(pos);
        if self.look.paged {
            self.page = At { block: b, line: line as u32 };
            if self.fixed() && self.cols == 2 {
                self.page.block &= !1;
            }
        } else {
            let lead = if self.fixed() { 8.0 } else { self.look.size * 1.5 };
            self.top = (b, self.gap(b, &l) + l.lines[line] - lead);
        }
        self.dirty = true;
    }

    /// Show the last screenful, full rather than ending in a nearly empty page.
    pub fn goto_end(&mut self) {
        self.goto(u32::MAX);
        if self.look.paged && self.n() > 0 {
            let mut p = At { block: self.n() - 1, line: 0 };
            p.line = self.laid(p.block).line_count() as u32;
            p = self.page_before(p);
            if self.fixed() && self.cols == 2 {
                p.block &= !1;
            }
            self.page = p;
        }
        self.compose();
        self.anchor = self.first_visible();
    }

    pub fn pan_changed(&mut self) {
        self.dirty = true;
    }

    /// Scroll by a distance. Returns false at either end of the book.
    pub fn scroll(&mut self, dy: f32) -> bool {
        let before = self.top;
        self.top.1 += dy;
        self.dirty = true;
        self.compose();
        self.anchor = self.first_visible();
        self.top.0 != before.0 || (self.top.1 - before.1).abs() > 0.01
    }

    /// Turn pages forward (1) or back (-1).
    pub fn turn(&mut self, dir: i32) -> bool {
        self.compose();
        if !self.look.paged {
            let step = (self.area.h - self.look.size * self.look.line * 2.0).max(40.0);
            return self.scroll(step * dir as f32);
        }
        let from = self.page;
        if dir > 0 {
            if self.next.block >= self.n() {
                return false;
            }
            self.back.push(self.page);
            self.page = self.next;
            self.stops.clear();
        } else {
            if self.page == At::default() {
                return false;
            }
            self.stops.clear();
            self.page = match self.back.pop() {
                Some(p) => p,
                None => self.page_before(self.page),
            };
        }
        self.dirty = true;
        self.compose();
        self.anchor = self.first_visible();
        self.page != from
    }

    /// The page that leads up to `end`.
    fn page_before(&mut self, end: At) -> At {
        let mut p = end;
        self.stops.clear();
        for _ in 0..self.cols {
            if p == At::default() {
                break;
            }
            self.stops.insert(0, p);
            p = self.column_before(p);
        }
        p
    }

    /// Jump down by one block, all at once, with a whole line at the top. Returns the first
    /// position that was not on screen before, or `None` at the end of the book.
    pub fn step(&mut self, amount: Amount) -> Option<u32> {
        self.compose();
        if self.at_end() {
            return None;
        }
        // After the last line of a paragraph, new text begins with the next paragraph.
        let mut fresh = self.last_visible();
        if let Some(b) = self.doc.blocks.iter().skip(self.doc.block_at(fresh)).find(|b| b.end > fresh) {
            fresh = fresh.max(b.start);
        }
        if self.look.paged {
            return self.turn(1).then_some(fresh);
        }
        let a = self.area;
        // Top and bottom of every line on screen, measured from the top of the page.
        let lines: Vec<(f32, f32)> = self.frags.iter().flat_map(|f| (f.l0..f.l1).map(|l| (f.origin() + f.laid.lines[l] - a.y, f.origin() + f.laid.lines[l + 1] - a.y))).collect();
        let first = lines.iter().position(|l| l.0 > -2.0).unwrap_or(0);
        let target = match amount {
            Amount::Lines => lines.get(first + 4),
            Amount::Half => lines[first..].iter().find(|l| l.0 >= a.h * 0.5),
            // The first line that was cut off or not shown at all.
            Amount::Screen => lines[first..].iter().find(|l| l.1 > a.h + 1.0),
        };
        let plain = match amount {
            Amount::Lines if self.fixed() => a.h * 0.25,
            Amount::Lines => self.look.size * self.look.line * 4.0,
            Amount::Half => a.h * 0.5,
            Amount::Screen => a.h * 0.92,
        };
        let far = target.map(|l| l.0).filter(|d| *d > 4.0 && !self.fixed()).unwrap_or(plain);
        self.scroll(far).then_some(fresh)
    }

    /// First line of the column that ends right before `end`.
    fn column_before(&mut self, end: At) -> At {
        let h = self.col_h;
        let (mut b, mut l) = (end.block, end.line);
        let mut start = end;
        let mut y = 0.0;
        loop {
            if l == 0 {
                if b == 0 || start != end && self.breaks(b) {
                    return At { block: b, line: 0 };
                }
                if start != end {
                    y += self.laid(b).gap;
                }
                b -= 1;
                l = self.laid(b).line_count() as u32;
                continue;
            }
            let laid = self.laid(b);
            let lh = laid.lines[l as usize] - laid.lines[l as usize - 1];
            if y + lh > h + 0.5 {
                break;
            }
            y += lh;
            l -= 1;
            start = At { block: b, line: l };
        }
        // A single line taller than the page still has to be shown.
        if start == end { At { block: b, line: l - 1 } } else { start }
    }

    /// Fill one column. Returns (block, y, first line, last line) runs and what follows.
    /// With `stop`, no line before it may be left out: if the rules for tidy page ends
    /// would do that, the column is filled again without them.
    fn fill(&mut self, from: At, h: f32, stop: Option<At>) -> (Vec<(u32, f32, usize, usize)>, At) {
        let tidy = self.fill_with(from, h, None);
        match stop {
            Some(s) if tidy.1 < s && from < s => self.fill_with(from, h, stop),
            _ => tidy,
        }
    }

    fn fill_with(&mut self, from: At, h: f32, stop: Option<At>) -> (Vec<(u32, f32, usize, usize)>, At) {
        let em = self.look.size;
        let mut out: Vec<(u32, f32, usize, usize)> = Vec::new();
        let (mut b, mut l) = (from.block, from.line as usize);
        let mut y = 0.0;
        while b < self.n() {
            if !out.is_empty() && l == 0 && self.breaks(b) || stop.is_some_and(|s| At { block: b, line: l as u32 } >= s) {
                break;
            }
            let laid = self.laid(b);
            let lines = laid.line_count();
            l = l.min(lines - 1);
            let gap = if l > 0 {
                0.0
            } else if out.is_empty() {
                if stop.is_none() && self.breaks(b) && matches!(self.doc.blocks[b as usize].kind, Kind::Heading(_)) { em * 2.0 } else { 0.0 }
            } else {
                laid.gap
            };
            let base = laid.lines[l];
            let room = h - y - gap + 0.5;
            let mut e = l;
            let most = stop.filter(|s| s.block == b).map_or(lines, |s| (s.line as usize).min(lines));
            while e < most && laid.lines[e + 1] - base <= room {
                e += 1;
            }
            if e < lines && stop.is_some() {
                if e == l {
                    if !out.is_empty() {
                        break;
                    }
                    e = l + 1;
                }
            } else if e < lines {
                // No single line of a paragraph alone at the foot or head of a page.
                if e - l == 1 && l == 0 && lines > 2 && !out.is_empty() {
                    e = l;
                } else if lines - e == 1 && e - l > 2 {
                    e -= 1;
                }
                if e == l {
                    if !out.is_empty() {
                        break;
                    }
                    e = l + 1;
                }
            }
            out.push((b, y + gap, l, e));
            y += gap + laid.lines[e] - base;
            if e < lines {
                l = e;
                break;
            }
            b += 1;
            l = 0;
        }
        // A heading must not be separated from what it introduces.
        while stop.is_none() && out.len() > 1 && l == 0 && b < self.n() && !self.breaks(b) {
            let last = out[out.len() - 1];
            if !matches!(self.doc.blocks[last.0 as usize].kind, Kind::Heading(_)) || last.2 != 0 {
                break;
            }
            out.pop();
            b = last.0;
        }
        (out, At { block: b, line: l as u32 })
    }

    // ---- composition ----

    pub fn compose(&mut self) {
        if !self.dirty || self.n() == 0 {
            return;
        }
        self.dirty = false;
        self.tick += 1;
        self.frags.clear();
        if self.look.paged {
            self.compose_page();
        } else {
            self.compose_scroll();
        }
        // Keep a little history for scrolling back, drop the rest.
        if self.cache.len() > 400 {
            let old = self.tick.saturating_sub(60);
            self.cache.retain(|_, l| l.used.get() >= old);
        }
    }

    fn compose_page(&mut self) {
        let a = self.area;
        let mut at = self.page;
        let total = self.col * self.cols as f32 + self.gutter * (self.cols - 1) as f32;
        let mut x = a.x + ((a.w - total) / 2.0).round();
        let y0 = a.y + ((a.h - self.col_h) / 2.0).round();
        for c in 0..self.cols {
            if at.block >= self.n() {
                break;
            }
            let (runs, next) = self.fill(at, self.col_h, self.stops.get(c).copied());
            for (b, y, l0, l1) in runs {
                let laid = self.laid(b);
                let (mut fx, mut fy) = (x, y0 + y);
                if let Body::Picture { w, h, x: px, .. } = laid.body
                    && self.fixed()
                {
                    fy = y0 + ((self.col_h - h) / 2.0).round();
                    if self.cols == 2 {
                        // Facing pages meet in the middle.
                        fx += if c == 0 { self.col - w } else { 0.0 } - px;
                    }
                }
                self.frags.push(Frag { block: b, laid, x: fx, y: fy, l0, l1 });
            }
            at = next;
            x += self.col + self.gutter;
        }
        self.next = at;
    }

    fn compose_scroll(&mut self) {
        let a = self.area;
        let end_room = if self.fixed() { 12.0 } else { (a.h * 0.3).min(200.0) };
        for pass in 0..3 {
            let (mut b, mut off) = self.top;
            while off < 0.0 && b > 0 {
                b -= 1;
                let l = self.laid(b);
                off += self.gap(b, &l) + l.h;
            }
            off = off.max(0.0);
            loop {
                let l = self.laid(b);
                let h = self.gap(b, &l) + l.h;
                if off < h || b + 1 >= self.n() {
                    break;
                }
                off -= h;
                b += 1;
            }
            self.top = (b, off);
            self.frags.clear();
            let wide = self.col * if self.fixed() { self.look.zoom.max(1.0) } else { 1.0 };
            self.pan = self.pan.clamp(0.0, (wide - a.w + 16.0).max(0.0));
            let x = a.x + ((a.w - self.col) / 2.0).round();
            let x = if wide > a.w { a.x + 8.0 - self.pan + (wide - self.col) / 2.0 } else { x };
            // The fraction stays in `top`, so slow scrolling still adds up.
            let shown = if self.smooth { off } else { (off * self.scale).round() / self.scale };
            let mut y = a.y - shown;
            while y < a.bottom() && b < self.n() {
                let laid = self.laid(b);
                y += self.gap(b, &laid);
                let l1 = laid.line_count();
                let h = laid.h;
                self.frags.push(Frag { block: b, laid, x, y, l0: 0, l1 });
                y += h;
                b += 1;
            }
            // Do not scroll past the end.
            let short = a.bottom() - end_room - (y + shown - off);
            if b >= self.n() && short > 0.5 && pass < 2 && self.top != (0, 0.0) {
                self.top.1 -= short;
                continue;
            }
            break;
        }
    }

    /// Document position of the first fully visible line.
    pub fn first_visible(&self) -> u32 {
        let y0 = self.area.y - 2.0;
        for f in &self.frags {
            let o = f.origin();
            if f.bottom() <= y0 + 4.0 {
                continue;
            }
            let l = (f.l0..f.l1).find(|&l| o + f.laid.lines[l] >= y0).unwrap_or(f.l1 - 1);
            // A tall picture counts as current until most of it is gone.
            if f.laid.line_count() == 1 && o + f.laid.h * 0.6 < y0 {
                continue;
            }
            return f.laid.line_start(l).unwrap_or(self.doc.blocks[f.block as usize].start);
        }
        self.frags.last().map_or(0, |f| self.doc.blocks[f.block as usize].start)
    }

    pub fn last_visible(&self) -> u32 {
        for f in self.frags.iter().rev() {
            let o = f.origin();
            if f.y >= self.area.bottom() {
                continue;
            }
            let l = (f.l0..f.l1).rev().find(|&l| o + f.laid.lines[l + 1] <= self.area.bottom() + 1.0);
            let b = &self.doc.blocks[f.block as usize];
            return match l {
                Some(l) if l + 1 < f.laid.line_count() => f.laid.line_start(l + 1).unwrap_or(b.end),
                Some(_) => b.end,
                None => b.start,
            };
        }
        self.anchor
    }

    pub fn at_end(&mut self) -> bool {
        self.compose();
        if self.look.paged { self.next.block >= self.n() } else { self.last_visible() + 1 >= self.doc.blocks.last().map_or(0, |b| b.end) }
    }

    /// First line on the page and first line after it. Only meaningful for pages.
    pub fn page_range(&mut self) -> (At, At) {
        self.compose();
        (self.page, self.next)
    }

    pub fn at_start(&self) -> bool {
        if self.look.paged { self.page == At::default() } else { self.top.0 == 0 && self.top.1 <= 0.5 }
    }

    /// 0 to 1.
    pub fn progress(&mut self) -> f32 {
        if self.at_end() {
            return 1.0;
        }
        self.anchor as f32 / self.doc.len().max(1) as f32
    }

    /// Bring a range on screen if it is not already. Returns true if the view moved.
    pub fn reveal(&mut self, a: u32, b: u32) -> bool {
        self.compose();
        let (first, last) = (self.first_visible(), self.last_visible());
        if a >= first && b <= last {
            return false;
        }
        self.goto(a);
        true
    }

    /// Where a position is on screen: top and bottom of its line.
    pub fn line_y(&mut self, pos: u32) -> Option<(f32, f32)> {
        self.compose();
        let b = self.doc.block_at(pos) as u32;
        self.frags.iter().filter(|f| f.block == b).find_map(|f| {
            let l = f.laid.line_of(pos);
            (l >= f.l0 && l < f.l1).then(|| (f.origin() + f.laid.lines[l], f.origin() + f.laid.lines[l + 1]))
        })
    }

    pub fn hit(&mut self, p: (f32, f32)) -> Hit {
        self.compose();
        let mut best: Option<(f32, usize)> = None;
        for (i, f) in self.frags.iter().enumerate() {
            // Distance to the fragment, with columns kept apart.
            let dx = (f.x - p.0).max(p.0 - f.x - self.col).max(0.0);
            let dy = (f.y - p.1).max(p.1 - f.bottom()).max(0.0);
            let d = dx * 4.0 + dy;
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i));
            }
        }
        let Some((_, i)) = best else { return Hit::default() };
        let f = &self.frags[i];
        let b = &self.doc.blocks[f.block as usize];
        let mut h = Hit { pos: b.start, ..Hit::default() };
        if let Body::Picture { image, w, h: ph, x } = f.laid.body {
            if rect(f.x + x, f.y, w, ph).has(p) {
                h.picture = Some(image);
            }
            if p.1 > f.bottom() {
                h.pos = b.end;
            }
            return h;
        }
        let (x, y) = (p.0 - f.x, (p.1 - f.origin()).clamp(f.laid.lines[f.l0] + 0.5, f.laid.lines[f.l1] - 0.5));
        let Some(part) = f.laid.part_at(x, y) else { return h };
        let (pos, trailing, inside) = part.hit(x - part.x, y - part.y);
        let real = inside && p.1 >= f.y && p.1 < f.bottom();
        h.on_text = real;
        h.pos = if trailing { self.next_char(pos).min(part.end) } else { pos };
        if real {
            h.link = self.doc.spans_of(f.block as usize).iter().find(|s| s.link != NONE && s.flags & IMAGE == 0 && s.start <= pos && pos < s.end).map(|s| s.link);
        }
        h
    }

    fn next_char(&self, p: u32) -> u32 {
        match self.doc.text.get(p as usize) {
            Some(0xD800..=0xDBFF) => p + 2,
            _ => p + 1,
        }
    }

    pub fn word_at(&self, pos: u32) -> (u32, u32) {
        let t = &self.doc.text;
        let b = &self.doc.blocks[self.doc.block_at(pos)];
        let word = |c: u16| char::from_u32(c as u32).is_none_or(|c| c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '-'));
        let (mut a, mut z) = (pos.clamp(b.start, b.end), pos.clamp(b.start, b.end));
        while a > b.start && word(t[a as usize - 1]) {
            a -= 1;
        }
        while z < b.end && word(t[z as usize]) {
            z += 1;
        }
        (a, z.max((a + 1).min(b.end)))
    }

    // ---- drawing ----

    fn mark(&mut self, g: &Gfx, i: usize, (a, b): (u32, u32), c: Color, under: bool) {
        let f = &self.frags[i];
        let blk = &self.doc.blocks[f.block as usize];
        if b <= blk.start || a >= blk.end.max(blk.start + 1) {
            return;
        }
        if let Body::Picture { w, h, x, .. } = f.laid.body {
            g.fill(rect(f.x + x, f.y, w, h), c.alpha(0.5));
            return;
        }
        let o = f.origin();
        let clip = (f.laid.lines[f.l0] - 0.5, f.laid.lines[f.l1] + 0.5);
        for p in f.laid.parts().iter().filter(|p| a < p.end && b > p.start) {
            p.rects(a, b, &mut self.hits);
            for m in &self.hits {
                let top = p.y + m.top;
                // Line breaks report as slivers with no width.
                if top < clip.0 || top + m.height > clip.1 + 1.0 || m.width < 1.5 {
                    continue;
                }
                let r = rect(f.x + p.x + m.left, o + top, m.width, m.height);
                if under {
                    g.fill(rect(r.x, r.bottom() - (r.h * 0.12).max(2.0), r.w, (r.h * 0.07).max(2.0)), c);
                } else {
                    // Uniform line height makes neighbouring lines touch exactly.
                    let pad = ((r.h - self.look.size * 1.35) / 2.0).max(0.0);
                    g.fill_round(rect(r.x - 1.0, r.y + pad, r.w + 2.0, r.h - pad * 2.0), 3.0, c);
                }
            }
        }
    }

    pub fn draw(&mut self, g: &Gfx, pal: &Palette, pics: &mut Pics, m: &Marks, smooth: bool) {
        self.compose();
        let em = self.look.size;
        g.compact_text(self.doc.dense);
        g.clip(self.area);
        for i in 0..self.frags.len() {
            if let Some(r) = m.sentence {
                self.mark(g, i, r, pal.mark.mix(pal.page, 0.45), false);
            }
            for r in m.found {
                self.mark(g, i, *r, pal.mark, false);
            }
            if let Some(r) = m.current {
                self.mark(g, i, r, pal.accent.alpha(0.35), false);
            }
            if let Some(r) = m.select {
                self.mark(g, i, r, pal.select, false);
            }
            if let Some(r) = m.word {
                self.mark(g, i, r, pal.accent, true);
            }
            let f = &self.frags[i];
            let blk = self.doc.blocks[f.block as usize];
            let o = f.origin();
            let whole = f.l0 == 0 && f.l1 == f.laid.line_count();
            if blk.kind == Kind::Pre {
                let pad = (em * 0.75).round();
                g.clip(rect(self.area.x, f.y, self.area.w, f.bottom() - f.y));
                g.fill_round(rect(f.x + f.laid.inset - pad, o, f.laid.w + pad * 2.0, f.laid.h), 6.0, pal.hover);
                g.unclip();
            }
            if blk.flags & F_QUOTE != 0 && !matches!(blk.kind, Kind::Image | Kind::Rule) {
                // Join bars of consecutive quote paragraphs.
                let joined = i > 0 && self.doc.blocks[self.frags[i - 1].block as usize].flags & F_QUOTE != 0 && self.frags[i - 1].x == f.x;
                let top = if joined { self.frags[i - 1].bottom() } else { f.y + em * 0.2 };
                g.fill(rect((f.x + f.laid.inset - em).round(), top, 2.0, f.bottom() - top), pal.line);
            }
            match &f.laid.body {
                Body::Rule => {
                    let w = (self.col * 0.22).min(140.0);
                    let y = g.snap(f.y + f.laid.h / 2.0);
                    g.fill(rect(f.x + (self.col - w) / 2.0, y, w, g.hair().max(1.0)), pal.faint);
                }
                Body::Picture { image, w, h, x } => {
                    let r = rect(g.snap(f.x + x), if smooth { f.y } else { g.snap(f.y) }, *w, *h);
                    if r.bottom() < self.area.y || r.y > self.area.bottom() {
                        continue;
                    }
                    let (bmp, failed) = pics.get(&self.doc, *image, (w * g.scale).round() as u32, (h * g.scale).round() as u32);
                    match bmp {
                        Some(b) => g.draw_bitmap(&b, r, 1.0),
                        None => g.fill(r, if failed { pal.hover } else { pal.panel }),
                    }
                }
                Body::Text(parts) => {
                    if !whole {
                        g.clip(rect(self.area.x, f.y, self.area.w, f.bottom() - f.y));
                    }
                    let pre = if blk.kind == Kind::Pre { (em * 0.75).round() } else { 0.0 };
                    let row = if blk.kind == Kind::Row { (em * 0.35).round() } else { 0.0 };
                    let stack = parts.len() > 1 && blk.kind != Kind::Row;
                    for p in parts.iter() {
                        let (x, y) = (f.x + p.x, o + pre + row + p.y);
                        if stack {
                            if y > self.area.bottom() || y + p.h < self.area.y {
                                continue;
                            }
                            g.clip(rect(self.area.x, y, self.area.w, p.h));
                        }
                        if smooth {
                            g.text_smooth(&p.layout, x, y, pal.text);
                        } else {
                            g.text(&p.layout, x, y, pal.text);
                        }
                        if let Some((dash, at)) = &p.dashes {
                            for (dx, dy) in at.iter() {
                                if smooth {
                                    g.text_smooth(dash, x + dx, y + dy, pal.text);
                                } else {
                                    g.text(dash, x + dx, y + dy, pal.text);
                                }
                            }
                        }
                        for (at, image, w, h) in p.pics.iter() {
                            let (mut px, mut py) = (0.0, 0.0);
                            let mut m = DWRITE_HIT_TEST_METRICS::default();
                            if unsafe { p.layout.HitTestTextPosition(*at, false, &mut px, &mut py, &mut m) }.is_ok() {
                                let r = rect(x + m.left, y + m.top + (m.height - h) / 2.0, *w, *h);
                                if let (Some(b), _) = pics.get(&self.doc, *image, (w * g.scale).round() as u32, (h * g.scale).round() as u32) {
                                    g.draw_bitmap(&b, r, 1.0);
                                }
                            }
                        }
                        if stack {
                            g.unclip();
                        }
                    }
                    if let Some((l, w)) = &f.laid.marker
                        && f.l0 == 0
                    {
                        g.text(l, f.x + f.laid.inset - w, o, pal.muted);
                    }
                    if blk.kind == Kind::Row {
                        g.fill(rect(f.x, g.snap(f.bottom()) - g.hair(), self.col, g.hair()), pal.line);
                    }
                    if !whole {
                        g.unclip();
                    }
                }
            }
            if let Some(l) = m.hover_link {
                let hot: Vec<(u32, u32)> = self.doc.spans_of(blk_index(&self.frags[i])).iter().filter(|s| s.link == l && s.flags & IMAGE == 0).map(|s| (s.start, s.end)).collect();
                for r in hot {
                    self.mark(g, i, r, pal.accent, true);
                }
            }
        }
        g.unclip();
        g.compact_text(false);
        self.prefetch(g, pics);
    }

    /// Get the neighbouring pictures ready so page turns in comics are instant.
    fn prefetch(&mut self, g: &Gfx, pics: &mut Pics) {
        let Some((first, last)) = self.frags.first().zip(self.frags.last()).map(|(a, b)| (a.block, b.block)) else { return };
        if !self.fixed() || pics.busy() {
            return;
        }
        for b in [last + 1, last + 2, first.wrapping_sub(1)] {
            if b < self.n()
                && let Body::Picture { image, w, h, .. } = self.laid(b).body
            {
                pics.get(&self.doc, image, (w * g.scale).round() as u32, (h * g.scale).round() as u32);
            }
        }
    }
}

fn blk_index(f: &Frag) -> usize {
    f.block as usize
}
