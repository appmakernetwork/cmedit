use super::{Editor, Effect};
use crate::{
    buffer::Pos,
    input::{Button, Key, Nav},
};

impl Editor {
    pub(super) fn pager_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use Nav::*;
        let l = self.layout();
        let v = l.view;
        let h = v.height;
        let d = self.doc_mut();
        let p = d.pager.as_ref()?;
        let here = d.cursor.line;
        let mut select = false;
        let dest = match key {
            Key::Ctrl(
                's' | 'f' | 'r' | 'v' | 'x' | 'a' | 'd' | 'z' | 'y' | '/' | '_' | 'j' | 'k' | 'h'
                | ' ',
            )
            | Key::CtrlShift('s' | 'k')
            | Key::Enter
            | Key::Paste(_)
            | Key::Backspace
            | Key::Nav(Insert | Delete, _) => {
                self.status = "Paged view is read-only".into();
                return Some(vec![]);
            }
            Key::Function(3, _) => return Some(vec![]),
            Key::Ctrl('c') => {
                if let Some(text) = d.anchor.and_then(|a| p.selected(a, d.cursor)) {
                    self.clipboard = text;
                    self.status = "Copied".into();
                    return Some(vec![Effect::Copy]);
                }
                self.status = "Select up to 128 lines within the loaded window".into();
                return Some(vec![]);
            }
            Key::Nav(n @ (Up | Down | PageUp | PageDown), m)
                if !m.ctrl || !matches!(n, PageUp | PageDown) =>
            {
                select = m.shift;
                let step = if matches!(n, Down | Up) { 1 } else { h };
                if matches!(n, Up | PageUp) {
                    here.saturating_sub(step)
                } else {
                    here + step
                }
            }
            Key::Nav(Home, m) if m.ctrl => 0,
            Key::Nav(End, m) if m.ctrl => p.total - 1,
            Key::Nav(Home, _) => {
                d.left = 0;
                here
            }
            Key::Nav(Left, _) => {
                d.left = d.left.saturating_sub(8);
                here
            }
            Key::Nav(Right, _) => {
                d.left = (d.left + 8).min(131072);
                here
            }
            Key::Char(' ' | ']') => here + h,
            Key::Char('[') => here.saturating_sub(h),
            Key::Char(_) | Key::Alt('j' | 'z' | 's') => {
                self.status = "Paged view is read-only".into();
                return Some(vec![]);
            }
            Key::Esc => here,
            Key::Mouse(m) if m.y == 0 => return None,
            Key::Mouse(m) if m.pressed => match m.button {
                Button::WheelUp => here.saturating_sub(3),
                Button::WheelDown => here + 3,
                Button::Left if l.vbar && m.x + 1 == l.cols => {
                    m.y.saturating_sub(l.top).min(h) * p.total / h
                }
                Button::Left if (l.top..l.top + h).contains(&m.y) => {
                    select = m.drag || m.mods.shift;
                    d.top.line + m.y - l.top
                }
                _ => return Some(vec![]),
            },
            Key::Mouse(_) => return Some(vec![]),
            _ => return None,
        };
        d.anchor = if select {
            Some(d.anchor.unwrap_or(d.cursor))
        } else {
            None
        };
        d.cursor = Pos::start(dest.min(p.total - 1));
        self.ensure_visible();
        self.status.clear();
        Some(vec![])
    }
}
