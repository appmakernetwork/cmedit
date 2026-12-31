//! Reusable text fields and keyboard focus for dialogs.
pub(crate) mod help;
use crate::{
    buffer::byte_at,
    document::Stamp,
    input::{Key, Nav},
    width,
};
use std::path::PathBuf;

// Accommodate extended-length Windows paths even after UTF-8 conversion.
// Never turn a document-sized paste into a path or silently truncate it.
pub(crate) const PATH_PASTE_LIMIT: usize = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Open,
    SaveAs,
    PictureSaveAs,
    PictureReplace(PathBuf, Option<Stamp>),
    PictureResize,
    PictureColor,
    PictureNumber,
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
    DeleteItems(Vec<crate::browser::Operation>),
    FileClash(Vec<crate::browser::Operation>, Vec<crate::browser::Clash>),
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
        Self::from_text(label, value.to_owned())
    }
    fn from_text(label: &str, text: String) -> Self {
        Self {
            label: label.into(),
            cursor: text.chars().count(),
            pristine: !text.is_empty(),
            text,
        }
    }
    fn clear_selection(&mut self) {
        // A Find field can start out holding a whole selected document.
        if self.text.capacity() > 64 * 1024 {
            self.text = String::new();
        } else {
            self.text.clear();
        }
        self.cursor = 0;
        self.pristine = false;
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
            self.clear_selection();
        }
        let byte = byte_at(&self.text, self.cursor);
        self.text.insert_str(byte, s);
        self.cursor += s.chars().count();
    }
    pub(crate) fn paste(
        &mut self,
        s: String,
    ) -> std::result::Result<(), std::collections::TryReserveError> {
        if self.pristine || self.text.is_empty() {
            self.cursor = s.chars().count();
            self.text = s;
            self.pristine = false;
        } else {
            self.text.try_reserve(s.len())?;
            self.insert(&s);
        }
        Ok(())
    }
    // Check the inserted byte count before allocating or copying a
    // potentially very large bracketed paste into a short search field.
    pub(crate) fn edit_limited(&mut self, key: &Key, limit: usize) -> bool {
        let extra = match key {
            Key::Char(c) => c.len_utf8(),
            Key::Paste(s) | Key::Truncated(s) => s.len(),
            Key::ModEnter => 1,
            _ => return self.edit(key),
        };
        let kept = if self.pristine { 0 } else { self.text.len() };
        if kept.saturating_add(extra) > limit {
            self.cursor = self.text.chars().count();
            self.pristine = false;
            return false;
        }
        self.edit(key)
    }
    pub fn edit(&mut self, key: &Key) -> bool {
        match key {
            Key::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            Key::Paste(s) | Key::Truncated(s) => self.insert(s),
            Key::ModEnter => self.insert("\n"),
            Key::Backspace | Key::Ctrl('h') | Key::Nav(Nav::Delete, _) => {
                if self.pristine {
                    self.clear_selection();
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
            Key::Nav(Nav::Right, _) => {
                self.cursor = (self.cursor + 1).min(self.text.chars().count())
            }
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
                self.cursor = self.text.chars().count();
                return true;
            }
            _ => return false,
        }
        self.pristine = false;
        true
    }
}

#[test]
fn short_fields_reject_oversized_edits_without_growing_or_splitting_utf8() {
    let mut f = Field::new("Search", "éclair");
    let cap = f.text.capacity();
    assert!(!f.edit_limited(&Key::Paste("abc".repeat(1 << 20)), 8192));
    assert_eq!(f.text, "éclair");
    assert_eq!(f.text.capacity(), cap);
    assert_eq!(f.cursor, 6);
    assert!(!f.edit_limited(&Key::Char('é'), 8));
    assert!(f.edit_limited(&Key::Char('x'), 8));
    assert!(f.edit_limited(&Key::Ctrl('a'), 8));
    assert!(f.edit_limited(&Key::Truncated("🌲🌲".into()), 8));
    assert_eq!(f.text, "🌲🌲");
    assert_eq!(f.cursor, 2);
}

/// A value picker inside a dialog. Each row has one focus stop. A section
/// and a help line describe the row without accepting input themselves.
#[derive(Clone, Debug)]
pub struct Choice {
    pub label: &'static str,
    pub values: &'static [&'static str],
    pub index: usize,
    pub section: Option<&'static str>,
    pub hint: &'static str,
}

