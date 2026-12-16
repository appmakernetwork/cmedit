//! CSV records are indexed directly over the persistent text rope. Every edit
//! updates the rope and the affected record together, so saving, journalling,
//! workspace search and switching views always see the same bytes.
//!
//! Each field uses four index bytes (24-bit end byte and clamped cell width).
//! A Fenwick tree maps records to physical lines even after inserting quoted
//! newlines. Width histograms let the widest cell shrink without a grid scan.
mod cell;
mod serialized;
pub(crate) use cell::CellIndex;
pub use serialized::Serialized;
mod edit;
pub use edit::Structure;
mod layout;
mod sheets;
mod sort;
mod spelling;
mod view;
use crate::{
    buffer::{Buffer, Pos},
    dialog::Field,
    width,
};
pub(crate) use layout::Resize;
pub use layout::{Column, VisibleRow};
pub(crate) use sheets::Sheets;
pub(crate) use spelling::Spelling;
use std::{borrow::Cow, collections::BTreeMap, path::Path};

pub const MAX_FIELDS: usize = 4096;
const MAX_RECORD: usize = (1 << 24) - 1;
const MAX_ROWS: usize = 1_000_000;
const MAX_CELLS: usize = 12_000_000;
const UNCLOSED: &str = "Close the unterminated CSV field before extending this row";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
}
impl Cell {
    pub fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
    pub fn name(self) -> String {
        format!("{}{}", column_name(self.col), self.row + 1)
    }
}

pub fn column_name(mut n: usize) -> String {
    let mut v = Vec::new();
    loop {
        v.push((b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    v.into_iter().rev().collect()
}

pub fn delimiter(path: &Path) -> Option<char> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "csv" => Some(','),
        "tsv" => Some('\t'),
        _ => None,
    }
}

pub fn unquote(s: &str) -> Cow<'_, str> {
    let Some(body) = s.strip_prefix('"') else {
        return Cow::Borrowed(s);
    };
    unquote_body(body)
}

fn unquote_body(body: &str) -> Cow<'_, str> {
    let Some((first, mut tail)) = body.split_once('"') else {
        return Cow::Borrowed(body);
    };
    if tail.is_empty() {
        return Cow::Borrowed(first);
    }
    // Doubled quotes escape a literal quote until the first unmatched
    // closing quote. Any trailing text after that is a plain field suffix.
    let mut out = String::with_capacity(body.len());
    out.push_str(first);
    while let Some(rest) = tail.strip_prefix('"') {
        out.push('"');
        let Some((value, remaining)) = rest.split_once('"') else {
            tail = rest;
            break;
        };
        out.push_str(value);
        tail = remaining;
    }
    out.push_str(tail);
    Cow::Owned(out)
}

/// Streaming counterpart to `unquote` for fields spanning many rope leaves.
/// A closing quote ends escaping. Keep any subsequent plain suffix.
fn decoded(chars: impl Iterator<Item = char>) -> impl Iterator<Item = char> {
    let mut chars = chars.peekable();
    let mut quoted = chars.next_if_eq(&'"').is_some();
    std::iter::from_fn(move || {
        let c = chars.next()?;
        if quoted && c == '"' && chars.next_if_eq(&'"').is_none() {
            quoted = false;
            chars.next()
        } else {
            Some(c)
        }
    })
}

pub fn quote(s: &str, sep: char) -> Cow<'_, str> {
    if s.contains([sep, '\r', '\n', '"']) {
        Cow::Owned(format!("\"{}\"", s.replace('"', "\"\"")))
    } else {
        Cow::Borrowed(s)
    }
}

#[derive(Debug, Default)]
struct Record {
    unclosed: bool,
    optional_quotes: u16,
    fields: Vec<u32>,
    lines: usize,
    height: usize,
}

fn optional_quotes(raw: &str, sep: char) -> bool {
    raw.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .is_some_and(|s| !s.contains([sep, '\n', '"', '\r']))
}

fn dimensions(val: &str) -> (usize, usize) {
    if val.is_ascii() && !val.contains('\n') {
        return (val.len().clamp(3, 32), 1);
    }
    measure(val.chars())
}

fn measure(chars: impl Iterator<Item = char>) -> (usize, usize) {
    let (mut width, mut widest, mut lines) = (0, 0, 1);
    for c in chars {
        if c == '\n' {
            widest = widest.max(width);
            lines += 1;
            width = 0;
        } else if width < 32 && widest < 32 {
            width += width::ui_width(width, c);
        }
    }
    (widest.max(width).clamp(3, 32), lines)
}

