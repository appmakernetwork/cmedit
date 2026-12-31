//! Small records usually borrow a single rope leaf. For a large record,
//! fetch only the displayed fields and the visible part of each physical
//! line. Jump over hidden data using the rope's cached line counts.
use super::{Buffer, Record, Table, decoded, unquote, unquote_body};
use crate::search::Pattern;
use std::borrow::Cow;

pub(crate) struct RowView<'a> {
    buf: &'a Buffer,
    start: usize,
    record: &'a Record,
    small: Option<Cow<'a, str>>,
}

impl Table {
    pub(crate) fn row_view<'a>(&'a self, buf: &'a Buffer, row: usize) -> RowView<'a> {
        let start = buf.line_start_byte(self.first_line(row));
        let record = &self.records[row];
        let bytes = record.end(record.fields().len() - 1);
        RowView {
            buf,
            start,
            record,
            small: (bytes <= 4096).then(|| buf.byte_range(start, start + bytes)),
        }
    }
}

impl RowView<'_> {
    pub(crate) fn contains(&self, col: usize, pattern: &Pattern) -> bool {
        let (a, b) = self.record.bounds(col);
        if let Some(row) = &self.small {
            return pattern
                .indices(decoded(row[a..b].chars()), true)
                .next()
                .is_some();
        }
        let chars = self.buf.byte_chars(self.start + a, self.start + b);
        pattern.indices(decoded(chars), true).next().is_some()
    }

    pub(crate) fn text(&self, col: usize, width: usize, height: usize) -> Cow<'_, str> {
        let (a, b) = self.record.bounds(col);
        if let Some(row) = &self.small {
            return unquote(&row[a..b]);
        }
        let mut start = self.start + a;
        let end = self.start + b;
        // Allow for the screen's 64 bytes of combining marks per cell,
        // multi-byte heads, doubled quotes and some invisible controls.
        let limit = width.saturating_mul(72).saturating_add(256);
        if b - a <= limit {
            return match self.buf.byte_range(start, end) {
                Cow::Borrowed(s) => unquote(s),
                Cow::Owned(s) if !s.starts_with('"') => Cow::Owned(s),
                Cow::Owned(s) => Cow::Owned(unquote(&s).into_owned()),
            };
        }
        let first = self.buf.byte_pos(start).line;
        let mut visible = String::new();
        for i in 0..height {
            let stop = end.min(self.buf.line_end_byte(first + i));
            let part = self.buf.byte_prefix(start, stop, limit);
            if i == 0 {
                visible.push_str(&unquote(&part));
            } else {
                // A physical newline inside a field is always quoted.
                visible.push('\n');
                visible.push_str(&unquote_body(&part));
            }
            if stop == end {
                break;
            }
            start = stop + 1;
        }
        Cow::Owned(visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv::Cell;

    #[test]
    fn clipped_multiline_field_keeps_the_start_of_each_visible_line() {
        let long = "界\"\"a\u{301}🙂".repeat(3500);
        let raw = format!("start,\"{long}\n\"\"second{long}\nthird\"\"3\nhidden\",end");
        let buf = Buffer::new(&raw);
        let t = Table::build(&buf, ',').unwrap();
        let view = t.row_view(&buf, 0);
        assert!(view.small.is_none());
        let shown = view.text(1, 10, 3);
        assert!(shown.len() < 3000);
        let lines: Vec<_> = shown.split('\n').collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("界\"a\u{301}🙂"));
        assert!(lines[1].starts_with("\"second界\"a\u{301}🙂"));
        assert_eq!(lines[2], "third\"3");
        assert_eq!(view.text(0, 8, 1), "start");
        assert_eq!(view.text(2, 8, 1), "end");
        assert_eq!(view.text(3, 8, 1), "");
        // A live search still sees the end of the field.
        for pattern in ["hidden", "third\"3", "🙂\n\"second"] {
            assert!(view.contains(1, &Pattern::new(pattern, true, false)));
        }
        assert!(!view.contains(1, &Pattern::new("hidden\"", true, false)));
        assert!(t.value(&buf, Cell::new(0, 1)).ends_with("hidden"));
    }
}
