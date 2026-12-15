//! Reusable text fields and keyboard focus for dialogs.
pub(crate) mod help;
use crate::{
    buffer::byte_at,
    document::Stamp,
    input::{Key, Nav},
    width,
};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    SaveAs,
    PictureSaveAs,
    PictureReplace(PathBuf, Option<Stamp>),
    PictureResize,
    PictureColor,
    SaveAll,
    QuitAll,
    TerminalQuit,
    TerminalClose(u64),
    TerminalKill(u64, u64),
    TerminalFind,
    Filter,
    Download(Vec<PathBuf>),
    Upload(PathBuf),
    DropUpload(Vec<String>, PathBuf),
    Revert,
    CloseFolder,
    NewPath(PathBuf),
    RenamePath(PathBuf),
    DeletePath(PathBuf),
    DeleteItems(Vec<PathBuf>),
    FileClash(Vec<crate::browser::Operation>, usize, Option<Stamp>),
    GoTo,
    Find,
    Replace,
    ReplaceFiles,
    Unsaved,
    Overwrite(PathBuf, Option<Stamp>),
    Message,
    Theme,
    Help(usize),
    About(u8),
    Recovery,
    Changed,
}

#[derive(Debug, Default, Clone)]
pub struct Field {
    pub label: String,
    pub text: String,
    pub cursor: usize,
    pub pristine: bool,
}

impl Field {
    pub fn new(label: &str, value: &str) -> Self {
        Self {
            label: label.into(),
            text: value.into(),
            cursor: value.chars().count(),
            pristine: !value.is_empty(),
        }
    }
    pub fn height(&self) -> usize {
        self.text.split('\n').take(3).count()
    }
    pub fn line_col(&self) -> (usize, usize) {
        let pre = &self.text[..byte_at(&self.text, self.cursor)];
        (
            pre.matches('\n').count(),
            pre.rsplit('\n').next().unwrap().chars().count(),
        )
    }
    pub fn set_position(&mut self, line: usize, col: usize) {
        self.pristine = false;
        let mut n = 0;
        for (i, s) in self.text.split('\n').enumerate() {
            let len = s.chars().count();
            if i == line {
                self.cursor = n + col.min(len);
                return;
            }
            n += len + 1;
        }
        self.cursor = n - 1;
    }
    pub fn insert(&mut self, s: &str) {
        if self.pristine {
            self.text.clear();
            self.cursor = 0;
            self.pristine = false
        }
        let byte = byte_at(&self.text, self.cursor);
        self.text.insert_str(byte, s);
        self.cursor += s.chars().count();
    }
    pub fn edit(&mut self, key: &Key) -> bool {
        let n = self.text.chars().count();
        match key {
            Key::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            Key::Paste(s) | Key::Truncated(s) => self.insert(s),
            Key::ModEnter => self.insert("\n"),
            Key::Backspace | Key::Ctrl('h') | Key::Nav(Nav::Delete, _) => {
                if self.pristine {
                    self.text.clear();
                    self.cursor = 0
                } else {
                    let i = byte_at(&self.text, self.cursor);
                    if matches!(key, Key::Nav(Nav::Delete, _)) {
                        if i < self.text.len() {
                            self.text.remove(i);
                        }
                    } else {
                        let mut left = self.cursor.saturating_sub(1);
                        if *key == Key::Ctrl('h') {
                            let mut it = self.text[..i].chars().rev().peekable();
                            let mut count = 0;
                            while it.next_if(|c| c.is_whitespace()).is_some() {
                                count += 1
                            }
                            left =
                                self.cursor - count - it.take_while(|c| !c.is_whitespace()).count();
                        }
                        self.text.replace_range(byte_at(&self.text, left)..i, "");
                        self.cursor = left;
                    }
                }
            }
            Key::Nav(Nav::Left, _) => self.cursor = self.cursor.saturating_sub(1),
            Key::Nav(Nav::Right, _) => self.cursor = (self.cursor + 1).min(n),
            Key::Nav(Nav::Home, m) => {
                let (l, _) = self.line_col();
                self.set_position(if m.ctrl { 0 } else { l }, 0)
            }
            Key::Nav(Nav::End, m) => {
                let (l, _) = self.line_col();
                self.set_position(if m.ctrl { usize::MAX } else { l }, usize::MAX)
            }
            Key::Nav(nav @ (Nav::Up | Nav::Down), _) => {
                let (l, c) = self.line_col();
                if *nav == Nav::Up && l > 0 {
                    self.set_position(l - 1, c)
                } else if *nav == Nav::Down && self.text.split('\n').nth(l + 1).is_some() {
                    self.set_position(l + 1, c)
                } else {
                    return false;
                }
            }
            Key::Ctrl('a') => {
                self.pristine = true;
                self.cursor = n;
                return true;
            }
            _ => return false,
        }
        self.pristine = false;
        true
    }
}

