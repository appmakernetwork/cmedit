use super::{Editor, Effect};
use crate::{
    buffer::{Pos, is_word},
    document::{Document, Edit},
    input::{Key, Nav},
    syntax::Lang,
};
use std::collections::HashSet;

pub struct Completion {
    pub start: Pos,
    pub words: Vec<String>,
    pub selected: usize,
}

impl Document {
    pub fn toggle_comment(&mut self) -> bool {
        let lang = Lang::path(self.path.as_deref());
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
        let pre = d.buffer.range(Pos::start(p.line), p);
        let prefix = pre.rsplit(|c: char| !is_word(c)).next().unwrap_or("");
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
                .filter(|(i, _)| *i != self.active)
                .flat_map(|(_, doc)| (0..doc.buffer.lines()).map(move |i| (&doc.buffer, i))),
        );
        // The line and candidate caps mirror the original. Also cap bytes
        // scanned, so one giant generated file cannot monopolize the UI.
        let mut budget = 4 * 1024 * 1024;
        'outer: for (buf, i) in lines.take(100_000) {
            if buf.len(i) > budget {
                break;
            }
            budget -= buf.len(i);
            let line = buf.line(i);
            for word in line.split(|c: char| !is_word(c)) {
                if word.len() > 4096
                    || word.is_empty()
                    || !word.starts_with(prefix)
                    || word == prefix
                    || word.starts_with(|c: char| c.is_ascii_digit())
                {
                    continue;
                }
                if seen.insert(word.to_owned()) {
                    words.push(word.to_owned())
                }
                if words.len() == 100 {
                    break 'outer;
                }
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
                self.completion = Some(Completion {
                    start,
                    words,
                    selected: 0,
                })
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
        d.ensure_visible(v);
    }
    pub(super) fn completion_key(&mut self, key: Key) -> Vec<Effect> {
        let mut cp = self.completion.take().unwrap();
        let n = cp.words.len();
        match key {
            Key::Esc => return vec![],
            Key::Tab | Key::Enter => {
                self.accept(cp.start, &cp.words[cp.selected]);
                return vec![];
            }
            Key::Nav(Nav::Up, _) => cp.selected = (cp.selected + n - 1) % n,
            Key::Nav(Nav::Down, _) => cp.selected = (cp.selected + 1) % n,
            Key::Char(_) | Key::Backspace => {
                let effects = self.update(key);
                let d = self.doc();
                if d.cursor < cp.start || d.cursor.line != cp.start.line {
                    return effects;
                }
                let prefix = d.buffer.range(cp.start, d.cursor);
                cp.words
                    .retain(|w| w.starts_with(prefix.as_ref()) && *w != prefix);
                if cp.words.is_empty() {
                    return effects;
                }
                cp.selected = 0;
            }
            _ => return self.update(key),
        }
        self.completion = Some(cp);
        vec![]
    }
}
