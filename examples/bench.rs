//! Measures the costs a reader feels. Usage: bench FILE [FILE ...]
use quire::{app::*, gfx::*, store::*};
use std::sync::Arc;
use std::time::Instant;

fn stats(mut v: Vec<f64>) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[v.len() * 99 / 100], v[v.len() - 1])
}

fn main() {
    let dir = std::env::temp_dir().join(format!("quire-bench-{}", std::process::id()));
    println!("{:<18} {:>8} {:>8} {:>8} {:>8} | scroll {:>6} {:>6} {:>6} | {:>6} {:>7} {:>7}", "ms", "parse", "open", "reflow", "jump", "median", "p99", "max", "idle", "search", "doc KB");
    for f in std::env::args().skip(1) {
        let name = std::path::Path::new(&f).file_name().unwrap().to_string_lossy().into_owned();
        let parse = stats(
            (0..7)
                .map(|_| {
                    let t = Instant::now();
                    std::hint::black_box(quire::formats::open(f.as_ref(), false).unwrap());
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect(),
        )
        .0;
        let store = Store::load(Dirs { data: dir.join("d"), cache: dir.join("c") });
        let g = Gfx::new(None, dwrite().unwrap(), (2880, 1800), 2.0).unwrap();
        let mut a = App::new(g, store, Arc::new(|| {})).unwrap();
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        let frame = |a: &mut App| {
            let t = Instant::now();
            a.tick(1.0 / 120.0);
            a.frame(1.0 / 120.0);
            ms(t)
        };
        let l = load(f.as_ref(), &dir, false).unwrap();
        let kb = l.doc.text.len() * 2 + l.doc.blocks.len() * 24 + l.doc.spans.len() * 16;
        let len = l.doc.len();
        let t = Instant::now();
        a.loaded(Ok(l));
        frame(&mut a);
        let open = ms(t);
        let jump = stats(
            (1..20)
                .map(|i| {
                    a.jump(len / 20 * i);
                    frame(&mut a)
                })
                .collect(),
        )
        .0;
        a.jump(len / 2);
        frame(&mut a);
        let reflow = stats(
            (0..12)
                .map(|i| {
                    let t = Instant::now();
                    a.look(|l| l.size = 18.0 + (i % 4) as f32);
                    frame(&mut a);
                    ms(t)
                })
                .collect(),
        )
        .0;
        for _ in 0..30 {
            frame(&mut a);
        }
        let idle = stats((0..50).map(|_| frame(&mut a)).collect()).0;
        let mut v = Vec::new();
        for _ in 0..12 {
            a.event(Ev::Wheel { dy: -600.0, dx: 0.0, ctrl: false });
            for _ in 0..50 {
                v.push(frame(&mut a));
            }
        }
        let (m, p, x) = stats(v);
        a.find.query = "the queen of".into();
        let t = Instant::now();
        a.search();
        let search = ms(t);
        println!("{name:<18} {parse:>8.2} {open:>8.2} {reflow:>8.2} {jump:>8.2} |        {m:>6.2} {p:>6.2} {x:>6.2} | {idle:>6.2} {search:>7.2} {:>7}", kb / 1024);
    }
    let _ = std::fs::remove_dir_all(dir);
    quire::shell::quit()
}
