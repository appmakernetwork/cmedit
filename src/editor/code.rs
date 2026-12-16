use super::{Editor, Effect};
use crate::{
    buffer::{Pos, is_word},
    dialog::Rect,
    document::{Document, Edit},
    input::{Button, Key, Nav},
    syntax::Lang,
    width,
};
use std::collections::{HashMap, HashSet};

const MAX_WORDS: usize = 100;
const MAX_WORD_BYTES: usize = 4096;
const MAX_VISIBLE: usize = 8;

pub struct Completion {
    pub start: Pos,
    pub words: Vec<String>,
    pub selected: usize,
    pub top: usize,
    pub prefix: usize,
    doc: u64,
    revision: u64,
}

impl Completion {
    pub(crate) fn new(d: &Document, start: Pos, words: Vec<String>) -> Self {
        Self {
            start,
            words,
            selected: 0,
            top: 0,
            prefix: d.cursor.col.saturating_sub(start.col),
            doc: d.id,
            revision: d.revision,
        }
    }
}
impl Document {
    pub fn toggle_comment(&mut self) -> bool {
        let lang = Lang::path(self.syntax_path());
        let (a, b) = self.line_span();
        if let Some(prefix) = lang.line_comment() {
            let mut min_indent = usize::MAX;
            let mut remove = true;
            for i in a..=b {
                let s = self.buffer.line(i);
                let body = s.trim_start();
                if a != b && body.is_empty() {
                    continue;
                }
                remove &= body.starts_with(prefix);
                min_indent = min_indent.min(s.chars().take_while(|c| c.is_whitespace()).count());
            }
            if min_indent == usize::MAX {
                return true;
            }
            self.begin(Edit::Other);
            let insert = format!("{prefix} ");
            for i in a..=b {
                let s = self.buffer.line(i);
                if a != b && s.trim().is_empty() {
                    continue;
                }
                let (at, delete, text) = if remove {
                    let ind = s.chars().take_while(|c| c.is_whitespace()).count();
                    let n =
                        prefix.len() + usize::from(s.trim_start()[prefix.len()..].starts_with(' '));
                    (ind, n, "")
                } else {
                    (min_indent, 0, insert.as_str())
                };
                self.buffer
                    .replace(Pos::new(i, at), Pos::new(i, at + delete), text);
                for p in std::iter::once(&mut self.cursor).chain(self.anchor.as_mut()) {
                    if p.line == i && p.col >= at {
                        p.col = p.col.saturating_sub(delete).max(at) + text.len()
                    }
                }
            }
        } else if let Some((op, cl)) = lang.block_comment() {
            let first = self.buffer.line(a);
            let last = self.buffer.line(b);
            let indent = first.chars().take_while(|c| c.is_whitespace()).count();
            let p = Pos::new(a, indent);
            if let (Some(rest), Some(before)) = (
                first.trim_start().strip_prefix(op),
                last.trim_end().strip_suffix(cl),
            ) {
                let extra = usize::from(rest.starts_with(' '));
                let end = last.trim_end().chars().count();
                let from = end.saturating_sub(cl.len() + usize::from(before.ends_with(' ')));
                self.begin(Edit::Other);
                self.buffer.replace(Pos::new(b, from), Pos::new(b, end), "");
                self.buffer
                    .replace(p, Pos::new(a, indent + op.len() + extra), "");
            } else {
                self.begin(Edit::Other);
                let end = self.buffer.eol(b);
                self.buffer.replace(end, end, &format!(" {cl}"));
                self.buffer.replace(p, p, &format!("{op} "));
            }
            self.cursor = self.buffer.clamp(self.cursor);
            self.anchor = self.anchor.map(|p| self.buffer.clamp(p));
        } else {
            return false;
        }
        true
    }
}

