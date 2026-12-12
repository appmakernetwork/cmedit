//! Cache only the visible token runs and a bounded set of recovery points for
//! multi-line syntax. No retained line slice keeps an unrelated file alive.
use super::Style;
use crate::{
    buffer::Buffer,
    syntax::{LINE_LIMIT, Lang, Run, State, Token, lex},
};
use std::collections::BTreeMap;

#[derive(Default)]
struct Line {
    source: String,
    start: State,
    end: State,
    runs: Vec<Run>,
}

#[derive(Default)]
pub(super) struct Highlight {
    lang: Lang,
    buffer: Option<Buffer>,
    checkpoints: BTreeMap<usize, State>,
    visible: BTreeMap<usize, Line>,
    state: State,
    previous: Option<usize>,
    scratch: Vec<Run>,
}

impl Highlight {
    pub fn begin(&mut self, lang: Lang, b: &Buffer, top: usize, height: usize) {
        if lang != self.lang {
            *self = Self {
                lang,
                ..Self::default()
            };
        }
        if lang == Lang::Plain {
            return;
        }
        let verified = self.buffer.as_ref().map_or(0, |old| old.shared_lines(b));
        if self
            .checkpoints
            .last_key_value()
            .is_some_and(|(&line, _)| line > verified)
        {
            self.checkpoints.split_off(&(verified + 1));
        }
        self.buffer = Some(b.clone());
        self.previous = None;
        self.visible
            .retain(|&i, _| (top..top + height).contains(&i));
        // Bound a cold jump. If the distant prefix is unknown, warm up the
        // scanner from nearby lines instead of blocking on an entire file.
        let (&line, &state) = self
            .checkpoints
            .range(..=top)
            .next_back()
            .unwrap_or((&0, &State::Normal));
        let mut start = top;
        let mut budget = 256 * 1024;
        while start > line && top - start < 4096 {
            let n = b.len(start - 1);
            if n > budget {
                break;
            }
            budget -= n;
            start -= 1;
        }
        self.state = if start == line { state } else { State::Normal };
        for i in start..top {
            if b.len(i) <= LINE_LIMIT {
                self.state = lex(lang, self.state, &b.line(i), &mut self.scratch);
            }
            if i % 64 == 63 && start == line {
                self.checkpoints.insert(i + 1, self.state);
            }
        }
        if self.checkpoints.len() > 8192 {
            self.checkpoints.clear()
        }
    }

    pub fn line(&mut self, b: &Buffer, i: usize) -> &[Run] {
        if self.lang == Lang::Plain || b.len(i) > LINE_LIMIT {
            return &[];
        }
        if self.previous == Some(i) {
            return &self.visible[&i].runs;
        }
        if i.is_multiple_of(64) {
            self.checkpoints.insert(i, self.state);
        }
        self.previous = Some(i);
        let line = self.visible.entry(i).or_default();
        let source = b.line(i);
        if source != line.source || self.state != line.start {
            line.source.clear();
            line.source.push_str(&source);
            line.start = self.state;
            line.end = lex(self.lang, self.state, &source, &mut line.runs);
        }
        self.state = line.end;
        &line.runs
    }
}

pub(super) fn style(token: Token) -> Style {
    match token {
        Token::Text => Style::Text,
        Token::Str => Style::String,
        Token::Keyword => Style::Keyword,
        Token::Type => Style::Type,
        Token::Builtin | Token::Decorator => Style::Operator,
        Token::Number => Style::Number,
        Token::Comment => Style::Comment,
    }
}