#[derive(Debug)]
pub struct Dialog {
    pub kind: Kind,
    pub title: String,
    pub message: String,
    pub fields: Vec<Field>,
    pub checks: Vec<(String, bool)>,
    pub buttons: Vec<String>,
    pub focus: usize,
    pub note: String,
    pub(crate) live_find: Option<crate::search::Pattern>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Result {
    Stay,
    Cancel,
    Submit(usize),
    Paste,
    Copy(String),
}

/// The picker and its live preview use the same order. Cancel has no
/// preview and always displays the theme in use before opening the picker.
pub const THEME_CHOICES: [&str; 7] = [
    "auto",
    "dark-terminal",
    "light-terminal",
    "cherry-blossom",
    "flashbang",
    "midnight",
    "graphite",
];
pub(crate) const ABOUT_HEIGHT: usize = 8;
pub(crate) const ABOUT_LAST: u8 = 126;

impl Dialog {
    pub fn about() -> Self {
        Self::new(
            Kind::About(0),
            "About CMeDit",
            concat!(
                "CMeDit Rust ",
                env!("CARGO_PKG_VERSION"),
                "\n",
                "A modeless terminal editor\n",
                "© 2026 Benjamin Marsh — ",
                env!("CARGO_PKG_LICENSE")
            ),
            &["OK"],
        )
    }

    pub(crate) fn about_frame(&self, rows: usize) -> Option<u8> {
        match self.kind {
            Kind::About(frame) if rows >= ABOUT_HEIGHT + 4 + self.message.lines().count() => {
                Some(frame)
            }
            _ => None,
        }
    }

    pub(crate) fn advance_about(&mut self, expected: u8) -> bool {
        if let Kind::About(frame) = &mut self.kind
            && *frame == expected
            && *frame < ABOUT_LAST
        {
            *frame += 1;
            return true;
        }
        false
    }

