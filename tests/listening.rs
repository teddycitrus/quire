//! Reads a book aloud, silently, with a voice that comes with Windows. Skipped on machines
//! without a voice or a sound device, such as build servers.

use quire::speech::*;
use quire::store::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn reading_aloud() {
    // SAFETY: set before any other thread of this test exists.
    unsafe { std::env::set_var("QUIRE_MUTE", "1") };
    let root = std::env::temp_dir().join(format!("quire-listen-{}", std::process::id()));
    let store = Store::load(Dirs { data: root.join("d"), cache: root.join("c") });
    let mut set = store.settings.clone();
    let mut s = Speech::new(&store, Arc::new(|| {}));
    let d = Arc::new(quire::formats::open(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/samples/sample.epub")), false).unwrap());
    let Some(v) = std::thread::spawn(|| {
        unsafe {
            let _ = ::windows::Win32::System::Com::CoInitializeEx(None, ::windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        windows::voices()
    })
    .join()
    .unwrap()
    .into_iter()
    .find(|v| v.lang.starts_with("en")) else {
        return eprintln!("no Windows voice, skipped");
    };
    set.voice = Some(Voice { engine: WINDOWS.into(), id: v.id, name: v.name });
    s.set_doc(d.clone());
    s.set_rate(2.0);
    s.start(0, &set);
    assert!(s.active() && s.waiting());

    let mut words: Vec<(u32, u32)> = Vec::new();
    let mut sentences: Vec<(u32, u32)> = Vec::new();
    let run = |s: &mut Speech, secs: f32, words: &mut Vec<(u32, u32)>, sentences: &mut Vec<(u32, u32)>| {
        let t = Instant::now();
        while t.elapsed().as_secs_f32() < secs {
            s.poll();
            s.tick(0.01);
            if let Some(w) = s.word()
                && words.last() != Some(&w)
            {
                words.push(w);
            }
            if let Some(x) = s.sentence()
                && sentences.last() != Some(&x)
            {
                sentences.push(x);
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    run(&mut s, 6.0, &mut words, &mut sentences);
    if let Some(e) = &s.error {
        return eprintln!("skipped: {e}");
    }
    assert!(sentences.len() >= 3, "{sentences:?}");
    assert!(words.len() >= 12, "{} words in six seconds", words.len());
    assert!(words.windows(2).all(|w| w[0].0 < w[1].0), "the highlight jumped back: {words:?}");
    assert!(sentences.windows(2).all(|w| w[0].1 <= w[1].0), "sentences overlap: {sentences:?}");
    // Every highlight is a real word inside the sentence being read.
    for (a, z) in &words {
        let w = d.string(*a, *z);
        assert!(w.chars().any(char::is_alphanumeric) && !w.contains(' '), "highlighted {w:?}");
        assert!(sentences.iter().any(|s| s.0 <= *a && *z <= s.1));
    }

    // Pausing holds the place.
    s.toggle();
    run(&mut s, 0.3, &mut words, &mut sentences);
    let held = s.word();
    run(&mut s, 0.6, &mut words, &mut sentences);
    assert_eq!(s.word(), held, "moved while paused");
    s.toggle();

    // Forward and back by sentence.
    let at = s.sentence().unwrap();
    s.skip(1);
    run(&mut s, 0.8, &mut Vec::new(), &mut Vec::new());
    let ahead = s.sentence().unwrap();
    assert!(ahead.0 >= at.1, "{at:?} then {ahead:?}");
    s.skip(-1);
    s.skip(-1);
    run(&mut s, 0.4, &mut Vec::new(), &mut Vec::new());
    assert!(s.sentence().unwrap().0 < ahead.0);

    // Reading stops by itself at the end of the book.
    let last = d.blocks.last().unwrap().start;
    s.start(last, &set);
    let t = Instant::now();
    while s.active() && t.elapsed().as_secs() < 15 {
        s.poll();
        s.tick(0.01);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!s.active(), "still going after the end");
    assert!(s.error.is_none());
    let _ = std::fs::remove_dir_all(root);
}
