//! Folder-name edits are modal within the folder only. The UI owns the
//! proposed name until an explicit commit. A driver refusal keeps it intact.
use super::{Editor, Effect};
use crate::{
    browser::Operation,
    folder::naming::Naming,
    input::{Button, Key},
};

impl Editor {
    pub(crate) fn naming(&self) -> Option<&Naming> {
        self.doc().folder.as_ref()?.naming.as_ref()
    }
    pub(super) fn name_key(&mut self, key: &Key) -> Vec<Effect> {
        let Some(grid) = self.grid() else {
            return vec![];
        };
        let f = self.docs[self.active].folder.as_mut().unwrap();
        let rect = f.name_rect(grid);
        let field = f.naming.as_mut().unwrap();
        if field.busy {
            return vec![];
        }
        match key {
            Key::Function(10, m) if !m.shift => {
                self.open_menu(0, false);
                return vec![];
            }
            Key::Mouse(m) if !m.pressed || m.button == Button::None => return vec![],
            Key::Mouse(m) if m.y == 0 || m.y + 1 == self.rows => return self.mouse(*m),
            Key::Mouse(m) if matches!(m.button, Button::WheelUp | Button::WheelDown) => {
                let max = f
                    .entries
                    .len()
                    .div_ceil(grid.cols)
                    .saturating_sub(grid.rows);
                f.top = if m.button == Button::WheelUp {
                    f.top.saturating_sub(1)
                } else {
                    (f.top + 1).min(max)
                };
                return vec![];
            }
            Key::Mouse(m) if !matches!(m.button, Button::Left | Button::Right) => return vec![],
            Key::Mouse(m) => {
                if let Some(r) = rect
                    && r.contains(m.x, m.y)
                {
                    if m.clicks >= 2 && !m.drag {
                        field.edit(&Key::Ctrl('a'))
                    } else {
                        field.click(m.x - r.x, r.w, m.mods.shift || m.drag);
                    }
                    return vec![];
                }
                if m.drag {
                    return vec![];
                }
            }
            Key::Ctrl('c' | 'x') => {
                if !field.selected().is_empty() {
                    self.clipboard = field.selected().to_owned();
                    field.edit(key);
                    return vec![Effect::Copy];
                }
                return vec![];
            }
            Key::Ctrl('v') => return vec![Effect::Paste],
            Key::Esc => {
                f.end_name();
                f.ensure(grid);
                self.status.clear();
                return vec![];
            }
            Key::Enter | Key::ModEnter | Key::Tab | Key::BackTab => {}
            _ => {
                field.edit(key);
                f.ensure(grid);
                return vec![];
            }
        }
        if field.unchanged() {
            f.end_name();
            self.status.clear();
            return vec![];
        }
        if let Err(msg) = field.valid() {
            field.note = msg.into();
            return vec![];
        }
        if self.file_work {
            field.note = "A file operation is already running".into();
            return vec![];
        }
        let path = f.dir.join(&field.text);
        let op = if field.creating() {
            Operation::New(path, field.folder)
        } else {
            Operation::Rename(field.path.clone(), path)
        };
        field.note.clear();
        field.busy = true;
        vec![Effect::FileOp(op)]
    }
    /// Called after the filesystem worker has closed all handles.
    pub(crate) fn name_finished(&mut self, failure: Option<&str>, gone: bool) {
        let Some(f) = self.doc_mut().folder.as_mut() else {
            return;
        };
        if let Some(msg) = failure
            && !gone
            && let Some(edit) = f.naming.as_mut()
        {
            edit.note = msg.to_owned();
            edit.busy = false
        } else {
            f.end_name();
            self.ensure_visible();
        }
    }
}
