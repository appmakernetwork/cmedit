//! Standalone incremental terminal emulator. Child bytes become cells and
//! typed events. No child-supplied escape sequence is relayed to the host.
pub mod graphics;
mod keys;
mod line;
mod parse;
pub(crate) use parse::percent_decode;
mod style;
pub use line::{Glyph, text};
use line::{HistoryLine, Row};
use std::{borrow::Cow, collections::VecDeque, sync::Arc};
pub(crate) use style::{BOLD, CURL, DIM, HIDDEN, ITALIC, STRIKE, TRUE};
pub use style::{Paint, REVERSE, UNDERLINE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Reply(Vec<u8>),
    Bell,
    Notify(String, String),
    Clipboard(String),
    Cwd(String, String),
    Mark {
        line: usize,
        col: usize,
        kind: char,
        value: String,
    },
}
#[derive(Debug, Clone, Default, Copy, PartialEq, Eq)]
pub struct Modes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub paste: bool,
    pub focus: bool,
    pub mouse: usize,
    pub mouse_encoding: usize,
    pub sgr_mouse: bool,
    pub pixel_mouse: bool,
    pub sixel_display: bool,
    pub sixel_right: bool,
    pub newline: bool,
    pub insert: bool,
    pub reverse: bool,
    pub sync: bool,
    pub hidden: bool,
}
#[derive(Clone, Copy, Default, Debug)]
struct Cursor {
    x: usize,
    y: usize,
    paint: Paint,
    origin: bool,
    no_wrap: bool,
    charset: [bool; 2],
    g1: bool,
}
struct Grid {
    rows: Vec<Row>,
    width: usize,
    top: usize,
    bottom: usize,
    cursor: Cursor,
    saved: Cursor,
    saved_wrap: bool,
    pending: bool,
    keyboard: Vec<u8>,
}
impl Grid {
    fn new(h: usize, w: usize) -> Self {
        Self {
            rows: (0..h).map(|_| Row::new(w, Paint::default())).collect(),
            width: w,
            top: 0,
            bottom: h - 1,
            cursor: Cursor::default(),
            saved: Cursor::default(),
            saved_wrap: false,
            pending: false,
            keyboard: vec![0],
        }
    }
    fn place(&mut self, x: usize, y: usize) {
        self.pending = false;
        self.cursor.x = x.min(self.width - 1);
        self.cursor.y = if self.cursor.origin {
            y.clamp(self.top, self.bottom)
        } else {
            y.min(self.rows.len() - 1)
        };
    }
    fn cup(&mut self, x: usize, y: usize) {
        self.place(x, y + if self.cursor.origin { self.top } else { 0 })
    }
    fn save(&mut self) {
        self.saved = self.cursor;
        self.saved_wrap = self.pending;
    }
    fn restore(&mut self) {
        let nowrap = self.cursor.no_wrap;
        self.cursor = self.saved;
        self.cursor.no_wrap = nowrap;
        self.place(self.cursor.x, self.cursor.y);
        self.pending = self.saved_wrap && self.saved.x < self.width
    }
    fn vert(&mut self, n: usize, down: bool) {
        let y = self.cursor.y;
        let next = if down {
            (y + n).min(if y <= self.bottom {
                self.bottom
            } else {
                self.rows.len() - 1
            })
        } else {
            y.saturating_sub(n)
                .max(if y >= self.top { self.top } else { 0 })
        };
        self.place(self.cursor.x, next)
    }
    fn resize(&mut self, h: usize, w: usize, mut history: Option<&mut History>) {
        let pushed = (self.cursor.y + 1).saturating_sub(h);
        if pushed > 0 {
            for r in self.rows.drain(..pushed) {
                if let Some(s) = history.as_mut() {
                    s.push(&r)
                }
            }
            self.cursor.y -= pushed;
        }
        self.rows.truncate(h);
        if self.rows.len() < h
            && let Some(history) = history
        {
            let n = history.lines.len().min(h - self.rows.len());
            let mut add: Vec<_> = history
                .lines
                .drain(history.lines.len() - n..)
                .map(|l| {
                    history.bytes -= l.bytes;
                    l.unpack(w)
                })
                .collect();
            add.append(&mut self.rows);
            self.rows = add;
            self.cursor.y += n;
        }
        self.rows.resize_with(h, || Row::new(w, Paint::default()));
        for row in &mut self.rows {
            row.cells.resize(w, Glyph::blank(Paint::default()));
            row.repair(Paint::default());
        }
        self.width = w;
        self.top = 0;
        self.bottom = h - 1;
        // Saved cursor positions stay screen-relative as history moves.
        self.saved.x = self.saved.x.min(w - 1);
        self.saved.y = self.saved.y.min(h - 1);
        self.place(self.cursor.x, self.cursor.y)
    }
}
const MAX_HISTORY_BYTES: usize = 16 * 1024 * 1024;
struct History {
    first: usize,
    cap: usize,
    lines: VecDeque<HistoryLine>,
    bytes: usize,
}
impl History {
    fn push(&mut self, row: &Row) {
        if self.cap == 0 {
            self.first += 1;
            return;
        }
        let l = HistoryLine::pack(row);
        self.bytes += l.bytes;
        self.lines.push_back(l);
        self.trim()
    }
    fn trim(&mut self) {
        while self.lines.len() > self.cap || self.bytes > MAX_HISTORY_BYTES {
            let line = self.lines.pop_front().unwrap();
            self.bytes -= line.bytes;
            self.first += 1;
        }
    }
    fn clear(&mut self) {
        self.first += self.lines.len();
        self.lines.clear();
        self.bytes = 0;
    }
}

