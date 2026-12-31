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

// Keep the seven packed field offsets inline even for common multiline
// records. Each row fits in 32 bytes on 64-bit targets. The header uses
// three bits for the field count, three for the optional quote count and
// one for a missing closing quote.
const INLINE: usize = 7;
const OPEN_QUOTE: u8 = 1 << 6;
const MEMORY: &str = "Not enough memory for the table index";

#[derive(Debug, PartialEq, Eq)]
enum Record {
    Short {
        flags: u8,
        lines: u8,
        height: u8,
        data: [u32; INLINE],
    },
    Full {
        data: Box<[u32]>,
        optional_quotes: u16,
        unclosed: bool,
        lines: u32,
        height: u32,
    },
}

impl Default for Record {
    fn default() -> Self {
        Self::Short {
            flags: 0,
            lines: 0,
            height: 0,
            data: [0; INLINE],
        }
    }
}
impl Record {
    fn compact(count: usize, lines: u32) -> bool {
        count <= INLINE && lines <= u8::MAX as u32
    }
    fn flags(count: usize, quotes: u16, unclosed: bool) -> u8 {
        debug_assert!(count <= INLINE && quotes as usize <= count);
        count as u8 | (quotes as u8) << 3 | if unclosed { OPEN_QUOTE } else { 0 }
    }
    fn new(fields: &[u32], lines: u32, height: u32, quotes: u16, unclosed: bool) -> Result<Self> {
        if Self::compact(fields.len(), lines) {
            debug_assert!(height <= lines);
            let mut data = [0; INLINE];
            data[..fields.len()].copy_from_slice(fields);
            Ok(Self::Short {
                flags: Self::flags(fields.len(), quotes, unclosed),
                lines: lines as u8,
                height: height as u8,
                data,
            })
        } else {
            let mut data = Vec::new();
            data.try_reserve_exact(fields.len()).map_err(|_| MEMORY)?;
            data.extend_from_slice(fields);
            Ok(Self::Full {
                data: data.into_boxed_slice(),
                optional_quotes: quotes,
                unclosed,
                lines,
                height,
            })
        }
    }
    fn fields(&self) -> &[u32] {
        match self {
            Self::Short { flags, data, .. } => &data[..usize::from(flags & 7)],
            Self::Full { data, .. } => data,
        }
    }
    fn fields_mut(&mut self) -> &mut [u32] {
        match self {
            Self::Short { flags, data, .. } => &mut data[..usize::from(*flags & 7)],
            Self::Full { data, .. } => data,
        }
    }
    fn optional_quotes(&self) -> u16 {
        match self {
            Self::Short { flags, .. } => u16::from((flags >> 3) & 7),
            Self::Full {
                optional_quotes, ..
            } => *optional_quotes,
        }
    }
    fn unclosed(&self) -> bool {
        match self {
            Self::Short { flags, .. } => flags & OPEN_QUOTE != 0,
            Self::Full { unclosed, .. } => *unclosed,
        }
    }
    fn lines(&self) -> usize {
        match self {
            Self::Short { lines, .. } => usize::from(*lines),
            Self::Full { lines, .. } => *lines as usize,
        }
    }
    fn height(&self) -> usize {
        match self {
            Self::Short { height, .. } => usize::from(*height),
            Self::Full { height, .. } => *height as usize,
        }
    }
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

// Reuse one set of end offsets for the scan. Only an editable table
// needs to measure the decoded values or retain a copy of those offsets.
#[derive(Default)]
struct Offsets {
    ends: Vec<u32>,
    quoted: bool,
}
impl Offsets {
    fn field(&mut self, end: usize) -> Result<()> {
        if self.ends.len() == MAX_FIELDS {
            return Err("Too many columns for table view");
        }
        self.ends.try_reserve(1).map_err(|_| MEMORY)?;
        self.ends.push(end as u32);
        Ok(())
    }

    // Continue at a physical line boundary, never partway through an
    // escaped pair of quotes. Field offsets are relative to the full record.
    fn scan(&mut self, s: &str, from: usize, sep: char, last: bool) -> Result<()> {
        let mut start = self.ends.last().map_or(0, |&i| i as usize + 1);
        let mut quoted = self.quoted;
        let bytes = s.as_bytes();
        let mut i = from;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'"' && (quoted || i == start) {
                if quoted && bytes.get(i + 1) == Some(&b'"') {
                    i += 2;
                    continue;
                }
                quoted = !quoted;
            } else if b == sep as u8 && !quoted {
                self.field(i)?;
                start = i + 1;
            }
            i += 1;
        }
        self.quoted = quoted;
        if !quoted || last {
            self.field(s.len())?;
        }
        Ok(())
    }

