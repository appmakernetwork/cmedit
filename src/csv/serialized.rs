//! The normalized record stream used when exporting decoded CSV. It has
//! its own coordinates because quoting in the underlying file is optional.
use super::{Buffer, Cell, Pos, Table, quote, unquote};
use std::fmt;

pub struct Serialized<'a> {
    pub(super) table: &'a Table,
    pub(super) buffer: &'a Buffer,
}
impl Serialized<'_> {
    /// Stream just the present fields in the requested range. The
    /// clipboard may pad ragged selections after these fields, while
    /// canonical export never extends a row.
    pub(super) fn visit(
        &self,
        row: usize,
        cols: std::ops::Range<usize>,
        mut write: impl FnMut(usize, &str) -> bool,
    ) -> bool {
        let end = cols.end.min(self.table.row_len(row));
        if cols.start >= end {
            return true;
        }
        let source = self.table.row_text(self.buffer, row);
        for col in cols.start..end {
            let value = unquote(self.table.raw(&source, Cell::new(row, col)));
            if !write(col, &quote(&value, self.table.sep)) {
                return false;
            }
        }
        true
    }
    /// A position one beyond the last field includes the separator which
    /// would precede a newly appended field. It creates no actual cells.
    pub fn position(&self, cell: Cell) -> Pos {
        let row = cell.row.min(self.table.rows() - 1);
        let mut pos = Pos::start(self.table.first_line(row));
        self.visit(row, 0..cell.col, |_, field| {
            if let Some((lines, tail)) = field.rsplit_once('\n') {
                pos.line += 1 + lines.matches('\n').count();
                pos.col = tail.chars().count() + 1;
            } else {
                pos.col += field.chars().count() + 1;
            }
            true
        });
        pos
    }
    /// The line chooses the record. Columns count from the beginning
    /// of that record, including quotes and embedded newlines.
    pub fn cell_at(&self, pos: Pos) -> Cell {
        let row = self.table.row_at_line(pos.line);
        let mut col = 0;
        let mut offset = 0;
        self.visit(row, 0..self.table.row_len(row), |i, field| {
            if offset > pos.col {
                return false;
            }
            col = i;
            offset += field.chars().count() + 1;
            true
        });
        Cell::new(row, col)
    }
}
impl fmt::Display for Serialized<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use fmt::Write;
        for row in 0..self.table.rows() {
            if row > 0 {
                f.write_char('\n')?;
            }
            let mut result = Ok(());
            self.visit(row, 0..self.table.row_len(row), |col, field| {
                result = if col == 0 {
                    Ok(())
                } else {
                    f.write_char(self.table.sep)
                }
                .and_then(|_| f.write_str(field));
                result.is_ok()
            });
            result?;
        }
        Ok(())
    }
}
