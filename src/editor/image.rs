use super::{Editor, Effect};
use crate::input::{Button, Key, Nav};

impl Editor {
    pub(super) fn image_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let l = self.layout();
        let img = self.doc_mut().image.as_mut()?;
        let (w, h) = (l.view.width, l.view.height);
        let g = img.geometry(w, h);
        img.x = g.left;
        img.y = g.top;
        match key {
            Key::Char('w' | 'W') => img.fit(1),
            Key::Char('0' | 'f' | 'F') => img.fit(0),
            Key::Char('1') => img.fit(2),
            Key::Char('+' | '=') => img.fit(match img.zoom {
                0..=2 => 3,
                z => z + 1,
            }),
            Key::Char('-' | '_') => img.fit(match img.zoom {
                1..=3 => 0,
                z => z - 1,
            }),
            Key::Nav(Nav::Home, _) => {
                img.x = 0;
                img.y = 0;
            }
            Key::Nav(Nav::End, _) => img.y = g.height,
            Key::Nav(Nav::Down, _) => img.y += 1,
            Key::Nav(Nav::Up, _) => img.y = img.y.saturating_sub(1),
            Key::Nav(Nav::Right, _) => img.x += 2,
            Key::Nav(Nav::Left, _) => img.x = img.x.saturating_sub(2),
            Key::Nav(Nav::PageDown, m) if !m.ctrl => img.y += h,
            Key::Nav(Nav::PageUp, m) if !m.ctrl => img.y = img.y.saturating_sub(h),
            Key::Mouse(m) if m.y == 0 || m.x < l.sidebar => return None,
            Key::Mouse(m) if m.button == Button::WheelUp => img.y = img.y.saturating_sub(3),
            Key::Mouse(m) if m.button == Button::WheelDown => img.y += 3,
            Key::Mouse(_) => return Some(vec![]),
            Key::Char(_)
            | Key::Alt('t' | 'T' | 'z' | 'Z')
            | Key::Function(3, _)
            | Key::Ctrl('f' | 'r' | 'g' | 'a' | 'v' | 'c' | 's' | 'x')
            | Key::CtrlShift('s')
            | Key::Nav(Nav::Insert | Nav::Delete, _)
            | Key::Paste(_)
            | Key::Truncated(_) => {
                self.status =
                    "Read-only image   W fit width   0 fit   1 actual   +/- zoom   Arrows pan"
                        .into();
                return Some(vec![]);
            }
            _ => return None,
        }
        let g = img.geometry(w, h);
        img.x = g.left;
        img.y = g.top;
        self.status.clear();
        Some(vec![])
    }
}
