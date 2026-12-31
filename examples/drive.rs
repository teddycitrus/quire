//! Drives the whole app without a window, from a script on standard input.
//! Commands: open F | wait | move X Y | click X Y | dbl X Y | drag X Y X2 Y2 | wheel N |
//! right X Y | key [ctrl+][shift+][alt+]NAME | type TEXT | run SECONDS | size W H [SCALE] |
//! shot FILE | state | drop F;F | film DIR | glide X Y SECONDS
//! After film, every third frame is saved, with the pointer's place in pointer.txt.
use quire::{app::*, gfx::*, keys::Combo, store::*};
use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::Duration;

fn combo(s: &str) -> Combo {
    let mut k = Combo { vk: 0, ctrl: false, shift: false, alt: false };
    for p in s.split('+') {
        match p {
            "ctrl" => k.ctrl = true,
            "shift" => k.shift = true,
            "alt" => k.alt = true,
            "left" => k.vk = 0x25,
            "up" => k.vk = 0x26,
            "right" => k.vk = 0x27,
            "down" => k.vk = 0x28,
            "space" => k.vk = 0x20,
            "esc" => k.vk = 0x1B,
            "enter" => k.vk = 0x0D,
            "tab" => k.vk = 0x09,
            "back" => k.vk = 0x08,
            "home" => k.vk = 0x24,
            "end" => k.vk = 0x23,
            "pgdn" => k.vk = 0x22,
            "pgup" => k.vk = 0x21,
            "plus" => k.vk = 0xBB,
            "minus" => k.vk = 0xBD,
            f if f.starts_with('f') && f.len() > 1 => k.vk = 0x6F + f[1..].parse::<u16>().unwrap(),
            c => k.vk = c.to_ascii_uppercase().as_bytes()[0] as u16,
        }
    }
    k
}

struct Film {
    dir: String,
    log: std::fs::File,
    n: usize,
    click: bool,
}

