//! F1's two columns collapse into one on a narrow screen. Keep paging and
//! painting on the same row model, including when the buttons wrap.
use super::{Dialog, Kind, Rect};
use crate::input::{Button, Key, Nav};

pub(crate) const LEFT: &[(&str, &str)] = &[
    ("", "Files"),
    ("Ctrl+N", "New file"),
    ("Ctrl+O", "Open file…"),
    ("Ctrl+P", "Go to file…"),
    ("Ctrl+,", "Settings…"),
    ("Ctrl+S", "Save"),
    ("Ctrl+W", "Close file"),
    ("Ctrl+Q", "Quit"),
    ("", "Edit"),
    ("Ctrl+Z/Y", "Undo / redo"),
    ("Ctrl+X/C/V", "Cut / copy / paste"),
    ("Ctrl+A", "Select all"),
    ("Ctrl+D", "Duplicate line"),
    ("Alt+↑/↓", "Move line"),
    ("Ctrl+/", "Toggle comment"),
    ("Ctrl+Space", "Complete word"),
    ("", "View"),
    ("Alt+Z", "Word wrap"),
    ("Alt+L", "Line numbers"),
    ("Alt+T", "Table/page view"),
    ("F10", "Open the menus"),
];
pub(crate) const RIGHT: &[(&str, &str)] = &[
    ("", "Find & Go"),
    ("Ctrl+F", "Find"),
    ("F3, Shift+F3", "Next / previous"),
    ("F8", "Next problem"),
    ("Ctrl+R", "Replace"),
    ("Ctrl+G", "Go to line"),
    ("F4", "Find in files"),
    ("F6", "Replace in files"),
    ("F12", "Go to definition"),
    ("Ctrl+]", "Go to bracket"),
    ("Alt+←/→", "Back / forward"),
    ("", "Explorer"),
    ("Ctrl+B", "Show / focus panel"),
    ("Ins", "New file / folder"),
    ("F2", "Rename"),
    ("Del", "Delete"),
    ("", "Windows"),
    ("Alt+. / Alt+,", "Next / previous file"),
    ("Alt+1…9", "Go to file 1-9"),
];

const WIDTH: usize = 31 + 4 + 36;
pub(crate) struct Card {
    pub two_columns: bool,
    pub height: usize,
    pub top: usize,
    pub lines: usize,
}

impl Dialog {
    pub fn help() -> Self {
        let mut d = Dialog::new(Kind::Help(0), "Keyboard Help", "", &["Manual", "Close"]);
        d.focus = 1;
        d
    }

    pub(super) fn help_rect(&self, rows: usize, cols: usize) -> Rect {
        Rect::centered(rows, cols, Self::help_lines(cols) + 4, WIDTH + 4)
    }

    fn help_lines(cols: usize) -> usize {
        // The last entry is the configured terminal key.
        if cols >= WIDTH + 4 {
            LEFT.len().max(RIGHT.len() + 1)
        } else {
            LEFT.len() + RIGHT.len() + 1
        }
    }

    pub(crate) fn card(&self, r: Rect, top: usize) -> Card {
        let height = self
            .button_positions(r)
            .iter()
            .filter(|b| b.w > 0)
            .map(|b| b.y.saturating_sub(r.y + 1))
            .min()
            .unwrap_or(0);
        let lines = Self::help_lines(r.w);
        Card {
            two_columns: r.w >= WIDTH + 4,
            height,
            lines,
            top: top.min(lines.saturating_sub(height)),
        }
    }

    pub(crate) fn page_help(&mut self, rows: usize, cols: usize, key: &Key) -> bool {
        let Kind::Help(top) = self.kind else {
            return false;
        };
        let r = self.rect(rows, cols);
        let card = self.card(r, top);
        let page = card.height.saturating_sub(1).max(1);
        let next = match key {
            Key::Nav(Nav::PageUp, _) => card.top.saturating_sub(page),
            Key::Nav(Nav::PageDown, _) => card.top + page,
            Key::Nav(Nav::Home, _) => 0,
            Key::Nav(Nav::End, _) => card.lines,
            Key::Mouse(m) if m.pressed && r.contains(m.x, m.y) => match m.button {
                Button::WheelUp => card.top.saturating_sub(3),
                Button::WheelDown => card.top + 3,
                _ => return false,
            },
            _ => return false,
        };
        self.kind = Kind::Help(next.min(card.lines.saturating_sub(card.height)));
        true
    }
}
