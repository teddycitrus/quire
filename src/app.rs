//! Application state and behaviour. Nothing here talks to the window directly, so tests
//! can drive the whole app without one.

use crate::doc::*;
use crate::formats;
use crate::geom::*;
use crate::gfx::{self, Gfx};
use crate::keys::*;
use crate::look::*;
use crate::pace::{Pace, Speed};
use crate::pics::Pics;
use crate::speech::Speech;
use crate::store::*;
use crate::ui::*;
use crate::view::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ev {
    Move(f32, f32),
    Leave,
    Down {
        clicks: u32,
        shift: bool,
    },
    Up,
    Context,
    /// Distance in DIPs. Precise devices send many small steps.
    Wheel {
        dy: f32,
        dx: f32,
        ctrl: bool,
    },
    Key(Combo),
    Char(char),
}

/// Work that has to happen outside the app because it blocks or re-enters the window.
#[derive(Clone, PartialEq, Debug)]
pub enum Later {
    OpenDialog,
    Url(String),
    Copy(String),
    Paste,
    FullScreen(bool),
    Title(String),
    Menu(Vec<(u32, String)>),
    Integrate(bool),
    DefaultApps,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Side {
    None,
    Contents,
    Bookmarks,
    Find,
}

/// The chapter list that slides out while the mouse rests at the left edge.
#[derive(Default)]
pub struct Peek {
    pub open: bool,
    /// Seconds the mouse has been where it asks for a change.
    pub wait: Option<f32>,
    /// The edge was used for something else, so it stays closed until the mouse leaves it.
    pub shut: bool,
}

impl Peek {
    /// Seconds the mouse has to stay before the list moves. It leaves a little sooner.
    pub fn needs(&self) -> f32 {
        if self.open { 0.35 } else { 0.5 }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Panel {
    None,
    Text,
    Theme,
    Listen,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pop {
    None,
    Fonts,
    /// Colour picker for the page (true) or the ink.
    Color(bool),
}

pub struct Loaded {
    pub doc: Doc,
    pub id: String,
    pub path: PathBuf,
}

/// What to do once a PDF has been turned into text.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum After {
    Listen,
    Find,
}

pub struct Session {
    pub view: View,
    pub rec: Book,
    pub path: PathBuf,
}

pub struct Auto {
    pub paused: bool,
    /// Seconds until the next page in page mode.
    pub left: f32,
    /// Smoothed DIPs per character.
    pub rate: f32,
    pub carry: f32,
}

#[derive(Default)]
pub struct Find {
    pub query: String,
    pub hits: Vec<(u32, u32)>,
    pub at: Option<usize>,
}

pub struct App {
    pub g: Gfx,
    pub ui: Ui,
    pub store: Store,
    pub pal: Palette,
    pub pics: Pics,
    pub book: Option<Session>,
    pub loading: Option<PathBuf>,
    after: Option<After>,
    load_rx: Option<Receiver<Result<Loaded, formats::Error>>>,
    import_rx: Option<Receiver<Vec<Book>>>,
    pub importing: bool,
    pub side: Side,
    pub peek: Peek,
    pub panel: Panel,
    pub pop: Pop,
    pub pop_at: Rect,
    pub hsv: (f32, f32, f32),
    pub glide: f32,
    pub auto: Option<Auto>,
    pub pace: Pace,
    /// Seconds for which the reader is still told that their pace has been learned.
    pub offer: Option<f32>,
    /// Where new text begins after a jump, and how long the mark stays, 1 to 0.
    pub mark: Option<(u32, f32)>,
    pub speech: Speech,
    pub find: Find,
    /// An API key being typed. Never stored here for longer than that.
    pub key_text: String,
    pub sel: Option<(u32, u32)>,
    pub drag: Option<(u32, u32)>,
    pub dragged: bool,
    pub history: Vec<u32>,
    pub full: bool,
    /// Seconds since the mouse moved, for hiding things in full screen.
    pub idle: f32,
    pub notice: Option<String>,
    pub toast: Option<(String, f32)>,
    pub rebinding: Option<Action>,
    pub fonts: Arc<Mutex<Vec<String>>>,
    pub covers: HashMap<String, Option<ID2D1Bitmap1>>,
    pub later: Vec<Later>,
    pub dirty: bool,
    pub hover_link: Option<u32>,
    pub menu_hit: u32,
    pub integrated: bool,
    /// Set by the window. Stays false in tests so they do not depend on the PC.
    pub windows_dark: bool,
    /// Seconds until unsaved changes are written.
    save_in: Option<f32>,
    /// Seconds the oldest unsaved change has been waiting.
    unsaved: Option<f32>,
    save_settings: bool,
    /// The page being left, for the slide between pages.
    pub slide: Option<(f32, i32)>,
    pub wake: Arc<dyn Fn() + Send + Sync>,
    toc_now: (u32, Option<usize>),
}

pub const TOP: f32 = 48.0;
/// Height of the strip that holds the listening and auto-scroll controls.
pub const DOCK: f32 = 64.0;
pub const DOCK_AUTO: f32 = 108.0;
pub const SIDE_W: f32 = 320.0;
/// How close to the left edge the mouse has to rest to bring out the chapter list.
pub const EDGE: f32 = 24.0;
/// Height of the reader's place in the book, under the chapters.
pub const PLACE: f32 = 56.0;
pub const PANEL_W: f32 = 340.0;

fn thumbnail(doc: &Doc, to: &Path) {
    let Some(px) = doc.cover.and_then(|c| match doc.res.pdf() {
        Some(p) => {
            let (w, h) = p.size(c);
            p.render(c, 320, (320.0 * h / w) as u32)
        }
        None => gfx::decode(&doc.res.image(c)?, |w, h| {
            let k = (320.0 / w).min(1.0);
            ((w * k) as u32, (h * k) as u32)
        }),
    }) else {
        return;
    };
    if let Some(d) = to.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = gfx::encode_jpeg(&px, &to.to_string_lossy());
}

pub fn load(path: &Path, covers: &Path, as_text: bool) -> Result<Loaded, formats::Error> {
    let doc = formats::open(path, as_text)?;
    let id = fingerprint(path).unwrap_or_default();
    let cover = covers.join(format!("{id}.jpg"));
    if !cover.exists() {
        thumbnail(&doc, &cover);
    }
    Ok(Loaded { doc, id, path: path.to_path_buf() })
}

fn new_record(l: &Loaded) -> Book {
    Book { id: l.id.clone(), path: l.path.to_string_lossy().into_owned(), title: l.doc.title.clone(), author: l.doc.author.clone(), format: l.doc.format.into(), len: l.doc.len(), ..Book::default() }
}

/// All readable files in a list of files and folders.
fn expand(paths: Vec<PathBuf>, out: &mut Vec<PathBuf>, depth: u32) {
    for p in paths {
        if out.len() >= 5000 {
            return;
        }
        if p.is_dir() {
            if depth < 6
                && let Ok(d) = std::fs::read_dir(&p)
            {
                expand(d.flatten().map(|e| e.path()).collect(), out, depth + 1);
            }
        } else if depth == 0 || formats::is_book(&p) {
            out.push(p);
        }
    }
}

impl App {
    pub fn new(g: Gfx, store: Store, wake: Arc<dyn Fn() + Send + Sync>) -> windows::core::Result<App> {
        let pal = store.settings.look.palette();
        let ui = Ui::new(&g.dw, pal)?;
        let w = wake.clone();
        let speech = Speech::new(&store, wake.clone());
        Ok(App {
            g,
            ui,
            pal,
            pics: Pics::new(move || w()),
            book: None,
            loading: None,
            after: None,
            load_rx: None,
            import_rx: None,
            importing: false,
            side: Side::None,
            peek: Peek::default(),
            panel: Panel::None,
            pop: Pop::None,
            pop_at: Rect::default(),
            hsv: (0.0, 0.0, 0.0),
            glide: 0.0,
            auto: None,
            pace: Pace::default(),
            offer: None,
            mark: None,
            speech,
            find: Find::default(),
            key_text: String::new(),
            sel: None,
            drag: None,
            dragged: false,
            history: Vec::new(),
            full: false,
            idle: 0.0,
            notice: None,
            toast: None,
            rebinding: None,
            fonts: Arc::default(),
            covers: HashMap::new(),
            later: vec![Later::Title("Quire".into())],
            dirty: true,
            hover_link: None,
            menu_hit: 0,
            integrated: crate::shell::integrated(),
            windows_dark: false,
            save_in: None,
            unsaved: None,
            save_settings: false,
            slide: None,
            wake,
            toc_now: (NONE, None),
            store,
        })
    }

    // ---- opening ----

    pub fn open(&mut self, path: PathBuf) {
        // Reopen a PDF the way it was last read.
        let p = path.to_string_lossy();
        let as_text = self.store.books.iter().any(|b| b.as_text && b.path == p);
        self.open_as(path, as_text);
    }

    /// Switch the open PDF between its pages and flowing text.
    pub fn show_as_text(&mut self, on: bool, after: Option<After>) {
        let Some(b) = &self.book else { return };
        let path = b.path.clone();
        self.save_now();
        self.after = after;
        self.open_as(path, on);
    }

    fn open_as(&mut self, path: PathBuf, as_text: bool) {
        self.notice = None;
        let (tx, rx) = channel();
        let covers = self.store.dirs.cache.join("covers");
        let wake = self.wake.clone();
        self.loading = Some(path.clone());
        self.load_rx = Some(rx);
        std::thread::spawn(move || {
            // A malformed file must never take the app down with it.
            let r = std::panic::catch_unwind(|| load(&path, &covers, as_text)).unwrap_or(Err(formats::Error::Damaged("its contents make no sense")));
            let _ = tx.send(r);
            wake();
        });
        self.dirty = true;
    }

    /// Files dropped on the window: one opens, several are added to the library.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>) {
        if paths.len() == 1 && !paths[0].is_dir() {
            return self.open(paths.into_iter().next().unwrap());
        }
        let (tx, rx) = channel();
        let covers = self.store.dirs.cache.join("covers");
        let wake = self.wake.clone();
        self.import_rx = Some(rx);
        self.importing = true;
        std::thread::spawn(move || {
            let mut files = Vec::new();
            expand(paths, &mut files, 0);
            for batch in files.chunks(16) {
                let books = formats::epub::parallel(batch.len(), |i| std::panic::catch_unwind(|| load(&batch[i], &covers, false)).ok()?.ok().map(|l| new_record(&l)));
                if tx.send(books.into_iter().flatten().collect()).is_err() {
                    return;
                }
                wake();
            }
            drop(tx);
            wake();
        });
        self.close_book();
    }

    /// Result of a load that ran before the app existed.
    pub fn loaded(&mut self, r: Result<Loaded, formats::Error>) {
        match r {
            Ok(l) => {
                let after = self.after.take();
                let panel = self.panel;
                self.opened(l);
                match after {
                    Some(After::Listen) => self.listen(),
                    Some(After::Find) => self.act(Action::Find),
                    None if panel == Panel::Text => self.panel = panel,
                    None => {}
                }
            }
            Err(e) => {
                self.after = None;
                self.notice = Some(e.to_string());
            }
        }
        self.dirty = true;
    }

    /// Collect results from background threads.
    pub fn poll(&mut self) {
        if let Some(r) = self.load_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.load_rx = None;
            self.loading = None;
            self.loaded(r);
        }
        if let Some(rx) = &self.import_rx {
            loop {
                match rx.try_recv() {
                    Ok(b) => {
                        self.store.save_books(b);
                        self.dirty = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(_) => {
                        self.import_rx = None;
                        self.importing = false;
                        self.dirty = true;
                        break;
                    }
                }
            }
        }
        if self.pics.poll(&self.g) {
            self.dirty = true;
        }
        if self.speech.poll() {
            self.dirty = true;
        }
        if let Some(e) = self.speech.error.take() {
            self.toast(e);
        }
    }

    fn opened(&mut self, l: Loaded) {
        self.close_book();
        let old = self.store.books.iter().find(|b| b.id == l.id).cloned();
        let fresh = new_record(&l);
        let mut rec = old.unwrap_or_else(|| fresh.clone());
        // A newer version of the parser may count characters differently.
        if rec.len != fresh.len && rec.len > 0 {
            let k = fresh.len as f64 / rec.len as f64;
            rec.pos = (rec.pos as f64 * k) as u32;
            rec.marks.iter_mut().for_each(|m| m.pos = (m.pos as f64 * k) as u32);
        }
        rec = Book { pos: rec.pos, marks: rec.marks, done: rec.done, opened: now(), ..fresh };
        self.store.save_book_soon(&rec);
        self.set_tint(l.doc.res.pdf().is_some());
        let doc = Arc::new(l.doc);
        self.later.push(Later::Title(format!("{} - Quire", rec.title)));
        match View::new(doc.clone(), self.store.settings.look.clone(), &self.g, &self.pal) {
            Ok(mut view) => {
                view.set_area(self.page_area());
                view.goto(rec.pos);
                self.speech.set_doc(doc);
                self.book = Some(Session { view, rec, path: l.path });
            }
            Err(e) => self.notice = Some(format!("The page could not be drawn: {}", e.message())),
        }
        self.toc_now = (NONE, None);
        self.dirty = true;
    }

    pub fn close_book(&mut self) {
        self.save_now();
        self.speech.stop();
        self.book = None;
        self.pics.clear();
        self.auto = None;
        self.offer = None;
        self.pace.pause();
        self.mark = None;
        self.sel = None;
        self.drag = None;
        self.glide = 0.0;
        self.slide = None;
        self.find = Find::default();
        self.history.clear();
        self.side = Side::None;
        self.peek = Peek::default();
        self.pop = Pop::None;
        if matches!(self.panel, Panel::Text | Panel::Listen) {
            self.panel = Panel::None;
        }
        self.later.push(Later::Title("Quire".into()));
        self.dirty = true;
    }

    // ---- saving ----

    /// Save soon, once things settle down. Constant movement still saves now and then.
    fn touch(&mut self) {
        self.save_in = Some(1.5);
        self.unsaved.get_or_insert(0.0);
    }

    fn record(&mut self) -> Option<Book> {
        (self.save_in, self.unsaved) = (None, None);
        let b = self.book.as_mut()?;
        b.rec.pos = b.view.anchor;
        b.rec.done = b.view.progress();
        Some(b.rec.clone())
    }

    /// Save and wait for the disk. For closing a book or the app.
    pub fn save_now(&mut self) {
        if let Some(r) = self.record() {
            self.store.save_book(&r);
        }
        if std::mem::take(&mut self.save_settings) {
            self.store.save_settings();
        }
    }

    /// Save in the background while reading goes on.
    fn save_soon(&mut self) {
        if let Some(r) = self.record() {
            self.store.save_book_soon(&r);
        }
        if std::mem::take(&mut self.save_settings) {
            self.store.save_settings_soon();
        }
    }

    pub fn settings_changed(&mut self) {
        self.save_settings = true;
        self.touch();
        self.dirty = true;
    }

    // ---- look ----

    fn set_tint(&mut self, pdf: bool) {
        let l = &self.store.settings.look;
        let t = (pdf && l.invert).then_some((self.pal.page, self.pal.text)).filter(|t| *t != (rgb(0xFFFFFF), rgb(0)));
        if t != self.pics.tint {
            self.pics.clear();
            self.pics.tint = t;
        }
    }

    pub fn look(&mut self, f: impl FnOnce(&mut Look)) {
        f(&mut self.store.settings.look);
        self.show_look();
        self.settings_changed();
    }

    /// Another window may have changed the settings while this one was in the background.
    pub fn sync_settings(&mut self) {
        if self.save_settings {
            return;
        }
        match self.store.sync_settings() {
            Outside::Nothing => {}
            Outside::Adopted => {
                self.show_look();
                self.speech.set_rate(self.store.settings.rate);
            }
            Outside::Outdated => self.settings_changed(),
        }
    }

    fn show_look(&mut self) {
        self.pal = self.store.settings.look.palette();
        self.ui.p = self.pal;
        if let Some(b) = &mut self.book {
            b.view.set_look(&self.store.settings.look, &self.pal);
            let pdf = b.view.doc.res.pdf().is_some();
            self.set_tint(pdf);
        }
        self.dirty = true;
    }

    /// Change between the day and night colours. Each side remembers its own.
    pub fn set_night(&mut self, on: bool) {
        let s = &mut self.store.settings;
        if s.night == on {
            return;
        }
        s.night = on;
        s.chosen = crate::store::now();
        let was = s.look.light();
        s.look.set_light(std::mem::replace(&mut s.other, was));
        self.pop = Pop::None;
        self.look(|_| {});
    }

    pub fn set_auto_night(&mut self, how: AutoNight) {
        let s = &mut self.store.settings;
        (s.auto_night, s.asked) = (how, None);
        self.settings_changed();
        self.auto_night();
    }

    /// Follow Windows or the clock.
    pub fn auto_night(&mut self) {
        let s = &self.store.settings;
        let want = match s.auto_night {
            AutoNight::Off => None,
            AutoNight::Windows => Some(self.windows_dark),
            AutoNight::Hours => Some(is_night(crate::shell::hour(), s.hours)),
        };
        let missed = s.auto_night == AutoNight::Hours && switched_since((crate::store::now() - s.chosen) / 3600.0, crate::shell::hour(), s.hours);
        if want != s.asked || missed {
            let s = &mut self.store.settings;
            (s.asked, s.chosen) = (want, crate::store::now());
            if let Some(on) = want {
                self.set_night(on);
            }
            self.settings_changed();
        }
    }

    pub fn dock_height(&self) -> f32 {
        if self.speech.active() {
            DOCK
        } else if self.auto.is_some() {
            DOCK_AUTO
        } else {
            0.0
        }
    }

    pub fn page_area(&self) -> Rect {
        let (w, h) = self.g.size();
        // The transport bar gets its own space instead of covering the last lines.
        let dock = self.dock_height();
        if self.full && self.side == Side::None && self.panel == Panel::None {
            return rect(0.0, 0.0, w, h - dock);
        }
        let mut r = rect(0.0, TOP, w, (h - TOP - dock).max(40.0));
        // Side panels push the page over when there is room, and cover it otherwise.
        if self.side != Side::None && r.w - SIDE_W >= 420.0 {
            r.take_left(SIDE_W);
        }
        if self.panel != Panel::None && r.w - PANEL_W >= 420.0 {
            r.take_right(PANEL_W);
        }
        r
    }

    pub fn resized(&mut self, px: (u32, u32), scale: f32) {
        if self.g.resize(px, scale).is_err() {
            self.lost();
        }
        self.dirty = true;
    }

    /// The graphics driver restarted. The window layer replaces `g` and then calls this.
    pub fn new_device(&mut self, g: Gfx) {
        self.g = g;
        self.pics.clear();
        self.covers.clear();
        if let Some(b) = &mut self.book {
            b.view.new_device(&self.g, &self.pal);
        }
        self.dirty = true;
    }

    fn lost(&mut self) {
        self.g.generation = u32::MAX;
    }
    pub fn is_lost(&self) -> bool {
        self.g.generation == u32::MAX
    }

    // ---- navigation ----

    pub fn jump(&mut self, pos: u32) {
        let Some(b) = &mut self.book else { return };
        if self.history.last() != Some(&b.view.anchor) {
            self.history.push(b.view.anchor);
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
        if pos == u32::MAX {
            b.view.goto_end()
        } else {
            b.view.goto(pos)
        }
        if let Some(a) = &mut self.auto {
            a.left = 0.0;
        }
        self.moved();
    }

    fn moved(&mut self) {
        self.glide = 0.0;
        self.slide = None;
        self.touch();
        self.dirty = true;
    }

    pub fn turn(&mut self, dir: i32) {
        let Some(b) = &mut self.book else { return };
        if b.view.look.paged {
            if b.view.turn(dir) {
                self.moved();
                if self.store.settings.animate {
                    self.slide = Some((1.0, dir));
                }
            }
        } else {
            let v = &b.view;
            let step = (v.area.h - v.look.size * v.look.line * 2.0).max(40.0);
            self.glide += step * dir as f32;
        }
        if let Some(a) = &mut self.auto {
            a.left = 0.0;
        }
        self.dirty = true;
    }

    pub fn toc_index(&mut self) -> Option<usize> {
        let b = self.book.as_ref()?;
        let p = b.view.anchor;
        if self.toc_now.0 != p {
            // A chapter heading near the top of the screen already counts as current.
            let near = b.view.last_visible().min(p + 200);
            let at = b.view.doc.toc_at(p);
            let next = b.view.doc.toc_at(near);
            self.toc_now = (p, if b.view.doc.toc.get(next.unwrap_or(usize::MAX)).is_some_and(|t| t.pos <= p + 12) { next } else { at });
        }
        self.toc_now.1
    }

    pub fn chapter(&mut self, dir: i32) {
        let Some(b) = &self.book else { return };
        let p = b.view.anchor;
        let mut starts: Vec<u32> = b.view.doc.toc.iter().map(|t| t.pos).collect();
        starts.sort_unstable();
        starts.dedup();
        let to = if dir > 0 { starts.iter().find(|s| **s > p + 12).copied() } else { Some(starts.iter().rev().find(|s| **s + 12 < p).copied().unwrap_or(0)) };
        if let Some(t) = to {
            self.jump(t);
        }
    }

    pub fn follow(&mut self, link: u32) {
        let Some(b) = &self.book else { return };
        match b.view.doc.links.get(link as usize) {
            Some(Link::Pos(p)) => {
                let p = *p;
                self.jump(p);
            }
            Some(Link::Url(u)) => self.later.push(Later::Url(u.to_string())),
            _ => {}
        }
    }

    // ---- bookmarks ----

    /// Index of a bookmark on the current screen.
    pub fn marked(&self) -> Option<usize> {
        let b = self.book.as_ref()?;
        let (a, z) = (b.view.anchor, b.view.last_visible());
        b.rec.marks.iter().position(|m| m.pos >= a && m.pos < z.max(a + 1))
    }

    pub fn bookmark(&mut self) {
        let at = self.marked();
        let Some(b) = &mut self.book else { return };
        match at {
            Some(i) => {
                b.rec.marks.remove(i);
                self.toast("Bookmark removed");
            }
            None => {
                let d = &b.view.doc;
                let pos = b.view.anchor;
                let text = if d.is_paged() { format!("Page {}", d.block_at(pos) + 1) } else { snippet(d, pos, 90) };
                let i = b.rec.marks.partition_point(|m| m.pos < pos);
                b.rec.marks.insert(i, Bookmark { pos, text });
                self.toast("Bookmark added");
            }
        }
        self.save_soon();
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), 2.6));
        self.dirty = true;
    }

