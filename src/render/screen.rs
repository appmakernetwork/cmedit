//! Logical terminal cells and ANSI emission. A double-width character is
//! always followed by a continuation cell, including in the previous frame.
use crate::{dialog::Rect, width};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Text,
    Menu,
    Hot,
    Focus,
    Gutter,
    ActiveNumber,
    Selected,
    Border,
    Panel,
    Input,
    Status,
    Notice,
    Hint,
    Key,
    Scroll,
    Bracket,
    Marker,
    Error,
    Issue(crate::lint::Severity),
    Terminal(crate::vt::Paint),
    Rich(crate::formats::Emphasis),
    Pixels(u8, u8),
    Keyword,
    String,
    Number,
    Comment,
    Type,
    Operator,
}

impl Style {
    pub(super) fn sgr(self) -> &'static str {
        match self {
            Self::Terminal(_) | Self::Text | Self::Pixels(_, _) | Self::Rich(_) => "0",
            Self::Issue(crate::lint::Severity::Error) => "0;4;91",
            Self::Issue(crate::lint::Severity::Warning) => "0;4;93",
            Self::Issue(crate::lint::Severity::Info) => "0;4;96",
            Self::Menu => "0;30;47",
            Self::Hot => "0;1;34;47",
            Self::Focus => "0;1;97;44",
            Self::Gutter | Self::Marker | Self::Scroll => "0;90",
            Self::ActiveNumber => "0;1;96",
            Self::Selected => "0;97;44",
            Self::Border => "0;1;34;47",
            Self::Panel => "0;30;47",
            Self::Input => "0;97;44",
            Self::Status => "0;30;46",
            Self::Notice => "0;1;30;46",
            Self::Hint => "0;37",
            Self::Key => "0;1;96",
            Self::Bracket => "0;1;30;103",
            Self::Error => "0;1;31;47",
            Self::Keyword => "0;1;95",
            Self::String => "0;92",
            Self::Number => "0;93",
            Self::Comment => "0;90",
            Self::Type => "0;96",
            Self::Operator => "0;94",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
    marks: Option<Box<str>>,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: Style::Text,
            marks: None,
        }
    }
}

#[derive(Default, Debug)]
pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
    pub overwrite: bool,
    pub shape: Option<u8>,
    pub(super) theme: super::theme::Theme,
}

