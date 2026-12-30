//! Plays clips back to back through WASAPI, changing speed without changing pitch.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::core::*;

/// Mono audio plus when each word starts, as (seconds, UTF-16 offset in the text).
#[derive(Default, Debug)]
pub struct Clip {
    pub rate: u32,
    pub pcm: Vec<f32>,
    pub words: Vec<(f32, u32)>,
}

impl Clip {
    pub fn secs(&self) -> f32 {
        self.pcm.len() as f32 / self.rate.max(1) as f32
    }

    /// Cut silence at both ends so pauses are the same for every engine.
    pub fn trim(&mut self) {
        let loud = |v: &f32| v.abs() > 0.006;
        let keep = (self.rate / 25) as usize;
        let a = self.pcm.iter().position(loud).unwrap_or(0).saturating_sub(keep);
        let b = (self.pcm.iter().rposition(loud).unwrap_or(0) + keep * 2).min(self.pcm.len());
        if a < b {
            self.pcm.truncate(b);
            self.pcm.drain(..a);
            let off = a as f32 / self.rate as f32;
            self.words.iter_mut().for_each(|w| w.0 = (w.0 - off).max(0.0));
        }
    }

    /// Engines without timing data get an estimate from the letters in each word.
    pub fn guess_words(&mut self, text: &str) {
        let u: Vec<u16> = text.encode_utf16().collect();
        let weight = |c: u16| match c {
            0x2C | 0x3B | 0x3A | 0x2014 => 3.5,
            0x2E | 0x21 | 0x3F => 5.0,
            32 => 0.6,
            0x30..=0x39 => 3.0,
            c if c > 0x2E80 => 2.4,
            _ => 1.0,
        };
        let total: f32 = u.iter().map(|c| weight(*c)).sum();
        let k = self.secs() / total.max(1.0);
        let mut t = 0.0;
        let mut inside = false;
        self.words.clear();
        for (i, c) in u.iter().enumerate() {
            let w = char::from_u32(*c as u32).is_none_or(|c| c.is_alphanumeric() || c == '\'' || c == '\u{2019}');
            if w && !inside {
                self.words.push((t * k, i as u32));
            }
            inside = w;
            t += weight(*c);
        }
    }
}

/// Speeds speech up or slows it down by overlapping similar stretches of the waveform.
struct Stretch {
    clip: Arc<Clip>,
    /// Where the last output would naturally continue.
    src: usize,
    /// Where the source should be for the requested speed.
    ideal: f64,
    out: Vec<f32>,
    at: usize,
}

impl Stretch {
    fn new(clip: Arc<Clip>, from: usize) -> Stretch {
        Stretch { clip, src: from, ideal: from as f64, out: Vec::new(), at: 0 }
    }

    fn step(&mut self, rate: f32) -> bool {
        let x = &self.clip.pcm;
        let ms = self.clip.rate as usize / 1000;
        let (lap, hop, seek) = (10 * ms, 24 * ms, 9 * ms);
        self.out.clear();
        self.at = 0;
        if self.src >= x.len() {
            return false;
        }
        if (rate - 1.0).abs() < 0.01 || self.src + hop + lap + seek * 2 >= x.len() {
            let n = hop.min(x.len() - self.src);
            self.out.extend_from_slice(&x[self.src..self.src + n]);
            self.src += n;
            self.ideal = self.src as f64;
            return true;
        }
        let want = (self.ideal as usize).min(x.len() - hop - lap - 1);
        let (lo, hi) = (want.saturating_sub(seek), (want + seek).min(x.len() - hop - lap));
        let tail = &x[self.src..self.src + lap];
        let (mut best, mut score) = (want, f32::MIN);
        let mut c = lo;
        while c < hi {
            let (mut dot, mut pow) = (0.0f32, 1e-6f32);
            let mut i = 0;
            while i < lap {
                let v = x[c + i];
                dot += v * tail[i];
                pow += v * v;
                i += 2;
            }
            let s = dot / pow.sqrt();
            if s > score {
                (best, score) = (c, s);
            }
            c += 2;
        }
        for (i, t) in tail.iter().enumerate() {
            let w = i as f32 / lap as f32;
            self.out.push(t * (1.0 - w) + x[best + i] * w);
        }
        self.out.extend_from_slice(&x[best + lap..best + hop]);
        self.src = best + hop;
        self.ideal += hop as f64 * rate as f64;
        true
    }

    fn fill(&mut self, buf: &mut [f32], rate: f32) -> usize {
        let mut n = 0;
        while n < buf.len() {
            if self.at >= self.out.len() && !self.step(rate) {
                break;
            }
            let k = (buf.len() - n).min(self.out.len() - self.at);
            buf[n..n + k].copy_from_slice(&self.out[self.at..self.at + k]);
            self.at += k;
            n += k;
        }
        n
    }
}

