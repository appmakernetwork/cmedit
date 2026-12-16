//! OSC 133 command boundaries and OSC 633 command lines. A program can print
//! arbitrary marks. Only a complete line carrying this terminal's own nonce
//! may become eligible for explicit Rerun on Save.
use super::{Point, Tab};
use std::collections::VecDeque;

const LIMIT: usize = 200;
#[derive(Default)]
pub struct Blocks {
    nonce: Option<String>,
    limit: Option<usize>,
    pending: Option<(String, bool)>,
    pub rows: VecDeque<Block>,
    pub finished: u64,
    pub reported: u64,
    pub jump: Option<usize>,
    pub rerunning: bool,
}
#[derive(Default)]
pub struct Block {
    pub prompt: usize,
    pub input: Option<Point>,
    pub output: Option<usize>,
    pub end: Option<usize>,
    pub command: String,
    pub exit: Option<i32>,
    pub started: u64,
    pub elapsed: Option<u64>,
    pub trusted: bool,
}
impl Block {
    pub fn badge(&self) -> char {
        match self.exit {
            Some(0) => '✓',
            Some(_) => '✗',
            None if self.output.is_some() && self.end.is_none() => '●',
            None => ' ',
        }
    }
    pub fn label(&self) -> String {
        self.label_at(None)
    }
    pub fn label_at(&self, current: Option<&super::Run>) -> String {
        let mut text = if self.command.is_empty() {
            "Command".to_owned()
        } else {
            self.command.clone()
        };
        if !self.trusted && !self.command.is_empty() {
            text.push_str(" (unverified)");
        }
        if let Some(code) = self.exit {
            text.push_str(&format!(" · exit {code}"));
        }
        if let Some(ms) = self.elapsed {
            text.push_str(&format!(" · {}", super::stats::duration(ms)));
        } else if self.output.is_some() && self.end.is_none() {
            text.push_str(" · running");
            if let Some(r) = current.filter(|r| r.line == self.output) {
                text.push(' ');
                text.push_str(&r.duration());
            }
        }
        text
    }
}
fn unescape(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.as_bytes();
    while let Some((&b, rest)) = bytes.split_first() {
        bytes = rest;
        if b == b'\\' {
            if let Some(s) = bytes.strip_prefix(b"\\") {
                out.push(b);
                bytes = s;
                continue;
            }
            if let [b'x', a, b, tail @ ..] = bytes
                && let (Some(i), Some(j)) = ((*a as char).to_digit(16), (*b as char).to_digit(16))
            {
                out.push((i * 16 + j) as u8);
                bytes = tail;
                continue;
            }
        }
        out.push(b)
    }
    String::from_utf8_lossy(&out).into_owned()
}
impl Blocks {
    pub fn authenticate(&mut self, nonce: String) {
        self.nonce = Some(nonce)
    }
    pub fn gutter(&self) -> usize {
        usize::from(self.nonce.is_some())
    }
    pub fn completed(&self) -> Option<&Block> {
        self.rows.iter().find(|b| b.end.is_some())
    }
    pub fn set_limit(&mut self, n: usize) {
        let limit = n.clamp(1, LIMIT);
        self.rows.truncate(limit);
        self.limit = Some(limit);
    }
    fn start(&mut self, y: usize) {
        self.rows.truncate(self.limit.unwrap_or(LIMIT) - 1);
        self.rows.push_front(Block {
            prompt: y,
            ..Default::default()
        });
    }
    pub fn mark(&mut self, line: usize, col: usize, kind: char, value: &str) {
        self.mark_at(line, col, kind, value, 0)
    }
    pub(super) fn mark_at(&mut self, line: usize, col: usize, kind: char, value: &str, ms: u64) {
        match kind {
            'A' => {
                self.pending = None;
                if let Some(last) = self.rows.front_mut() {
                    if last.output.is_none() {
                        self.rows.pop_front();
                    } else if last.end.is_none() {
                        last.elapsed = Some(ms.saturating_sub(last.started));
                        last.end = Some(line)
                    }
                }
                self.start(line)
            }
            'B' => {
                if self.rows.front().is_none_or(|b| b.output.is_some()) {
                    self.start(line)
                }
                self.rows[0].input = Some((line, col))
            }
            'E' => {
                let (raw, token) = value.split_once(';').unwrap_or((value, ""));
                let token = token.split(';').next().unwrap_or_default();
                let cmd = unescape(raw);
                let trusted = self.nonce.as_deref() == Some(token)
                    && !token.is_empty()
                    && !cmd.is_empty()
                    && !cmd.contains(char::is_control)
                    && cmd.len() <= 2000;
                self.pending = Some((cmd.chars().take(2000).collect(), trusted))
            }
            'C' => {
                if self.rows.front().is_none_or(|b| b.output.is_some()) {
                    self.start(line)
                }
                let b = &mut self.rows[0];
                b.output = Some(line);
                b.started = ms;
                (b.command, b.trusted) = self.pending.take().unwrap_or_default();
            }
            'D' => {
                self.pending = None;
                if let Some(b) = self.rows.front_mut()
                    && let Some(out) = b.output
                    && b.end.is_none()
                {
                    b.end = Some(line.max(out));
                    b.elapsed = Some(ms.saturating_sub(b.started));
                    b.exit = value.split(';').next().and_then(|s| s.parse().ok());
                    self.finished += 1;
                }
            }
            _ => {}
        }
    }
}
impl Tab {
    pub fn empty_prompt(&self) -> bool {
        self.exit.is_none()
            && self.stats.job.is_none()
            && !self.vt.alternate()
            && self.blocks.rows.front().is_some_and(|b| {
                b.output.is_none()
                    && b.input.is_some()
                    && self.vt.cursor().map(|(y, x)| (self.vt.live_top() + y, x)) == b.input
                    && b.input.is_some_and(|(y, x)| {
                        self.vt
                            .cells(y)
                            .is_some_and(|cells| cells.iter().skip(x).all(|g| g.ch == ' '))
                    })
            })
    }
    pub fn command_jump(&mut self, back: bool) -> Option<String> {
        if self.vt.alternate() {
            return None;
        }
        let start = self.blocks.jump.unwrap_or_else(|| {
            if self.offset == 0 {
                self.vt.live_top() + self.vt.rows()
            } else {
                self.top()
            }
        });
        let mut iter = self
            .blocks
            .rows
            .iter()
            .filter(|b| b.output.is_some() && b.prompt >= self.vt.first());
        let target = if back {
            iter.find(|b| b.prompt < start)
        } else {
            iter.rev().find(|b| b.prompt > start)
        };
        let Some(b) = target else {
            if back {
                return Some("No earlier command in the scrollback".into());
            }
            self.blocks.jump = None;
            self.offset = 0;
            return Some("The latest command".into());
        };
        self.offset = self.vt.live_top().saturating_sub(b.prompt);
        self.blocks.jump = Some(b.prompt);
        Some(b.label_at(self.stats.job.as_ref()))
    }
    pub fn last_output(&self, limit: usize) -> Option<String> {
        let block = self.blocks.completed()?;
        let end = block.end?;
        let start = block
            .output?
            .max(end.saturating_sub(limit))
            .max(self.vt.first());
        if start >= end || self.vt.alternate() {
            return None;
        }
        Some(self.vt.range((start, 0), (end - 1, self.vt.cols())))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_only_become_eligible_with_the_matching_token() {
        let mut b = Blocks::default();
        b.authenticate("correct".into());
        for (s, ok) in [
            ("bad", false),
            ("bad;other", false),
            ("bad;other;correct", false),
            ("bad\\x0d;correct", false),
            ("cmd\\x3b hi;correct", true),
        ] {
            b.mark(0, 0, 'A', "");
            b.mark(0, 7, 'B', "");
            b.mark(1, 0, 'E', s);
            b.mark(1, 0, 'C', "");
            b.mark(2, 0, 'D', "1");
            assert_eq!(b.completed().unwrap().trusted, ok);
        }
        assert_eq!(b.completed().unwrap().command, "cmd; hi");
        for i in 0..400 {
            b.mark(i, 0, 'A', "");
            b.mark(i, 0, 'C', "");
            b.mark(i, 0, 'D', "0");
        }
        assert_eq!(b.rows.len(), LIMIT)
    }
}
