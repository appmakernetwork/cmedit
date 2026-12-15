//! Restoring the saved *values* of a record should restore its bytes too.
//! Otherwise deleting a character we just added to `"a"` leaves `a`, and
//! the file stays dirty forever. Keep a shared rope root, never a second
//! decoded grid. Single-line tables need no extra row index.
use super::{Buffer, Pos, Record, Table};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Spelling {
    source: Buffer,
    starts: Vec<u32>,
    sep: char,
}

impl Table {
    pub(crate) fn save_spelling(&self, buf: &Buffer) -> Option<Spelling> {
        if self.quoted_rows == 0 {
            return None;
        }
        let mut starts = Vec::new();
        if buf.lines() != self.rows() {
            starts.reserve_exact(self.rows() + 1);
            let mut line = 0;
            for record in &self.records {
                starts.push(u32::try_from(line).ok()?);
                line += record.lines;
            }
            starts.push(u32::try_from(line).ok()?);
        }
        Some(Spelling {
            source: buf.clone(),
            starts,
            sep: self.sep,
        })
    }

    // Only consider the record being rebuilt. Neither moving through the
    // grid nor editing a cell should require scanning any other records.
    pub(super) fn restore_spelling(&self, row: usize, out: &mut String, start: usize) {
        let Some(saved) = &self.spelling else { return };
        if saved.sep != self.sep {
            return;
        }
        let (first, end) = if saved.starts.is_empty() {
            if row >= saved.source.lines() {
                return;
            }
            (row, row + 1)
        } else {
            let Some(&end) = saved.starts.get(row + 1) else {
                return;
            };
            (saved.starts[row] as usize, end as usize)
        };
        let raw = saved
            .source
            .range(Pos::start(first), saved.source.eol(end - 1));
        let mut tail = &out[start..];
        // The only permitted difference is one or more absent pairs of
        // optional quotes. Reject most edits on the byte count alone.
        let removed = raw.len().saturating_sub(tail.len());
        if removed == 0
            || !removed.is_multiple_of(2)
            || removed > 2 * super::MAX_FIELDS
            || !raw.contains('"')
        {
            return;
        }
        let Ok(old) = Record::parse(&raw, self.sep, end - first) else {
            return;
        };
        if !old.optional_quotes || old.unclosed {
            return;
        }
        for c in 0..old.fields.len() {
            if c != 0 {
                let Some(rest) = tail.strip_prefix(self.sep) else {
                    return;
                };
                tail = rest;
            }
            let (a, b) = old.bounds(c);
            let field = &raw[a..b];
            let expected = field
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .filter(|s| !tail.starts_with('"') && !s.contains([self.sep, '"', '\n', '\r']))
                .unwrap_or(field);
            let Some(rest) = tail.strip_prefix(expected) else {
                return;
            };
            tail = rest;
        }
        if tail.is_empty() {
            out.truncate(start);
            out.push_str(&raw);
        }
    }
}
