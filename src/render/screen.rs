//! Logical terminal cells and ANSI emission. A double-width character is
//! always followed by a continuation cell, including in the previous frame.
use crate::{
    dialog::Rect,
    editor::scroll::{Axis, Bar},
    width,
};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Text,
    Menu,
    MenuActive,
    MenuItem,
    MenuSelected,
    MenuAccel,
    MenuDim,
    MenuStrong,
    Hot,
    Focus,
    /// Opening chevron of a Settings switch. Plain terminals keep the
    /// readable ‹ on › / ‹ off › control in the underlying cells.
    Switch {
        focus: bool,
        on: bool,
    },
    Gutter,
    GutterIssue(crate::lint::Severity),
    ActiveNumber,
    Selected,
    Border,
    Panel,
    Title,
    Dim,
    Field,
    Button,
    Input,
    Status,
    Notice,
    Hint,
    HintKey,
    Key,
    Scroll,
    Bracket,
    Find,
    Marker,
    Error,
    Issue(crate::lint::Severity, crate::vt::Paint),
    Undercurl([u8; 3], crate::vt::Paint),
    Badge(crate::folder::git::State),
    Terminal(crate::vt::Paint),
    Rich(crate::formats::Emphasis, Option<[u8; 3]>),
    Pixels(u8, u8),
    Keyword,
    String,
    Number,
    Comment,
    Type,
    Operator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub style: Style,
    pub(super) marks: Option<Box<str>>,
    /// Replace this cell and the following space in a graphical file row.
    /// The original character remains available to a cell-only terminal.
    pub(super) icon: Option<crate::icons::Icon>,
    link: u16,
}

#[cfg(test)]
impl Cell {
    pub(crate) fn marks(&self) -> &str {
        self.marks.as_deref().unwrap_or_default()
    }
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            style: Style::Text,
            marks: None,
            icon: None,
            link: 0,
        }
    }
}

#[derive(Default, Debug)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct Screen {
    pub cols: usize,
    pub rows: usize,
    pub cells: Vec<Cell>,
    // Only graphical text can show partial rows beyond the cell grid.
    // Keep them out of the VT stream and the popup/status rows.
    pub(super) extra: Vec<Cell>,
    pub cursor: Option<(usize, usize)>,
    pub overwrite: bool,
    pub shape: Option<u8>,
    pub(super) theme: super::theme::Theme,
    pub(super) rep: bool,
    pub(super) undercurl: bool,
    pub(super) can_scroll: bool,
    pub(super) scroll: Option<Scroll>,
    pub(super) vertical: Option<Bar>,
    pub(super) horizontal: Option<Bar>,
    links: Vec<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scroll {
    pub top: usize,
    pub height: usize,
    pub pos: usize,
    pub doc: u64,
    pub left: usize,
    pub width: usize,
}
#[derive(Clone, Copy)]
struct Shift {
    top: usize,
    end: usize,
    delta: isize,
}
impl Shift {
    fn source(self, y: usize) -> Option<usize> {
        if !(self.top..self.end).contains(&y) {
            return Some(y);
        }
        y.checked_add_signed(self.delta)
            .filter(|i| (self.top..self.end).contains(i))
    }
}

/// Keep room for ordinary window adjustments, but give back large grids
/// when a split or a smaller remote terminal needs less than half of one.
pub(super) fn oversized(capacity: usize, needed: usize) -> bool {
    capacity > (512 * 1024 / size_of::<Cell>()).max(needed.saturating_mul(2))
}