    pub fn theme(current: &str) -> Self {
        let mut d = Self::new(
            Kind::Theme,
            "Theme",
            "Preview with the arrows. Use Settings to save a default.",
            &[
                "Auto",
                "Dark Terminal",
                "Light Terminal",
                "Cherry Blossom",
                "Flashbang",
                "Midnight",
                "Graphite",
                "Cancel",
            ],
        );
        d.focus = THEME_CHOICES
            .iter()
            .position(|&name| name == current)
            .unwrap_or(0);
        d
    }
    pub fn new(kind: Kind, title: &str, message: &str, buttons: &[&str]) -> Self {
        Self {
            kind,
            title: title.into(),
            message: message.into(),
            fields: vec![],
            checks: vec![],
            buttons: buttons.iter().map(|&s| s.into()).collect(),
            focus: 0,
            note: String::new(),
            live_find: None,
        }
    }
    pub fn field(mut self, label: &str, value: &str) -> Self {
        self.fields.push(Field::new(label, value));
        self
    }
    pub fn check(mut self, label: &str, on: bool) -> Self {
        self.checks.push((label.into(), on));
        self
    }
    pub fn value(&self, i: usize) -> &str {
        &self.fields[i].text
    }
    pub fn buttons_start(&self) -> usize {
        self.fields.len() + self.checks.len()
    }
    // Share the same runs of buttons across sizing, painting and hit
    // testing. Rows wrap at 72 cells, or earlier on a smaller terminal.
    fn button_rows(&self, available: usize) -> Vec<(std::ops::Range<usize>, usize)> {
        let limit = available.clamp(1, 72);
        let mut rows = Vec::new();
        let mut start = 0;
        let mut used = 0;
        for (i, label) in self.buttons.iter().enumerate() {
            let width = (width::cells(label) + 4).min(limit);
            if used != 0 && used + 1 + width > limit {
                rows.push((start..i, used));
                start = i;
                used = 0;
            }
            used += usize::from(used != 0) + width;
        }
        rows.push((start..self.buttons.len(), used));
        rows
    }
    pub fn update(&mut self, key: &Key) -> Result {
        let nf = self.fields.len();
        let nb = self.buttons_start();
        let total = nb + self.buttons.len();
        match key {
            Key::Esc => return Result::Cancel,
            Key::Ctrl('v') if self.focus < nf => return Result::Paste,
            Key::Ctrl('c' | 'x') if self.focus < nf => {
                let field = &mut self.fields[self.focus];
                let s = field.text.clone();
                if *key == Key::Ctrl('x') {
                    *field = Field::new(&field.label, "")
                }
                return Result::Copy(s);
            }
            Key::Tab => self.focus = (self.focus + 1) % total,
            Key::BackTab => self.focus = (self.focus + total - 1) % total,
            Key::Enter => return Result::Submit(self.focus.saturating_sub(nb)),
            Key::Char(' ') if self.focus >= nb => return Result::Submit(self.focus - nb),
            Key::Char(' ') if self.focus >= nf => {
                let check = &mut self.checks[self.focus - nf];
                check.1 = !check.1;
            }
            _ if self.focus < nf && self.fields[self.focus].edit(key) => {}
            Key::Nav(Nav::Left | Nav::Up, _) => self.focus = (self.focus + total - 1) % total,
            Key::Nav(Nav::Right | Nav::Down, _) => self.focus = (self.focus + 1) % total,
            _ => {}
        }
        Result::Stay
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub y: usize,
    pub x: usize,
    pub h: usize,
    pub w: usize,
}
impl Rect {
    pub fn centered(rows: usize, cols: usize, h: usize, w: usize) -> Self {
        let (w, h) = (w.min(cols), h.min(rows));
        Self {
            y: (rows - h) / 2,
            x: (cols - w) / 2,
            h,
            w,
        }
    }
    pub fn contains(self, x: usize, y: usize) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}
impl Dialog {
    pub fn rect(&self, rows: usize, cols: usize) -> Rect {
        if matches!(self.kind, Kind::Help(_)) {
            return self.help_rect(rows, cols);
        }
        if matches!(self.kind, Kind::About(_)) {
            let extra = if self.about_frame(rows).is_some() {
                ABOUT_HEIGHT
            } else {
                0
            };
            return Rect::centered(rows, cols, 4 + self.message.lines().count() + extra, 55);
        }
        let label = self
            .fields
            .iter()
            .map(|f| width::cells(&f.label))
            .max()
            .unwrap_or(0);
        let groups = self.button_rows(cols.saturating_sub(4));
        let buttons = groups.iter().map(|(_, w)| *w).max().unwrap_or(0);
        let width = 30
            .max(buttons + 4)
            .max(width::cells(&self.title) + 6)
            .max(label + 21)
            .max(self.message.lines().map(width::cells).max().unwrap_or(0) + 4)
            .max(width::cells(&self.note) + 4);
        let height = 4
            + 2 * (groups.len() - 1)
            + self.message.lines().count()
            + self.fields.iter().map(Field::height).sum::<usize>()
            + self.checks.len()
            + usize::from(!self.fields.is_empty());
        Rect::centered(rows, cols, height, width)
    }
    pub fn button_positions(&self, r: Rect) -> Vec<Rect> {
        let mut boxes = vec![Rect::default(); self.buttons.len()];
        if r.w < 5 || r.h < 3 {
            return boxes;
        }
        let groups = self.button_rows(r.w - 4);
        let selected = self.focus.saturating_sub(self.buttons_start());
        let active = groups
            .iter()
            .position(|(range, _)| range.contains(&selected))
            .unwrap_or(0);
        let shown = ((r.h - 1) / 2).min(groups.len());
        let first = (active + 1).saturating_sub(shown);
        for (i, (group, width)) in groups.iter().skip(first).take(shown).enumerate() {
            let y = r.y + r.h - 2 - (shown - 1 - i) * 2;
            let mut x = r.x + (r.w - width) / 2;
            for index in group.clone() {
                let w = (width::cells(&self.buttons[index]) + 4).min(r.w - 4);
                boxes[index] = Rect { x, y, w, h: 1 };
                x += w + 1;
            }
        }
        boxes
    }
}
