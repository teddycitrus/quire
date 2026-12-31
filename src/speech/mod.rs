//! Reading aloud. One worker thread makes audio a few sentences ahead, one thread plays
//! it, and both go away shortly after reading stops.

pub mod eleven;
pub mod natural;
pub mod player;
pub mod split;
pub mod windows;

use crate::doc::Doc;
use crate::store::{Settings, Store, Voice};
use player::{Clip, Player};
use split::Utter;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const WINDOWS: &str = "windows";
pub const NATURAL: &str = "natural";
pub const ELEVEN: &str = "elevenlabs";

const SAMPLE: &str = "This is how I sound when I read to you.";
/// How much audio to keep ready.
const AHEAD_SECS: f32 = 25.0;

struct Job {
    epoch: u64,
    seq: u64,
    voice: Voice,
    model: String,
    text: String,
    before: String,
    lang: String,
}

/// Epoch, sequence number and the audio.
type Made = (u64, u64, Result<Clip, String>);
/// ElevenLabs voices as (id, name).
type Voices = Result<Vec<(String, String)>, String>;

struct Piece {
    seq: u64,
    u: Utter,
    clip: Option<Arc<Clip>>,
}

/// State of a background task the panel shows, such as a download.
#[derive(Default)]
pub struct Task {
    pub running: AtomicBool,
    pub cancel: AtomicBool,
    /// Thousandths.
    pub progress: AtomicU32,
    pub error: Mutex<Option<String>>,
}

pub struct Speech {
    doc: Option<Arc<Doc>>,
    cache: PathBuf,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub error: Option<String>,
    /// For tests: no sound, no network, and hands off the password store.
    pub sandbox: bool,
    player: Option<Player>,
    jobs: Option<Sender<Job>>,
    tx: Sender<Made>,
    rx: Receiver<Made>,
    epoch: u64,
    /// The worker skips jobs from older epochs without making audio.
    live: Arc<AtomicU64>,
    seq: u64,
    /// Pieces queued since reading started.
    made: usize,
    pieces: VecDeque<Piece>,
    cur: Option<u64>,
    at: f32,
    shown: Option<(u32, u32)>,
    paused: bool,
    on: bool,
    sample: bool,
    voice: Voice,
    model: String,
    rate: f32,
    pub installed: bool,
    pub install: Arc<Task>,
    pub windows: Vec<windows::Info>,
    windows_rx: Option<Receiver<Vec<windows::Info>>>,
    pub has_key: bool,
    pub eleven: Vec<(String, String)>,
    eleven_rx: Option<Receiver<Voices>>,
}

