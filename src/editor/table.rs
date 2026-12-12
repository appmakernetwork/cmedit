use super::{Editor, Effect, Layout};
use crate::{
    csv::{Cell, Editing, Structure, Table, column_name},
    dialog::Field,
    document::Document,
    input::{Button, Key, Mouse, Nav},
};

impl Editor {
    pub(super) fn table_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use crate::input::Nav as N;
        use Key::*;
        let l = self.layout();
        let freeze = self.config.freeze;
        // Delegate true global shortcuts only. Never fall through to text
        // editing with a live table and an invisible text cursor.
        match key {
            Ctrl('n' | 'o' | 'w' | 's' | 'p' | 'q' | 'b' | 'g' | 'l' | 'f' | 'r' | ',')
            | CtrlShift('s' | 'p' | 'f' | 'h')
            | CtrlTab
            | Function(1 | 3 | 4 | 6 | 7 | 10 | 11, _) => return None,
            Alt(c) if !matches!(c, 's' | 'S' | '\x7f' | 'l' | 'L' | 'z' | 'Z') => return None,
            Nav(N::PageUp | N::PageDown, m) if m.ctrl => return None,
            Mouse(m) if m.y == 0 || m.y + 2 >= l.rows => {
                if m.y == 0 {
                    return None;
                }
                return Some(vec![]);
            }
            _ => {}
        }
        self.status.clear();
        if matches!(key, Ctrl('z' | 'y') | Esc) {
            let d = self.doc_mut();
            if matches!(key, Esc) {
                let t = d.table.as_mut().unwrap();
                t.anchor = None;
                if t.edit.take().is_some_and(|x| x.changed) {
                    d.cancel_checkpoint()
                }
            } else if !d.readonly {
                d.undo(matches!(key, Ctrl('y')));
            }
            self.ensure_visible();
            return Some(vec![]);
        }
        let doc = &mut self.docs[self.active];
        let mut table = doc.table.take().unwrap();
        let t = &mut table;
        let mut eff = Vec::new();
        let mut structure = None;
        let mut paste = None;
        let mut allow_follow = true;
        let handled = if t.edit.is_some() && !matches!(key, Mouse(_)) {
            match edit_key(t, doc, key) {
                Ok(handled) => handled,
                Err(msg) => {
                    self.status = msg.into();
                    true
                }
            }
        } else {
            false
        };
        if !handled {
            match key {
                Ctrl('c' | 'x') if *key == Ctrl('c') || !doc.readonly => {
                    self.clipboard = t.copy(&doc.buffer);
                    eff.push(Effect::Copy);
                    self.status = "Copied".into();
                    if *key == Ctrl('x') {
                        paste = Some("")
                    }
                }
                Ctrl('a') => {
                    t.anchor = Some(Cell::default());
                    t.current = Cell::new(t.rows() - 1, t.cols() - 1);
                }
                Nav(n, m) if !m.alt && !matches!(n, N::Insert | N::Delete) => {
                    t.navigate(*n, m.shift, m.ctrl, l.view.height.saturating_sub(2).max(1));
                }
                Tab | BackTab => t.tab(*key == BackTab),
                Mouse(m) => allow_follow = mouse(t, doc, *m, l, freeze),
                _ if doc.readonly => self.status = "File is read-only".into(),
                Ctrl('v') => eff.push(Effect::Paste),
                Paste(s) | Truncated(s) => paste = Some(s.as_str()),
                Nav(N::Delete, m) if m.ctrl => structure = Some(Structure::DeleteRow),
                Nav(N::Delete, _) | Backspace => paste = Some(""),
                Nav(N::Up | N::Down, m) if m.alt => {
                    structure = Some(Structure::Row(matches!(key, Nav(N::Down, _))))
                }
                Nav(N::Left | N::Right, m) if m.alt && m.shift => {
                    structure = Some(Structure::Col(matches!(key, Nav(N::Right, _))))
                }
                Alt('\x7f') => structure = Some(Structure::DeleteCol),
                Alt('s' | 'S') => {
                    doc.table_checkpoint(t.current, false);
                    self.status = match t.sort(&mut doc.buffer, freeze) {
                        Ok(desc) => format!(
                            "Sorted by {} {}",
                            column_name(t.current.col),
                            if desc { "descending" } else { "ascending" }
                        ),
                        Err(msg) => msg.into(),
                    }
                }
                Enter | ModEnter | Function(2, _) => begin(t, doc, false),
                Char(_) => {
                    begin(t, doc, true);
                    if let Err(msg) = edit_key(t, doc, key) {
                        self.status = msg.into()
                    }
                }
                _ => {}
            }
        }
        if let Some(op) = structure {
            doc.structural_checkpoint(t.current, op, t.rows());
            if let Err(msg) = t.structure(&mut doc.buffer, op) {
                self.status = msg.into()
            }
        }
        if let Some(value) = paste {
            let (a, b) = t.rect();
            if a == b && !value.contains([t.sep, '\n', '\r']) {
                doc.table_checkpoint(a, true)
            } else {
                doc.table_checkpoint(t.current, false)
            }
            if let Err(msg) = t.paste(&mut doc.buffer, value) {
                self.status = msg.into()
            } else if !value.is_empty() {
                self.status = "Pasted".into()
            }
        }
        if allow_follow {
            t.ensure_visible(l.view.width, l.view.height, freeze)
        }
        doc.cursor = t.text_position(&doc.buffer);
        doc.table = Some(table);
        Some(eff)
    }
}