impl Screen {
    pub fn reset(&mut self, rows: usize, cols: usize) {
        let len = rows * cols;
        if oversized(self.cells.capacity(), len) {
            *self = Self::default();
        }
        self.cols = cols;
        self.rows = rows;
        if self.cells.len() == len {
            self.cells.fill(Cell::default());
        } else {
            self.cells.clear();
            self.cells.resize(len, Cell::default());
        }
        self.extra.clear();
        self.cursor = None;
        self.overwrite = false;
        self.shape = None;
        self.rep = false;
        self.can_scroll = false;
        self.scroll = None;
        self.vertical = None;
        self.horizontal = None;
        self.links.clear();
    }
    /// The same bounds back plain cells, graphical strips and native
    /// layers. Keep the cells available as the portable fallback.
    pub(super) fn scrollbar(&mut self, bar: Bar) {
        let r = bar.rect;
        let (pos, len) = bar.thumb();
        match bar.axis {
            Axis::Vertical => {
                self.vertical = Some(bar);
                for j in 0..r.h {
                    let ch = if (pos..pos + len).contains(&j) {
                        '█'
                    } else {
                        '│'
                    };
                    self.put(r.y + j, r.x, ch, Style::Scroll);
                }
            }
            Axis::Horizontal => {
                self.horizontal = Some(bar);
                self.fill(r.y, r.x, r.w, '─', Style::Scroll);
                self.fill(r.y, r.x + pos, len, '█', Style::Scroll);
            }
        }
    }

    /// An active graphical track is one continuous image. Don't cover it
    /// with individual text strips, including in zoomed or partial rows.
    pub(super) fn content_end(&self, y: usize) -> usize {
        [self.vertical, self.horizontal]
            .into_iter()
            .flatten()
            .find(|bar| bar.rect.contains(bar.rect.x, y))
            .map_or(self.cols, |bar| bar.rect.x)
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
        if x > 0 && self.cells[i - 1].icon.is_some() {
            self.cells[i - 1].icon = None;
        }
        if x + 1 < self.cols && self.cells[i + 1].ch == '\0' {
            self.cells[i + 1] = Cell::default()
        }
        let c = if c.is_control() { '�' } else { c };
        self.cells[i] = Cell {
            ch: c,
            style,
            marks: None,
            icon: None,
            link: 0,
        };
    }
    pub(super) fn file_icon(&mut self, y: usize, x: usize, icon: crate::icons::Icon) {
        if y < self.rows && x + 1 < self.cols {
            self.cells[y * self.cols + x].icon = Some(icon);
        }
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
        if old.chars().count() < 8 {
            cell.marks = Some(format!("{old}{c}").into_boxed_str())
        }
    }
    pub fn string(&mut self, y: usize, x: usize, s: &str, style: Style) {
        self.clip(y, x, self.cols.saturating_sub(x), s, style);
    }
    pub fn clip(&mut self, y: usize, x: usize, w: usize, s: &str, style: Style) {
        self.styled(y, x, w, s, |_| style)
    }
    pub(super) fn styled(
        &mut self,
        y: usize,
        x: usize,
        w: usize,
        s: &str,
        mut at: impl FnMut(usize) -> Style,
    ) {
        if x >= self.cols || y >= self.rows {
            return;
        }
        let mut d = 0;
        for (i, c) in s.chars().enumerate() {
            let style = at(i);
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
            self.clip(y, tx, w - 2, &s, Style::Title);
        }
    }
    pub fn line_text(&self, y: usize) -> String {
        self.cells[y * self.cols..(y + 1) * self.cols]
            .iter()
            .filter(|c| c.ch != '\0')
            .map(|c| c.ch)
            .collect()
    }

