//! Turns bytes of unknown encoding into text.

use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};

pub static CP1252: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{8D}', '\u{017D}', '\u{8F}', '\u{90}',
    '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{9D}', '\u{017E}', '\u{0178}',
];

pub fn cp1252(c: u8) -> char {
    if (0x80..0xA0).contains(&c) { CP1252[c as usize - 0x80] } else { c as char }
}

/// Decode with a Windows code page. Unknown pages fall back to Western European.
pub fn codepage(b: &[u8], cp: u32) -> String {
    if cp == 1252 || b.is_empty() {
        return b.iter().map(|&c| cp1252(c)).collect();
    }
    // SAFETY: both calls receive valid slices, and the second is sized by the first.
    unsafe {
        let n = MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None);
        if n <= 0 {
            return codepage(b, 1252);
        }
        let mut w = vec![0u16; n as usize];
        MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w));
        String::from_utf16_lossy(&w)
    }
}

fn label(l: &str) -> Option<u32> {
    let l = l.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
    Some(match l.as_str() {
        "utf-8" | "utf8" => 65001,
        "iso-8859-1" | "latin1" | "us-ascii" | "ascii" | "windows-1252" | "cp1252" => 1252,
        "shift_jis" | "shift-jis" | "sjis" | "x-sjis" | "windows-31j" => 932,
        "gb2312" | "gbk" | "x-gbk" => 936,
        "gb18030" => 54936,
        "big5" | "big5-hkscs" => 950,
        "euc-kr" | "ks_c_5601-1987" => 949,
        "euc-jp" => 51932,
        "koi8-r" => 20866,
        "koi8-u" => 21866,
        "macintosh" => 10000,
        _ => {
            let n = l.trim_start_matches(|c: char| !c.is_ascii_digit());
            if l.starts_with("windows-") || l.starts_with("cp") {
                n.parse().ok()?
            } else if l.starts_with("iso-8859-") {
                28590 + l["iso-8859-".len()..].parse::<u32>().ok()?
            } else {
                return None;
            }
        }
    })
}

fn declared(b: &[u8]) -> Option<u32> {
    let head = String::from_utf8_lossy(&b[..b.len().min(1024)]).to_ascii_lowercase();
    for key in ["encoding=", "charset="] {
        if let Some(i) = head.find(key) {
            let v = head[i + key.len()..].trim_start_matches(['"', '\'']);
            let end = v.find(['"', '\'', '>', ';', ' ', '?', '/']).unwrap_or(v.len());
            if let Some(cp) = label(&v[..end]) {
                return Some(cp);
            }
        }
    }
    None
}

fn utf16(b: &[u8], big: bool) -> String {
    let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) }).collect();
    String::from_utf16_lossy(&u)
}

/// Pick a legacy encoding for text that carries no label, by checking which multi-byte
/// scheme the high bytes fit.
fn guess(b: &[u8]) -> u32 {
    let b = &b[..b.len().min(64 << 10)];
    let (mut sj, mut sj_bad, mut gb, mut gb_bad, mut kana, mut hi) = (0, 0, 0, 0, 0, 0);
    let mut i = 0;
    while i + 1 < b.len() {
        let (a, c) = (b[i], b[i + 1]);
        if a < 0x80 {
            i += 1;
            continue;
        }
        hi += 1;
        if matches!(a, 0x81..=0x9F | 0xE0..=0xFC) && matches!(c, 0x40..=0x7E | 0x80..=0xFC) {
            sj += 1;
            kana += (a == 0x82 || a == 0x83) as i32;
        } else {
            sj_bad += 1;
        }
        if matches!(a, 0x81..=0xFE) && matches!(c, 0x40..=0x7E | 0x80..=0xFE) {
            gb += 1;
            i += 2;
        } else {
            gb_bad += 1;
            i += 1;
        }
    }
    if hi < 8 {
        return 1252;
    }
    if kana * 5 > sj && sj_bad * 20 < sj {
        return 932;
    }
    // Two high bytes in a row are rare in Western text and the rule in Chinese.
    let pairs = b.windows(2).filter(|w| w[0] >= 0xB0 && w[1] >= 0xA1).count() as i32;
    if gb_bad * 20 < gb && pairs * 2 > gb {
        let cyr = b.iter().filter(|c| **c >= 0xC0).count() as i32;
        let spaces = b.iter().filter(|c| **c == b' ').count() as i32;
        // Cyrillic is also made of paired high bytes, but it has spaces between words.
        return if cyr * 10 > hi * 9 && spaces * 12 > cyr { 1251 } else { 936 };
    }
    1252
}

pub fn decode(b: Vec<u8>) -> String {
    match b.as_slice() {
        [0xEF, 0xBB, 0xBF, r @ ..] => return String::from_utf8_lossy(r).into_owned(),
        [0xFF, 0xFE, r @ ..] => return utf16(r, false),
        [0xFE, 0xFF, r @ ..] => return utf16(r, true),
        [b'<', 0, ..] => return utf16(&b, false),
        [0, b'<', ..] => return utf16(&b, true),
        _ => {}
    }
    match String::from_utf8(b) {
        Ok(s) => s,
        Err(e) => {
            let b = e.into_bytes();
            match declared(&b) {
                // Labelled UTF-8 but slightly broken: keep the good parts.
                Some(65001) => String::from_utf8_lossy(&b).into_owned(),
                Some(cp) => codepage(&b, cp),
                None => codepage(&b, guess(&b)),
            }
        }
    }
}
