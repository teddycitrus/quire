//! Renders part of a book to a PNG. Usage: shot FILE OUT.png [key=value ...]
use quire::{geom::*, gfx::*, look::*, pics::Pics, view::*};
use std::{sync::Arc, time::Instant};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let doc = Arc::new(quire::formats::open(a[1].as_ref(), std::env::var("AS_TEXT").is_ok()).expect("open"));
    let mut look = Look::default();
    let (mut w, mut h, mut scale, mut pos, mut turns) = (1000u32, 800u32, 1.5f32, 0u32, 0i32);
    for kv in &a[3..] {
        let (k, v) = kv.split_once('=').unwrap();
        let f = || v.parse::<f32>().unwrap();
        match k {
            "w" => w = f() as u32,
            "h" => h = f() as u32,
            "scale" => scale = f(),
            "pos" => pos = f() as u32,
            "toc" => pos = doc.toc[f() as usize].pos,
            "turn" => turns = f() as i32,
            "font" => look.font = v.into(),
            "size" => look.size = f(),
            "line" => look.line = f(),
            "theme" => look.theme = f() as usize,
            "paged" => look.paged = v == "1",
            "justify" => look.justify = v == "1",
            "width" => look.width = f(),
            "para" => look.para = Some(f()),
            "indent" => look.indent = Some(f()),
            "letter" => look.letter = f(),
            "zoom" => look.zoom = f(),
            _ => panic!("{k}"),
        }
    }
    let pal = look.palette();
    let t = Instant::now();
    let g = Gfx::new(None, dwrite().unwrap(), ((w as f32 * scale) as u32, (h as f32 * scale) as u32), scale).unwrap();
    let e1 = t.elapsed();
    let mut pics = Pics::new(|| {});
    let mut v = View::new(doc.clone(), look, &g, &pal).unwrap();
    v.set_area(rect(0.0, 0.0, w as f32, h as f32));
    v.goto(pos);
    for _ in 0..turns.abs() {
        v.turn(turns.signum());
    }
    let mut times = vec![];
    for _ in 0..60 {
        let t = Instant::now();
        pics.poll(&g);
        g.begin(pal.page);
        v.draw(&g, &pal, &mut pics, &Marks::default(), false);
        assert!(g.end());
        times.push(t.elapsed().as_secs_f32() * 1000.0);
        if pics.busy() {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    println!("gfx {e1:?}, first draw {:.2} ms, later {:.2} ms, visible {}..{}", times[0], times[59], v.first_visible(), v.last_visible());
    g.save_png(&a[2]).unwrap();
}
