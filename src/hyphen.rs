//! Knuth-Liang hyphenation.

use std::cell::RefCell;
use std::rc::Rc;

include!(concat!(env!("OUT_DIR"), "/patterns.rs"));

pub struct Hyphenator {
    /// Open addressed edge table: key is `node << 16 | character`, value is the child.
    keys: Vec<u64>,
    vals: Vec<u32>,
    /// Priorities per node: offset into `prio` and length, or (0, 0).
    marks: Vec<(u32, u8)>,
    prio: Vec<u8>,
    right: usize,
}

const EMPTY: u64 = u64::MAX;

fn slot(k: u64, mask: usize) -> usize {
    (k.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize & mask
}

impl Hyphenator {
    /// The hyphenator for a language tag, or `None` when there are no patterns for it.
    /// Books without a language are assumed to be English.
    pub fn for_language(lang: &str) -> Option<Rc<Hyphenator>> {
        thread_local!(static LAST: RefCell<Option<(&'static str, Rc<Hyphenator>)>> = const { RefCell::new(None) });
        let l = if lang.is_empty() { "en" } else { lang.split(['-', '_']).next()? };
        let (name, size, data) = PATTERNS.iter().find(|p| p.0 == l)?;
        LAST.with_borrow_mut(|c| {
            if let Some((n, h)) = c
                && n == name
            {
                return Some(h.clone());
            }
            let text = String::from_utf8(crate::zip::inflate(data, *size)?).ok()?;
            let h = Rc::new(Hyphenator::new(&text, if *name == "en" { 3 } else { 2 }));
            *c = Some((name, h.clone()));
            Some(h)
        })
    }

    fn new(patterns: &str, right: usize) -> Hyphenator {
        let edges = patterns.len();
        let cap = (edges * 2).next_power_of_two();
        let mut h = Hyphenator { keys: vec![EMPTY; cap], vals: vec![0; cap], marks: vec![(0, 0)], prio: Vec::new(), right };
        for p in patterns.lines() {
            let mut node = 0u32;
            let from = h.prio.len();
            h.prio.push(0);
            for c in p.encode_utf16() {
                if (0x30..0x3A).contains(&c) {
                    *h.prio.last_mut().unwrap() = c as u8 - 0x30;
                } else {
                    node = h.child_or_insert(node, c);
                    h.prio.push(0);
                }
            }
            h.marks[node as usize] = (from as u32, (h.prio.len() - from) as u8);
        }
        h
    }

    fn child(&self, node: u32, c: u16) -> Option<u32> {
        let k = (node as u64) << 16 | c as u64;
        let mask = self.keys.len() - 1;
        let mut i = slot(k, mask);
        loop {
            if self.keys[i] == k {
                return Some(self.vals[i]);
            }
            if self.keys[i] == EMPTY {
                return None;
            }
            i = (i + 1) & mask;
        }
    }

    fn child_or_insert(&mut self, node: u32, c: u16) -> u32 {
        let k = (node as u64) << 16 | c as u64;
        let mask = self.keys.len() - 1;
        let mut i = slot(k, mask);
        while self.keys[i] != EMPTY {
            if self.keys[i] == k {
                return self.vals[i];
            }
            i = (i + 1) & mask;
        }
        let n = self.marks.len() as u32;
        self.keys[i] = k;
        self.vals[i] = n;
        self.marks.push((0, 0));
        n
    }

    /// Append every offset in `text` where a word may be split.
    pub fn points(&self, text: &[u16], out: &mut Vec<u32>) {
        let is_letter = |c: u16| char::from_u32(c as u32).is_some_and(char::is_alphabetic);
        let mut word: Vec<u16> = Vec::with_capacity(32);
        let mut score: Vec<u8> = Vec::with_capacity(32);
        let mut i = 0;
        while i < text.len() {
            if !is_letter(text[i]) {
                i += 1;
                continue;
            }
            let from = i;
            while i < text.len() && is_letter(text[i]) {
                i += 1;
            }
            let n = i - from;
            // Skip short words, and words that already offer a break or were split by hand.
            if !(6..60).contains(&n) || matches!(text.get(i), Some(0x2D | 0xAD)) || from > 0 && matches!(text[from - 1], 0x2D | 0xAD) {
                continue;
            }
            word.clear();
            word.push(b'.' as u16);
            word.extend(
                text[from..i].iter().map(|&c| if c < 0x80 { (c as u8).to_ascii_lowercase() as u16 } else { char::from_u32(c as u32).and_then(|c| c.to_lowercase().next()).map_or(c, |l| l as u16) }),
            );
            word.push(b'.' as u16);
            score.clear();
            score.resize(word.len() + 1, 0);
            for s in 0..word.len() {
                let mut node = 0;
                for &c in &word[s..] {
                    let Some(k) = self.child(node, c) else { break };
                    node = k;
                    let (at, len) = self.marks[node as usize];
                    for (j, p) in self.prio[at as usize..at as usize + len as usize].iter().enumerate() {
                        score[s + j] = score[s + j].max(*p);
                    }
                }
            }
            for k in 2..=n - self.right {
                if score[k + 1] & 1 == 1 {
                    out.push((from + k) as u32);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn split(lang: &str, w: &str) -> String {
        let h = Hyphenator::for_language(lang).unwrap();
        let t: Vec<u16> = w.encode_utf16().collect();
        let mut p = Vec::new();
        h.points(&t, &mut p);
        let mut s = String::new();
        for (i, c) in t.iter().enumerate() {
            if p.contains(&(i as u32)) {
                s.push('-');
            }
            s.push(char::from_u32(*c as u32).unwrap());
        }
        s
    }
    #[test]
    fn known_words() {
        assert_eq!(split("en-gb", "hyphenation"), "hy-phen-ation");
        assert_eq!(split("", "The Supercalifragilistic computer."), "The Su-per-cal-ifrag-ilis-tic com-puter.");
        assert_eq!(split("de", "Silbentrennung"), "Sil-ben-tren-nung");
        assert_eq!(split("en", "well-known short"), "well-known short");
        assert!(Hyphenator::for_language("zh").is_none());
    }
}