    // ---- find ----

    pub fn search(&mut self) {
        let Some(b) = &self.book else { return };
        self.find.hits = find_all(&b.view.doc.text, &self.find.query, 5000);
        self.find.at = None;
        self.dirty = true;
    }

    pub fn find_step(&mut self, dir: i32) {
        let Some(b) = &mut self.book else { return };
        let n = self.find.hits.len();
        if n == 0 {
            return;
        }
        let i = match self.find.at {
            Some(i) => (i as i32 + dir).rem_euclid(n as i32) as usize,
            None => {
                let k = self.find.hits.partition_point(|h| h.0 < b.view.anchor);
                if dir > 0 { k % n } else { (k + n - 1) % n }
            }
        };
        self.find_go(i);
    }

    pub fn find_go(&mut self, i: usize) {
        let (a, z) = self.find.hits[i];
        self.find.at = Some(i);
        let Some(b) = &mut self.book else { return };
        let was = b.view.anchor;
        if b.view.reveal(a, z) {
            if !b.view.look.paged {
                // Show some context above the match.
                let up = b.view.area.h * 0.3;
                b.view.scroll(-up);
            }
            self.history.push(was);
            self.moved();
        }
        self.dirty = true;
    }

    // ---- actions ----

    pub fn act(&mut self, a: Action) {
        self.dirty = true;
        match a {
            Action::Open => return self.later.push(Later::OpenDialog),
            Action::FullScreen => {
                self.full = !self.full;
                self.idle = 0.0;
                return self.later.push(Later::FullScreen(self.full));
            }
            Action::Settings => {
                self.panel = if self.panel == Panel::Settings { Panel::None } else { Panel::Settings };
                return;
            }
            Action::Theme => {
                self.panel = if self.panel == Panel::Theme { Panel::None } else { Panel::Theme };
                return;
            }
            Action::Night => {
                let on = !self.store.settings.night;
                self.set_night(on);
                return self.toast(if on { "Night" } else { "Day" });
            }
            Action::NextTheme => {
                return self.look(|l| l.theme = (l.theme + 1) % THEMES.len());
            }
            _ => {}
        }
        if self.book.is_none() {
            return;
        }
        match a {
            Action::Library => {
                self.close_book();
                self.store.reload_books();
            }
            Action::NextPage => self.turn(1),
            Action::PrevPage => self.turn(-1),
            Action::LineDown | Action::LineUp => {
                let d = if a == Action::LineDown { 1.0 } else { -1.0 };
                let v = &self.book.as_ref().unwrap().view;
                if v.look.paged {
                    self.turn(d as i32);
                } else {
                    self.glide += d * if v.fixed() { 90.0 } else { v.look.size * v.look.line * 2.0 };
                }
            }
            Action::NextChapter => self.chapter(1),
            Action::PrevChapter => self.chapter(-1),
            Action::Start => self.jump(0),
            Action::End => self.jump(u32::MAX),
            Action::GoBack => {
                if let Some(p) = self.history.pop() {
                    self.book.as_mut().unwrap().view.goto(p);
                    self.moved();
                }
            }
            Action::Contents => self.side = if self.side == Side::Contents { Side::None } else { Side::Contents },
            // Pages of a PDF are pictures. Searching and reading aloud need the words.
            Action::Find if self.is_pdf_pages() => self.show_as_text(true, Some(After::Find)),
            Action::Find => {
                self.side = Side::Find;
                self.ui.focus = id("find");
                self.ui.field = Field { anchor: 0, caret: usize::MAX, scroll: 0.0 };
                if let Some((x, y)) = self.sel.filter(|s| s.1 - s.0 < 80) {
                    self.find.query = self.book.as_ref().unwrap().view.doc.string(x, y);
                    self.search();
                }
            }
            Action::FindNext => self.find_step(1),
            Action::FindPrev => self.find_step(-1),
            Action::Bookmark => self.bookmark(),
            Action::Text => self.panel = if self.panel == Panel::Text { Panel::None } else { Panel::Text },
            Action::Bigger => self.resize_text(1.0),
            Action::Smaller => self.resize_text(-1.0),
            Action::NormalSize => self.look(|l| (l.size, l.zoom) = (Look::default().size, 1.0)),
            Action::Wider => self.look(|l| l.width = (l.width + 2.0).min(90.0)),
            Action::Narrower => self.look(|l| l.width = (l.width - 2.0).max(18.0)),
            Action::Layout => self.look(|l| l.paged = !l.paged),
            Action::AutoScroll => self.auto_scroll(),
            Action::Step => self.next_block(),
            Action::Listen => self.listen(),
            Action::NextSentence => self.speech.skip(1),
            Action::PrevSentence => self.speech.skip(-1),
            Action::Faster | Action::Slower => {
                let d = if a == Action::Faster { 1.0 } else { -1.0 };
                if self.speech.active() {
                    let r = ((self.store.settings.rate + d * 0.1) * 10.0).round() / 10.0;
                    self.set_rate(r.clamp(0.5, 3.0));
                } else if let Some(s) = self.store.settings.step_secs.filter(|_| self.store.settings.steps) {
                    let s = (s * 1.1f32.powf(-d)).clamp(1.0, 600.0);
                    self.set_pace(s);
                    self.toast(format!("Moving on every {}", seconds(s)));
                } else {
                    self.store.settings.wpm = (self.store.settings.wpm + d * 20.0).clamp(60.0, 1000.0);
                    let s = format!("{:.0} words per minute", self.store.settings.wpm);
                    self.toast(s);
                    self.settings_changed();
                }
            }
            Action::Copy => {
                if let Some((a, z)) = self.sel {
                    let s = self.book.as_ref().unwrap().view.doc.string(a, z);
                    self.later.push(Later::Copy(s));
                }
            }
            _ => {}
        }
    }