struct Item {
    seq: u64,
    clip: Arc<Clip>,
    pause: f32,
}

struct State {
    queue: VecDeque<Item>,
    paused: bool,
    quit: bool,
    rate: f32,
    /// Bumped to make the audio thread drop what it is playing.
    epoch: u64,
    /// Clip being heard and the position inside it.
    now: Option<(u64, f32)>,
    error: Option<String>,
}

pub struct Player {
    s: Arc<(Mutex<State>, Condvar)>,
}

impl Player {
    pub fn new(rate: f32) -> Player {
        let s = Arc::new((Mutex::new(State { queue: VecDeque::new(), paused: false, quit: false, rate, epoch: 0, now: None, error: None }), Condvar::new()));
        let t = s.clone();
        let _ = std::thread::Builder::new().name("audio".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(e) = run(&t) {
                t.0.lock().unwrap().error = Some(format!("Sound could not be played: {}", e.message()));
            }
        });
        Player { s }
    }
    pub fn push(&self, seq: u64, clip: Arc<Clip>, pause: f32) {
        self.s.0.lock().unwrap().queue.push_back(Item { seq, clip, pause });
        self.s.1.notify_all();
    }
    pub fn clear(&self) {
        let mut g = self.s.0.lock().unwrap();
        g.queue.clear();
        g.epoch += 1;
        g.now = None;
        self.s.1.notify_all();
    }
    pub fn pause(&self, on: bool) {
        self.s.0.lock().unwrap().paused = on;
        self.s.1.notify_all();
    }
    pub fn set_rate(&self, r: f32) {
        self.s.0.lock().unwrap().rate = r;
    }
    pub fn now(&self) -> Option<(u64, f32)> {
        self.s.0.lock().unwrap().now
    }
    pub fn error(&self) -> Option<String> {
        self.s.0.lock().unwrap().error.take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.s.0.lock().unwrap().quit = true;
        self.s.1.notify_all();
    }
}

struct Output {
    client: IAudioClient,
    render: IAudioRenderClient,
    ready: HANDLE,
    rate: u32,
    size: u32,
}

impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.ready);
        }
    }
}

fn open(rate: u32) -> Result<Output> {
    unsafe {
        let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let d = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        // 32-bit float mono. Windows converts to whatever the speakers use.
        let f = WAVEFORMATEXTENSIBLE {
            Format: WAVEFORMATEX { wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16, nChannels: 1, nSamplesPerSec: rate, nAvgBytesPerSec: rate * 4, nBlockAlign: 4, wBitsPerSample: 32, cbSize: 22 },
            Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: 32 },
            dwChannelMask: 4,
            SubFormat: GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71),
        };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 100 * 10_000, 0, (&raw const f).cast(), None)?;
        let ready = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(ready)?;
        let size = client.GetBufferSize()?;
        let render = client.GetService()?;
        Ok(Output { client, render, ready, rate, size })
    }
}

