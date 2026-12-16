//! SGR attributes kept numerically. Only recognized attributes are ever
//! emitted to the host terminal. Zero denotes the terminal's default colour.
use std::fmt::Write;

pub const TRUE: u32 = 1 << 24;
pub const BOLD: u16 = 1;
pub const DIM: u16 = 2;
pub const ITALIC: u16 = 4;
pub const UNDERLINE: u16 = 8;
const BLINK: u16 = 16;
pub const REVERSE: u16 = 32;
pub const HIDDEN: u16 = 64;
pub const STRIKE: u16 = 128;
pub(crate) const CURL: u16 = 256;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Paint {
    pub fg: u32,
    pub bg: u32,
    pub underline: u32,
    pub flags: u16,
}
fn rgb(a: usize, b: usize, c: usize) -> u32 {
    TRUE | (a.min(255) as u32) << 16 | (b.min(255) as u32) << 8 | c.min(255) as u32
}
fn emit(out: &mut String, fg: bool, v: u32) {
    if v == 0 {
        return;
    }
    let base = if fg { 30 } else { 40 };
    if v >= TRUE {
        let _ = write!(
            out,
            ";{};2;{};{};{}",
            base + 8,
            (v >> 16) & 255,
            (v >> 8) & 255,
            v & 255
        );
    } else if v <= 16 {
        let _ = write!(out, ";{}", base + (v - 1) % 8 + if v > 8 { 60 } else { 0 });
    } else {
        let _ = write!(out, ";{};5;{}", base + 8, v - 1);
    }
}
impl Paint {
    pub fn blank(self) -> Self {
        Self {
            bg: self.bg,
            ..Self::default()
        }
    }
    pub fn sgr(self, out: &mut String) {
        self.sgr_with(out, false, 0)
    }
    pub(crate) fn sgr_with(self, out: &mut String, undercurl: bool, color: u32) {
        out.push_str("\x1b[0");
        let underline = if undercurl && self.flags & CURL != 0 {
            ";4:3"
        } else {
            ";4"
        };
        for (mask, value) in [
            (BOLD, ";1"),
            (DIM, ";2"),
            (ITALIC, ";3"),
            (UNDERLINE | CURL, underline),
            (BLINK, ";5"),
            (REVERSE, ";7"),
            (HIDDEN, ";8"),
            (STRIKE, ";9"),
        ] {
            if self.flags & mask != 0 {
                out.push_str(value)
            }
        }
        emit(out, true, self.fg);
        emit(out, false, self.bg);
        let color = if color == 0 { self.underline } else { color };
        if undercurl && color != 0 {
            if color >= TRUE {
                let [_, r, g, b] = color.to_be_bytes();
                let _ = write!(out, ";58:2::{r}:{g}:{b}");
            } else {
                let _ = write!(out, ";58:5:{}", color - 1);
            }
        }
        out.push('m')
    }
    pub(super) fn apply(&mut self, raw: &str) {
        let mut params = raw.split(';');
        while let Some(field) = params.next() {
            let mut sub = field.split(':');
            let param = sub.next().unwrap_or("");
            let n = if param.is_empty() {
                0
            } else {
                param.parse::<u16>().unwrap_or(u16::MAX)
            };
            match n {
                0 => *self = Self::default(),
                1 => self.flags |= BOLD,
                2 => self.flags |= DIM,
                3 => self.flags |= ITALIC,
                4 | 21 => {
                    self.flags &= !(UNDERLINE | CURL);
                    self.flags |= match sub.next() {
                        Some("0") => 0,
                        Some("3") => CURL,
                        _ => UNDERLINE,
                    };
                }
                5 | 6 => self.flags |= BLINK,
                7 => self.flags |= REVERSE,
                8 => self.flags |= HIDDEN,
                9 => self.flags |= STRIKE,
                22 => self.flags &= !(BOLD | DIM),
                23 => self.flags &= !ITALIC,
                24 => self.flags &= !(UNDERLINE | CURL),
                25 => self.flags &= !BLINK,
                27 => self.flags &= !REVERSE,
                28 => self.flags &= !HIDDEN,
                29 => self.flags &= !STRIKE,
                30..=37 => self.fg = n as u32 - 29,
                40..=47 => self.bg = n as u32 - 39,
                90..=97 => self.fg = n as u32 - 81,
                100..=107 => self.bg = n as u32 - 91,
                39 => self.fg = 0,
                49 => self.bg = 0,
                59 => self.underline = 0,
                38 | 48 | 58 => {
                    let mut color = || -> Option<u32> {
                        let colon = field.contains(':');
                        let mut next = || if colon { sub.next() } else { params.next() };
                        match next()? {
                            "5" => Some(next()?.parse::<u32>().ok()?.min(255) + 1),
                            "2" => {
                                let mut a = next()?;
                                if colon && (a.is_empty() || sub.clone().count() == 3) {
                                    a = sub.next()?;
                                }
                                let (b, c) = if colon {
                                    (sub.next()?, sub.next()?)
                                } else {
                                    (params.next()?, params.next()?)
                                };
                                Some(rgb(a.parse().ok()?, b.parse().ok()?, c.parse().ok()?))
                            }
                            _ => None,
                        }
                    };
                    if let Some(v) = color() {
                        if n == 38 {
                            self.fg = v
                        } else if n == 48 {
                            self.bg = v
                        } else {
                            self.underline = v
                        }
                    }
                }
                _ => {}
            }
        }
    }
}