impl Editor {
    pub(super) fn start_completion(&mut self) {
        let d = self.doc();
        let p = d.cursor;
        // Looking up a prefix near the end of a giant line must not
        // copy the line into a temporary string or a status message.
        let pre = d.buffer.range(
            Pos::new(p.line, p.col.saturating_sub(MAX_WORD_BYTES + 1)),
            p,
        );
        let prefix = pre.rsplit(|c: char| !is_word(c)).next().unwrap_or("");
        if prefix.len() > MAX_WORD_BYTES {
            self.status = "Completion prefix is too long".into();
            return;
        }
        let start = Pos::new(p.line, p.col - prefix.chars().count());
        let mut words = Vec::new();
        let mut seen = HashSet::new();
        let n = d.buffer.lines();
        let near = std::iter::once(p.line).chain((1..n).flat_map(|i| {
            [p.line.checked_sub(i), Some(p.line + i)]
                .into_iter()
                .flatten()
                .filter(|&l| l < n)
        }));
        let lines = near.map(|i| (&d.buffer, i)).chain(
            self.docs
                .iter()
                .enumerate()
                .filter(|(i, doc)| {
                    *i != self.active
                        && doc.table.is_none()
                        && doc.reader.is_none()
                        && doc.pager.is_none()
                        && doc.image.is_none()
                        && doc.folder.is_none()
                })
                .flat_map(|(_, doc)| (0..doc.buffer.lines()).map(move |i| (&doc.buffer, i))),
        );
        // Retain at most 100 detached words. Within a line, the last
        // occurrence determines order, as in the original popup.
        let mut budget = 4 * 1024 * 1024;
        for (buf, i) in lines.take(100_000) {
            if buf.len(i) > budget {
                break;
            }
            let line = buf.line(i);
            if line.len() > budget {
                break;
            }
            budget -= line.len();
            let mut fresh = HashMap::new();
            for (index, word) in line.split(|c: char| !is_word(c)).enumerate() {
                if word.is_empty()
                    || word.len() > MAX_WORD_BYTES
                    || word == prefix
                    || !word.starts_with(prefix)
                    || word.as_bytes()[0].is_ascii_digit()
                    || seen.contains(word)
                {
                    continue;
                }
                fresh.insert(word, index);
                if words.len() + fresh.len() >= MAX_WORDS {
                    break;
                }
            }
            let mut by_position: Vec<_> = fresh.into_iter().collect();
            by_position.sort_unstable_by_key(|&(_, at)| at);
            for (word, _) in by_position {
                seen.insert(word.to_owned());
                words.push(word.to_owned());
            }
            if words.len() >= MAX_WORDS {
                break;
            }
        }
        match words.len() {
            0 => {
                self.status = if prefix.is_empty() {
                    "No words to complete".into()
                } else {
                    format!("No completions for ‘{prefix}’")
                }
            }
            1 => self.accept(start, &words[0]),
            _ => {
                self.completion = Some(Completion::new(d, start, words));
                self.status.clear()
            }
        }
    }
    fn accept(&mut self, start: Pos, word: &str) {
        let v = self.layout().view;
        let d = self.doc_mut();
        d.begin(Edit::Other);
        d.cursor = d.buffer.replace(start, d.cursor, word);
        d.anchor = None;
        d.update_desired(v);
        self.ensure_visible();
    }
    /// Physical terminal cells above, below and at a text position.
    /// Context menus and completion share the same zoom and pan mapping.
    pub(super) fn text_anchor(
        &self,
        start: Pos,
        l: super::Layout,
    ) -> Option<(usize, usize, usize)> {
        let d = self.doc();
        Some(if let Some(v) = self.prose_view() {
            let (cw, ch) = self.caps.cell_size()?;
            let rows = v.visible();
            let line = rows
                .iter()
                .find(|r| r.line == start.line && r.layout.row_at(start.col) == r.index)
                .or_else(|| rows.first())?;
            let x = (line.row().x(start.col) / crate::prose::SCALE).max(0) as usize;
            let y = v.y.saturating_add_signed(line.y);
            (
                y / ch,
                (y + line.layout.height).div_ceil(ch),
                (v.left + x.saturating_sub(v.scroll_x())) / cw,
            )
        } else {
            let v = l.view;
            let target = d.row_at(start, v);
            let mut current = d.top;
            let mut y = l.top;
            let bottom = l.top + self.text_row_count(l);
            while current < target && y + 1 < bottom {
                let next = d.step_row(current, 1, v);
                if next == current {
                    break;
                }
                current = next;
                y += 1
            }
            let col = d.display(start, v.tab).saturating_sub(d.row_x(target, v));
            if let Some((cw, ch, tw, th)) = self.strip_metrics() {
                let top = (l.top * ch + (y - l.top) * th).saturating_sub(d.scroll_px.min(th - 1));
                (top / ch, (top + th).div_ceil(ch), l.left + col * tw / cw)
            } else {
                (y, y + 1, l.left + col)
            }
        })
    }

