//! Drives the page view and the whole app the way a reader would.

use quire::app::*;
use quire::geom::rect;
use quire::gfx::*;
use quire::keys::*;
use quire::look::*;
use quire::store::*;
use quire::view::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn sample(n: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples").join(n)
}

fn gfx() -> Gfx {
    Gfx::new(None, dwrite().unwrap(), (1500, 1100), 1.25).unwrap()
}

fn view(g: &Gfx, n: &str, look: Look, w: f32, h: f32) -> View {
    let d = Arc::new(quire::formats::open(&sample(n), false).unwrap());
    let mut v = View::new(d, look.clone(), g, &look.palette()).unwrap();
    v.set_area(rect(0.0, 0.0, w, h));
    v
}

fn looks() -> Vec<Look> {
    let base = Look { paged: true, ..Look::default() };
    vec![
        base.clone(),
        Look { size: 34.0, justify: true, ..base.clone() },
        Look { size: 12.0, line: 1.1, para: Some(1.5), spread: false, ..base.clone() },
        Look { font: "Verdana".into(), size: 27.0, letter: 0.1, hyphenate: false, indent: Some(3.0), width: 20.0, ..base },
    ]
}

#[test]
fn pages_follow_each_other_without_gaps() {
    let g = gfx();
    for n in ["sample.epub", "sample.docx", "sample.md", "sample.cbz"] {
        for (k, look) in looks().into_iter().enumerate() {
            for (w, h) in [(1200.0, 880.0), (520.0, 400.0)] {
                let what = format!("{n}, look {k}, {w}x{h}");
                let mut v = view(&g, n, look.clone(), w, h);
                let end = At { block: v.doc.blocks.len() as u32, line: 0 };
                // Forward: every page starts exactly where the last one stopped.
                v.goto(0);
                let mut starts = vec![];
                loop {
                    let (a, b) = v.page_range();
                    assert!(b > a, "{what}: empty page at {a:?}");
                    let mut at = a;
                    for f in &v.frags {
                        assert_eq!((f.block, f.l0 as u32), (at.block, at.line), "{what}: lines missing on the page at {a:?}");
                        at = if f.l1 == f.laid.line_count() { At { block: f.block + 1, line: 0 } } else { At { block: f.block, line: f.l1 as u32 } };
                        assert!(f.bottom() <= h + 1.0 || v.frags.len() == 1 || f.l1 - f.l0 == 1, "{what}: text runs off the page at {a:?}");
                    }
                    assert_eq!(at, b, "{what}");
                    starts.push(a);
                    if !v.turn(1) {
                        assert_eq!(b, end, "{what}: stopped early");
                        break;
                    }
                    assert_eq!(v.page_range().0, b, "{what}: skipped after {a:?}");
                    assert!(starts.len() < 2000);
                }
                // Back through the remembered pages gives the same pages.
                while v.turn(-1) {
                    starts.pop();
                    assert_eq!(Some(&v.page_range().0), starts.last(), "{what}");
                }
                assert_eq!(starts.len(), 1, "{what}");
                // Backward from a jump, without any history: no line may be lost either.
                v.goto_end();
                let mut first = v.page_range().0;
                for _ in 0..3000 {
                    if !v.turn(-1) {
                        break;
                    }
                    let (a, b) = v.page_range();
                    assert!(b >= first, "{what}: going back from {first:?} to {a:?} loses lines, page ends at {b:?}");
                    assert!(a < first, "{what}: stuck at {a:?}");
                    first = a;
                }
                assert_eq!(first, At::default(), "{what}");
            }
        }
    }
}

