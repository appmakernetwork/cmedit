use super::Editor;
use crate::{
    buffer::Pos,
    input::{Button, Key, Nav},
};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stop {
    index: usize,
    pos: Pos,
    anchor: Option<Pos>,
    table: Option<(crate::csv::Cell, Option<crate::csv::Cell>)>,
    unit: Option<usize>,
    image: Option<crate::document::Place>,
}

#[derive(Default)]
pub(super) struct Navigation {
    back: VecDeque<Stop>,
    forward: VecDeque<Stop>,
    trail: VecDeque<usize>,
}

fn push(q: &mut VecDeque<Stop>, stop: Stop) {
    if q.back() == Some(&stop) {
        return;
    }
    if q.len() == 200 {
        q.pop_front();
    }
    q.push_back(stop)
}

impl Navigation {
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    // Open document indices are stable except on removal, where all
    // three histories are adjusted together. Never retain a whole document.
    pub fn leaving(&mut self, i: usize) {
        self.trail.retain(|&n| n != i);
        self.trail.truncate(99);
        self.trail.push_front(i);
    }
    pub fn others(&self, n: usize, current: usize) -> impl Iterator<Item = usize> + use<> {
        let mut seen = vec![false; n];
        seen[current] = true;
        let mut recent = Vec::with_capacity(self.trail.len());
        for &i in &self.trail {
            if i < n && !std::mem::replace(&mut seen[i], true) {
                recent.push(i)
            }
        }
        recent.into_iter().chain((0..n).filter(move |&i| !seen[i]))
    }
    pub fn removed(&mut self, i: usize) {
        self.trail.retain_mut(|index| {
            if *index == i {
                return false;
            }
            if *index > i {
                *index -= 1
            }
            true
        });
        for queue in [&mut self.back, &mut self.forward] {
            queue.retain_mut(|stop| {
                if stop.index == i {
                    return false;
                }
                if stop.index > i {
                    stop.index -= 1
                }
                true
            })
        }
    }
}

impl Editor {
    fn location(&self) -> Stop {
        Stop {
            index: self.active,
            pos: self.doc().paragraph_pos(self.doc().cursor),
            anchor: self.doc().anchor.map(|p| self.doc().paragraph_pos(p)),
            table: self.doc().table.as_ref().map(|t| (t.current, t.anchor)),
            image: self
                .doc()
                .image
                .as_ref()
                .map(|_| self.doc().reading_position()),
            unit: self.doc().reader.as_ref().map(|r| r.current),
        }
    }
    pub(super) fn push_navigation(&mut self) {
        let stop = self.location();
        push(&mut self.navigation.back, stop);
        self.navigation.forward.clear();
    }
    pub(super) fn navigate_history(&mut self, back: bool) {
        let current = self.location();
        let nav = &mut self.navigation;
        let (from, to) = if back {
            (&mut nav.back, &mut nav.forward)
        } else {
            (&mut nav.forward, &mut nav.back)
        };
        while let Some(stop) = from.pop_back() {
            if stop == current || stop.index >= self.docs.len() {
                continue;
            }
            push(to, current);
            if self.active != stop.index {
                self.doc_mut().park_photo();
                self.dismiss_folder_panels();
                self.navigation.leaving(self.active)
            }
            self.active = stop.index;
            let v = self.layout().view;
            let d = self.doc_mut();
            if let Some(place) = stop.image {
                d.set_place(place)
            }
            if let Some(i) = stop.unit {
                d.set_part(i)
            }
            d.goto_text(d.display_pos(stop.pos));
            if let (Some(t), Some((cell, anchor))) = (&mut d.table, stop.table) {
                t.current = cell;
                t.clamp();
                t.anchor = anchor.filter(|a| a.row < t.rows() && a.col < t.cols());
                d.cursor = t.text_position(&d.buffer);
            } else if d.table.is_none() && d.pager.is_none() {
                d.anchor = stop
                    .anchor
                    .map(|p| d.buffer.clamp(d.display_pos(p)))
                    .filter(|p| *p != d.cursor);
            }
            d.update_desired(v);
            d.reveal_reader(v);
            self.ensure_visible();
            self.status.clear();
            return;
        }
        self.status = if back {
            "No earlier position"
        } else {
            "No later position"
        }
        .into()
    }

    pub(super) fn navigation_key(&mut self, key: &Key) -> bool {
        match key {
            Key::Nav(n @ (Nav::Left | Nav::Right), m) if m.alt && !m.shift && !m.ctrl => {
                self.navigate_history(*n == Nav::Left);
                true
            }
            Key::Mouse(m) if m.pressed && matches!(m.button, Button::Back | Button::Forward) => {
                self.navigate_history(m.button == Button::Back);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/original/navigation.rs"]
pub(crate) mod original_navigation;