impl Record {
    fn field(&mut self, s: &str, lo: usize, hi: usize, sep: char) -> Result<()> {
        if self.fields.len() >= MAX_FIELDS {
            return Err("Too many columns for table view");
        }
        let raw = &s[lo..hi];
        self.optional_quotes += u16::from(optional_quotes(raw, sep));
        let (w, lines) = if raw.len() > 4096 && raw.starts_with('"') {
            measure(decoded(raw.chars()))
        } else {
            dimensions(&unquote(raw))
        };
        self.height = self.height.max(lines);
        self.fields.push(hi as u32 | ((w as u32) << 24));
        Ok(())
    }
    fn parse(s: &str, sep: char, lines: usize) -> Result<Self> {
        if s.len() > MAX_RECORD {
            return Err("Record exceeds 16 MiB table limit");
        }
        let mut rec = Self {
            unclosed: false,
            optional_quotes: 0,
            fields: vec![],
            height: 1,
            lines,
        };
        let mut start = 0;
        let mut quoted = false;
        let mut bytes = s.bytes().enumerate().peekable();
        while let Some((i, b)) = bytes.next() {
            if b == b'"' && (quoted || i == start) {
                if quoted && bytes.next_if(|&(_, v)| v == b'"').is_some() {
                    continue;
                }
                quoted = !quoted;
            } else if b == sep as u8 && !quoted {
                rec.field(s, start, i, sep)?;
                start = i + 1;
            }
        }
        rec.unclosed = quoted;
        rec.field(s, start, s.len(), sep)?;
        Ok(rec)
    }

    fn end(&self, col: usize) -> usize {
        (self.fields[col] as usize) & MAX_RECORD
    }
    fn width(&self, col: usize) -> usize {
        (self.fields[col] >> 24) as usize
    }
    fn bounds(&self, col: usize) -> (usize, usize) {
        if col >= self.fields.len() {
            let n = self.end(self.fields.len() - 1);
            return (n, n);
        }
        let start = if col == 0 { 0 } else { self.end(col - 1) + 1 };
        (start, self.end(col))
    }
}

// The table and the document walker must agree on quoted fields and
// record boundaries. A search drops the index for each completed row.
fn records(
    buf: &Buffer,
    sep: char,
    stop: impl Fn() -> bool,
    mut visit: impl FnMut(usize, &str, Record) -> bool,
) -> Result<()> {
    let mut i = 0;
    let mut row = 0;
    let mut cells = 0;
    while i < buf.lines() {
        if row >= MAX_ROWS {
            return Err("Too many records for table view");
        }
        let first = i;
        let mut open = false;
        let begin = buf.line_start_byte(first);
        let mut start = begin;
        let s = loop {
            if i.is_multiple_of(512) && stop() {
                return Err("Table indexing cancelled");
            }
            let end = buf.line_end_byte(i);
            if end - begin > MAX_RECORD {
                return Err("Record exceeds 16 MiB table limit");
            }
            let s = buf.byte_range(start, end);
            if s.contains('"') {
                let mut start = !open;
                let mut chars = s.bytes().peekable();
                while let Some(c) = chars.next() {
                    if c == b'"' && (start || open) {
                        if open && chars.next_if_eq(&b'"').is_some() {
                            continue;
                        }
                        open = !open;
                    }
                    start = c == sep as u8 && !open;
                }
            }
            i += 1;
            if !open || i == buf.lines() {
                // Reuse the borrowed line for the common one-line record.
                break if i == first + 1 {
                    s
                } else {
                    buf.byte_range(begin, end)
                };
            }
            start = end + 1;
        };
        let record = Record::parse(&s, sep, i - first)?;
        cells += record.fields.len();
        if cells > MAX_CELLS {
            return Err("Too many cells for table view");
        }
        if !visit(row, &s, record) {
            break;
        }
        row += 1;
    }
    Ok(())
}

pub(crate) fn visit_cells(
    buf: &Buffer,
    stop: impl Fn() -> bool,
    mut visit: impl FnMut(Cell, &str) -> bool,
) -> Result<()> {
    scan(buf, false, ',', stop, |cell, value| {
        value.is_empty() || visit(cell, value)
    })
}

/// Visit the decoded file, including empty fields, without allocating a
/// second grid. Only a table view creates an editable cell for zero rows.
pub fn scan(
    buf: &Buffer,
    final_newline: bool,
    sep: char,
    stop: impl Fn() -> bool,
    mut visit: impl FnMut(Cell, &str) -> bool,
) -> Result<()> {
    if !matches!(sep, ',' | '\t' | ';' | '|') {
        return Err("Unsupported table delimiter");
    }
    if buf.is_empty() && !final_newline {
        return Ok(());
    }
    records(buf, sep, &stop, |row, s, record| {
        for col in 0..record.fields.len() {
            let (a, b) = record.bounds(col);
            if !visit(Cell::new(row, col), &unquote(&s[a..b])) {
                return false;
            }
        }
        !stop()
    })
}

