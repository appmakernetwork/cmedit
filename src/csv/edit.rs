use super::{Cell, MAX_FIELDS, MAX_ROWS, Result, Table, UNCLOSED, quote, unquote};
use crate::{
    buffer::{Buffer, Pos},
    input::Nav,
    search::Pattern,
};

#[derive(Clone, Copy, Debug)]
pub enum Structure {
    Row(bool),
    Col(bool),
    DeleteRow,
    DeleteCol,
}

impl Table {
    pub fn navigate(&mut self, nav: Nav, extend: bool, jump: bool, page: usize) {
        let old = self.current;
        let (rows, cols) = (self.rows(), self.cols());
        let c = &mut self.current;
        match nav {
            Nav::Left => c.col = if jump { 0 } else { c.col.saturating_sub(1) },
            Nav::Right => c.col = if jump { cols - 1 } else { c.col + 1 },
            Nav::Up => c.row = if jump { 0 } else { c.row.saturating_sub(1) },
            Nav::Down => c.row = if jump { rows - 1 } else { c.row + 1 },
            Nav::Home => {
                c.col = 0;
                if jump {
                    c.row = 0
                }
            }
            Nav::End => {
                c.col = cols - 1;
                if jump {
                    c.row = rows - 1
                }
            }
            Nav::PageUp => c.row = c.row.saturating_sub(page),
            Nav::PageDown => c.row += page,
            _ => {}
        }
        self.clamp();
        self.anchor = if extend {
            Some(self.anchor.unwrap_or(old))
        } else {
            None
        };
    }
    pub fn tab(&mut self, back: bool) {
        let n = self.cols();
        let i = self.current.row * n + self.current.col;
        let next = if back {
            i.saturating_sub(1)
        } else {
            (i + 1).min(n * self.rows() - 1)
        };
        self.current = Cell::new(next / n, next % n);
        self.anchor = None;
    }

    /// The search unit is a decoded cell. Count it once, regardless of
    /// how many hits it contains. The second number is the current ordinal.
    pub(crate) fn match_count(&self, buf: &Buffer, p: &Pattern) -> Option<(usize, usize)> {
        use crate::search::{COUNT_CAP, LIVE_LIMIT};
        if self.rows().saturating_mul(self.cols()) > 20_000 || buf.chars() > LIVE_LIMIT {
            return None;
        }
        let (mut count, mut ordinal) = (0, 0);
        for row in 0..self.rows() {
            let text = self.row_text(buf, row);
            for col in 0..self.row_len(row) {
                let cell = Cell::new(row, col);
                if p.indices(unquote(self.raw(&text, cell)).chars(), true)
                    .next()
                    .is_some()
                {
                    count += 1;
                    if cell == self.current {
                        ordinal = count;
                    }
                    if count > COUNT_CAP {
                        return Some((count, 0));
                    }
                }
            }
        }
        Some((count, ordinal))
    }

    pub fn find(&mut self, b: &Buffer, p: &Pattern, back: bool, inclusive: bool) -> bool {
        // Visit only physically present fields, even on sparse jagged grids.
        for j in 0..=self.rows() {
            let row = if back {
                (self.current.row + self.rows() - j) % self.rows()
            } else {
                (self.current.row + j) % self.rows()
            };
            let text = self.row_text(b, row);
            let cols = self.row_len(row);
            for k in 0..cols {
                let col = if back { cols - 1 - k } else { k };
                // Visit the current row twice, stopping at the starting
                // column on wrap. Avoid multiplying sparse grid dimensions.
                let past = if back {
                    col < self.current.col
                } else {
                    col > self.current.col
                };
                let initial = past || inclusive && col == self.current.col;
                if j == 0 && !initial || j == self.rows() && initial {
                    continue;
                }
                let cell = Cell::new(row, col);
                let val = unquote(self.raw(&text, cell));
                if p.indices(val.chars(), true).next().is_some() {
                    self.current = cell;
                    self.anchor = None;
                    self.edit = None;
                    return true;
                }
            }
        }
        false
    }

    fn install(&mut self, buf: &mut Buffer, new: Buffer, cell: Cell) -> Result<()> {
        let mut table = Self::build(&new, self.sep)?;
        table.current = cell;
        table.top = self.top;
        table.left = self.left;
        table.clamp();
        table.anchor = self
            .anchor
            .filter(|a| a.row < table.rows() && a.col < table.cols());
        table.user_heights = std::mem::take(&mut self.user_heights);
        table.user_widths = std::mem::take(&mut self.user_widths);
        table.spelling = self.spelling.take();
        *self = table;
        *buf = new;
        Ok(())
    }

