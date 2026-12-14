use super::Editor;
use crate::{
    caps::Protocol,
    input::{Button, Key},
};
impl Editor {
    /// Chrome, text strips and input mapping all use the same geometry.
    pub fn can_graphics(&self) -> bool {
        let Some((Protocol::Kitty, w, h)) = self.caps.pixels() else {
            return false;
        };
        if self.caps.windowed() {
            return self.rows >= 4 && self.cols >= 8;
        }
        self.rows >= 4
            && self.cols >= 8
            && self.rows <= 240
            && self.cols <= 512
            && (4..=32).contains(&w)
            && (8..=64).contains(&h)
            // Rows are uploaded separately. Allow a 4K desktop without
            // relaxing the limits for a single decoded document or image.
            && self.cols * self.rows * w * h <= 8_388_608
    }
    pub fn graphics(&self) -> bool {
        self.config.graphics && self.can_graphics()
    }
    pub fn strip_metrics(&self) -> Option<(usize, usize, usize, usize)> {
        if !self.graphics() {
            return None;
        }
        let d = self.doc();
        if d.table.is_some()
            || d.folder.is_some()
            || d.reader.is_some()
            || d.image.is_some()
            || d.showing_vector()
            || d.pager.is_some()
            || self.panel.visible
            || self.terminal.activity.is_some()
        {
            return None;
        }
        let (cw, ch) = self.caps.cell_size()?;
        let zoom = self.text_zoom.clamp(100, 200);
        Some((cw, ch, (cw * zoom + 50) / 100, (ch * zoom + 50) / 100))
    }
    pub(super) fn graphics_key(&mut self, key: &mut Key) -> bool {
        let Some((cw, ch, tw, th)) = self.strip_metrics() else {
            return false;
        };
        let l = self.layout();
        let zoom = match key {
            Key::Ctrl('=' | '+') => Some(15),
            Key::Ctrl('-') => Some(-15),
            Key::Ctrl('0') => Some(0),
            Key::Mouse(m)
                if m.mods.ctrl && matches!(m.button, Button::WheelUp | Button::WheelDown) =>
            {
                Some(if m.button == Button::WheelUp { 15 } else { -15 })
            }
            _ => None,
        };
        if let Some(delta) = zoom {
            self.text_zoom = if delta == 0 {
                100
            } else {
                self.text_zoom.saturating_add_signed(delta).clamp(100, 200)
            };
            for d in &mut self.docs {
                d.scroll_px = 0;
                d.top.segment = 0
            }
            self.ensure_visible();
            return true;
        }
        if self.prose_view().is_some() {
            return self.prose_key(key);
        }
        if let Key::Mouse(m) = key {
            let bottom = l.terminal_top.saturating_sub(usize::from(l.hbar));
            if m.y >= l.top && m.y < bottom && m.x >= l.sidebar {
                let lines = self.doc().buffer.lines();
                if matches!(m.button, Button::WheelUp | Button::WheelDown)
                    && !m.mods.shift
                    && !l.view.wrap
                    && lines > l.view.height
                {
                    let d = self.doc_mut();
                    let amount = if m.button == Button::WheelDown { 1 } else { -1 };
                    let current = d.top.line as isize * th as isize + d.scroll_px as isize;
                    let next = (current + amount * (th as isize / 2))
                        .clamp(0, ((lines - l.view.height) * th) as isize)
                        as usize;
                    d.scroll((next / th) as isize - d.top.line as isize, l.view);
                    d.scroll_px = next % th;
                    return true;
                }
                let (x, y) = self
                    .raw_pixel
                    .unwrap_or((m.x * cw + cw / 2, m.y * ch + ch / 2));
                if m.x >= l.left && m.x < l.cols - usize::from(l.vbar) {
                    m.x = l.left + (x - l.left * cw) / tw
                }
                m.y = l.top + ((y - l.top * ch + self.doc().scroll_px) / th).min(l.view.height - 1)
            } else if m.y == bottom && l.hbar {
                m.y = l.top + l.view.height
            }
        } else if self.doc().scroll_px != 0 {
            self.doc_mut().scroll_px = 0
        }
        false
    }
}
