//! Menu definitions shared by keyboard, mouse and the command picker.
use crate::{
    dialog::Rect,
    input::{Key, Mods, Nav},
    width,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Separator,
    Key(Key),
    Picture(crate::picture::Action),
    Terminal(crate::terminal::Action),
    Folder(crate::folder::Action),
    Subfolder(std::path::PathBuf),
    /// A loading or empty breadcrumb popup, with no directory to visit.
    CrumbNotice(std::path::PathBuf),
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
    /// Character index in the displayed label, including repeated letters.
    pub(crate) mnemonic_at: usize,
    pub action: Action,
}

impl Item {
    pub fn new(label: &str, hint: &str, action: Action) -> Self {
        let marker = label.split_once('&');
        let mnemonic = marker
            .and_then(|(_, s)| s.chars().next())
            .map(|c| c.to_ascii_lowercase());
        Self {
            label: label.replacen('&', "", 1),
            hint: hint.into(),
            mnemonic,
            mnemonic_at: marker.map_or(0, |(before, _)| before.chars().count()),
            action,
        }
    }
    pub fn key(label: &str, hint: &str, key: Key) -> Self {
        Self::new(label, hint, Action::Key(key))
    }
    pub fn separator() -> Self {
        Self::new("", "", Action::Separator)
    }
    pub fn selectable(&self) -> bool {
        self.action != Action::Separator
    }
    /// A narrow dropdown must never display a shortcut in place of
    /// its label. Reserve room only if both fit, with a gap between.
    pub(crate) fn hint_width(&self, menu_width: usize) -> usize {
        let hint = width::cells(&self.hint);
        if hint != 0 && width::cells(&self.label) + hint + 5 <= menu_width {
            hint
        } else {
            0
        }
    }
    pub fn width(&self) -> usize {
        width::cells(&self.label) + width::cells(&self.hint) + 7
    }
}

/// Pruning a group must not leave an empty section. Context menus and
/// the command palette consume the same items as the dropdown.
pub(crate) fn tidy(items: &mut Vec<Item>) {
    let mut last_separator = true;
    items.retain(|item| {
        let separator = !item.selectable();
        let keep = !separator || !last_separator;
        last_separator = separator;
        keep
    });
    if last_separator {
        items.pop();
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
            Item::separator(),
            k("&Close File", "Ctrl+W", Ctrl('w')),
            a(
                "Close Fol&der",
                "",
                File(crate::browser::FileAction::CloseFolder),
            ),
            Item::separator(),
            k("Se&ttings…", "Ctrl+,", Ctrl(',')),
            k("E&xit", "Ctrl+Q", Ctrl('q')),
        ],
        1 => vec![
            k("&Undo", "Ctrl+Z", Ctrl('z')),
            k("&Redo", "Ctrl+Y", Ctrl('y')),
            Item::separator(),
            k("Cu&t", "Ctrl+X", Ctrl('x')),
            k("&Copy", "Ctrl+C", Ctrl('c')),
            k("&Paste", "Ctrl+V", Ctrl('v')),
            k(
                "&Delete",
                "Del",
                crate::input::Key::Nav(Nav::Delete, normal),
            ),
            Item::separator(),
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
            Item::separator(),
            k("Select &All", "Ctrl+A", Ctrl('a')),
            a("&Filter Selection Through Command…", "", Filter),
        ],
        2 => vec![
            k("&Find…", "Ctrl+F", Ctrl('f')),
            k("Find &Next", "F3", Function(3, normal)),
            k("Find &Previous", "Shift+F3", Function(3, shift)),
            k("&Replace…", "Ctrl+R", Ctrl('r')),
            Item::separator(),
            k("Find in Fi&les…", "F4", Function(4, normal)),
            k("Replace in Files…", "F6", Function(6, normal)),
            Item::separator(),
            k("Go to &Definition", "F12", Function(12, normal)),
            k("&Go to Line…", "Ctrl+G", Ctrl('g')),
            k("Go to &Bracket", "Ctrl+]", Ctrl(']')),
            k("Next Proble&m", "F8", Function(8, normal)),
            k("Pre&vious Problem", "Shift+F8", Function(8, shift)),
            Item::separator(),
            k("Go Bac&k", "Alt+←", crate::input::Key::Nav(Nav::Left, alt)),
            k(
                "Go For&ward",
                "Alt+→",
                crate::input::Key::Nav(Nav::Right, alt),
            ),
        ],
        3 => vec![
            k("&Word Wrap", "Alt+Z", Alt('z')),
            k("&Line Numbers", "Alt+L", Alt('l')),
            a("White&space", "", Whitespace),
            k("&Explorer", "Ctrl+B", Ctrl('b')),
        ],
        4 => vec![
            k("Switch Documents…", "Ctrl+Tab", crate::input::Key::CtrlTab),
            k("Last Document", "Alt+0", Alt('0')),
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

/// Keep action indices stable when the optional Terminal menu appears
/// immediately before Help. The visible order also drives arrow keys.
const ORDER: [usize; 7] = [0, 1, 2, 3, 4, 6, 5];
pub fn slots(count: usize) -> impl Iterator<Item = (usize, usize, &'static str)> {
    let mut x = 2;
    ORDER.into_iter().filter(move |&i| i < count).map(move |i| {
        let start = x;
        x += TITLES[i].len() + 3;
        (i, start, TITLES[i])
    })
}

pub(crate) fn adjacent(count: usize, current: usize, right: bool) -> usize {
    let slot = slots(count).position(|(i, _, _)| current == i).unwrap_or(0);
    let next = if right { slot + 1 } else { slot + count - 1 } % count;
    slots(count).nth(next).unwrap().0
}

pub fn positions() -> impl Iterator<Item = (usize, &'static str)> {
    slots(6).map(|(_, x, title)| (x, title))
}
pub fn at(x: usize, count: usize) -> Option<usize> {
    slots(count).find_map(|(i, start, name)| {
        (start - 1..start + name.len() + 1)
            .contains(&x)
            .then_some(i)
    })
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
        let width = if self.bar.is_some() {
            let (label, hint) = self.items.iter().fold((1, 0), |(l, h), item| {
                (
                    l.max(width::cells(&item.label)),
                    h.max(width::cells(&item.hint)),
                )
            });
            label + hint + 6
        } else {
            self.items.iter().map(Item::width).max().unwrap_or(12)
        };
        let w = width.min(cols);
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
    pub(crate) fn step(&mut self, forward: bool, wrap: bool) {
        let n = self.items.len();
        for delta in 1..=n {
            let i = if forward {
                (self.selected + delta) % n
            } else {
                (self.selected + n - delta) % n
            };
            if !wrap && (forward && i <= self.selected || !forward && i >= self.selected) {
                return;
            }
            if self.items[i].selectable() {
                self.selected = i;
                return;
            }
        }
    }
    pub fn hit(&self, rows: usize, cols: usize, x: usize, y: usize) -> Option<usize> {
        let (r, first) = self.rect(rows, cols);
        if self.open && r.w >= 5 && r.contains(x, y) && y > r.y && y + 1 < r.y + r.h {
            let item = first + y - r.y - 1;
            (item < self.items.len()).then_some(item)
        } else {
            None
        }
    }
}
