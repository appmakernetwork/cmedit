//! Scroll tracks live in physical terminal cells. Content coordinates
//! belong to the view, and can be rows, display cells or page positions.
use super::{
    Editor, Layout,
    mouse::{Drag, track_target},
    view_thumb,
};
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
        let total = total.max(offset.saturating_add(shown));
        (l.hbar && width > 0 && shown > 0 && total > shown).then(|| Self {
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
    fn relative(self, m: Mouse) -> usize {
        match self.axis {
            Axis::Vertical => m.y.saturating_sub(self.rect.y),
            Axis::Horizontal => m.x.saturating_sub(self.rect.x),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Capture {
    doc: u64,
    bar: Bar,
    grab: usize,
}

impl Editor {
    pub(crate) fn table_bar(&self, l: Layout, axis: Axis) -> Option<Bar> {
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
            if self.doc().id != c.doc || !m.pressed || m.button != Button::Left {
                return true;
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
                || self.doc().table.is_none()
                || self.panel.visible
                || self.terminal.activity.is_some())
        {
            return false;
        }
        let l = self.layout();
        let capture = if let Some(c) = captured {
            c
        } else {
            let axis = if m.x + 1 == l.cols && m.y < l.top + l.body_height() {
                Axis::Vertical
            } else if m.y + 1 == l.terminal_top {
                Axis::Horizontal
            } else {
                return false;
            };
            let Some(bar) = self
                .table_bar(l, axis)
                .filter(|b| b.rect.contains(m.x, m.y))
            else {
                return false;
            };
            self.explorer.focused = false;
            self.terminal.focused = false;
            let rel = bar.relative(m);
            let (start, len) = bar.thumb();
            let grab = if (start..start + len).contains(&rel) {
                rel - start
            } else {
                len / 2
            };
            Capture {
                doc: self.doc().id,
                bar,
                grab,
            }
        };
        self.drag = Drag::Scroll(capture);
        let bar = capture.bar;
        let start = bar.relative(m).saturating_sub(capture.grab);
        // Don't quantise a position when pressing an unmoved thumb.
        let target = if start == bar.thumb().0 && bar.rect.contains(m.x, m.y) {
            bar.offset
        } else {
            track_target(bar.length(), bar.shown, bar.total, start)
        };
        let Some(now) = self.table_bar(l, bar.axis) else {
            return true;
        };
        if target == now.offset {
            return true;
        }
        let freeze = self.config.freeze;
        let doc = self.doc_mut();
        match bar.axis {
            Axis::Horizontal => {
                // Leave the cell cursor and any live edit where they are.
                // Calling ensure_visible here would undo the user's pan.
                doc.table.as_mut().unwrap().pan_to(target);
            }
            Axis::Vertical => {
                doc.commit_table_edit();
                let t = doc.table.as_mut().unwrap();
                let (first, shown) = t.vertical_extent(l.view.height, freeze);
                t.top = (first + target).min(t.rows() - shown);
                t.current.row = t.top;
                t.anchor = None;
                doc.cursor = t.text_position(&doc.buffer);
            }
        }
        true
    }
}