    fn indexed(&mut self, s: &str, sep: char, lines: usize) -> Result<Record> {
        // The scanner clears these ends after each row. Pack widths
        // into the same scratch space before copying it to the index.
        let (mut quotes, mut tallest) = (0u16, 1);
        let mut start = 0;
        let ascii = lines == 1 && s.is_ascii();
        for end in &mut self.ends {
            let raw = &s[start..*end as usize];
            start = *end as usize + 1;
            if ascii && !raw.starts_with('"') {
                *end |= (raw.len().clamp(3, 32) as u32) << 24;
                continue;
            }
            quotes += u16::from(optional_quotes(raw, sep));
            let (w, height) = if raw.len() > 4096 && raw.starts_with('"') {
                measure(decoded(raw.chars()))
            } else {
                dimensions(&unquote(raw))
            };
            tallest = tallest.max(height as u32);
            *end |= (w as u32) << 24;
        }
        Record::new(&self.ends, lines as u32, tallest, quotes, self.quoted)
    }
}

impl Record {
    fn parse(s: &str, sep: char, lines: usize) -> Result<Self> {
        if s.len() > MAX_RECORD {
            return Err("Record exceeds 16 MiB table limit");
        }
        let mut offsets = Offsets::default();
        offsets.scan(s, 0, sep, true)?;
        offsets.indexed(s, sep, lines)
    }

