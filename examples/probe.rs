//! Prints what the parser made of a book. Usage: probe FILE [first block] [count]
use quire::doc::*;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let t = Instant::now();
    let d = match quire::formats::open(a[1].as_ref(), std::env::var("AS_TEXT").is_ok()) {
        Ok(d) => d,
        Err(e) => return println!("ERROR {e} ({e:?})"),
    };
    let e = t.elapsed();
    let mem = d.text.len() * 2 + d.blocks.len() * size_of::<Block>() + d.spans.len() * size_of::<Span>();
    println!(
        "{} | {} | {} | {:?} | {} chars {} blocks {} spans {} links ({} dead) {} toc {} images {} tables cover {:?} indented {} | {} KB",
        d.format,
        d.title,
        d.author,
        e,
        d.text.len(),
        d.blocks.len(),
        d.spans.len(),
        d.links.len(),
        d.links.iter().filter(|l| **l == Link::Dead).count(),
        d.toc.len(),
        d.images,
        d.tables.len(),
        d.cover,
        d.indented,
        mem / 1024
    );
    if a.len() > 2 {
        let from: usize = a[2].parse().unwrap();
        let n: usize = a.get(3).map_or(20, |v| v.parse().unwrap());
        for t in d.toc.iter().take(if from == 0 { 12 } else { 0 }) {
            println!("  toc {}{} @{}", "  ".repeat(t.depth as usize), t.title, t.pos);
        }
        for (i, b) in d.blocks.iter().enumerate().skip(from).take(n) {
            let s: String = d.string(b.start, b.end).chars().take(std::env::var("FULL").map_or(90, |_| 100000)).collect();
            println!("{i:5} {:?} al={:?} lv={} ind={} gap={} sc={} fl={} sp={} {:?}", b.kind, b.align, b.level, b.indent as i32, b.gap, b.scale, b.flags, d.spans_of(i).len(), s);
        }
    }
}
