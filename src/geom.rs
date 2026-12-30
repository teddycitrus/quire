//! Small value types shared by drawing code.

use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn has(&self, p: (f32, f32)) -> bool {
        p.0 >= self.x && p.0 < self.right() && p.1 >= self.y && p.1 < self.bottom()
    }
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        rect(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    pub fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.right(), bottom: self.bottom() }
    }
    /// Split off the top `h`, returning it and shrinking self.
    pub fn take_top(&mut self, h: f32) -> Rect {
        let r = rect(self.x, self.y, self.w, h);
        self.y += h;
        self.h = (self.h - h).max(0.0);
        r
    }
    pub fn take_left(&mut self, w: f32) -> Rect {
        let r = rect(self.x, self.y, w, self.h);
        self.x += w;
        self.w = (self.w - w).max(0.0);
        r
    }
    pub fn take_right(&mut self, w: f32) -> Rect {
        self.w = (self.w - w).max(0.0);
        rect(self.x + self.w, self.y, w, self.h)
    }
}

/// 0xAARRGGBB, not premultiplied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Color(pub u32);

pub const fn rgb(v: u32) -> Color {
    Color(0xFF00_0000 | v)
}

impl Color {
    fn ch(self, s: u32) -> f32 {
        (self.0 >> s & 255) as f32
    }
    pub fn f(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.ch(16) / 255.0, g: self.ch(8) / 255.0, b: self.ch(0) / 255.0, a: self.ch(24) / 255.0 }
    }
    pub fn mix(self, o: Color, t: f32) -> Color {
        let m = |s| ((self.ch(s) + (o.ch(s) - self.ch(s)) * t).round() as u32) << s;
        Color(m(0) | m(8) | m(16) | m(24))
    }
    pub fn alpha(self, a: f32) -> Color {
        Color(self.0 & 0xFF_FFFF | ((self.ch(24) * a) as u32) << 24)
    }
    /// Relative luminance, 0 to 1.
    pub fn lum(self) -> f32 {
        let l = |s| {
            let c = self.ch(s) / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * l(16) + 0.7152 * l(8) + 0.0722 * l(0)
    }
    pub fn contrast(self, o: Color) -> f32 {
        let (a, b) = (self.lum(), o.lum());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    pub fn is_dark(self) -> bool {
        self.lum() < 0.18
    }
    pub fn colorref(self) -> u32 {
        (self.0 & 255) << 16 | self.0 & 0xFF00 | self.0 >> 16 & 255
    }
    pub fn from_hsv(h: f32, s: f32, v: f32) -> Color {
        let f = |n: f32| {
            let k = (n + h / 60.0) % 6.0;
            ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u32
        };
        rgb(f(5.0) << 16 | f(3.0) << 8 | f(1.0))
    }
    pub fn to_hsv(self) -> (f32, f32, f32) {
        let (r, g, b) = (self.ch(16) / 255.0, self.ch(8) / 255.0, self.ch(0) / 255.0);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let d = mx - mn;
        let h = if d == 0.0 {
            0.0
        } else if mx == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if mx == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        (h, if mx == 0.0 { 0.0 } else { d / mx }, mx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colours() {
        for c in [0x123456, 0xFF0000, 0x00FF80, 0xFFFFFF, 0, 0x808080] {
            let (h, s, v) = rgb(c).to_hsv();
            assert_eq!(Color::from_hsv(h, s, v), rgb(c));
        }
        assert_eq!(rgb(0).mix(rgb(0xFFFFFF), 0.5), rgb(0x808080));
        assert!((rgb(0).contrast(rgb(0xFFFFFF)) - 21.0).abs() < 0.01);
        assert_eq!(rgb(0x112233).colorref(), 0x332211);
    }
}