pub(crate) fn cycle_index(current: usize, len: usize, next: bool) -> usize {
    if len <= 1 {
        return 0;
    }
    let i = current.min(len - 1);
    if next {
        (i + 1) % len
    } else if i == 0 {
        len - 1
    } else {
        i - 1
    }
}

impl Choice {
    pub fn cycle(&mut self, next: bool) {
        self.index = cycle_index(self.index, self.values.len(), next);
    }
    pub fn value(&self) -> &'static str {
        self.values.get(self.index).copied().unwrap_or_default()
    }
    fn control_width(&self) -> usize {
        self.values
            .iter()
            .map(|s| width::cells(s))
            .max()
            .unwrap_or(0)
            + 4
    }
}

#[derive(Debug)]
pub struct Dialog {
    pub kind: Kind,
    pub title: String,
    pub message: String,
    pub fields: Vec<Field>,
    pub checks: Vec<(String, bool)>,
    pub choices: Vec<Choice>,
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
                "CMeDit ",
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
            choices: vec![],
            buttons: buttons.iter().map(|&s| s.into()).collect(),
            focus: 0,
            note: String::new(),
            live_find: None,
        }
    }
    pub fn field(self, label: &str, value: &str) -> Self {
        self.owned_field(label, value.to_owned())
    }
    pub(crate) fn owned_field(mut self, label: &str, value: String) -> Self {
        self.fields.push(Field::from_text(label, value));
        self
    }
    pub fn check(mut self, label: &str, on: bool) -> Self {
        self.checks.push((label.into(), on));
        self
    }
    pub fn value(&self, i: usize) -> &str {
        &self.fields[i].text
    }
    pub fn choice(mut self, mut row: Choice) -> Self {
        row.index = row.index.min(row.values.len().saturating_sub(1));
        self.choices.push(row);
        self
    }
    pub fn choices_start(&self) -> usize {
        self.fields.len() + self.checks.len()
    }
    pub fn focused_choice(&self) -> Option<usize> {
        self.focus
            .checked_sub(self.choices_start())
            .filter(|&i| i < self.choices.len())
    }
    pub fn buttons_start(&self) -> usize {
        self.choices_start() + self.choices.len()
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
        let total = (nb + self.buttons.len()).max(1);
        if let Some(i) = self.focused_choice()
            && matches!(
                key,
                Key::Nav(Nav::Left | Nav::Right, _) | Key::Char(' ') | Key::Enter
            )
        {
            self.choices[i].cycle(!matches!(key, Key::Nav(Nav::Left, _)));
            return Result::Stay;
        }
        match key {
            Key::Esc => return Result::Cancel,
            Key::Ctrl('v') if self.focus < nf => return Result::Paste,
            Key::Ctrl('c' | 'x') if self.focus < nf => {
                let field = &mut self.fields[self.focus];
                if *key == Key::Ctrl('x') {
                    let text = std::mem::take(&mut field.text);
                    field.clear_selection();
                    return Result::Copy(text);
                }
                return Result::Copy(field.text.clone());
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
            .max(width::cells(&self.note) + 4)
            .max(
                self.choices
                    .iter()
                    .map(|c| {
                        width::cells(c.label)
                            .saturating_add(c.control_width() + 2)
                            .max(width::cells(c.hint))
                            .max(width::cells(c.section.unwrap_or_default()))
                            + 4
                    })
                    .max()
                    .unwrap_or(0),
            );
        let height = 4
            + 2 * (groups.len() - 1)
            + self.message.lines().count()
            + self.fields.iter().map(Field::height).sum::<usize>()
            + self.checks.len()
            + self
                .choices
                .iter()
                .map(|c| 1 + usize::from(c.section.is_some()))
                .sum::<usize>()
            + usize::from(!self.fields.is_empty());
        Rect::centered(rows, cols, height, width)
    }
    /// Draw and hit-test the very same value span, measured in cells.
    pub(crate) fn choice_controls(&self, r: Rect) -> impl Iterator<Item = Rect> + '_ {
        let mut y = r.y
            + 1
            + self.message.lines().count()
            + usize::from(!self.fields.is_empty())
            + self.fields.iter().map(Field::height).sum::<usize>()
            + self.checks.len();
        self.choices
            .iter()
            .map(move |c| {
                y += usize::from(c.section.is_some());
                let w = c.control_width().min(r.w.saturating_sub(4));
                let rect = Rect {
                    x: r.x + r.w.saturating_sub(w + 2),
                    y,
                    w,
                    h: 1,
                };
                y += 1;
                rect
            })
            .take_while(move |a| a.y < (r.y + r.h).saturating_sub(3))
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
