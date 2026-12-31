//! A small immediate-mode toolkit. Widgets are functions that draw themselves and report
//! what happened, so there is no widget tree to keep in sync with the app.

use crate::geom::*;
use crate::gfx::Gfx;
use crate::hash::{Fast, Map};
use crate::look::Palette;
use std::hash::{Hash, Hasher};
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::*;

pub type Id = u64;

pub fn id(s: impl Hash) -> Id {
    let mut h = Fast::default();
    s.hash(&mut h);
    h.finish() | 1
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Font {
    Body,
    Strong,
    Small,
    /// Section titles, set in the reading face.
    Title,
    Heading,
    Icon,
    IconSmall,
    IconBig,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    Text,
    Wait,
    Resize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edit {
    Left,
    Right,
    Home,
    End,
    Back,
    Delete,
    SelectAll,
    Copy,
    Cut,
    Paste,
    Enter,
    Escape,
    Up,
    Down,
}

pub mod icon {
    pub const LIBRARY: &str = "\u{E8F1}";
    pub const CONTENTS: &str = "\u{E8FD}";
    pub const SEARCH: &str = "\u{E721}";
    pub const BOOKMARK: &str = "\u{E8A4}";
    pub const BOOKMARK_ON: &str = "\u{E735}";
    pub const BOOKMARK_OFF: &str = "\u{E734}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const LISTEN: &str = "\u{E767}";
    pub const SCROLL: &str = "\u{E74B}";
    pub const FULL: &str = "\u{E740}";
    pub const UNFULL: &str = "\u{E73F}";
    pub const SETTINGS: &str = "\u{E713}";
    pub const CLOSE: &str = "\u{E711}";
    pub const PLAY: &str = "\u{E768}";
    pub const PAUSE: &str = "\u{E769}";
    pub const NEXT: &str = "\u{E893}";
    pub const PREV: &str = "\u{E892}";
    pub const MINUS: &str = "\u{E738}";
    pub const PLUS: &str = "\u{E710}";
    pub const DOWN: &str = "\u{E70D}";
    pub const CHECK: &str = "\u{E73E}";
    pub const BACK: &str = "\u{E72B}";
    pub const OPEN: &str = "\u{E8E5}";
    pub const DELETE: &str = "\u{E74D}";
    pub const DOWNLOAD: &str = "\u{E896}";
    pub const SUN: &str = "\u{E706}";
    pub const MOON: &str = "\u{E708}";
    pub const THEME: &str = "\u{E790}";
    pub const LEFT: &str = "\u{E76B}";
    pub const RIGHT: &str = "\u{E76C}";
}

#[derive(Clone)]
pub struct Txt {
    pub l: IDWriteTextLayout,
    pub w: f32,
    pub h: f32,
}

struct Cached {
    t: Txt,
    used: u32,
}

/// State of the one text field that has focus.
#[derive(Default, Clone)]
pub struct Field {
    pub caret: usize,
    pub anchor: usize,
    pub scroll: f32,
}

#[derive(Default, Clone, Copy)]
pub struct Input {
    pub at: (f32, f32),
    pub down: bool,
    pub press: bool,
    pub release: bool,
    pub context: bool,
    pub clicks: u32,
    pub wheel: f32,
    pub shift: bool,
}

pub struct Ui {
    dw: IDWriteFactory3,
    fonts: Map<Font, IDWriteTextFormat>,
    pub p: Palette,
    pub input: Input,
    pub edits: Vec<Edit>,
    pub chars: String,
    pub clipboard: Option<String>,
    /// Text a field wants on the clipboard.
    pub copied: Option<String>,
    active: Id,
    pub focus: Id,
    /// Focus rings only appear once the keyboard is used.
    pub ring: bool,
    order: Vec<Id>,
    tab: i32,
    activate: bool,
    nudge: f32,
    pub field: Field,
    anims: Map<Id, (f32, u32)>,
    pub dt: f32,
    /// Something is still animating.
    pub moving: bool,
    cache: Map<Id, Cached>,
    frame: u32,
    pub cursor: Cursor,
    /// While set, widgets outside this rectangle ignore the mouse.
    pub modal: Option<Rect>,
    /// Parts of the window covered by something drawn later.
    pub covered: Vec<Rect>,
    clip: Vec<Rect>,
    tip: Option<(Id, String, Rect)>,
    tip_time: f32,
    /// Set when the tooltip's owner was drawn this frame.
    tip_live: bool,
    pub scrolls: Map<Id, f32>,
    drag_from: (f32, f32),
    pub animate: bool,
}

pub fn segoe(dw: &IDWriteFactory3) -> &'static str {
    if crate::text::has_font(dw, "Segoe UI Variable Text") { "Segoe UI Variable Text" } else { "Segoe UI" }
}

impl Ui {
    pub fn new(dw: &IDWriteFactory3, p: Palette) -> Result<Ui> {
        let has = |f: &str| crate::text::has_font(dw, f);
        let body = segoe(dw);
        let icons = if has("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
        let serif = if has("Sitka Heading") { "Sitka Heading" } else { "Georgia" };
        let mut fonts = Map::default();
        for (f, fam, size, weight) in [
            (Font::Body, body, 14.0, 400),
            (Font::Strong, body, 14.0, 600),
            (Font::Small, body, 12.0, 400),
            (Font::Title, serif, 21.0, 600),
            (Font::Heading, serif, 34.0, 600),
            (Font::Icon, icons, 16.0, 400),
            (Font::IconSmall, icons, 12.0, 400),
            (Font::IconBig, icons, 20.0, 400),
        ] {
            let t = unsafe { dw.CreateTextFormat(&HSTRING::from(fam), None, DWRITE_FONT_WEIGHT(weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us"))? };
            fonts.insert(f, t);
        }
        Ok(Ui {
            dw: dw.clone(),
            fonts,
            p,
            input: Input::default(),
            edits: Vec::new(),
            chars: String::new(),
            clipboard: None,
            copied: None,
            active: 0,
            focus: 0,
            ring: false,
            order: Vec::new(),
            tab: 0,
            activate: false,
            nudge: 0.0,
            field: Field::default(),
            anims: Map::default(),
            dt: 0.0,
            moving: false,
            cache: Map::default(),
            frame: 0,
            cursor: Cursor::Arrow,
            modal: None,
            covered: Vec::new(),
            clip: Vec::new(),
            tip: None,
            tip_time: 0.0,
            tip_live: false,
            scrolls: Map::default(),
            drag_from: (0.0, 0.0),
            animate: true,
        })
    }

    // ---- frame ----

    pub fn begin(&mut self, dt: f32) {
        self.frame += 1;
        self.dt = dt.min(0.05);
        self.moving = false;
        self.cursor = Cursor::Arrow;
        self.order.clear();
        self.clip.clear();
        self.modal = None;
        self.covered.clear();
        self.copied = None;
    }

    pub fn end(&mut self, g: &Gfx) {
        if self.tab != 0 && !self.order.is_empty() {
            let n = self.order.len() as i32;
            let at = self.order.iter().position(|i| *i == self.focus);
            let next = match at {
                Some(i) => (i as i32 + self.tab).rem_euclid(n),
                None if self.tab > 0 => 0,
                None => n - 1,
            };
            self.focus = self.order[next as usize];
            self.ring = true;
            self.moving = true;
        }
        if self.input.release {
            self.active = 0;
        }
        self.tooltip(g);
        self.tab = 0;
        self.activate = false;
        self.nudge = 0.0;
        self.input.press = false;
        self.input.release = false;
        self.input.context = false;
        self.input.wheel = 0.0;
        self.edits.clear();
        self.chars.clear();
        if self.frame.is_multiple_of(256) {
            let f = self.frame;
            self.cache.retain(|_, c| f - c.used < 256);
            self.anims.retain(|_, c| f - c.1 < 256);
        }
    }

    pub fn press_tab(&mut self, dir: i32) {
        self.tab = dir;
    }
    pub fn press_enter(&mut self) -> bool {
        self.activate = self.focus != 0 && self.ring;
        self.activate
    }
    /// Arrow keys adjust a focused slider.
    pub fn press_arrow(&mut self, d: f32) {
        self.nudge = d;
    }
    pub fn blur(&mut self) {
        self.focus = 0;
        self.ring = false;
    }
    pub fn dragging(&self) -> bool {
        self.active != 0
    }

    /// Ease a value toward a target. Snaps when animation is off.
    pub fn ease(&mut self, id: Id, target: f32, speed: f32) -> f32 {
        let f = self.frame;
        let (dt, animate) = (self.dt, self.animate);
        let e = self.anims.entry(id).or_insert((target, f));
        // A widget that was not shown last frame starts at rest.
        if f - e.1 > 1 || !animate {
            e.0 = target;
        }
        e.1 = f;
        if (e.0 - target).abs() > 0.004 {
            e.0 += (target - e.0) * (1.0 - (-dt * speed).exp());
            self.moving = true;
        } else {
            e.0 = target;
        }
        e.0
    }

    /// Like `ease`, but starts from `from` the first time.
    pub fn ease_from(&mut self, id: Id, from: f32, target: f32, speed: f32) -> f32 {
        let f = self.frame;
        if self.animate && self.anims.get(&id).is_none_or(|e| f - e.1 > 1) {
            self.anims.insert(id, (from, f));
        }
        self.ease(id, target, speed)
    }

    // ---- text ----

    pub fn text(&mut self, s: &str, f: Font, max: f32) -> Txt {
        self.text_with(s, f, max, None, 1)
    }

    /// Lay out a label. `lines` is how many lines may be used before it is cut with an
    /// ellipsis; 0 means no limit.
    pub fn text_with(&mut self, s: &str, f: Font, max: f32, family: Option<&str>, lines: u32) -> Txt {
        let key = id((s, f, max.to_bits(), family, lines));
        let frame = self.frame;
        if let Some(c) = self.cache.get_mut(&key) {
            c.used = frame;
            return c.t.clone();
        }
        let u: Vec<u16> = s.encode_utf16().collect();
        let fmt = &self.fonts[&f];
        let t = unsafe {
            let l = self.dw.CreateTextLayout(&u, fmt, max.max(1.0), 1e5).expect("text layout");
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX };
            if let Some(fam) = family {
                let _ = l.SetFontFamilyName(&HSTRING::from(fam), all);
            }
            if lines == 1 {
                let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = l.GetMetrics(&mut m);
            // Taken before trimming, which changes how many lines are reported.
            let line = m.height / m.lineCount.max(1) as f32;
            let shown = if lines == 0 { m.lineCount } else { m.lineCount.min(lines) };
            let h = line * shown as f32;
            if lines == 1 && m.width > max || lines > 1 && m.lineCount > lines {
                if let Ok(sign) = self.dw.CreateEllipsisTrimmingSign(fmt) {
                    let _ = l.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &sign);
                }
                let _ = l.SetMaxHeight(h + 0.5);
                let _ = l.GetMetrics(&mut m);
            }
            Txt { l, w: m.width.min(max), h }
        };
        self.cache.insert(key, Cached { t: t.clone(), used: frame });
        t
    }

    /// Draw one line vertically centred in `r`. Returns its width.
    pub fn label(&mut self, g: &Gfx, r: Rect, s: &str, f: Font, c: Color) -> f32 {
        let t = self.text(s, f, r.w);
        g.text(&t.l, g.snap(r.x), g.snap(r.y + (r.h - t.h) / 2.0), c);
        t.w
    }
    pub fn label_right(&mut self, g: &Gfx, r: Rect, s: &str, f: Font, c: Color) -> f32 {
        let t = self.text(s, f, r.w);
        g.text(&t.l, g.snap(r.right() - t.w), g.snap(r.y + (r.h - t.h) / 2.0), c);
        t.w
    }
    pub fn label_center(&mut self, g: &Gfx, r: Rect, s: &str, f: Font, c: Color) {
        let t = self.text(s, f, r.w);
        g.text(&t.l, g.snap(r.x + (r.w - t.w) / 2.0), g.snap(r.y + (r.h - t.h) / 2.0), c);
    }
    /// Wrapped text from the top of `r`. Returns the height used.
    pub fn paragraph(&mut self, g: &Gfx, r: Rect, s: &str, f: Font, c: Color) -> f32 {
        let t = self.text_with(s, f, r.w, None, 0);
        g.text(&t.l, r.x, g.snap(r.y), c);
        t.h
    }

    // ---- interaction ----

    fn reachable(&self, r: Rect) -> bool {
        let p = self.input.at;
        r.has(p) && self.clip.iter().all(|c| c.has(p)) && self.modal.is_none_or(|m| m.has(p)) && !self.covered.iter().any(|c| c.has(p))
    }

    pub fn over(&self, r: Rect) -> bool {
        self.reachable(r) && (self.active == 0)
    }

    pub fn clip(&mut self, g: &Gfx, r: Rect) {
        g.clip(r);
        self.clip.push(r);
    }
    pub fn unclip(&mut self, g: &Gfx) {
        g.unclip();
        self.clip.pop();
    }

    /// Core of every clickable thing. Returns (hovered, held, clicked).
    pub fn click(&mut self, i: Id, r: Rect) -> (bool, bool, bool) {
        self.order.push(i);
        let over = self.reachable(r);
        if over && self.input.press {
            self.active = i;
            self.drag_from = self.input.at;
            self.focus = i;
            self.ring = false;
        }
        let held = self.active == i;
        let clicked = held && self.input.release && over || self.activate && self.focus == i;
        let hot = over && (self.active == 0 || held);
        if hot {
            self.cursor = Cursor::Hand;
        }
        (hot, held && over, clicked)
    }

    fn focus_ring(&mut self, g: &Gfx, i: Id, r: Rect, rad: f32) {
        if self.ring && self.focus == i {
            g.stroke_round(r.inset(-2.0, -2.0), rad + 2.0, self.p.accent, 2.0);
        }
    }

    pub fn tip(&mut self, i: Id, r: Rect, s: impl Into<String>) {
        if self.over(r) {
            if self.tip.as_ref().is_none_or(|t| t.0 != i) {
                self.tip_time = 0.0;
            }
            self.tip = Some((i, s.into(), r));
            self.tip_live = true;
        } else if self.tip.as_ref().is_some_and(|t| t.0 == i) {
            self.tip = None;
        }
    }

    fn tooltip(&mut self, g: &Gfx) {
        let Some((_, s, r)) = self.tip.clone() else {
            self.tip_live = false;
            return;
        };
        if !std::mem::take(&mut self.tip_live) || self.input.down {
            self.tip = None;
            return;
        }
        self.tip_time += self.dt;
        if self.tip_time < 0.45 {
            self.moving = true;
            return;
        }
        let t = self.text(&s, Font::Small, 400.0);
        let (w, h) = (t.w + 18.0, t.h + 10.0);
        let (sw, sh) = g.size();
        let x = (r.cx() - w / 2.0).clamp(6.0, (sw - w - 6.0).max(6.0));
        let y = if r.bottom() + 6.0 + h > sh { r.y - h - 6.0 } else { r.bottom() + 6.0 };
        let b = rect(g.snap(x), g.snap(y), w, h);
        g.fill_round(b, 5.0, self.p.ink);
        g.text(&t.l, b.x + 9.0, b.y + 5.0, self.p.page);
    }

    // ---- widgets ----

    /// Flat button with an icon, a label, or both.
    pub fn button(&mut self, g: &Gfx, i: Id, r: Rect, ic: &str, s: &str, on: bool) -> bool {
        let (hot, held, clicked) = self.click(i, r);
        let t = self.ease(i, hot as u8 as f32, 22.0);
        let p = self.p;
        if on {
            g.fill_round(r, 6.0, p.page.mix(p.accent, 0.14));
        } else if t > 0.0 {
            g.fill_round(r, 6.0, if held { p.press } else { p.hover.alpha(t) });
        }
        let c = if on { p.accent } else { p.ink };
        if s.is_empty() {
            self.label_center(g, r, ic, Font::Icon, c);
        } else if ic.is_empty() {
            self.label_center(g, r, s, Font::Body, c);
        } else {
            let w = self.text(s, Font::Body, r.w).w;
            let x = r.x + (r.w - (w + 24.0)) / 2.0;
            self.label(g, rect(x, r.y, 20.0, r.h), ic, Font::Icon, c);
            self.label(g, rect(x + 24.0, r.y, w + 2.0, r.h), s, Font::Body, c);
        }
        self.focus_ring(g, i, r, 6.0);
        clicked
    }

    /// Filled button for the main action on a screen.
    pub fn primary(&mut self, g: &Gfx, i: Id, r: Rect, s: &str) -> bool {
        let (hot, held, clicked) = self.click(i, r);
        let t = self.ease(i, hot as u8 as f32, 22.0);
        let p = self.p;
        let c = p.accent.mix(p.ink, t * 0.12 + held as u8 as f32 * 0.1);
        g.fill_round(r, 6.0, c);
        self.label_center(g, r, s, Font::Strong, p.on_accent);
        self.focus_ring(g, i, r, 6.0);
        clicked
    }

    /// Outlined button for secondary actions.
    pub fn outline(&mut self, g: &Gfx, i: Id, r: Rect, s: &str) -> bool {
        let (hot, held, clicked) = self.click(i, r);
        let t = self.ease(i, hot as u8 as f32, 22.0);
        let p = self.p;
        g.fill_round(r, 6.0, if held { p.press } else { p.hover.alpha(t) });
        g.stroke_round(r, 6.0, p.page.mix(p.ink, 0.25), g.hair().max(1.0));
        self.label_center(g, r.inset(8.0, 0.0), s, Font::Body, p.ink);
        self.focus_ring(g, i, r, 6.0);
        clicked
    }

    /// Two or more exclusive choices.
    pub fn segments(&mut self, g: &Gfx, i: Id, r: Rect, items: &[&str], sel: usize) -> Option<usize> {
        let p = self.p;
        g.fill_round(r, 7.0, p.hover);
        let w = r.w / items.len() as f32;
        let x = self.ease(i, sel as f32, 24.0);
        let knob = rect(r.x + x * w + 2.0, r.y + 2.0, w - 4.0, r.h - 4.0);
        g.fill_round(knob, 5.0, if p.dark { p.press } else { p.page });
        g.stroke_round(knob, 5.0, p.line, g.hair());
        let mut out = None;
        for (k, s) in items.iter().enumerate() {
            let c = rect(r.x + k as f32 * w, r.y, w, r.h);
            let k2 = i ^ (k as u64 + 1).wrapping_mul(0x9E37_79B9);
            let (_, _, clicked) = self.click(k2, c);
            self.label_center(g, c, s, if k == sel { Font::Strong } else { Font::Body }, if k == sel { p.ink } else { p.muted });
            self.focus_ring(g, k2, c, 6.0);
            if clicked && k != sel {
                out = Some(k);
            }
        }
        out
    }

    pub fn toggle(&mut self, g: &Gfx, i: Id, r: Rect, s: &str, on: bool) -> bool {
        let (hot, _, clicked) = self.click(i, r);
        let p = self.p;
        self.label(g, rect(r.x, r.y, r.w - 52.0, r.h), s, Font::Body, p.ink);
        let t = self.ease(i, on as u8 as f32, 20.0);
        let b = rect(r.right() - 38.0, r.cy() - 10.0, 38.0, 20.0);
        g.fill_round(b, 10.0, p.page.mix(p.ink, 0.22).mix(p.accent, t).mix(p.ink, if hot { 0.08 } else { 0.0 }));
        g.circle(b.x + 10.0 + t * 18.0, b.cy(), 7.0, if t > 0.5 { p.on_accent } else { p.page });
        self.focus_ring(g, i, b, 10.0);
        clicked
    }

    /// Slider with its name and value above the track. `step` also sets the arrow keys.
    pub fn slider(&mut self, g: &Gfx, i: Id, r: Rect, name: &str, value: &str, v: f32, lo: f32, hi: f32, step: f32) -> Option<f32> {
        let p = self.p;
        let head = rect(r.x, r.y, r.w, 20.0);
        self.label(g, head, name, Font::Body, p.ink);
        self.label_right(g, head, value, Font::Body, p.muted);
        self.track(g, i, rect(r.x, r.y + 22.0, r.w, 20.0), v, lo, hi, step)
    }

    pub fn track(&mut self, g: &Gfx, i: Id, r: Rect, v: f32, lo: f32, hi: f32, step: f32) -> Option<f32> {
        let p = self.p;
        let (hot, _, _) = self.click(i, r);
        let held = self.active == i;
        let k = 8.0;
        let (x0, w) = (r.x + k, r.w - 2.0 * k);
        let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        g.fill_round(rect(r.x, r.cy() - 2.0, r.w, 4.0), 2.0, p.page.mix(p.ink, 0.18));
        g.fill_round(rect(r.x, r.cy() - 2.0, k + t * w, 4.0), 2.0, p.accent);
        let grow = self.ease(i, (hot || held) as u8 as f32, 22.0);
        g.circle(x0 + t * w, r.cy(), k - 1.0 + grow, p.accent);
        g.circle(x0 + t * w, r.cy(), k - 4.0 + grow - held as u8 as f32, p.panel);
        if self.ring && self.focus == i {
            g.ring(x0 + t * w, r.cy(), k + 3.0, p.accent, 2.0);
        }
        let mut n = v;
        if held && self.input.down || held && self.input.release {
            n = lo + ((self.input.at.0 - x0) / w).clamp(0.0, 1.0) * (hi - lo);
            n = lo + ((n - lo) / step).round() * step;
        }
        if self.focus == i && self.ring && self.nudge != 0.0 {
            n = v + self.nudge * step;
        }
        n = n.clamp(lo, hi);
        ((n - v).abs() > step * 0.01).then_some(n)
    }

    /// One-line text field. Returns true when the text changed.
    pub fn field(&mut self, g: &Gfx, i: Id, r: Rect, s: &mut String, hint: &str, secret: bool) -> bool {
        self.order.push(i);
        let p = self.p;
        let over = self.reachable(r);
        let focused = self.focus == i;
        g.fill_round(r, 6.0, p.page);
        g.stroke_round(r, 6.0, if focused { p.accent } else { p.page.mix(p.ink, 0.25) }, if focused { 2.0 } else { g.hair().max(1.0) });
        let inner = r.inset(10.0, 0.0);
        let shown = if secret { "\u{2022}".repeat(s.chars().count()) } else { s.clone() };
        let t = self.text(&shown, Font::Body, 1e5);
        let mut u: Vec<u16> = s.encode_utf16().collect();
        let x_of = |at: usize| unsafe {
            let (mut x, mut y) = (0.0, 0.0);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            let _ = t.l.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut m);
            x
        };
        let at_x = |x: f32| unsafe {
            let (mut tr, mut ins) = (BOOL(0), BOOL(0));
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            let _ = t.l.HitTestPoint(x, 5.0, &mut tr, &mut ins, &mut m);
            m.textPosition as usize + tr.0 as usize
        };
        if over {
            self.cursor = Cursor::Text;
        }
        if over && self.input.press {
            self.active = i;
            self.focus = i;
            self.ring = false;
            let a = at_x(self.input.at.0 - inner.x + self.field.scroll).min(u.len());
            self.field.caret = a;
            if !self.input.shift {
                self.field.anchor = a;
            }
            if self.input.clicks > 1 {
                (self.field.anchor, self.field.caret) = (0, u.len());
            }
        } else if self.active == i && self.input.down && self.input.clicks < 2 {
            self.field.caret = at_x(self.input.at.0 - inner.x + self.field.scroll).min(u.len());
        }
        let mut changed = false;
        if focused {
            let mut f = self.field.clone();
            f.caret = f.caret.min(u.len());
            f.anchor = f.anchor.min(u.len());
            let shift = self.input.shift;
            let cut = |f: &mut Field, u: &mut Vec<u16>| {
                let (a, b) = (f.caret.min(f.anchor), f.caret.max(f.anchor));
                u.drain(a..b);
                (f.caret, f.anchor) = (a, a);
                a != b
            };
            let step = |u: &[u16], at: usize, d: i32| {
                let n = (at as i32 + d).clamp(0, u.len() as i32) as usize;
                // Do not stop between the halves of a surrogate pair.
                if n > 0 && n < u.len() && (0xDC00..0xE000).contains(&u[n]) { (n as i32 + d) as usize } else { n }
            };
            for e in std::mem::take(&mut self.edits) {
                match e {
                    Edit::Left | Edit::Right => {
                        let d = if e == Edit::Left { -1 } else { 1 };
                        f.caret = if f.caret != f.anchor && !shift { if d < 0 { f.caret.min(f.anchor) } else { f.caret.max(f.anchor) } } else { step(&u, f.caret, d) };
                        if !shift {
                            f.anchor = f.caret;
                        }
                    }
                    Edit::Home | Edit::End => {
                        f.caret = if e == Edit::Home { 0 } else { u.len() };
                        if !shift {
                            f.anchor = f.caret;
                        }
                    }
                    Edit::Back | Edit::Delete => {
                        if f.caret == f.anchor {
                            f.anchor = step(&u, f.caret, if e == Edit::Back { -1 } else { 1 });
                        }
                        changed |= cut(&mut f, &mut u);
                    }
                    Edit::SelectAll => (f.anchor, f.caret) = (0, u.len()),
                    Edit::Copy | Edit::Cut => {
                        let (a, b) = (f.caret.min(f.anchor), f.caret.max(f.anchor));
                        if a < b && !secret {
                            self.copied = Some(String::from_utf16_lossy(&u[a..b]));
                        }
                        if e == Edit::Cut {
                            changed |= cut(&mut f, &mut u);
                        }
                    }
                    Edit::Paste => {
                        if let Some(c) = self.clipboard.take() {
                            let c: Vec<u16> = c.trim().replace(['\r', '\n'], " ").encode_utf16().collect();
                            cut(&mut f, &mut u);
                            u.splice(f.caret..f.caret, c.iter().copied());
                            f.caret += c.len();
                            f.anchor = f.caret;
                            changed = true;
                        }
                    }
                    e => self.edits.push(e),
                }
            }
            if !self.chars.is_empty() {
                let c: Vec<u16> = std::mem::take(&mut self.chars).encode_utf16().collect();
                cut(&mut f, &mut u);
                u.splice(f.caret..f.caret, c.iter().copied());
                f.caret += c.len();
                f.anchor = f.caret;
                changed = true;
            }
            self.field = f;
            if changed {
                *s = String::from_utf16_lossy(&u);
                self.moving = true;
            } else {
                let cx = x_of(self.field.caret);
                let hi = cx.max(0.0);
                self.field.scroll = self.field.scroll.clamp((cx - inner.w + 2.0).clamp(0.0, hi), hi);
            }
        }
        g.clip(inner.inset(-2.0, 0.0));
        let sc = if focused { self.field.scroll } else { 0.0 };
        let (x, y) = (inner.x - sc, r.y + (r.h - t.h) / 2.0);
        if focused && !changed {
            let (a, b) = (x_of(self.field.caret.min(self.field.anchor)), x_of(self.field.caret.max(self.field.anchor)));
            if b > a {
                g.fill(rect(x + a, y, b - a, t.h), p.select);
            }
        }
        if s.is_empty() {
            self.label(g, inner, hint, Font::Body, p.muted);
        } else {
            g.text(&t.l, x, g.snap(y), p.ink);
        }
        if focused && !changed {
            g.fill(rect(g.snap(x + x_of(self.field.caret)), y, g.hair().max(1.0), t.h), p.ink);
        }
        g.unclip();
        changed
    }

    /// Begin a vertically scrolling region. Returns the offset to subtract from content.
    pub fn scroll_begin(&mut self, g: &Gfx, i: Id, r: Rect) -> f32 {
        self.clip(g, r);
        let to = self.scrolls.get(&i).copied().unwrap_or(0.0);
        g.snap(self.ease(i ^ 0x5CA1, to, 24.0))
    }

    pub fn scroll_end(&mut self, g: &Gfx, i: Id, r: Rect, content: f32) {
        self.unclip(g);
        let max = (content - r.h).max(0.0);
        let mut s = self.scrolls.get(&i).copied().unwrap_or(0.0);
        if self.reachable(r) && self.input.wheel != 0.0 {
            s += self.input.wheel;
            self.input.wheel = 0.0;
            self.moving = true;
        }
        s = s.clamp(0.0, max);
        if max > 0.0 {
            let bar = rect(r.right() - 10.0, r.y + 2.0, 10.0, r.h - 4.0);
            let len = (bar.h * r.h / content).max(28.0);
            let y = bar.y + (bar.h - len) * s / max;
            let k = i ^ 0x5C;
            let over = self.reachable(bar);
            if over && self.input.press {
                self.active = k;
                self.drag_from = (0.0, if self.input.at.1 >= y && self.input.at.1 < y + len { self.input.at.1 - y } else { len / 2.0 });
            }
            let held = self.active == k;
            if held {
                s = ((self.input.at.1 - self.drag_from.1 - bar.y) / (bar.h - len) * max).clamp(0.0, max);
                self.moving = true;
            }
            let near = self.reachable(r) || held;
            let t = self.ease(k, near as u8 as f32, 14.0);
            let w = if over || held { 6.0 } else { 3.0 };
            if t > 0.01 {
                g.fill_round(rect(bar.right() - w - 2.0, y, w, len), w / 2.0, self.p.ink.alpha(0.3 * t));
            }
        }
        self.scrolls.insert(i, s);
    }

    /// Scroll a list so that `y..y+h` is inside a view `view` tall.
    pub fn scroll_to(&mut self, i: Id, y: f32, h: f32, view: f32) {
        let s = self.scrolls.entry(i).or_insert(0.0);
        if y < *s || y + h > *s + view {
            *s = (y - (view - h) / 2.0).max(0.0);
        }
    }

    /// Row in a list. Returns whether it was clicked.
    pub fn row(&mut self, g: &Gfx, i: Id, r: Rect, on: bool) -> bool {
        let (hot, held, clicked) = self.click(i, r);
        let p = self.p;
        if on {
            g.fill_round(r, 6.0, p.page.mix(p.accent, 0.12));
        } else if hot {
            g.fill_round(r, 6.0, if held { p.press } else { p.hover });
        }
        self.focus_ring(g, i, r.inset(2.0, 2.0), 4.0);
        clicked
    }

    pub fn active(&self) -> Id {
        self.active
    }
    pub fn grab(&mut self, i: Id) {
        self.active = i;
        self.drag_from = self.input.at;
    }
}