    pub(super) fn register(&mut self, uri: String) -> u16 {
        if self.links.len() >= u16::MAX as usize {
            return 0;
        }
        self.links.push(uri);
        self.links.len() as u16
    }
    pub(super) fn link_cells(&mut self, y: usize, x: usize, count: usize, id: u16) {
        if y >= self.rows || x >= self.cols {
            return;
        }
        let start = y * self.cols + x;
        for c in &mut self.cells[start..start + count.min(self.cols - x)] {
            c.link = id
        }
    }
    pub fn target(&self, y: usize, x: usize) -> Option<&str> {
        if y >= self.rows || x >= self.cols {
            return None;
        }
        let id = self.cells[y * self.cols + x].link;
        self.uri(id)
    }
    fn uri(&self, id: u16) -> Option<&str> {
        self.links
            .get((id as usize).checked_sub(1)?)
            .map(String::as_str)
    }
    fn same(&self, cell: &Cell, p: &Screen, other: &Cell) -> bool {
        cell == other && (cell.link == 0 || self.uri(cell.link) == p.uri(other.link))
    }
    fn row(&self, y: usize) -> &[Cell] {
        &self.cells[y * self.cols..(y + 1) * self.cols]
    }
    pub(super) fn pixel_row(&self, y: usize) -> &[Cell] {
        if y < self.rows {
            self.row(y)
        } else {
            let i = (y - self.rows) * self.cols;
            &self.extra[i..i + self.cols]
        }
    }
    /// A scroll hint only proposes a shift. Verify the savings against real
    /// cells, then diff against the post-scroll state including exposed rows.
    fn shift(&self, previous: &Screen) -> Option<Shift> {
        if !self.can_scroll {
            return None;
        }
        let now = self.scroll?;
        let old = previous.scroll?;
        if now.pos == old.pos
            || old
                != (Scroll {
                    pos: old.pos,
                    ..now
                })
            || now.height < 2
            || now.top + now.height > self.rows
            || now.pos.abs_diff(old.pos) >= now.height
        {
            return None;
        }
        let op = Shift {
            top: now.top,
            end: now.top + now.height,
            delta: now.pos as isize - old.pos as isize,
        };
        let (mut plain, mut moved) = (0usize, 0usize);
        let blank = Cell::default();
        for y in op.top..op.end {
            let row = self.row(y);
            let before = previous.row(y);
            let predicted = op.source(y).map(|n| previous.row(n));
            for (x, cell) in row.iter().enumerate() {
                plain += usize::from(!self.same(cell, previous, &before[x]));
                moved +=
                    usize::from(!self.same(cell, previous, predicted.map_or(&blank, |r| &r[x])));
            }
        }
        (moved + 24 < plain).then_some(op)
    }

    pub(super) fn can_diff(&self, old: &Self) -> bool {
        self.cols == old.cols
            && self.rows == old.rows
            && self.theme == old.theme
            && self.undercurl == old.undercurl
    }

    /// Sixel pixels share the terminal's text surface. Use the same cell
    /// and hyperlink comparison as emit, including its one-cell bridges.
    pub(super) fn changed(&self, old: &Self, r: Rect) -> bool {
        debug_assert!(self.can_diff(old));
        let right = r.x.saturating_add(r.w).min(self.cols);
        if r.x >= right {
            return false;
        }
        (r.y..r.y.saturating_add(r.h).min(self.rows)).any(|y| {
            let row = self.row(y);
            let before = old.row(y);
            let changed = |x: usize| !self.same(&row[x], old, &before[x]);
            (r.x..right).any(changed)
                || right == r.x + 1
                    && r.x > 0
                    && right < self.cols
                    && changed(r.x - 1)
                    && changed(right)
        })
    }

    /// Force a redraw of just the cells under a changed transparent
    /// Sixel. Only mark the previous frame. A control character can
    /// never occur in a newly drawn cell or reach the output this way.
    pub(super) fn damage(&mut self, r: Rect) {
        let right = r.x.saturating_add(r.w).min(self.cols);
        if r.x >= right {
            return;
        }
        for y in r.y..r.y.saturating_add(r.h).min(self.rows) {
            let start = y * self.cols;
            for cell in &mut self.cells[start + r.x..start + right] {
                cell.ch = '\x01';
            }
        }
    }