    fn resize_text(&mut self, d: f32) {
        let fixed = self.book.as_ref().is_some_and(|b| b.view.fixed());
        self.look(|l| {
            if fixed {
                l.zoom = (l.zoom * 1.15f32.powf(d)).clamp(0.4, 5.0);
            } else {
                l.size = (l.size + d * if l.size >= 28.0 { 2.0 } else { 1.0 }).clamp(9.0, 80.0);
            }
        });
    }

    pub fn set_rate(&mut self, r: f32) {
        self.store.settings.rate = r;
        self.speech.set_rate(r);
        self.settings_changed();
    }

    pub fn auto_scroll(&mut self) {
        match &mut self.auto {
            Some(_) => self.auto = None,
            None => {
                self.speech.stop();
                self.start_auto();
            }
        }
    }

    fn start_auto(&mut self) {
        self.offer = None;
        if self.store.settings.steps && self.store.settings.step_secs.is_none() {
            // Until the reader's own speed is known, use the one that gliding uses.
            let shown = self.book.as_mut().map_or(0, |b| {
                b.view.compose();
                b.view.last_visible().saturating_sub(b.view.first_visible())
            });
            // Title pages and pictures say little about the pages that follow.
            let secs = self.block_secs(Speed { cps: self.store.settings.wpm / 10.0, screen: (shown as f32).max(600.0) });
            self.store.settings.step_secs = Some(secs);
        }
        self.auto = Some(Auto { paused: false, left: 0.0, rate: 0.0, carry: 0.0 });
    }