#[test]
fn changing_the_text_keeps_the_place() {
    let g = gfx();
    for paged in [false, true] {
        let mut v = view(&g, "sample.epub", Look { paged, ..Look::default() }, 900.0, 700.0);
        let p = v.doc.len() * 2 / 3;
        v.goto(p);
        v.compose();
        let anchor = v.anchor;
        for size in [12.0, 40.0, 17.0, 60.0, 20.0] {
            for font in ["Georgia", "Verdana", "No such font"] {
                let l = Look { size, font: font.into(), paged, justify: size > 30.0, ..Look::default() };
                v.set_look(&l, &l.palette());
                v.compose();
                assert_eq!(v.anchor, anchor, "the place drifts");
                assert!(v.first_visible() <= anchor && v.last_visible() >= anchor, "{size} {font}: {anchor} is not on screen ({}..{})", v.first_visible(), v.last_visible());
            }
        }
        // So does resizing the window.
        for (w, h) in [(400.0, 300.0), (1800.0, 1200.0), (900.0, 700.0)] {
            v.set_area(rect(0.0, 0.0, w, h));
            v.compose();
            assert!(v.first_visible() <= anchor && v.last_visible() >= anchor);
        }
    }
}

#[test]
fn scrolling_reaches_both_ends_smoothly() {
    let g = gfx();
    for n in ["sample.epub", "sample.cbz", "sample.pdf"] {
        let mut v = view(&g, n, Look::default(), 800.0, 600.0);
        v.goto(0);
        let mut last = 0;
        let mut steps = 0;
        while v.scroll(97.0) {
            assert!(v.anchor >= last, "{n}: scrolling down moved back from {last} to {}", v.anchor);
            last = v.anchor;
            steps += 1;
            assert!(steps < 5000, "{n} never ends");
        }
        assert!(v.at_end(), "{n}");
        assert_eq!(v.progress(), 1.0);
        for _ in 0..steps + 20 {
            v.scroll(-97.0);
        }
        assert!(v.at_start(), "{n} did not return to the start");
        // Many tiny steps add up to one big one.
        v.scroll(300.0);
        let y = v.frags[0].y;
        (0..1000).for_each(|_| _ = v.scroll(0.1));
        assert!((v.frags.iter().find(|f| f.block == 0).map_or(y - 100.0, |f| f.y) - (y - 100.0)).abs() < 1.5, "{n}: slow scrolling drifts");
    }
}

