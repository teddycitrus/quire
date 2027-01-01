//! Everything the app draws around the page.

use crate::app::*;
use crate::doc::*;
use crate::geom::*;
use crate::keys::*;
use crate::look::*;
use crate::store::{AMOUNTS, AutoNight, Voice};
use crate::ui::*;
use crate::view::Marks;

/// Faces that suit long reading, best first. Only installed ones are offered.
const READING: [&str; 14] = [
    "Sitka Text",
    "Georgia",
    "Cambria",
    "Constantia",
    "Palatino Linotype",
    "Book Antiqua",
    "Garamond",
    "Literata",
    "Merriweather",
    "Times New Roman",
    "Segoe UI",
    "Calibri",
    "Verdana",
    "OpenDyslexic",
];

fn pct(v: f32) -> String {
    format!("{:.0}%", v * 100.0)
}

impl App {
    /// Handle input and draw one frame.
    pub fn frame(&mut self, dt: f32) {
        self.poll();
        self.ui.animate = self.store.settings.animate;
        self.ui.begin(dt);
        self.dirty = false;
        self.g.begin(self.pal.page);
        if self.pop != Pop::None {
            self.ui.modal = Some(self.pop_at);
            // Clicking anywhere else closes the popup and does nothing more.
            if self.ui.input.press && !self.pop_at.has(self.ui.input.at) {
                self.pop = Pop::None;
                self.ui.modal = Some(Rect::default());
                self.dirty = true;
            }
        }
        if self.book.is_some() {
            self.reader()
        } else {
            self.home()
        }
        self.popup();
        self.messages();
        let g = &self.g;
        self.ui.end(g);
        // Dimming comes last so that it covers pictures and controls alike.
        let b = self.store.settings.look.brightness;
        if b < 1.0 {
            let (w, h) = self.g.size();
            self.g.fill(rect(0.0, 0.0, w, h), rgb(0).alpha(1.0 - b));
        }
        if let Some(c) = self.ui.copied.take() {
            self.later.push(Later::Copy(c));
        }
        if !self.g.end() {
            self.g.generation = u32::MAX;
        }
    }

    // ---- library ----