    pub fn emit(&self, previous: Option<&Self>, out: &mut String) {
        let previous = previous.filter(|s| self.can_diff(s));
        out.clear();
        out.push_str("\x1b[?2026h\x1b[?25l");
        if previous.is_none() {
            out.push_str("\x1b[0m\x1b[2J")
        }
        let shift = previous.and_then(|old| self.shift(old));
        if let Some(op) = shift {
            let direction = if op.delta > 0 { 'S' } else { 'T' };
            let _ = write!(
                out,
                "\x1b[0m\x1b[{};{}r\x1b[{}{direction}\x1b[r",
                op.top + 1,
                op.end,
                op.delta.unsigned_abs()
            );
        }
        let mut current = None;
        let mut link = 0;
        for y in 0..self.rows {
            let row = self.row(y);
            let old = previous.and_then(|p| {
                shift
                    .map_or(Some(y), |op| op.source(y))
                    .map(|i| (p, p.row(i)))
            });
            let same = |x: usize| {
                old.map_or_else(
                    || !self.theme.paints_background() && row[x] == Cell::default(),
                    |(p, r)| self.same(&row[x], p, &r[x]),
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
                        if cell.link != link {
                            if link != 0 {
                                out.push_str("\x1b]8;;\x1b\\")
                            }
                            link = cell.link;
                            if let Some(uri) = self.uri(link) {
                                let _ =
                                    write!(out, "\x1b]8;id={:x};{uri}\x1b\\", crate::link::id(uri));
                            }
                        }
                        if current != Some(cell.style) {
                            // Consecutive half blocks already have plain
                            // indexed colours with all flags clear. Leave
                            // unchanged channels alone, even across runs.
                            match (current, cell.style) {
                                (Some(Style::Pixels(a, b)), Style::Pixels(top, bottom))
                                    if top >= 16 && bottom >= 16 =>
                                {
                                    if a == top {
                                        let _ = write!(out, "\x1b[48;5;{bottom}m");
                                    } else if b == bottom {
                                        let _ = write!(out, "\x1b[38;5;{top}m");
                                    } else {
                                        let _ = write!(out, "\x1b[38;5;{top};48;5;{bottom}m");
                                    }
                                }
                                _ => self.theme.emit(cell.style, self.undercurl, out),
                            }
                            current = Some(cell.style);
                        }
                        out.push(cell.ch);
                        if let Some(s) = &cell.marks {
                            out.push_str(s)
                        } else if self.rep && (' '..='~').contains(&cell.ch) {
                            let start = x;
                            while x + 1 < self.cols && row[x + 1] == *cell && !same(x + 1) {
                                x += 1
                            }
                            let repeat = x - start;
                            if repeat >= 3 {
                                let _ = write!(out, "\x1b[{repeat}b");
                            } else {
                                out.extend(std::iter::repeat_n(cell.ch, repeat))
                            }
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
        if link != 0 {
            out.push_str("\x1b]8;;\x1b\\")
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

#[cfg(test)]
mod pixel_tests {
    use super::*;
    use crate::vt::Vt;
    #[test]
    fn half_block_deltas_round_trip_across_rows_and_text_resets() {
        let mut screen = Screen::default();
        screen.reset(3, 6);
        let mut vt = Vt::new(3, 6, 0);
        let mut first = String::new();
        for (y, row) in [
            [(16, 32), (16, 80), (123, 80), (184, 251)],
            [(184, 74), (233, 74), (7, 8), (93, 251)],
        ]
        .into_iter()
        .enumerate()
        {
            for (i, (a, b)) in row.into_iter().enumerate() {
                screen.put(y, i, '▀', Style::Pixels(a, b));
            }
        }
        screen.put(1, 4, 'z', Style::MenuActive);
        screen.put(1, 5, '▀', Style::Pixels(229, 89));
        screen.emit(None, &mut first);
        assert!(first.contains("▀\x1b[48;5;80m▀\x1b[38;5;123m▀"));
        vt.feed(first.as_bytes());
        let verify = |vt: &Vt, s: &Screen| {
            for y in 0..2 {
                let actual = vt.view(0, y);
                for (x, c) in s.row(y).iter().enumerate() {
                    if matches!(c.style, Style::Pixels(..)) {
                        assert_eq!(actual[x].ch, c.ch);
                        assert_eq!(actual[x].paint, s.theme.paint(c.style));
                    }
                }
            }
        };
        verify(&vt, &screen);
        let mut second = Screen::default();
        second.reset(3, 6);
        second.cells.clone_from(&screen.cells);
        second.put(0, 0, '▀', Style::Pixels(23, 67));
        second.put(1, 3, '▀', Style::Pixels(23, 44));
        let mut update = String::new();
        second.emit(Some(&screen), &mut update);
        vt.feed(update.as_bytes());
        verify(&vt, &second);
    }
}