    pub fn structure(&mut self, buf: &mut Buffer, action: Structure) -> Result<()> {
        use Structure::*;
        let mut cell = self.current;
        let mut copy = buf.clone();
        match action {
            Row(below) => {
                let row = cell.row + usize::from(below);
                if row == self.rows() && self.records.last().unwrap().unclosed {
                    return Err("Close the unterminated CSV field before adding a row");
                }
                let empty = self.sep.to_string().repeat(self.cols() - 1);
                if row == self.rows() {
                    copy.replace(buf.end(), buf.end(), &format!("\n{empty}"));
                } else {
                    let p = Pos::start(self.first_line(row));
                    copy.replace(p, p, &format!("{empty}\n"));
                }
                self.splice_row(&copy, row)?;
                self.current.row = row;
                *buf = copy;
                return Ok(());
            }
            DeleteRow => {
                if self.rows() == 1 && self.cols() == 1 {
                    self.set(buf, Cell::default(), "")?;
                    self.anchor = None;
                    self.user_heights.clear();
                    return Ok(());
                }
                let row = cell.row;
                let (a, b) = if row + 1 < self.rows() {
                    (
                        Pos::start(self.first_line(row)),
                        Pos::start(self.first_line(row + 1)),
                    )
                } else if row > 0 {
                    (buf.eol(self.first_line(row) - 1), buf.end())
                } else {
                    (Pos::ZERO, buf.end())
                };
                copy.replace(a, b, "");
                if self.rows() > 1 {
                    self.splice_row(&copy, row)?;
                    *buf = copy;
                    return Ok(());
                }
                let mut empty = String::new();
                self.restore_spelling(0, &mut empty, 0);
                copy = Buffer::new(&empty);
            }
            Col(_) | DeleteCol => {
                let col = cell.col + usize::from(matches!(action, Col(true)));
                if matches!(action, Col(_)) && self.cols() >= MAX_FIELDS {
                    return Err("Too many columns");
                }
                if matches!(action, Col(_))
                    && let Some(last) = self.records.last()
                    && last.unclosed
                    && (col >= last.fields.len() || self.cols() > last.fields.len())
                {
                    // Inserting a column pads shorter rows out to the table
                    // width. Any trailing separator would become field data.
                    return Err(UNCLOSED);
                }
                let mut output = String::new();
                for r in 0..self.rows() {
                    if r > 0 {
                        output.push('\n')
                    }
                    let start = output.len();
                    let raw = self.row_text(buf, r);
                    let mut fields = (0..self.row_len(r))
                        .map(|c| self.raw(&raw, Cell::new(r, c)))
                        .collect::<Vec<_>>();
                    if matches!(action, DeleteCol) {
                        // Keep the spelling of an already empty sole field.
                        if col < fields.len() && !(self.cols() == 1 && unquote(&raw).is_empty()) {
                            fields.remove(col);
                        }
                    } else {
                        // Structural insertion makes ragged rows rectangular.
                        fields.resize(self.cols(), "");
                        fields.insert(col, "");
                    }
                    for (i, s) in fields.into_iter().enumerate() {
                        if i > 0 {
                            output.push(self.sep)
                        }
                        output.push_str(s);
                    }
                    self.restore_spelling(r, &mut output, start);
                    if output.len() > 128 * 1024 * 1024 {
                        return Err("Table size limit exceeded");
                    }
                }
                copy = Buffer::new(&output);
                cell.col = col;
            }
        }
        self.install(buf, copy, cell)?;
        self.anchor = None;
        match action {
            DeleteRow => self.user_heights.clear(),
            Col(_) => {
                let index = cell.col;
                self.user_widths = std::mem::take(&mut self.user_widths)
                    .into_iter()
                    .map(|(i, w)| (i + usize::from(i >= index), w))
                    .collect();
            }
            DeleteCol => {
                self.user_widths = std::mem::take(&mut self.user_widths)
                    .into_iter()
                    .filter(|(i, _)| *i != cell.col)
                    .map(|(i, w)| (i - usize::from(i > cell.col), w))
                    .collect();
            }
            Row(_) => unreachable!(),
        }
        Ok(())
    }