fn main() {
    let data = std::env::args().nth(1).map(std::path::PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join(format!("quire-drive-{}", std::process::id())));
    let store = Store::load(Dirs { data: data.join("d"), cache: data.join("c") });
    let g = Gfx::new(None, dwrite().unwrap(), (1740, 1200), 1.5).unwrap();
    let mut a = App::new(g, store, Arc::new(|| {})).unwrap();
    let film: RefCell<Option<Film>> = RefCell::new(None);
    let at = Cell::new((0.0f32, 0.0f32));
    let step = |a: &mut App| {
        a.tick(1.0 / 60.0);
        a.frame(1.0 / 60.0);
        assert!(!a.is_lost());
    };
    let frame = |a: &mut App| {
        step(a);
        if let Some(f) = &mut *film.borrow_mut() {
            if f.n % 3 == 0 {
                a.g.save_png(&format!("{}/{:04}.png", f.dir, f.n / 3)).unwrap();
                writeln!(f.log, "{} {} {}", at.get().0, at.get().1, std::mem::take(&mut f.click) as u8).unwrap();
            }
            f.n += 1;
        }
    };
    let settle = |a: &mut App| {
        // On film, waiting is up to the script, and loading is not shown.
        if film.borrow().is_some() {
            while a.loading.is_some() || a.importing || a.pics.busy() {
                step(a);
                std::thread::sleep(Duration::from_millis(5));
            }
            return;
        }
        for _ in 0..400 {
            frame(a);
            if !a.moving() && a.loading.is_none() && !a.importing && !a.pics.busy() {
                break;
            }
            if a.loading.is_some() || a.importing || a.pics.busy() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        frame(a);
    };
    for l in std::io::stdin().lock().lines() {
        let l = l.unwrap();
        let l = l.trim();
        let (c, r) = l.split_once(' ').unwrap_or((l, ""));
        let n: Vec<f32> = r.split_whitespace().filter_map(|v| v.parse().ok()).collect();
        match c {
            "" | "#" => {}
            "open" => {
                a.open(r.into());
                settle(&mut a);
            }
            "drop" => {
                a.drop_files(r.split(';').map(Into::into).collect());
                settle(&mut a);
            }
            "wait" => settle(&mut a),
            "size" => {
                let s = n.get(2).copied().unwrap_or(1.5);
                a.resized(((n[0] * s) as u32, (n[1] * s) as u32), s);
                settle(&mut a);
            }
            "move" => {
                at.set((n[0], n[1]));
                a.event(Ev::Move(n[0], n[1]));
                settle(&mut a);
            }
            "film" => {
                std::fs::create_dir_all(r).unwrap();
                *film.borrow_mut() = Some(Film { dir: r.into(), log: std::fs::File::create(format!("{r}/pointer.txt")).unwrap(), n: 0, click: false });
            }
            "glide" => {
                let (from, frames) = (at.get(), (n[2] * 60.0) as u32);
                for i in 1..=frames {
                    let t = i as f32 / frames as f32;
                    let t = t * t * (3.0 - 2.0 * t);
                    at.set((from.0 + (n[0] - from.0) * t, from.1 + (n[1] - from.1) * t));
                    a.event(Ev::Move(at.get().0, at.get().1));
                    frame(&mut a);
                }
            }
            "click" | "dbl" => {
                at.set((n[0], n[1]));
                if let Some(f) = &mut *film.borrow_mut() {
                    f.click = true;
                }
                a.event(Ev::Move(n[0], n[1]));
                for k in 1..=if c == "dbl" { 2 } else { 1 } {
                    a.event(Ev::Down { clicks: k, shift: false });
                    a.event(Ev::Up);
                }
                settle(&mut a);
            }
            "right" => {
                a.event(Ev::Move(n[0], n[1]));
                a.event(Ev::Context);
            }
            "drag" => {
                a.event(Ev::Move(n[0], n[1]));
                a.event(Ev::Down { clicks: 1, shift: false });
                for i in 1..=8 {
                    let t = i as f32 / 8.0;
                    a.event(Ev::Move(n[0] + (n[2] - n[0]) * t, n[1] + (n[3] - n[1]) * t));
                    frame(&mut a);
                }
                a.event(Ev::Up);
                settle(&mut a);
            }
            "wheel" => {
                a.event(Ev::Wheel { dy: -n[0], dx: 0.0, ctrl: false });
                settle(&mut a);
            }
            "key" => {
                a.event(Ev::Key(combo(r)));
                settle(&mut a);
            }
            "type" => {
                r.chars().for_each(|c| a.event(Ev::Char(c)));
                settle(&mut a);
            }
            "run" => {
                for _ in 0..(n[0] * 60.0) as u32 {
                    frame(&mut a);
                }
            }
            "real" => {
                let t = std::time::Instant::now();
                while t.elapsed().as_secs_f32() < n[0] {
                    frame(&mut a);
                    std::thread::sleep(Duration::from_millis(14));
                }
            }
            "speech" => println!(
                "active {} waiting {} voice {:?} sentence {:?} word {:?} error {:?}",
                a.speech.active(),
                a.speech.waiting(),
                a.speech.voice().map(|v| v.name.clone()),
                a.speech.sentence(),
                a.speech.word(),
                a.speech.error
            ),
            "shot" => {
                frame(&mut a);
                a.g.save_png(r).unwrap();
            }
            "state" => {
                let later = std::mem::take(&mut a.later);
                match &mut a.book {
                    Some(b) => {
                        let done = b.view.progress();
                        println!(
                            "anchor {} last {} done {:.3} sel {:?} hits {} at {:?} side {:?} panel {:?} auto {} later {:?} notice {:?}",
                            b.view.anchor,
                            b.view.last_visible(),
                            done,
                            a.sel,
                            a.find.hits.len(),
                            a.find.at,
                            a.side,
                            a.panel,
                            a.auto.is_some(),
                            later,
                            a.notice
                        )
                    }
                    None => println!("library {} notice {:?} panel {:?} later {later:?}", a.store.books.len(), a.notice, a.panel),
                }
            }
            _ => panic!("unknown command {c}"),
        }
    }
    quire::shell::quit()
}