fn begin(t: &mut Table, d: &Document, fresh: bool) {
    let text = if fresh {
        String::new()
    } else {
        t.value(&d.buffer, t.current)
    };
    let mut field = Field::new("", &text);
    field.pristine = false;
    t.edit = Some(Editing {
        field,
        changed: false,
    });
    t.anchor = None;
}

fn edit_key(t: &mut Table, d: &mut Document, key: &Key) -> Result<bool, &'static str> {
    let edit = t.edit.as_mut().unwrap();
    match key {
        Key::Enter => {
            t.edit = None;
            t.navigate(Nav::Down, false, false, 1);
            return Ok(true);
        }
        Key::Tab | Key::BackTab => {
            t.edit = None;
            t.tab(*key == Key::BackTab);
            return Ok(true);
        }
        _ => {}
    }
    let before = edit.field.clone();
    if !edit.field.edit(key) {
        if let Key::Nav(n @ (Nav::Up | Nav::Down), _) = key {
            t.edit = None;
            t.navigate(*n, false, false, 1);
            return Ok(true);
        }
        return Ok(false);
    }
    if before.text != edit.field.text {
        if !edit.changed {
            d.table_checkpoint(t.current, true);
            edit.changed = true;
        } else {
            d.revision += 1
        }
        let text = edit.field.text.clone();
        if let Err(msg) = t.set(&mut d.buffer, t.current, &text) {
            t.edit.as_mut().unwrap().field = before;
            return Err(msg);
        }
    }
    Ok(true)
}

fn mouse(t: &mut Table, d: &Document, m: Mouse, l: Layout, freeze: bool) -> bool {
    if !m.pressed {
        t.dragging = None;
        return false;
    }
    if m.drag
        && let Some((col, origin)) = t.dragging
    {
        t.user_widths
            .insert(col, m.x.saturating_sub(origin).clamp(2, 200));
        return true;
    }
    let x = m.x.saturating_sub(l.left);
    let y = m.y.saturating_sub(l.top);
    t.edit = None;
    match m.button {
        Button::WheelUp | Button::WheelDown => {
            let n = if m.button == Button::WheelUp {
                Nav::PageUp
            } else {
                Nav::PageDown
            };
            t.navigate(n, false, false, 3);
            return true;
        }
        Button::WheelLeft | Button::WheelRight => {
            t.navigate(
                if m.button == Button::WheelLeft {
                    Nav::Left
                } else {
                    Nav::Right
                },
                false,
                false,
                1,
            );
            return true;
        }
        Button::Left => {}
        _ => return false,
    }
    let w = l.view.width;
    let h = l.view.height;
    if l.vbar && x == w && t.rows() > h {
        t.current.row = (y * t.rows() / h).min(t.rows() - 1);
        t.top = t.current.row;
        return true;
    }
    if l.hbar && y == h {
        t.current.col = (x * t.cols() / w).min(t.cols() - 1);
        t.left = t.current.col;
        return true;
    }
    let cols = t.columns(w);
    if y == 0
        && let Some(c) = cols.iter().find(|c| c.x + c.width == x)
    {
        if m.clicks >= 2 {
            t.user_widths.remove(&c.col);
        } else {
            t.dragging = Some((c.col, l.left + c.x));
        }
        return true;
    }
    let row = t
        .visible(h, freeze)
        .into_iter()
        .find(|r| (r.y..r.y + r.height).contains(&y));
    let col = cols
        .into_iter()
        .find(|c| (c.x..=c.x + c.width).contains(&x));
    let prev = t.current;
    match (row, col) {
        (Some(r), Some(c)) => {
            t.current = Cell::new(r.row, c.col);
            t.anchor = if m.drag || m.mods.shift {
                Some(t.anchor.unwrap_or(prev))
            } else {
                None
            };
            if m.clicks >= 2 && !d.readonly {
                begin(t, d, false)
            }
        }
        (Some(r), None) if x < t.gutter() => {
            if x + 1 == t.gutter() && t.height(r.row) >= 3 {
                if t.user_heights.remove(&r.row).is_none() {
                    t.user_heights.insert(r.row, t.line_count(r.row).min(100));
                }
            } else {
                t.anchor = Some(Cell::new(r.row, 0));
                t.current = Cell::new(r.row, t.cols() - 1)
            }
        }
        (None, Some(c)) if y == 0 => {
            t.anchor = Some(Cell::new(0, c.col));
            t.current = Cell::new(t.rows() - 1, c.col)
        }
        _ => {}
    }
    true
}