    fn home(&mut self) {
        let (w, h) = self.g.size();
        let p = self.pal;
        let side = if matches!(self.panel, Panel::Settings | Panel::Theme) { PANEL_W.min(w) } else { 0.0 };
        let notice = self.notice_rect();
        self.ui.covered = vec![rect(w - side, 0.0, side, h), notice];
        let main = rect(0.0, 0.0, if w - side > 420.0 { w - side } else { w }, h);
        let pad = (main.w * 0.05).clamp(20.0, 56.0);

        if self.store.books.is_empty() && self.loading.is_none() && !self.importing {
            let y = h * 0.36;
            let full = rect(main.x, y - 60.0, main.w, 48.0);
            self.ui.label_center(&self.g, full, "Drop a book here", if main.w > 560.0 { Font::Heading } else { Font::Title }, p.ink);
            if self.ui.primary(&self.g, id("open"), rect(main.cx() - 80.0, y + 14.0, 160.0, 42.0), "Open a book") {
                self.later.push(Later::OpenDialog);
            }
            let note = rect(main.cx() - 210.0f32.min(main.w / 2.0 - 16.0), y + 78.0, 420.0f32.min(main.w - 32.0), 60.0);
            let t = self.ui.text_with("EPUB, MOBI, AZW3, FB2, PDF, comics, Word, RTF, HTML, Markdown and plain text all work. Drop a folder to add every book in it.", Font::Body, note.w, None, 0);
            unsafe {
                let _ = t.l.SetTextAlignment(windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            self.g.text(&t.l, note.x, note.y, p.muted);
            self.corner(main);
            self.ui.covered = vec![notice];
            self.right_panel(rect(w - side, 0.0, side, h));
            self.ui.covered.clear();
            return;
        }

        let list = id("library");
        let top = 92.0;
        let view = rect(main.x, top, main.w, h - top);
        let (cw, gap) = (152.0, 28.0);
        let cols = (((main.w - pad * 2.0 + gap) / (cw + gap)).floor() as usize).max(1);
        let step = (main.w - pad * 2.0 - cw * cols as f32) / (cols.max(2) - 1) as f32;
        let step = cw + step.min(gap * 1.7);
        let ch = cw * 1.5;
        let rh = ch + 84.0;
        let off = self.ui.scroll_begin(&self.g, list, view);
        let mut remove = None;
        let mut open = None;
        let books = std::mem::take(&mut self.store.books);
        let mut fresh = 0;
        for (i, b) in books.iter().enumerate() {
            let c = rect(main.x + pad + (i % cols) as f32 * step, top + 8.0 + (i / cols) as f32 * rh - off, cw, ch);
            if c.bottom() + 84.0 < top || c.y > h {
                continue;
            }
            // Load a few covers per frame so a large library stays smooth while scrolling.
            if !self.covers.contains_key(&b.id) {
                if fresh < 4 {
                    fresh += 1;
                    let px = std::fs::read(self.store.cover_path(&b.id)).ok().and_then(|d| crate::gfx::decode(&d, |w, h| (w as u32, h as u32)));
                    self.covers.insert(b.id.clone(), px.and_then(|p| self.g.bitmap(&p).ok()));
                } else {
                    self.ui.moving = true;
                }
            }
            let k = id(("book", &b.id));
            let cell = rect(c.x - 8.0, c.y - 8.0, c.w + 16.0, rh - 8.0);
            let x = rect(c.right() - 32.0, c.y + 6.0, 26.0, 26.0);
            let over_x = self.ui.over(x);
            let (hot, _, clicked) = self.ui.click(k, cell);
            let t = self.ui.ease(k, hot as u8 as f32, 18.0);
            if t > 0.0 {
                self.g.fill_round(cell, 10.0, p.hover.alpha(t));
            }
            match self.covers.get(&b.id).cloned().flatten() {
                Some(bmp) => {
                    let s = unsafe { bmp.GetSize() };
                    let k = (cw / s.width).min(ch / s.height);
                    let r = rect(c.x + (cw - s.width * k) / 2.0, c.bottom() - s.height * k, s.width * k, s.height * k);
                    self.g.draw_bitmap_round(&bmp, r, 4.0);
                    self.g.stroke_round(r, 4.0, p.ink.alpha(0.16), self.g.hair());
                }
                None => {
                    self.g.fill_round(c, 4.0, p.page.mix(p.accent, 0.12));
                    self.g.fill(rect(c.x + 14.0, c.y + 18.0, 26.0, 3.0), p.accent);
                    let r = c.inset(14.0, 30.0);
                    let t = self.ui.text_with(&b.title, Font::Title, r.w, None, 5);
                    self.g.text(&t.l, r.x, r.y, p.ink);
                }
            }
            let mut y = c.bottom() + 9.0;
            if b.done > 0.0 {
                let bar = rect(c.x, y, cw, 3.0);
                self.g.fill_round(bar, 1.5, p.page.mix(p.ink, 0.16));
                self.g.fill_round(rect(bar.x, bar.y, (cw * b.done).max(3.0), 3.0), 1.5, p.accent);
            }
            y += 9.0;
            let t = self.ui.text_with(&b.title, Font::Strong, cw, None, 2);
            self.g.text(&t.l, c.x, self.g.snap(y), p.ink);
            if !b.author.is_empty() {
                let r = rect(c.x, y + t.h + 1.0, cw, 18.0);
                self.ui.label(&self.g, r, &b.author, Font::Small, p.muted);
            }
            if self.ui.ring && self.ui.focus == k {
                self.g.stroke_round(cell, 10.0, p.accent, 2.0);
            }
            if hot {
                self.g.fill_round(x, 6.0, if over_x { p.accent } else { p.page.alpha(0.92) });
                self.ui.label_center(&self.g, x, icon::CLOSE, Font::IconSmall, if over_x { p.on_accent } else { p.ink });
                self.ui.tip(k ^ 7, x, "Remove from library");
            }
            if clicked {
                if over_x {
                    remove = Some(b.id.clone());
                } else {
                    open = Some(b.clone());
                }
            }
        }
        let rows = books.len().div_ceil(cols);
        self.store.books = books;
        self.ui.scroll_end(&self.g, list, view, rows as f32 * rh + 24.0);

        self.ui.label(&self.g, rect(main.x + pad, 22.0, 300.0, 50.0), "Library", Font::Heading, p.ink);
        if self.importing {
            self.ui.label(&self.g, rect(main.x + pad + 140.0, 32.0, 200.0, 36.0), "Adding books...", Font::Body, p.muted);
        }
        let x = self.corner(main);
        if self.ui.primary(&self.g, id("open"), rect(x - 142.0, 26.0, 136.0, 38.0), "Open a book") {
            self.later.push(Later::OpenDialog);
        }
        if let Some(i) = remove {
            self.store.remove(&i);
            self.covers.remove(&i);
            self.dirty = true;
        }
        if let Some(b) = open {
            self.open(b.path.into());
        }
        self.ui.covered = vec![notice];
        self.right_panel(rect(w - side, 0.0, side, h));
        self.ui.covered.clear();
    }

    /// Buttons in the top right corner of the library. Returns where they begin.
    fn corner(&mut self, main: Rect) -> f32 {
        let night = self.store.settings.night;
        let named = main.w >= 600.0;
        let mut x = main.right() - 14.0;
        for (ic, s, tip, a, on) in [
            (icon::SETTINGS, "", "Settings", Action::Settings, self.panel == Panel::Settings),
            (icon::THEME, if named { "Theme" } else { "" }, "Theme and brightness", Action::Theme, self.panel == Panel::Theme),
            (if night { icon::SUN } else { icon::MOON }, "", if night { "Switch to day" } else { "Switch to night" }, Action::Night, false),
        ] {
            let w = if s.is_empty() { 38.0 } else { 96.0 };
            x -= w;
            let r = rect(x, 26.0, w, 38.0);
            x -= 4.0;
            let k = id(("corner", a as u8));
            if self.ui.button(&self.g, k, r, ic, s, on) {
                self.act(a);
            }
            let t = self.with_key(a, tip);
            self.ui.tip(k, r, t);
        }
        x
    }

    fn with_key(&self, a: Action, s: &str) -> String {
        let n = self.store.settings.keys.label(a);
        if n.is_empty() { s.to_string() } else { format!("{s} ({n})") }
    }

    // ---- reader ----

    fn reader(&mut self) {
        let (w, h) = self.g.size();
        let area = self.page_area();
        let peek = self.peek_shown();
        let open = self.panel != Panel::None || self.side != Side::None;
        let y = self.ui.input.at.1;
        let bars = !self.full || open || self.idle < 2.5 && (0.0..60.0).contains(&y) && !peek.has(self.ui.input.at);
        let bar = if bars { rect(0.0, 0.0, w, TOP) } else { Rect::default() };
        let side = if self.side == Side::None { Rect::default() } else { rect(0.0, TOP, SIDE_W.min(w), h - TOP) };
        let panel = if self.panel == Panel::None { Rect::default() } else { rect(w - PANEL_W.min(w), TOP, PANEL_W.min(w), h - TOP) };
        let dock = self.dock_rect(area);

        // From the bottom up. Each one only gets the mouse where nothing above it is, so that
        // a click never lands on two things.
        let over = [bar, dock, side, panel, peek, self.offer_rect(), self.notice_rect()];
        self.ui.covered = over.to_vec();
        self.page(area);
        self.ui.covered = over[1..].to_vec();
        if bars {
            self.top_bar(w);
        }
        self.ui.covered = over[2..].to_vec();
        self.dock(dock);
        self.ui.covered = over[3..].to_vec();
        self.left_side(side);
        self.ui.covered = over[4..].to_vec();
        self.right_panel(panel);
        self.ui.covered = over[5..].to_vec();
        self.peek(peek);
        self.ui.covered.clear();
    }

    // ---- the chapter list at the left edge ----

    /// Where the list is when it is out.
    fn peek_rect(&self) -> Rect {
        let (w, h) = self.g.size();
        let top = if self.full && self.panel == Panel::None { 0.0 } else { TOP };
        rect(0.0, top, SIDE_W.min(w - 60.0), h - top)
    }

    /// Where it is now, while it slides in or out.
    fn peek_shown(&mut self) -> Rect {
        let r = self.peek_rect();
        let t = self.ui.ease(id("peek"), self.peek.open as u8 as f32, 18.0);
        if t == 0.0 || self.side != Side::None { Rect::default() } else { rect(self.g.snap((t - 1.0) * r.w), r.y, r.w, r.h) }
    }

    fn peek(&mut self, r: Rect) {
        if r.w == 0.0 {
            return;
        }
        let p = self.pal;
        self.g.fill(r, p.panel);
        self.g.fill(rect(r.right() - self.g.hair(), r.y, self.g.hair(), r.h), p.line);
        self.contents(rect(r.x, r.y + 10.0, r.w, r.h - 10.0));
    }

    /// Slide the list out once the mouse has rested at the edge, and back once it has left.
    pub(crate) fn watch_edge(&mut self, dt: f32) {
        let at = self.ui.input.at;
        let (w, h) = self.g.size();
        let room = self.panel == Panel::None || w >= SIDE_W + PANEL_W;
        if self.book.is_none() || self.loading.is_some() || self.side != Side::None || self.pop != Pop::None || !room {
            self.dirty |= self.peek.open;
            self.peek = Peek::default();
            return;
        }
        let near = (0.0..EDGE).contains(&at.0) && (60.0..h).contains(&at.1) && !self.dock_rect(self.page_area()).has(at);
        let r = self.peek_rect();
        let inside = rect(r.x, r.y, r.w + 16.0, r.h).has(at);
        let p = &mut self.peek;
        p.shut &= near;
        let want = if p.open { inside || self.ui.dragging() } else { near && !p.shut && !self.ui.input.down };
        if want == p.open {
            p.wait = None;
        } else if let Some(t) = &mut p.wait {
            *t += dt;
            if *t + 0.001 >= p.needs() {
                (p.open, p.wait) = (want, None);
                // Begin at the current chapter, wherever the list was left.
                self.ui.scrolls.remove(&id("toc-key"));
                self.dirty = true;
            }
        } else {
            p.wait = Some(0.0);
        }
    }

    fn page(&mut self, area: Rect) {
        self.page_input(area);
        let auto = !self.store.settings.steps && self.auto.as_ref().is_some_and(|a| !a.paused);
        let slide = self.slide;
        let Some(b) = &mut self.book else { return };
        b.view.smooth = auto;
        b.view.set_scale(self.g.scale);
        b.view.set_area(area);
        b.view.compose();
        let (a, z) = (b.view.first_visible(), b.view.last_visible());
        let hits = &self.find.hits;
        let show = self.side == Side::Find;
        let from = hits.partition_point(|x| x.1 + 4000 < a);
        let to = hits.partition_point(|x| x.0 <= z + 4000);
        let m = Marks {
            select: self.sel,
            found: if show && from < to { &hits[from..to] } else { &[] },
            current: self.find.at.filter(|_| show).and_then(|i| hits.get(i).copied()),
            sentence: self.speech.sentence(),
            word: self.speech.word(),
            hover_link: self.hover_link,
        };
        if let Some((t, dir)) = slide {
            // The new page glides in from the side it comes from.
            self.g.clip(area);
            self.g.offset(t * 48.0 * dir as f32, 0.0);
            b.view.draw(&self.g, &self.pal, &mut self.pics, &m, false);
            self.g.offset(0.0, 0.0);
            self.g.fill(area, self.pal.page.alpha((t * 1.1).min(1.0)));
            self.g.unclip();
        } else {
            b.view.draw(&self.g, &self.pal, &mut self.pics, &m, auto);
        }
        // A bar beside the first new line, so the eye finds its place after a jump.
        if let Some((pos, t)) = self.mark
            && let Some((y0, y1)) = b.view.line_y(pos)
            && y0 > area.y + 8.0
            && !b.view.fixed()
        {
            let x = area.x + (area.w - b.view.col) / 2.0 - 14.0;
            self.g.fill_round(rect(x, y0 + 4.0, 3.0, y1 - y0 - 8.0), 1.5, self.pal.accent.alpha((t * 2.0).min(1.0)));
        }
    }

    fn page_input(&mut self, area: Rect) {
        let at = self.ui.input.at;
        let over = self.ui.over(area) && self.pop == Pop::None;
        let Some(b) = &mut self.book else { return };
        let fixed = b.view.fixed();
        let old = self.hover_link;
        self.hover_link = None;
        if over && (self.ui.input.press || self.ui.input.wheel != 0.0) {
            // Whoever turns pages or scrolls with the mouse at the edge wants the page.
            self.peek.shut = true;
        }
        if over && self.ui.input.wheel != 0.0 {
            let d = self.ui.input.wheel;
            if b.view.look.paged {
                // One notch is one page. Small precise steps add up to a page first.
                self.glide += d;
                if self.glide.abs() >= 60.0 {
                    let dir = self.glide.signum() as i32;
                    self.glide = 0.0;
                    self.turn(dir);
                }
                self.glide = if self.glide.abs() < 60.0 { 0.0 } else { self.glide };
            } else {
                self.glide += d;
            }
            self.dirty = true;
        }
        let Some(b) = &mut self.book else { return };
        if over || self.drag.is_some() {
            let hit = b.view.hit(at);
            if over && !fixed {
                self.hover_link = hit.link;
                if hit.link.is_some_and(|l| b.view.doc.links[l as usize] != Link::Dead) {
                    self.ui.cursor = Cursor::Hand;
                } else if hit.on_text {
                    self.ui.cursor = Cursor::Text;
                }
            }
            if over && self.ui.input.press {
                self.dragged = false;
                self.pop = Pop::None;
                let r = match self.ui.input.clicks {
                    _ if fixed => (hit.pos, hit.pos),
                    1 if self.ui.input.shift && self.sel.is_some() => (self.sel.unwrap().0, hit.pos),
                    1 => (hit.pos, hit.pos),
                    2 => b.view.word_at(hit.pos),
                    _ => {
                        let k = &b.view.doc.blocks[b.view.doc.block_at(hit.pos)];
                        (k.start, k.end)
                    }
                };
                self.sel = (r.0 != r.1).then_some((r.0.min(r.1), r.0.max(r.1)));
                self.drag = Some(r);
                self.menu_hit = hit.pos;
            } else if let Some(d) = self.drag
                && self.ui.input.down
                && !fixed
            {
                let (lo, hi) = if self.ui.input.clicks == 2 { b.view.word_at(hit.pos) } else { (hit.pos, hit.pos) };
                let s = (d.0.min(lo), d.1.max(hi));
                if s.0 != s.1 {
                    self.sel = Some(s);
                    self.dragged |= hit.pos != d.0;
                }
                // Dragging past an edge scrolls.
                if !b.view.look.paged && (at.1 < area.y || at.1 > area.bottom()) {
                    let d = if at.1 < area.y { at.1 - area.y } else { at.1 - area.bottom() };
                    b.view.scroll(d.clamp(-40.0, 40.0) * 0.4);
                    self.dirty = true;
                }
            }
            if self.drag.is_some() && self.ui.input.release {
                self.drag = None;
                if !self.dragged && self.ui.input.clicks == 1 && self.sel.is_none() && over {
                    if let Some(l) = hit.link {
                        self.follow(l);
                    } else if b.view.look.paged && !hit.on_text {
                        // The outer thirds turn pages, like tapping an e-reader.
                        let x = (at.0 - area.x) / area.w;
                        if x < 0.3 {
                            self.turn(-1);
                        } else if x > 0.7 {
                            self.turn(1);
                        }
                    }
                }
            }
            if over && self.ui.input.context {
                self.menu_hit = hit.pos;
                let mut items = Vec::new();
                if self.sel.is_some() {
                    items.push((App::MENU_COPY, "Copy".to_string()));
                    items.push((App::MENU_FIND, "Find in this book".to_string()));
                    items.push((App::MENU_WEB, "Search the web".to_string()));
                    items.push((0, String::new()));
                }
                if !fixed {
                    items.push((App::MENU_LISTEN, "Listen from here".to_string()));
                }
                items.push((App::MENU_BOOKMARK, if self.marked().is_some() { "Remove bookmark" } else { "Bookmark this page" }.to_string()));
                self.later.push(Later::Menu(items));
            }
        }
        if old != self.hover_link {
            self.dirty = true;
        }
    }

    fn top_bar(&mut self, w: f32) {
        let p = self.pal;
        let bar = rect(0.0, 0.0, w, TOP);
        self.g.fill(bar, p.page);
        self.g.fill(rect(0.0, TOP - self.g.hair(), w, self.g.hair()), p.line);
        let wide = w >= 1060.0;
        let mut l = bar.inset(8.0, 6.0);
        // (icon, label, action, on, on the right)
        let marked = self.marked().is_some();
        let night = self.store.settings.night;
        let left = [(icon::LIBRARY, "Library", Action::Library, false), (icon::CONTENTS, "Contents", Action::Contents, matches!(self.side, Side::Contents | Side::Bookmarks))];
        let right = [
            (icon::SETTINGS, "Settings", Action::Settings, self.panel == Panel::Settings),
            (if self.full { icon::UNFULL } else { icon::FULL }, "Full screen", Action::FullScreen, false),
            (if night { icon::SUN } else { icon::MOON }, if night { "Switch to day" } else { "Switch to night" }, Action::Night, false),
            (icon::THEME, "Theme", Action::Theme, self.panel == Panel::Theme),
            (icon::TEXT, "Text", Action::Text, self.panel == Panel::Text),
            (icon::LISTEN, "Listen", Action::Listen, self.speech.active() || self.panel == Panel::Listen),
            (icon::SCROLL, "Auto-scroll", Action::AutoScroll, self.auto.is_some()),
            (if marked { icon::BOOKMARK_ON } else { icon::BOOKMARK_OFF }, "Bookmark", Action::Bookmark, marked),
            (icon::SEARCH, "Find", Action::Find, self.side == Side::Find),
        ];
        for (ic, s, a, on) in left {
            let label = if w >= 620.0 { s } else { "" };
            let bw = if label.is_empty() { 40.0 } else { self.ui.text(s, Font::Body, 200.0).w + 48.0 };
            let r = l.take_left(bw);
            l.take_left(2.0);
            let k = id(("bar", s));
            if self.ui.button(&self.g, k, r, ic, label, on) {
                self.act(a);
            }
            let t = self.with_key(a, s);
            self.ui.tip(k, r, t);
        }
        if !self.history.is_empty() {
            let r = l.take_left(if w >= 720.0 { 78.0 } else { 40.0 });
            if self.ui.button(&self.g, id("back"), r, icon::BACK, if w >= 720.0 { "Back" } else { "" }, false) {
                self.act(Action::GoBack);
            }
            let t = self.with_key(Action::GoBack, "Back to where you were");
            self.ui.tip(id("back"), r, t);
        }
        let fixed_only = self.book.as_ref().is_some_and(|b| b.view.fixed() && b.view.doc.res.pdf().is_none());
        for (i, (ic, s, a, on)) in right.into_iter().enumerate() {
            if fixed_only && matches!(a, Action::Listen | Action::Find) {
                continue;
            }
            let label = if wide && i > 2 { s } else { "" };
            let bw = if label.is_empty() { 40.0 } else { self.ui.text(s, Font::Body, 200.0).w + 46.0 };
            if l.w < bw {
                break;
            }
            let r = l.take_right(bw);
            l.take_right(2.0);
            let k = id(("bar", s));
            if self.ui.button(&self.g, k, r, ic, label, on) {
                if a == Action::Listen && !self.speech.active() && self.panel != Panel::Listen {
                    self.panel = Panel::Listen;
                }
                self.act(a);
            }
            let t = self.with_key(a, s);
            self.ui.tip(k, r, t);
        }
    }

    /// Where the reader is in the book, and a line to drag along. Sits under the chapters.
    fn place(&mut self, r: Rect) {
        let p = self.pal;
        self.g.fill(rect(r.x, r.y, r.w, self.g.hair()), p.line);
        let cur = self.toc_index();
        let track = rect(r.x + 20.0, r.y + 10.0, r.w - 40.0, 16.0);
        let k = id("scrub");
        let (hot, _, _) = self.ui.click(k, track);
        let held = self.ui.active() == k;
        let Some(b) = &mut self.book else { return };
        let len = b.view.doc.len().max(1) as f32;
        let mut t = b.view.progress();
        let at = ((self.ui.input.at.0 - track.x) / track.w).clamp(0.0, 1.0);
        if held && self.ui.input.down {
            if self.ui.input.press {
                self.history.push(b.view.anchor);
            }
            t = at;
            b.view.goto((at * len) as u32);
            self.glide = 0.0;
            if let Some(a) = &mut self.auto {
                a.left = 0.0;
            }
            self.dirty = true;
        }
        let grow = self.ui.ease(k, (hot || held) as u8 as f32, 20.0);
        let hh = 3.0 + grow * 2.0;
        self.g.fill_round(rect(track.x, track.cy() - hh / 2.0, track.w, hh), hh / 2.0, p.page.mix(p.ink, 0.16));
        self.g.fill_round(rect(track.x, track.cy() - hh / 2.0, (track.w * t).max(hh), hh), hh / 2.0, p.accent);
        if grow > 0.05 {
            self.g.circle(track.x + track.w * t, track.cy(), 4.0 + 3.0 * grow, p.accent);
        }
        let d = b.view.doc.clone();
        let (anchor, last) = (b.view.anchor, b.view.last_visible());
        let (left, right) = if hot || held {
            // What is under the mouse.
            let pos = (at * len) as u32;
            if d.is_paged() { (format!("Page {}", d.block_at(pos) + 1), String::new()) } else { (d.toc_at(pos).map_or(String::new(), |i| d.toc[i].title.clone()), pct(at)) }
        } else if d.is_paged() {
            (format!("Page {} of {}", d.block_at(anchor) + 1, d.blocks.len()), String::new())
        } else if t >= 1.0 {
            (pct(t), String::new())
        } else {
            let end = d.toc.iter().map(|t| t.pos).filter(|p| *p > anchor && cur.is_none_or(|i| *p > d.toc[i].pos)).min().unwrap_or(d.len());
            let min = end.saturating_sub(last.min(end)) as f32 / 6.0 / 230.0;
            (pct(t), if min < 1.0 { "Less than a minute left in chapter".into() } else { format!("{min:.0} min left in chapter") })
        };
        let line = rect(track.x, r.y + 28.0, track.w, 20.0);
        let rw = self.ui.label_right(&self.g, line, &right, Font::Small, p.muted);
        self.ui.label(&self.g, rect(line.x, line.y, (line.w - rw - 16.0).max(0.0), line.h), &left, Font::Small, p.muted);
    }

    // ---- floating transport for listening and auto-scroll ----

    fn dock_rect(&self, area: Rect) -> Rect {
        let w = if self.speech.active() {
            456.0
        } else if self.auto.is_some() {
            560.0
        } else {
            return Rect::default();
        };
        let w = f32::min(w, area.w - 16.0);
        rect((area.cx() - w / 2.0).round(), area.bottom() + 6.0, w, self.dock_height() - 12.0)
    }

    fn dock(&mut self, r: Rect) {
        if r.w == 0.0 {
            return;
        }
        let p = self.pal;
        self.g.fill_round(r, 12.0, p.panel);
        self.g.stroke_round(r, 12.0, p.page.mix(p.ink, 0.22), self.g.hair().max(1.0));
        let mut c = r.inset(8.0, 7.0);
        if self.speech.active() {
            for (ic, a, tip) in [
                (icon::PREV, Action::PrevSentence, "Previous sentence"),
                (if self.speech.paused() { icon::PLAY } else { icon::PAUSE }, Action::Listen, "Play or pause"),
                (icon::NEXT, Action::NextSentence, "Next sentence"),
            ] {
                let b = c.take_left(38.0);
                if self.ui.button(&self.g, id(("dock", tip)), b, ic, "", false) {
                    self.act(a);
                }
                self.ui.tip(id(("dock", tip)), b, tip);
            }
            let close = c.take_right(38.0);
            if self.ui.button(&self.g, id("dock-close"), close, icon::CLOSE, "", false) {
                self.speech.stop();
                self.dirty = true;
            }
            self.ui.tip(id("dock-close"), close, "Stop");
            let rate = self.store.settings.rate;
            let v = c.take_right(46.0);
            self.ui.label_center(&self.g, v, &format!("{rate:.1}x"), Font::Body, p.ink);
            let track = rect(c.right() - 92.0, c.y + 9.0, 92.0, 20.0);
            if let Some(v) = self.ui.track(&self.g, id("rate"), track, rate, 0.5, 3.0, 0.1) {
                self.set_rate((v * 10.0).round() / 10.0);
            }
            self.ui.tip(id("rate"), track, "Speed");
            c.w -= 104.0;
            c.x += 4.0;
            let name = if self.speech.waiting() { "Preparing..." } else { self.speech.voice_name() }.to_string();
            let i = id("dock-voice");
            if self.ui.button(&self.g, i, c, "", &name, self.panel == Panel::Listen) {
                self.panel = if self.panel == Panel::Listen { Panel::None } else { Panel::Listen };
                self.dirty = true;
            }
            self.ui.tip(i, c, "Voices");
        } else if self.auto.is_some() {
            self.auto_dock(c);
        }
    }

    fn auto_dock(&mut self, mut c: Rect) {
        let p = self.pal;
        let steps = self.store.settings.steps;
        let paused = self.auto.as_ref().is_some_and(|a| a.paused);
        let mut top = c.take_top(38.0);
        c.take_top(6.0);
        let b = top.take_left(38.0);
        if self.ui.button(&self.g, id("auto-play"), b, if paused { icon::PLAY } else { icon::PAUSE }, "", false)
            && let Some(a) = &mut self.auto
        {
            a.paused = !a.paused;
            self.dirty = true;
        }
        let close = top.take_right(38.0);
        if self.ui.button(&self.g, id("auto-close"), close, icon::CLOSE, "", false) {
            self.auto = None;
            self.dirty = true;
            return;
        }
        self.ui.tip(id("auto-close"), close, "Stop");
        top.take_left(6.0);
        let modes = top.take_left(170.0);
        if let Some(i) = self.ui.segments(&self.g, id("auto-mode"), modes.inset(0.0, 2.0), &["Smooth", "Steps"], steps as usize) {
            return self.set_steps(i == 1);
        }
        top.take_left(8.0);
        top.take_right(6.0);
        let mut low = c.take_top(34.0);
        let again = if steps { low.take_right(if low.w > 440.0 { 104.0 } else { 0.0 }) } else { top.take_right(104.0).inset(0.0, 2.0) };
        if again.w > 80.0 {
            let learning = self.store.settings.learning;
            if self.ui.button(&self.g, id("learn"), again, "", "Learn pace", learning) {
                return self.learn_pace();
            }
            self.ui.tip(id("learn"), again, if learning { "Learning from how you read by yourself" } else { "Set the pace from how you read by yourself" });
        }
        if !steps {
            let wpm = self.store.settings.wpm;
            let v = low.take_right(120.0);
            self.ui.label_right(&self.g, v.inset(6.0, 0.0), &format!("{wpm:.0} words/min"), Font::Body, p.ink);
            let track = rect(low.x + 6.0, low.y + 7.0, low.w - 12.0, 20.0);
            if let Some(v) = self.ui.track(&self.g, id("wpm"), track, wpm, 60.0, 700.0, 10.0) {
                self.store.settings.wpm = v;
                self.settings_changed();
            }
            self.ui.tip(id("wpm"), track, "Speed");
            return;
        }
        let key = self.store.settings.keys.label(Action::Step);
        let next = top.inset(0.0, 2.0);
        if self.ui.outline(&self.g, id("next-block"), next, &format!("Next block ({key})")) {
            return self.next_block();
        }
        // Pages always turn whole, so there is nothing to choose there.
        if !self.store.settings.look.paged {
            let now = AMOUNTS.iter().position(|a| *a == self.store.settings.amount).unwrap_or(1);
            let r = low.take_left((low.w * 0.4).min(214.0));
            if let Some(i) = self.ui.segments(&self.g, id("amount"), r, &["4 lines", "Half", "Full"], now) {
                self.set_amount(AMOUNTS[i]);
            }
            low.take_left(8.0);
        }
        let secs = self.store.settings.step_secs;
        let v = low.take_right(52.0);
        let shown = secs.map_or(String::new(), |s| if s < 10.0 { format!("{s:.1} s") } else { format!("{s:.0} s") });
        self.ui.label_center(&self.g, v, &shown, Font::Body, p.ink);
        let track = rect(low.x + 4.0, low.y + 7.0, (low.w - 8.0).max(20.0), 20.0);
        if let Some(v) = self.ui.track(&self.g, id("pace"), track, secs.unwrap_or(15.0), 2.0, 120.0, 1.0) {
            self.set_pace(v);
        }
        self.ui.tip(id("pace"), track, "Seconds per block");
    }

    // ---- left side ----

    fn left_side(&mut self, r: Rect) {
        if self.side == Side::None {
            return;
        }
        let p = self.pal;
        let x = self.ui.ease_from(id("side"), -1.0, 0.0, 18.0);
        self.dirty |= x != 0.0;
        let r = rect(r.x + (x * r.w * 0.25).round(), r.y, r.w, r.h);
        self.g.fill(r, p.panel);
        self.g.fill(rect(r.right() - self.g.hair(), r.y, self.g.hair(), r.h), p.line);
        let mut c = r;
        let head = c.take_top(56.0).inset(12.0, 11.0);
        let sel = match self.side {
            Side::Contents => 0,
            Side::Bookmarks => 1,
            _ => 2,
        };
        let close = rect(head.right() - 32.0, head.y, 32.0, head.h);
        if let Some(i) = self.ui.segments(&self.g, id("side-tabs"), rect(head.x, head.y, head.w - 40.0, head.h), &["Contents", "Bookmarks", "Find"], sel) {
            self.side = [Side::Contents, Side::Bookmarks, Side::Find][i];
            self.dirty = true;
            if i == 2 {
                self.act(Action::Find);
            }
        }
        if self.ui.button(&self.g, id("side-close"), close, icon::CLOSE, "", false) {
            self.side = Side::None;
            self.dirty = true;
            return;
        }
        c.h -= 4.0;
        match self.side {
            Side::Contents => self.contents(c),
            Side::Bookmarks => self.bookmarks(c),
            Side::Find => self.find_list(c),
            Side::None => {}
        }
    }

    fn contents(&mut self, mut r: Rect) {
        let p = self.pal;
        r.h -= PLACE;
        self.place(rect(r.x, r.bottom(), r.w, PLACE));
        let cur = self.toc_index();
        let Some(b) = &self.book else { return };
        let d = b.view.doc.clone();
        if d.toc.is_empty() {
            self.ui.paragraph(&self.g, r.inset(20.0, 12.0), "This book has no contents list.", Font::Body, p.muted);
            return;
        }
        let list = id("toc");
        let rh = 34.0;
        // Keep the current chapter in view when the list opens or the chapter changes.
        let key = id(("toc-at", cur));
        if self.ui.scrolls.insert(id("toc-key"), (key % 65521) as f32) != Some((key % 65521) as f32)
            && let Some(i) = cur
        {
            self.ui.scroll_to(list, i as f32 * rh, rh, r.h);
        }
        let off = self.ui.scroll_begin(&self.g, list, r);
        let first = (off / rh) as usize;
        let mut go = None;
        for (i, t) in d.toc.iter().enumerate().skip(first).take((r.h / rh) as usize + 2) {
            let row = rect(r.x + 8.0, r.y + i as f32 * rh - off, r.w - 20.0, rh);
            let on = cur == Some(i);
            let k = id(("toc", i));
            if self.ui.row(&self.g, k, row, on) {
                go = Some(t.pos);
            }
            let ind = 12.0 + t.depth.min(5) as f32 * 14.0;
            let c = if on {
                p.accent
            } else if t.depth == 0 {
                p.ink
            } else {
                p.muted
            };
            let lr = rect(row.x + ind, row.y, row.w - ind - 8.0, rh);
            self.ui.label(&self.g, lr, &t.title, if on { Font::Strong } else { Font::Body }, c);
            if self.ui.text(&t.title, Font::Body, 2000.0).w > lr.w {
                self.ui.tip(k, row, t.title.clone());
            }
        }
        self.ui.scroll_end(&self.g, list, r, d.toc.len() as f32 * rh + 8.0);
        if let Some(g) = go {
            self.jump(g);
            if self.page_area().x == 0.0 {
                self.side = Side::None;
            }
        }
    }

    fn bookmarks(&mut self, mut r: Rect) {
        let p = self.pal;
        let add = r.take_top(48.0).inset(12.0, 5.0);
        let on = self.marked().is_some();
        if self.ui.outline(&self.g, id("add-mark"), add, if on { "Remove bookmark" } else { "Bookmark this page" }) {
            self.bookmark();
        }
        let Some(b) = &self.book else { return };
        let marks = b.rec.marks.clone();
        let d = b.view.doc.clone();
        let list = id("marks");
        let rh = 66.0;
        let off = self.ui.scroll_begin(&self.g, list, r);
        let (mut go, mut del) = (None, None);
        for (i, m) in marks.iter().enumerate() {
            let row = rect(r.x + 8.0, r.y + i as f32 * rh - off, r.w - 20.0, rh - 4.0);
            if row.bottom() < r.y || row.y > r.bottom() {
                continue;
            }
            let x = rect(row.right() - 34.0, row.y + 6.0, 28.0, 28.0);
            let over_x = self.ui.over(x);
            if self.ui.row(&self.g, id(("mark", m.pos)), row, false) {
                if over_x { del = Some(i) } else { go = Some(m.pos) }
            }
            if self.ui.over(row) {
                self.ui.label_center(&self.g, x, icon::DELETE, Font::IconSmall, if over_x { p.accent } else { p.muted });
            }
            let c = row.inset(12.0, 7.0);
            let place = d.toc_at(m.pos).map_or(String::new(), |t| format!("{}  ", d.toc[t].title)) + &pct(m.pos as f32 / d.len().max(1) as f32);
            self.ui.label(&self.g, rect(c.x, c.y, c.w - 30.0, 16.0), &place, Font::Small, p.muted);
            let t = self.ui.text_with(&m.text, Font::Body, c.w - 24.0, None, 1);
            self.g.text(&t.l, c.x, c.y + 20.0, p.ink);
        }
        self.ui.scroll_end(&self.g, list, r, marks.len() as f32 * rh + 8.0);
        if let Some(i) = del {
            if let Some(b) = &mut self.book {
                b.rec.marks.remove(i);
            }
            self.save_now();
            self.dirty = true;
        }
        if let Some(g) = go {
            self.jump(g);
        }
    }

    fn find_list(&mut self, mut r: Rect) {
        let p = self.pal;
        let k = id("find");
        let box_ = r.take_top(48.0).inset(12.0, 5.0);
        let mut q = std::mem::take(&mut self.find.query);
        let changed = self.ui.field(&self.g, k, box_, &mut q, "Find in this book", false);
        self.find.query = q;
        if changed {
            self.search();
        }
        for e in std::mem::take(&mut self.ui.edits) {
            match e {
                Edit::Enter => self.find_step(if self.ui.input.shift { -1 } else { 1 }),
                Edit::Down => self.find_step(1),
                Edit::Up => self.find_step(-1),
                _ => {}
            }
        }
        if self.find.query.trim().is_empty() {
            return;
        }
        let n = self.find.hits.len();
        let mut info = r.take_top(28.0).inset(16.0, 0.0);
        let next = info.take_right(28.0);
        let prev = info.take_right(30.0);
        let s = match (n, self.find.at) {
            (0, _) => "No matches".to_string(),
            (_, Some(i)) => format!("{} of {n}", i + 1),
            (1, _) => "1 match".into(),
            _ => format!("{n} matches"),
        };
        self.ui.label(&self.g, info, &s, Font::Small, p.muted);
        if n == 0 {
            return;
        }
        if self.ui.button(&self.g, id("find-prev"), prev, icon::LEFT, "", false) {
            self.find_step(-1);
        }
        if self.ui.button(&self.g, id("find-next"), next, icon::RIGHT, "", false) {
            self.find_step(1);
        }
        r.take_top(4.0);
        let list = id("hits");
        let rh = 58.0;
        if let Some(i) = self.find.at
            && self.ui.scrolls.insert(id("hit-key"), i as f32) != Some(i as f32)
        {
            self.ui.scroll_to(list, i as f32 * rh, rh, r.h);
        }
        let off = self.ui.scroll_begin(&self.g, list, r);
        let mut go = None;
        let d = self.book.as_ref().unwrap().view.doc.clone();
        for i in (off / rh) as usize..n.min(((off + r.h) / rh) as usize + 1) {
            let (a, z) = self.find.hits[i];
            let row = rect(r.x + 8.0, r.y + i as f32 * rh - off, r.w - 20.0, rh - 2.0);
            if self.ui.row(&self.g, id(("hit", i)), row, self.find.at == Some(i)) {
                go = Some(i);
            }
            let b = &d.blocks[d.block_at(a)];
            let from = a.saturating_sub(28).max(b.start);
            // Start at a word boundary.
            let from = if from > b.start { (from..a).find(|i| d.text[*i as usize] == 32).map_or(from, |i| i + 1) } else { from };
            let pre = d.string(from, a).replace('\n', " ");
            let hit = d.string(a, z).replace('\n', " ");
            let post = d.string(z, (z + 60).min(b.end.max(z))).replace('\n', " ");
            let s = format!("{pre}{hit}{post}");
            let c = row.inset(12.0, 8.0);
            let t = self.ui.text_with(&s, Font::Body, c.w, None, 2);
            // Tint the match itself.
            let (p0, p1) = (pre.encode_utf16().count() as u32, hit.encode_utf16().count() as u32);
            unsafe {
                let mut m = [Default::default(); 4];
                let mut k = 0;
                if t.l.HitTestTextRange(p0, p1, 0.0, 0.0, Some(&mut m), &mut k).is_ok() {
                    for m in m[..k as usize].iter().filter(|m| m.top < t.h) {
                        self.g.fill_round(rect(c.x + m.left - 1.0, c.y + m.top, m.width + 2.0, m.height), 3.0, p.mark);
                    }
                }
            }
            self.g.text(&t.l, c.x, c.y, p.ink);
        }
        self.ui.scroll_end(&self.g, list, r, n as f32 * rh + 8.0);
        if let Some(i) = go {
            self.find_go(i);
        }
    }

    // ---- right side ----

    fn right_panel(&mut self, r: Rect) {
        if self.panel == Panel::None || r.w == 0.0 {
            return;
        }
        let p = self.pal;
        let x = self.ui.ease_from(id(("panel", self.panel == Panel::Text, self.panel == Panel::Listen)), 1.0, 0.0, 18.0);
        self.dirty |= x != 0.0;
        let r = rect(r.x + (x * r.w * 0.25).round(), r.y, r.w, r.h);
        self.g.fill(r, p.panel);
        self.g.fill(rect(r.x, r.y, self.g.hair(), r.h), p.line);
        let mut c = r;
        let head = c.take_top(54.0);
        let title = match self.panel {
            Panel::Text => "Text",
            Panel::Theme => "Theme",
            Panel::Listen => "Listen",
            _ => "Settings",
        };
        self.ui.label(&self.g, rect(head.x + 20.0, head.y + 4.0, 200.0, 48.0), title, Font::Title, p.ink);
        if self.ui.button(&self.g, id("panel-close"), rect(head.right() - 46.0, head.y + 11.0, 34.0, 34.0), icon::CLOSE, "", false) {
            self.panel = Panel::None;
            self.pop = Pop::None;
            self.dirty = true;
            return;
        }
        let list = id(("panel-body", title));
        let off = self.ui.scroll_begin(&self.g, list, c);
        let mut y = c.y + 4.0 - off;
        let body = rect(c.x + 20.0, y, c.w - 40.0, 0.0);
        match self.panel {
            Panel::Text => self.text_panel(body, &mut y),
            Panel::Theme => self.theme_panel(body, &mut y),
            Panel::Listen => self.listen_panel(body, &mut y),
            _ => self.settings_panel(body, &mut y),
        }
        self.ui.scroll_end(&self.g, list, c, y + off - c.y + 20.0);
    }

    fn theme_panel(&mut self, r: Rect, y: &mut f32) {
        let p = self.pal;
        let l = self.store.settings.look.clone();
        let mut row = |h: f32| {
            let c = rect(r.x, *y, r.w, h);
            *y += h;
            c
        };
        let c = row(56.0);
        let night = self.store.settings.night;
        if let Some(i) = self.ui.segments(&self.g, id("night"), rect(c.x, c.y, c.w, 40.0), &["Day", "Night"], night as usize) {
            return self.set_night(i == 1);
        }
        let legible = |page: Color, ink: Color| if ink.contrast(page) >= 3.0 { ink } else { rgb(if page.is_dark() { 0xFFFFFF } else { 0 }) };
        let cols = 4;
        let sw = (r.w - 10.0 * (cols - 1) as f32) / cols as f32;
        let grid = row(2.0 * 76.0 + 6.0);
        for i in 0..=THEMES.len() {
            let (page, ink, name) = THEMES.get(i).map_or((l.custom.0, l.custom.1, "Custom"), |t| (t.page, t.ink, t.name));
            let c = rect(grid.x + (i % cols) as f32 * (sw + 10.0), grid.y + (i / cols) as f32 * 76.0, sw, 48.0);
            let k = id(("theme", i));
            let (hot, _, clicked) = self.ui.click(k, rect(c.x, c.y, c.w, 68.0));
            self.g.fill_round(c, 8.0, page);
            let on = l.theme == i;
            let edge = if on {
                p.accent
            } else if hot {
                p.muted
            } else {
                p.page.mix(p.ink, 0.25)
            };
            self.g.stroke_round(c, 8.0, edge, if on { 2.0 } else { self.g.hair().max(1.0) });
            self.ui.label_center(&self.g, c, "Aa", Font::Title, legible(page, ink));
            self.ui.label_center(&self.g, rect(c.x, c.bottom() + 2.0, c.w, 18.0), name, Font::Small, if on { p.accent } else { p.muted });
            if self.ui.ring && self.ui.focus == k {
                self.g.stroke_round(c.inset(-3.0, -3.0), 11.0, p.accent, 2.0);
            }
            if clicked {
                self.look(|l| l.theme = i);
            }
        }
        if l.theme == CUSTOM {
            let c = row(46.0);
            for (k, s, col) in [(true, "Page", l.custom.0), (false, "Text", l.custom.1)] {
                let b = rect(c.x + if k { 0.0 } else { r.w / 2.0 + 5.0 }, c.y, r.w / 2.0 - 5.0, 34.0);
                if self.ui.outline(&self.g, id(("custom", k)), b, s) {
                    self.pop = Pop::Color(k);
                    self.hsv = col.to_hsv();
                    let (_, h) = self.g.size();
                    self.pop_at = rect(r.x - 4.0, (b.bottom() + 6.0).min(h - 292.0), r.w + 8.0, 284.0);
                    self.ui.blur();
                }
                self.g.fill_round(rect(b.x + 10.0, b.y + 9.0, 16.0, 16.0), 4.0, col);
                self.g.stroke_round(rect(b.x + 10.0, b.y + 9.0, 16.0, 16.0), 4.0, p.faint, self.g.hair());
            }
        }
        type Set = fn(&mut Look, f32);
        let sliders: [(&str, f32, f32, Set); 3] =
            [("Brightness", l.brightness, LOW_BRIGHTNESS, |l, v| l.brightness = v), ("Contrast", l.contrast, 0.4, |l, v| l.contrast = v), ("Warmth", l.warmth, 0.0, |l, v| l.warmth = v)];
        for (s, v, lo, set) in sliders {
            // Custom colours are used exactly as picked.
            if s == "Contrast" && l.theme == CUSTOM {
                continue;
            }
            let c = row(52.0);
            if let Some(v) = self.ui.slider(&self.g, id(("light", s)), c, s, &pct(v), v, lo, 1.0, 0.05) {
                self.look(|l| set(l, v));
            }
        }
        if self.is_pdf_pages() {
            let c = row(38.0);
            if self.ui.toggle(&self.g, id("invert"), c, "Recolour PDF pages", l.invert) {
                self.look(|l| l.invert = !l.invert);
            }
        }
        row(8.0);
        let c = row(28.0);
        self.ui.label(&self.g, c, "Switch by itself", Font::Strong, p.ink);
        let modes = [AutoNight::Off, AutoNight::Windows, AutoNight::Hours];
        let now = self.store.settings.auto_night;
        let c = row(46.0);
        if let Some(i) = self.ui.segments(&self.g, id("auto-night"), rect(c.x, c.y, c.w, 34.0), &["Off", "Windows", "By time"], modes.iter().position(|m| *m == now).unwrap_or(0)) {
            self.set_auto_night(modes[i]);
        }
        if now == AutoNight::Hours {
            let (from, to) = self.store.settings.hours;
            for (first, s, v) in [(true, "Night starts", from), (false, "Night ends", to)] {
                let c = row(52.0);
                if let Some(v) = self.ui.slider(&self.g, id(("hours", first)), c, s, &crate::shell::clock(v), v, 0.0, 23.75, 0.25) {
                    let h = &mut self.store.settings.hours;
                    if first {
                        h.0 = v
                    } else {
                        h.1 = v
                    }
                    self.settings_changed();
                }
            }
        }
        row(6.0);
        let c = row(36.0);
        if self.ui.outline(&self.g, id("reset-light"), c, if night { "Reset night" } else { "Reset day" }) {
            self.look(|l| l.set_light(if night { Light::night() } else { Light::day() }));
        }
    }

    fn text_panel(&mut self, r: Rect, y: &mut f32) {
        let p = self.pal;
        let l = self.store.settings.look.clone();
        let mut row = |h: f32| {
            let c = rect(r.x, *y, r.w, h);
            *y += h;
            c
        };
        let (fixed, pdf) = self.book.as_ref().map_or((false, false), |b| (b.view.fixed(), b.view.doc.res.pdf().is_some()));
        if !fixed {
            let c = row(44.0);
            let b = rect(c.x, c.y, c.w, 36.0);
            let k = id("font");
            let (hot, _, clicked) = self.ui.click(k, b);
            self.g.fill_round(b, 6.0, if hot { p.hover } else { p.page });
            self.g.stroke_round(b, 6.0, p.page.mix(p.ink, 0.25), self.g.hair().max(1.0));
            let t = self.ui.text_with(&l.font, Font::Body, b.w - 44.0, Some(&l.font), 1);
            self.g.text(&t.l, b.x + 12.0, self.g.snap(b.y + (b.h - t.h) / 2.0), p.ink);
            self.ui.label_center(&self.g, rect(b.right() - 32.0, b.y, 28.0, b.h), icon::DOWN, Font::IconSmall, p.muted);
            if self.ui.ring && self.ui.focus == k {
                self.g.stroke_round(b.inset(-2.0, -2.0), 8.0, p.accent, 2.0);
            }
            if clicked {
                self.open_fonts(b);
            }
        }
        let text = self.book.as_ref().is_some_and(|b| b.view.doc.format == crate::formats::pdf::AS_TEXT);
        if pdf || text {
            let c = row(44.0);
            if let Some(i) = self.ui.segments(&self.g, id("pdf-as"), rect(c.x, c.y, c.w, 34.0), &["Original pages", "Text only"], text as usize) {
                self.show_as_text(i == 1, None);
            }
        }
        if fixed {
            let c = row(56.0);
            if let Some(v) = self.ui.slider(&self.g, id("zoom"), c, "Zoom", &pct(l.zoom), l.zoom, 0.4, 5.0, 0.05) {
                self.look(|l| l.zoom = v);
            }
        } else {
            let doc = self.book.as_ref().unwrap().view.doc.clone();
            let (para, ind) = (l.para(&doc), l.indent(&doc));
            type Set = fn(&mut Look, f32);
            let rows: [(&str, String, f32, f32, f32, f32, Set); 8] = [
                ("Size", format!("{:.0}", l.size), l.size, 9.0, 60.0, 1.0, |l, v| l.size = v),
                ("Weight", format!("{}", l.weight), l.weight as f32, 200.0, 800.0, 50.0, |l, v| l.weight = v as u16),
                ("Line spacing", format!("{:.2}", l.line), l.line, 1.0, 2.6, 0.05, |l, v| l.line = v),
                ("Paragraph spacing", format!("{para:.2}"), para, 0.0, 2.0, 0.05, |l, v| l.para = Some(v)),
                ("First line indent", format!("{ind:.1}"), ind, 0.0, 4.0, 0.1, |l, v| l.indent = Some(v)),
                ("Letter spacing", format!("{:.2}", l.letter), l.letter, -0.03, 0.2, 0.01, |l, v| l.letter = v),
                ("Column width", format!("{:.0}", l.width), l.width, 18.0, 80.0, 1.0, |l, v| l.width = v),
                ("", String::new(), 0.0, 0.0, 0.0, 0.0, |_, _| {}),
            ];
            for (s, val, v, lo, hi, step, set) in rows.into_iter().filter(|r| !r.0.is_empty()) {
                let c = row(50.0);
                if let Some(v) = self.ui.slider(&self.g, id(("look", s)), c, s, &val, v, lo, hi, step) {
                    self.look(|l| set(l, v));
                }
            }
            row(4.0);
            let c = row(44.0);
            if let Some(i) = self.ui.segments(&self.g, id("align"), rect(c.x, c.y, c.w, 34.0), &["Left aligned", "Justified"], l.justify as usize) {
                self.look(|l| l.justify = i == 1);
            }
        }
        let c = row(44.0);
        if let Some(i) = self.ui.segments(&self.g, id("mode"), rect(c.x, c.y, c.w, 34.0), &["Scrolling", "Pages"], l.paged as usize) {
            self.look(|l| l.paged = i == 1);
        }
        if l.paged {
            let c = row(36.0);
            if self.ui.toggle(&self.g, id("spread"), c, "Two pages side by side", l.spread) {
                self.look(|l| l.spread = !l.spread);
            }
        }
        if !fixed {
            let c = row(36.0);
            if self.ui.toggle(&self.g, id("hyphenate"), c, "Hyphenate long words", l.hyphenate) {
                self.look(|l| l.hyphenate = !l.hyphenate);
            }
        }
        row(12.0);
        let c = row(36.0);
        if self.ui.outline(&self.g, id("reset"), c, "Reset text settings") {
            // Colours have their own reset.
            self.look(|l| {
                let (light, invert) = (l.light(), l.invert);
                *l = Look { invert, ..Look::default() };
                l.set_light(light);
            });
        }
    }

    fn open_fonts(&mut self, b: Rect) {
        let (_, h) = self.g.size();
        self.pop = Pop::Fonts;
        let top = b.bottom() + 4.0;
        self.pop_at = rect(b.x, top, b.w, (h - top - 12.0).clamp(160.0, 460.0));
        self.ui.scrolls.insert(id("font-list"), 0.0);
        self.dirty = true;
        if self.fonts.lock().unwrap().is_empty() {
            // Listing every installed family takes a moment, so it happens elsewhere.
            let (out, wake) = (self.fonts.clone(), self.wake.clone());
            std::thread::spawn(move || {
                let v = crate::shell::font_families();
                *out.lock().unwrap() = v;
                wake();
            });
        }
    }

    fn popup(&mut self) {
        let r = self.pop_at;
        let p = self.pal;
        let home = if self.pop == Pop::Fonts { Panel::Text } else { Panel::Theme };
        if self.pop == Pop::None || self.panel != home {
            self.pop = Pop::None;
            return;
        }
        self.g.fill_round(rect(r.x - 1.0, r.y + 3.0, r.w + 2.0, r.h), 10.0, rgb(0).alpha(0.14));
        self.g.fill_round(r, 8.0, p.panel);
        self.g.stroke_round(r, 8.0, p.page.mix(p.ink, 0.25), self.g.hair().max(1.0));
        match self.pop {
            Pop::Fonts => {
                let all = self.fonts.lock().unwrap().clone();
                if all.is_empty() {
                    self.ui.label_center(&self.g, r, "Finding fonts...", Font::Body, p.muted);
                    return;
                }
                let best: Vec<&str> = READING.iter().copied().filter(|f| all.iter().any(|a| a == f)).collect();
                let cur = self.store.settings.look.font.clone();
                let list = id("font-list");
                let view = r.inset(4.0, 4.0);
                let rh = 34.0;
                let off = self.ui.scroll_begin(&self.g, list, view);
                let total = best.len() + all.len();
                let mut pick = None;
                for i in (off / rh) as usize..total.min(((off + view.h) / rh) as usize + 1) {
                    let split = i >= best.len();
                    let name = if split { all[i - best.len()].as_str() } else { best[i] };
                    let c = rect(view.x, view.y + i as f32 * rh - off + if split { 9.0 } else { 0.0 }, view.w - 8.0, rh);
                    if i == best.len() {
                        self.g.fill(rect(c.x + 8.0, c.y - 5.0, c.w - 16.0, self.g.hair()), p.line);
                    }
                    if self.ui.row(&self.g, id(("font", i)), c, name == cur) {
                        pick = Some(name.to_string());
                    }
                    let t = self.ui.text_with(name, Font::Body, c.w - 20.0, Some(name), 1);
                    self.g.text(&t.l, c.x + 10.0, self.g.snap(c.y + (rh - t.h) / 2.0), if name == cur { p.accent } else { p.ink });
                }
                self.ui.scroll_end(&self.g, list, view, total as f32 * rh + 12.0);
                if let Some(f) = pick {
                    self.look(|l| l.font = f);
                    self.pop = Pop::None;
                }
            }
            Pop::Color(page) => {
                let c = r.inset(14.0, 14.0);
                let sv = rect(c.x, c.y, c.w, 170.0);
                let (h, s, v) = self.hsv;
                // Saturation across, brightness down, drawn as fine cells.
                let (nx, ny) = (48, 28);
                for i in 0..nx {
                    for j in 0..ny {
                        let cell = rect(sv.x + sv.w * i as f32 / nx as f32, sv.y + sv.h * j as f32 / ny as f32, sv.w / nx as f32 + 0.7, sv.h / ny as f32 + 0.7);
                        self.g.fill(cell, Color::from_hsv(h, i as f32 / (nx - 1) as f32, 1.0 - j as f32 / (ny - 1) as f32));
                    }
                }
                let hue = rect(c.x, sv.bottom() + 12.0, c.w, 16.0);
                for i in 0..72 {
                    self.g.fill(rect(hue.x + hue.w * i as f32 / 72.0, hue.y, hue.w / 72.0 + 0.7, hue.h), Color::from_hsv(i as f32 * 5.0, 1.0, 1.0));
                }
                let mut n = (h, s, v);
                let at = self.ui.input.at;
                for (k, r) in [("sv", sv), ("hue", hue)] {
                    self.ui.click(id(k), r);
                    if self.ui.active() == id(k) && self.ui.input.down {
                        let (x, y) = (((at.0 - r.x) / r.w).clamp(0.0, 1.0), ((at.1 - r.y) / r.h).clamp(0.0, 1.0));
                        if k == "sv" {
                            (n.1, n.2) = (x, 1.0 - y);
                        } else {
                            n.0 = x * 359.0;
                        }
                    }
                }
                let (cx, cy) = (sv.x + n.1 * sv.w, sv.y + (1.0 - n.2) * sv.h);
                self.g.ring(cx, cy, 7.0, rgb(0), 3.0);
                self.g.ring(cx, cy, 7.0, rgb(0xFFFFFF), 1.5);
                let hx = hue.x + n.0 / 359.0 * hue.w;
                self.g.fill_round(rect(hx - 3.0, hue.y - 3.0, 6.0, hue.h + 6.0), 3.0, rgb(0));
                self.g.fill_round(rect(hx - 2.0, hue.y - 2.0, 4.0, hue.h + 4.0), 2.0, rgb(0xFFFFFF));
                let col = Color::from_hsv(n.0, n.1, n.2);
                let foot = rect(c.x, hue.bottom() + 14.0, c.w, 34.0);
                let mut hex = format!("{:06X}", col.0 & 0xFF_FFFF);
                let mut typed = None;
                if self.ui.field(&self.g, id("hex"), rect(foot.x, foot.y, 110.0, 34.0), &mut hex, "", false) {
                    let t = hex.trim().trim_start_matches('#');
                    if t.len() == 6
                        && let Ok(v) = u32::from_str_radix(t, 16)
                    {
                        typed = Some(rgb(v));
                    }
                }
                let custom = self.store.settings.look.custom;
                let ratio = custom.0.contrast(custom.1);
                self.ui.label_right(
                    &self.g,
                    foot,
                    &if ratio < LEAST_CONTRAST {
                        "Too similar, text adjusted".to_string()
                    } else if ratio < 4.5 {
                        format!("Hard to read ({ratio:.1})")
                    } else {
                        format!("Contrast {ratio:.1}")
                    },
                    Font::Small,
                    if ratio < 4.5 { p.accent } else { p.muted },
                );
                if let Some(t) = typed {
                    n = t.to_hsv();
                }
                if n != self.hsv {
                    self.hsv = n;
                    let col = Color::from_hsv(n.0, n.1, n.2);
                    self.look(|l| if page { l.custom.0 = col } else { l.custom.1 = col });
                }
            }
            Pop::None => {}
        }
    }

    fn settings_panel(&mut self, r: Rect, y: &mut f32) {
        let p = self.pal;
        let mut row = |h: f32| {
            let c = rect(r.x, *y, r.w, h);
            *y += h;
            c
        };
        let c = row(40.0);
        let on = self.integrated;
        if self.ui.toggle(&self.g, id("integrate"), c, "Add to Start menu and Open with", on) {
            self.integrated = !on;
            self.later.push(Later::Integrate(!on));
        }
        if on {
            let c = row(44.0);
            if self.ui.outline(&self.g, id("defaults"), rect(c.x, c.y + 2.0, c.w, 34.0), "Choose default apps") {
                self.later.push(Later::DefaultApps);
            }
        }
        let c = row(40.0);
        let a = self.store.settings.animate;
        if self.ui.toggle(&self.g, id("animate"), c, "Smooth scrolling and page turns", a) {
            self.store.settings.animate = !a;
            self.settings_changed();
        }
        row(14.0);
        let c = row(34.0);
        self.ui.label(&self.g, c, "Keyboard", Font::Strong, p.ink);
        for i in ACTIONS {
            let c = row(34.0);
            let k = id(("key", i.id));
            let (_, h) = self.g.size();
            if c.bottom() < 0.0 || c.y > h {
                continue;
            }
            if self.ui.row(&self.g, k, rect(c.x - 8.0, c.y, c.w + 16.0, c.h), self.rebinding == Some(i.action)) {
                self.rebinding = Some(i.action);
                self.ui.blur();
                self.dirty = true;
            }
            let keys = if self.rebinding == Some(i.action) { "Press a key".to_string() } else { self.store.settings.keys.of(i.action).take(2).map(|k| k.to_string()).collect::<Vec<_>>().join(", ") };
            let w = self.ui.label_right(&self.g, c, &keys, Font::Body, if self.rebinding == Some(i.action) { p.accent } else { p.muted });
            self.ui.label(&self.g, rect(c.x, c.y, c.w - w - 10.0, c.h), i.label, Font::Body, p.ink);
        }
        row(8.0);
        let c = row(36.0);
        if self.ui.outline(&self.g, id("reset-keys"), c, "Reset keyboard") {
            self.store.settings.keys = Keymap::default();
            self.settings_changed();
        }
        let c = row(40.0);
        self.ui.label(&self.g, c, concat!("Quire ", env!("CARGO_PKG_VERSION")), Font::Small, p.muted);
    }

    fn listen_panel(&mut self, r: Rect, y: &mut f32) {
        use crate::speech::{ELEVEN, NATURAL, WINDOWS, eleven, natural};
        use std::sync::atomic::Ordering::Relaxed;
        self.speech.open_panel();
        let p = self.pal;
        let mut row = |h: f32| {
            let c = rect(r.x, *y, r.w, h);
            *y += h;
            c
        };
        let c = row(54.0);
        let rate = self.store.settings.rate;
        if let Some(v) = self.ui.slider(&self.g, id("panel-rate"), c, "Speed", &format!("{rate:.1}x"), rate, 0.5, 3.0, 0.1) {
            self.set_rate((v * 10.0).round() / 10.0);
        }
        let chosen = self.speech.voice().or(self.store.settings.voice.as_ref()).cloned();
        let mut pick: Option<Voice> = None;
        let mut voice = |a: &mut App, c: Rect, engine: &str, vid: &str, name: &str, note: &str| {
            let on = chosen.as_ref().is_some_and(|v| v.engine == engine && v.id == vid);
            if a.ui.row(&a.g, id(("voice", engine, vid)), rect(c.x - 8.0, c.y, c.w + 16.0, c.h), on) {
                pick = Some(Voice { engine: engine.into(), id: vid.into(), name: name.into() });
            }
            let w = if note.is_empty() { 0.0 } else { a.ui.label_right(&a.g, c, note, Font::Small, p.muted) };
            a.ui.label(&a.g, rect(c.x + 4.0, c.y, c.w - w - 12.0, c.h), name, if on { Font::Strong } else { Font::Body }, if on { p.accent } else { p.ink });
        };

        let c = row(38.0);
        self.ui.label(&self.g, c, "Natural voices", Font::Strong, p.ink);
        let task = self.speech.install.clone();
        if self.speech.installed {
            for (n, name) in natural::VOICES {
                let c = row(34.0);
                voice(self, c, NATURAL, &n.to_string(), name, "");
            }
            row(6.0);
            let c = row(40.0);
            if self.ui.outline(&self.g, id("remove-natural"), rect(c.x, c.y, c.w, 34.0), "Remove natural voices") {
                self.speech.uninstall();
                self.dirty = true;
            }
        } else if task.running.load(Relaxed) {
            let v = task.progress.load(Relaxed) as f32 / 1000.0;
            let c = row(26.0);
            self.ui.label(&self.g, c, if v >= 0.97 { "Unpacking..." } else { "Downloading..." }, Font::Body, p.muted);
            self.ui.label_right(&self.g, c, &pct(v), Font::Body, p.muted);
            let c = row(16.0);
            self.g.fill_round(rect(c.x, c.y + 4.0, c.w, 4.0), 2.0, p.page.mix(p.ink, 0.18));
            self.g.fill_round(rect(c.x, c.y + 4.0, (c.w * v).max(4.0), 4.0), 2.0, p.accent);
            let c = row(42.0);
            if self.ui.outline(&self.g, id("cancel-natural"), rect(c.x, c.y + 4.0, c.w, 34.0), "Cancel") {
                task.cancel.store(true, Relaxed);
            }
        } else {
            let c = row(24.0);
            self.ui.label(&self.g, c, "They run on this PC, offline and free.", Font::Small, p.muted);
            let c = row(46.0);
            if self.ui.primary(&self.g, id("get-natural"), rect(c.x, c.y + 4.0, c.w, 36.0), &format!("Download ({} MB)", natural::DOWNLOAD_MB)) {
                self.speech.install();
                self.dirty = true;
            }
        }

        row(10.0);
        let c = row(38.0);
        self.ui.label(&self.g, c, "Windows voices", Font::Strong, p.ink);
        for v in self.speech.windows.clone() {
            let c = row(34.0);
            voice(self, c, WINDOWS, &v.id, &v.name, &v.lang);
        }

        row(10.0);
        let c = row(38.0);
        self.ui.label(&self.g, c, "ElevenLabs", Font::Strong, p.ink);
        if !self.speech.has_key {
            let c = row(42.0);
            let mut k = std::mem::take(&mut self.key_text);
            self.ui.field(&self.g, id("key"), rect(c.x, c.y, c.w - 74.0, 34.0), &mut k, "API key", true);
            let enter = self.ui.focus == id("key") && self.ui.edits.contains(&Edit::Enter);
            let save = self.ui.outline(&self.g, id("save-key"), rect(c.right() - 66.0, c.y, 66.0, 34.0), "Save");
            if (enter || save) && !k.trim().is_empty() {
                if self.speech.set_key(&k) {
                    k.clear();
                } else {
                    self.toast("The key could not be saved");
                }
                self.dirty = true;
            }
            self.key_text = k;
        } else {
            let cur = eleven::model(&self.store.settings.eleven_model);
            let sel = eleven::MODELS.iter().position(|m| m.id == cur.id).unwrap_or(0);
            let c = row(42.0);
            if let Some(i) = self.ui.segments(&self.g, id("eleven-model"), rect(c.x, c.y, c.w, 34.0), &eleven::MODELS.each_ref().map(|m| m.label), sel) {
                self.store.settings.eleven_model = eleven::MODELS[i].id.into();
                self.settings_changed();
            }
            if let Some(b) = &self.book {
                let left = self.speech.chars_left(b.view.anchor) as f32 / 1000.0 * cur.price;
                let c = row(26.0);
                self.ui.label(&self.g, c, &format!("About ${left:.2} for the rest of this book"), Font::Small, p.muted);
            }
            if self.speech.loading_eleven() {
                let c = row(30.0);
                self.ui.label(&self.g, c, "Loading voices...", Font::Body, p.muted);
            }
            for (vid, name) in self.speech.eleven.clone() {
                let c = row(34.0);
                voice(self, c, ELEVEN, &vid, &name, "");
            }
            row(6.0);
            let c = row(40.0);
            if self.ui.outline(&self.g, id("forget-key"), rect(c.x, c.y, c.w, 34.0), "Forget key") {
                self.speech.forget_key();
                self.dirty = true;
            }
        }
        if let Some(v) = pick {
            self.store.settings.voice = Some(v.clone());
            self.settings_changed();
            if let Some((a, _)) = self.speech.sentence() {
                // Carry on from the same sentence in the new voice.
                self.speech.start(a, &self.store.settings);
            } else {
                self.speech.preview(v, &self.store.settings);
            }
        }
    }

    // ---- messages ----

    /// Where the reader is told that their pace has been learned.
    fn offer_rect(&self) -> Rect {
        if self.offer.is_none() || self.notice.is_some() {
            return Rect::default();
        }
        let (w, h) = self.g.size();
        let bw = (w - 16.0).min(500.0);
        rect(((w - bw) / 2.0).round(), h - self.dock_height() - 50.0, bw, 42.0)
    }

    fn offer(&mut self) {
        let r = self.offer_rect();
        if r.w == 0.0 {
            return;
        }
        let p = self.pal;
        self.g.fill_round(r, 10.0, p.panel);
        self.g.stroke_round(r, 10.0, p.page.mix(p.ink, 0.22), self.g.hair().max(1.0));
        let mut c = r.inset(5.0, 5.0);
        let close = c.take_right(34.0);
        if self.ui.button(&self.g, id("offer-close"), close, icon::CLOSE, "", false) {
            self.offer = None;
            self.dirty = true;
        }
        c.take_right(4.0);
        let key = self.with_key(Action::AutoScroll, "Try it");
        let go = c.take_right(92.0);
        if self.ui.primary(&self.g, id("offer-try"), go, &key) {
            return self.auto_scroll();
        }
        c.take_left(12.0);
        c.take_right(8.0);
        self.ui.label(&self.g, c, if c.w > 300.0 { "Auto-scroll now matches your reading pace" } else { "Auto-scroll matches your pace" }, Font::Body, p.ink);
    }

    fn notice_rect(&mut self) -> Rect {
        let Some(n) = self.notice.clone() else { return Rect::default() };
        let (w, h) = self.g.size();
        let bw = (w - 32.0).min(520.0);
        let th = self.ui.text_with(&n, Font::Body, bw - 84.0, None, 0).h;
        rect(((w - bw) / 2.0).round(), h - self.dock_height() - th - 48.0, bw, th + 32.0)
    }

    fn messages(&mut self) {
        self.offer();
        let (w, h) = self.g.size();
        let p = self.pal;
        if self.loading.is_some() {
            self.ui.cursor = Cursor::Wait;
        }
        if let Some(n) = self.notice.clone() {
            let r = self.notice_rect();
            let t = self.ui.text_with(&n, Font::Body, r.w - 84.0, None, 0);
            self.g.fill_round(r, 10.0, p.ink);
            self.g.text(&t.l, r.x + 20.0, r.y + 16.0, p.page);
            let x = rect(r.right() - 48.0, r.cy() - 17.0, 34.0, 34.0);
            let (hot, _, clicked) = self.ui.click(id("notice"), x);
            self.ui.label_center(&self.g, x, icon::CLOSE, Font::IconSmall, if hot { p.page } else { p.page.mix(p.ink, 0.25) });
            if clicked {
                self.notice = None;
                self.dirty = true;
            }
        }
        if let Some((s, left)) = self.toast.clone() {
            let t = self.ui.text(&s, Font::Body, w - 60.0);
            let a = (left * 5.0).clamp(0.0, 1.0);
            let over = self.offer_rect();
            let up = if over.w > 0.0 { h - over.y } else { self.dock_height() };
            let r = rect(((w - t.w) / 2.0 - 18.0).round(), h - 54.0 - up, t.w + 36.0, 38.0);
            self.g.fill_round(r, 19.0, p.ink.alpha(a));
            self.g.text(&t.l, r.x + 18.0, self.g.snap(r.y + (r.h - t.h) / 2.0), p.page.alpha(a));
        }
    }
}
