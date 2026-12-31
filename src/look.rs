//! How the page looks. Everything here can be changed by the reader.

use crate::doc::Doc;
use crate::geom::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub font: String,
    /// In DIPs.
    pub size: f32,
    pub weight: u16,
    /// Line height as a multiple of the text size.
    pub line: f32,
    /// In ems. `None` follows the book.
    pub para: Option<f32>,
    pub indent: Option<f32>,
    pub letter: f32,
    pub justify: bool,
    pub hyphenate: bool,
    /// Column width in ems.
    pub width: f32,
    pub paged: bool,
    pub spread: bool,
    /// For fixed pages only.
    pub zoom: f32,
    pub theme: usize,
    pub custom: (Color, Color),
    /// 0 is softest, 1 is as strong as the theme allows.
    pub contrast: f32,
    /// 0 is neutral, 1 is candle light.
    pub warmth: f32,
    /// Dims the whole window, pictures included.
    pub brightness: f32,
    /// Invert fixed pages in dark themes.
    pub invert: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look {
            font: "Sitka Text".into(),
            size: 20.0,
            weight: 400,
            line: 1.55,
            para: None,
            indent: None,
            letter: 0.0,
            justify: false,
            hyphenate: true,
            width: 34.0,
            paged: false,
            spread: true,
            zoom: 1.0,
            theme: 0,
            custom: (rgb(0xF3F0E8), rgb(0x2A2A28)),
            contrast: 0.85,
            warmth: 0.0,
            brightness: 1.0,
            invert: true,
        }
    }
}

/// The part of the look that belongs to the light in the room. Day and night each have one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub theme: usize,
    pub custom: (Color, Color),
    pub contrast: f32,
    pub warmth: f32,
    pub brightness: f32,
}

impl Light {
    pub fn day() -> Light {
        Look::default().light()
    }
    /// For a dark room: dark page, softer and warmer text, everything a little dimmer.
    pub fn night() -> Light {
        Light { theme: 5, custom: (rgb(0x14110D), rgb(0xCDBFA8)), contrast: 0.7, warmth: 0.35, brightness: 0.8 }
    }
}

pub const LOW_BRIGHTNESS: f32 = 0.35;
/// Book text is moved away from the page colour until it reaches this.
pub const LEAST_CONTRAST: f32 = 3.0;

pub struct Theme {
    pub name: &'static str,
    pub page: Color,
    pub ink: Color,
}

/// Page and strongest ink. The contrast setting softens the ink toward the page.
pub const THEMES: [Theme; 7] = [
    Theme { name: "White", page: rgb(0xFFFFFF), ink: rgb(0x000000) },
    Theme { name: "Paper", page: rgb(0xF4F1EA), ink: rgb(0x14120E) },
    Theme { name: "Sepia", page: rgb(0xEBDDC1), ink: rgb(0x2B1A08) },
    Theme { name: "Mist", page: rgb(0xD8DEDC), ink: rgb(0x0B1514) },
    Theme { name: "Slate", page: rgb(0x2B3036), ink: rgb(0xF2F5F8) },
    Theme { name: "Night", page: rgb(0x16171A), ink: rgb(0xEDEDEA) },
    Theme { name: "Black", page: rgb(0x000000), ink: rgb(0xFFFFFF) },
];
pub const CUSTOM: usize = THEMES.len();

/// Every colour the app draws with, derived from the page and ink.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub page: Color,
    /// Book text as chosen, unless it would vanish into the page.
    pub text: Color,
    /// Everything around the page. Always legible, even when the reader picks a text
    /// colour that is not, so the way back can be found.
    pub ink: Color,
    pub muted: Color,
    pub faint: Color,
    pub line: Color,
    pub panel: Color,
    pub hover: Color,
    pub press: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub select: Color,
    pub mark: Color,
    pub dark: bool,
}

fn warm(c: Color, w: f32) -> Color {
    let ch = |s: u32, k: f32| (((c.0 >> s & 255) as f32 * (1.0 - k * w)).round() as u32) << s;
    rgb(ch(16, 0.0) | ch(8, 0.16) | ch(0, 0.45))
}

impl Look {
    pub fn light(&self) -> Light {
        Light { theme: self.theme, custom: self.custom, contrast: self.contrast, warmth: self.warmth, brightness: self.brightness }
    }
    pub fn set_light(&mut self, l: Light) {
        (self.theme, self.custom, self.contrast, self.warmth, self.brightness) = (l.theme, l.custom, l.contrast, l.warmth, l.brightness);
    }

    pub fn colors(&self) -> (Color, Color) {
        let (page, ink) = match THEMES.get(self.theme) {
            Some(t) => (t.page, t.ink.mix(t.page, (1.0 - self.contrast) * 0.5)),
            None => self.custom,
        };
        (warm(page, self.warmth), warm(ink, self.warmth))
    }

