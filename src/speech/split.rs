//! Cuts a book into pieces that are read aloud one at a time.

use crate::doc::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Utter {
    pub start: u32,
    pub end: u32,
    pub text: String,
    /// Document position of every UTF-16 unit in `text`.
    pub map: Vec<u32>,
    /// Silence afterwards, in seconds.
    pub pause: f32,
}

const SHORT: u32 = 24;
const LONG: u32 = 280;

fn closes(c: u16) -> bool {
    matches!(c, 0x22 | 0x27 | 0x29 | 0x5D | 0x2019 | 0x201D | 0xBB | 0x300D | 0x300F | 0xFF09)
}

fn stops(c: u16) -> bool {
    matches!(c, 0x2E | 0x21 | 0x3F | 0x2026 | 0x3002 | 0xFF01 | 0xFF1F)
}

fn abbreviation(t: &[u16], dot: usize) -> bool {
    let mut a = dot;
    while a > 0 && t[a - 1] < 128 && (t[a - 1] as u8).is_ascii_alphabetic() {
        a -= 1;
    }
    let w = String::from_utf16_lossy(&t[a..dot]);
    // Initials such as "J. R. R.", but not the pronoun at the end of a sentence.
    if w.len() == 1 && w != "I" && w.as_bytes()[0].is_ascii_uppercase() {
        return true;
    }
    matches!(
        w.as_str(),
        "Mr" | "Mrs" | "Ms" | "Dr" | "St" | "Prof" | "Rev" | "Gen" | "Col" | "Capt" | "Lt" | "Sgt" | "Sr" | "Jr" | "Messrs" | "Mme" | "Mlle" | "Hon" | "vs" | "No" | "Vol" | "Fig" | "pp" | "cf" | "viz"
    )
}

/// Sentence ranges inside a block.
fn sentences(d: &Doc, b: &Block) -> Vec<(u32, u32)> {
    let t = &d.text[b.start as usize..b.end as usize];
    let space = |c: u16| matches!(c, 32 | 10 | 9 | 0xA0 | 0x3000);
    let mut cuts = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let c = t[i];
        if c == 10 || c == 9 && b.kind == Kind::Row {
            cuts.push(i + 1);
        } else if stops(c) {
            let mut j = i + 1;
            while j < t.len() && (stops(t[j]) || closes(t[j])) {
                j += 1;
            }
            let wide = matches!(c, 0x3002 | 0xFF01 | 0xFF1F);
            let next = t[j..].iter().position(|c| !space(*c)).map(|n| t[j + n]);
            let lower = next.and_then(|n| char::from_u32(n as u32)).is_some_and(char::is_lowercase);
            let gap = j < t.len() && space(t[j]);
            if wide || gap && !lower && !(c == 0x2E && j == i + 1 && abbreviation(t, i)) {
                cuts.push(j);
            }
            i = j;
            continue;
        }
        i += 1;
    }
    cuts.push(t.len());
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut from = 0;
    for c in cuts {
        let (mut a, mut z) = (from, c);
        while a < z && space(t[a]) {
            a += 1;
        }
        while z > a && space(t[z - 1]) {
            z -= 1;
        }
        from = c;
        if a == z {
            continue;
        }
        // Very short pieces sound clipped on their own.
        if let Some(l) = out.last_mut()
            && (l.1 - l.0 < SHORT || (z - a) as u32 <= SHORT / 2)
            && z as u32 - l.0 < LONG
        {
            l.1 = z as u32;
        } else {
            out.push((a as u32, z as u32));
        }
    }
    // Very long ones delay the first sound, so break them at a clause.
    let mut fine = Vec::with_capacity(out.len());
    for (mut a, z) in out {
        while z - a > LONG {
            let win = &t[a as usize + 80..(a + LONG) as usize];
            let at = |set: &[u16]| win.windows(2).rposition(|w| set.contains(&w[0]) && (space(w[1]) || w[0] > 0x3000));
            let Some(k) = at(&[0x3B, 0x3A, 0x2014]).or_else(|| at(&[0x2C, 0xFF0C, 0x3001])).or_else(|| win.iter().rposition(|c| space(*c))) else { break };
            let cut = a + 80 + k as u32 + 1;
            fine.push((a, cut));
            a = cut;
            while a < z && space(t[a as usize]) {
                a += 1;
            }
        }
        fine.push((a, z));
    }
    fine.into_iter().map(|(a, z)| (a + b.start, z + b.start)).collect()
}