    /// The prefix, not the moving end of the typed word, anchors the
    /// popup. All front ends and mouse dispatch share the same rectangle.
    pub(crate) fn completion_rect(&self, cp: &Completion) -> Option<Rect> {
        let d = self.doc();
        if d.id != cp.doc || d.revision != cp.revision || d.readonly {
            return None;
        }
        let l = self.layout();
        let h = cp
            .words
            .len()
            .min(MAX_VISIBLE)
            .min(l.rows.saturating_sub(l.top + 3));
        if h == 0 || l.cols < 3 {
            return None;
        }
        let w = cp
            .words
            .iter()
            .take(50)
            .map(|s| width::cells(s))
            .max()
            .unwrap_or(0)
            .saturating_add(2)
            .max(12)
            .min(l.cols.saturating_sub(2).max(3));
        let (above, below, col) = self.text_anchor(cp.start, l)?;
        // A completion is a popup over the panel, just like a menu.
        let y = if below + h <= l.rows.saturating_sub(2) {
            below
        } else {
            above.saturating_sub(h).max(l.top)
        };
        Some(Rect {
            x: col.min(l.cols - w),
            y: y.min(l.rows.saturating_sub(h)),
            w,
            h,
        })
    }
    pub(super) fn completion_key(&mut self, key: Key) -> Vec<Effect> {
        let mut cp = self.completion.take().unwrap();
        let n = cp.words.len();
        let Some(rect) = self.completion_rect(&cp) else {
            return vec![];
        };
        match key {
            Key::Esc => return vec![],
            Key::Tab | Key::Enter => {
                self.accept(cp.start, &cp.words[cp.selected]);
                return vec![];
            }
            Key::Nav(Nav::Up | Nav::Down, _) | Key::Ctrl(' ') => {
                cp.selected = if matches!(key, Key::Nav(Nav::Up, _)) {
                    (cp.selected + n - 1) % n
                } else {
                    (cp.selected + 1) % n
                };
                cp.top = cp
                    .top
                    .min(cp.selected)
                    .max((cp.selected + 1).saturating_sub(rect.h));
            }
            Key::Mouse(m) => match m.button {
                Button::WheelDown => cp.top = (cp.top + 3).min(n.saturating_sub(rect.h)),
                Button::WheelUp => cp.top = cp.top.saturating_sub(3),
                Button::Left if m.pressed && !m.drag => {
                    if !rect.contains(m.x, m.y) {
                        return self.update(key);
                    }
                    let i = cp.top + (m.y - rect.y);
                    if let Some(word) = cp.words.get(i) {
                        self.accept(cp.start, word);
                        return vec![];
                    }
                }
                _ => (),
            },
            Key::Char(_) | Key::Backspace => {
                let effects = self.update(key);
                let d = self.doc();
                if d.cursor < cp.start
                    || d.cursor.line != cp.start.line
                    || d.cursor.col.saturating_sub(cp.start.col) > MAX_WORD_BYTES
                {
                    return effects;
                }
                let prefix = d.buffer.range(cp.start, d.cursor);
                cp.words
                    .retain(|w| w.starts_with(prefix.as_ref()) && *w != prefix);
                if cp.words.is_empty() {
                    return effects;
                }
                cp.selected = 0;
                cp.top = 0;
                cp.prefix = d.cursor.col - cp.start.col;
                cp.revision = d.revision;
            }
            _ => return self.update(key),
        }
        self.completion = Some(cp);
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer::Buffer,
        config::Config,
        input::{Mods, Mouse},
        render::{self, Screen},
    };

