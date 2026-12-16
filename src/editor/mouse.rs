use super::{Editor, Effect, view_thumb};
use crate::{
    buffer::Pos,
    document::Row,
    input::{Button, Key, Mouse, Nav},
    menu::{self, Action},
    width,
};

#[derive(Clone, Copy, Default)]
pub(super) enum Drag {
    #[default]
    None,
    Text(Pos),
    Scroll(super::scroll::Capture),
    Folder {
        doc: u64,
        grab: usize,
    },
}

/// No clipboard payload is kept in the editor while a menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteTarget {
    doc: u64,
    revision: u64,
    caret: Pos,
    at: (usize, usize),
}

pub(super) fn track_target(track: usize, shown: usize, total: usize, rel: usize) -> usize {
    let len = view_thumb(track, shown, total, 0).1;
    let available = track.saturating_sub(len).max(1);
    let max = total.saturating_sub(shown);
    (rel.min(available) * max + available / 2) / available
}

impl Editor {
    pub(super) fn text_context(&self) -> bool {
        let d = self.doc();
        d.table.is_none()
            && d.image.is_none()
            && !d.showing_vector()
            && d.folder.is_none()
            && d.reader.is_none()
            && d.pager.is_none()
            && self.menu.is_none()
            && !self.has_modal()
            && !self.explorer.focused
            && !self.panel.visible
            && !self.terminal.focused
            && self.loading.is_none()
    }

    pub fn paste_menu_ready(&mut self, target: PasteTarget, available: bool) {
        let d = self.doc();
        if !self.focused
            || !self.text_context()
            || d.readonly
            || d.selection().is_some()
            || (d.id, d.revision, d.cursor) != (target.doc, target.revision, target.caret)
        {
            return;
        }
        if available {
            self.text_menu(target.at.0, target.at.1);
        } else {
            self.status = "Clipboard is empty".into();
        }
    }

    pub(super) fn dialog_mouse(&mut self, m: Mouse) -> Vec<Effect> {
        let d = self.dialog.as_mut().unwrap();
        if !m.pressed
            || m.drag
            || d.page_help(self.rows, self.cols, &Key::Mouse(m))
            || m.button != Button::Left
        {
            return vec![];
        }
        let r = d.rect(self.rows, self.cols);
        if !r.contains(m.x, m.y) {
            if d.buttons.len() == 1 || matches!(d.kind, crate::dialog::Kind::Help(_)) {
                return self.dialog_key(Key::Esc);
            }
            return vec![];
        }
        if r.h < 3 || r.w < 5 {
            return vec![];
        }
        if let Some(i) = d
            .button_positions(r)
            .iter()
            .position(|b| b.contains(m.x, m.y))
        {
            return self.submit(i);
        }
        let mut y = r.y + 1 + d.message.lines().count() + usize::from(!d.fields.is_empty());
        for (i, field) in d.fields.iter_mut().enumerate() {
            let h = field.height();
            if (y..y + h).contains(&m.y) {
                let (line, col) = field.line_col();
                let target = (line + 1).saturating_sub(h) + m.y - y;
                let s = field.text.split('\n').nth(target).unwrap_or("");
                let label = width::cells(&field.label) + 1;
                let x = m.x.saturating_sub(r.x + 2 + label);
                let off = if d.focus == i && target == line {
                    width::input_window(s, col, r.w.saturating_sub(4 + label)).0
                } else {
                    0
                };
                let start = crate::buffer::byte_at(s, off);
                let c = width::column(&s[start..], x, 1);
                field.set_position(target, off + c);
                d.focus = i;
                return vec![];
            }
            y += h;
        }
        if (y..y + d.checks.len()).contains(&m.y) {
            let i = m.y - y;
            d.checks[i].1 = !d.checks[i].1;
            d.focus = i + d.fields.len();
            if d.kind == crate::dialog::Kind::PictureResize && d.checks[i].1 {
                self.sync_picture_size(0);
            }
            self.refresh_count();
            return vec![];
        }
        let hit = d.choice_controls(r).enumerate().find(|(_, a)| a.y == m.y);
        if let Some((i, a)) = hit
            && (r.x + 2..r.x + r.w - 2).contains(&m.x)
        {
            d.focus = d.choices_start() + i;
            if a.w >= 4 && a.contains(m.x, m.y) {
                d.choices[i].cycle(m.x != a.x);
            }
        }
        vec![]
    }

