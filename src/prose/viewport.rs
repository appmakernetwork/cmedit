use super::{Kind, Line, Metrics, Options, Row, SCALE};
use crate::{
    buffer::{Buffer, Pos},
    vector::font::text::TextFaces,
};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

pub const MAX_LINE: usize = 8192;
const CACHE_CHARS: usize = 65536;
const CACHE_LINES: usize = 512;
const FRAME_CHARS: usize = 32768;

/// Keep only detached, bounded lines. Equality includes the literal text,
/// so a file reload or undo never relies on an address or revision alone.
struct Cached {
    text: Box<str>,
    key: (Metrics, Options, u64),
    weight: usize,
    line: Arc<Line>,
}
#[derive(Default)]
struct Entries {
    lines: HashMap<usize, Cached>,
    weight: usize,
}
#[derive(Default)]
pub struct Cache(RefCell<Entries>);
impl Cache {
    pub fn clear(&self) {
        *self.0.borrow_mut() = Entries::default();
    }
}
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub buffer: &'a Buffer,
    pub faces: &'a TextFaces,
    pub cache: &'a Cache,
    pub metrics: Metrics,
    pub options: Options,
    pub cursor: Pos,
    pub top: usize,
    pub scroll: usize,
    pub pan: usize,
    pub height: usize,
    pub left: usize,
    pub y: usize,
}
pub struct Visible {
    pub line: usize,
    pub index: usize,
    pub layout: Arc<Line>,
    pub y: isize,
}
impl Visible {
    pub fn row(&self) -> &Row {
        &self.layout.rows[self.index]
    }
    pub fn last(&self) -> bool {
        self.index + 1 == self.layout.rows.len()
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Position {
    pub top: usize,
    pub scroll: usize,
    pub pan: usize,
}

impl View<'_> {
    /// Large lines and excessively dense viewports use the editor's
    /// checkpointed, fixed-cell reader instead of an unbounded shape pass.
    pub fn supported(self) -> bool {
        let n = self.buffer.lines();
        if self.height == 0
            || self.metrics.width > 8192
            || self.metrics.gutter + self.metrics.pad * 2 + 4 >= self.metrics.width
            || self.cursor.line >= n
            || self.top >= n
            || self.buffer.len(self.cursor.line) > MAX_LINE
        {
            return false;
        }
        let mut total = 0;
        let end = n.min(self.top + self.height.div_ceil(self.metrics.height) + 1);
        for i in self.top..end {
            let len = self.buffer.len(i);
            total += len;
            if len > MAX_LINE || total > FRAME_CHARS {
                return false;
            }
        }
        true
    }
    fn fence_before(self, line: usize) -> bool {
        if !self.options.markdown {
            return false;
        }
        let mut code = false;
        for i in line.saturating_sub(256)..line {
            let mut it = self
                .buffer
                .chars_from(Pos::start(i))
                .take(128)
                .skip_while(|c| c.is_whitespace());
            if let Some(ch @ ('`' | '~')) = it.next()
                && it.next() == Some(ch)
                && it.next() == Some(ch)
            {
                code = !code;
            }
        }
        code
    }
    fn line_with(self, i: usize, code: bool) -> Arc<Line> {
        let options = Options {
            code,
            hide: self.options.hide && i != self.cursor.line,
            ..self.options
        };
        if self.buffer.len(i) > MAX_LINE {
            // A scroll or a move can cross the edge of a dense viewport.
            // The next frame will use terminal geometry.
            return Arc::new(self.metrics.line(self.faces, "", options));
        }
        let s = self.buffer.line(i);
        let key = (self.metrics, options, self.faces.version);
        let mut cache = self.cache.0.borrow_mut();
        if let Some(c) = cache.lines.get(&i)
            && c.key == key
            && &*c.text == s.as_ref()
        {
            return c.line.clone();
        }
        let line = Arc::new(self.metrics.line(self.faces, &s, options));
        if let Some(old) = cache.lines.remove(&i) {
            cache.weight -= old.weight;
        }
        let weight = self.buffer.len(i) + line.rows.len();
        if cache.weight + weight > CACHE_CHARS || cache.lines.len() >= CACHE_LINES {
            cache.lines.clear();
            cache.weight = 0;
        }
        cache.weight += weight;
        cache.lines.insert(
            i,
            Cached {
                text: s.into_owned().into_boxed_str(),
                weight,
                key,
                line: line.clone(),
            },
        );
        line
    }
    pub fn line(self, i: usize) -> Arc<Line> {
        self.line_with(i, self.fence_before(i))
    }
    pub fn visible(self) -> Vec<Visible> {
        let mut out = vec![];
        let mut code = self.fence_before(self.top);
        let mut y = 0;
        for i in self.top..self.buffer.lines() {
            let layout = self.line_with(i, code);
            if layout.kind == Kind::Fence {
                code = !code;
            }
            let h = layout.height;
            let skip = if i == self.top {
                self.scroll.min(layout.total() - 1)
            } else {
                0
            };
            y -= (skip % h) as isize;
            for index in skip / h..layout.rows.len() {
                if y >= self.height as isize {
                    return out;
                }
                out.push(Visible {
                    line: i,
                    index,
                    layout: layout.clone(),
                    y,
                });
                y += h as isize;
            }
            if y >= self.height as isize {
                break;
            }
        }
        out
    }
    pub fn scroll_x(self) -> usize {
        if self.options.wrap {
            0
        } else {
            self.pan * self.metrics.cell
        }
    }
    pub fn hit(self, x: usize, y: usize) -> Pos {
        let local = y.saturating_sub(self.y).min(self.height - 1) as isize;
        let rows = self.visible();
        let Some(item) = rows
            .iter()
            .find(|r| local < r.y + r.layout.height as isize)
            .or_else(|| rows.last())
        else {
            return Pos::ZERO;
        };
        let x = x.saturating_sub(self.left) + self.scroll_x();
        Pos::new(item.line, item.row().column(x as i64 * SCALE))
    }
    pub fn ensure(self) -> Position {
        let Pos { line: i, col } = self.cursor;
        let layout = self.line(i);
        let row = layout.row_at(col);
        let top_y = row * layout.height;
        let bot = top_y + layout.height;
        let mut pos = Position {
            top: self.top,
            scroll: self.scroll,
            pan: 0,
        };
        if !self.options.wrap {
            let m = self.metrics;
            let x = (layout.rows[row].x(col) - m.gutter as i64 * SCALE).max(0) as usize;
            let space = m.width.saturating_sub(m.gutter + m.pad).max(m.cell * 2);
            let offset = self.scroll_x();
            let scale = SCALE as usize;
            pos.pan = if x < (offset + m.pad) * scale {
                (x / scale).saturating_sub(m.pad) / m.cell
            } else if x > (offset + space) * scale {
                x.div_ceil(scale).saturating_sub(space).div_ceil(m.cell)
            } else {
                self.pan
            };
        }
        if i < self.top || i == self.top && top_y < self.scroll {
            pos.top = i;
            pos.scroll = top_y;
            return pos;
        }
        // Find the earliest top line that can contain the cursor. Work
        // backwards by at most a viewport, even on a jump across a file.
        let (mut t, mut used) = (i, bot);
        while t > self.top && used <= self.height {
            let h = self.line(t - 1).total();
            if t - 1 == self.top && used + h <= self.height + self.scroll.min(h - 1) {
                pos.scroll = pos.scroll.min(h - 1);
                return pos;
            }
            if used + h > self.height {
                break;
            }
            used += h;
            t -= 1;
        }
        if t == self.top && used <= self.height + self.scroll {
            return pos;
        }
        pos.top = t;
        pos.scroll = used.saturating_sub(self.height).min(top_y);
        pos
    }
    pub fn step(self, forward: bool, page: bool, want: Option<i64>) -> (Pos, i64) {
        let mut line = self.cursor.line;
        let mut layout = self.line(line);
        let mut row = layout.row_at(self.cursor.col);
        let x = want.unwrap_or_else(|| layout.rows[row].x(self.cursor.col));
        let mut left = if page {
            self.height.saturating_sub(layout.height).max(1)
        } else {
            1
        };
        let mut moved = false;
        while left > 0 {
            if forward && row + 1 < layout.rows.len() {
                row += 1;
            } else if !forward && row > 0 {
                row -= 1;
            } else {
                if forward && line + 1 >= self.buffer.lines() || !forward && line == 0 {
                    break;
                }
                line = if forward { line + 1 } else { line - 1 };
                layout = self.line(line);
                row = if forward { 0 } else { layout.rows.len() - 1 };
            }
            moved = true;
            left = left.saturating_sub(layout.height);
        }
        if !moved {
            return (self.cursor, x);
        }
        let r = &layout.rows[row];
        let col = if row + 1 == layout.rows.len() {
            r.column(x)
        } else {
            r.column(x).min(r.end.saturating_sub(1))
        };
        (Pos::new(line, col), x)
    }
    pub fn scroll_by(self, delta: isize) -> Position {
        let mut top = self.top;
        let mut offset =
            self.scroll as isize + delta.clamp(-(self.height as isize), self.height as isize);
        while offset < 0 && top > 0 {
            top -= 1;
            offset += self.line(top).total() as isize;
        }
        let mut scroll = offset.max(0) as usize;
        loop {
            let layout = self.line(top);
            if top + 1 == self.buffer.lines() {
                scroll = scroll.min(layout.total().saturating_sub(self.metrics.height));
                break;
            }
            if scroll < layout.total() {
                break;
            }
            scroll -= layout.total();
            top += 1;
        }
        Position {
            top,
            scroll,
            pan: self.pan,
        }
    }
    pub fn clamped_cursor(self, p: Position) -> Pos {
        let v = Self {
            top: p.top,
            scroll: p.scroll,
            ..self
        };
        let rows = v.visible();
        let last = rows.last().map_or(p.top, |item| item.line);
        self.buffer.clamp(Pos::new(
            self.cursor.line.clamp(p.top, last),
            self.cursor.col,
        ))
    }
    pub fn widest(self) -> usize {
        let m = self.metrics;
        self.visible()
            .iter()
            .map(|v| {
                let right = (v.row().right.max(0) as usize).div_ceil(SCALE as usize);
                right
                    .saturating_add(m.pad)
                    .saturating_sub(m.gutter)
                    .div_ceil(m.cell)
            })
            .max()
            .unwrap_or(0)
    }
}

/// Small documents use measured heights. Beyond the cap, the thumb has
/// constant-time geometry based on line count and the base row height.
pub struct Track {
    pub start: usize,
    pub length: usize,
    pub cells: usize,
    pub(crate) pixels: usize,
    pub(crate) offset: usize,
    base: usize,
    heights: Vec<usize>,
}
impl Track {
    pub fn locate(&self, cell: usize) -> (usize, usize) {
        let span = self.cells.saturating_sub(self.length).max(1);
        let at = ((cell.min(span) as u128 * self.pixels as u128 + span as u128 / 2) / span as u128)
            as usize;
        self.locate_pixel(at)
    }
    pub(crate) fn locate_pixel(&self, offset: usize) -> (usize, usize) {
        let mut at = offset.min(self.pixels);
        if self.heights.is_empty() {
            return (at / self.base, 0);
        }
        for (i, &h) in self.heights.iter().enumerate() {
            if at < h {
                return (i, at);
            }
            at -= h;
        }
        (self.heights.len() - 1, 0)
    }
}
impl View<'_> {
    pub fn track(self, cells: usize) -> Track {
        let n = self.buffer.lines();
        let base = self.metrics.height;
        let mut heights = vec![];
        let (total, offset) = if n <= 256 && self.buffer.chars() <= 16384 {
            let mut code = false;
            for i in 0..n {
                let l = self.line_with(i, code);
                if l.kind == Kind::Fence {
                    code = !code;
                }
                heights.push(l.total())
            }
            (
                heights.iter().sum::<usize>(),
                heights[..self.top].iter().sum::<usize>() + self.scroll,
            )
        } else {
            (
                n.saturating_mul(base),
                self.top
                    .saturating_mul(base)
                    .saturating_add(self.scroll.min(base - 1)),
            )
        };
        let pixels = total.saturating_sub(self.height);
        let length = (cells * self.height / total.max(1)).clamp(1, cells.max(1));
        let start = ((offset.min(pixels) as u128 * cells.saturating_sub(length) as u128
            + pixels as u128 / 2)
            / pixels.max(1) as u128) as usize;
        Track {
            start,
            length,
            cells,
            pixels,
            offset: offset.min(pixels),
            base,
            heights,
        }
    }
}
