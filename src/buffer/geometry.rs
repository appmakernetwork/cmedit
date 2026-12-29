//! Lazy geometry for long lines. Buffer clones (undo, workers and syntax
//! cache) share text, never this cache. An edit invalidates all rows that
//! inspected the changed text, including word-wrap lookahead past the break.
use super::{Buffer, Pos};
use crate::width;
use std::collections::VecDeque;
const STEP: usize = 1024;
const MAX_MARKS: usize = 65536;
const WINDOW: usize = 4096;

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Span {
    pub index: usize,
    pub start: usize,
    pub end: usize,
    pub x: usize,
    end_x: usize,
    inspected: usize,
}
#[derive(Debug, Default)]
pub(super) struct Cache {
    line: usize,
    tab: usize,
    width: usize,
    marks: Vec<usize>,
    rows: VecDeque<Span>,
}
#[derive(Clone, Copy)]
pub(crate) enum Query {
    Row(usize),
    Column(usize),
}
impl Query {
    fn before(self, s: Span) -> bool {
        match self {
            Self::Row(i) => i < s.index,
            Self::Column(i) => i < s.start,
        }
    }
    fn beyond(self, s: Span) -> bool {
        match self {
            Self::Row(i) => i > s.index,
            Self::Column(i) => i >= s.end,
        }
    }
}
impl Cache {
    pub(super) fn changed(slot: &mut Option<Box<Self>>, start: Pos) {
        let Some(cache) = slot.as_mut() else { return };
        if start.line < cache.line {
            *slot = None;
        } else if start.line == cache.line {
            cache.marks.truncate(start.col / STEP + 1);
            cache
                .rows
                .truncate(cache.rows.partition_point(|r| r.inspected < start.col));
        }
    }
    fn row(&mut self, b: &Buffer, len: usize, query: Query) -> Span {
        if self.rows.front().is_some_and(|&s| query.before(s)) {
            self.rows.clear()
        }
        let i = self.rows.partition_point(|&s| query.beyond(s));
        if let Some(&s) = self.rows.get(i) {
            return s;
        }
        let mut row = Span::default();
        if let Some(&s) = self.rows.back() {
            if s.end == len {
                return s;
            }
            row.index = s.index + 1;
            row.start = s.end;
            row.x = s.end_x;
        }
        let (mut col, mut x) = (row.start, row.x);
        let mut space = None;
        for c in b.chars_from(Pos::new(self.line, col)) {
            let next = x + width::advance(self.tab, x, c);
            while next - row.x > self.width && col > row.start {
                let (end, end_x) = space.take().unwrap_or((col, x));
                row.end = end;
                row.end_x = end_x;
                row.inspected = col;
                if self.rows.len() == WINDOW {
                    self.rows.pop_front();
                }
                self.rows.push_back(row);
                if !query.beyond(row) {
                    return row;
                }
                row.index += 1;
                row.start = end;
                row.x = end_x;
            }
            x = next;
            col += 1;
            if width::break_space(c) {
                space = Some((col, x))
            }
        }
        row.end = col;
        row.end_x = x;
        row.inspected = col;
        if self.rows.len() == WINDOW {
            self.rows.pop_front();
        }
        self.rows.push_back(row);
        row
    }
    fn locate(&mut self, b: &Buffer, char_limit: usize, cell_limit: usize) -> (usize, usize) {
        if self.marks.is_empty() {
            self.marks.push(0)
        }
        let at = (char_limit / STEP).min(self.marks.partition_point(|&x| x <= cell_limit) - 1);
        let (mut col, mut x) = (at * STEP, self.marks[at]);
        for c in b
            .chars_from(Pos::new(self.line, col))
            .take(char_limit - col)
        {
            let next = x + width::advance(self.tab, x, c);
            if next > cell_limit {
                break;
            }
            x = next;
            col += 1;
            if col == self.marks.len() * STEP && self.marks.len() < MAX_MARKS {
                self.marks.push(x)
            }
        }
        (col, x)
    }
}
impl Buffer {
    fn geometry<T>(&self, line: usize, tab: usize, op: impl FnOnce(&mut Cache) -> T) -> T {
        let mut guard = self.1.lock().unwrap();
        let cache = guard.get_or_insert_with(Default::default);
        if cache.line != line || cache.tab != tab {
            cache.line = line;
            cache.tab = tab;
            cache.marks.clear();
            cache.rows.clear();
        }
        op(cache)
    }
    pub(crate) fn wrapped(&self, line: usize, tab: usize, width: usize, q: Query) -> Span {
        let len = self.len(line);
        if len == 0 || self.simple() && len <= width {
            return Span {
                end: len,
                ..Default::default()
            };
        }
        let width = width.max(1);
        self.geometry(line, tab, |cache| {
            if cache.width != width {
                cache.rows.clear();
                cache.width = width;
            }
            cache.row(self, len, q)
        })
    }
    pub fn display(&self, p: Pos, tab: usize) -> usize {
        if self.simple() {
            return p.col.min(self.len(p.line));
        }
        if p.col < STEP {
            return self
                .chars_from(Pos::start(p.line))
                .take(p.col)
                .fold(0, |x, c| x + width::advance(tab, x, c));
        }
        self.geometry(p.line, tab, |c| c.locate(self, p.col, usize::MAX).1)
    }
    pub fn column(&self, line: usize, target: usize, tab: usize) -> usize {
        if self.simple() {
            return target.min(self.len(line));
        }
        if target < STEP {
            let mut d = 0;
            return self
                .chars_from(Pos::start(line))
                .take_while(|&c| {
                    d += width::advance(tab, d, c);
                    d <= target
                })
                .count();
        }
        self.geometry(line, tab, |c| c.locate(self, usize::MAX, target).0)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_work_on_a_giant_line() {
        let mut b = Buffer::new(&"ab cd ef ".repeat(250_000));
        let front = b.wrapped(0, 4, 40, Query::Row(3));
        assert!(front.end <= 160);
        assert_eq!(b.1.lock().unwrap().as_ref().unwrap().rows.len(), 4);
        let last = b.wrapped(0, 4, 40, Query::Column(b.end().col));
        assert_eq!(last.end, b.end().col);
        assert!(last.index > WINDOW);
        assert_eq!(b.1.lock().unwrap().as_ref().unwrap().rows.len(), WINDOW);
        assert!(b.clone().1.lock().unwrap().is_none());
        b.replace(b.end(), b.end(), "λ");
        assert_eq!(
            b.wrapped(0, 4, 40, Query::Column(b.end().col)).end,
            b.end().col
        );
        assert_eq!(b.wrapped(0, 4, 40, Query::Row(3)).end, front.end);
    }
    #[test]
    fn matches_greedy_word_wrap_before_and_after_edits() {
        let initial = "one longword\t.界\u{301}\t  word\x03 more 😄".repeat(100);
        let mut b = Buffer::new(&initial);
        for w in [1, 2, 7, 14, 29, 131] {
            for i in 0..10 {
                let text = b.line(0);
                let expected = width::wrap(&text, w, 4);
                for (index, &(start, end)) in expected.iter().enumerate() {
                    let span = b.wrapped(0, 4, w, Query::Row(index));
                    assert_eq!((span.start, span.end), (start, end));
                    assert_eq!(b.wrapped(0, 4, w, Query::Column(start)).index, index);
                }
                drop(text);
                let p = Pos::new(0, 113 * i + 1);
                b.replace(p, b.right(p), if i % 2 == 0 { " xxx" } else { "\t" });
            }
        }
    }
    #[test]
    fn separators_match_word_movement_and_cached_wrap() {
        for c in ['\u{85}', '\u{2028}', '\u{2029}'] {
            let text = format!("a{c}bca");
            let b = Buffer::new(&text);
            let w = width::display(&text, 3, 4);
            assert_eq!(width::wrap(&text, w, 4), [(0, 3), (3, 5)]);
            assert_eq!(b.wrapped(0, 4, w, Query::Row(0)).end, 3);
            assert_eq!(b.word_right(Pos::ZERO).col, 1);
            assert_eq!(b.word_left(Pos::new(0, 2)).col, 1);
        }
        let b = Buffer::new("a\u{a0}bca");
        assert_eq!(b.word_right(Pos::ZERO).col, 2);
        assert_eq!(b.wrapped(0, 4, 3, Query::Row(0)).end, 2);
    }
    #[test]
    fn checkpointed_cell_columns_match_linear_scan() {
        let mut b = Buffer::new(&"\tα\u{301}y\x01温z".repeat(4048));
        for i in [11870, 3220, 1032, 7999, 0] {
            let p = Pos::new(0, i);
            b.replace(p, b.right(p), "A\tB");
            let line = b.line(0);
            for j in [0, 1023, 1024, 1025, 9142, 12318, 24000, 67000] {
                assert_eq!(b.display(Pos::new(0, j), 4), width::display(&line, j, 4));
                assert_eq!(b.column(0, j, 4), width::column(&line, j, 4));
            }
        }
    }
}
