use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Field, Kind},
    input::{Button, Key, Nav},
    search_panel::Row,
};

impl Editor {
    fn show_search(&mut self, replace: bool) {
        let seed = if !self.panel.visible {
            self.doc().selection().and_then(|(a, b)| {
                (a.line == b.line && b.col - a.col <= 8192)
                    .then(|| self.doc().buffer.range(a, b).into_owned())
            })
        } else {
            None
        };
        let p = &mut self.panel;
        if let Some(term) = seed {
            p.fields[0] = Field::new("", &term)
        }
        p.focus = usize::from(replace && !p.fields[0].text.is_empty());
        p.replace = replace;
        p.selected = None;
        p.fields[p.focus].pristine = true;
        p.visible = true;
        p.note.clear();
        self.explorer.focused = false;
    }

    fn run_search(&mut self) -> Vec<Effect> {
        let p = &mut self.panel;
        p.note.clear();
        p.files.clear();
        p.rows.clear();
        p.total = 0;
        p.last = None;
        p.top = 0;
        p.selected = None;
        p.truncated = false;
        let query = p.query(&self.root);
        p.snapshot = Some(query.clone());
        p.running = true;
        vec![Effect::Search(query)]
    }

    pub(super) fn stage(&mut self, which: Option<usize>, confirmed: bool) -> Vec<Effect> {
        let p = &mut self.panel;
        if !p.fresh(&self.root) || p.files.is_empty() {
            p.note = "Finish a fresh search before replacing".into();
            return vec![];
        }
        if which.is_none() && p.files.len() > 50 {
            p.note = "Narrow the search to 50 files or fewer to stage replacements".into();
            return vec![];
        }
        if !confirmed && which.is_none() && p.total > 10 {
            self.dialog = Some(Dialog::new(
                Kind::ReplaceFiles,
                "Replace in Files",
                &format!("Stage {} replacements in {} files?", p.total, p.files.len()),
                &["Replace All", "Cancel"],
            ));
            return vec![];
        }
        p.running = true;
        p.note = "Preparing replacements…".into();
        vec![Effect::Stage(which)]
    }

