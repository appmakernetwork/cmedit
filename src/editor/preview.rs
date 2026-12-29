use super::{Editor, Effect};
use crate::{
    folder::{
        Action,
        preview::{Look, body},
    },
    input::{Button, Key, Nav},
};

impl Editor {
    pub(super) fn dismiss_folder_panels(&mut self) {
        if let Some(f) = self.doc_mut().folder.as_mut() {
            f.look = None;
            f.end_name();
            f.park_search();
            f.pending_dir = None;
        }
    }
    /// Escape peels off just the panel. Menu shortcuts can temporarily
    /// cover it. Unhandled grid commands dismiss it and are dispatched once.
    pub(super) fn preview_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let layout = self.layout();
        let grid = self.grid()?;
        let f = self.docs[self.active].folder.as_mut()?;
        f.look.as_ref()?;
        if let Key::Char(c) = key
            && *c != '/'
            && !c.is_control()
            && (*c != ' ' || !f.typeahead.is_empty())
        {
            f.type_name(*c, grid);
            if let Some(file) = f.active()
                && let Some(tree) = self.explorer.panel.as_mut()
            {
                tree.reveal(&file.path)
            }
            return Some(vec![]);
        }
        if !f.typeahead.is_empty() {
            f.typeahead.clear();
            if *key == Key::Esc {
                return Some(vec![]);
            }
        }
        let mut open = false;
        let mut close = false;
        let step = match key {
            Key::Esc | Key::Char(' ') => {
                close = true;
                None
            }
            Key::Enter => {
                open = true;
                None
            }
            Key::Nav(n, m) if !m.alt && !m.ctrl && !m.shift => match n {
                Nav::Left | Nav::Up => Some(f.selected.saturating_sub(1)),
                Nav::Right | Nav::Down => Some(f.selected + 1),
                Nav::Home => Some(0),
                Nav::End => Some(f.entries.len()),
                Nav::PageDown | Nav::PageUp => {
                    f.turn_preview(if *n == Nav::PageDown { 1 } else { -1 });
                    None
                }
                _ => {
                    f.look = None;
                    return None;
                }
            },
            Key::Mouse(m) if !m.pressed || m.drag || m.button == Button::None => None,
            Key::Mouse(m) if m.y == 0 || m.y + 1 == self.rows => return Some(self.mouse(*m)),
            Key::Mouse(m) if m.button == Button::WheelUp => Some(f.selected.saturating_sub(1)),
            Key::Mouse(m) if m.button == Button::WheelDown => Some(f.selected + 1),
            Key::Mouse(m) => {
                let b = body(layout);
                close = m.button == Button::Right
                    || m.x < layout.left
                    || m.x >= layout.left + layout.view.width
                    || m.y < b.y - 1
                    || m.y > b.y + b.h
                    || m.y == b.y - 1 && m.x + 4 >= layout.left + layout.view.width;
                open = !close && m.button == Button::Left && m.clicks >= 2;
                None
            }
            Key::Function(10, m) if !m.shift => return None,
            Key::Alt(c)
                if !matches!(c, 's' | 'S')
                    && crate::menu::ACCELS.contains(c.to_ascii_lowercase()) =>
            {
                return None;
            }
            _ => {
                f.look = None;
                return None;
            }
        };
        if close || open {
            f.look = None;
            if open {
                f.clear_marks();
                return Some(self.folder_action(Action::Open));
            }
        }
        if let Some(i) = step {
            let i = i.min(f.entries.len().saturating_sub(1));
            if i != f.selected {
                f.select(i, false, false);
                f.ensure(grid);
                f.look = Some(Look::default());
                if let Some(node) = f.active()
                    && let Some(tree) = self.explorer.panel.as_mut()
                {
                    tree.reveal(&node.path)
                }
            }
        }
        Some(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::{
        Entry, Visit,
        preview::{Preview, Request, shown},
    };
    use std::sync::Arc;
    #[test]
    fn page_replies_follow_the_session_target_and_dimensions() {
        let mut e = Editor::new(40, 120, Default::default());
        e.folder_ready(
            "/proj".into(),
            vec![
                Entry::new("/proj/a.pdf".into(), false, 30, 0),
                Entry::new("/proj/b.txt".into(), false, 5, 0),
            ],
            Visit::Open,
        );
        let nav = |n| Key::Nav(n, Default::default());
        e.update(Key::Char(' '));
        let first = Request::current(&e).unwrap();
        e.update(nav(Nav::Right));
        let pdf = Request::current(&e).unwrap();
        assert!(!first.publish(&mut e, Default::default()));
        assert!(pdf.publish(
            &mut e,
            Arc::new(Preview {
                pages: 2,
                ..Default::default()
            })
        ));
        assert_eq!(shown(&e).unwrap().pages, 2);
        e.update(nav(Nav::PageDown));
        assert!(shown(&e).is_none());
        let second = Request::current(&e).unwrap();
        assert_eq!(second.page, 1);
        e.update(nav(Nav::PageDown));
        assert_eq!(Request::current(&e), Some(second));
        e.resize(30, 90);
        assert!(!second.publish(&mut e, Default::default()));
        e.update(nav(Nav::Right));
        assert_eq!(Request::current(&e).unwrap().page, 0);
        e.update(Key::Esc);
        assert!(Request::current(&e).is_none());
        e.update(Key::Char(' '));
        assert_ne!(Request::current(&e).unwrap().session, first.session);
        e.update(Key::Ctrl('n'));
        e.switch(1);
        assert!(Request::current(&e).is_none());
    }
}