fn readable(b: &Block) -> bool {
    matches!(b.kind, Kind::Para | Kind::Heading(_) | Kind::Row)
}

fn build(d: &Doc, i: usize, a: u32, z: u32, last: bool) -> Option<Utter> {
    let mut u: Vec<u16> = Vec::with_capacity((z - a) as usize);
    let mut map = Vec::with_capacity((z - a) as usize);
    let spans = d.spans_of(i);
    let mut s = spans.partition_point(|s| s.end <= a);
    for p in a..z {
        while spans.get(s).is_some_and(|s| s.end <= p) {
            s += 1;
        }
        // Note numbers and pictures are not part of the sentence.
        if let Some(s) = spans.get(s).filter(|s| s.start <= p)
            && (s.flags & IMAGE != 0 || s.flags & SUP != 0 && s.link != NONE)
        {
            continue;
        }
        let c = match d.text[p as usize] {
            10 | 9 | 0xA0 => 32,
            0xAD | OBJ | 0x200B => continue,
            c => c,
        };
        if c == 32 && u.last().is_none_or(|l| *l == 32) {
            continue;
        }
        u.push(c);
        map.push(p);
    }
    let text = String::from_utf16_lossy(&u);
    if !text.chars().any(char::is_alphanumeric) {
        return None;
    }
    let head = matches!(d.blocks[i].kind, Kind::Heading(_));
    Some(Utter { start: a, end: z, text, map, pause: if head { 0.7 } else if last { 0.45 } else { 0.18 } })
}

/// The first piece that ends after `from`.
pub fn next(d: &Doc, from: u32) -> Option<Utter> {
    let mut i = d.block_at(from);
    while i < d.blocks.len() {
        let b = &d.blocks[i];
        if readable(b) && b.end > from {
            let v = sentences(d, b);
            for (k, (a, z)) in v.iter().enumerate() {
                if *z > from
                    && let Some(u) = build(d, i, *a, *z, k + 1 == v.len())
                {
                    return Some(u);
                }
            }
        }
        i += 1;
    }
    None
}

/// Start of the piece before the one at `at`.
pub fn before(d: &Doc, at: u32) -> Option<u32> {
    let mut i = d.block_at(at);
    loop {
        let b = &d.blocks[i];
        if readable(b)
            && let Some(s) = sentences(d, b).iter().rev().find(|s| s.0 < at && build(d, i, s.0, s.1, false).is_some())
        {
            return Some(s.0);
        }
        i = i.checked_sub(1)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::text::html;

    fn all(s: &str) -> Vec<String> {
        let d = html(s, "x");
        let mut v = Vec::new();
        let mut at = 0;
        while let Some(u) = next(&d, at) {
            assert_eq!(u.map.len(), u.text.encode_utf16().count());
            at = u.end;
            v.push(u.text);
        }
        v
    }

    #[test]
    fn splitting() {
        assert_eq!(
            all("<p>Mr. Darcy walked off to the garden. Did she follow him there? \u{201C}Never in my life!\u{201D} she cried out loud. J. R. Smith was pleased with 3.5 points.</p><p>Next one.</p>"),
            [
                "Mr. Darcy walked off to the garden.",
                "Did she follow him there?",
                "\u{201C}Never in my life!\u{201D} she cried out loud.",
                "J. R. Smith was pleased with 3.5 points.",
                "Next one."
            ]
        );
    }

    #[test]
    fn notes_rules_and_pictures_are_skipped() {
        assert_eq!(all("<p>A fact of some interest<sup><a href='#n'>12</a></sup> and more of it.</p><hr/><p>* * *</p><p><img src='x'/></p><p id='n'>End of the text.</p>"), ["A fact of some interest and more of it.", "End of the text."]);
    }

    #[test]
    fn long_sentences_break_at_clauses() {
        let s = format!("<p>{}the end.</p>", "and so it went on for a good while, ".repeat(20));
        let v = all(&s);
        assert!(v.len() > 2 && v.iter().all(|u| u.len() <= 290), "{v:?}");
        assert!(v[0].ends_with(','));
    }

    #[test]
    fn going_back() {
        let d = html("<p>One sentence that is long enough. Two sentence that is long enough.</p><p>Three.</p>", "x");
        let three = d.blocks[1].start;
        let two = before(&d, three).unwrap();
        assert!(next(&d, two).unwrap().text.starts_with("Two"));
        assert_eq!(before(&d, two), Some(0));
        assert_eq!(before(&d, 0), None);
    }
}