#[derive(Debug)]
pub struct Editing {
    pub field: Field,
    // A cheap persistent snapshot. The live rope can be saved immediately,
    // but an abandoned edit never consumes an undo slot or clears redo.
    pub(crate) before: Buffer,
    pub(crate) index: Option<CellIndex>,
    pub(crate) original: String,
}

#[derive(Debug)]
pub struct Table {
    pub sep: char,
    pub current: Cell,
    pub anchor: Option<Cell>,
    pub edit: Option<Editing>,
    pub top: usize,
    pub left: usize,
    /// Number of display cells hidden at the start of the left column.
    pub x_off: usize,
    pub widths: Vec<usize>,
    pub user_widths: BTreeMap<usize, usize>,
    pub user_heights: BTreeMap<usize, usize>,
    pub(crate) dragging: Option<Resize>,
    records: Vec<Record>,
    line_index: Vec<usize>,
    counts: Vec<[u32; 33]>,
    cells: usize,
    quoted_rows: usize,
    pub(crate) spelling: Option<Spelling>,
}

impl Table {
    pub fn build(buf: &Buffer, sep: char) -> Result<Self> {
        Self::build_checked(buf, sep, || false)
    }
    pub(crate) fn build_checked(buf: &Buffer, sep: char, stop: impl Fn() -> bool) -> Result<Self> {
        if !matches!(sep, ',' | '\t' | ';' | '|') {
            return Err("Unsupported table delimiter");
        }
        let mut t = Self {
            sep,
            current: Cell::default(),
            anchor: None,
            edit: None,
            top: 0,
            left: 0,
            x_off: 0,
            widths: vec![],
            user_widths: BTreeMap::new(),
            user_heights: BTreeMap::new(),
            dragging: None,
            records: vec![],
            line_index: vec![],
            counts: vec![],
            cells: 0,
            quoted_rows: 0,
            spelling: None,
        };
        records(buf, sep, stop, |_, _, record| {
            t.cells += record.fields.len();
            t.quoted_rows += usize::from(record.optional_quotes != 0);
            t.counts
                .resize(t.counts.len().max(record.fields.len()), [0; 33]);
            for (col, hist) in t.counts.iter_mut().enumerate().take(record.fields.len()) {
                hist[record.width(col)] += 1
            }
            t.records.push(record);
            true
        })?;
        t.widths = t
            .counts
            .iter()
            .map(|hist| hist.iter().rposition(|&v| v > 0).unwrap_or(3))
            .collect();
        t.line_index = t.records.iter().map(|r| r.lines).collect();
        for i in 0..t.line_index.len() {
            let parent = i | (i + 1);
            if parent < t.line_index.len() {
                t.line_index[parent] += t.line_index[i]
            }
        }
        t.spelling = t.save_spelling(buf);
        Ok(t)
    }

