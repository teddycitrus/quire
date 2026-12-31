//! Actions and the keys that trigger them. Every binding can be changed.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
#[repr(u8)]
pub enum Action {
    Open,
    Library,
    NextPage,
    PrevPage,
    LineDown,
    LineUp,
    NextChapter,
    PrevChapter,
    Start,
    End,
    GoBack,
    Contents,
    Find,
    FindNext,
    FindPrev,
    Bookmark,
    Text,
    Bigger,
    Smaller,
    NormalSize,
    Wider,
    Narrower,
    Night,
    Theme,
    NextTheme,
    Layout,
    AutoScroll,
    Step,
    Listen,
    NextSentence,
    PrevSentence,
    Faster,
    Slower,
    FullScreen,
    Copy,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Combo {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

const fn k(vk: u16) -> Combo {
    Combo { vk, ctrl: false, shift: false, alt: false }
}
const fn c(vk: u16) -> Combo {
    Combo { vk, ctrl: true, shift: false, alt: false }
}
const fn s(vk: u16) -> Combo {
    Combo { vk, ctrl: false, shift: true, alt: false }
}
const fn a(vk: u16) -> Combo {
    Combo { vk, ctrl: false, shift: false, alt: true }
}

const PGUP: u16 = 0x21;
const PGDN: u16 = 0x22;
const END: u16 = 0x23;
const HOME: u16 = 0x24;
const LEFT: u16 = 0x25;
const UP: u16 = 0x26;
const RIGHT: u16 = 0x27;
const DOWN: u16 = 0x28;
const SPACE: u16 = 0x20;
const PLUS: u16 = 0xBB;
const MINUS: u16 = 0xBD;
const LBR: u16 = 0xDB;
const RBR: u16 = 0xDD;

pub struct Info {
    pub action: Action,
    /// Stable name used in the settings file.
    pub id: &'static str,
    pub label: &'static str,
    pub keys: &'static [Combo],
}

const fn i(action: Action, id: &'static str, label: &'static str, keys: &'static [Combo]) -> Info {
    Info { action, id, label, keys }
}

pub const ACTIONS: &[Info] = &[
    i(Action::NextPage, "next-page", "Next page", &[k(RIGHT), k(PGDN), k(SPACE)]),
    i(Action::PrevPage, "previous-page", "Previous page", &[k(LEFT), k(PGUP), s(SPACE)]),
    i(Action::LineDown, "down", "Scroll down", &[k(DOWN), k(b'J' as u16)]),
    i(Action::LineUp, "up", "Scroll up", &[k(UP), k(b'K' as u16)]),
    i(Action::NextChapter, "next-chapter", "Next chapter", &[c(RIGHT), k(b'N' as u16)]),
    i(Action::PrevChapter, "previous-chapter", "Previous chapter", &[c(LEFT), k(b'P' as u16)]),
    i(Action::Start, "start", "Start of book", &[k(HOME)]),
    i(Action::End, "end", "End of book", &[k(END)]),
    i(Action::GoBack, "back", "Back to where you were", &[a(LEFT), k(0x08)]),
    i(Action::Contents, "contents", "Contents", &[k(b'C' as u16)]),
    i(Action::Find, "find", "Find", &[c(b'F' as u16)]),
    i(Action::FindNext, "find-next", "Next result", &[k(0x72)]),
    i(Action::FindPrev, "find-previous", "Previous result", &[s(0x72)]),
    i(Action::Bookmark, "bookmark", "Bookmark", &[k(b'B' as u16), c(b'D' as u16)]),
    i(Action::Text, "text", "Text settings", &[k(b'T' as u16)]),
    i(Action::Bigger, "bigger", "Larger text", &[c(PLUS), c(0x6B)]),
    i(Action::Smaller, "smaller", "Smaller text", &[c(MINUS), c(0x6D)]),
    i(Action::NormalSize, "normal-size", "Normal text size", &[c(b'0' as u16)]),
    i(Action::Wider, "wider", "Wider column", &[k(RBR)]),
    i(Action::Narrower, "narrower", "Narrower column", &[k(LBR)]),
    i(Action::Night, "night", "Switch between day and night", &[k(b'D' as u16)]),
    i(Action::Theme, "theme-panel", "Theme and brightness", &[s(b'T' as u16)]),
    i(Action::NextTheme, "theme", "Next theme", &[s(b'D' as u16)]),
    i(Action::Layout, "layout", "Switch between scrolling and pages", &[k(b'V' as u16)]),
    i(Action::AutoScroll, "auto-scroll", "Auto-scroll", &[k(b'A' as u16)]),
    i(Action::Step, "step", "Next block", &[k(b'S' as u16)]),
    i(Action::Listen, "listen", "Listen", &[k(b'L' as u16)]),
    i(Action::NextSentence, "next-sentence", "Next sentence", &[k(0xBE)]),
    i(Action::PrevSentence, "previous-sentence", "Previous sentence", &[k(0xBC)]),
    i(Action::Faster, "faster", "Faster scrolling or speech", &[k(PLUS), k(0x6B)]),
    i(Action::Slower, "slower", "Slower scrolling or speech", &[k(MINUS), k(0x6D)]),
    i(Action::FullScreen, "full-screen", "Full screen", &[k(0x7A), k(b'F' as u16)]),
    i(Action::Copy, "copy", "Copy selection", &[c(b'C' as u16)]),
    i(Action::Open, "open", "Open a book", &[c(b'O' as u16)]),
    i(Action::Library, "library", "Library", &[c(b'L' as u16)]),
    i(Action::Settings, "settings", "Settings", &[c(0xBC), k(0x70)]),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Keymap {
    pub keys: Vec<(Combo, Action)>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap { keys: ACTIONS.iter().flat_map(|i| i.keys.iter().map(|k| (*k, i.action))).collect() }
    }
}

pub fn info(a: Action) -> &'static Info {
    ACTIONS.iter().find(|i| i.action == a).unwrap()
}

impl Keymap {
    pub fn find(&self, k: Combo) -> Option<Action> {
        self.keys.iter().find(|e| e.0 == k).map(|e| e.1)
    }
    pub fn of(&self, a: Action) -> impl Iterator<Item = Combo> + '_ {
        self.keys.iter().filter(move |e| e.1 == a).map(|e| e.0)
    }
    /// Give an action a single new key, taking it away from whatever had it.
    pub fn rebind(&mut self, a: Action, k: Combo) {
        self.keys.retain(|e| e.1 != a && e.0 != k);
        self.keys.push((k, a));
    }
    pub fn label(&self, a: Action) -> String {
        self.of(a).next().map_or(String::new(), |k| k.to_string())
    }
}

