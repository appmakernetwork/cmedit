//! Menu definitions shared by keyboard, mouse and the command picker.
use crate::{
    dialog::Rect,
    input::{Key, Mods, Nav},
    width,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Key(Key),
    Picture(crate::picture::Action),
    Terminal(crate::terminal::Action),
    Folder(crate::folder::Action),
    Subfolder(std::path::PathBuf),
    File(crate::browser::FileAction),
    Graphics,
    Prose,
    SaveAll,
    Archive,
    Filter,
    StopFiles,
    Download(Vec<std::path::PathBuf>),
    Upload(std::path::PathBuf),
    StopTransfer,
    Revert,
    Whitespace,
    Freeze,
    Eol,
    Bom,
    Theme,
    Manual,
    About,
    Switch(usize),
    Restore(std::path::PathBuf),
    Recent(std::path::PathBuf),
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub hint: String,
    pub mnemonic: Option<char>,
    pub action: Action,
}

impl Item {
    pub fn new(label: &str, hint: &str, action: Action) -> Self {
        let mnemonic = label
            .split_once('&')
            .and_then(|(_, s)| s.chars().next())
            .map(|c| c.to_ascii_lowercase());
        Self {
            label: label.replacen('&', "", 1),
            hint: hint.into(),
            mnemonic,
            action,
        }
    }
    pub fn key(label: &str, hint: &str, key: Key) -> Self {
        Self::new(label, hint, Action::Key(key))
    }
    pub fn width(&self) -> usize {
        width::cells(&self.label) + width::cells(&self.hint) + 7
    }
}