    pub fn rows(&self) -> usize {
        self.records.len()
    }
    pub fn cols(&self) -> usize {
        self.widths.len()
    }
    pub fn row_len(&self, row: usize) -> usize {
        self.records[row].fields.len()
    }
    pub fn first_line(&self, mut row: usize) -> usize {
        let mut n = 0;
        while row > 0 {
            n += self.line_index[row - 1];
            row &= row - 1;
        }
        n
    }
    pub fn row_text<'a>(&self, buf: &'a Buffer, row: usize) -> Cow<'a, str> {
        let start = buf.line_start_byte(self.first_line(row));
        buf.byte_range(start, start + self.records[row].end(self.row_len(row) - 1))
    }
    pub fn raw<'a>(&self, record: &'a str, cell: Cell) -> &'a str {
        let (a, b) = self.records[cell.row].bounds(cell.col);
        &record[a..b]
    }
    pub fn value(&self, buf: &Buffer, cell: Cell) -> String {
        let (a, b) = self.field_bytes(buf, cell);
        unquote(&buf.byte_range(a, b)).into_owned()
    }
    fn field_bytes(&self, buf: &Buffer, Cell { row, col }: Cell) -> (usize, usize) {
        let start = buf.line_start_byte(self.first_line(row));
        let (a, b) = self.records[row].bounds(col);
        (start + a, start + b)
    }
    /// CSV serialization and record-relative coordinates. These describe
    /// canonical CSV output. Source editing uses text_position / goto_text
    /// below to preserve optional quotes, ragged records and physical
    /// continuation-line offsets in the original bytes.
    pub fn serialized<'a>(&'a self, buf: &'a Buffer) -> Serialized<'a> {
        Serialized {
            table: self,
            buffer: buf,
        }
    }
    pub fn text_position(&self, buf: &Buffer) -> Pos {
        let Cell { row, col } = self.current;
        let start = self.first_line(row);
        if col == 0 {
            return Pos::start(start);
        }
        buf.byte_pos(buf.line_start_byte(start) + self.records[row].bounds(col).0)
    }
    fn row_at_line(&self, line: usize) -> usize {
        let mut a = 0;
        let mut b = self.rows();
        while b > a + 1 {
            let mid = (a + b) / 2;
            if self.first_line(mid) <= line {
                a = mid;
            } else {
                b = mid;
            }
        }
        a
    }
    pub fn goto_text(&mut self, buf: &Buffer, p: Pos) {
        let p = buf.clamp(p);
        let a = self.row_at_line(p.line);
        let off = buf.byte(p) - buf.line_start_byte(self.first_line(a));
        let fields = &self.records[a].fields;
        let col = fields
            .partition_point(|&field| ((field as usize) & MAX_RECORD) < off)
            .min(fields.len() - 1);
        self.current = Cell::new(a, col);
        self.anchor = None;
        self.edit = None;
    }
    pub fn rect(&self) -> (Cell, Cell) {
        let p = self.current;
        let q = self.anchor.unwrap_or(p);
        (
            Cell::new(p.row.min(q.row), p.col.min(q.col)),
            Cell::new(p.row.max(q.row), p.col.max(q.col)),
        )
    }
    pub fn copy(&self, b: &Buffer) -> Result<String> {
        self.copy_bounded(b, crate::input::CLIPBOARD_LIMIT)
    }
    fn copy_bounded(&self, b: &Buffer, limit: usize) -> Result<String> {
        const TOO_LARGE: &str = "Selection exceeds clipboard limit";
        let (a, z) = self.rect();
        if z.row >= self.rows() || z.col >= self.cols() {
            return Err("Selection outside table");
        }
        if a == z {
            let value = self.value(b, a);
            return (value.len() <= limit).then_some(value).ok_or(TOO_LARGE);
        }
        // A tiny ragged file can select billions of virtual empty cells.
        // Check the rectangle before allocating even its delimiters.
        let cols = z.col - a.col + 1;
        let cells = (z.row - a.row + 1)
            .checked_mul(cols)
            .filter(|&n| n <= MAX_CELLS)
            .ok_or("Selection exceeds table limits")?;
        let mut remaining = limit.checked_sub(cells - 1).ok_or(TOO_LARGE)?;
        let mut out = String::with_capacity(cells - 1);
        for row in a.row..=z.row {
            if row > a.row {
                out.push('\n')
            }
            let present = self.row_len(row).min(z.col + 1).saturating_sub(a.col);
            if present > 0 {
                let text = self.row_text(b, row);
                for col in a.col..a.col + present {
                    if col > a.col {
                        out.push(self.sep)
                    }
                    let value = unquote(self.raw(&text, Cell::new(row, col)));
                    let encoded = quote(&value, self.sep);
                    remaining = remaining.checked_sub(encoded.len()).ok_or(TOO_LARGE)?;
                    out.push_str(&encoded);
                }
            }
            out.extend(std::iter::repeat_n(self.sep, cols - present.max(1)));
        }
        Ok(out)
    }
    fn account(&mut self, row: usize, record: Record) -> (usize, usize) {
        let prev = std::mem::replace(&mut self.records[row], record);
        let new = &self.records[row];
        self.cells = self.cells - prev.fields.len() + new.fields.len();
        self.quoted_rows = self.quoted_rows - usize::from(prev.optional_quotes != 0)
            + usize::from(new.optional_quotes != 0);
        self.counts
            .resize(self.counts.len().max(new.fields.len()), [0; 33]);
        self.widths.resize(self.counts.len(), 3);
        for col in 0..prev.fields.len().max(new.fields.len()) {
            let hist = &mut self.counts[col];
            if col < prev.fields.len() {
                hist[prev.width(col)] -= 1
            }
            if col < new.fields.len() {
                hist[new.width(col)] += 1
            }
            self.widths[col] = hist.iter().rposition(|&n| n > 0).unwrap_or(3);
        }
        while self.counts.len() > 1 && self.counts.last().unwrap().iter().all(|&x| x == 0) {
            self.counts.pop();
            self.widths.pop();
        }
        (prev.lines, new.lines)
    }
    fn update_record(&mut self, row: usize, record: Record) {
        let (old, new) = self.account(row, record);
        self.update_lines(row, old, new);
    }
    fn update_lines(&mut self, row: usize, old: usize, new: usize) {
        if old != new {
            let mut i = row;
            while i < self.line_index.len() {
                self.line_index[i] = self.line_index[i] - old + new;
                i |= i + 1;
            }
        }
    }

    /// Reconcile a single known insertion/deletion with a restored rope.
    /// Reuse field arrays and histograms of every unaffected row. Only the
    /// flat line-count index has to move for a middle insertion or deletion.
    pub(crate) fn splice_row(&mut self, buf: &Buffer, row: usize) -> Result<()> {
        if row > self.rows() {
            return Err("Row outside table");
        }
        let before = self.first_line(self.rows());
        let after = buf.lines();
        let last;
        if after > before {
            if self.rows() >= MAX_ROWS {
                return Err("Too many records for table view");
            }
            let start = self.first_line(row);
            let n = after - before;
            let raw = buf.range(Pos::start(start), buf.eol(start + n - 1));
            let record = Record::parse(&raw, self.sep, n)?;
            if self.cells + record.fields.len() > MAX_CELLS {
                return Err("Too many cells for table view");
            }
            last = row == self.rows();
            if last {
                let prefix = before - self.first_line(row & (row + 1));
                self.line_index.push(prefix + n);
            }
            self.records.insert(row, Record::default());
            self.account(row, record);
        } else if after < before
            && self.rows() > 1
            && self
                .records
                .get(row)
                .is_some_and(|r| r.lines == before - after)
        {
            last = row + 1 == self.rows();
            self.account(row, Record::default());
            self.records.remove(row);
            if last {
                self.line_index.pop();
            }
        } else {
            return Err("Expected an inserted or removed row");
        }
        if !last {
            self.line_index.clear();
            self.line_index.extend(self.records.iter().map(|r| r.lines));
            for i in 0..self.line_index.len() {
                let parent = i | (i + 1);
                if parent < self.line_index.len() {
                    self.line_index[parent] += self.line_index[i]
                }
            }
        }
        if !self.user_heights.is_empty() {
            self.user_heights = std::mem::take(&mut self.user_heights)
                .into_iter()
                .filter_map(|(i, v)| {
                    if i < row {
                        Some((i, v))
                    } else if after > before {
                        Some((i + 1, v))
                    } else if i > row {
                        Some((i - 1, v))
                    } else {
                        None
                    }
                })
                .collect();
        }
        self.anchor = None;
        self.edit = None;
        self.dragging = None;
        self.clamp();
        Ok(())
    }
    pub fn reindex(&mut self, buf: &Buffer, row: usize) -> Result<()> {
        let start = self.first_line(row);
        let lines = (buf.lines() + self.records[row].lines)
            .checked_sub(self.first_line(self.rows()))
            .filter(|n| *n > 0)
            .ok_or("Stale row index")?;
        let text = buf.range(Pos::start(start), buf.eol(start + lines - 1));
        self.update_record(row, Record::parse(&text, self.sep, lines)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_field_decoding_agrees_with_plain_and_malformed_values() {
        let alphabet = ['"', '界', ',', '\n'];
        for size in 0..=7 {
            for mut choice in 0..4usize.pow(size) {
                let text: String = (0..size)
                    .map(|_| {
                        let c = alphabet[choice % 4];
                        choice /= 4;
                        c
                    })
                    .collect();
                let plain = unquote(&text);
                assert!(decoded(text.chars()).eq(plain.chars()), "{text:?}");
                assert_eq!(
                    measure(decoded(text.chars())),
                    dimensions(&plain),
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    fn clipboard_limit_includes_escaping_delimiters_and_utf8() {
        let source = "\"α,b\",\"a\"\"b\",c\nx";
        let buf = Buffer::new(source);
        let mut table = Table::build(&buf, ',').unwrap();
        table.anchor = Some(Cell::default());
        table.current = Cell::new(1, 2);
        let expected = format!("{source},,");
        assert_eq!(table.copy_bounded(&buf, expected.len()).unwrap(), expected);
        assert!(table.copy_bounded(&buf, expected.len() - 1).is_err());
        assert!(table.copy_bounded(&buf, 4).is_err());
        table.current = Cell::default();
        assert_eq!(table.copy_bounded(&buf, 4).unwrap(), "α,b");
        assert!(table.copy_bounded(&buf, 3).is_err());
    }
}
