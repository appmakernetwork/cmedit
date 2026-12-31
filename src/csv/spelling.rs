//! Restoring the saved *values* of a record should restore its bytes too.
//! Otherwise deleting a character we just added to `"a"` leaves `a`, and
//! the file stays dirty forever. Keep a shared rope root, never a second
//! decoded grid. Single-line tables need no extra row index.
use super::{Buffer, Record, Table};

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
            starts.try_reserve_exact(self.rows() + 1).ok()?;
            let mut line = 0;
            for record in &self.records {
                starts.push(u32::try_from(line).ok()?);
                line += record.lines();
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
    pub(super) fn spelling_candidate(
        &self,
        row: usize,
        bytes: usize,
    ) -> Option<(&Buffer, usize, usize, usize)> {
        let saved = self.spelling.as_ref()?;
        if saved.sep != self.sep {
            return None;
        }
        let (first, end) = if saved.starts.is_empty() {
            if row >= saved.source.lines() {
                return None;
            }
            (row, row + 1)
        } else {
            (
                saved.starts.get(row).copied()? as usize,
                saved.starts.get(row + 1).copied()? as usize,
            )
        };
        let lo = saved.source.line_start_byte(first);
        let hi = saved.source.line_end_byte(end - 1);
        // The only permitted difference is one or more absent pairs of
        // optional quotes. Reject most edits on the byte count alone.
        let removed = (hi - lo).saturating_sub(bytes);
        if removed == 0 || !removed.is_multiple_of(2) || removed > 2 * super::MAX_FIELDS {
            return None;
        }
        Some((&saved.source, lo, hi, end - first))
    }

    pub(super) fn restore_spelling(&self, row: usize, out: &mut String, start: usize) {
        let mut tail = &out[start..];
        let Some((source, lo, hi, lines)) = self.spelling_candidate(row, tail.len()) else {
            return;
        };
        let raw = source.byte_range(lo, hi);
        if !raw.contains('"') {
            return;
        }
        let Ok(old) = Record::parse(&raw, self.sep, lines) else {
            return;
        };
        if old.optional_quotes() == 0 || old.unclosed() {
            return;
        }
        for c in 0..old.fields().len() {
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