#[test]
fn pointing_at_text_finds_it() {
    let g = gfx();
    for look in [Look::default(), Look { hyphenate: true, justify: true, width: 20.0, ..Look::default() }] {
        let mut v = view(&g, "sample.epub", look, 900.0, 700.0);
        let long: Vec<u16> = "grey cat followed him from the first lamp".encode_utf16().collect();
        let p = v.doc.text.windows(long.len()).position(|w| w == long).unwrap() as u32;
        v.goto(p);
        let (top, bottom) = v.line_y(p).unwrap();
        // Sweep the line: every hit must select the word it points at.
        let mut seen = String::new();
        for x in 0..450 {
            let h = v.hit((x as f32 * 2.0, (top + bottom) / 2.0));
            if h.on_text {
                let (a, z) = v.word_at(h.pos);
                let w = v.doc.string(a, z);
                if !seen.ends_with(&w) {
                    seen += " ";
                    seen += &w;
                }
            }
        }
        assert!(seen.contains("cat"), "{seen}");
        // Hyphens are drawn, never part of the text.
        assert!(!seen.contains('\u{AD}'));
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

#[test]
fn random_input_never_breaks_the_app() {
    let root = std::env::temp_dir().join(format!("quire-monkey-{}", std::process::id()));
    let rounds: usize = std::env::var("QUIRE_MONKEY").ok().and_then(|v| v.parse().ok()).unwrap_or(2500);
    let seed: u64 = std::env::var("QUIRE_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let mut r = Rng(0xD1B5_4A32_D192_ED03 ^ seed.wrapping_mul(0x9E37_79B9));
    let mut a = App::new(gfx(), Store::load(Dirs { data: root.join("d"), cache: root.join("c") }), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    let books = ["sample.epub", "sample.cbz", "sample.pdf", "sample.azw3", "sample.md", "sample.docx"];
    let keys = [0x25u16, 0x26, 0x27, 0x28, 0x21, 0x22, 0x20, 0x24, 0x23, 0x09, 0x0D, 0x1B, 0x08, 0x72, 0x7A, 0xBB, 0xBD, 0xDB, 0xDD, 0x2E, 0xBC, 0xBE];
    let mut log: Vec<String> = Vec::new();
    for i in 0..rounds {
        if a.book.is_none() && a.loading.is_none() && r.next(3) == 0 {
            a.open(sample(books[r.next(books.len())]));
        }
        let (w, h) = a.g.size();
        let at = (r.next(w as usize + 20) as f32 - 10.0, r.next(h as usize + 20) as f32 - 10.0);
        let e = match r.next(12) {
            0..=2 => Ev::Move(at.0, at.1),
            3 | 4 => {
                a.event(Ev::Move(at.0, at.1));
                Ev::Down { clicks: 1 + r.next(3) as u32, shift: r.next(5) == 0 }
            }
            5 | 6 => Ev::Up,
            7 => Ev::Wheel { dy: r.next(400) as f32 - 200.0, dx: 0.0, ctrl: r.next(6) == 0 },
            8 | 9 => {
                let vk = if r.next(2) == 0 { keys[r.next(keys.len())] } else { 0x41 + r.next(26) as u16 };
                Ev::Key(Combo { vk, ctrl: r.next(4) == 0, shift: r.next(6) == 0, alt: r.next(12) == 0 })
            }
            10 => Ev::Char(['a', 'T', ' ', '1', '\u{e9}', '\u{1F600}', '\u{0643}'][r.next(7)]),
            _ => Ev::Context,
        };
        log.push(format!("{i}: {e:?}"));
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            a.event(e);
            if r.next(40) == 0 {
                let s = [1.0, 1.25, 2.0][r.next(3)];
                a.resized(((300.0 + r.next(1300) as f32 * s) as u32, (300.0 + r.next(900) as f32 * s) as u32), s);
            }
            for _ in 0..1 + r.next(3) {
                a.tick(1.0 / 60.0);
                a.frame(1.0 / 60.0);
            }
            assert!(!a.is_lost(), "drawing failed");
            // Requests for the window are not carried out, except what tests can answer.
            for l in std::mem::take(&mut a.later) {
                match l {
                    Later::Paste => a.paste("pasted \u{1F600} text\nwith lines".into()),
                    Later::Menu(_) => a.menu(1 + r.next(4) as u32),
                    _ => {}
                }
            }
            if let Some(b) = &mut a.book {
                b.view.compose();
                assert!(!b.view.frags.is_empty(), "nothing on screen");
                assert!(b.view.anchor <= b.view.doc.len());
                if let Some((x, y)) = a.sel {
                    assert!(x < y && y <= b.view.doc.len(), "selection {x}..{y}");
                }
            }
        }));
        if ok.is_err() {
            panic!("seed {seed} broke after:\n{}", log[log.len().saturating_sub(12)..].join("\n"));
        }
    }
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn position_and_bookmarks_come_back() {
    let root = std::env::temp_dir().join(format!("quire-return-{}", std::process::id()));
    let dirs = || Dirs { data: root.join("d"), cache: root.join("c") };
    let settle = |a: &mut App| {
        for _ in 0..600 {
            a.tick(1.0 / 60.0);
            a.frame(1.0 / 60.0);
            if a.loading.is_none() && !a.moving() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    };
    let mut a = App::new(gfx(), Store::load(dirs()), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    a.open(sample("sample.epub"));
    settle(&mut a);
    a.chapter(1);
    a.chapter(1);
    settle(&mut a);
    a.turn(1);
    settle(&mut a);
    a.bookmark();
    let (at, done) = (a.book.as_ref().unwrap().view.anchor, a.book.as_mut().unwrap().view.progress());
    assert!(at > 1000);
    a.look(|l| l.theme = 5);
    a.close_book();
    assert!(a.store.cover_path(&a.store.books[0].id).exists());

    // The same file under another name, in a new session.
    let moved = root.join("moved book.epub");
    std::fs::copy(sample("sample.epub"), &moved).unwrap();
    let mut b = App::new(gfx(), Store::load(dirs()), Arc::new(|| {})).unwrap();
    b.speech.sandbox = true;
    assert_eq!(b.store.settings.look.theme, 5);
    assert!((b.store.books[0].done - done).abs() < 0.01);
    b.open(moved.clone());
    settle(&mut b);
    let s = b.book.as_ref().unwrap();
    assert_eq!(s.view.anchor, at);
    assert_eq!(s.rec.marks.len(), 1);
    assert_eq!(s.rec.marks[0].pos, at);
    assert_eq!(b.store.books.len(), 1, "a renamed book is still the same book");
    drop(b);
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn wheel_and_keys_move_the_right_way() {
    let root = std::env::temp_dir().join(format!("quire-wheel-{}", std::process::id()));
    let mut a = App::new(gfx(), Store::load(Dirs { data: root.join("d"), cache: root.join("c") }), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    let run = |a: &mut App| {
        for _ in 0..90 {
            a.tick(1.0 / 60.0);
            a.frame(1.0 / 60.0);
        }
    };
    a.open(sample("sample.epub"));
    while a.loading.is_some() {
        run(&mut a);
    }
    let top = |a: &App| a.book.as_ref().unwrap().view.anchor;
    let down = Ev::Wheel { dy: -120.0, dx: 0.0, ctrl: false };
    let up = Ev::Wheel { dy: 120.0, dx: 0.0, ctrl: false };
    a.event(Ev::Move(500.0, 400.0));
    for _ in 0..12 {
        a.event(down);
    }
    run(&mut a);
    let p = top(&a);
    assert!(p > 0, "wheel down moves forward");
    for _ in 0..12 {
        a.event(up);
    }
    run(&mut a);
    assert_eq!(top(&a), 0, "wheel up moves back");
    // Lists follow the same direction.
    a.act(Action::Settings);
    run(&mut a);
    let list = quire::ui::id(("panel-body", "Settings"));
    a.event(Ev::Move(1100.0, 500.0));
    for _ in 0..3 {
        a.event(down);
    }
    run(&mut a);
    let s = a.ui.scrolls[&list];
    assert!(s > 100.0, "the list moved to {s}");
    a.event(up);
    run(&mut a);
    assert!(a.ui.scrolls[&list] < s);
    assert_eq!(top(&a), 0, "the page stays put meanwhile");
    // Keys.
    a.escape();
    let key = |vk| Ev::Key(Combo { vk, ctrl: false, shift: false, alt: false });
    a.event(key(0x22));
    run(&mut a);
    assert!(top(&a) > 0);
    a.event(key(0x24));
    run(&mut a);
    assert_eq!(top(&a), 0);
    a.event(Ev::Key(Combo { vk: 0x27, ctrl: true, shift: false, alt: false }));
    run(&mut a);
    let two = a.book.as_ref().unwrap().view.doc.toc[1].pos;
    assert_eq!(top(&a), two, "next chapter");
    a.event(key(0x08));
    run(&mut a);
    assert_eq!(top(&a), 0, "back");
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn day_and_night_keep_their_own_settings() {
    let root = std::env::temp_dir().join(format!("quire-night-{}", std::process::id()));
    let dirs = || Dirs { data: root.join("d"), cache: root.join("c") };
    let mut a = App::new(gfx(), Store::load(dirs()), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    let press = |a: &mut App, vk| {
        a.event(Ev::Key(Combo { vk, ctrl: false, shift: false, alt: false }));
        a.tick(0.02);
        a.frame(0.02);
    };
    // Works in the library, before any book is open.
    a.tick(0.02);
    assert!(!a.store.settings.night && !a.pal.dark);
    a.look(|l| (l.theme, l.brightness) = (2, 0.9));
    press(&mut a, b'D' as u16);
    assert!(a.store.settings.night && a.pal.dark, "D switches to night");
    a.look(|l| (l.theme, l.brightness, l.warmth, l.size) = (6, 0.5, 0.8, 27.0));
    press(&mut a, b'D' as u16);
    let l = &a.store.settings.look;
    assert_eq!((l.theme, l.brightness, l.warmth, l.size), (2, 0.9, 0.0, 27.0), "day comes back, the text size is shared");
    // Both survive a restart, in either state.
    press(&mut a, b'D' as u16);
    a.save_now();
    let b = Store::load(dirs()).settings;
    assert_eq!((b.night, b.look.theme, b.look.brightness, b.other.theme), (true, 6, 0.5, 2));

    // Following Windows: it switches when Windows does, and a choice by hand is kept.
    a.store.settings.auto_night = AutoNight::Windows;
    a.windows_dark = false;
    a.tick(0.02);
    assert!(a.store.settings.night, "Windows did not change, so neither does this");
    a.windows_dark = true;
    a.tick(0.02);
    press(&mut a, b'D' as u16);
    a.tick(0.02);
    assert!(!a.store.settings.night, "the choice made by hand was overruled");
    a.windows_dark = false;
    a.tick(0.02);
    a.windows_dark = true;
    a.tick(0.02);
    assert!(a.store.settings.night);

    // A choice made by hand is still there after a restart.
    press(&mut a, b'D' as u16);
    a.save_now();
    drop(a);
    let mut a = App::new(gfx(), Store::load(dirs()), Arc::new(|| {})).unwrap();
    a.windows_dark = true;
    a.tick(0.02);
    assert!(!a.store.settings.night, "restarting undid the choice");
    // By time, yesterday's choice has run out.
    a.store.settings.hours = (0.0, 23.99);
    a.set_auto_night(AutoNight::Hours);
    assert!(a.store.settings.night);
    press(&mut a, b'D' as u16);
    a.tick(0.02);
    assert!(!a.store.settings.night);
    a.store.settings.chosen -= 86400.0;
    a.tick(0.02);
    assert!(a.store.settings.night, "a day later it did not switch");
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_pace_is_learned_from_ordinary_reading() {
    let root = std::env::temp_dir().join(format!("quire-steps-{}", std::process::id()));
    let dirs = || Dirs { data: root.join("d"), cache: root.join("c") };
    let mut a = App::new(gfx(), Store::load(dirs()), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    let run = |a: &mut App, secs: f32| {
        for _ in 0..(secs * 20.0).round() as u32 {
            a.tick(0.05);
            a.frame(0.05);
        }
    };
    let key = |vk: u16| Ev::Key(Combo { vk, ctrl: false, shift: false, alt: false });
    let place = |a: &mut App| {
        let v = &mut a.book.as_mut().unwrap().view;
        v.compose();
        (v.first_visible(), v.frags[0].block, v.frags[0].y)
    };
    let shown = |a: &mut App| {
        let v = &mut a.book.as_mut().unwrap().view;
        v.compose();
        (v.last_visible() - v.first_visible()) as f32
    };
    a.open(sample("sample.epub"));
    while a.loading.is_some() {
        run(&mut a, 0.1);
    }
    a.look(|l| l.size = 30.0);
    a.store.settings.steps = true;

    // Auto-scroll works before anything is known, and does not count as reading.
    a.event(key(b'A' as u16));
    let guess = a.store.settings.step_secs.expect("a pace to begin with");
    run(&mut a, guess * 1.5);
    a.event(key(b'A' as u16));
    assert!(a.auto.is_none() && a.store.settings.learning && a.offer.is_none());
    a.event(key(0x24));
    run(&mut a, 2.0);

    // Read by hand at 24 characters a second, down to the last line before moving on with
    // page down, the wheel or one block. The program sleeps while nothing happens.
    let cps = 24.0;
    let mut spent = 0.0;
    let mut came = shown(&mut a);
    for i in 0..60 {
        let secs = (came / cps).max(1.5);
        run(&mut a, 1.5);
        if a.offer.is_some() {
            break;
        }
        a.pace.clock += (secs - 1.5) as f64;
        spent += secs;
        assert!(a.auto.is_none(), "it began to scroll before it was asked to");
        let end = a.book.as_ref().unwrap().view.last_visible();
        match i % 3 {
            0 => a.event(key(0x22)),
            1 => {
                a.event(Ev::Move(700.0, 400.0));
                a.event(Ev::Wheel { dy: -240.0, dx: 0.0, ctrl: false });
            }
            _ => a.event(key(b'S' as u16)),
        }
        run(&mut a, 0.6);
        came = (a.book.as_ref().unwrap().view.last_visible() - end) as f32;
        assert!(!a.book.as_mut().unwrap().view.at_end(), "the sample is too short");
    }
    assert!(a.offer.is_some(), "nothing learned in {spent:.0} s");
    assert!((80.0..420.0).contains(&spent), "took {spent:.0} s");
    let s = a.store.settings.clone();
    assert!(!s.learning && (s.wpm / (cps * 10.0) - 1.0).abs() < 0.15, "{} words a minute", s.wpm);

    // The reader is told, and accepts. One step takes as long as reading it does.
    let place_of = |a: &App| (a.g.size().0 / 2.0 + 250.0 - 5.0 - 34.0 - 4.0 - 46.0, a.g.size().1 - 24.0);
    let (x, y) = place_of(&a);
    let before = place(&mut a);
    a.event(Ev::Move(x, y));
    a.frame(0.05);
    a.event(Ev::Down { clicks: 1, shift: false });
    a.event(Ev::Up);
    assert!(a.auto.is_some() && a.offer.is_none(), "the button does not start auto-scroll");
    assert_eq!(place(&mut a), before, "the click went through to the page");
    let pace = s.step_secs.unwrap();
    run(&mut a, 0.1);
    let want = shown(&mut a) / 2.0 / cps;
    assert!((pace / want - 1.0).abs() < 0.45, "{pace} s for a block that takes {want} s");

    // It goes on alone: still for the whole wait, then one jump, no gliding.
    a.event(key(0x24));
    a.auto.as_mut().unwrap().left = pace;
    for _ in 0..3 {
        let before = place(&mut a);
        run(&mut a, pace - 0.4);
        assert_eq!(place(&mut a), before, "it moved before its time");
        run(&mut a, 0.6);
        let after = place(&mut a);
        assert!(after.0 > before.0, "it did not move on");
        run(&mut a, 0.3);
        assert_eq!(place(&mut a), after, "it kept sliding");
        a.auto.as_mut().unwrap().left = pace;
    }
    // Pausing holds.
    a.event(key(0x20));
    let held = place(&mut a);
    run(&mut a, 20.0);
    assert_eq!(place(&mut a), held);
    a.event(key(0x20));
    // From here on the pace belongs to the reader: the keys and the slider change it, and
    // more reading does not. That survives a restart.
    a.event(key(0xBB));
    assert!(a.store.settings.step_secs.unwrap() < pace);
    a.set_pace(2.0);
    a.save_now();
    let b = Store::load(dirs()).settings;
    assert_eq!((b.step_secs, b.learning), (Some(2.0), false));
    // It stops at the end of the book.
    run(&mut a, 600.0);
    assert!(a.auto.is_none() && a.book.as_mut().unwrap().view.at_end());
    // Asking for it learns again.
    a.learn_pace();
    assert!(a.store.settings.learning && a.auto.is_none());
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn learning_the_pace_wakes_nothing_and_ignores_pictures() {
    let root = std::env::temp_dir().join(format!("quire-pace-{}", std::process::id()));
    let mut a = App::new(gfx(), Store::load(Dirs { data: root.join("d"), cache: root.join("c") }), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    a.store.settings.auto_night = AutoNight::Off;
    for n in ["sample.epub", "sample.cbz"] {
        a.open(sample(n));
        for _ in 0..2000 {
            a.tick(0.05);
            a.frame(0.05);
            if a.loading.is_none() && !a.pics.busy() && !a.moving() && a.sleep_ms() == u32::MAX {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!((a.moving(), a.sleep_ms()), (false, u32::MAX), "{n}: busy while the reader reads");
    }
    for _ in 0..60 {
        a.act(Action::PrevPage);
        a.act(Action::Start);
        for _ in 0..4 {
            a.act(Action::NextPage);
            for _ in 0..30 {
                a.tick(0.05);
                a.frame(0.05);
            }
            a.pace.clock += 30.0;
        }
    }
    assert!(a.store.settings.learning && a.offer.is_none(), "learned a reading speed from pictures");
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_full_step_never_skips_or_cuts_a_line() {
    let g = gfx();
    for amount in AMOUNTS {
        let mut v = view(&g, "sample.epub", Look::default(), 700.0, 610.0);
        v.goto(0);
        v.compose();
        let mut seen = v.last_visible();
        let mut n = 0;
        while let Some(fresh) = v.step(amount) {
            v.compose();
            let next = v.doc.blocks.iter().find(|b| b.end > seen).map(|b| seen.max(b.start));
            assert_eq!(Some(fresh), next, "{amount:?}: the mark is not on the first new line");
            assert!(v.first_visible() <= fresh, "{amount:?} skipped from {fresh} to {}", v.first_visible());
            // No line is cut by the top edge, except inside a tall picture or at the end.
            let y = v.area.y;
            let cut = v.frags.iter().filter(|f| v.doc.blocks[f.block as usize].kind != quire::doc::Kind::Image).any(|f| {
                let o = f.y - f.laid.lines[f.l0] - y;
                (f.l0..f.l1).any(|l| o + f.laid.lines[l] < -2.0 && o + f.laid.lines[l + 1] > 4.0)
            });
            assert!(!cut || v.at_end(), "{amount:?}: a line is cut at the top after {n} steps");
            seen = v.last_visible();
            n += 1;
            assert!(n < 3000);
        }
        assert!(v.at_end() && n > 3, "{amount:?} took {n} steps");
    }
}

/// An app with a book open, and a way to let time pass.
fn opened(name: &str, book: &str) -> (App, PathBuf) {
    let root = std::env::temp_dir().join(format!("quire-{name}-{}", std::process::id()));
    let mut a = App::new(gfx(), Store::load(Dirs { data: root.join("d"), cache: root.join("c") }), Arc::new(|| {})).unwrap();
    a.speech.sandbox = true;
    a.store.settings.auto_night = AutoNight::Off;
    a.open(sample(book));
    while a.loading.is_some() {
        pass(&mut a, 0.1);
    }
    (a, root)
}

fn pass(a: &mut App, secs: f32) {
    for _ in 0..(secs * 20.0).round() as u32 {
        a.tick(0.05);
        a.frame(0.05);
    }
}

fn click(a: &mut App, x: f32, y: f32) {
    a.event(Ev::Move(x, y));
    pass(a, 0.1);
    a.event(Ev::Down { clicks: 1, shift: false });
    a.event(Ev::Up);
}

fn place(a: &mut App) -> (u32, u32) {
    let v = &mut a.book.as_mut().unwrap().view;
    v.compose();
    (v.first_visible(), v.last_visible())
}

#[test]
fn a_click_lands_on_one_thing_only() {
    let (mut a, root) = opened("click", "sample.epub");
    a.store.settings.learning = false;
    a.store.settings.step_secs = Some(100.0);
    a.chapter(1);
    for (full, steps) in [(true, true), (true, false), (false, true), (false, false)] {
        a.full = full;
        a.store.settings.steps = steps;
        let (w, h) = a.g.size();
        // The lower row of the auto-scroll controls: how much, how fast, learn the pace.
        for x in (0..27).map(|i| w / 2.0 - 265.0 + i as f32 * 20.0) {
            for y in [h - 48.0, h - 40.0, h - 32.0, h - 24.0] {
                if a.auto.is_none() {
                    a.act(Action::AutoScroll);
                }
                // Gliding moves the book by itself.
                a.auto.as_mut().unwrap().paused = true;
                pass(&mut a, 0.1);
                let before = place(&mut a).0;
                click(&mut a, x, y);
                assert_eq!(place(&mut a).0, before, "full screen {full}, steps {steps}: a click on the controls at {x}, {y} moved the book");
            }
        }
        a.auto = None;
    }
    // A message over the page keeps its clicks as well.
    a.look(|l| l.paged = true);
    for full in [true, false] {
        a.full = full;
        a.notice = Some("Something the reader has to know, in a few words".into());
        pass(&mut a, 0.1);
        let (w, h) = a.g.size();
        let before = place(&mut a).0;
        for x in [-240.0, -100.0, 100.0, 180.0] {
            click(&mut a, w / 2.0 + x, h - 44.0);
        }
        assert!(a.notice.is_some() && place(&mut a).0 == before, "a click on a message turned the page");
    }
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_chapters_slide_out_at_the_left_edge() {
    let (mut a, root) = opened("edge", "sample.epub");
    a.store.settings.learning = false;
    for full in [true, false] {
        a.full = full;
        a.event(Ev::Move(700.0, 400.0));
        pass(&mut a, 1.0);
        let area = a.page_area();
        // Passing over the edge does nothing. Resting there brings the list out.
        a.event(Ev::Move(6.0, 400.0));
        pass(&mut a, 0.2);
        assert!(!a.peek.open);
        a.event(Ev::Move(700.0, 400.0));
        pass(&mut a, 1.0);
        assert!(!a.peek.open, "it came out after the mouse had gone");
        a.event(Ev::Move(6.0, 400.0));
        pass(&mut a, 0.1);
        let mut waited = 0.1;
        while !a.peek.open && waited < 1.0 {
            assert!(!a.moving(), "drawing while only waiting");
            let t = a.sleep_ms() as f32 / 1000.0;
            a.tick(t);
            waited += t;
        }
        assert!(a.peek.open && (0.25..0.4).contains(&waited), "{waited} s at the edge");
        pass(&mut a, 3.0);
        assert_eq!(a.page_area(), area, "the text moved over");
        assert_eq!((a.moving(), a.sleep_ms()), (false, u32::MAX), "busy while the list is out");

        // Choosing a chapter goes there. The list stays until the mouse leaves it.
        let toc: Vec<u32> = a.book.as_ref().unwrap().view.doc.toc.iter().map(|t| t.pos).collect();
        let top = if full { 0.0 } else { TOP } + 10.0;
        for i in [1, 2, 0] {
            click(&mut a, 100.0, top + 34.0 * i as f32 + 17.0);
            assert_eq!(a.book.as_ref().unwrap().view.anchor, toc[i], "chapter {i}");
            pass(&mut a, 1.0);
            assert!(a.peek.open);
        }
        // The line under the chapters drags through the book.
        let h = a.g.size().1;
        click(&mut a, 160.0, h - PLACE + 18.0);
        let done = a.book.as_mut().unwrap().view.progress();
        assert!((done - 0.5).abs() < 0.05, "{done}");

        a.event(Ev::Move(500.0, 400.0));
        pass(&mut a, 0.2);
        assert!(a.peek.open, "it left too soon");
        pass(&mut a, 0.2);
        assert!(!a.peek.open, "it stayed after the mouse had gone");
        // Once gone it takes no clicks.
        pass(&mut a, 1.0);
        let before = place(&mut a).0;
        click(&mut a, 100.0, top + 34.0 * 2.0 + 17.0);
        assert_eq!(place(&mut a).0, before);

        // Scrolling or clicking at the edge is reading, not asking for the list.
        a.event(Ev::Move(6.0, 400.0));
        a.event(Ev::Wheel { dy: -40.0, dx: 0.0, ctrl: false });
        pass(&mut a, 2.0);
        assert!(!a.peek.open);
        a.event(Ev::Move(700.0, 400.0));
        pass(&mut a, 0.1);
        a.event(Ev::Move(6.0, 400.0));
        pass(&mut a, 0.7);
        assert!(a.peek.open);
        // Escape sends it away, and it does not come straight back.
        a.event(Ev::Key(Combo { vk: 0x1B, ctrl: false, shift: false, alt: false }));
        pass(&mut a, 2.0);
        assert!(!a.peek.open && a.full == full);
    }
    // Choosing a chapter gives the whole wait to the first block there.
    a.store.settings.steps = true;
    a.store.settings.step_secs = Some(10.0);
    a.act(Action::AutoScroll);
    pass(&mut a, 9.0);
    a.chapter(1);
    let at = place(&mut a).0;
    pass(&mut a, 9.0);
    assert_eq!(place(&mut a).0, at, "it moved on before the new chapter was read");
    pass(&mut a, 2.0);
    assert!(place(&mut a).0 > at);
    drop(a);
    let _ = std::fs::remove_dir_all(root);
}