impl std::fmt::Display for Combo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        let n = match self.vk {
            PGUP => "Page Up",
            PGDN => "Page Down",
            END => "End",
            HOME => "Home",
            LEFT => "Left",
            UP => "Up",
            RIGHT => "Right",
            DOWN => "Down",
            SPACE => "Space",
            0x08 => "Backspace",
            0x09 => "Tab",
            0x0D => "Enter",
            0x2D => "Insert",
            0x2E => "Delete",
            0x6A => "Num *",
            0x6B => "Num +",
            0x6D => "Num -",
            0x6E => "Num .",
            0x6F => "Num /",
            0xBA => ";",
            PLUS => "=",
            0xBC => ",",
            MINUS => "-",
            0xBE => ".",
            0xBF => "/",
            0xC0 => "`",
            LBR => "[",
            0xDC => "\\",
            RBR => "]",
            0xDE => "'",
            v @ 0x30..=0x5A => return write!(f, "{}", v as u8 as char),
            v @ 0x60..=0x69 => return write!(f, "Num {}", v - 0x60),
            v @ 0x70..=0x87 => return write!(f, "F{}", v - 0x6F),
            v => return write!(f, "Key {v}"),
        };
        f.write_str(n)
    }
}

impl Combo {
    /// Stored as a number: key code plus modifier bits.
    pub fn code(self) -> u32 {
        self.vk as u32 | (self.ctrl as u32) << 16 | (self.shift as u32) << 17 | (self.alt as u32) << 18
    }
    pub fn from_code(c: u32) -> Combo {
        Combo { vk: c as u16, ctrl: c >> 16 & 1 != 0, shift: c >> 17 & 1 != 0, alt: c >> 18 & 1 != 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_do_not_collide() {
        let m = Keymap::default();
        for (i, a) in m.keys.iter().enumerate() {
            for b in &m.keys[i + 1..] {
                assert_ne!(a.0, b.0, "{} is bound to {:?} and {:?}", a.0, a.1, b.1);
            }
        }
        for (i, info) in ACTIONS.iter().enumerate() {
            assert!(ACTIONS[i + 1..].iter().all(|o| o.id != info.id && o.action != info.action));
        }
    }
    #[test]
    fn rebinding() {
        let mut m = Keymap::default();
        m.rebind(Action::Listen, k(b'A' as u16));
        assert_eq!(m.find(k(b'A' as u16)), Some(Action::Listen));
        assert_eq!(m.of(Action::AutoScroll).count(), 0);
        assert_eq!(Combo::from_code(c(0x25).code()), c(0x25));
        assert_eq!(c(b'O' as u16).to_string(), "Ctrl+O");
    }
}