    pub fn set_steps(&mut self, on: bool) {
        self.store.settings.steps = on;
        self.settings_changed();
        self.start_auto();
    }

    /// Measure the reader's pace again, starting now.
    pub fn learn_pace(&mut self) {
        self.auto = None;
        self.pace.restart();
        self.store.settings.learning = true;
        self.settings_changed();
        self.toast("Read on as usual. Auto-scroll will match your pace in a few minutes");
        self.toast.as_mut().unwrap().1 = 5.0;
    }

    /// Watch the reader move through the book by themselves, and set auto-scroll to match.
    fn watch_pace(&mut self, dt: f32) {
        self.pace.clock += dt as f64;
        if !self.store.settings.learning {
            return;
        }
        let busy = self.auto.is_some() || self.speech.active() || self.panel != Panel::None || self.peek.open || self.loading.is_some();
        // Pages that are pictures do not say how much there is to read on them.
        let Some(b) = self.book.as_mut().filter(|b| !busy && !b.view.fixed()) else { return self.pace.pause() };
        b.view.compose();
        let Some(s) = self.pace.see(b.view.first_visible(), b.view.last_visible()) else { return };
        let secs = self.block_secs(s);
        let set = &mut self.store.settings;
        // Six characters per word including the space.
        set.wpm = (s.cps * 10.0).round().clamp(40.0, 700.0);
        (set.step_secs, set.learning) = (Some(secs), false);
        self.offer = Some(60.0);
        self.settings_changed();
    }

