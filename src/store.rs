//! Settings, the library and reading positions, kept as small JSON files.

use crate::file::Source;
use crate::geom::rgb;
use crate::json::{Json, obj};
use crate::keys::*;
use crate::look::{CUSTOM, LOW_BRIGHTNESS, Light, Look};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// Held while files are written, so background saves never overlap.
static SAVING: Mutex<()> = Mutex::new(());
/// Background saves are numbered so an old one cannot overwrite a newer one.
static NEXT: AtomicU64 = AtomicU64::new(0);
static DONE: AtomicU64 = AtomicU64::new(0);

pub struct Dirs {
    /// Roams with the user: settings and library.
    pub data: PathBuf,
    /// Can be rebuilt or downloaded again: covers, voices, speech clips.
    pub cache: PathBuf,
}

impl Dirs {
    pub fn standard() -> Dirs {
        // A folder named "data" next to the program makes the install portable.
        if let Some(p) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("data"))).filter(|p| p.is_dir()) {
            return Dirs { cache: p.join("cache"), data: p };
        }
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        Dirs { data: env("APPDATA").join("Quire"), cache: env("LOCALAPPDATA").join("Quire") }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Voice {
    /// "windows", "natural" or "elevenlabs".
    pub engine: String,
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AutoNight {
    Off,
    /// Night while Windows is in dark mode.
    Windows,
    /// Night between two times of day.
    Hours,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Holds the colours in use. The other half of the day waits in `other`.
    pub look: Look,
    pub night: bool,
    pub other: Light,
    pub auto_night: AutoNight,
    /// When night starts and ends, in hours.
    pub hours: (f32, f32),
    pub keys: Keymap,
    /// Auto-scroll speed in words per minute.
    pub wpm: f32,
    pub voice: Option<Voice>,
    pub rate: f32,
    /// Which ElevenLabs model to pay for.
    pub eleven_model: String,
    pub animate: bool,
    /// Physical pixels: x, y, width, height, and whether maximised.
    pub window: Option<(i32, i32, i32, i32, bool)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            night: false,
            other: Light::night(),
            auto_night: AutoNight::Windows,
            hours: (21.0, 7.0),
            look: Look::default(),
            keys: Keymap::default(),
            wpm: 220.0,
            voice: None,
            rate: 1.0,
            eleven_model: String::new(),
            animate: true,
            window: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bookmark {
    pub pos: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Book {
    pub id: String,
    pub path: String,
    pub title: String,
    pub author: String,
    pub format: String,
    pub pos: u32,
    pub len: u32,
    pub done: f32,
    /// Seconds since 1970.
    pub opened: f64,
    pub marks: Vec<Bookmark>,
    /// A PDF shown as flowing text instead of pages.
    pub as_text: bool,
}

pub struct Store {
    pub dirs: Dirs,
    pub settings: Settings,
    pub books: Vec<Book>,
}

fn write_atomic(p: &Path, s: &str) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, s)?;
    std::fs::rename(&tmp, p).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

fn read(p: &Path) -> Json {
    std::fs::read_to_string(p).ok().and_then(|s| Json::parse(&s)).unwrap_or_default()
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs() as f64)
}

/// Identifies a book by content, so moving or renaming the file keeps its position.
pub fn fingerprint(p: &Path) -> Option<String> {
    let s = Source::open(p).ok()?;
    let n = s.len();
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ n;
    for chunk in [s.read(0, 4096).ok()?, s.read(n / 2, 4096).ok()?, s.read(n.saturating_sub(4096), 4096).ok()?] {
        for b in chunk {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
    }
    Some(format!("{h:016x}"))
}

fn book(j: &Json) -> Option<Book> {
    let s = |k: &str| j.get(k).str().unwrap_or("").to_string();
    let n = |k: &str| j.get(k).num().unwrap_or(0.0);
    let id = s("id");
    if id.is_empty() {
        return None;
    }
    Some(Book {
        id,
        path: s("path"),
        title: s("title"),
        author: s("author"),
        format: s("format"),
        pos: n("position") as u32,
        len: n("length") as u32,
        done: n("done") as f32,
        opened: n("opened"),
        marks: j.get("bookmarks").arr().iter().map(|m| Bookmark { pos: m.get("position").num().unwrap_or(0.0) as u32, text: m.get("text").str().unwrap_or("").into() }).collect(),
        as_text: j.get("as-text").bool().unwrap_or(false),
    })
}

fn book_json(b: &Book) -> Json {
    obj([
        ("id", b.id.as_str().into()),
        ("path", b.path.as_str().into()),
        ("title", b.title.as_str().into()),
        ("author", b.author.as_str().into()),
        ("format", b.format.as_str().into()),
        ("position", b.pos.into()),
        ("length", b.len.into()),
        ("done", b.done.into()),
        ("opened", b.opened.into()),
        ("as-text", b.as_text.into()),
        ("bookmarks", b.marks.iter().map(|m| obj([("position", m.pos.into()), ("text", m.text.as_str().into())])).collect::<Vec<_>>().into()),
    ])
}

fn light(j: &Json, d: Light) -> Light {
    let f = |k: &str, d: f32, lo: f32, hi: f32| j.get(k).num().map_or(d, |v| (v as f32).clamp(lo, hi));
    let col = |k: &str, d| j.get(k).num().map_or(d, |v| rgb(v as u32 & 0xFF_FFFF));
    Light {
        theme: f("theme", d.theme as f32, 0.0, CUSTOM as f32) as usize,
        custom: (col("custom-page", d.custom.0), col("custom-ink", d.custom.1)),
        contrast: f("contrast", d.contrast, 0.4, 1.0),
        warmth: f("warmth", d.warmth, 0.0, 1.0),
        brightness: f("brightness", d.brightness, LOW_BRIGHTNESS, 1.0),
    }
}

fn light_json(l: &Light) -> Json {
    obj([
        ("theme", (l.theme as u32).into()),
        ("custom-page", (l.custom.0.0 & 0xFF_FFFF).into()),
        ("custom-ink", (l.custom.1.0 & 0xFF_FFFF).into()),
        ("contrast", l.contrast.into()),
        ("warmth", l.warmth.into()),
        ("brightness", l.brightness.into()),
    ])
}

fn settings(j: &Json) -> Settings {
    let d = Settings::default();
    let l = j.get("look");
    let f = |j: &Json, k: &str, d: f32, lo: f32, hi: f32| j.get(k).num().map_or(d, |v| (v as f32).clamp(lo, hi));
    let b = |j: &Json, k: &str, d: bool| j.get(k).bool().unwrap_or(d);
    let opt = |k: &str, hi: f32| l.get(k).num().map(|v| (v as f32).clamp(0.0, hi));
    // Before there was a night, the only colours were stored with the look.
    let day = light(if *j.get("day") == Json::Null { l } else { j.get("day") }, Light::day());
    let dark = light(j.get("night"), Light::night());
    let night = b(j, "night-on", false);
    let mut look = Look {
        font: l.get("font").str().map_or(d.look.font.clone(), |s| s.into()),
        size: f(l, "size", d.look.size, 8.0, 96.0),
        weight: f(l, "weight", d.look.weight as f32, 100.0, 900.0) as u16,
        line: f(l, "line", d.look.line, 1.0, 3.0),
        para: opt("paragraph", 3.0),
        indent: opt("indent", 5.0),
        letter: f(l, "letter", 0.0, -0.05, 0.3),
        justify: b(l, "justify", d.look.justify),
        hyphenate: b(l, "hyphenate", d.look.hyphenate),
        width: f(l, "width", d.look.width, 16.0, 120.0),
        paged: b(l, "pages", d.look.paged),
        spread: b(l, "spread", d.look.spread),
        zoom: 1.0,
        invert: b(l, "recolour-pages", d.look.invert),
        ..d.look.clone()
    };
    look.set_light(if night { dark } else { day });
    // Only changed actions are stored, so new defaults reach existing users.
    let mut keys = Keymap::default();
    for i in ACTIONS {
        if let Json::Arr(a) = j.get("keys").get(i.id) {
            keys.keys.retain(|k| k.1 != i.action);
            for c in a.iter().filter_map(|c| c.num()) {
                let c = Combo::from_code(c as u32);
                keys.keys.retain(|k| k.0 != c);
                keys.keys.push((c, i.action));
            }
        }
    }
    let v = j.get("voice");
    let w: Vec<f64> = j.get("window").arr().iter().filter_map(|v| v.num()).collect();
    Settings {
        look,
        night,
        other: if night { day } else { dark },
        auto_night: match j.get("night-switch").str() {
            Some("off") => AutoNight::Off,
            Some("hours") => AutoNight::Hours,
            _ => AutoNight::Windows,
        },
        hours: (f(j, "night-from", d.hours.0, 0.0, 23.75), f(j, "night-to", d.hours.1, 0.0, 23.75)),
        keys,
        wpm: f(j, "words-per-minute", d.wpm, 40.0, 1200.0),
        voice: v.get("engine").str().map(|e| Voice { engine: e.into(), id: v.get("id").str().unwrap_or("").into(), name: v.get("name").str().unwrap_or("").into() }),
        rate: f(j, "speech-rate", d.rate, 0.5, 3.0),
        eleven_model: j.get("elevenlabs-model").str().unwrap_or("").into(),
        animate: b(j, "animate", d.animate),
        window: (w.len() == 5 && w[2] > 100.0 && w[3] > 100.0).then(|| (w[0] as i32, w[1] as i32, w[2] as i32, w[3] as i32, w[4] != 0.0)),
    }
}

fn settings_json(s: &Settings) -> Json {
    let l = &s.look;
    let (day, night) = if s.night { (s.other, l.light()) } else { (l.light(), s.other) };
    let opt = |v: Option<f32>| v.map_or(Json::Null, |v| v.into());
    let base = Keymap::default();
    let changed = ACTIONS
        .iter()
        .filter(|i| s.keys.of(i.action).collect::<Vec<_>>() != base.of(i.action).collect::<Vec<_>>())
        .map(|i| (i.id.to_string(), s.keys.of(i.action).map(|k| k.code().into()).collect::<Vec<Json>>().into()))
        .collect();
    obj([
        (
            "look",
            obj([
                ("font", l.font.as_str().into()),
                ("size", l.size.into()),
                ("weight", (l.weight as u32).into()),
                ("line", l.line.into()),
                ("paragraph", opt(l.para)),
                ("indent", opt(l.indent)),
                ("letter", l.letter.into()),
                ("justify", l.justify.into()),
                ("hyphenate", l.hyphenate.into()),
                ("width", l.width.into()),
                ("pages", l.paged.into()),
                ("spread", l.spread.into()),
                ("recolour-pages", l.invert.into()),
            ]),
        ),
        ("day", light_json(&day)),
        ("night", light_json(&night)),
        ("night-on", s.night.into()),
        (
            "night-switch",
            match s.auto_night {
                AutoNight::Off => "off",
                AutoNight::Windows => "windows",
                AutoNight::Hours => "hours",
            }
            .into(),
        ),
        ("night-from", s.hours.0.into()),
        ("night-to", s.hours.1.into()),
        ("keys", Json::Obj(changed)),
        ("words-per-minute", s.wpm.into()),
        ("voice", s.voice.as_ref().map_or(Json::Null, |v| obj([("engine", v.engine.as_str().into()), ("id", v.id.as_str().into()), ("name", v.name.as_str().into())]))),
        ("speech-rate", s.rate.into()),
        ("elevenlabs-model", s.eleven_model.as_str().into()),
        ("animate", s.animate.into()),
        ("window", s.window.map_or(Json::Null, |w| [w.0 as f64, w.1 as f64, w.2 as f64, w.3 as f64, w.4 as u8 as f64].map(Json::Num).to_vec().into())),
    ])
}

impl Store {
    pub fn load(dirs: Dirs) -> Store {
        let settings = settings(&read(&dirs.data.join("settings.json")));
        let mut s = Store { dirs, settings, books: Vec::new() };
        s.reload_books();
        s
    }

    pub fn reload_books(&mut self) {
        self.books = read(&self.dirs.data.join("library.json")).get("books").arr().iter().filter_map(book).collect();
        self.books.sort_by(|a, b| b.opened.total_cmp(&a.opened));
    }

    pub fn save_settings(&self) {
        let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        let _ = write_atomic(&self.dirs.data.join("settings.json"), &settings_json(&self.settings).text());
    }

    /// Write one book back. The file is read again first, because another window may have
    /// saved its own book in the meantime.
    pub fn save_book(&mut self, b: &Book) {
        let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        // Background saves that are still waiting are older than this one.
        DONE.fetch_max(NEXT.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        self.reload_books();
        self.put(b);
        self.write_books();
    }

    fn put(&mut self, b: &Book) {
        self.books.retain(|o| o.id != b.id);
        self.books.insert(0, b.clone());
    }

    /// The same without waiting for the disk, which can take long enough to drop frames
    /// when a virus scanner looks at every file.
    pub fn save_book_soon(&mut self, b: &Book) {
        self.put(b);
        let (b, data, cache) = (b.clone(), self.dirs.data.clone(), self.dirs.cache.clone());
        let order = NEXT.fetch_add(1, Ordering::Relaxed) + 1;
        std::thread::spawn(move || {
            let mut s = Store { dirs: Dirs { data, cache }, settings: Settings::default(), books: Vec::new() };
            let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
            // A newer save got here first.
            if DONE.fetch_max(order, Ordering::Relaxed) > order {
                return;
            }
            s.reload_books();
            s.put(&b);
            s.write_books();
        });
    }

    /// Settings, also without waiting.
    pub fn save_settings_soon(&self) {
        let (p, t) = (self.dirs.data.join("settings.json"), settings_json(&self.settings).text());
        std::thread::spawn(move || {
            let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
            let _ = write_atomic(&p, &t);
        });
    }

    pub fn save_books(&mut self, new: Vec<Book>) {
        let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        self.reload_books();
        for b in new {
            if !self.books.iter().any(|o| o.id == b.id) {
                self.books.push(b);
            }
        }
        self.write_books();
    }

    pub fn remove(&mut self, id: &str) {
        let _one = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        self.reload_books();
        self.books.retain(|o| o.id != id);
        self.write_books();
        let _ = std::fs::remove_file(self.cover_path(id));
    }

    fn write_books(&mut self) {
        self.books.sort_by(|a, b| b.opened.total_cmp(&a.opened));
        let j = obj([("books", self.books.iter().map(book_json).collect::<Vec<_>>().into())]);
        let _ = write_atomic(&self.dirs.data.join("library.json"), &j.text());
    }

    pub fn cover_path(&self, id: &str) -> PathBuf {
        self.dirs.cache.join("covers").join(format!("{id}.jpg"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp(n: &str) -> Dirs {
        let p = std::env::temp_dir().join(format!("quire-test-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        Dirs { data: p.join("d"), cache: p.join("c") }
    }

    #[test]
    fn settings_survive() {
        let mut s = Store::load(temp("settings"));
        assert_eq!(s.settings, Settings::default());
        s.settings.look.font = "Georgia".into();
        s.settings.look.para = Some(0.5);
        s.settings.look.theme = 4;
        s.settings.look.brightness = 0.6;
        s.settings.night = true;
        s.settings.other.warmth = 0.2;
        s.settings.auto_night = AutoNight::Hours;
        s.settings.hours = (22.5, 6.25);
        s.settings.keys.rebind(Action::Listen, Combo { vk: 0x51, ctrl: true, shift: false, alt: false });
        s.settings.voice = Some(Voice { engine: "windows".into(), id: "x".into(), name: "Zira \"US\"".into() });
        s.settings.window = Some((-8, 10, 900, 700, true));
        s.save_settings();
        let dirs = Dirs { data: s.dirs.data.clone(), cache: s.dirs.cache.clone() };
        let mut r = Store::load(dirs).settings;
        r.keys.keys.sort_by_key(|k| k.0.code());
        s.settings.keys.keys.sort_by_key(|k| k.0.code());
        assert_eq!(r, s.settings);
        // A damaged file falls back to defaults instead of failing.
        std::fs::write(s.dirs.data.join("settings.json"), "{ nope").unwrap();
        assert_eq!(Store::load(Dirs { data: s.dirs.data.clone(), cache: s.dirs.cache.clone() }).settings, Settings::default());
        let _ = std::fs::remove_dir_all(s.dirs.data.parent().unwrap());
    }

    #[test]
    fn two_windows_do_not_lose_books() {
        let d = temp("books");
        let mut a = Store::load(Dirs { data: d.data.clone(), cache: d.cache.clone() });
        let mut b = Store::load(Dirs { data: d.data.clone(), cache: d.cache.clone() });
        let mk = |id: &str, t: f64| Book { id: id.into(), title: id.into(), opened: t, pos: 7, marks: vec![Bookmark { pos: 3, text: "hi".into() }], ..Book::default() };
        a.save_book(&mk("one", 1.0));
        b.save_book(&mk("two", 2.0));
        a.reload_books();
        assert_eq!(a.books, [mk("two", 2.0), mk("one", 1.0)]);
        a.remove("two");
        b.reload_books();
        assert_eq!(b.books.len(), 1);
        // Background saves end up on disk in order.
        for pos in 0..20 {
            a.save_book_soon(&Book { pos, ..mk("three", 3.0) });
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
        b.reload_books();
        assert_eq!(b.books.iter().find(|b| b.id == "three").map(|b| b.pos), Some(19));
        let _ = std::fs::remove_dir_all(d.data.parent().unwrap());
    }
}
