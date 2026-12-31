//! Makes speech with one engine and writes WAV files. Usage: speak CACHE ENGINE VOICE OUT TEXT [LANG], or speak CACHE install
use quire::speech::*;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    unsafe {
        let _ = ::windows::Win32::System::Com::CoInitializeEx(None, ::windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let cache = std::path::Path::new(&a[1]);
    let t = Instant::now();
    if a[2] == "install" {
        let mut last = 0;
        let r = natural::install(cache, |p| {
            if (p * 10.0) as u32 != last {
                last = (p * 10.0) as u32;
                println!("{:>3.0}% {:?}", p * 100.0, t.elapsed());
            }
            true
        });
        return println!("{r:?}, installed: {}", natural::installed(cache));
    }
    let lang = a.get(6).map_or("en", |l| l);
    let c = match a[2].as_str() {
        "natural" => {
            let mut e = natural::Engine::new(cache).unwrap();
            println!("load {:?}", t.elapsed());
            let c = e.say(a[3].parse().unwrap(), &a[5], lang).unwrap();
            println!("cost {:.2}", e.cost);
            c
        }
        "eleven" => eleven::say(cache, "test-key", &a[3], "eleven_flash_v2_5", &a[5], "").unwrap(),
        _ => {
            let v = windows::voices();
            println!("{v:?}");
            windows::Engine::new().unwrap().say(&v[a[3].parse::<usize>().unwrap()].id, &a[5]).unwrap()
        }
    };
    println!("{:?} total, {:.2} s of audio at {}, words {:?}", t.elapsed(), c.secs(), c.rate, &c.words[..c.words.len().min(6)]);
    let mut w = Vec::new();
    let n = c.pcm.len() as u32 * 2;
    w.extend(b"RIFF");
    w.extend((36 + n).to_le_bytes());
    w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    w.extend(c.rate.to_le_bytes());
    w.extend((c.rate * 2).to_le_bytes());
    w.extend(b"\x02\0\x10\0data");
    w.extend(n.to_le_bytes());
    c.pcm.iter().for_each(|v| w.extend(((v * 32767.0) as i16).to_le_bytes()));
    std::fs::write(&a[4], w).unwrap();
}