    fn editor(text: &str) -> Editor {
        let mut e = Editor::new(18, 40, Config::default());
        let mut d = Document::new(Buffer::new(text), Default::default());
        d.cursor = d.buffer.end();
        e.loaded(d);
        e
    }

    #[test]
    fn complete_cycles_scrolls_and_keeps_the_prefix_anchor() {
        let text = "ba0 ba1 ba2 ba3 ba4 ba5 ba6 ba7 ba8 ba9 ba10 ba11\n界 ba";
        let mut e = editor(text);
        e.update(Key::Ctrl(' '));
        let popup = e.completion_rect(e.completion.as_ref().unwrap()).unwrap();
        assert_eq!(popup.x, e.layout().left + 3);
        for _ in 0..9 {
            e.update(Key::Ctrl(' '));
        }
        let cp = e.completion.as_ref().unwrap();
        assert_eq!((cp.selected, cp.top), (9, 2));
        let mouse = |b, offset| {
            Key::Mouse(Mouse {
                x: popup.x + 3,
                y: popup.y + offset,
                button: b,
                pressed: true,
                drag: false,
                mods: Mods::default(),
                clicks: 1,
            })
        };
        e.update(mouse(Button::WheelDown, 0));
        assert_eq!(e.completion.as_ref().unwrap().top, 4);
        e.update(mouse(Button::Left, 1));
        assert!(e.completion.is_none());
        assert_eq!(e.doc().buffer.line(1), "界 ba5");
        e.update(Key::Ctrl('z'));
        assert_eq!(e.doc().buffer.text(), text);
    }
    #[test]
    fn wrapped_popup_draws_and_accepts_the_same_row() {
        let mut e = editor("bandit bank banana\n0123456789 0123456789 0123456789 0123456789 界 ba");
        e.config.wrap = true;
        e.config.numbers = true;
        e.ensure_visible();
        e.update(Key::Ctrl(' '));
        let cp = e.completion.as_ref().unwrap();
        let r = e.completion_rect(cp).unwrap();
        let mut screen = Screen::default();
        render::draw(&e, &mut screen);
        assert!(screen.line_text(r.y + 1).contains("bank"));
        e.update(Key::Mouse(Mouse {
            x: r.x + 2,
            y: r.y + 1,
            button: Button::Left,
            pressed: true,
            drag: false,
            mods: Mods::default(),
            clicks: 1,
        }));
        assert!(e.doc().buffer.line(1).ends_with("界 bank"));
    }
    #[test]
    fn excludes_hidden_grids_and_stale_candidates() {
        let mut e = editor("basil barley basil\nba");
        e.update(Key::Ctrl(' '));
        assert_eq!(e.completion.as_ref().unwrap().words, ["barley", "basil"]);
        e.doc_mut().revision += 1;
        e.update(Key::Enter);
        assert_eq!(e.doc().buffer.line(1), "ba");
        let mut sheet = Document::new(Buffer::new("xylophone,xyz"), Default::default());
        sheet.path = Some("data.csv".into());
        e.loaded(sheet);
        e.update(Key::Ctrl('n'));
        e.update(Key::Paste("xy".into()));
        e.update(Key::Ctrl(' '));
        assert!(e.completion.is_none());
        assert_eq!(e.doc().buffer.text(), "xy");
        e.update(Key::Paste(" basil".into()));
        e.update(Key::Backspace);
        e.update(Key::Ctrl(' '));
        assert_eq!(e.doc().buffer.text(), "xy basil");
    }
    #[test]
    fn prefix_budget_is_applied_before_copying_the_line() {
        let mut e = editor(&"s".repeat(2_000_000));
        e.update(Key::Ctrl(' '));
        assert!(e.completion.is_none() && e.status.contains("too long"));
    }
}