impl Screen {
    pub fn reset(&mut self, rows: usize, cols: usize) {
        self.cols = cols;
        self.rows = rows;
        self.cells.resize(rows * cols, Cell::default());
        self.cells.fill(Cell::default());
        self.cursor = None;
        self.overwrite = false;
        self.shape = None;
    }
    pub fn put(&mut self, y: usize, x: usize, c: char, style: Style) {
        if x >= self.cols || y >= self.rows {
            return;
        }
        let i = y * self.cols + x;
        // Painting a pop-up across either half of a wide glyph must clear
        // its other half, even if that half lies just outside the pop-up.
        if x > 0 && self.cells[i].ch == '\0' {
            self.cells[i - 1] = Cell::default()
        }
        if x + 1 < self.cols && self.cells[i + 1].ch == '\0' {
            self.cells[i + 1] = Cell::default()
        }
        let c = if c.is_control() { '�' } else { c };
        self.cells[i] = Cell {
            ch: c,
            style,
            marks: None,
        };
    }
    pub fn wide(&mut self, y: usize, x: usize, c: char, style: Style) {
        if x + 1 >= self.cols || y >= self.rows {
            return;
        }
        self.put(y, x + 1, ' ', style);
        self.put(y, x, c, style);
        self.cells[y * self.cols + x + 1].ch = '\0';
    }
    pub fn mark(&mut self, y: usize, x: usize, c: char) {
        if x >= self.cols || y >= self.rows || c.is_control() {
            return;
        }
        let mut i = y * self.cols + x;
        if self.cells[i].ch == '\0' && x > 0 {
            i -= 1
        }
        let cell = &mut self.cells[i];
        let old = cell.marks.as_deref().unwrap_or("");
        if old.len() < 64 {
            cell.marks = Some(format!("{old}{c}").into_boxed_str())
        }
    }
    pub fn string(&mut self, y: usize, x: usize, s: &str, style: Style) {
        self.clip(y, x, self.cols.saturating_sub(x), s, style);
    }
    pub fn clip(&mut self, y: usize, x: usize, w: usize, s: &str, style: Style) {
        if x >= self.cols || y >= self.rows {
            return;
        }
        let mut d = 0;
        for c in s.chars() {
            if width::invisible(c) {
                continue;
            }
            let a = width::glyph(d, c);
            if d + a > w || x + d + a > self.cols {
                break;
            }
            match a {
                0 => self.mark(y, x + d - 1, c),
                2 => self.wide(y, x + d, c, style),
                _ if width::combining(c) => {
                    self.put(y, x + d, ' ', style);
                    self.mark(y, x + d, c)
                }
                _ => self.put(y, x + d, c, style),
            }
            d += a;
        }
    }
    pub fn fill(&mut self, y: usize, x: usize, w: usize, c: char, style: Style) {
        for i in x..(x + w).min(self.cols) {
            self.put(y, i, c, style)
        }
    }
    pub fn panel(&mut self, r: Rect, title: &str) {
        let Rect { y, x, h, w } = r;
        if w < 2 || h < 2 {
            return;
        }
        for row in y..y + h {
            self.fill(row, x, w, ' ', Style::Panel)
        }
        for row in y..y + h {
            self.put(row, x, '│', Style::Border);
            self.put(row, x + w - 1, '│', Style::Border);
        }
        for (row, l, r) in [(y, '┌', '┐'), (y + h - 1, '└', '┘')] {
            self.fill(row, x + 1, w - 2, '─', Style::Border);
            self.put(row, x, l, Style::Border);
            self.put(row, x + w - 1, r, Style::Border);
        }
        if !title.is_empty() {
            let s = format!(" {title} ");
            let tx = x + (w.saturating_sub(width::cells(&s)) / 2).max(1);
            self.clip(y, tx, w - 2, &s, Style::Border);
        }
    }
    pub fn line_text(&self, y: usize) -> String {
        self.cells[y * self.cols..(y + 1) * self.cols]
            .iter()
            .filter(|c| c.ch != '\0')
            .map(|c| c.ch)
            .collect()
    }

    pub fn emit(&self, previous: Option<&Self>, out: &mut String) {
        let previous = previous
            .filter(|s| self.cols == s.cols && self.rows == s.rows && self.theme == s.theme);
        out.clear();
        out.push_str("\x1b[?2026h\x1b[?25l");
        if previous.is_none() {
            out.push_str("\x1b[0m\x1b[2J")
        }
        let mut current = None;
        for y in 0..self.rows {
            let range = y * self.cols..(y + 1) * self.cols;
            let row = &self.cells[range.clone()];
            let old = previous.map(|p| &p.cells[range]);
            let same = |x: usize| {
                old.map_or_else(
                    || !self.theme.paints_background() && row[x] == Cell::default(),
                    |r| r[x] == row[x],
                )
            };
            let mut x = 0;
            while x < self.cols {
                if same(x) {
                    x += 1;
                    continue;
                }
                if x > 0 && row[x].ch == '\0' {
                    x -= 1;
                }
                let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
                loop {
                    let cell = &row[x];
                    if cell.ch != '\0' {
                        if current != Some(cell.style) {
                            self.theme.emit(cell.style, out);
                            current = Some(cell.style);
                        }
                        out.push(cell.ch);
                        if let Some(s) = &cell.marks {
                            out.push_str(s)
                        }
                    }
                    x += 1;
                    if x == self.cols
                        || (same(x) && row[x].ch != '\0' && (x + 1 == self.cols || same(x + 1)))
                    {
                        break;
                    }
                }
            }
        }
        out.push_str("\x1b[0m");
        if let Some((y, x)) = self.cursor
            && y < self.rows
            && x < self.cols
        {
            let shape = self.shape.unwrap_or(if self.overwrite { 2 } else { 6 });
            let _ = write!(out, "\x1b[{};{}H\x1b[{shape} q\x1b[?25h", y + 1, x + 1);
        }
        out.push_str("\x1b[?2026l");
    }
}