    /// Lines in one step of the auto-scroll, on a page this high.
    fn block_lines(&self, m: Amount, h: f32) -> f32 {
        let Some(b) = &self.book else { return 10.0 };
        let n = (h / (b.view.look.size * b.view.look.line)).max(4.0);
        match m {
            _ if b.view.look.paged => n,
            Amount::Lines => 4.0,
            Amount::Half => n / 2.0,
            Amount::Screen => n,
        }
    }

    /// Seconds one step should wait for someone who reads at this speed. The bar with the
    /// controls takes some of the page.
    fn block_secs(&self, s: Speed) -> f32 {
        let h = self.book.as_ref().map_or(600.0, |b| b.view.area.h);
        let part = self.block_lines(self.store.settings.amount, h - DOCK_AUTO) / self.block_lines(Amount::Screen, h);
        (s.screen * part / s.cps).clamp(1.0, 600.0)
    }

    /// Use a pace picked by hand.
    pub fn set_pace(&mut self, secs: f32) {
        self.store.settings.step_secs = Some(secs);
        if let Some(a) = &mut self.auto {
            a.left = secs;
        }
        self.settings_changed();
    }

    pub fn set_amount(&mut self, to: Amount) {
        // The pace is per block, so it changes along with the size of the block.
        let h = self.book.as_ref().map_or(600.0, |b| b.view.area.h);
        let k = self.block_lines(to, h) / self.block_lines(self.store.settings.amount, h);
        let s = &mut self.store.settings;
        s.amount = to;
        s.step_secs = s.step_secs.map(|t| (t * k).clamp(1.0, 600.0));
        if let Some(a) = &mut self.auto {
            a.left = 0.0;
        }
        self.settings_changed();
    }

