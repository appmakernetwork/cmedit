//! A single cell splice changes the encoded field and the offsets after it.
//! In particular, typing beside a huge field must not copy or decode it.
use super::{
    Buffer, Cell, MAX_CELLS, MAX_FIELDS, MAX_RECORD, Pos, Record, Result, Table, UNCLOSED,
    dimensions, optional_quotes, quote, unquote,
};

/// Enough of a single cell and its enclosing row to reverse a splice.
/// End offsets are at most MAX_RECORD, as are the number of embedded
/// breaks. History never copies the rest of the row or its field array.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CellIndex {
    packed: u32,
    start: u32,
    tail: u32,
    lines: u32,
    height: u32,
    fields: u16,
    optional_quotes: u16,
    sep: u8,
    unclosed: bool,
}

impl Table {
    pub(crate) fn index_at(&self, cell: Cell) -> Option<CellIndex> {
        let rec = self.records.get(cell.row)?;
        let packed = *rec.fields().get(cell.col)?;
        let (start, end) = rec.bounds(cell.col);
        Some(CellIndex {
            packed,
            start: start as u32,
            tail: (rec.end(rec.fields().len() - 1) - end) as u32,
            lines: rec.lines() as u32,
            height: rec.height() as u32,
            fields: rec.fields().len() as u16,
            optional_quotes: rec.optional_quotes(),
            sep: self.sep as u8,
            unclosed: rec.unclosed(),
        })
    }

    pub(crate) fn restore_index(
        &mut self,
        buf: &Buffer,
        cell: Cell,
        index: Option<CellIndex>,
    ) -> Result<()> {
        // A normal put changes this field alone. Materialising a missing
        // cell changes the field count. Restoring optional quotes in any
        // *other* field can only add bytes to the prefix or the suffix.
        // In either of those cases rebuild the one affected record.
        if let Some(old) = index
            && let Some(now) = self.index_at(cell)
            && old.sep == now.sep
            && old.fields == now.fields
            && old.start == now.start
            && old.tail == now.tail
        {
            self.apply_index(cell, old)
        } else {
            self.reindex(buf, cell.row)
        }
    }

    fn apply_index(&mut self, Cell { row, col }: Cell, index: CellIndex) -> Result<()> {
        let record = &mut self.records[row];
        let old_lines = record.lines();
        let quoted = record.optional_quotes() > 0;
        // Avoid copying wide field arrays on every edit. Only crossing
        // the compact row's line limit changes its storage.
        let count = record.fields().len();
        let compact = Record::compact(count, index.lines);
        match record {
            Record::Short {
                flags,
                lines,
                height,
                ..
            } if compact => {
                *flags = Record::flags(count, index.optional_quotes, index.unclosed);
                *lines = index.lines as u8;
                *height = index.height as u8;
            }
            Record::Full {
                optional_quotes,
                unclosed,
                lines,
                height,
                ..
            } if !compact => {
                *optional_quotes = index.optional_quotes;
                *unclosed = index.unclosed;
                *lines = index.lines;
                *height = index.height;
            }
            _ => {
                *record = Record::new(
                    record.fields(),
                    index.lines,
                    index.height,
                    index.optional_quotes,
                    index.unclosed,
                )?
            }
        }
        self.quoted_rows =
            self.quoted_rows - usize::from(quoted) + usize::from(index.optional_quotes > 0);
        let old_width = record.width(col);
        let old_end = record.end(col) as u32;
        record.fields_mut()[col] = index.packed;
        let width = record.width(col);
        if old_width != width {
            let hist = &mut self.counts[col];
            hist[old_width] -= 1;
            hist[width] += 1;
            self.widths[col] = hist.iter().rposition(|&x| x > 0).unwrap_or(3);
        }
        // Offsets fit the low 24 bits by the record length check. Equal
        // length changes leave all subsequent entries intact.
        let end = record.end(col) as u32;
        if end != old_end {
            for packed in &mut record.fields_mut()[col + 1..] {
                *packed = *packed - old_end + end;
            }
        }
        self.update_lines(row, old_lines, index.lines as usize);
        Ok(())
    }

