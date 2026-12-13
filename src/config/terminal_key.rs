//! The panel toggle as a decoded key, a configuration value, a menu
//! shortcut and a compact label for the draggable header.
use crate::input::{Key, Mods};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalKey {
    Ctrl(char),
    CtrlShift(char),
    Alt(char),
    Function(u8, bool),
}

impl Default for TerminalKey {
    fn default() -> Self {
        Self::Ctrl('`')
    }
}

impl TerminalKey {
    pub fn parse(value: &str) -> Option<Self> {
        let value: String = value
            .chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect();
        fn single(s: &str) -> Option<char> {
            if s == "space" {
                return Some(' ');
            }
            let mut it = s.chars();
            let c = it.next()?;
            (it.next().is_none() && !c.is_control()).then_some(c)
        }
        let s = value.as_str();
        if let Some(rest) = s
            .strip_prefix("ctrl+shift+")
            .or_else(|| s.strip_prefix("shift+ctrl+"))
        {
            return single(rest)
                .filter(char::is_ascii_lowercase)
                .map(Self::CtrlShift);
        }
        if let Some(rest) = s.strip_prefix("ctrl+") {
            return single(rest).map(Self::Ctrl);
        }
        if let Some(rest) = s.strip_prefix("alt+") {
            return single(rest).map(Self::Alt);
        }
        let (key, shift) = s
            .strip_prefix("shift+")
            .map_or((s, false), |name| (name, true));
        let digits = key.strip_prefix('f')?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = digits.parse::<u8>().ok()?;
        (1..=12).contains(&n).then_some(Self::Function(n, shift))
    }
    pub fn key(self) -> Key {
        match self {
            Self::Ctrl(c) => Key::Ctrl(c),
            Self::CtrlShift(c) => Key::CtrlShift(c),
            Self::Alt(c) => Key::Alt(c),
            Self::Function(n, shift) => Key::Function(
                n,
                Mods {
                    shift,
                    ..Default::default()
                },
            ),
        }
    }
    pub fn matches(self, key: &Key, visible: bool, extended: bool) -> bool {
        *key == self.key()
            || (visible
                && !extended
                && *key == Key::Ctrl(' ')
                && matches!(self, Self::Ctrl('`' | '@' | '2' | ' ')))
    }
    pub fn label(self, short: bool) -> String {
        let name = |c: char| {
            if c == ' ' {
                if short { "Spc".into() } else { "Space".into() }
            } else {
                c.to_ascii_uppercase().to_string()
            }
        };
        let prefix = |a, b| if short { a } else { b };
        match self {
            Self::Ctrl(c) => format!("{}{}", prefix("^", "Ctrl+"), name(c)),
            Self::CtrlShift(c) => format!("{}{}", prefix("^S+", "Ctrl+Shift+"), name(c)),
            Self::Alt(c) => format!("{}{}", prefix("A+", "Alt+"), name(c)),
            Self::Function(n, shift) => {
                format!("{}F{n}", if shift { prefix("S+", "Shift+") } else { "" })
            }
        }
    }
    pub fn spelling(self) -> String {
        self.label(false).to_ascii_lowercase()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toggle_spelling_labels_and_exact_modifiers() {
        for (raw, canonical, label, short) in [
            ("ctrl+`", "ctrl+`", "Ctrl+`", "^`"),
            ("Shift + Ctrl + T", "ctrl+shift+t", "Ctrl+Shift+T", "^S+T"),
            ("CTRL++", "ctrl++", "Ctrl++", "^+"),
            ("Alt+space", "alt+space", "Alt+Space", "A+Spc"),
            ("F12", "f12", "F12", "F12"),
            ("shift+F03", "shift+f3", "Shift+F3", "S+F3"),
        ] {
            let k = TerminalKey::parse(raw).unwrap();
            assert_eq!(k.spelling(), canonical);
            assert_eq!(k.label(false), label);
            assert_eq!(k.label(true), short);
            assert_eq!(TerminalKey::parse(canonical), Some(k));
            assert!(k.matches(&k.key(), false, true));
        }
        for bad in [
            "",
            "ctrl",
            "ctrl+",
            "a",
            "ctrl+ab",
            "f0",
            "f13",
            "ctrl+f2",
            "f+1",
            "ctrl+shift+1",
            "alt+ctrl+x",
            "alt+\x1b",
        ] {
            assert_eq!(TerminalKey::parse(bad), None, "{bad}");
        }
        let k = TerminalKey::Function(5, true);
        assert!(!k.matches(
            &Key::Function(
                5,
                Mods {
                    ctrl: true,
                    shift: true,
                    alt: false
                }
            ),
            true,
            true
        ));
    }
}