    /// Show the next block at once.
    pub fn next_block(&mut self) {
        if self.auto.is_none() {
            self.speech.stop();
        }
        self.jump_block();
    }

    fn jump_block(&mut self) {
        let amount = self.store.settings.amount;
        let Some(b) = &mut self.book else { return };
        b.view.smooth = false;
        let fresh = b.view.step(amount);
        self.moved();
        match fresh {
            Some(p) => self.mark = Some((p, 1.0)),
            None => self.auto = None,
        }
        if let Some(a) = &mut self.auto {
            a.left = 0.0;
        }
    }

    pub fn is_pdf_pages(&self) -> bool {
        self.book.as_ref().is_some_and(|b| b.view.doc.res.pdf().is_some())
    }

    pub fn listen(&mut self) {
        if self.speech.active() {
            return self.speech.toggle();
        }
        if self.is_pdf_pages() {
            return self.show_as_text(true, Some(After::Listen));
        }
        let Some(b) = &mut self.book else { return };
        b.view.compose();
        let from = self.sel.map_or(b.view.anchor, |s| s.0);
        self.listen_from(from);
    }

    pub fn listen_from(&mut self, pos: u32) {
        self.auto = None;
        self.sel = None;
        self.speech.start(pos, &self.store.settings);
        self.dirty = true;
    }

    // ---- input ----

    pub fn event(&mut self, e: Ev) {
        match e {
            Ev::Move(x, y) => {
                if self.ui.input.at != (x, y) {
                    self.ui.input.at = (x, y);
                    self.idle = 0.0;
                    self.dirty = true;
                }
            }
            Ev::Leave => {
                if !self.ui.input.down {
                    self.ui.input.at = (-1e4, -1e4);
                    self.dirty = true;
                }
            }
            Ev::Down { clicks, shift } => {
                let i = &mut self.ui.input;
                (i.down, i.press, i.clicks, i.shift) = (true, true, clicks, shift);
                // Focus moves to whatever claims the click, or nowhere.
                self.ui.blur();
                self.glide = 0.0;
                self.idle = 0.0;
                self.frame(0.0);
            }
            Ev::Up => {
                (self.ui.input.down, self.ui.input.release) = (false, true);
                self.frame(0.0);
            }
            Ev::Context => {
                self.ui.input.context = true;
                self.frame(0.0);
            }
            Ev::Wheel { dy, dx, ctrl } => {
                self.idle = 0.0;
                if ctrl {
                    if self.book.is_some() {
                        self.resize_text(-dy.signum());
                    }
                } else {
                    self.ui.input.wheel += -dy;
                    if let Some(b) = &mut self.book {
                        b.view.pan += dx;
                        b.view.pan_changed();
                    }
                }
                self.dirty = true;
            }
            Ev::Key(k) => self.key(k),
            Ev::Char(c) => {
                if self.typing() && !c.is_control() {
                    self.ui.chars.push(c);
                    self.frame(0.0);
                }
            }
        }
    }

    fn typing(&self) -> bool {
        self.ui.focus != 0 && FIELDS.iter().any(|f| id(*f) == self.ui.focus)
    }

    fn key(&mut self, k: Combo) {
        self.dirty = true;
        if let Some(a) = self.rebinding {
            // Bare modifiers are part of a combination, not a key.
            if matches!(k.vk, 0x10..=0x12 | 0x5B | 0x5C) {
                return;
            }
            self.rebinding = None;
            if k.vk != 0x1B {
                self.store.settings.keys.rebind(a, k);
                self.settings_changed();
            }
            return;
        }
        if self.typing() {
            self.ui.input.shift = k.shift;
            let e = match (k.vk, k.ctrl) {
                (0x25, _) => Edit::Left,
                (0x27, _) => Edit::Right,
                (0x24, _) => Edit::Home,
                (0x23, _) => Edit::End,
                (0x08, _) => Edit::Back,
                (0x2E, _) => Edit::Delete,
                (0x26, _) => Edit::Up,
                (0x28, _) => Edit::Down,
                (0x0D, _) => Edit::Enter,
                (0x41, true) => Edit::SelectAll,
                (0x43, true) => Edit::Copy,
                (0x58, true) => Edit::Cut,
                (0x56, true) => return self.later.push(Later::Paste),
                (0x1B, _) => {
                    self.ui.blur();
                    return self.escape();
                }
                (0x09, _) => {
                    self.ui.press_tab(if k.shift { -1 } else { 1 });
                    return self.frame(0.0);
                }
                _ => {
                    // Shortcuts keep working while typing, plain letters do not.
                    if (k.ctrl || k.alt || matches!(k.vk, 0x70..=0x87))
                        && let Some(a) = self.store.settings.keys.find(k)
                    {
                        self.act(a);
                    }
                    return;
                }
            };
            self.ui.edits.push(e);
            return self.frame(0.0);
        }
        match k.vk {
            0x1B => return self.escape(),
            0x09 if !k.ctrl && !k.alt => {
                self.ui.press_tab(if k.shift { -1 } else { 1 });
                return self.frame(0.0);
            }
            0x0D | 0x20 if self.ui.press_enter() => return self.frame(0.0),
            0x25..=0x28 if self.ui.ring && self.ui.focus != 0 => {
                self.ui.press_arrow(if matches!(k.vk, 0x25 | 0x28) { -1.0 } else { 1.0 });
                return self.frame(0.0);
            }
            // Space pauses whatever is running before it turns pages.
            0x20 if !k.ctrl && !k.shift && self.speech.active() => return self.speech.toggle(),
            0x20 if !k.ctrl && !k.shift && self.auto.is_some() => {
                let a = self.auto.as_mut().unwrap();
                a.paused = !a.paused;
                return;
            }
            _ => {}
        }
        if let Some(a) = self.store.settings.keys.find(k) {
            self.act(a);
        }
    }

