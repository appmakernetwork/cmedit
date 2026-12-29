use super::{Editor, Effect, Layout};
use crate::{
    csv::{Cell, Editing, Resize, Structure, Table, column_name},
    dialog::Field,
    document::{Document, RowChange},
    input::{Button, Key, Mouse, Nav},
};

impl Editor {
    pub(super) fn table_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        use crate::input::Nav as N;
        use Key::*;
        let l = self.layout();
        let freeze = self.config.freeze;
        if let Mouse(m) = key
            && (!m.pressed || m.button == Button::None)
        {
            return Some(vec![]);
        }
        if let Mouse(m) = key
            && m.pressed
            && !m.drag
            && m.button == Button::Left
            && let Some(handle) = self.table_handle(m.x, m.y)
        {
            let t = self.docs[self.active].table.as_mut().unwrap();
            if m.clicks < 2 {
                t.dragging = Some(handle);
            } else {
                self.status = match handle {
                    Resize::Column(col) => {
                        t.user_widths.remove(&col);
                        format!("Column {} width: auto", column_name(col))
                    }
                    Resize::Row(row) if t.height(row) > 3 => {
                        t.user_heights.remove(&row);
                        format!("Row {} height: auto", row + 1)
                    }
                    Resize::Row(row) => size_row(t, row, l, freeze, usize::MAX).unwrap_or_default(),
                };
                self.ensure_visible();
            }
            return Some(vec![]);
        }
        // Delegate true global shortcuts only. Never fall through to text
        // editing with a live table and an invisible text cursor.
        match key {
            Ctrl('n' | 'o' | 'w' | 's' | 'p' | 'q' | 'b' | 'g' | 'l' | 'f' | 'r' | ',')
            | CtrlShift('s' | 'p' | 'f' | 'h')
            | CtrlTab
            | Function(1 | 3 | 4 | 6 | 7 | 10 | 11, _) => return None,
            Alt('j' | 'J') => {
                self.status = "Join lines is only available in text view".into();
                return Some(vec![]);
            }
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
                if let Some(edit) = t.edit.take()
                    && edit.original != edit.field.text
                {
                    d.buffer = edit.before;
                    t.restore_index(&d.buffer, t.current, edit.index)
                        .expect("previously indexed cell");
                    d.cursor = t.text_position(&d.buffer);
                    d.changed_table();
                }
            } else if !d.readonly && d.table.as_ref().unwrap().edit.is_none() {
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
        let mut copied = None;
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
                    match t.copy(&doc.buffer) {
                        Ok(text) => {
                            copied = Some(text);
                            if *key == Ctrl('x') {
                                paste = Some("")
                            }
                        }
                        Err(msg) => self.status = msg.into(),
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
                Alt('s' | 'S') if t.rows() < 2 => self.status = "Nothing to sort".into(),
                Alt('s' | 'S') => {
                    self.status = match doc.change_table(t, None, |t, b| t.sort(b, freeze)) {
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
            let change = match op {
                Structure::Row(below) => {
                    Some(RowChange::Splice(t.current.row + usize::from(below)))
                }
                Structure::DeleteRow if t.rows() > 1 => Some(RowChange::Splice(t.current.row)),
                _ => None,
            };
            if let Err(msg) = doc.change_table(t, change, |t, b| t.structure(b, op)) {
                self.status = msg.into()
            }
        }
        if let Some(value) = paste {
            let (a, b) = t.rect();
            let change = (a == b && !value.contains([t.sep, '\n', '\r']))
                .then(|| RowChange::Edit(a, t.index_at(a)));
            if let Err(msg) = doc.change_table(t, change, |t, b| t.paste(b, value)) {
                copied = None;
                self.status = msg.into()
            } else if !value.is_empty() {
                self.status = "Pasted".into()
            }
        }
        if let Some(text) = copied {
            self.clipboard = text;
            eff.push(Effect::Copy);
            self.status = "Copied".into();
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
    let original = t.value(&d.buffer, t.current);
    let mut field = Field::new("", if fresh { "" } else { &original });
    field.pristine = false;
    t.edit = Some(Editing {
        field,
        original,
        before: d.buffer.clone(),
        index: t.index_at(t.current),
    });
    t.anchor = None;
}

fn commit(t: &mut Table, d: &mut Document) {
    if let Some(edit) = t.edit.take() {
        d.record_cell_edit(t.current, edit);
    }
}

fn edit_key(t: &mut Table, d: &mut Document, key: &Key) -> Result<bool, &'static str> {
    match key {
        Key::Enter => {
            commit(t, d);
            t.navigate(Nav::Down, false, false, 1);
            return Ok(true);
        }
        Key::Tab | Key::BackTab => {
            commit(t, d);
            t.tab(*key == Key::BackTab);
            return Ok(true);
        }
        Key::Ctrl('v') => return Ok(false),
        Key::Alt('s' | 'S') => {
            if t.rows() > 1 {
                commit(t, d);
            }
            return Ok(false);
        }
        _ => {}
    }
    let mut edit = t.edit.take().unwrap();
    let old_cursor = edit.field.cursor;
    let mut change = false;
    match key {
        Key::Nav(Nav::Home, _) => edit.field.cursor = 0,
        Key::Nav(Nav::End, _) => edit.field.cursor = edit.field.text.chars().count(),
        Key::Nav(n @ (Nav::Up | Nav::Down | Nav::Left | Nav::Right), _) => {
            if !edit.field.edit(key) {
                d.record_cell_edit(t.current, edit);
                t.navigate(*n, false, false, 1);
                return Ok(true);
            }
        }
        Key::Char(_)
        | Key::Backspace
        | Key::Nav(Nav::Delete, _)
        | Key::ModEnter
        | Key::Paste(_)
        | Key::Truncated(_) => {
            let length = edit.field.text.len();
            edit.field.edit(key);
            change = length != edit.field.text.len();
        }
        _ => {}
    }
    if change {
        if edit.field.text == edit.original {
            // Keep original quoting and ragged-row shape on a no-op.
            d.buffer = edit.before.clone();
            t.restore_index(&d.buffer, t.current, edit.index)
                .expect("previously indexed cell");
        } else if let Err(msg) = t.set(&mut d.buffer, t.current, &edit.field.text) {
            edit.field.text = t.value(&d.buffer, t.current);
            edit.field.cursor = old_cursor.min(edit.field.text.chars().count());
            t.edit = Some(edit);
            return Err(msg);
        }
        d.changed_table();
    }
    t.edit = Some(edit);
    Ok(true)
}

fn mouse(t: &mut Table, d: &mut Document, m: Mouse, l: Layout, freeze: bool) -> bool {
    let x = m.x.saturating_sub(l.left);
    let y = m.y.saturating_sub(l.top);
    if m.button == Button::Left && (x >= l.view.width || y >= l.view.height) {
        // Reserved track without overflow, or a selection dragged out of
        // the grid. An inactive track cannot commit a live cell edit.
        return false;
    }
    commit(t, d);
    match m.button {
        Button::WheelUp | Button::WheelDown if m.mods.shift => {
            t.navigate(
                if m.button == Button::WheelUp {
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
    let cols = t.columns(w);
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
            t.anchor = Some(Cell::new(r.row, 0));
            t.current = Cell::new(r.row, t.cols() - 1);
        }
        (None, Some(c)) if y == 0 => {
            t.anchor = Some(Cell::new(0, c.col));
            t.current = Cell::new(t.rows() - 1, c.col)
        }
        _ => {}
    }
    true
}

fn size_row(t: &mut Table, row: usize, l: Layout, freeze: bool, y: usize) -> Option<String> {
    let r = t
        .visible(l.view.height, freeze)
        .into_iter()
        .find(|r| r.row == row)?;
    let lines = t.line_count(row);
    let height = y
        .saturating_sub(l.top + r.y)
        .saturating_add(1)
        .min(l.view.height - r.y)
        .min(lines);
    t.user_heights.insert(row, height);
    Some(format!(
        "Row {} height: {} of {lines} lines",
        row + 1,
        t.height(row)
    ))
}

impl Editor {
    fn table_handle(&self, x: usize, y: usize) -> Option<Resize> {
        let t = self.doc().table.as_ref()?;
        let l = self.layout();
        t.resize_at(
            x.checked_sub(l.left)?,
            y.checked_sub(l.top)?,
            l.view.width,
            l.view.height,
            self.config.freeze,
        )
    }

    pub(crate) fn table_pointer(&self) -> Option<&'static str> {
        let t = self.doc().table.as_ref()?;
        if self.menu.is_some()
            || self.dialog.is_some()
            || self.settings.is_some()
            || self.picker.is_some()
            || self.explorer.modal.is_some()
            || self.panel.visible
        {
            return None;
        }
        t.dragging
            .or_else(|| {
                let (x, y) = self.terminal.pointer?;
                self.table_handle(x, y)
            })
            .map(Resize::pointer)
    }

    // Capture the complete drag even when it leaves the table. Deferring
    // scroll adjustment to release keeps the handle under the pointer.
    pub(super) fn drag_table_size(&mut self, m: Mouse) -> bool {
        let Some(handle) = self.doc().table.as_ref().and_then(|t| t.dragging) else {
            return false;
        };
        self.hint_hover = false;
        let l = self.layout();
        let t = self.docs[self.active].table.as_mut().unwrap();
        if !m.pressed {
            if let Resize::Row(row) = handle
                && row < t.rows()
                && t.height(row) <= 3
            {
                t.user_heights.remove(&row);
            }
            t.dragging = None;
            self.ensure_visible();
        } else {
            let msg = match handle {
                Resize::Row(row) => size_row(t, row, l, self.config.freeze, m.y),
                Resize::Column(col) => t
                    .columns(l.view.width)
                    .into_iter()
                    .find(|c| c.col == col)
                    .map(|c| {
                        let width = (m.x + c.skip).saturating_sub(l.left + c.x).clamp(2, 200);
                        t.user_widths.insert(col, width);
                        format!("Column {} width: {width}", column_name(col))
                    }),
            };
            if let Some(msg) = msg {
                self.status = msg;
            } else {
                t.dragging = None;
            }
        }
        true
    }
}
