//! Decodes pictures on worker threads at exactly the size they are shown, and keeps the
//! recent ones on the graphics card.

use crate::doc::Doc;
use crate::geom::Color;
use crate::gfx::{self, Gfx, Pixels};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

/// Upper limit for decoded pictures kept around.
const BUDGET: usize = 96 << 20;

struct Job {
    id: u64,
    index: u32,
    w: u32,
    h: u32,
    tint: Option<(Color, Color)>,
    doc: Arc<Doc>,
}

enum Done {
    Pixels(Pixels),
    /// Drawn on the UI thread, which owns the graphics device.
    Svg(Vec<u8>),
    Failed,
}

#[derive(Default)]
struct Queue {
    jobs: Mutex<(VecDeque<Job>, bool)>,
    ready: Condvar,
}

/// Epoch, picture, size and result.
type Finished = (u64, u32, u32, u32, Done);

struct Slot {
    bmp: Option<ID2D1Bitmap1>,
    w: u32,
    h: u32,
    bytes: usize,
    used: u64,
}

pub struct Pics {
    queue: Arc<Queue>,
    rx: Receiver<Finished>,
    tx: Sender<Finished>,
    wake: Arc<dyn Fn() + Send + Sync>,
    started: bool,
    have: HashMap<u32, Slot>,
    pending: HashSet<(u32, u32, u32)>,
    epoch: u64,
    clock: u64,
    bytes: usize,
    pub tint: Option<(Color, Color)>,
}

/// Recolour a page so white becomes the page colour and black becomes the ink.
fn tint(p: &mut Pixels, (page, ink): (Color, Color)) {
    let lut: [[u8; 256]; 3] = std::array::from_fn(|c| {
        let ch = |v: Color| (v.0 >> (8 * c) & 255) as f32;
        std::array::from_fn(|v| (ch(ink) + (ch(page) - ch(ink)) * v as f32 / 255.0).round() as u8)
    });
    for px in p.data.as_chunks_mut::<4>().0 {
        px[0] = lut[0][px[0] as usize];
        px[1] = lut[1][px[1] as usize];
        px[2] = lut[2][px[2] as usize];
    }
}

fn run(j: &Job) -> Done {
    let fit = |_: f32, _: f32| (j.w, j.h);
    let mut p = if let Some(pdf) = j.doc.res.pdf() {
        match pdf.render(j.index, j.w, j.h) {
            Some(p) => p,
            None => return Done::Failed,
        }
    } else {
        let Some(d) = j.doc.res.image(j.index) else { return Done::Failed };
        if gfx::is_svg(&d) {
            return Done::Svg(d);
        }
        match gfx::decode(&d, fit) {
            Some(p) => p,
            None => return Done::Failed,
        }
    };
    if let Some(t) = j.tint {
        tint(&mut p, t);
    }
    Done::Pixels(p)
}

impl Pics {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Pics {
        let (tx, rx) = channel();
        Pics { queue: Arc::default(), rx, tx, wake: Arc::new(wake), started: false, have: HashMap::new(), pending: HashSet::new(), epoch: 0, clock: 0, bytes: 0, tint: None }
    }

    /// Most novels have no pictures beyond the cover, so threads wait until the first one.
    fn start(&mut self) {
        if std::mem::replace(&mut self.started, true) {
            return;
        }
        for _ in 0..2 {
            let (q, tx, wake) = (self.queue.clone(), self.tx.clone(), self.wake.clone());
            let _ = std::thread::Builder::new().name("pictures".into()).spawn(move || {
                // The system PDF and picture codecs both need COM on this thread.
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                loop {
                    let job = {
                        let mut g = q.jobs.lock().unwrap();
                        loop {
                            if g.1 {
                                return;
                            }
                            // Newest first: that is what is on screen now.
                            if let Some(j) = g.0.pop_back() {
                                break j;
                            }
                            g = q.ready.wait(g).unwrap();
                        }
                    };
                    let r = run(&job);
                    if tx.send((job.id, job.index, job.w, job.h, r)).is_err() {
                        return;
                    }
                    wake();
                }
            });
        }
    }

    /// Drop everything, for a new book, new colours or a lost device.
    pub fn clear(&mut self) {
        self.epoch += 1;
        self.have.clear();
        self.pending.clear();
        self.bytes = 0;
        self.queue.jobs.lock().unwrap().0.clear();
    }

    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Take finished work. True if something new can be drawn.
    pub fn poll(&mut self, g: &Gfx) -> bool {
        let mut any = false;
        while let Ok((id, index, w, h, r)) = self.rx.try_recv() {
            if id != self.epoch {
                continue;
            }
            self.pending.remove(&(index, w, h));
            let px = match r {
                Done::Pixels(p) => Some(p),
                Done::Svg(d) => g.svg(&d, |_, _| (w, h)),
                Done::Failed => None,
            };
            let bmp = px.and_then(|p| g.bitmap(&p).ok());
            let bytes = if bmp.is_some() { (w * h * 4) as usize } else { 0 };
            self.clock += 1;
            if let Some(old) = self.have.insert(index, Slot { bmp, w, h, bytes, used: self.clock }) {
                self.bytes -= old.bytes;
            }
            self.bytes += bytes;
            any = true;
        }
        while self.bytes > BUDGET && self.have.len() > 3 {
            let Some((&k, _)) = self.have.iter().min_by_key(|(_, s)| s.used) else { break };
            self.bytes -= self.have.remove(&k).map_or(0, |s| s.bytes);
        }
        any
    }

    /// The bitmap for a picture, or `None` while it is still loading. An old size is
    /// returned stretched until the right one arrives. The flag says decoding failed.
    pub fn get(&mut self, doc: &Arc<Doc>, index: u32, w: u32, h: u32) -> (Option<ID2D1Bitmap1>, bool) {
        self.clock += 1;
        let (w, h) = (w.clamp(1, 8192), h.clamp(1, 8192));
        let mut out = None;
        if let Some(s) = self.have.get_mut(&index) {
            s.used = self.clock;
            if s.bmp.is_none() {
                return (None, true);
            }
            out = s.bmp.clone();
            if s.w == w && s.h == h {
                return (out, false);
            }
        }
        if self.pending.insert((index, w, h)) {
            self.start();
            let mut g = self.queue.jobs.lock().unwrap();
            // Forget work for pictures that were scrolled past before it started.
            while g.0.len() > 6 {
                if let Some(j) = g.0.pop_front() {
                    self.pending.remove(&(j.index, j.w, j.h));
                }
            }
            g.0.push_back(Job { id: self.epoch, index, w, h, tint: self.tint, doc: doc.clone() });
            self.queue.ready.notify_one();
        }
        (out, false)
    }
}

impl Drop for Pics {
    fn drop(&mut self) {
        let mut g = self.queue.jobs.lock().unwrap();
        g.0.clear();
        g.1 = true;
        self.queue.ready.notify_all();
    }
}