    pub fn set(&mut self, buf: &mut Buffer, cell: Cell, value: &str) -> Result<()> {
        let Cell { row, col } = cell;
        if row >= self.rows() || col >= MAX_FIELDS {
            return Err("Cell outside table");
        }
        let value = crate::buffer::normalize(value);
        if value.len() > MAX_RECORD {
            return Err("Record exceeds 16 MiB table limit");
        }
        let record = &self.records[row];
        let n = record.fields().len();
        let added = (col + 1).saturating_sub(n);
        if record.unclosed() && added != 0 {
            return Err(UNCLOSED);
        }
        if self.cells + added > MAX_CELLS {
            return Err("Too many cells for table view");
        }
        let (a, b) = record.bounds(col);
        let first = self.first_line(row);
        let base = buf.line_start_byte(first);
        let raw = buf.byte_range(base + a, base + b);
        if added == 0 && unquote(&raw) == value {
            return Ok(());
        }
        let encoded = quote(&value, self.sep);
        let length = record.end(n - 1) - raw.len() + added + encoded.len();
        if length > MAX_RECORD {
            return Err("Record exceeds 16 MiB table limit");
        }
        // Padding a missing column changes the shape. Restoring saved
        // spellings may change several fields at once. Reindex just this
        // record in these two cases.
        if added != 0 || self.spelling_candidate(row, length).is_some() {
            let mut updated = String::with_capacity(length);
            updated.push_str(&buf.byte_range(base, base + a));
            updated.extend(std::iter::repeat_n(self.sep, added));
            updated.push_str(&encoded);
            updated.push_str(&buf.byte_range(base + b, base + record.end(n - 1)));
            self.restore_spelling(row, &mut updated, 0);
            let rec = Record::parse(&updated, self.sep, updated.matches('\n').count() + 1)?;
            buf.replace(
                Pos::start(first),
                buf.eol(first + record.lines() - 1),
                &updated,
            );
            self.update_record(row, rec);
            return Ok(());
        }
        let from = buf.byte_pos(base + a);
        let to = buf.byte_pos(base + b);
        let (width, height) = dimensions(&value);
        let old_height = to.line - from.line + 1;
        let old_lines = record.lines();
        let lines = old_lines - old_height + height;
        let row_height = if lines == height {
            height
        } else if old_height == record.height() && height < old_height {
            // The tallest field shrank. Only in this case do we need
            // heights of the others. Use byte offsets into the old rope.
            (0..n).filter(|&i| i != col).fold(height, |h, i| {
                let (lo, hi) = record.bounds(i);
                let start = buf.byte_pos(base + lo).line;
                h.max(buf.byte_pos(base + hi).line - start + 1)
            })
        } else {
            record.height().max(height)
        };

        let mut next = self.index_at(cell).expect("existing field");
        next.optional_quotes -= u16::from(optional_quotes(&raw, self.sep));
        next.packed = (a + encoded.len()) as u32 | ((width as u32) << 24);
        next.unclosed &= col + 1 != n;
        next.lines = lines as u32;
        next.height = row_height as u32;
        self.apply_index(cell, next)?;
        buf.replace(from, to, &encoded);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv::Cell;

    fn compare(t: &Table, buf: &Buffer) {
        let expected = Table::build(buf, t.sep).unwrap();
        assert_eq!(t.quoted_rows, expected.quoted_rows);
        assert_eq!(t.cells, expected.cells);
        assert_eq!(t.line_index, expected.line_index);
        assert_eq!(t.counts, expected.counts);
        assert_eq!(t.widths, expected.widths);
        assert_eq!(t.records, expected.records);
    }

    #[test]
    fn short_record_quotes_and_line_counts_survive_promotion_and_undo() {
        assert!(size_of::<Record>() <= 32);
        let mut b = Buffer::new("\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\"\n1,2,3,4,5,6,\"open");
        let mut t = Table::build(&b, ',').unwrap();
        assert_eq!(t.records[0].optional_quotes(), 7);
        assert!(t.records[1].unclosed());
        let c = Cell::new(0, 3);
        let mut history = vec![];
        for lines in [255, 256, 300, 254, 1] {
            history.push((b.clone(), t.index_at(c)));
            let text = "row\n".repeat(lines - 1) + "last";
            t.set(&mut b, c, &text).unwrap();
            compare(&t, &b);
            assert_eq!(t.records[0].lines(), lines);
            assert_eq!(matches!(t.records[0], Record::Short { .. }), lines <= 255);
            assert_eq!(t.value(&b, c), text);
        }
        for (b, index) in history.into_iter().rev() {
            t.restore_index(&b, c, index).unwrap();
            compare(&t, &b);
        }
    }

    #[test]
    fn cached_cell_splices_and_history_match_reparsing_every_field() {
        let mut buf =
            Buffer::new("a,b,c,d\n\"q\",\"one\ntwo\",\"a\nb\nc\",\"x\"\n\"\",,\"a\"\"b\",\"tail");
        let mut t = Table::build(&buf, ',').unwrap();
        let mut history = Vec::new();
        for (row, col, val) in [
            (1, 2, "small"),
            (1, 1, "smaller"),
            (1, 2, "1\n2\n3\n4"),
            (1, 3, "界🙂\nline\nline\nline"),
            (1, 2, "\""),
            (1, 3, "x"),
            (1, 1, "one\ntwo"),
            (1, 2, "a\nb\nc"),
            (2, 3, "tail"),
            (2, 0, "not empty"),
            (2, 3, "final\nline"),
            (0, 8, "new"),
            (0, 1, "αβγж"),
            (0, 7, "embedded,\"quote\""),
        ] {
            let cell = Cell::new(row, col);
            history.push((buf.clone(), cell, t.index_at(cell)));
            t.set(&mut buf, cell, val).unwrap();
            compare(&t, &buf);
        }
        for (before, cell, index) in history.into_iter().rev() {
            t.restore_index(&before, cell, index).unwrap();
            compare(&t, &before);
        }
    }
}