    fn open_hit(&mut self, i: usize) -> Vec<Effect> {
        let p = &mut self.panel;
        let Some(&row) = p.rows.get(i) else {
            return vec![];
        };
        match row {
            Row::File(f) => {
                p.files[f].collapsed = !p.files[f].collapsed;
                p.rebuild();
                vec![]
            }
            Row::Line(f, k) => {
                p.last = Some(i);
                p.selected = Some(i);
                p.visible = false;
                let file = &p.files[f];
                let hit = &file.hits[k];
                vec![Effect::Jump(file.path.clone(), hit.pos, hit.len)]
            }
        }
    }
    pub(super) fn workspace_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        match key {
            Key::Function(4, _) | Key::CtrlShift('f') => {
                self.show_search(false);
                return Some(vec![]);
            }
            Key::Function(6, _) | Key::CtrlShift('h') => {
                self.show_search(true);
                return Some(vec![]);
            }
            Key::Function(7, _) => {
                self.panel.visible = true;
                self.explorer.focused = false;
                self.panel.scroll(self.panel.height(self.rows));
                return Some(vec![]);
            }
            Key::Function(11, m) => {
                if let Some(j) = self.panel.next_hit(m.shift) {
                    return Some(self.open_hit(j));
                }
                self.status = "No workspace results".into();
                return Some(vec![]);
            }
            _ if !self.panel.visible => return None,
            Key::Ctrl('p' | 's' | 'q' | 'b')
            | Key::CtrlShift('p')
            | Key::Function(1 | 10, _)
            | Key::CtrlTab => return None,
            Key::Mouse(m) if m.y == 0 => return None,
            _ => {}
        }
        let left = self.sidebar();
        let p = &mut self.panel;
        let h = p.height(self.rows);
        let fields = if p.replace {
            &[0, 1, 2, 3][..]
        } else {
            &[0, 2, 3][..]
        };
        let last = p.rows.len().saturating_sub(1);
        match key {
            Key::Esc => {
                p.visible = false;
                self.status.clear();
                return Some(vec![]);
            }
            Key::Alt('c' | 'w' | 'x') => {
                match key {
                    Key::Alt('c') => p.case = !p.case,
                    Key::Alt('w') => p.word = !p.word,
                    _ => p.regex = !p.regex,
                }
                return Some(self.run_search());
            }
            Key::Alt('h') => {
                p.replace = !p.replace;
                p.focus = 0;
                p.selected = None
            }
            Key::Alt('r') if p.replace => return Some(self.stage(None, false)),
            Key::Alt(_) => return None,
            Key::ModEnter if p.replace => {
                let file = p.selected.and_then(|i| p.rows.get(i)).map(|row| match row {
                    Row::Line(f, _) | Row::File(f) => *f,
                });
                return Some(self.stage(file, false));
            }
            Key::Enter => {
                if let Some(i) = p.selected {
                    return Some(self.open_hit(i));
                }
                return Some(self.run_search());
            }
            Key::Nav(Nav::Up | Nav::PageUp, _) => {
                let step = if matches!(key, Key::Nav(Nav::Up, _)) {
                    1
                } else {
                    h
                };
                if let Some(i) = p.selected {
                    p.selected = if i == 0 {
                        None
                    } else {
                        Some(i.saturating_sub(step))
                    };
                } else {
                    p.focus = fields[fields
                        .iter()
                        .position(|&i| i == p.focus)
                        .unwrap_or(0)
                        .saturating_sub(1)]
                }
            }
            Key::Nav(Nav::Down | Nav::PageDown, _) => {
                let step = if matches!(key, Key::Nav(Nav::Down, _)) {
                    1
                } else {
                    h
                };
                if !p.rows.is_empty() {
                    p.selected = Some(p.selected.map_or(0, |i| (i + step).min(last)))
                }
            }
            Key::Tab | Key::BackTab => {
                let i = fields.iter().position(|&i| i == p.focus).unwrap_or(0);
                p.selected = None;
                p.focus = fields[(i + if *key == Key::Tab {
                    1
                } else {
                    fields.len() - 1
                }) % fields.len()];
            }
            Key::Mouse(m) if m.pressed && !m.drag => {
                if m.button == Button::WheelDown {
                    p.top = (p.top + 3).min(p.rows.len().saturating_sub(h));
                    return Some(vec![]);
                }
                if m.button == Button::WheelUp {
                    p.top = p.top.saturating_sub(3);
                    return Some(vec![]);
                }
                if m.y >= 2 && m.y < 2 + fields.len() {
                    p.selected = None;
                    p.focus = fields[m.y - 2];
                    if p.focus == 1 && m.x >= self.cols.saturating_sub(16) {
                        return Some(self.stage(None, false));
                    }
                    p.fields[p.focus].set_position(0, m.x.saturating_sub(left + 9));
                } else if m.y > p.header() {
                    let i = p.top + m.y - p.header() - 1;
                    return Some(self.open_hit(i));
                }
            }
            Key::Nav(n, _) if p.selected.is_some() => {
                let i = p.selected.unwrap();
                let f = match p.rows[i] {
                    Row::File(f) | Row::Line(f, _) => f,
                };
                match n {
                    Nav::Home => p.selected = Some(0),
                    Nav::End => p.selected = Some(last),
                    Nav::Left | Nav::Right => {
                        p.files[f].collapsed = *n == Nav::Left;
                        p.rebuild();
                        p.selected = p.rows.iter().position(|&row| row == Row::File(f));
                    }
                    Nav::Delete => {
                        p.files.remove(f);
                        p.rebuild()
                    }
                    _ => {}
                }
            }
            Key::Ctrl('v') => return Some(vec![Effect::Paste]),
            _ if p.selected.is_none() => {
                let field = &mut p.fields[p.focus];
                let old = field.text.clone();
                let did = field.edit(key);
                if field.text.len() > 8192 {
                    field.text = old;
                    field.cursor = field.text.chars().count();
                } else if did {
                    p.note.clear()
                }
            }
            _ => {}
        }
        p.scroll(h);
        Some(vec![])
    }
}
