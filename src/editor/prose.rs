//! Connect the measured text viewport to ordinary editor movement, selection,
//! scrolling and zoom. No syntax characters are removed from the document.
use super::{Editor, mouse::Drag};
use crate::{
    buffer::Pos,
    document::Row,
    input::{Button, Key, Mouse, Nav},
    prose::{Metrics, Options, Position, View, markdown},
};

impl Editor {
    pub fn can_prose(&self) -> bool {
        let d = self.doc();
        self.can_graphics()
            && d.folder.is_none()
            && d.reader.is_none()
            && !d.showing_vector()
            && d.table.is_none()
            && d.image.is_none()
            && d.pager.is_none()
            && !self.panel.visible
            && self.terminal.activity.is_none()
    }
    pub fn prose_view(&self) -> Option<View<'_>> {
        if !self.config.prose || self.loading.is_some() {
            return None;
        }
        let (cw, ch, tw, th) = self.strip_metrics()?;
        let l = self.layout();
        let d = self.doc();
        let width = l.cols.saturating_sub(l.sidebar + usize::from(l.vbar)) * cw;
        let height = l.terminal_top.saturating_sub(l.top + usize::from(l.hbar)) * ch;
        let view = View {
            buffer: &d.buffer,
            faces: &self.faces,
            cache: &self.prose_cache,
            metrics: Metrics::new(tw, th.min(96), l.gutter, width),
            height,
            left: l.sidebar * cw,
            y: l.top * ch,
            top: d.top.line,
            cursor: d.cursor,
            scroll: d.scroll_px,
            pan: d.left,
            options: Options {
                markdown: markdown::markdown(d.syntax_path()),
                code: false,
                hide: self.config.prose_preview,
                wrap: l.view.wrap,
                tab: l.view.tab,
            },
        };
        (width * view.metrics.line_height(crate::prose::Kind::H1) <= 8192 * 256 && view.supported())
            .then_some(view)
    }
    pub fn scroll_text_pixels(&mut self, delta: isize) {
        let Some(view) = self.prose_view() else {
            return;
        };
        self.set_prose_position(view.scroll_by(delta), true);
    }
    pub(super) fn set_prose_position(&mut self, p: Position, clamp: bool) {
        let cursor = if clamp {
            self.prose_view().map(|v| v.clamped_cursor(p))
        } else {
            None
        };
        let d = self.doc_mut();
        d.top = Row {
            line: p.top,
            segment: 0,
        };
        d.scroll_px = p.scroll;
        d.left = p.pan;
        if let Some(c) = cursor {
            d.cursor = c;
        }
    }
    pub(super) fn prose_point(&self, m: Mouse) -> Option<Pos> {
        let v = self.prose_view()?;
        let (cw, ch) = self.caps.cell_size()?;
        let (x, y) = self
            .raw_pixel
            .unwrap_or((m.x * cw + cw / 2, m.y * ch + ch / 2));
        Some(v.hit(x, y))
    }
    pub(super) fn prose_key(&mut self, key: &mut Key) -> bool {
        let Some(view) = self.prose_view() else {
            return false;
        };
        if let Key::Nav(nav @ (Nav::Up | Nav::Down | Nav::PageUp | Nav::PageDown), mods) = key
            && !mods.alt
        {
            let forward = matches!(nav, Nav::Down | Nav::PageDown);
            let page = matches!(nav, Nav::PageDown | Nav::PageUp);
            if mods.ctrl {
                let n = if page {
                    view.height
                } else {
                    view.metrics.height
                } as isize;
                self.scroll_text_pixels(if forward { n } else { -n });
            } else {
                let (p, x) = view.step(forward, page, self.prose_column);
                self.prose_column = Some(x);
                let viewport = self.layout().view;
                self.doc_mut().move_to(p, mods.shift);
                self.doc_mut().update_desired(viewport);
                self.ensure_visible();
            }
            self.status.clear();
            return true;
        }
        let Key::Mouse(m) = key else {
            return false;
        };
        let (cw, ch) = self.caps.cell_size().unwrap();
        let layout = self.layout();
        let bottom = layout.terminal_top.saturating_sub(usize::from(layout.hbar));
        let cells = bottom.saturating_sub(layout.top);
        let inside = (layout.top..bottom).contains(&m.y);
        if m.pressed
            && m.button == Button::Left
            && layout.vbar
            && (m.drag && matches!(self.drag, Drag::Vertical(_))
                || !m.drag && m.x + 1 == layout.cols && inside)
        {
            let track = view.track(cells);
            let rel = m.y.saturating_sub(layout.top);
            let grab = match self.drag {
                Drag::Vertical(g) if m.drag => g,
                _ if (track.start..track.start + track.length).contains(&rel) => rel - track.start,
                _ => track.length / 2,
            };
            let (top, scroll) = track.locate(rel.saturating_sub(grab));
            let p = Position {
                top,
                scroll,
                pan: view.pan,
            };
            self.drag = Drag::Vertical(grab);
            self.set_prose_position(p, true);
            return true;
        }
        if m.y == bottom && layout.hbar && !m.drag
            || m.drag && matches!(self.drag, Drag::Horizontal(..))
        {
            return false;
        }
        if inside
            && m.x >= layout.sidebar
            && !m.mods.shift
            && matches!(m.button, Button::WheelUp | Button::WheelDown)
        {
            let amount = (view.metrics.height / 2).max(1) as isize;
            self.scroll_text_pixels(if m.button == Button::WheelUp {
                -amount
            } else {
                amount
            });
            return true;
        }
        let (x, y) = self
            .raw_pixel
            .unwrap_or((m.x * cw + cw / 2, m.y * ch + ch / 2));
        let left = view.left + view.metrics.gutter;
        let cell = view.metrics.cell;
        if m.drag && matches!(self.drag, Drag::Text(_)) && !inside {
            let h = view.metrics.height as isize;
            self.scroll_text_pixels(if m.y < layout.top { -h } else { h });
        }
        if inside || m.drag && matches!(self.drag, Drag::Text(_)) {
            self.raw_pixel = Some((x, y));
            // Ordinary mouse dispatch still handles the cell-based chrome,
            // line-number gutter and multi-click selection.
            m.y = m.y.clamp(layout.top, layout.top + layout.view.height - 1);
            if m.x >= layout.sidebar && m.x < layout.cols - usize::from(layout.vbar) {
                m.x = if x < left {
                    layout.left.saturating_sub(1)
                } else {
                    layout.left + ((x - left) / cell).min(layout.view.width - 1)
                };
            }
        }
        false
    }
}
