//! Scroll tracks live in physical terminal cells. Content coordinates
//! belong to the view, and can be rows, display cells or page positions.
use super::{Editor, Layout, mouse::Drag, view_thumb};
use crate::{
    dialog::Rect,
    input::{Button, Mouse},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Axis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Bar {
    pub rect: Rect,
    pub axis: Axis,
    pub shown: usize,
    pub total: usize,
    pub offset: usize,
}

impl Bar {
    pub(crate) fn vertical(l: Layout, shown: usize, total: usize, offset: usize) -> Option<Self> {
        (l.vbar && l.cols > 0 && shown > 0 && total > shown).then(|| Self {
            rect: Rect {
                x: l.cols - 1,
                y: l.top,
                w: 1,
                h: l.body_height(),
            },
            axis: Axis::Vertical,
            shown,
            total,
            offset: offset.min(total - shown),
        })
    }
    pub(crate) fn horizontal(
        l: Layout,
        gutter: usize,
        shown: usize,
        total: usize,
        offset: usize,
    ) -> Option<Self> {
        let width = l.body_width().saturating_sub(gutter);
        (l.hbar
            && l.terminal_top > l.top
            && width > 0
            && shown > 0
            && (offset > 0 || total > shown))
            .then(|| Self {
                rect: Rect {
                    x: l.left + gutter,
                    y: l.terminal_top - 1,
                    w: width,
                    h: 1,
                },
                axis: Axis::Horizontal,
                shown,
                total,
                offset,
            })
    }
    fn length(self) -> usize {
        match self.axis {
            Axis::Vertical => self.rect.h,
            Axis::Horizontal => self.rect.w,
        }
    }
    pub(crate) fn thumb(self) -> (usize, usize) {
        view_thumb(self.length(), self.shown, self.total, self.offset)
    }

    /// Use the full pixel travel of the thumb in graphical mode. A
    /// logical line in a zoomed document need not span one terminal row.
    pub(crate) fn pixel_thumb(self, e: &Editor, cw: usize, ch: usize) -> (usize, usize) {
        let (track, min) = match self.axis {
            Axis::Vertical => (self.rect.h * ch, ch.max(12)),
            Axis::Horizontal => (self.rect.w * cw, (2 * cw).max(16)),
        };
        let (shown, total, offset) = if self.axis == Axis::Vertical
            && !e.config.wrap
            && let Some((_, _, _, th)) = e.strip_metrics()
            && e.prose_view().is_none()
        {
            (
                track,
                self.total.saturating_mul(th),
                self.offset
                    .saturating_mul(th)
                    .saturating_add(e.doc().scroll_px),
            )
        } else {
            (self.shown, self.total, self.offset)
        };
        let max = total.saturating_sub(shown).max(1);
        let len = ((track as u128 * shown as u128 / total.max(1) as u128) as usize)
            .clamp(min.min(track), track);
        let start = ((track - len) as u128 * offset.min(max) as u128 / max as u128) as usize;
        (start, len)
    }
    fn relative(self, e: &Editor, m: Mouse, unit: usize) -> usize {
        let (x, y) = if unit == 1 {
            (m.x, m.y)
        } else {
            e.raw_pixel
                .unwrap_or((m.x * unit + unit / 2, m.y * unit + unit / 2))
        };
        match self.axis {
            Axis::Vertical => y.saturating_sub(self.rect.y * unit),
            Axis::Horizontal => x.saturating_sub(self.rect.x * unit),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Capture {
    doc: u64,
    bar: Bar,
    last: usize,
    unit: usize,
    start: usize,
    len: usize,
    grab: usize,
}

impl Capture {
    fn new(e: &Editor, bar: Bar, m: Mouse) -> Self {
        let (unit, (start, len)) = if e.graphical_ui()
            && e.raw_pixel.is_some()
            && let Some((cw, ch)) = e.caps.cell_size()
        {
            let unit = if bar.axis == Axis::Vertical { ch } else { cw };
            (unit, bar.pixel_thumb(e, cw, ch))
        } else {
            (1, bar.thumb())
        };
        let rel = bar.relative(e, m, unit);
        let grab = if bar.axis == Axis::Horizontal {
            // The horizontal track maps the pointer to the leading edge,
            // including a press on the current thumb.
            0
        } else if (start..start + len).contains(&rel) {
            rel - start
        } else {
            len / 2
        };
        Self {
            doc: e.doc().id,
            bar,
            last: bar.offset,
            unit,
            start,
            len,
            grab,
        }
    }

    fn target(self, e: &Editor, m: Mouse) -> usize {
        let rel = self.bar.relative(e, m, self.unit);
        let start = rel.saturating_sub(self.grab);
        // Pressing within the thumb must not round the current location
        // to a different row, even with many records per pixel.
        if self.bar.axis == Axis::Vertical
            && start == self.start
            && self.bar.rect.contains(m.x, m.y)
        {
            return self.bar.offset;
        }
        let travel = (self.bar.length() * self.unit)
            .saturating_sub(self.len)
            .max(1) as u128;
        let max = self.bar.total.saturating_sub(self.bar.shown) as u128;
        let half = if self.bar.axis == Axis::Horizontal {
            0
        } else {
            travel / 2
        };
        (((start as u128).min(travel) * max + half) / travel) as usize
    }
}

impl Editor {
    pub(crate) fn vertical_bar(&self, l: Layout) -> Option<Bar> {
        if !l.vbar || l.terminal_top <= l.top || self.loading.is_some() {
            return None;
        }
        if self.panel.visible {
            let top = self.panel.header() + 1;
            let height = l.terminal_top.saturating_sub(top);
            let mut bar = Bar::vertical(l, height, self.panel.rows.len(), self.panel.top)?;
            bar.rect.y = top;
            bar.rect.h = height;
            return Some(bar);
        }
        let d = self.doc();
        if let Some(f) = &d.folder {
            let b = self.folder_bar(l)?;
            return Bar::vertical(l, b.grid.rows, b.total, f.top);
        }
        if let Some(p) = d.pages() {
            if p.width {
                let (shown, total, offset) = p.offset.scroll_extent(p, self.vector_grid());
                return Bar::vertical(l, shown, total, offset);
            }
            return Bar::vertical(l, 1, p.source.count(), p.index);
        }
        if d.showing_vector() || d.image.is_some() {
            return None;
        }
        if d.table.is_some() {
            return self.table_bar(l, Axis::Vertical);
        }
        if let Some(view) = self.prose_view() {
            let track = view.track(l.body_height());
            return Bar::vertical(l, view.height, track.pixels + view.height, track.offset);
        }
        if let Some((total, offset)) = d.pdf_extent() {
            return Bar::vertical(l, l.view.height, total, offset);
        }
        let total = d
            .pager
            .as_ref()
            .map_or_else(|| d.buffer.lines(), |p| p.total);
        Bar::vertical(l, l.view.height, total, d.top.line)
    }
    pub(crate) fn horizontal_bar(&self, l: Layout, widest: Option<usize>) -> Option<Bar> {
        if !l.hbar || self.loading.is_some() {
            return None;
        }
        if self.doc().table.is_some() {
            return self.table_bar(l, Axis::Horizontal);
        }
        Bar::horizontal(
            l,
            0,
            l.view.width,
            widest.unwrap_or_else(|| self.widest_visible()),
            self.doc().left,
        )
    }
    fn table_bar(&self, l: Layout, axis: Axis) -> Option<Bar> {
        let t = self.doc().table.as_ref()?;
        match axis {
            Axis::Vertical if l.vbar && l.view.height > 1 => {
                let (first, rows) = t.vertical_extent(l.view.height, self.config.freeze);
                Bar::vertical(l, rows, t.rows() - first, t.top.saturating_sub(first))
            }
            Axis::Horizontal if l.hbar => {
                let gutter = t.gutter();
                let (total, offset) = t.horizontal_extent();
                Bar::horizontal(
                    l,
                    gutter,
                    l.view.width.saturating_sub(gutter),
                    total,
                    offset,
                )
            }
            _ => None,
        }
    }

    pub(super) fn scrollbar_mouse(&mut self, m: Mouse) -> bool {
        let mut captured = None;
        if let Drag::Scroll(c) = self.drag {
            self.drag = Drag::None;
            if self.doc().id != c.doc || !m.pressed || m.button == Button::None {
                return true;
            }
            if m.button != Button::Left {
                return m.drag;
            }
            // A fresh press after a lost release starts a new interaction.
            captured = m.drag.then_some(c);
        }
        if captured.is_none()
            && (m.drag
                || !m.pressed
                || m.button != Button::Left
                || self.explorer.dragging
                || !matches!(self.terminal.drag, crate::terminal::Drag::None)
                || !self.panel.visible
                    && (self.doc().folder.is_some() || self.doc().image.is_some()))
        {
            return false;
        }
        let l = self.layout();
        let capture = if let Some(c) = captured {
            c
        } else {
            let bar =
                if l.vbar && m.x + 1 == l.cols && (l.top..l.top + l.body_height()).contains(&m.y) {
                    self.vertical_bar(l)
                } else if l.hbar && m.y + 1 == l.terminal_top && m.x >= l.left {
                    self.horizontal_bar(l, None)
                } else {
                    return false;
                };
            let Some(bar) = bar.filter(|b| b.rect.contains(m.x, m.y)) else {
                // A reserved track with no overflow never moves the caret.
                return !self.panel.visible && !self.doc().showing_vector();
            };
            self.explorer.focused = false;
            self.terminal.focused = false;
            Capture::new(self, bar, m)
        };
        let target = capture.target(self, m);
        self.drag = Drag::Scroll(Capture {
            last: target,
            ..capture
        });
        if target == capture.last {
            return true;
        }
        self.apply_scroll(l, capture.bar.axis, target);
        true
    }

    fn apply_scroll(&mut self, l: Layout, axis: Axis, target: usize) {
        if self.panel.visible {
            self.panel.top = target.min(
                self.panel
                    .rows
                    .len()
                    .saturating_sub(self.panel.height(l.terminal_top + 2)),
            );
            return;
        }
        if axis == Axis::Horizontal {
            // Do not call ensure_visible here. The active cell may be
            // outside the viewport while the user inspects other columns.
            if let Some(t) = &mut self.doc_mut().table {
                t.pan_to(target);
            } else {
                self.doc_mut().left = target;
            }
            return;
        }
        if self.doc().pages().is_some() {
            self.scroll_pages(target);
            return;
        }
        if let Some(view) = self.prose_view() {
            let (top, scroll) = view.track(l.body_height()).locate_pixel(target);
            let pan = view.pan;
            self.set_prose_position(crate::prose::Position { top, scroll, pan }, true);
            return;
        }
        let freeze = self.config.freeze;
        let doc = self.doc_mut();
        if doc.table.is_some() {
            doc.commit_table_edit();
            let t = doc.table.as_mut().unwrap();
            let (first, shown) = t.vertical_extent(l.view.height, freeze);
            t.top = (first + target).min(t.rows() - shown);
            t.current.row = t.top;
            t.anchor = None;
            doc.cursor = t.text_position(&doc.buffer);
        } else if let Some(p) = &doc.pager {
            doc.top.line = target.min(p.total.saturating_sub(l.view.height));
            doc.cursor.line = doc.cursor.line.clamp(
                doc.top.line,
                (doc.top.line + l.view.height - 1).min(p.total - 1),
            );
        } else if doc.pdf_text() {
            doc.pdf_scroll_to(target, l.view);
        } else if doc.reader.is_some() {
            doc.top = crate::document::Row {
                line: target.min(doc.buffer.lines() - 1),
                segment: 0,
            };
            doc.scrolled_reader();
        } else {
            doc.scroll_px = 0;
            self.scroll_to(target);
        }
    }
}
