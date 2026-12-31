//! Learns how fast someone reads while they move through a book by themselves.
//!
//! The distance covered over a few minutes is the reading speed. Jumping around, skimming
//! and walking away are told apart from reading and left out.

/// Seconds without movement that count as the page standing still.
const REST: f64 = 1.0;
/// Shortest stretch of reading that is measured on its own.
const PIECE: f64 = 15.0;
/// Seconds of reading after which a steady pace is certain enough, and after which any is.
const SOON: f32 = 90.0;
const LATE: f32 = 180.0;
/// Characters per second that can be reading: about 30 to 800 words a minute.
const READING: std::ops::RangeInclusive<f32> = 3.0..=80.0;
/// Characters a page may skip over, such as a picture or empty lines, without a gap.
const SLACK: u32 = 300;
/// Characters the page may move back without that being a second read.
const NUDGE: u32 = 200;

/// What was on screen at one moment.
#[derive(Clone, Copy, Debug)]
struct Stop {
    at: f64,
    first: u32,
    last: u32,
}

struct Piece {
    secs: f32,
    chars: f32,
    /// Characters that fit on the screen.
    screen: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed {
    /// Characters read per second.
    pub cps: f32,
    /// Characters on a typical screen.
    pub screen: f32,
}

#[derive(Default)]
pub struct Pace {
    /// Seconds, including time the program spent asleep.
    pub clock: f64,
    now: Option<Stop>,
    /// Whether `now` has been dealt with.
    stood: bool,
    /// Where the page stood still last, and where the current stretch began.
    rest: Option<Stop>,
    from: Option<Stop>,
    /// The end of the text that had been read when the current stretch began.
    read: u32,
    pieces: Vec<Piece>,
}

impl Pace {
    /// The reader is doing something else. What has been measured so far is kept.
    pub fn pause(&mut self) {
        (self.now, self.rest, self.from) = (None, None, None);
    }

    /// Forget everything measured so far.
    pub fn restart(&mut self) {
        *self = Pace { clock: self.clock, ..Pace::default() };
    }

    /// Called with the text on screen, as often as wanted. Returns the speed once it is
    /// known well enough.
    pub fn see(&mut self, first: u32, last: u32) -> Option<Speed> {
        let new = Stop { at: self.clock, first, last };
        let Some(now) = &mut self.now else {
            self.now = Some(new);
            return None;
        };
        // Several turns of the wheel in a row are one movement.
        let stood = !self.stood && new.at - now.at >= REST;
        if now.first == first {
            now.last = last;
            let now = *now;
            self.stood |= stood;
            return if stood { self.stood(now) } else { None };
        }
        let was = std::mem::replace(now, new);
        self.stood = false;
        if stood { self.stood(was) } else { None }
    }

    fn stood(&mut self, s: Stop) -> Option<Speed> {
        // The time before the first movement is unknown, since the page was already open.
        let rest = self.rest.replace(s)?;
        let jumped = s.first > rest.last.saturating_add(SLACK) || s.last < rest.first;
        if jumped || s.first + NUDGE < rest.first || self.from.is_some_and(|f| s.first < f.first) {
            // How much of this screen will be read before it moves is unknown, so start with
            // the next one.
            self.from = None;
            return None;
        }
        let Some(from) = self.from else {
            (self.from, self.read) = (Some(s), rest.last);
            return None;
        };
        let secs = s.at - from.at;
        if secs < PIECE || s.first == from.first {
            return None;
        }
        // Some move the page as they read, and have read what left at the top. Others read to
        // the bottom first, and have read what came in there. Halfway suits both.
        let (left, came) = (s.first - from.first, rest.last.saturating_sub(self.read));
        (self.from, self.read) = (Some(s), rest.last);
        let p = Piece { secs: secs as f32, chars: (left + came) as f32 / 2.0, screen: s.last.saturating_sub(s.first) as f32 };
        if !READING.contains(&(p.chars / p.secs)) {
            return None;
        }
        self.pieces.push(p);
        if self.pieces.len() > 40 {
            self.pieces.remove(0);
        }
        self.speed()
    }

    fn speed(&self) -> Option<Speed> {
        let mut v: Vec<f32> = self.pieces.iter().map(|p| p.chars / p.secs).collect();
        v.sort_by(f32::total_cmp);
        let mid = v[v.len() / 2];
        // A break makes a stretch look far slower than the others, skimming far faster.
        let good: Vec<&Piece> = self.pieces.iter().filter(|p| (mid * 0.4..=mid * 2.5).contains(&(p.chars / p.secs))).collect();
        let n = good.len() as f32;
        let (secs, chars) = good.iter().fold((0.0, 0.0), |a, p| (a.0 + p.secs, a.1 + p.chars));
        if n < 2.0 || secs < SOON {
            return None;
        }
        let cps = chars / secs;
        // How far off the result may still be, as a part of it.
        let off = (good.iter().map(|p| (p.chars - cps * p.secs).powi(2)).sum::<f32>() * n / (n - 1.0)).sqrt() / chars;
        let sure = n >= 4.0 && off < 0.1 || secs >= LATE;
        sure.then(|| Speed { cps, screen: good.iter().map(|p| p.screen).sum::<f32>() / n })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: u32 = 1600;

    /// Small repeatable random numbers from 0 to 1.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 40) as f64 / (1u64 << 24) as f64
        }
    }

