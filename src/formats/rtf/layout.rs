//! Layout is computed once per width and tab size. Source character
//! offsets keep formatting and search positions independent of wrapping.
use super::{Align, Paragraph};
use crate::{
    buffer::{Buffer, Pos, byte_at},
    width,
};

// Eight bytes per row. A giant paragraph in a one-column window falls
// back to the normal bounded wrap cache once this budget is reached.
const MAX_ROWS: usize = 1_000_000;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Line {
    pub start: u32,
    pub pad: u16,
    pub rule: bool,
}

#[derive(Debug)]
pub(crate) struct Formatting {
    paragraphs: Box<[Paragraph]>,
    pub(crate) count: usize,
    key: Option<(usize, usize)>,
    lines: Box<[Line]>,
}
impl Formatting {
    pub(super) fn new(paragraphs: Vec<Paragraph>, count: usize) -> Self {
        Self {
            paragraphs: paragraphs.into_boxed_slice(),
            count,
            key: None,
            lines: Box::default(),
        }
    }
    pub(crate) fn reset(&mut self) {
        self.key = None;
        self.lines = Box::default();
    }
    pub(crate) fn initial(&self) -> bool {
        self.key.is_none()
    }
    pub(crate) fn current(&self, width: usize, tab: usize) -> bool {
        self.key == Some((width, tab))
    }
    pub(crate) fn ready(&self) -> bool {
        !self.lines.is_empty()
    }
    pub(crate) fn line(&self, row: usize) -> Option<Line> {
        self.lines.get(row).copied()
    }
    /// Map a displayed coordinate back to the paragraph before soft wraps.
    pub(crate) fn offset(&self, body: &Buffer, p: Pos) -> usize {
        self.line(p.line)
            .map_or_else(|| body.offset(p), |line| line.start as usize + p.col)
    }
    pub(crate) fn position(&self, body: &Buffer, offset: usize) -> Pos {
        if self.lines.is_empty() {
            return body.pos(offset);
        }
        let n = self
            .lines
            .partition_point(|r| r.start as usize <= offset)
            .saturating_sub(1);
        body.clamp(Pos::new(
            n,
            offset.saturating_sub(self.lines[n].start as usize),
        ))
    }
    // At a soft break both sides refer to the same source offset. A range
    // ending there excludes the inserted newline, one starting there
    // starts on the following row.
    pub(crate) fn range_end(&self, body: &Buffer, offset: usize) -> Pos {
        let p = self.position(body, offset);
        if p.col == 0 && p.line > 0 && self.ready() {
            let prev = body.eol(p.line - 1);
            if self.offset(body, prev) == offset {
                return prev;
            }
        }
        p
    }
    pub(crate) fn fit(&mut self, source: &Buffer, width: usize, tab: usize) -> Buffer {
        self.key = Some((width, tab));
        self.lines = Box::default();
        if source.lines() > MAX_ROWS {
            return source.clone();
        }
        let mut rows = Vec::with_capacity(source.lines());
        let all = source.text();
        let mut rendered = String::new();
        let mut copied = 0;
        let mut chars = 0;
        let mut bytes = 0;
        for (i, hard) in all.split('\n').enumerate() {
            let p = self.paragraphs.get(i).copied().unwrap_or_default();
            let clamp = |n: i32| (n.max(0) as usize).min(width.saturating_sub(8));
            let left = clamp(p.left as i32);
            let first = clamp(p.left as i32 + p.first as i32);
            let available = width.saturating_sub(left).max(1);
            let mut tail = hard;
            let mut length = 0;
            width::wrap_each(hard, available, tab, |start, end| {
                if rows.len() > MAX_ROWS {
                    return;
                }
                if start > 0 {
                    // Append the original text only at a soft break. With
                    // no wraps the source rope can be shared in full.
                    let at = bytes + hard.len() - tail.len();
                    rendered.push_str(&all[copied..at]);
                    rendered.push('\n');
                    copied = at;
                }
                let (part, rest) = tail.split_at(byte_at(tail, end - start));
                tail = rest;
                length = end;
                let extra = match p.align {
                    Align::Left => 0,
                    align => {
                        let spare =
                            available.saturating_sub(width::display(part, end - start, tab));
                        if align == Align::Right {
                            spare
                        } else {
                            spare / 2
                        }
                    }
                };
                let pad = if start == 0 { first } else { left };
                rows.push(Line {
                    start: (chars + start) as u32,
                    pad: (pad + extra).min(u16::MAX as usize) as u16,
                    rule: p.rule,
                });
            });
            if rows.len() > MAX_ROWS {
                return source.clone();
            }
            bytes += hard.len() + 1;
            chars += length + 1;
        }
        self.lines = rows.into_boxed_slice();
        if copied == 0 {
            source.clone()
        } else {
            rendered.push_str(&all[copied..]);
            Buffer::new(&rendered)
        }
    }
}