fn run(s: &(Mutex<State>, Condvar)) -> Result<()> {
    let mut out: Option<Output> = None;
    let mut cur: Option<(Item, Stretch)> = None;
    let mut silence = 0usize;
    let mut epoch = 0;
    let mut running = false;
    // For automated tests on a machine someone is using.
    let mute = std::env::var_os("QUIRE_MUTE").is_some();
    // Positions already handed to the sound card but not heard yet.
    let mut sent: VecDeque<(u64, f32, u32)> = VecDeque::new();
    loop {
        let rate = {
            let mut g = s.0.lock().unwrap();
            loop {
                if g.quit {
                    return Ok(());
                }
                if g.epoch != epoch {
                    epoch = g.epoch;
                    cur = None;
                    silence = 0;
                    sent.clear();
                    if let Some(o) = &out {
                        unsafe {
                            let _ = o.client.Stop();
                            let _ = o.client.Reset();
                        }
                        running = false;
                    }
                }
                if g.paused && running {
                    if let Some(o) = &out {
                        unsafe {
                            let _ = o.client.Stop();
                        }
                    }
                    running = false;
                }
                if cur.is_none()
                    && silence == 0
                    && !g.paused
                    && let Some(i) = g.queue.pop_front()
                {
                    let st = Stretch::new(i.clip.clone(), 0);
                    cur = Some((i, st));
                }
                if !g.paused && (cur.is_some() || silence > 0 || !sent.is_empty()) {
                    break;
                }
                if sent.is_empty() && !g.paused {
                    g.now = None;
                    if running && let Some(o) = &out {
                        unsafe {
                            let _ = o.client.Stop();
                        }
                        running = false;
                    }
                }
                // Let the sound card sleep when there has been nothing to do for a while.
                let (n, t) = s.1.wait_timeout(g, Duration::from_secs(if out.is_some() { 20 } else { 3600 })).unwrap();
                g = n;
                if t.timed_out() && !running {
                    out = None;
                }
            }
            g.rate
        };
        if let Some((i, _)) = &cur
            && out.as_ref().is_none_or(|o| o.rate != i.clip.rate)
        {
            // Finish what is playing before switching formats.
            if let Some(o) = &out
                && running
            {
                while unsafe { o.client.GetCurrentPadding() }.unwrap_or(0) > 0 {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            out = Some(open(i.clip.rate)?);
            running = false;
            sent.clear();
        }
        let Some(o) = &out else { continue };
        let pad = match unsafe { o.client.GetCurrentPadding() } {
            Ok(p) => p,
            Err(_) => {
                // Headphones were unplugged or the default device changed.
                out = None;
                running = false;
                continue;
            }
        };
        // What is audible now lies `pad` frames behind what was written last.
        let mut behind = 0;
        let mut heard = None;
        for (seq, at, n) in sent.iter().rev() {
            if behind + n >= pad {
                // `at` is where this stretch ends in the clip.
                heard = Some((*seq, (at - (pad - behind) as f32 / o.rate as f32 * rate).max(0.0)));
                break;
            }
            behind += n;
        }
        if let Some(h) = heard {
            s.0.lock().unwrap().now = Some(h);
        }
        while sent.len() > 64 || pad == 0 && !sent.is_empty() && cur.is_none() {
            sent.pop_front();
        }
        let room = o.size - pad;
        if room > 0 && (cur.is_some() || silence > 0) {
            unsafe {
                let p = o.render.GetBuffer(room)?;
                // SAFETY: WASAPI hands out `room` frames of one f32 each.
                let buf = std::slice::from_raw_parts_mut(p.cast::<f32>(), room as usize);
                let mut n = 0;
                let mut mark = None;
                if let Some((i, st)) = &mut cur {
                    n = st.fill(buf, rate);
                    mark = Some((i.seq, st.src as f32 / i.clip.rate as f32));
                    if n < buf.len() {
                        silence = (i.pause / rate.max(0.7) * o.rate as f32) as usize;
                        cur = None;
                    }
                }
                if mute {
                    buf[..n].fill(0.0);
                }
                let k = silence.min(buf.len() - n);
                buf[n..n + k].fill(0.0);
                silence -= k;
                n += k;
                o.render.ReleaseBuffer(n as u32, 0)?;
                let mark = mark.or(sent.back().map(|b| (b.0, b.1)));
                if let Some((seq, at)) = mark {
                    sent.push_back((seq, at, n as u32));
                }
                if !running {
                    o.client.Start()?;
                    running = true;
                }
            }
            continue;
        }
        unsafe {
            WaitForSingleObject(o.ready, 50);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32) -> Arc<Clip> {
        let rate = 24_000;
        Arc::new(Clip { rate, pcm: (0..(secs * rate as f32) as usize).map(|i| (i as f32 * 220.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect(), words: vec![] })
    }

    #[test]
    fn stretching_changes_length_but_not_pitch() {
        for r in [0.6f32, 1.0, 1.5, 2.5] {
            let c = tone(2.0);
            let mut s = Stretch::new(c.clone(), 0);
            let mut out = vec![0.0; c.pcm.len() * 3];
            let n = s.fill(&mut out, r);
            let want = c.pcm.len() as f32 / r;
            assert!((n as f32 - want).abs() < want * 0.05 + 1200.0, "rate {r}: {n} samples, expected {want}");
            // Pitch from zero crossings.
            let z = out[..n].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 / (n as f32 / 24_000.0);
            assert!((z - 220.0).abs() < 6.0, "rate {r}: {z} Hz");
            // No clicks at the joins.
            let jump = out[..n].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.08, "rate {r}: jump {jump}");
        }
    }

    #[test]
    fn trimming_and_estimates() {
        let mut c = Clip { rate: 1000, pcm: [vec![0.0; 500], vec![0.5; 1000], vec![0.0; 700]].concat(), words: vec![(0.6, 0)] };
        c.trim();
        assert_eq!(c.pcm.len(), 40 + 1000 + 79);
        assert!((c.words[0].0 - 0.14).abs() < 0.001);
        c.guess_words("Two words, here");
        assert_eq!(c.words.iter().map(|w| w.1).collect::<Vec<_>>(), [0, 4, 11]);
        assert!(c.words[2].0 > c.words[1].0 && c.words[2].0 < c.secs());
    }
}