    pub fn escape(&mut self) {
        self.dirty = true;
        if self.pop != Pop::None {
            self.pop = Pop::None;
        } else if self.ui.ring {
            self.ui.blur();
        } else if self.notice.take().is_some() || self.offer.take().is_some() || self.sel.take().is_some() {
        } else if self.peek.open {
            self.peek = Peek { shut: true, ..Peek::default() };
        } else if self.panel != Panel::None {
            self.panel = Panel::None;
        } else if self.side != Side::None {
            self.side = Side::None;
        } else if self.speech.active() {
            self.speech.stop();
        } else if self.auto.take().is_some() {
        } else if self.full {
            self.act(Action::FullScreen);
        }
    }

    pub fn paste(&mut self, s: String) {
        self.ui.clipboard = Some(s);
        self.ui.edits.push(Edit::Paste);
        self.frame(0.0);
    }

    pub const MENU_COPY: u32 = 1;
    pub const MENU_LISTEN: u32 = 2;
    pub const MENU_FIND: u32 = 3;
    pub const MENU_BOOKMARK: u32 = 4;
    pub const MENU_WEB: u32 = 5;

    pub fn menu(&mut self, item: u32) {
        match item {
            Self::MENU_COPY => self.act(Action::Copy),
            Self::MENU_LISTEN => self.listen_from(self.sel.map_or(self.menu_hit, |s| s.0)),
            Self::MENU_FIND => self.act(Action::Find),
            Self::MENU_BOOKMARK => self.bookmark(),
            Self::MENU_WEB => {
                if let (Some((a, z)), Some(b)) = (self.sel, &self.book) {
                    let q: String = b.view.doc.string(a, z).bytes().map(|c| if c.is_ascii_alphanumeric() { (c as char).to_string() } else { format!("%{c:02X}") }).collect();
                    self.later.push(Later::Url(format!("https://www.bing.com/search?q={q}")));
                }
            }
            _ => {}
        }
        self.dirty = true;
    }

    // ---- time ----

    /// Whether another frame should follow right away.
    pub fn moving(&self) -> bool {
        self.dirty || self.mark.is_some() || self.ui.moving || self.glide != 0.0 || self.slide.is_some() || self.toast.is_some() && !self.full
    }

    /// Milliseconds the app can sleep when nothing is moving.
    pub fn sleep_ms(&self) -> u32 {
        let mut t = f32::INFINITY;
        if let Some(s) = self.save_in {
            t = t.min(s.max(0.01));
        }
        if let Some(a) = self.auto.as_ref().filter(|a| !a.paused) {
            // Exactly when the text has moved far enough to look different.
            let speed = self.store.settings.wpm * 6.0 / 60.0 * a.rate;
            t = t.min(if self.store.settings.steps || self.book.as_ref().is_some_and(|b| b.view.look.paged) {
                a.left.clamp(0.02, 5.0)
            } else if speed > 0.0 {
                ((0.25 / self.g.scale - a.carry) / speed).clamp(0.004, 0.1)
            } else {
                0.01
            });
        }
        if let Some(s) = self.speech.next_change() {
            t = t.min(s);
        }
        if let Some(s) = self.offer {
            t = t.min(s.clamp(0.01, 4.0));
        }
        if let Some(s) = self.peek.wait {
            t = t.min((self.peek.needs() - s).max(0.01));
        }
        if self.full && self.idle < 2.5 {
            t = t.min(2.6 - self.idle);
        }
        if self.store.settings.auto_night == AutoNight::Hours {
            // A glance at the clock now and then also covers waking from sleep.
            t = t.min(60.0);
        }
        if t.is_finite() { (t * 1000.0).ceil().max(1.0) as u32 } else { u32::MAX }
    }

    /// Advance everything that depends on time.
    pub fn tick(&mut self, dt: f32) {
        self.idle += dt;
        self.auto_night();
        self.watch_edge(dt);
        if let Some(s) = &mut self.save_in {
            *s -= dt;
            let waited = self.unsaved.get_or_insert(0.0);
            *waited += dt;
            if *s <= 0.0 || *waited > 20.0 {
                self.save_soon();
            }
        }
        if let Some(t) = &mut self.toast {
            t.1 -= dt;
            if t.1 <= 0.0 {
                self.toast = None;
                self.dirty = true;
            }
        }
        if let Some(t) = &mut self.offer {
            *t -= dt;
            if *t <= 0.0 {
                self.offer = None;
                self.dirty = true;
            }
        }
        if self.full && self.idle > 2.5 && self.idle - dt <= 2.5 {
            self.dirty = true;
        }
        if let Some((t, _)) = &mut self.slide {
            *t *= (-dt * 16.0).exp();
            if *t < 0.004 {
                self.slide = None;
            }
            self.dirty = true;
        }
        if self.glide != 0.0
            && let Some(b) = &mut self.book
        {
            let mut step = self.glide * (1.0 - (-dt * 16.0).exp());
            if self.glide.abs() < 0.6 || !self.store.settings.animate {
                step = self.glide;
            }
            self.glide -= step;
            if step != 0.0 && !b.view.scroll(step) {
                self.glide = 0.0;
            }
            self.touch();
            self.dirty = true;
        }
        if let Some((_, t)) = &mut self.mark {
            *t -= dt / 1.6;
            if *t <= 0.0 {
                self.mark = None;
            }
            self.dirty = true;
        }
        self.run_auto(dt);
        if self.speech.tick(dt) {
            self.dirty = true;
            self.follow_speech();
        }
        self.watch_pace(dt);
    }

    fn follow_speech(&mut self) {
        let Some((a, z)) = self.speech.sentence() else { return };
        let Some(b) = &mut self.book else { return };
        // Follow along only while the reader has not scrolled somewhere else.
        if b.view.look.paged {
            let w = self.speech.word().map_or(a, |w| w.0);
            b.view.compose();
            let (first, last) = (b.view.first_visible(), b.view.last_visible());
            if w >= last && w < last + 4000 || w < first && first - w < 4000 && z <= first {
                b.view.goto(if w >= last { w.max(a) } else { a });
                self.touch();
            }
        } else if self.glide == 0.0
            && !self.ui.input.down
            && let Some((top, bottom)) = b.view.line_y(self.speech.word().map_or(a, |w| w.0))
        {
            let r = b.view.area;
            if bottom > r.y + r.h * 0.72 || top < r.y {
                self.glide = top - (r.y + r.h * 0.28);
            }
        }
    }