    /// Fallback for the ordinary editor surface. Active tools, links,
    /// tables and embedded terminal programs own their own pointer.
    pub(crate) fn surface_pointer(&self) -> Option<&'static str> {
        if self.explorer.dragging {
            return Some("col-resize");
        }
        if self.menu.is_some() || self.has_modal() {
            return None;
        }
        let (x, y) = self.terminal.pointer?;
        let l = self.layout();
        if x >= l.cols || y >= l.rows {
            return None;
        }
        if y == 0 {
            return Some("pointer");
        }
        if y < l.top {
            return (self.editing_picture() && self.picture_bar_hit(x).is_some())
                .then_some("pointer");
        }
        if y >= l.top + l.body_height() {
            return None;
        }
        if x < l.sidebar {
            return Some(if !self.explorer.collapsed && x + 1 == l.sidebar {
                "col-resize"
            } else {
                "pointer"
            });
        }
        if x < l.left || x >= l.left + l.body_width() {
            return None;
        }
        let d = self.doc();
        if let Some(p) = &d.picture
            && self.picture_mouse_active()
            && !p.cropping
        {
            return Some(if self.tools_rect().is_some_and(|r| r.contains(x, y)) {
                "pointer"
            } else if p.source_pick || self.pointer_alt {
                "cell"
            } else if p.tool == crate::picture::Tool::Clone && p.source.is_none() {
                "not-allowed"
            } else {
                "crosshair"
            });
        }
        if d.table.is_some() || d.folder.is_some() || d.showing_vector() || d.image.is_some() {
            return None;
        }
        if self.panel.visible {
            Some("pointer")
        } else {
            Some("text")
        }
    }

    pub(super) fn mouse(&mut self, m: Mouse) -> Vec<Effect> {
        let l = self.layout();
        let v = l.view;
        let rows = self.text_row_count(l);
        // Graphics maps document clicks to logical rows and columns.
        // Context menus and the scrollbar stay at the actual pointer.
        let (screen_x, screen_y) = self.terminal.pointer.unwrap_or((m.x, m.y));
        if (m.button == Button::None
            || m.pressed
                && !m.drag
                && (m.button == Button::Right || m.button == Button::Left && m.mods.ctrl))
            && (l.left..l.left + v.width).contains(&m.x)
            && (l.top..l.top + rows).contains(&m.y)
        {
            let d = self.doc();
            if d.image.is_none()
                && !d.showing_vector()
                && d.table.is_none()
                && d.folder.is_none()
                && d.pager.is_none()
            {
                let row = d.step_row(d.top, (m.y - l.top) as isize, v);
                let prose = self.prose_point(m);
                let pos = prose.unwrap_or_else(|| d.pos_in_row(row, m.x - l.left, v));
                let context = m.button == Button::Right && self.text_context();
                if context && d.selection().is_some_and(|(a, b)| a <= pos && pos < b) {
                    // Selection actions take precedence over a URL inside it.
                    self.text_menu(screen_x, screen_y);
                    return vec![];
                }
                if (prose.is_some() || v.wrap || row.line == d.top.line + m.y - l.top)
                    && let Some(u) = crate::link::window(&d.buffer, pos.line, pos.col, pos.col + 1)
                        .into_iter()
                        .next()
                {
                    if m.button == Button::None {
                        self.hover_url = Some(u.uri);
                        return vec![];
                    }
                    return vec![Effect::OpenLink(u.uri)];
                }
                if context && !d.readonly && pos == d.cursor && d.selection().is_none() {
                    return vec![Effect::PasteMenu(PasteTarget {
                        doc: d.id,
                        revision: d.revision,
                        caret: pos,
                        at: (screen_x, screen_y),
                    })];
                }
            }
        }
        if !m.pressed {
            self.drag = Drag::None;
            return vec![];
        }
        if m.drag && m.button == Button::Left {
            match self.drag {
                Drag::None | Drag::Folder { .. } | Drag::Scroll(_) => return vec![],
                Drag::Text(_) => {}
            }
        }
        if !m.drag && m.button == Button::Left {
            if m.y == 0 {
                if let Some(i) = menu::at(m.x, self.menu_count()) {
                    self.open_menu(i, true)
                }
                return vec![];
            }
            if m.y + 2 == l.rows {
                let (_, _, right) = self.status_bar();
                let rx = l.cols.saturating_sub(width::cells(&right));
                if let Some(relative) = m.x.checked_sub(rx) {
                    if self.doc().reader.is_some() {
                        return self.update(Key::Ctrl('g'));
                    }
                    let zone = |text: &str| {
                        right.rfind(text).is_some_and(|at| {
                            let a = width::cells(&right[..at]);
                            (a..a + width::cells(text)).contains(&relative)
                        })
                    };
                    if zone("INS") || zone("OVR") {
                        return self.update(Key::Nav(Nav::Insert, Default::default()));
                    }
                    if zone(if self.doc().format.bom {
                        "UTF-8-BOM"
                    } else {
                        "UTF-8"
                    }) {
                        return self.action(Action::Bom);
                    }
                    if zone(self.doc().format.eol.name()) {
                        return self.action(Action::Eol);
                    }
                    return self.update(Key::Ctrl('g'));
                }
                return vec![];
            }
        }
        if !m.drag && !(l.top..l.top + rows).contains(&m.y) {
            return vec![];
        }
        let prose = self.prose_point(m);
        let d = self.doc_mut();
        match m.button {
            Button::WheelUp | Button::WheelDown if !m.mods.shift => {
                d.scroll(if m.button == Button::WheelUp { -3 } else { 3 }, v);
                return vec![];
            }
            Button::WheelUp | Button::WheelLeft | Button::WheelDown | Button::WheelRight => {
                if !v.wrap && !d.laid_out() {
                    let delta = if matches!(m.button, Button::WheelUp | Button::WheelLeft) {
                        -6
                    } else {
                        6
                    };
                    let left = d.left.saturating_add_signed(delta);
                    let max = self.widest_visible().saturating_sub(v.width);
                    let d = self.doc_mut();
                    d.left = left.min(max);
                    // Wheel panning keeps the caret in the visible cell
                    // range. Scrollbar drags are intentionally view-only.
                    let col = d.display(d.cursor, v.tab);
                    let target =
                        col.clamp(d.left, d.left.saturating_add(v.width.saturating_sub(1)));
                    if target != col {
                        d.cursor.col = d.column(d.cursor.line, target, v.tab);
                        d.update_desired(v);
                    }
                }
                return vec![];
            }
            _ => {}
        }
        if d.laid_out() && m.button != Button::Left {
            return vec![];
        }
        if m.drag && m.y < l.top {
            d.scroll(-1, v)
        }
        if m.drag && m.y >= l.top + rows {
            d.scroll(1, v)
        }
        let rel = m.y.saturating_sub(l.top).min(rows - 1);
        let p = prose.unwrap_or_else(|| {
            let row = d.step_row(d.top, rel as isize, v);
            d.pos_in_row(row, m.x.saturating_sub(l.left).min(v.width - 1), v)
        });
        if m.button == Button::Left && m.mods.ctrl && !m.drag && m.x >= l.left && !d.laid_out() {
            return self.definition(p);
        }
        if m.button == Button::Right {
            if !m.drag {
                d.move_to(p, false);
                d.update_desired(v);
            }
            return vec![];
        }
        if m.button == Button::Middle {
            d.move_to(p, false);
            return self.update(Key::Ctrl('v'));
        }
        if m.button != Button::Left {
            return vec![];
        }
        if m.drag {
            if let Drag::Text(anchor) = self.drag {
                self.doc_mut().select(anchor, p)
            }
        } else {
            if m.x < l.left || m.clicks >= 3 {
                let (a, b) = if d.laid_out() {
                    (Pos::start(p.line), d.buffer.eol(p.line))
                } else {
                    d.buffer.line_range(p)
                };
                d.select(a, b);
            } else if m.clicks == 2 {
                let (a, b) = if d.laid_out() {
                    d.buffer.reader_word_range(p)
                } else {
                    d.buffer.word_range(p)
                };
                d.select(a, b);
            } else {
                d.move_to(p, m.mods.shift)
            }
            self.drag = Drag::Text(d.anchor.unwrap_or(p));
        }
        self.doc_mut().update_desired(v);
        if rel >= v.height && !m.drag {
            self.doc_mut().scroll_px = 0;
            self.ensure_visible();
        }
        self.status.clear();
        vec![]
    }

    pub fn scroll_to(&mut self, line: usize) {
        let v = self.layout().view;
        let d = self.doc_mut();
        d.top = Row {
            line: line.min(d.buffer.lines() - 1),
            segment: 0,
        };
        d.scroll(0, v);
        d.scrolled_reader();
    }

    pub fn widest_visible(&self) -> usize {
        if let Some(p) = self.prose_view() {
            return p.widest();
        }
        let d = self.doc();
        let v = self.layout().view;
        if let Some(p) = &d.pager {
            return (d.top.line..(d.top.line + v.height).min(p.total))
                .filter_map(|line| p.get(line))
                .map(|s| {
                    if s.len() > 8192 {
                        s.chars().count()
                    } else {
                        width::display(s, usize::MAX, v.tab)
                    }
                })
                .max()
                .unwrap_or(0);
        }
        (d.top.line..(d.top.line + v.height).min(d.buffer.lines()))
            .map(|i| {
                let end = d.buffer.eol(i);
                if end.col > 8192 {
                    end.col
                } else {
                    d.display(end, v.tab)
                }
            })
            .max()
            .unwrap_or(0)
    }
}
