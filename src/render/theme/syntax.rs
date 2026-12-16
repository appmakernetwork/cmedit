//! The reference token palette is independent of the surrounding chrome.
//! Terminal cells and the raster renderer both understand Paint, including
//! the four text attributes, so they resolve this once and share it.
use super::{Style, Theme};
use crate::{
    syntax::Token,
    vt::{BOLD, ITALIC, Paint, TRUE, UNDERLINE},
};
use Theme::*;
use Token::*;

impl Theme {
    pub(super) fn ink(&self, token: Token) -> Paint {
        // First two columns use the terminal palette (ANSI colour + 1).
        // The four fixed themes specify their foreground as 0xRRGGBB.
        let swatch = match token {
            Keyword => [6, 6, 0xa3125f, 0x881798, 0xbb9af7, 0xc586c0],
            Type => [7, 5, 0x5e55b8, 0x005fb8, 0x7dcfff, 0x4ec9b0],
            Str | Code => [3, 3, 0x2e7d54, 0x107c41, 0x9ece6a, 0xce9178],
            Comment => [9, 9, 0x976b8b, 0x7a7a7a, 0x606a98, 0x6a9955],
            Number => [4, 2, 0xb5484d, 0xc50f1f, 0xff9e64, 0xb5cea8],
            Function => [12, 5, 0x9c3d92, 0x005fb8, 0x7aa2f7, 0xdcdcaa],
            Builtin => [7, 5, 0x7c50c8, 0x008299, 0x2ac3de, 0x569cd6],
            Decorator => [12, 6, 0xb26500, 0x881798, 0xe0af68, 0xd7ba7d],
            Tag => [5, 5, 0x5e55b8, 0x005fb8, 0x7aa2f7, 0x569cd6],
            Attr => [7, 7, 0x8c56c8, 0x008299, 0x73daca, 0x9cdcfe],
            Heading => [12, 6, 0xa3125f, 0x881798, 0xff9e64, 0x569cd6],
            Link => [5, 5, 0x7c50c8, 0x005fb8, 0x7aa2f7, 0x4fa6f5],
            Property => [13, 5, 0x5e55b8, 0x004e98, 0x7aa2f7, 0x9cdcfe],
            Text | Emph | Strong | Punct => [0; 6],
        };
        let ix = match self {
            Dark(_) => 0,
            Light(_) => 1,
            Cherry => 2,
            Flashbang => 3,
            Midnight => 4,
            Graphite => 5,
        };
        let fg = swatch[ix];
        let flags = match token {
            Heading | Strong | Keyword => BOLD,
            Function if matches!(self, Light(_) | Flashbang) => BOLD,
            Comment | Emph => ITALIC,
            Link => UNDERLINE,
            _ => 0,
        };
        Paint {
            underline: 0,
            fg: if ix >= 2 && fg != 0 { TRUE | fg } else { fg },
            bg: 0,
            flags,
        }
    }
    pub(super) fn token_paint(&self, token: Token) -> Paint {
        let mut paint = self.ink(token);
        let text = self.palette().text;
        paint.bg = text.bg;
        if paint.fg == 0 {
            paint.fg = text.fg;
        }
        paint
    }
    pub(in crate::render) fn syntax(&self, token: Token) -> Style {
        if matches!(token, Text | Punct) {
            return Style::Text;
        }
        Style::Terminal(self.token_paint(token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "make parity-syntax builds the reference renderer"]
    fn token_palettes() {
        let output = std::process::Command::new("target/hs-oracle")
            .arg("syntax-styles")
            .output()
            .unwrap();
        assert!(output.status.success());
        let reference = String::from_utf8(output.stdout).unwrap();
        let mut lines = reference.lines();
        let mut count = 0;
        for theme in [
            Dark(Default::default()),
            Light(Default::default()),
            Cherry,
            Flashbang,
            Midnight,
            Graphite,
        ] {
            for token in [
                Text, Keyword, Type, Str, Comment, Number, Function, Builtin, Decorator, Tag, Attr,
                Heading, Emph, Strong, Code, Link, Punct, Property,
            ] {
                let Paint { fg, flags, .. } = theme.ink(token);
                let [b, i, u] = [BOLD, ITALIC, UNDERLINE].map(|flag| u8::from(flags & flag != 0));
                assert_eq!(
                    format!("{fg} {b} {i} {u}"),
                    lines.next().unwrap(),
                    "{theme:?} {token:?}"
                );
                count += 1;
            }
        }
        assert_eq!(count, 108);
        assert!(lines.next().is_none());
    }
}
