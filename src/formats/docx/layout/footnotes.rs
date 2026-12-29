//! A continuation owns only the note identifiers and a line offset.
//! Rendered rows stay local to the current page or the one split note.
use super::*;
use std::collections::VecDeque;

const WAITING: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Pending {
    id: i32,
    label: usize,
    line: usize,
}

pub(super) struct Split {
    id: i32,
    width: f32,
    story: Line,
}

#[derive(Default)]
pub(super) struct Footnotes {
    queue: VecDeque<Pending>,
    placed: Vec<Line>,
    seen: HashSet<i32>,
    labels: HashMap<i32, String>,
    dropped: bool,
    pub height: f32,
    pub progress: usize,
}
fn mark(item: &mut Item, label: &str) {
    if let Op::Text(font, glyphs, _) = &mut item.op
        && font.fmt.note_mark
    {
        *glyphs = font.shape(label).into();
    }
}
impl Footnotes {
    pub fn carry(
        &mut self,
        pos: &Position,
        flow: &mut Flow<'_>,
        area: Area<'_>,
        cap: f32,
    ) -> Result<()> {
        self.queue.extend(pos.notes.iter().copied());
        self.seen.extend(pos.notes.iter().map(|n| n.id));
        while self.placed.len() < NEW_NOTES {
            let Some(mut entry) = self.queue.pop_front() else {
                break;
            };
            if !self.place(&mut entry, flow, area, cap, self.placed.is_empty())? || entry.line > 0 {
                self.queue.push_front(entry);
                break;
            }
        }
        Ok(())
    }
    pub fn offer(
        &mut self,
        row: &Line,
        flow: &mut Flow<'_>,
        area: Area<'_>,
        capacity: f32,
        force: bool,
    ) -> Result<bool> {
        let mut first = true;
        for it in &row.ops {
            let Op::Note(id) = it.op else { continue };
            if id <= 0 || self.seen.contains(&id) || !flow.doc.notes.contains_key(&id) {
                continue;
            }
            if self.queue.len()
                >= WAITING + usize::from(self.queue.front().is_some_and(|n| n.line > 0))
            {
                self.dropped = true;
                continue;
            }
            let label = flow
                .doc
                .page_notes
                .get(&id)
                .map_or(0, |(n, _)| n + self.labels.len());
            let mut entry = Pending { id, label, line: 0 };
            let placed = self.queue.is_empty()
                && self.placed.len() < NEW_NOTES
                && self.place(&mut entry, flow, area, capacity, false)?;
            if !placed {
                if first && !force && self.queue.is_empty() && self.placed.len() < NEW_NOTES {
                    return Ok(false);
                }
                self.queue.push_back(entry);
            } else if entry.line > 0 {
                self.queue.push_front(entry);
            }
            if let Some((_, format)) = flow.doc.page_notes.get(&id) {
                self.labels.insert(id, number::format(label, format));
            }
            self.seen.insert(id);
            first = false;
        }
        Ok(true)
    }
    fn place(
        &mut self,
        entry: &mut Pending,
        flow: &mut Flow<'_>,
        area: Area<'_>,
        cap: f32,
        force: bool,
    ) -> Result<bool> {
        let doc = flow.doc;
        let gap = self
            .placed
            .last()
            .map_or(doc.note_separator, |n| n.trailing + n.after);
        let room = cap - self.height - gap;
        if room <= 0. && !force {
            return Ok(false);
        }
        let mut note = if let Some(saved) = flow
            .split
            .take()
            .filter(|x| x.id == entry.id && x.width == area.width)
        {
            saved.story
        } else {
            let Some(blocks) = doc.notes.get(&entry.id) else {
                entry.line = 0;
                return Ok(true);
            };
            table::story(blocks, area, &mut flow.fuel, false)?
        };
        if let Some((_, format)) = doc.page_notes.get(&entry.id) {
            let label = number::format(entry.label, format);
            for item in &mut note.ops {
                mark(item, &label);
            }
        }
        let start = entry.line.min(note.cuts.len());
        let offset = if start == 0 {
            0.
        } else {
            note.cuts[start - 1].1
        };
        let mut end = start;
        while end < note.cuts.len() {
            let trailing = if end + 1 == note.cuts.len() {
                note.trailing
            } else {
                0.
            };
            if note.cuts[end].1 - offset - trailing > room + 0.01 && !(force && start == end) {
                break;
            }
            end += 1;
        }
        if end == start && end < note.cuts.len() {
            flow.split = Some(Split {
                id: entry.id,
                width: area.width,
                story: note,
            });
            return Ok(false);
        }
        self.progress += 1 + (end - start);
        let more = end < note.cuts.len();
        let piece = if start == 0 && !more {
            note
        } else {
            let last = if more {
                note.cuts[end - 1].1
            } else {
                note.height
            };
            let mut part = Line {
                height: last - offset,
                ..Line::default()
            };
            if !more {
                part.after = note.after;
                part.trailing = note.trailing;
            }
            let move_up = Matrix::translate(0., -offset);
            for item in &note.ops {
                let y = match item.op {
                    Op::Text(_, _, lines::TextRole::Body(b)) => item.m.5 - b.baseline,
                    _ => item.m.5,
                };
                if (start == 0 || y + 0.01 >= offset) && (!more || y + 0.01 < last) {
                    part.ops.push(item.at(move_up));
                }
            }
            if more {
                flow.split = Some(Split {
                    id: entry.id,
                    width: area.width,
                    story: note,
                });
            }
            part
        };
        entry.line = if more { end } else { 0 };
        self.height += gap + piece.height - piece.trailing;
        self.placed.push(piece);
        Ok(true)
    }
    pub fn label_body(&self, page: &mut Page) {
        if self.dropped {
            page.warn("too many footnotes waiting for a page. Some are not shown");
            page.items
                .retain(|it| !matches!(it.op,Op::Note(id) if id>0 && !self.seen.contains(&id)));
        }
        if self.labels.is_empty() {
            return;
        }
        for i in 1..page.items.len() {
            if let Op::Note(id) = page.items[i].op
                && let Some(label) = self.labels.get(&id)
            {
                mark(&mut page.items[i - 1], label);
            }
        }
    }
    pub fn finish(
        self,
        page: &mut Page,
        pos: &mut Position,
        area: Area<'_>,
        bottom: f32,
        separator: f32,
    ) -> Result<()> {
        pos.notes = self.queue.into_iter().collect();
        pos.note_progress += self.progress;
        if !self.placed.is_empty() {
            let mut at = bottom - self.height;
            page.note_rule(area.x, at + separator * 0.5, area.width);
            at += separator;
            for note in self.placed {
                page.add(&note.ops, area.x, at)?;
                at += note.height + note.after;
            }
        }
        Ok(())
    }
}