pub fn base_items(index: usize) -> Vec<Item> {
    use crate::input::Key::{Alt, Ctrl, CtrlShift, Function};
    use Action::*;
    let alt = Mods {
        alt: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let normal = Mods::default();
    let k = Item::key;
    let a = Item::new;
    match index {
        0 => vec![
            k("&New", "Ctrl+N", Ctrl('n')),
            k("&Open…", "Ctrl+O", Ctrl('o')),
            a(
                "Open &Folder…",
                "",
                File(crate::browser::FileAction::OpenFolder),
            ),
            a(
                "Open Terminal &Panel",
                "Ctrl+`",
                Terminal(crate::terminal::Action::Open),
            ),
            k("Go to F&ile…", "Ctrl+P", Ctrl('p')),
            k("&Save", "Ctrl+S", Ctrl('s')),
            k("Save &As…", "Ctrl+Shift+S", CtrlShift('s')),
            a("Save A&ll", "", SaveAll),
            a("Re&vert", "", Revert),
            k("&Close File", "Ctrl+W", Ctrl('w')),
            k("Se&ttings…", "Ctrl+,", Ctrl(',')),
            k("E&xit", "Ctrl+Q", Ctrl('q')),
        ],
        1 => vec![
            k("&Undo", "Ctrl+Z", Ctrl('z')),
            k("&Redo", "Ctrl+Y", Ctrl('y')),
            k("Cu&t", "Ctrl+X", Ctrl('x')),
            k("&Copy", "Ctrl+C", Ctrl('c')),
            k("&Paste", "Ctrl+V", Ctrl('v')),
            k(
                "&Delete",
                "Del",
                crate::input::Key::Nav(Nav::Delete, normal),
            ),
            k("Dup&licate Line", "Ctrl+D", Ctrl('d')),
            k(
                "&Move Line Up",
                "Alt+↑",
                crate::input::Key::Nav(Nav::Up, alt),
            ),
            k(
                "Mo&ve Line Down",
                "Alt+↓",
                crate::input::Key::Nav(Nav::Down, alt),
            ),
            k("D&elete Line", "Ctrl+Shift+K", CtrlShift('k')),
            k("&Join Lines", "Alt+J", Alt('j')),
            k("Toggle C&omment", "Ctrl+/", Ctrl('/')),
            k("Complete &Word", "Ctrl+Space", Ctrl(' ')),
            k("Select &All", "Ctrl+A", Ctrl('a')),
        ],
        2 => vec![
            k("&Find…", "Ctrl+F", Ctrl('f')),
            k("Find &Next", "F3", Function(3, normal)),
            k("Find &Previous", "Shift+F3", Function(3, shift)),
            k("&Replace…", "Ctrl+R", Ctrl('r')),
            k("Find in Fi&les…", "F4", Function(4, normal)),
            k("Replace in Files…", "F6", Function(6, normal)),
            k("Show Results", "F7", Function(7, normal)),
            k("Next Result", "F11", Function(11, normal)),
            k("&Go to Line…", "Ctrl+G", Ctrl('g')),
            k("Next Problem", "F8", Function(8, normal)),
            k("Previous Problem", "Shift+F8", Function(8, shift)),
            k("Go to &Definition", "F12", Function(12, normal)),
            k("Go to &Bracket", "Ctrl+]", Ctrl(']')),
            k("Go Bac&k", "Alt+←", crate::input::Key::Nav(Nav::Left, alt)),
            k(
                "Go For&ward",
                "Alt+→",
                crate::input::Key::Nav(Nav::Right, alt),
            ),
        ],
        3 => vec![
            k("&Word Wrap", "Alt+Z", Alt('z')),
            k("&Explorer", "Ctrl+B", Ctrl('b')),
            k("&Line Numbers", "Alt+L", Alt('l')),
            a("White&space", "", Whitespace),
            k("Toggle &Bookmark", "F2", Function(2, normal)),
            k("Next Boo&kmark", "Shift+F2", Function(2, shift)),
            k("Previous B&ookmark", "Ctrl+F2", Function(2, ctrl)),
            a("Line E&ndings", "", Eol),
            a("&UTF-8 BOM", "", Bom),
            a("The&me…", "", Theme),
        ],
        4 => vec![
            k("&Switch Documents…", "Ctrl+Tab", crate::input::Key::CtrlTab),
            k("&Next File", "Alt+.", Alt('.')),
            k("&Previous File", "Alt+,", Alt(',')),
        ],
        _ => vec![
            k("&Command Palette…", "Ctrl+Shift+P", CtrlShift('p')),
            k("&Keyboard Help", "F1", Function(1, normal)),
            a("&Manual", "", Manual),
            a("&About CMeDit", "", About),
        ],
    }
}

pub const TITLES: [&str; 7] = ["File", "Edit", "Find", "View", "Window", "Help", "Terminal"];
pub const ACCELS: &str = "feivwhr";

pub fn positions() -> impl Iterator<Item = (usize, &'static str)> {
    let mut x = 2;
    TITLES.iter().map(move |&s| {
        let start = x;
        x += s.len() + 3;
        (start, s)
    })
}
pub fn at(x: usize) -> Option<usize> {
    positions().position(|(start, name)| (start - 1..start + name.len() + 1).contains(&x))
}

pub struct Menu {
    pub bar: Option<usize>,
    pub open: bool,
    pub items: Vec<Item>,
    pub selected: usize,
    pub x: usize,
    pub y: usize,
}

impl Menu {
    pub fn popup(items: Vec<Item>, x: usize, y: usize) -> Self {
        Self {
            bar: None,
            open: true,
            items,
            selected: 0,
            x,
            y,
        }
    }
    pub fn rect(&self, rows: usize, cols: usize) -> (Rect, usize) {
        let w = self
            .items
            .iter()
            .map(Item::width)
            .max()
            .unwrap_or(12)
            .min(cols);
        let cap = if self
            .items
            .first()
            .is_some_and(|item| matches!(item.action, Action::Subfolder(_)))
        {
            18
        } else {
            rows
        };
        let h = (self.items.len() + 2)
            .min(cap)
            .min(rows.saturating_sub(usize::from(self.bar.is_some())));
        let x = self.x.min(cols - w);
        let y = self.y.min(rows - h);
        let first = (self.selected + 1).saturating_sub(h.saturating_sub(2));
        (Rect { x, y, w, h }, first)
    }
    pub fn hit(&self, rows: usize, cols: usize, x: usize, y: usize) -> Option<usize> {
        let (r, first) = self.rect(rows, cols);
        if self.open && r.contains(x, y) && y > r.y && y + 1 < r.y + r.h {
            let item = first + y - r.y - 1;
            (item < self.items.len()).then_some(item)
        } else {
            None
        }
    }
}
