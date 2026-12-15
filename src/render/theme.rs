//! Resolve styles at emission. A change to the palette invalidates every
//! cell, including empty space. Values are adapted from Cmedit.Render.
mod syntax;
use super::Style;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Theme {
    #[default]
    Dark,
    Light,
    Midnight,
    Graphite,
    Flashbang,
    Cherry,
}
type Rgb = [u8; 3];
struct Palette {
    base: Rgb,
    text: Rgb,
    bar: Rgb,
    panel: Rgb,
    selection: Rgb,
    focus: Rgb,
    on_focus: Rgb,
    accent: Rgb,
    muted: Rgb,
    keyword: Rgb,
    string: Rgb,
    number: Rgb,
    ty: Rgb,
    error: Rgb,
}
const MIDNIGHT: Palette = Palette {
    base: [13, 16, 33],
    text: [192, 202, 240],
    bar: [30, 36, 66],
    panel: [21, 26, 48],
    selection: [45, 55, 100],
    focus: [122, 162, 247],
    on_focus: [10, 12, 26],
    accent: [146, 180, 255],
    muted: [108, 118, 164],
    keyword: [187, 154, 247],
    string: [158, 206, 106],
    number: [224, 175, 104],
    ty: [125, 207, 255],
    error: [247, 118, 142],
};
const GRAPHITE: Palette = Palette {
    base: [31, 31, 33],
    text: [204, 204, 204],
    bar: [23, 23, 25],
    panel: [38, 38, 42],
    selection: [38, 79, 120],
    focus: [0, 120, 212],
    on_focus: [255, 255, 255],
    accent: [79, 166, 245],
    muted: [128, 128, 136],
    keyword: [197, 134, 192],
    string: [137, 178, 110],
    number: [215, 186, 125],
    ty: [78, 201, 176],
    error: [241, 76, 76],
};
const FLASH: Palette = Palette {
    base: [255, 255, 255],
    text: [26, 26, 26],
    bar: [233, 233, 233],
    panel: [250, 250, 250],
    selection: [178, 211, 255],
    focus: [0, 95, 184],
    on_focus: [255, 255, 255],
    accent: [0, 95, 184],
    muted: [100, 100, 100],
    keyword: [123, 40, 135],
    string: [30, 111, 69],
    number: [153, 69, 0],
    ty: [0, 106, 132],
    error: [181, 25, 35],
};
const CHERRY: Palette = Palette {
    base: [255, 240, 250],
    text: [45, 37, 48],
    bar: [255, 182, 246],
    panel: [255, 233, 252],
    selection: [220, 194, 245],
    focus: [109, 103, 197],
    on_focus: [255, 255, 255],
    accent: [88, 65, 166],
    muted: [122, 92, 121],
    keyword: [163, 18, 95],
    string: [37, 100, 83],
    number: [146, 67, 10],
    ty: [58, 62, 152],
    error: [167, 26, 61],
};
fn indexed(n: u8) -> Rgb {
    match n {
        0..=15 => [
            [0, 0, 0],
            [205, 49, 49],
            [13, 188, 121],
            [229, 229, 16],
            [36, 114, 200],
            [188, 63, 188],
            [17, 168, 205],
            [229, 229, 229],
            [102, 102, 102],
            [241, 76, 76],
            [35, 209, 139],
            [245, 245, 67],
            [59, 142, 234],
            [214, 112, 214],
            [41, 184, 219],
            [255, 255, 255],
        ][n as usize],
        16..=231 => {
            let v = n - 16;
            [v / 36, (v / 6) % 6, v % 6].map(|c| if c == 0 { 0 } else { 55 + c * 40 })
        }
        _ => [8 + 10 * (n - 232); 3],
    }
}
fn ansi(value: u32, default: Rgb) -> Rgb {
    if value == 0 {
        return default;
    }
    if value < crate::vt::TRUE {
        return indexed((value - 1) as u8);
    }
    let [_, r, g, b] = value.to_be_bytes();
    [r, g, b]
}
impl Theme {
    pub(super) fn resolve(name: &str, light: bool) -> Self {
        match name {
            "light-terminal" => Self::Light,
            "auto" if light => Self::Light,
            "midnight" => Self::Midnight,
            "graphite" => Self::Graphite,
            "flashbang" => Self::Flashbang,
            "cherry-blossom" => Self::Cherry,
            _ => Self::Dark,
        }
    }
    fn palette(self) -> Option<&'static Palette> {
        match self {
            Self::Midnight => Some(&MIDNIGHT),
            Self::Graphite => Some(&GRAPHITE),
            Self::Flashbang => Some(&FLASH),
            Self::Cherry => Some(&CHERRY),
            _ => None,
        }
    }
    pub(super) fn cursor(self) -> Rgb {
        match self {
            Self::Light => [0x20; 3],
            Self::Flashbang => FLASH.text,
            Self::Cherry => CHERRY.keyword,
            Self::Midnight => MIDNIGHT.focus,
            Self::Graphite => GRAPHITE.accent,
            Self::Dark => [0xe8; 3],
        }
    }
    pub(super) fn terminal_colors(self) -> (u32, u32) {
        let pack = |[r, g, b]: Rgb| u32::from_be_bytes([0, r, g, b]);
        match self.palette() {
            Some(p) => (pack(p.text), pack(p.base)),
            None if self == Self::Light => (0, 0xffffff),
            None => (0xffffff, 0),
        }
    }
    pub(super) fn paints_background(self) -> bool {
        self.palette().is_some()
    }
    pub(super) fn match_style(self, selected: bool) -> Style {
        use crate::vt::{BOLD, Paint, UNDERLINE};
        let (fg, bg) = if self.palette().is_some() {
            let (text, back) = self.rgb(if selected { Style::Focus } else { Style::Panel });
            let rgb = |[r, g, b]: Rgb| u32::from_be_bytes([1, r, g, b]);
            (rgb(text), rgb(back))
        } else if selected {
            (16, 5)
        } else {
            (1, 8)
        };
        Style::Terminal(Paint {
            fg,
            bg,
            flags: BOLD | UNDERLINE,
        })
    }
    pub(super) fn rgb(self, style: Style) -> (Rgb, Rgb) {
        let fallback = if self == Self::Light {
            &FLASH
        } else {
            &MIDNIGHT
        };
        let (fg, bg) = Self::colors(self.palette().unwrap_or(fallback), style);
        match style {
            Style::Terminal(p) => {
                use crate::vt;
                let (mut fg, mut bg) = (ansi(p.fg, fg), ansi(p.bg, bg));
                if p.flags & vt::REVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if p.flags & vt::HIDDEN != 0 {
                    fg = bg;
                } else if p.flags & vt::DIM != 0 {
                    for i in 0..3 {
                        fg[i] = ((fg[i] as u16 + bg[i] as u16) / 2) as u8;
                    }
                }
                (fg, bg)
            }
            Style::Pixels(t, b) => (indexed(t), indexed(b)),
            _ => (fg, bg),
        }
    }
    fn colors(p: &Palette, style: Style) -> (Rgb, Rgb) {
        use Style::*;
        match style {
            Menu | MenuStrong | Status => (p.text, p.bar),
            MenuDim => (p.muted, p.bar),
            Panel => (p.text, p.panel),
            Border | Hot => (p.accent, p.panel),
            Error => (p.error, p.panel),
            Selected | Input => (p.text, p.selection),
            Bracket | Focus | Notice => (p.on_focus, p.focus),
            Find => (p.base, p.number),
            ActiveNumber | Key | Operator => (p.accent, p.base),
            Comment | Gutter | Marker | Scroll | Hint => (p.muted, p.base),
            Keyword => (p.keyword, p.base),
            Number => (p.number, p.base),
            Type => (p.ty, p.base),
            String => (p.string, p.base),
            _ => (p.text, p.base),
        }
    }
    pub(super) fn emit(self, style: Style, out: &mut std::string::String) {
        if let Style::Issue(_) = style {
            let _ = write!(out, "\x1b[{}m", style.sgr());
            return;
        }
        if let Style::Terminal(p) = style {
            p.sgr(out);
            return;
        }
        use Style::*;
        if let Pixels(top, bottom) = style {
            let _ = write!(out, "\x1b[0;38;5;{top};48;5;{bottom}m");
            return;
        }
        if let Some(p) = self.palette() {
            let (fg, bg) = Self::colors(p, style);
            let [r, g, b] = fg;
            let [x, y, z] = bg;
            let _ = write!(out, "\x1b[0;38;2;{r};{g};{b};48;2;{x};{y};{z}");
            if matches!(
                style,
                Focus | Notice | Hot | MenuStrong | Border | ActiveNumber | Keyword
            ) {
                out.push_str(";1")
            }
        } else {
            let sgr = match (self, style) {
                (Self::Light, Hint | Comment | Gutter | Scroll | Marker) => "0;90",
                (Self::Light, Key | ActiveNumber | Operator) => "0;1;34",
                (Self::Light, Keyword) => "0;1;35",
                (Self::Light, String) => "0;32",
                (Self::Light, Type) => "0;36",
                (Self::Light, Number) => "0;31",
                (_, Rich(_)) => "0",
                _ => style.sgr(),
            };
            let _ = write!(out, "\x1b[{sgr}");
        }
        if let Rich(e) = style {
            if e.bold {
                out.push_str(";1")
            }
            if e.italic {
                out.push_str(";3")
            }
            if e.underline {
                out.push_str(";4")
            }
            if e.strike {
                out.push_str(";9")
            }
        }
        out.push('m')
    }
}
