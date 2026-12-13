use super::{Editor, Effect, hint_positions, thumb};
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
    Vertical(usize),
    Horizontal(usize, usize),
}

fn track_target(track: usize, total: usize, rel: usize) -> usize {
    let len = thumb(track, total, 0).1;
    let available = track.saturating_sub(len).max(1);
    let max = total.saturating_sub(track);
    (rel.min(available) * max + available / 2) / available
}

impl Editor {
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
            self.refresh_count();
        }
        vec![]
    }

    pub(super) fn mouse(&mut self, m: Mouse) -> Vec<Effect> {
        let l = self.layout();
        let v = l.view;
        if (m.button == Button::None
            || m.pressed
                && !m.drag
                && (m.button == Button::Right || m.button == Button::Left && m.mods.ctrl))
            && (l.left..l.left + v.width).contains(&m.x)
            && (l.top..l.top + v.height).contains(&m.y)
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
            }
        }
        if !m.pressed {
            self.drag = Drag::None;
            return vec![];
        }
        if m.drag && m.button == Button::Left {
            match self.drag {
                Drag::Vertical(grab) => {
                    let total = self.doc().buffer.lines();
                    let line = track_target(v.height, total, m.y.saturating_sub(l.top + grab));
                    self.scroll_to(line);
                    return vec![];
                }
                Drag::Horizontal(grab, total) => {
                    self.doc_mut().left =
                        track_target(v.width, total, m.x.saturating_sub(l.left + grab));
                    return vec![];
                }
                Drag::None => return vec![],
                Drag::Text(_) => {}
            }
        }
        if !m.drag && m.button == Button::Left {
            if m.y == 0 {
                if let Some(i) = menu::at(m.x).filter(|&i| i < self.menu_count()) {
                    self.open_menu(i, true)
                }
                return vec![];
            }
            if m.y + 1 == l.rows {
                if let Some((_, key, _)) = hint_positions(self)
                    .find(|&(x, k, s)| (x..x + width::cells(k) + 1 + s.len()).contains(&m.x))
                {
                    return self.update(if key == "F10" {
                        Key::Function(10, Default::default())
                    } else if key == "Space" {
                        Key::Char(' ')
                    } else if key == "F2" {
                        Key::Function(2, Default::default())
                    } else if key == "A+S" {
                        Key::Alt('s')
                    } else if let Some(nav) = match key {
                        "↑" => Some(Nav::Up),
                        "↓" => Some(Nav::Down),
                        "←" => Some(Nav::Left),
                        "→" => Some(Nav::Right),
                        "PgUp" => Some(Nav::PageUp),
                        "PgDn" => Some(Nav::PageDown),
                        "Home" => Some(Nav::Home),
                        "End" => Some(Nav::End),
                        _ => None,
                    } {
                        Key::Nav(nav, Default::default())
                    } else if key == "Alt+T" {
                        Key::Alt('t')
                    } else if key == "Tab" {
                        Key::Tab
                    } else if key == "Esc" {
                        Key::Esc
                    } else if key == "Enter" {
                        Key::Enter
                    } else if key.len() == 1 {
                        Key::Char(key.as_bytes()[0] as char)
                    } else {
                        Key::Ctrl(key.as_bytes()[1].to_ascii_lowercase() as char)
                    });
                }
                return vec![];
            }
            if m.y + 2 == l.rows {
                let right = self.status_right();
                let rx = l.cols.saturating_sub(width::cells(&right));
                if let Some(relative) = m.x.checked_sub(rx) {
                    let zone = |text: &str| {
                        right
                            .find(text)
                            .is_some_and(|a| (a..a + text.len()).contains(&relative))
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
            if l.hbar && m.y == l.top + v.height && m.x >= l.left {
                let total = self.widest_visible();
                let (pos, len) = thumb(v.width, total, self.doc().left);
                let rel = m.x - l.left;
                let grab = if (pos..pos + len).contains(&rel) {
                    rel - pos
                } else {
                    len / 2
                };
                self.drag = Drag::Horizontal(grab, total);
                self.doc_mut().left = track_target(v.width, total, rel.saturating_sub(grab));
                return vec![];
            }
            if l.vbar && m.x + 1 == l.cols && self.doc().buffer.lines() > v.height {
                let total = self.doc().buffer.lines();
                let (pos, len) = thumb(v.height, total, self.doc().top.line);
                let rel = m.y.saturating_sub(l.top);
                let grab = if (pos..pos + len).contains(&rel) {
                    rel - pos
                } else {
                    len / 2
                };
                self.drag = Drag::Vertical(grab);
                self.scroll_to(track_target(v.height, total, rel.saturating_sub(grab)));
                return vec![];
            }
        }
        if !m.drag && !(l.top..l.top + v.height).contains(&m.y) {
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
                if !v.wrap {
                    let delta = if matches!(m.button, Button::WheelUp | Button::WheelLeft) {
                        -4
                    } else {
                        4
                    };
                    let left = d.left.saturating_add_signed(delta);
                    let max = self.widest_visible().saturating_sub(v.width);
                    self.doc_mut().left = left.min(max);
                }
                return vec![];
            }
            _ => {}
        }
        if m.drag && m.y < l.top {
            d.scroll(-1, v)
        }
        if m.drag && m.y >= l.top + v.height {
            d.scroll(1, v)
        }
        let rel = m.y.saturating_sub(l.top).min(v.height - 1);
        let p = prose.unwrap_or_else(|| {
            let row = d.step_row(d.top, rel as isize, v);
            d.pos_in_row(row, m.x.saturating_sub(l.left).min(v.width - 1), v)
        });
        if m.button == Button::Left && m.mods.ctrl && !m.drag && m.x >= l.left {
            return self.definition(p);
        }
        if m.button == Button::Right {
            if d.selection().is_some_and(|(a, b)| p >= a && p < b)
                || (p == d.cursor && d.selection().is_none())
            {
                self.text_menu(m.x, m.y);
            } else {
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
                let (a, b) = d.buffer.line_range(p);
                d.select(a, b);
            } else if m.clicks == 2 {
                let (a, b) = d.buffer.word_range(p);
                d.select(a, b);
            } else {
                d.move_to(p, m.mods.shift)
            }
            self.drag = Drag::Text(d.anchor.unwrap_or(p));
        }
        self.doc_mut().update_desired(v);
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
    }

    pub fn widest_visible(&self) -> usize {
        if let Some(p) = self.prose_view() {
            return p.widest();
        }
        let d = self.doc();
        let v = self.layout().view;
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