pub struct Vt {
    grid: Grid,
    other: Option<Grid>,
    alternate: bool,
    history: History,
    tabs: Vec<bool>,
    pub modes: Modes,
    pub title: String,
    titles: Vec<String>,
    link: Option<Arc<str>>,
    last: Option<char>,
    pub shape: u8,
    parser: parse::Parser,
    events: Vec<Event>,
    pub cell_size: Option<(usize, usize)>,
    graphics: bool,
    pictures: graphics::Store,
    cursor_color: Option<[u8; 3]>,
    pointer: String,
    pub foreground: u32,
    pub background: u32,
}
impl Vt {
    pub fn new(rows: usize, cols: usize, history: usize) -> Self {
        let (h, w) = (rows.clamp(1, 1000), cols.clamp(1, 1000));
        Self {
            grid: Grid::new(h, w),
            other: None,
            alternate: false,
            history: History {
                first: 0,
                cap: history.min(100000),
                lines: VecDeque::new(),
                bytes: 0,
            },
            tabs: (0..w).map(|i| i % 8 == 0).collect(),
            modes: Modes::default(),
            title: String::new(),
            titles: vec![],
            link: None,
            last: None,
            shape: 2,
            parser: Default::default(),
            events: vec![],
            cell_size: None,
            graphics: false,
            pictures: graphics::Store::default(),
            cursor_color: None,
            pointer: String::new(),
            foreground: 0xffffff,
            background: 0,
        }
    }
    /// Only advertise pictures when the outer display can paint them.
    pub fn set_host(&mut self, cell: Option<(usize, usize)>, graphics: bool) {
        self.cell_size = cell.filter(|&(w, h)| (1..=128).contains(&w) && (1..=256).contains(&h));
        if self.graphics && !graphics {
            self.pictures.reset();
        }
        self.graphics = graphics;
    }
    fn graphics_cell(&self) -> Option<(usize, usize)> {
        self.cell_size.filter(|_| self.graphics)
    }
    pub fn cursor_color(&self) -> Option<[u8; 3]> {
        self.cursor_color
    }
    pub fn pointer(&self) -> Option<&str> {
        (!self.pointer.is_empty()).then_some(self.pointer.as_str())
    }
    pub fn rows(&self) -> usize {
        self.grid.rows.len()
    }
    pub fn cols(&self) -> usize {
        self.grid.width
    }
    pub fn cursor(&self) -> Option<(usize, usize)> {
        (!self.modes.hidden).then_some((self.grid.cursor.y, self.grid.cursor.x))
    }
    pub fn keyboard(&self) -> u8 {
        *self.grid.keyboard.last().unwrap()
    }
    pub fn alternate(&self) -> bool {
        self.alternate
    }
    pub fn history_len(&self) -> usize {
        self.history.lines.len()
    }
    pub fn max_scroll(&self) -> usize {
        if self.alternate {
            0
        } else {
            self.history.lines.len()
        }
    }
    pub fn history_bytes(&self) -> usize {
        self.history.bytes
    }
    pub fn clear_scrollback(&mut self) {
        self.history.clear();
        self.clear_pictures(true);
    }
    pub fn set_limit(&mut self, n: usize) {
        self.history.cap = n.min(100000);
        self.history.trim();
        self.pictures.finish(self.first());
    }
    pub fn first(&self) -> usize {
        self.live_top() - self.history_len()
    }
    pub fn live_top(&self) -> usize {
        self.history.first + self.history.lines.len()
    }
    pub fn line(&self, absolute: usize) -> Option<(String, bool)> {
        if absolute < self.live_top() {
            let r = self
                .history
                .lines
                .get(absolute.checked_sub(self.first())?)?;
            return Some((r.text(), r.wrapped.is_some()));
        }
        // Command marks address primary lines even during a full-screen
        // child application. view() and range() use the active screen.
        let primary = if self.alternate {
            self.other.as_ref()?
        } else {
            &self.grid
        };
        let r = primary.rows.get(absolute - self.live_top())?;
        Some((text(&r.cells), r.wrapped.is_some()))
    }
    pub fn cells(&self, absolute: usize) -> Option<Cow<'_, [Glyph]>> {
        if absolute < self.live_top() {
            let line = self
                .history
                .lines
                .get(absolute.checked_sub(self.first())?)?;
            return Some(Cow::Owned(line.unpack(self.cols()).cells));
        }
        Some(Cow::Borrowed(
            &self.grid.rows.get(absolute - self.live_top())?.cells,
        ))
    }
    pub fn view(&self, back: usize, y: usize) -> Cow<'_, [Glyph]> {
        self.cells(self.live_top() - back.min(self.max_scroll()) + y)
            .unwrap_or_default()
    }
    pub fn range(&self, from: (usize, usize), to: (usize, usize)) -> String {
        let ((a, x), (b, z)) = (from.min(to), from.max(to));
        let mut out = String::new();
        for i in a.max(self.first())..=b.min(self.live_top() + self.rows() - 1) {
            let Some(cells) = self.cells(i) else { break };
            let start = if i == a { x.min(cells.len()) } else { 0 };
            let end = if i == b {
                z.min(cells.len())
            } else {
                cells.len()
            };
            let wrap = self.wrapped(i);
            let limit = wrap.map_or(end, |n| end.min(n as usize));
            line::append(
                &mut out,
                &cells[start.min(limit)..limit],
                wrap.is_none() || i == b,
            );
            if i < b && wrap.is_none() {
                out.push('\n')
            }
            if out.len() >= MAX_HISTORY_BYTES {
                break;
            }
        }
        out
    }
    fn wrapped(&self, i: usize) -> Option<u16> {
        if i < self.live_top() {
            self.history.lines[i - self.first()].wrapped
        } else {
            self.grid.rows[i - self.live_top()].wrapped
        }
    }
    pub fn all_text(&self) -> String {
        let mut s = self.range(
            (self.live_top() - self.max_scroll(), 0),
            (self.live_top() + self.rows() - 1, self.cols()),
        );
        s.truncate(s.trim_end_matches('\n').len());
        s
    }
    pub fn resize(&mut self, rows: usize, cols: usize) {
        let (h, w) = (rows.clamp(1, 1000), cols.clamp(1, 1000));
        if (h, w) == (self.rows(), self.cols()) {
            return;
        }
        if let Some(alt) = if self.alternate {
            Some(&self.grid)
        } else {
            self.other.as_ref()
        } {
            self.pictures
                .resize_alt((alt.cursor.y + 1).saturating_sub(h));
        }
        self.grid
            .resize(h, w, (!self.alternate).then_some(&mut self.history));
        if let Some(g) = self.other.as_mut() {
            g.resize(h, w, self.alternate.then_some(&mut self.history))
        }
        self.pictures.finish(self.first());
        self.tabs = (0..w).map(|i| i % 8 == 0).collect();
    }
    fn switch(&mut self, alt: bool, clear: bool) {
        if self.alternate && (!alt || clear) {
            self.pictures.leave_alt();
        }
        if clear && self.alternate {
            self.grid.pending = false;
            for row in &mut self.grid.rows {
                row.clear(self.grid.cursor.paint.blank())
            }
        }
        if alt == self.alternate {
            return;
        }
        let (h, w) = (self.rows(), self.cols());
        let mut g = self.other.take().unwrap_or_else(|| Grid::new(h, w));
        g.cursor = self.grid.cursor;
        g.top = self.grid.top;
        g.bottom = self.grid.bottom;
        if clear && alt {
            for row in &mut g.rows {
                row.clear(Paint::default())
            }
        }
        g.pending = !clear && self.grid.pending;
        std::mem::swap(&mut g, &mut self.grid);
        self.other = Some(g);
        self.alternate = alt;
    }
    fn scroll(&mut self, top: usize, n: usize, up: bool, save: bool) {
        let end = self.grid.bottom + 1;
        if top >= end {
            return;
        }
        let n = n.min(end - top);
        let paint = self.grid.cursor.paint.blank();
        let save_history = up && save && !self.alternate && top == 0 && end == self.rows();
        if !save_history {
            self.move_pictures(top, end - top, n, up);
        }
        let rows = &mut self.grid.rows[top..end];
        if up {
            if save_history {
                for r in &rows[..n] {
                    self.history.push(r)
                }
            }
            rows.rotate_left(n);
            for r in &mut rows[end - top - n..] {
                r.clear(paint)
            }
        } else {
            rows.rotate_right(n);
            for r in &mut rows[..n] {
                r.clear(paint)
            }
        }
    }
    fn index(&mut self, down: bool) {
        let y = self.grid.cursor.y;
        self.grid.pending = false;
        if (down && y == self.grid.bottom) || (!down && y == self.grid.top) {
            self.scroll(self.grid.top, 1, down, true)
        } else if down {
            self.grid.cursor.y = (y + 1).min(self.rows() - 1)
        } else {
            self.grid.cursor.y = y.saturating_sub(1)
        }
    }
    fn linefeed(&mut self) {
        self.grid.rows[self.grid.cursor.y].wrapped = None;
        if self.modes.newline {
            self.grid.cursor.x = 0
        }
        self.index(true)
    }
    fn print(&mut self, mut ch: char) {
        let c = self.grid.cursor;
        let w = self.cols();
        let hidden = c.paint.flags & HIDDEN != 0;
        if ch >= '\u{300}' {
            if width_invisible(ch) {
                return;
            }
            if crate::width::combining(ch) {
                if hidden || c.x == 0 && !self.grid.pending {
                    return;
                }
                let mut x = if self.grid.pending { c.x } else { c.x - 1 };
                let row = &mut self.grid.rows[c.y];
                if row.cells[x].ch == '\0' {
                    x = x.saturating_sub(1)
                }
                row.cells[x].mark(ch);
                return;
            }
        }
        if c.charset[c.g1 as usize] && ('`'..='~').contains(&ch) {
            ch = "◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·"
                .chars()
                .nth(ch as usize - 96)
                .unwrap_or(ch)
        }
        let mut wide = crate::width::char_width(ch) == 2;
        if wide && w == 1 {
            ch = '�';
            wide = false
        }
        if !c.no_wrap && (self.grid.pending || wide && c.x == w - 1) {
            self.grid.rows[c.y].wrapped = Some(if self.grid.pending { w } else { c.x } as u16);
            self.index(true);
            self.grid.cursor.x = 0;
        }
        let Cursor { x, y, paint, .. } = self.grid.cursor;
        if wide && x + 1 == w {
            return;
        }
        let n = if wide { 2 } else { 1 };
        self.erase_picture(y, x, if self.modes.insert { w } else { x + n });
        let row = &mut self.grid.rows[y];
        if self.modes.insert {
            row.shift(x, n, true, paint.blank())
        }
        if row.cells[x].ch == '\0' || row.cells[x].wide() || wide {
            row.erase(x, x + n, paint.blank())
        }
        if hidden {
            // Concealed output must never surface in copy, find or a
            // history line. Preserve cursor advance for double-width input.
            row.cells[x..x + n].fill(Glyph::blank(paint));
        } else {
            row.cells[x] = Glyph::new(ch, paint, &self.link);
            if wide {
                row.cells[x + 1] = Glyph::new('\0', paint, &self.link)
            }
        }
        self.grid.cursor.x = (x + n).min(w - 1);
        self.grid.pending = x + n >= w;
        self.last = Some(ch);
    }
}
fn width_invisible(ch: char) -> bool {
    crate::width::invisible(ch)
        || (crate::width::char_width(ch) == 0 && !crate::width::combining(ch))
}