    pub fn palette(&self) -> Palette {
        let (page, chosen) = self.colors();
        let dark = page.is_dark();
        let ink = if chosen.contrast(page) >= 4.5 {
            chosen
        } else if rgb(0).contrast(page) > rgb(0xFFFFFF).contrast(page) {
            rgb(0)
        } else {
            rgb(0xFFFFFF)
        };
        // Rubric red, the colour scribes used for headings, lifted until it is legible.
        let mut accent = if dark { rgb(0xE08A76) } else { rgb(0xA63A26) };
        let far = if rgb(0).contrast(page) > rgb(0xFFFFFF).contrast(page) { rgb(0) } else { rgb(0xFFFFFF) };
        for _ in 0..24 {
            if accent.contrast(page) >= 4.5 {
                break;
            }
            accent = accent.mix(far, 0.12);
        }
        // Only as far as needed, so dim text for a dark room does not turn bright white.
        let text = (0..=20).map(|i| chosen.mix(ink, i as f32 / 20.0)).find(|c| c.contrast(page) >= LEAST_CONTRAST).unwrap_or(ink);
        let muted = (66..=100).step_by(4).map(|t| page.mix(ink, t as f32 / 100.0)).find(|c| c.contrast(page) >= 4.5).unwrap_or(ink);
        let on = |c: Color| if c.contrast(rgb(0xFFFFFF)) >= 4.5 { rgb(0xFFFFFF) } else { rgb(0x16120F) };
        Palette {
            page,
            text,
            ink,
            muted,
            faint: page.mix(ink, 0.4),
            line: page.mix(ink, 0.14),
            panel: page.mix(ink, if dark { 0.055 } else { 0.03 }),
            hover: page.mix(ink, 0.08),
            press: page.mix(ink, 0.15),
            accent,
            on_accent: on(accent),
            select: page.mix(rgb(if dark { 0x5B8BC9 } else { 0x4C8DDB }), if dark { 0.5 } else { 0.35 }),
            mark: page.mix(rgb(if dark { 0xC79A2B } else { 0xF2C230 }), if dark { 0.38 } else { 0.45 }),
            dark,
        }
    }

    pub fn para(&self, d: &Doc) -> f32 {
        self.para.unwrap_or(if d.indented { 0.0 } else { 0.75 })
    }
    pub fn indent(&self, d: &Doc) -> f32 {
        self.indent.unwrap_or(if d.indented { 1.5 } else { 0.0 })
    }

    /// True when switching between the two needs a new layout and not just new colours.
    pub fn reflows(&self, o: &Look) -> bool {
        let k = |l: &Look| Look { theme: 0, contrast: 0.0, warmth: 0.0, brightness: 1.0, custom: Default::default(), invert: false, ..l.clone() };
        k(self) != k(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_stay_legible_with_any_custom_colours() {
        for page in [0x000000, 0x2A2820, 0x777777, 0x808080, 0xFF0000, 0x00FF00, 0xFFFF00, 0xFFFFFF, 0x3366CC] {
            for text in [0x000000, 0x2A2A28, page, 0x888888, 0xFFFFFF] {
                let p = Look { theme: CUSTOM, custom: (rgb(page), rgb(text)), ..Look::default() }.palette();
                if rgb(text).contrast(rgb(page)) >= LEAST_CONTRAST {
                    assert_eq!(p.text, rgb(text));
                }
                assert!(p.text.contrast(p.page) >= LEAST_CONTRAST, "text {text:06X} vanishes on {page:06X}");
                for (what, c, on) in [("ink", p.ink, p.page), ("muted", p.muted, p.page), ("button", p.on_accent, p.accent)] {
                    assert!(c.contrast(on) >= 4.4, "{what} on {page:06X} with {text:06X}: {}", c.contrast(on));
                }
                assert!(p.accent.contrast(p.page) >= 3.0, "accent on {page:06X}: {}", p.accent.contrast(p.page));
            }
        }
    }
    #[test]
    fn every_theme_is_readable() {
        for (theme, named) in THEMES.iter().enumerate() {
            for (contrast, warmth) in [(0.85, 0.0), (1.0, 1.0), (0.4, 0.0), (0.4, 1.0)] {
                let p = Look { theme, contrast, warmth, ..Look::default() }.palette();
                assert!(p.ink.contrast(p.page) >= 4.5, "{} text {}", named.name, p.ink.contrast(p.page));
                assert!(p.accent.contrast(p.page) >= 4.5, "{} accent", named.name);
                assert!(p.on_accent.contrast(p.accent) >= 4.5, "{} button {}", named.name, p.on_accent.contrast(p.accent));
                assert!(p.muted.contrast(p.page) >= 4.5, "{} muted {}", named.name, p.muted.contrast(p.page));
            }
        }
    }
}