    struct Reader {
        p: Pace,
        at: u32,
        found: Option<Speed>,
        d: Dice,
        to_bottom: bool,
    }
    impl Reader {
        fn new(seed: u64) -> Reader {
            let mut p = Pace::default();
            p.see(0, SCREEN);
            p.clock = 1.5;
            p.see(0, SCREEN);
            Reader { p, at: 0, found: None, d: Dice(seed), to_bottom: seed % 2 == 1 }
        }
        /// Wait, then move by some characters over a third of a second.
        fn go(&mut self, secs: f64, chars: i64) {
            self.p.clock += secs - 0.3;
            for k in 1..=6 {
                self.p.clock += 0.05;
                let at = (self.at as i64 + chars * k / 6).max(0) as u32;
                self.found = self.found.or(self.p.see(at, at + SCREEN));
            }
            self.at = (self.at as i64 + chars).max(0) as u32;
            // The app looks once more when it saves the new place.
            self.p.clock += 1.5;
            self.found = self.found.or(self.p.see(self.at, self.at + SCREEN));
            self.p.clock -= 1.5;
        }
        /// Read at a speed, moving about so many characters at a time, unevenly.
        fn read(&mut self, cps: f64, by: f64, most: f64) -> f64 {
            let start = self.p.clock;
            let mut came = by;
            while self.found.is_none() && self.p.clock - start < most {
                let move_by = (by * (0.6 + 0.8 * self.d.roll())).min(SCREEN as f64);
                // Either what is about to leave has been read, or what came in last.
                let chars = if self.to_bottom { std::mem::replace(&mut came, move_by) } else { move_by };
                let secs = chars / cps * (0.75 + 0.5 * self.d.roll());
                self.go(secs.max(0.4), move_by as i64);
            }
            self.p.clock - start
        }
    }

    #[test]
    fn learns_from_every_way_of_moving() {
        let mut all = vec![(vec![], vec![]); 6];
        for seed in 0..400 {
            // A few lines at a time, half a screen, a whole screen, and fast and slow readers.
            for (k, (by, cps)) in [(130.0, 22.0), (400.0, 22.0), (800.0, 15.0), (1550.0, 25.0), (1550.0, 40.0), (200.0, 8.0)].into_iter().enumerate() {
                let mut r = Reader::new(seed);
                let took = r.read(cps, by, 600.0);
                all[k].0.push(took);
                all[k].1.push(r.found.unwrap().cps as f64 / cps);
                assert_eq!(r.found.unwrap().screen, SCREEN as f32);
            }
        }
        for (k, (mut took, mut got)) in all.into_iter().enumerate() {
            took.sort_by(f64::total_cmp);
            got.sort_by(f64::total_cmp);
            // Nine in ten readers get a pace that is right to within a seventh.
            assert!(got[20] > 0.85 && got[380] < 1.16 && got[0] > 0.75 && got[399] < 1.3, "way {k}: from {:.2} to {:.2}", got[0], got[399]);
            assert!(took[0] > 85.0 && took[200] < 290.0 && took[399] < 360.0, "way {k}: {:.0} to {:.0} s", took[0], took[399]);
        }
    }

    #[test]
    fn leaves_out_breaks_jumps_and_skimming() {
        for seed in 0..60 {
            let mut r = Reader::new(seed);
            r.read(22.0, 500.0, 40.0);
            // Off to make tea.
            r.go(400.0, 500);
            r.read(22.0, 500.0, 30.0);
            // To another chapter, and back.
            r.go(5.0, 90_000);
            r.go(5.0, -90_000);
            r.read(22.0, 500.0, 30.0);
            // Leafing through, a second and a half a page.
            for _ in 0..25 {
                r.go(1.5, 1500);
            }
            // Back up to read something again.
            r.go(6.0, -700);
            r.read(22.0, 500.0, 600.0);
            let got = r.found.expect("nothing learned").cps / 22.0;
            assert!((0.75..1.3).contains(&got), "seed {seed}: {got:.2} times the real speed");
        }
    }

    #[test]
    fn needs_real_reading() {
        let mut r = Reader::new(1);
        for _ in 0..200 {
            r.go(1.5, 1500);
        }
        assert!(r.found.is_none(), "learned from leafing through");
        for _ in 0..50 {
            r.go(900.0, 1500);
        }
        assert!(r.found.is_none(), "learned from an open book nobody was reading");
        // Looking away after every page leaves nothing to measure, but does no harm.
        for _ in 0..50 {
            r.go(60.0, 1500);
            r.p.pause();
        }
        assert!(r.found.is_none());
    }
}
