//! Rebuilds assets/icon.ico from assets/icon.svg. Run from the project folder.
use quire::gfx::*;
fn png(s: u32, bgra: &[u8]) -> Vec<u8> {
    let mut raw = Vec::new();
    for row in bgra.chunks_exact(s as usize * 4) {
        raw.push(0);
        raw.extend(row.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]));
    }
    let mut z = libdeflater::Compressor::new(libdeflater::CompressionLvl::best());
    let mut data = vec![0; z.zlib_compress_bound(raw.len())];
    let n = z.zlib_compress(&raw, &mut data).unwrap();
    let mut o = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |k: &[u8], d: &[u8]| {
        o.extend((d.len() as u32).to_be_bytes());
        let body = [k, d].concat();
        o.extend(&body);
        o.extend(libdeflater::crc32(&body).to_be_bytes());
    };
    let mut head = [s.to_be_bytes(), s.to_be_bytes()].concat();
    head.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &data[..n]);
    chunk(b"IEND", &[]);
    o
}

fn main() {
    let svg = std::fs::read("assets/icon.svg").unwrap();
    let g = Gfx::new(None, dwrite().unwrap(), (16, 16), 1.0).unwrap();
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
    let mut images = Vec::new();
    for s in sizes {
        // Draw large and reduce, which keeps thin lines clean at small sizes.
        let big = g.svg(&svg, |_, _| (s * 4, s * 4)).unwrap();
        let mut px = vec![0u8; (s * s * 4) as usize];
        for y in 0..s {
            for x in 0..s {
                for c in 0..4 {
                    let mut v = 0u32;
                    for (dx, dy) in (0..16).map(|i| (i % 4, i / 4)) {
                        v += big.data[(((y * 4 + dy) * s * 4 + x * 4 + dx) * 4 + c) as usize] as u32;
                    }
                    px[((y * s + x) * 4 + c) as usize] = (v / 16) as u8;
                }
            }
        }
        // Icons want straight alpha.
        for p in px.as_chunks_mut::<4>().0 {
            let a = p[3] as u32;
            if a > 0 {
                (0..3).for_each(|i| p[i] = (p[i] as u32 * 255 / a).min(255) as u8);
            }
        }
        if s >= 64 {
            images.push(png(s, &px));
            continue;
        }
        let mut b = Vec::new();
        b.extend(40u32.to_le_bytes());
        b.extend(s.to_le_bytes());
        b.extend((s * 2).to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(32u16.to_le_bytes());
        b.extend([0u8; 24]);
        for y in (0..s).rev() {
            b.extend(&px[(y * s * 4) as usize..((y + 1) * s * 4) as usize]);
        }
        b.resize(b.len() + (s.div_ceil(32) * 4 * s) as usize, 0);
        images.push(b);
    }
    let mut o = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut at = 6 + 16 * sizes.len() as u32;
    for (s, b) in sizes.iter().zip(&images) {
        o.extend([*s as u8, *s as u8, 0, 0, 1, 0, 32, 0]);
        o.extend((b.len() as u32).to_le_bytes());
        o.extend(at.to_le_bytes());
        at += b.len() as u32;
    }
    images.iter().for_each(|b| o.extend(b));
    std::fs::write("assets/icon.ico", o).unwrap();
}
