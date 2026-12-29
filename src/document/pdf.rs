//! PDF text is kept in individually searchable page buffers. Cache only
//! cumulative wrap counts so the scrollbar can address the entire book
//! without concatenating the text, rewrapping on scroll or storing glyphs.
use super::*;
use crate::formats::Kind;

pub(super) struct Index {
    width: usize,
    tab: usize,
    ends: Vec<usize>,
    lines: Vec<Vec<u32>>,
    pub all: bool,
}
impl Document {
    pub(crate) fn pdf_text(&self) -> bool {
        !self.showing_vector()
            && self
                .reader
                .as_ref()
                .is_some_and(|r| r.kind == Kind::Pdf && !r.show_listing)
    }
    pub(crate) fn fit_pdf(&mut self, v: Viewport) -> bool {
        if !self.pdf_text() {
            return false;
        }
        let width = if v.wrap { v.width.max(1) } else { usize::MAX };
        if self
            .pdf_index
            .as_ref()
            .is_some_and(|idx| idx.width == width && idx.tab == v.tab)
        {
            return false;
        }
        let mut index = Index {
            width,
            tab: v.tab,
            ends: vec![],
            lines: vec![],
            all: false,
        };
        let mut total = 0;
        for part in &self.reader.as_ref().unwrap().parts {
            // Use a temporary buffer handle so row checkpoints for a long
            // final paragraph are not kept alive on every inactive page.
            let buf = part.body.clone();
            let mut offsets = Vec::with_capacity(buf.lines());
            let mut local = 0;
            for i in 0..buf.lines() {
                let count = if v.wrap {
                    1 + buf
                        .wrapped(i, v.tab, width, WrapQuery::Column(buf.len(i)))
                        .index
                } else {
                    1
                };
                local += count;
                offsets.push(local as u32);
            }
            total += local;
            index.ends.push(total);
            index.lines.push(offsets);
        }
        if let Some(old) = self.pdf_index.as_ref() {
            let start = self
                .buffer
                .wrapped(
                    self.top.line,
                    old.tab,
                    old.width,
                    WrapQuery::Row(self.top.segment),
                )
                .start;
            self.top = self.row_at(Pos::new(self.top.line, start), v);
            self.anchor = None;
        }
        self.pdf_index = Some(Box::new(index));
        true
    }
    pub(crate) fn pdf_extent(&self) -> Option<(usize, usize)> {
        if !self.pdf_text() {
            return None;
        }
        let i = self.reader.as_ref()?.current;
        let map = self.pdf_index.as_ref()?;
        let rows = map.lines.get(i)?;
        let first = if i == 0 { 0 } else { map.ends[i - 1] };
        let offset = if self.top.line == 0 {
            0
        } else {
            *rows.get(self.top.line - 1)? as usize
        };
        Some((*map.ends.last()?, first + offset + self.top.segment))
    }
    pub(crate) fn pdf_scroll_to(&mut self, target: usize, v: Viewport) {
        let Some(idx) = self.pdf_index.as_ref() else {
            return;
        };
        let Some(&last) = idx.ends.last() else {
            return;
        };
        let target = target.min(last.saturating_sub(v.height.max(1)));
        let page = idx.ends.partition_point(|&n| n <= target);
        let offset = target - if page == 0 { 0 } else { idx.ends[page - 1] };
        let lines = &idx.lines[page];
        let line = lines.partition_point(|&n| n as usize <= offset);
        let segment = offset
            - if line == 0 {
                0
            } else {
                lines[line - 1] as usize
            };
        if self.reader.as_ref().is_some_and(|r| r.current != page) {
            self.set_part(page);
        }
        self.top = Row { line, segment };
        if self.anchor.is_none() {
            self.cursor = Pos::new(line, self.row_bounds(self.top, v).0);
        }
    }
    pub(crate) fn pdf_all(&self) -> bool {
        self.pdf_index.as_ref().is_some_and(|idx| idx.all)
            && self.anchor == Some(Pos::ZERO)
            && self.cursor == self.buffer.end()
    }
}