    fn end(&self, col: usize) -> usize {
        (self.fields()[col] as usize) & MAX_RECORD
    }
    fn width(&self, col: usize) -> usize {
        (self.fields()[col] >> 24) as usize
    }
    fn bounds(&self, col: usize) -> (usize, usize) {
        if col >= self.fields().len() {
            let n = self.end(self.fields().len() - 1);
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
    mut visit: impl FnMut(usize, &str, &mut Offsets, usize) -> Result<bool>,
) -> Result<()> {
    let mut offsets = Offsets::default();
    let mut first = 0;
    let mut partial = String::new();
    let (mut row, mut line, mut from, mut cells) = (0, 0usize, 0, 0);
    // A synthetic terminator finishes the last line, even in an empty
    // buffer. Borrow each complete row, joining only records split by a
    // leaf boundary or a newline inside quotes.
    for chunk in buf.chunks().chain(["\n"]) {
        if stop() {
            return Err("Table indexing cancelled");
        }
        for piece in chunk.split_inclusive('\n') {
            if row >= MAX_ROWS {
                return Err("Too many records for table view");
            }
            let end = piece.strip_suffix('\n');
            let data = end.unwrap_or(piece);
            if partial.len() + data.len() > MAX_RECORD {
                return Err("Record exceeds 16 MiB table limit");
            }
            let s = if end.is_none() || !partial.is_empty() {
                partial.try_reserve(data.len() + 1).map_err(|_| MEMORY)?;
                partial.push_str(data);
                if end.is_none() {
                    continue;
                }
                &partial
            } else {
                data
            };
            line += 1;
            if line.is_multiple_of(512) && stop() {
                return Err("Table indexing cancelled");
            }
            let last = line == buf.lines();
            offsets.scan(s, from, sep, last)?;
            if offsets.quoted && !last {
                if partial.is_empty() {
                    partial.try_reserve(data.len() + 1).map_err(|_| MEMORY)?;
                    partial.push_str(data);
                }
                partial.push('\n');
                from = partial.len();
                continue;
            }
            cells += offsets.ends.len();
            if cells > MAX_CELLS {
                return Err("Too many cells for table view");
            }
            if !visit(row, s, &mut offsets, line - first)? {
                return Ok(());
            }
            row += 1;
            first = line;
            from = 0;
            offsets.ends.clear();
            partial.clear();
            if partial.capacity() > 64 * 1024 {
                partial = String::new();
            }
        }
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
    records(buf, sep, &stop, |row, s, offsets, _| {
        let mut start = 0;
        for (col, &end) in offsets.ends.iter().enumerate() {
            if !visit(Cell::new(row, col), &unquote(&s[start..end as usize])) {
                return Ok(false);
            }
            start = end as usize + 1;
        }
        Ok(!stop())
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
    // Fenwick tree of line breaks *within* records. Single-line tables
    // need no index. Their record and physical line numbers coincide.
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
        // A physical line ends at most one record. Reserve gradually in
        // case most newlines belong to a single quoted field. Leave some
        // room for row insertions when capping the last growth step.
        let bound = buf.lines().saturating_add(32).min(MAX_ROWS);
        records(buf, sep, stop, |_, s, offsets, lines| {
            let record = offsets.indexed(s, sep, lines)?;
            let fields = &offsets.ends;
            t.cells += fields.len();
            t.quoted_rows += usize::from(record.optional_quotes() != 0);
            if fields.len() > t.counts.len() {
                t.counts
                    .try_reserve(fields.len() - t.counts.len())
                    .map_err(|_| MEMORY)?;
                t.counts.resize(fields.len(), [0; 33]);
            }
            for (hist, end) in t.counts.iter_mut().zip(fields) {
                hist[(end >> 24) as usize] += 1;
            }
            t.reserve_row(bound)?;
            t.records.push(record);
            Ok(true)
        })?;
        t.widths
            .try_reserve_exact(t.counts.len())
            .map_err(|_| MEMORY)?;
        t.widths.extend(
            t.counts
                .iter()
                .map(|hist| hist.iter().rposition(|&v| v > 0).unwrap_or(3)),
        );
        if t.rows() != buf.lines() {
            t.line_index
                .try_reserve_exact(t.rows())
                .map_err(|_| MEMORY)?;
        }
        t.index_breaks(buf.lines());
        t.spelling = t.save_spelling(buf);
        if t.quoted_rows != 0 && t.spelling.is_none() {
            return Err(MEMORY);
        }
        Ok(t)
    }

    fn reserve_row(&mut self, bound: usize) -> Result<()> {
        let n = self.rows();
        if n == self.records.capacity() {
            if 2 * n > bound {
                self.records.try_reserve_exact(bound - n)
            } else {
                self.records.try_reserve(1)
            }
            .map_err(|_| MEMORY)?;
        }
        Ok(())
    }

    pub fn rows(&self) -> usize {
        self.records.len()
    }
    pub fn cols(&self) -> usize {
        self.widths.len()
    }
    pub fn row_len(&self, row: usize) -> usize {
        self.records[row].fields().len()
    }
    fn index_breaks(&mut self, physical: usize) {
        if physical == self.rows() {
            self.line_index = Vec::new();
            return;
        }
        self.line_index.clear();
        self.line_index
            .extend(self.records.iter().map(|r| r.lines() - 1));
        for i in 0..self.line_index.len() {
            let parent = i | (i + 1);
            if parent < self.line_index.len() {
                self.line_index[parent] += self.line_index[i];
            }
        }
    }
    pub fn first_line(&self, mut row: usize) -> usize {
        if self.line_index.is_empty() {
            return row;
        }
        let mut n = row;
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
        if self.line_index.is_empty() {
            return line.min(self.rows() - 1);
        }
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
        let fields = self.records[a].fields();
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
        let records = self.serialized(b);
        for row in a.row..=z.row {
            if row > a.row {
                out.push('\n')
            }
            let present = self.row_len(row).min(z.col + 1).saturating_sub(a.col);
            if !records.visit(row, a.col..z.col + 1, |col, encoded| {
                let Some(left) = remaining.checked_sub(encoded.len()) else {
                    return false;
                };
                remaining = left;
                if col > a.col {
                    out.push(self.sep);
                }
                out.push_str(encoded);
                true
            }) {
                return Err(TOO_LARGE);
            }
            out.extend(std::iter::repeat_n(self.sep, cols - present.max(1)));
        }
        Ok(out)
    }
    fn account(&mut self, row: usize, record: Record) -> (usize, usize) {
        let prev = std::mem::replace(&mut self.records[row], record);
        let new = &self.records[row];
        self.cells = self.cells - prev.fields().len() + new.fields().len();
        self.quoted_rows = self.quoted_rows - usize::from(prev.optional_quotes() != 0)
            + usize::from(new.optional_quotes() != 0);
        self.counts
            .resize(self.counts.len().max(new.fields().len()), [0; 33]);
        self.widths.resize(self.counts.len(), 3);
        for col in 0..prev.fields().len().max(new.fields().len()) {
            let hist = &mut self.counts[col];
            if col < prev.fields().len() {
                hist[prev.width(col)] -= 1
            }
            if col < new.fields().len() {
                hist[new.width(col)] += 1
            }
            self.widths[col] = hist.iter().rposition(|&n| n > 0).unwrap_or(3);
        }
        while self.counts.len() > 1 && self.counts.last().unwrap().iter().all(|&x| x == 0) {
            self.counts.pop();
            self.widths.pop();
        }
        (prev.lines(), new.lines())
    }
    fn update_record(&mut self, row: usize, record: Record) {
        let (old, new) = self.account(row, record);
        self.update_lines(row, old, new);
    }
    fn update_lines(&mut self, row: usize, old: usize, new: usize) {
        if old == new {
            return;
        }
        if self.line_index.is_empty() {
            self.line_index = vec![0; self.rows()];
        } else if old > new && self.first_line(self.rows()) - self.rows() == old - new {
            self.line_index = Vec::new();
            return;
        }
        let mut i = row;
        while i < self.line_index.len() {
            self.line_index[i] = self.line_index[i] + new - old;
            i |= i + 1;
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
            if self.cells + record.fields().len() > MAX_CELLS {
                return Err("Too many cells for table view");
            }
            self.reserve_row(MAX_ROWS)?;
            last = row == self.rows();
            if last && (!self.line_index.is_empty() || n > 1) {
                let start = row & (row + 1);
                let extra = before - self.first_line(start) - (row - start);
                if self.line_index.is_empty() {
                    self.line_index = vec![0; row];
                }
                self.line_index.push(extra + n - 1);
            }
            self.records.insert(row, Record::default());
            self.account(row, record);
        } else if after < before
            && self.rows() > 1
            && self
                .records
                .get(row)
                .is_some_and(|r| r.lines() == before - after)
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
        if !last || after == self.rows() {
            self.index_breaks(after);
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
        let lines = (buf.lines() + self.records[row].lines())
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
    fn capacity_follows_records_without_reserving_for_quoted_newlines() {
        let buf = Buffer::new(&"a,b\n".repeat(16_384));
        let table = Table::build(&buf, ',').unwrap();
        assert_eq!(table.rows(), 16_385);
        assert!((table.rows()..=table.rows() + 32).contains(&table.records.capacity()));
        let buf = Buffer::new(&format!("\"{}\",tail", "line\n".repeat(16_384)));
        let table = Table::build(&buf, ',').unwrap();
        assert_eq!(table.rows(), 1);
        assert!(table.records.capacity() <= 32);
        assert_eq!(table.value(&buf, Cell::new(0, 1)), "tail");
    }

    #[test]
    fn single_line_tables_only_retain_an_index_while_needed() {
        let mut buf = Buffer::new("a,b\nc,d\ne,f");
        let mut table = Table::build(&buf, ',').unwrap();
        assert!(table.line_index.is_empty());
        table.set(&mut buf, Cell::new(1, 1), "d\nx\ny").unwrap();
        assert_eq!(table.first_line(2), 4);
        assert_eq!(table.row_at_line(3), 1);
        table.set(&mut buf, Cell::new(1, 1), "d").unwrap();
        assert!(table.line_index.is_empty());
        let appended = Buffer::new("a,b\nc,d\ne,f\n\"g\nh\",i");
        table.splice_row(&appended, 3).unwrap();
        assert_eq!(table.first_line(4), 5);
        assert_eq!(table.value(&appended, Cell::new(3, 1)), "i");
        table.splice_row(&buf, 3).unwrap();
        assert_eq!(table.first_line(3), 3);
        assert!(table.line_index.is_empty());
    }

    #[test]
    fn split_quoted_records_match_scan_and_random_access() {
        for n in [4093, 4094, 4095, 4096, 8191, 8192] {
            let a = "x".repeat(n);
            let raw = format!("1,\"{a}\"\"雪\nx\",,4,5,6,7\n8,9,10,11,12,13,14,15\nx,\"open\n");
            let buf = Buffer::new(&raw);
            let table = Table::build(&buf, ',').unwrap();
            assert_eq!(table.rows(), 3);
            assert!(matches!(table.records[0], Record::Short { .. }));
            assert!(matches!(table.records[1], Record::Full { .. }));
            assert_eq!(table.first_line(2), 3);
            assert_eq!(table.value(&buf, Cell::new(0, 1)), format!("{a}\"雪\nx"));
            assert_eq!(table.value(&buf, Cell::new(2, 1)), "open\n");
            assert!(table.records[2].unclosed());
            let mut count = 0;
            scan(
                &buf,
                false,
                ',',
                || false,
                |key, s| {
                    assert_eq!(table.value(&buf, key), s);
                    count += 1;
                    true
                },
            )
            .unwrap();
            assert_eq!(count, 17);
        }
    }

    #[test]
    fn split_records_stop_before_publishing_an_oversize_row() {
        let buf = Buffer::new(&format!("one,two\n{}\n", ",".repeat(MAX_FIELDS)));
        let mut seen = vec![];
        assert!(
            scan(
                &buf,
                false,
                ',',
                || false,
                |_, s| {
                    seen.push(s.to_owned());
                    true
                }
            )
            .is_err()
        );
        assert_eq!(seen, ["one", "two"]);
        let buf = Buffer::new(&format!("\"{}\"\n", "a".repeat(100_000)));
        let ticks = std::cell::Cell::new(0);
        let result = scan(
            &buf,
            false,
            ',',
            || {
                ticks.set(ticks.get() + 1);
                ticks.get() > 3
            },
            |_, _| panic!("cancelled record"),
        );
        assert_eq!(result, Err("Table indexing cancelled"));
    }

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