fn work(rx: Receiver<Job>, tx: Sender<Made>, live: Arc<AtomicU64>, cache: PathBuf, wake: Arc<dyn Fn() + Send + Sync>) {
    unsafe {
        let _ = ::windows::Win32::System::Com::CoInitializeEx(None, ::windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let mut win: Option<windows::Engine> = None;
    let mut nat: Option<natural::Engine> = None;
    let mut tidied = false;
    loop {
        let j = match rx.recv_timeout(Duration::from_secs(45)) {
            Ok(j) => j,
            // Free the voice model when nothing has been read for a while.
            Err(RecvTimeoutError::Timeout) => {
                (win, nat) = (None, None);
                match rx.recv() {
                    Ok(j) => j,
                    Err(_) => return,
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if j.epoch != live.load(Ordering::Relaxed) {
            continue;
        }
        let r = match j.voice.engine.as_str() {
            NATURAL => {
                if nat.is_none() {
                    match natural::Engine::new(&cache) {
                        Ok(e) => nat = Some(e),
                        Err(e) => {
                            let _ = tx.send((j.epoch, j.seq, Err(e)));
                            wake();
                            continue;
                        }
                    }
                }
                nat.as_mut().unwrap().say(j.voice.id.parse().unwrap_or(0), &j.text, &j.lang)
            }
            ELEVEN => {
                if !std::mem::replace(&mut tidied, true) {
                    eleven::tidy(&cache);
                }
                match eleven::key() {
                    Some(k) => eleven::say(&cache, &k, &j.voice.id, &j.model, &j.text, &j.before),
                    None => Err("Add your ElevenLabs key first.".into()),
                }
            }
            _ => {
                if win.is_none() {
                    win = windows::Engine::new().ok();
                }
                match &mut win {
                    Some(e) => e.say(&j.voice.id, &j.text).map(|mut c| {
                        c.trim();
                        if c.words.is_empty() {
                            c.guess_words(&j.text);
                        }
                        c
                    }),
                    None => Err(::windows::core::Error::empty()),
                }
                .map_err(|_| "Windows could not speak. Check that a voice is installed under Settings, Time and language, Speech.".to_string())
            }
        };
        if tx.send((j.epoch, j.seq, r)).is_err() {
            return;
        }
        wake();
    }
}

impl Speech {
    pub fn new(store: &Store, wake: Arc<dyn Fn() + Send + Sync>) -> Speech {
        let (tx, rx) = channel();
        let cache = store.dirs.cache.clone();
        Speech {
            doc: None,
            installed: natural::installed(&cache),
            cache,
            wake,
            error: None,
            sandbox: false,
            player: None,
            jobs: None,
            tx,
            rx,
            epoch: 0,
            live: Arc::default(),
            seq: 0,
            made: 0,
            pieces: VecDeque::new(),
            cur: None,
            at: 0.0,
            shown: None,
            paused: false,
            on: false,
            sample: false,
            voice: Voice { engine: WINDOWS.into(), id: String::new(), name: String::new() },
            model: String::new(),
            rate: store.settings.rate,
            install: Arc::default(),
            windows: Vec::new(),
            windows_rx: None,
            has_key: false,
            eleven: Vec::new(),
            eleven_rx: None,
        }
    }

    pub fn set_doc(&mut self, d: Arc<Doc>) {
        self.stop();
        self.doc = Some(d);
    }

    pub fn active(&self) -> bool {
        self.on && !self.sample
    }
    pub fn paused(&self) -> bool {
        self.paused
    }
    /// Audio is still being made and nothing can be heard yet.
    pub fn waiting(&self) -> bool {
        self.on && !self.paused && self.cur.is_none()
    }
    /// The voice being heard, if any.
    pub fn voice(&self) -> Option<&Voice> {
        self.on.then_some(&self.voice)
    }
    pub fn voice_name(&self) -> &str {
        &self.voice.name
    }

    /// Load the lists the voice panel shows. Cheap to call every frame.
    pub fn open_panel(&mut self) {
        if self.windows.is_empty() && self.windows_rx.is_none() && !self.sandbox {
            self.has_key = eleven::key().is_some();
            let (tx, rx) = channel();
            self.windows_rx = Some(rx);
            let wake = self.wake.clone();
            std::thread::spawn(move || {
                let _ = tx.send(windows::voices());
                wake();
            });
            self.load_eleven();
        }
    }

    pub fn load_eleven(&mut self) {
        let Some(k) = eleven::key() else {
            self.has_key = false;
            self.eleven.clear();
            return;
        };
        self.has_key = true;
        let (tx, rx) = channel();
        self.eleven_rx = Some(rx);
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let _ = tx.send(eleven::voices(&k));
            wake();
        });
    }
    pub fn loading_eleven(&self) -> bool {
        self.eleven_rx.is_some()
    }

    /// Store a new ElevenLabs key.
    pub fn set_key(&mut self, k: &str) -> bool {
        let ok = self.sandbox || eleven::set_key(k);
        if ok && !self.sandbox {
            self.load_eleven();
        }
        ok
    }

    pub fn forget_key(&mut self) {
        if !self.sandbox {
            eleven::forget_key();
            self.load_eleven();
        }
    }

    pub fn install(&mut self) {
        let t = self.install.clone();
        if self.sandbox || t.running.swap(true, Ordering::Relaxed) {
            return;
        }
        t.cancel.store(false, Ordering::Relaxed);
        t.progress.store(0, Ordering::Relaxed);
        let (cache, wake) = (self.cache.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let mut last = 0;
            let r = natural::install(&cache, |p| {
                let v = (p * 1000.0) as u32;
                if v != last {
                    last = v;
                    t.progress.store(v, Ordering::Relaxed);
                    wake();
                }
                !t.cancel.load(Ordering::Relaxed)
            });
            if let Err(e) = r
                && !t.cancel.load(Ordering::Relaxed)
            {
                *t.error.lock().unwrap() = Some(e);
            }
            t.running.store(false, Ordering::Relaxed);
            wake();
        });
    }

    pub fn uninstall(&mut self) {
        self.stop();
        // The worker holds the files open until it ends.
        self.jobs = None;
        let _ = natural::remove(&self.cache);
        self.installed = natural::installed(&self.cache);
    }

    /// The voice to use: the chosen one, or the best that needs no setup.
    fn choose(&self, s: &Settings) -> Voice {
        let lang = self.doc.as_ref().map(|d| d.lang.clone()).unwrap_or_default();
        let base = |l: &str| l.split('-').next().unwrap_or("").to_string();
        if let Some(v) = &s.voice {
            let gone = v.engine == NATURAL && !self.installed || v.engine == ELEVEN && eleven::key().is_none();
            if !gone && v.engine != WINDOWS {
                return v.clone();
            }
            if !gone && !v.id.is_empty() {
                // A Windows voice only knows its own language.
                let all = if self.windows.is_empty() { windows::voices() } else { self.windows.clone() };
                let mine = all.iter().find(|i| i.id == v.id);
                if lang.is_empty() || mine.is_some_and(|m| base(&m.lang) == base(&lang)) {
                    return v.clone();
                }
                if let Some(o) = all.iter().find(|i| base(&i.lang) == base(&lang)) {
                    return Voice { engine: WINDOWS.into(), id: o.id.clone(), name: o.name.clone() };
                }
                return v.clone();
            }
        }
        if self.installed {
            return Voice { engine: NATURAL.into(), id: "0".into(), name: natural::VOICES[0].1.into() };
        }
        let all = if self.windows.is_empty() { windows::voices() } else { self.windows.clone() };
        let pick = all.iter().find(|i| !lang.is_empty() && base(&i.lang) == base(&lang)).or(all.first());
        pick.map_or(Voice { engine: WINDOWS.into(), id: String::new(), name: "Windows".into() }, |i| Voice { engine: WINDOWS.into(), id: i.id.clone(), name: i.name.clone() })
    }

    fn reset(&mut self) {
        self.epoch += 1;
        self.live.store(self.epoch, Ordering::Relaxed);
        self.pieces.clear();
        self.made = 0;
        self.cur = None;
        self.shown = None;
        self.at = 0.0;
        self.paused = false;
        if let Some(p) = &self.player {
            p.clear();
            p.pause(false);
        }
    }

    pub fn start(&mut self, pos: u32, s: &Settings) {
        let Some(d) = self.doc.clone().filter(|_| !self.sandbox) else { return };
        self.reset();
        self.voice = self.choose(s);
        self.model = eleven::model(&s.eleven_model).id.into();
        self.sample = false;
        let Some(u) = split::first(&d, pos) else {
            self.error = Some("There is no text to read from here on.".into());
            self.on = false;
            return;
        };
        self.on = true;
        self.queue(u);
        self.fill();
    }

    /// Let the reader hear a voice.
    pub fn preview(&mut self, v: Voice, s: &Settings) {
        if self.sandbox {
            return;
        }
        self.reset();
        self.voice = v;
        self.model = eleven::model(&s.eleven_model).id.into();
        (self.on, self.sample) = (true, true);
        let n = SAMPLE.len() as u32;
        self.queue(Utter { start: 0, end: 0, text: SAMPLE.into(), map: (0..n).map(|_| 0).collect(), pause: 0.0 });
    }

    fn queue(&mut self, u: Utter) {
        self.seq += 1;
        self.made += 1;
        let before = self.pieces.back().map_or(String::new(), |p| p.u.text.clone());
        let mut j = Job {
            epoch: self.epoch,
            seq: self.seq,
            voice: self.voice.clone(),
            model: self.model.clone(),
            text: u.text.clone(),
            before,
            lang: self.doc.as_ref().map(|d| d.lang.clone()).unwrap_or_default(),
        };
        self.pieces.push_back(Piece { seq: self.seq, u, clip: None });
        for _ in 0..2 {
            if self.jobs.is_none() {
                let (tx, rx) = channel();
                let (out, live, cache, wake) = (self.tx.clone(), self.live.clone(), self.cache.clone(), self.wake.clone());
                let _ = std::thread::Builder::new().name("speech".into()).spawn(move || work(rx, out, live, cache, wake));
                self.jobs = Some(tx);
            }
            match self.jobs.as_ref().unwrap().send(j) {
                Ok(()) => return,
                Err(e) => {
                    j = e.0;
                    self.jobs = None;
                }
            }
        }
    }

    /// Keep enough audio ready, but never much more: some of it costs money.
    fn fill(&mut self) {
        if !self.on || self.sample {
            return;
        }
        let Some(d) = self.doc.clone() else { return };
        loop {
            let i = self.cur.and_then(|c| self.pieces.iter().position(|p| p.seq == c)).map_or(0, |i| i + 1);
            let ahead: Vec<&Piece> = self.pieces.iter().skip(i).collect();
            let secs: f32 = ahead.iter().filter_map(|p| p.clip.as_ref()).map(|c| c.secs()).sum();
            let most = if self.voice.engine == ELEVEN { 2 } else { 6 };
            if ahead.len() >= most || secs > AHEAD_SECS * self.rate {
                return;
            }
            let Some(u) = self.pieces.back().and_then(|p| split::next(&d, p.u.end, self.made)) else { return };
            self.queue(u);
        }
    }

    pub fn stop(&mut self) {
        if self.on || self.player.is_some() {
            self.reset();
        }
        self.on = false;
        self.sample = false;
        self.player = None;
    }

    pub fn toggle(&mut self) {
        self.paused = !self.paused;
        if let Some(p) = &self.player {
            p.pause(self.paused);
        }
    }

    pub fn set_rate(&mut self, r: f32) {
        self.rate = r;
        if let Some(p) = &self.player {
            p.set_rate(r);
        }
    }

    /// Jump a sentence forward or back.
    pub fn skip(&mut self, dir: i32) {
        if !self.active() {
            return;
        }
        let Some(d) = self.doc.clone() else { return };
        let Some(i) = self.pieces.iter().position(|p| Some(p.seq) == self.cur).or((!self.pieces.is_empty()).then_some(0)) else { return };
        let to = if dir > 0 {
            i + 1
        } else if self.at > 1.5 || i == 0 && split::before(&d, self.pieces[0].u.start).is_none() {
            i
        } else if i > 0 {
            i - 1
        } else {
            // Further back than what is still in memory.
            let p = split::before(&d, self.pieces[0].u.start).unwrap_or(0);
            let (voice, model) = (self.voice.clone(), self.model.clone());
            self.reset();
            (self.voice, self.model) = (voice, model);
            if let Some(u) = split::first(&d, p) {
                self.queue(u);
                self.fill();
            }
            return;
        };
        if to >= self.pieces.len() {
            return;
        }
        // Replay from what is already made.
        if let Some(p) = &self.player {
            p.clear();
            for x in self.pieces.iter().skip(to) {
                let Some(c) = &x.clip else { break };
                p.push(x.seq, c.clone(), x.u.pause);
            }
            p.pause(false);
        }
        self.paused = false;
        self.cur = None;
        self.shown = None;
        // Forget what was skipped so the next result lines up.
        if dir > 0 {
            self.pieces.drain(..to.saturating_sub(3));
        }
        if self.pieces.iter().any(|p| p.clip.is_some()) {
            self.cur = self.pieces.get(if dir > 0 { to.min(3) } else { to }).filter(|p| p.clip.is_some()).map(|p| p.seq);
        }
        self.at = 0.0;
        self.fill();
    }

    /// Collect finished audio and other background results.
    pub fn poll(&mut self) -> bool {
        let mut any = false;
        while let Ok((epoch, seq, r)) = self.rx.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            any = true;
            match r {
                Ok(c) => {
                    let c = Arc::new(c);
                    let rate = self.rate;
                    let Some(p) = self.pieces.iter_mut().find(|p| p.seq == seq) else { continue };
                    p.clip = Some(c.clone());
                    let pause = p.u.pause;
                    let pl = self.player.get_or_insert_with(|| Player::new(rate));
                    pl.pause(self.paused);
                    pl.push(seq, c, pause);
                    self.fill();
                }
                Err(e) => {
                    self.stop();
                    self.error = Some(e);
                }
            }
        }
        if let Some(v) = self.windows_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.windows = v;
            any = true;
        }
        if let Some(r) = self.eleven_rx.as_ref().and_then(|r| r.try_recv().ok()) {
            self.eleven_rx = None;
            any = true;
            match r {
                Ok(v) => self.eleven = v,
                Err(e) => {
                    self.eleven.clear();
                    self.error = Some(e);
                }
            }
        }
        if let Some(e) = self.install.error.lock().unwrap().take() {
            self.error = Some(e);
            any = true;
        }
        if !self.installed && !self.install.running.load(Ordering::Relaxed) && self.install.progress.load(Ordering::Relaxed) >= 1000 {
            self.installed = natural::installed(&self.cache);
            any = true;
        }
        any
    }

    /// Follow the sound card. Returns true when the highlighted words changed.
    pub fn tick(&mut self, _dt: f32) -> bool {
        if !self.on {
            return false;
        }
        let Some(p) = &self.player else { return false };
        if let Some(e) = p.error() {
            self.stop();
            self.error = Some(e);
            return true;
        }
        match p.now() {
            Some((seq, at)) => {
                self.at = at;
                if self.cur != Some(seq) {
                    self.cur = Some(seq);
                    // Keep a few finished sentences for going back.
                    while self.pieces.len() > 4 && self.pieces.iter().position(|p| p.seq == seq).is_some_and(|i| i > 3) {
                        self.pieces.pop_front();
                    }
                    self.fill();
                }
            }
            // Silence after the last clip means the end of the book or of the sample.
            None if self.cur.is_some() && !self.paused && self.pieces.back().is_some_and(|p| Some(p.seq) == self.cur) => {
                self.stop();
                return true;
            }
            None => {}
        }
        let w = self.word();
        let new = w.or(self.sentence());
        std::mem::replace(&mut self.shown, new) != new
    }

    fn piece(&self) -> Option<&Piece> {
        self.pieces.iter().find(|p| Some(p.seq) == self.cur)
    }

    pub fn sentence(&self) -> Option<(u32, u32)> {
        if self.sample {
            return None;
        }
        self.piece().map(|p| (p.u.start, p.u.end))
    }

    pub fn word(&self) -> Option<(u32, u32)> {
        if self.sample {
            return None;
        }
        let p = self.piece()?;
        let c = p.clip.as_ref()?;
        let i = c.words.partition_point(|w| w.0 <= self.at + 0.02).checked_sub(1)?;
        let from = c.words[i].1 as usize;
        let a = *p.u.map.get(from)?;
        let d = self.doc.as_ref()?;
        // To the end of the word in the text, which is right even for estimated timings.
        let end = d.text[a as usize..p.u.end as usize].iter().position(|c| !char::from_u32(*c as u32).is_none_or(|c| c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '\u{AD}')));
        Some((a, end.map_or(p.u.end, |e| a + e as u32).max(a + 1)))
    }

    /// Seconds until the highlight should move.
    pub fn next_change(&self) -> Option<f32> {
        if !self.on || self.paused {
            return None;
        }
        let Some(c) = self.piece().and_then(|p| p.clip.as_ref()) else { return Some(0.05) };
        let t = c.words.iter().map(|w| w.0).find(|t| *t > self.at + 0.02).unwrap_or(c.secs());
        Some(((t - self.at) / self.rate).clamp(0.015, 0.12))
    }

    /// Characters left to read, for the cost estimate.
    pub fn chars_left(&self, pos: u32) -> u32 {
        self.doc.as_ref().map_or(0, |d| d.len().saturating_sub(pos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Dirs;

    fn speech(name: &str) -> (Speech, Settings, PathBuf) {
        let root = std::env::temp_dir().join(format!("quire-speech-{name}-{}", std::process::id()));
        let st = Store::load(Dirs { data: root.join("d"), cache: root.join("c") });
        (Speech::new(&st, Arc::new(|| {})), Settings::default(), root)
    }

    #[test]
    fn windows_voice_makes_timed_audio() {
        unsafe {
            let _ = ::windows::Win32::System::Com::CoInitializeEx(None, ::windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let v = windows::voices();
        let Some(v) = v.first() else { return };
        let mut e = windows::Engine::new().unwrap();
        let c = e.say(&v.id, "Hello there, reader.").unwrap();
        assert!(c.secs() > 0.6 && c.rate >= 8000, "{} s at {}", c.secs(), c.rate);
        assert_eq!(c.words.iter().map(|w| w.1).collect::<Vec<_>>(), [0, 6, 13]);
    }

    #[test]
    fn empty_book_reports_instead_of_hanging() {
        let (mut s, set, root) = speech("empty");
        s.set_doc(Arc::new(crate::formats::text::html("<hr/>", "x")));
        s.start(0, &set);
        assert!(!s.active() && s.error.is_some());
        let _ = std::fs::remove_dir_all(root);
    }
}