    fn run_auto(&mut self, dt: f32) {
        let (Some(a), Some(b)) = (&mut self.auto, &mut self.book) else { return };
        if a.paused || self.ui.input.down || self.pop != Pop::None {
            return;
        }
        if self.store.settings.steps {
            // Moving by hand starts the wait for the next block again.
            if a.left <= 0.0 || self.glide != 0.0 {
                a.left = self.store.settings.step_secs.unwrap_or(15.0);
            }
            a.left -= dt;
            if a.left <= 0.0 {
                self.jump_block();
            }
            return;
        }
        // Six characters per word including the space.
        let cps = self.store.settings.wpm * 6.0 / 60.0;
        let v = &mut b.view;
        v.compose();
        let shown = v.last_visible().saturating_sub(v.first_visible()) as f32;
        if v.look.paged {
            if a.left <= 0.0 {
                a.left = if v.fixed() { 20.0 * 220.0 / self.store.settings.wpm } else { (shown / cps).max(2.0) };
            }
            a.left -= dt;
            if a.left <= 0.0 {
                if v.at_end() {
                    self.auto = None;
                } else {
                    self.turn(1);
                }
                self.dirty = true;
            }
            return;
        }
        // Speed follows how much text there is per screen, so pages of dialogue go by
        // faster than dense ones.
        let per = if v.fixed() || shown < 80.0 { v.area.h / 900.0 } else { (v.area.h / shown).clamp(0.02, 1.0) };
        a.rate = if a.rate == 0.0 { per } else { a.rate + (per - a.rate) * (dt * 0.8).min(1.0) };
        a.carry += cps * a.rate * dt;
        // Below a quarter of a pixel nothing visible changes, so do not redraw.
        if a.carry * self.g.scale >= 0.25 {
            let step = std::mem::take(&mut a.carry);
            if !v.scroll(step) {
                self.auto = None;
            }
            self.touch();
            self.dirty = true;
        }
    }
}

/// "8.5 seconds" or "24 seconds".
pub fn seconds(s: f32) -> String {
    if s < 10.0 { format!("{s:.1} seconds") } else { format!("{s:.0} seconds") }
}

/// Whether day or night began less than `ago` hours before `hour`, so that a choice made
/// that long ago has run out, even if the program was closed in between.
pub fn switched_since(ago: f64, hour: f32, hours: (f32, f32)) -> bool {
    let began = if is_night(hour, hours) { hours.0 } else { hours.1 };
    ago > (hour - began).rem_euclid(24.0) as f64
}

/// Night may run past midnight.
pub fn is_night(hour: f32, (from, to): (f32, f32)) -> bool {
    if from <= to { hour >= from && hour < to } else { hour >= from || hour < to }
}

/// Widgets that take typed text.
pub const FIELDS: [&str; 4] = ["find", "key", "hex", "fonts"];

pub fn snippet(d: &Doc, pos: u32, n: u32) -> String {
    let b = &d.blocks[d.block_at(pos)];
    let s = d.string(pos.clamp(b.start, b.end), (pos + n).min(b.end));
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Case and accent folding for searching.
fn fold(c: u16) -> u16 {
    match c {
        0x41..=0x5A => c + 32,
        10 | 0xA0 => 32,
        0..=0x7F => c,
        0x2018 | 0x2019 | 0x201B => 0x27,
        0x201C..=0x201E => 0x22,
        0x2010..=0x2015 => 0x2D,
        0xC0..=0xC5 | 0xE0..=0xE5 | 0x100..=0x105 => 0x61,
        0xC7 | 0xE7 | 0x106..=0x10D => 0x63,
        0xC8..=0xCB | 0xE8..=0xEB | 0x112..=0x11B => 0x65,
        0xCC..=0xCF | 0xEC..=0xEF | 0x128..=0x131 => 0x69,
        0xD1 | 0xF1 | 0x143..=0x148 => 0x6E,
        0xD2..=0xD6 | 0xF2..=0xF6 | 0x14C..=0x151 => 0x6F,
        0xD9..=0xDC | 0xF9..=0xFC | 0x168..=0x173 => 0x75,
        0xDD | 0xFD | 0xFF => 0x79,
        _ => char::from_u32(c as u32).and_then(|c| c.to_lowercase().next()).map_or(c, |l| if (l as u32) < 0x1_0000 { l as u16 } else { c }),
    }
}

/// `fold` for every UTF-16 unit, computed once. Only the parts of the table that a
/// book's alphabet uses are ever read.
fn folds() -> &'static [u16; 0x1_0000] {
    static TABLE: std::sync::OnceLock<Box<[u16; 0x1_0000]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| (0..=u16::MAX).map(fold).collect::<Vec<_>>().try_into().unwrap())
}

pub fn find_all(text: &[u16], q: &str, limit: usize) -> Vec<(u32, u32)> {
    let table = folds();
    let fold = |c: u16| table[c as usize];
    let q: Vec<u16> = q.trim().encode_utf16().map(fold).collect();
    let mut out = Vec::new();
    let Some((&first, rest)) = q.split_first() else { return out };
    let mut i = 0;
    let end = (text.len() + 1).saturating_sub(q.len());
    while i < end {
        // Most positions fail on the first letter, so get through those quickly.
        match text[i..end].iter().position(|c| fold(*c) == first) {
            Some(n) => i += n,
            None => break,
        }
        if rest.iter().zip(&text[i + 1..]).all(|(a, b)| *a == fold(*b)) {
            out.push((i as u32, (i + q.len()) as u32));
            if out.len() >= limit {
                break;
            }
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_choice_runs_out_at_the_next_switch() {
        let h = (21.0, 7.0);
        // It is 23:00. Night began two hours ago.
        assert!(!switched_since(1.0, 23.0, h) && switched_since(3.0, 23.0, h));
        // It is 6:00, nine hours into the night, and then 20:00, thirteen into the day.
        assert!(!switched_since(8.0, 6.0, h) && switched_since(10.0, 6.0, h));
        assert!(!switched_since(12.0, 20.0, h) && switched_since(14.0, 20.0, h));
    }

    #[test]
    fn night_can_cross_midnight() {
        for (h, on) in [(20.9, false), (21.0, true), (23.9, true), (0.0, true), (6.9, true), (7.0, false), (12.0, false)] {
            assert_eq!(is_night(h, (21.0, 7.0)), on, "{h}");
        }
        assert!(is_night(3.0, (1.0, 5.0)) && !is_night(23.0, (1.0, 5.0)));
        assert!(!is_night(4.0, (8.0, 8.0)));
    }

    #[test]
    fn searching_folds_case_accents_and_quotes() {
        let t: Vec<u16> = "Caf\u{e9} don\u{2019}t CAFE\nx".encode_utf16().collect();
        assert_eq!(find_all(&t, "cafe", 9), [(0, 4), (11, 15)]);
        assert_eq!(find_all(&t, "DON'T", 9), [(5, 10)]);
        assert_eq!(find_all(&t, "cafe x", 9), [(11, 17)]);
        assert!(find_all(&t, "  ", 9).is_empty());
    }
}
