//! Resolve styles at emission. A change to the palette invalidates every
//! cell, including empty space. Values are adapted from Cmedit.Render.
mod palette;
mod syntax;
use super::Style;
use crate::{
    caps::TerminalColors,
    editor::Editor,
    vt::{self, Paint},
};
use palette::Palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Theme {
    Dark(TerminalColors),
    Light(TerminalColors),
    Midnight,
    Graphite,
    Flashbang,
    Cherry,
}
impl Default for Theme {
    fn default() -> Self {
        Self::Dark(TerminalColors::default())
    }
}
type Rgb = [u8; 3];
fn indexed(n: u8, palette: Option<&TerminalColors>) -> Rgb {
    match n {
        0..=15 => palette.map_or_else(
            || TerminalColors::default().ansi[n as usize],
            |p| p.ansi[n as usize],
        ),
        16..=231 => {
            let v = n - 16;
            [v / 36, (v / 6) % 6, v % 6].map(|c| if c == 0 { 0 } else { 55 + c * 40 })
        }
        _ => [8 + 10 * (n - 232); 3],
    }
}
fn ansi(value: u32, default: Rgb, palette: Option<&TerminalColors>) -> Rgb {
    if value == 0 {
        return default;
    }
    if value < crate::vt::TRUE {
        return indexed((value - 1) as u8, palette);
    }
    let [_, r, g, b] = value.to_be_bytes();
    [r, g, b]
}
impl Theme {
    pub(super) fn resolve(e: &Editor) -> Self {
        let name = e.theme_name();
        let light = name == "light-terminal" || name == "auto" && e.light_background;
        let mut colors = e.caps.colors;
        if e.caps.windowed() {
            colors.background = Some(if light { [246, 246, 248] } else { [24, 26, 32] });
        }
        match name {
            "midnight" => Self::Midnight,
            "graphite" => Self::Graphite,
            "flashbang" => Self::Flashbang,
            "cherry-blossom" => Self::Cherry,
            _ if light => Self::Light(colors),
            _ => Self::Dark(colors),
        }
    }
    fn palette(&self) -> &'static Palette {
        use palette::*;
        match self {
            Self::Midnight => &MIDNIGHT,
            Self::Graphite => &GRAPHITE,
            Self::Flashbang => &FLASH,
            Self::Cherry => &CHERRY,
            Self::Dark(_) => &DARK,
            Self::Light(_) => &LIGHT,
        }
    }
    pub(super) fn cursor(&self) -> Rgb {
        match self {
            Self::Light(_) => [0x20; 3],
            Self::Flashbang => self.rgb(Style::Text).0,
            Self::Dark(_) => [0xe8; 3],
            _ => self.rgb(Style::ActiveNumber).0,
        }
    }
    pub(super) fn terminal_colors(self) -> (u32, u32) {
        let pack = |[r, g, b]: Rgb| u32::from_be_bytes([0, r, g, b]);
        let (text, bg) = self.defaults();
        (pack(text), pack(bg))
    }
    fn defaults(&self) -> (Rgb, Rgb) {
        match self {
            Self::Dark(p) => ([216; 3], p.background.unwrap_or([0; 3])),
            Self::Light(p) => ([32; 3], p.background.unwrap_or([255; 3])),
            _ => {
                let p = self.palette().text;
                (ansi(p.fg, [216; 3], None), ansi(p.bg, [0; 3], None))
            }
        }
    }
    pub(super) fn paints_background(&self) -> bool {
        self.palette().text.bg != 0
    }
    pub(super) fn match_style(&self, selected: bool) -> Style {
        let p = self.palette();
        Style::Terminal(Paint {
            flags: vt::BOLD | vt::UNDERLINE,
            ..if selected { p.button_focus } else { p.panel }
        })
    }
    pub(super) fn rgb(&self, style: Style) -> (Rgb, Rgb) {
        let (fg, bg, _) = self.raster(style);
        (fg, bg)
    }
    pub(super) fn raster(&self, style: Style) -> (Rgb, Rgb, u16) {
        let palette = match self {
            Self::Dark(p) | Self::Light(p) => Some(p),
            _ => None,
        };
        let p = self.paint(style);
        let (fg, bg) = self.defaults();
        let (mut fg, mut bg) = (ansi(p.fg, fg, palette), ansi(p.bg, bg, palette));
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
        (fg, bg, p.flags)
    }
    pub(super) fn diagnostic(&self, level: crate::lint::Severity) -> Paint {
        let p = self.palette();
        match level {
            crate::lint::Severity::Error => p.error,
            crate::lint::Severity::Warning => p.warning,
            crate::lint::Severity::Info => p.info,
        }
    }
    pub(super) fn diagnostic_color(&self, level: crate::lint::Severity) -> Rgb {
        self.rgb(Style::Terminal(self.diagnostic(level))).0
    }

    // The same paint reaches the VT emitter and the pixel compositor.
    pub(super) fn paint(&self, style: Style) -> Paint {
        use crate::{
            folder::git::State,
            syntax::Token,
            vt::{BOLD, DIM, ITALIC, STRIKE, UNDERLINE},
        };
        use Style::*;
        let p = self.palette();
        let flagged = |paint: Paint, flags| Paint {
            flags: paint.flags | flags,
            ..paint
        };
        let ink = |paint: Paint| Paint {
            fg: paint.fg,
            ..p.text
        };
        match style {
            Text => p.text,
            Gutter => p.gutter,
            GutterIssue(crate::lint::Severity::Error) => p.gutter_issue,
            GutterIssue(_) => Paint {
                fg: p.warning.fg,
                ..p.gutter_issue
            },
            ActiveNumber => p.active_number,
            Menu => p.menu,
            MenuDim => flagged(p.menu, DIM),
            MenuStrong | Hot => flagged(p.menu, BOLD),
            MenuActive => p.menu_active,
            MenuItem => p.menu_item,
            MenuSelected => p.menu_selected,
            MenuAccel => p.menu_accel,
            Status => p.status,
            Notice => p.notice,
            Hint => p.hint,
            HintKey => p.hint_key,
            Selected => p.selected,
            Panel | Border | Switch { focus: false, .. } => p.panel,
            Title => p.title,
            Dim => p.dim,
            Field => p.field,
            Input => p.input,
            Button => p.button,
            Focus | Switch { focus: true, .. } => p.button_focus,
            Marker => p.marker,
            Find => p.find,
            Bracket => p.bracket,
            Scroll => p.scroll,
            Key => flagged(ink(p.active_number), BOLD),
            Error => Paint {
                fg: p.error.fg,
                flags: BOLD,
                ..p.panel
            },
            Issue(_, base) | Undercurl(_, base) => flagged(base, vt::CURL),
            Badge(state) => flagged(
                ink(match state {
                    State::Untracked => p.info,
                    State::Modified => p.warning,
                    State::Conflict => p.error,
                    State::Staged => self.ink(Token::Str),
                    State::Ignored => p.gutter,
                }),
                BOLD,
            ),
            Keyword => self.token_paint(Token::Keyword),
            Type => self.token_paint(Token::Type),
            Operator => ink(p.active_number),
            Number => self.token_paint(Token::Number),
            String => self.token_paint(Token::Str),
            Comment => self.token_paint(Token::Comment),
            Rich(e, color) => {
                let mut text = p.text;
                if let Some([r, g, b]) = color {
                    let light = matches!(self, Self::Light(_) | Self::Flashbang | Self::Cherry);
                    let lum = (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000;
                    let readable = if light { lum <= 205 } else { lum >= 60 };
                    if readable {
                        text.fg = u32::from_be_bytes([1, r, g, b]);
                    }
                }
                flagged(
                    text,
                    (u16::from(e.bold) * BOLD)
                        | (u16::from(e.italic) * ITALIC)
                        | (u16::from(e.underline) * UNDERLINE)
                        | (u16::from(e.strike) * STRIKE),
                )
            }
            Terminal(p) => p,
            Pixels(top, bottom) => Paint {
                underline: 0,
                fg: u32::from(top) + 1,
                bg: u32::from(bottom) + 1,
                flags: 0,
            },
        }
    }
    pub(super) fn emit(&self, style: Style, undercurl: bool, out: &mut std::string::String) {
        let color = match style {
            Style::Issue(level, _) => self.diagnostic(level).fg,
            Style::Undercurl([r, g, b], _) => u32::from_be_bytes([1, r, g, b]),
            _ => 0,
        };
        self.paint(style).sgr_with(out, undercurl, color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{folder::git::State, input::Key};

    #[test]
    fn rich_text_falls_back_only_for_poor_contrast() {
        let dark = Theme::Dark(Default::default());
        let light = Theme::Light(Default::default());
        for (theme, hidden, visible) in [(dark, [59; 3], [60; 3]), (light, [206; 3], [205; 3])] {
            let rich = |rgb| {
                Style::Rich(
                    crate::formats::Emphasis {
                        italic: true,
                        ..Default::default()
                    },
                    Some(rgb),
                )
            };
            assert_eq!(theme.rgb(rich(hidden)), theme.rgb(Style::Text));
            assert_eq!(theme.rgb(rich(visible)).0, visible);
            assert_eq!(theme.rgb(rich([228, 101, 123])).0, [228, 101, 123]);
            assert_ne!(theme.paint(rich(hidden)), theme.paint(Style::Text));
        }
    }

    #[test]
    fn auto_uses_host_colors_across_text_chrome_and_git() {
        let mut e = Editor::new(24, 80, Default::default());
        let initial = Theme::resolve(&e);
        assert_eq!(initial.rgb(Style::Text), ([216; 3], [0; 3]));
        for i in 0..16 {
            e.update(Key::Reply(format!("]4;{i};#{i:02x}1a22\x07")));
        }
        e.update(Key::Reply("]11;#282c34\x1b\\".into()));
        let theme = Theme::resolve(&e);
        let host = |slot| [slot, 0x1a, 0x22];
        assert_eq!(theme.rgb(Style::Text), ([216; 3], [40, 44, 52]));
        assert_eq!(theme.rgb(Style::Menu), (host(15), host(4)));
        assert_eq!(theme.rgb(Style::MenuActive), (host(0), host(7)));
        assert_eq!(theme.rgb(Style::MenuAccel), (host(8), host(7)));
        assert_eq!(theme.rgb(Style::HintKey), (host(0), host(6)));
        assert_eq!(theme.rgb(Style::Badge(State::Untracked)).0, host(4));
        assert_eq!(theme.rgb(Style::Badge(State::Modified)).0, host(3));
        assert_eq!(theme.rgb(Style::Badge(State::Staged)).0, host(2));
        assert_eq!(theme.rgb(Style::Badge(State::Conflict)).0, host(1));
        assert_eq!(
            theme.rgb(theme.syntax(crate::syntax::Token::Keyword)).0,
            host(5)
        );
        e.update(Key::Reply("]11;#fafafa\x07".into()));
        assert_eq!(Theme::resolve(&e).rgb(Style::Text), ([32; 3], [250; 3]));
        e.config.theme = "graphite".into();
        let fixed = Theme::resolve(&e);
        assert_eq!(fixed.rgb(Style::Text), ([204; 3], [31, 31, 33]));
        e.update(Key::Reply("]11;#223344\x07".into()));
        assert_eq!(Theme::resolve(&e), fixed);
    }
}