    pub fn paste(&mut self, buf: &mut Buffer, s: &str) -> Result<()> {
        let clean = crate::buffer::normalize(s);
        let body = clean.trim_end_matches('\n');
        let clip_buf = Buffer::new(body);
        let clip = Self::build(&clip_buf, self.sep)?;
        let single = clip.rows() == 1 && clip.cols() == 1;
        let (a, b) = self.rect();
        if single && a == b {
            return self.set(buf, a, body);
        }
        if a != b && !single && (b.row - a.row + 1, b.col - a.col + 1) != (clip.rows(), clip.cols())
        {
            return Err("Clipboard shape doesn't match the selection");
        }
        let rows = if single {
            b.row - a.row + 1
        } else {
            clip.rows()
        };
        let cols = if single {
            b.col - a.col + 1
        } else {
            clip.cols()
        };
        if a.row + rows > MAX_ROWS || a.col + cols > MAX_FIELDS || rows * cols > super::MAX_CELLS {
            return Err("Paste exceeds table limits");
        }
        let first = self.first_line(a.row);
        let last = self.first_line((a.row + rows).min(self.rows())) - 1;
        let mut text = String::new();
        for j in 0..rows {
            let r = a.row + j;
            let n = if r < self.rows() { self.row_len(r) } else { 0 };
            if j != 0 {
                text.push('\n')
            }
            let start = text.len();
            let source = if n > 0 {
                self.row_text(buf, r)
            } else {
                "".into()
            };
            let data = clip.row_text(&clip_buf, if single { 0 } else { j });
            // The bounding rectangle checks compatibility. Missing cells in
            // a ragged clipboard row leave existing destination cells alone.
            let write_cols = if single { cols } else { clip.row_len(j) };
            let extend_unclosed =
                n != 0 && self.records[r].unclosed && (a.col + write_cols > n || j + 1 < rows);
            if extend_unclosed && !(a.col..a.col + write_cols).contains(&(n - 1)) {
                return Err(UNCLOSED);
            }
            for c in 0..n.max(a.col + write_cols) {
                if c > 0 {
                    text.push(self.sep)
                }
                if (a.col..a.col + write_cols).contains(&c) {
                    let value = if single {
                        std::borrow::Cow::Borrowed(body)
                    } else {
                        unquote(clip.raw(&data, Cell::new(j, c - a.col)))
                    };
                    let previous = (c < n).then(|| self.raw(&source, Cell::new(r, c)));
                    if let Some(raw) =
                        previous.filter(|s| !(extend_unclosed && c + 1 == n) && unquote(s) == value)
                    {
                        text.push_str(raw)
                    } else {
                        text.push_str(&quote(&value, self.sep))
                    }
                } else if c < n {
                    text.push_str(self.raw(&source, Cell::new(r, c)))
                }
                if text.len() - start > super::MAX_RECORD {
                    return Err("Record exceeds 16 MiB table limit");
                }
                if text.len() > 128 * 1024 * 1024 {
                    return Err("Paste exceeds table limits");
                }
            }
            self.restore_spelling(r, &mut text, start);
            if text.len() > 128 * 1024 * 1024 {
                return Err("Paste exceeds table limits");
            }
        }
        let mut next = buf.clone();
        next.replace(Pos::start(first), buf.eol(last), &text);
        self.install(buf, next, self.current)
    }

    pub fn sort(&mut self, buf: &mut Buffer, freeze: bool) -> Result<bool> {
        let first = usize::from(freeze && self.rows() > 1);
        let (order, descending) = super::sort::order(self, buf, first)?;
        if self.records.last().unwrap().unclosed
            && order.last().is_some_and(|&row| row + 1 != self.rows())
        {
            return Err("Close the unterminated CSV field before sorting");
        }
        let mut out = String::with_capacity(buf.bytes());
        let mut heights = std::collections::BTreeMap::new();
        let mut cell = self.current;
        for (i, row) in (0..first).chain(order).enumerate() {
            if i > 0 {
                out.push('\n')
            }
            if row == self.current.row {
                cell.row = i
            }
            if let Some(&height) = self.user_heights.get(&row) {
                heights.insert(i, height);
            }
            out.push_str(&self.row_text(buf, row))
        }
        self.install(buf, Buffer::new(&out), cell)?;
        self.user_heights = heights;
        Ok(descending)
    }
}

impl Table {
    /// Replace only inside decoded cells. Delimiters and quotes remain syntax.
    pub fn replace_all(
        &mut self,
        buf: &mut Buffer,
        p: &Pattern,
        replacement: &str,
    ) -> Result<usize> {
        let mut out = String::with_capacity(buf.bytes());
        let mut count = 0;
        let mut last = self.current;
        for r in 0..self.rows() {
            if r > 0 {
                out.push('\n')
            }
            let start = out.len();
            let before = count;
            let text = self.row_text(buf, r);
            for c in 0..self.row_len(r) {
                if c > 0 {
                    out.push(self.sep)
                }
                let cell = Cell::new(r, c);
                let raw = self.raw(&text, cell);
                let val = unquote(raw);
                if p.indices(val.chars(), true).next().is_some()
                    && let Some(edit) = p.replace_all(&Buffer::new(&val), replacement)?
                {
                    out.push_str(&quote(&edit.text, self.sep));
                    count += edit.count;
                    last = cell;
                } else {
                    out.push_str(raw)
                }
                if out.len() > 128 * 1024 * 1024 {
                    return Err("Replace All exceeds table size limit");
                }
            }
            if count != before {
                self.restore_spelling(r, &mut out, start);
                if out.len() > 128 * 1024 * 1024 {
                    return Err("Replace All exceeds table size limit");
                }
            }
        }
        if count > 0 {
            self.install(buf, Buffer::new(&out), last)?
        }
        Ok(count)
    }
}
