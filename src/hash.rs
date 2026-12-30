//! A small, fast hash for short strings. The default one resists deliberate collisions,
//! which costs more than the lookups themselves when parsing a book.

use std::hash::{BuildHasherDefault, Hasher};

#[derive(Default, Clone, Copy)]
pub struct Fast(u64);

const K: u64 = 0x517c_c1b7_2722_0a95;

impl Fast {
    fn add(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(K);
    }
}

impl Hasher for Fast {
    fn write(&mut self, b: &[u8]) {
        let (c, rest) = b.as_chunks::<8>();
        c.iter().for_each(|c| self.add(u64::from_le_bytes(*c)));
        if !rest.is_empty() {
            let mut t = [0; 8];
            t[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(t) ^ (rest.len() as u64) << 56);
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.add(v as u64);
    }
    fn write_u32(&mut self, v: u32) {
        self.add(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    fn write_usize(&mut self, v: usize) {
        self.add(v as u64);
    }
    fn finish(&self) -> u64 {
        // The table uses the top bits, the multiplication leaves them well mixed.
        self.0 ^ self.0 >> 32
    }
}

pub type Map<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Fast>>;
pub type Set<K> = std::collections::HashSet<K, BuildHasherDefault<Fast>>;
