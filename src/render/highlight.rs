//! Cache visible runs and a bounded set of exact line-start states. On
//! distant jumps a short local estimate can be displayed immediately. Only
//! a scan from a verified checkpoint may seed more checkpoints.
use crate::{
    buffer::Buffer,
    syntax::{LINE_LIMIT, Lang, Run, State, lex},
};
use std::collections::BTreeMap;

const CHECKPOINTS: usize = 8192;
const STRIDE: usize = 64;
const LOOKBACK: usize = 4096;
const CHARACTER_BUDGET: usize = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub theme: super::theme::Theme,
    pub view: crate::document::Viewport,
    pub left: usize,
    pub end: usize,
    pub markers: bool,
}

pub(super) struct Painted {
    pub view: View,
    pub cells: std::sync::Arc<[super::Cell]>,
    pub extent: (usize, bool),
}

#[derive(Default)]
struct Line {
    source: String,
    start: State,
    end: State,
    runs: Vec<Run>,
    // At most one cached visual row for a visible source line, even
    // while scrolling through thousands of wrapped fragments.
    painted: Option<Painted>,
    // Only an exact prefix can seed a jump. A cached transition can
    // still be reused after an edit when both its inputs match.
    verified: bool,
    #[cfg(test)]
    scans: usize,
}

#[derive(Default)]
pub struct Highlight {
    pub(super) picture: Option<super::image::Cached>,
    lang: Lang,
    buffer: Option<Buffer>,
    checkpoints: BTreeMap<usize, State>,
    visible: BTreeMap<usize, Line>,
    state: State,
    previous: Option<usize>,
    scratch: Vec<Run>,
    pending: Option<Gap>,
    anchor: Option<(usize, State)>,
}

#[derive(Clone, Copy)]
struct Gap {
    start: usize,
    state: State,
    top: usize,
}

#[derive(Clone)]
pub(crate) struct Request {
    gap: Gap,
    lang: Lang,
    buffer: Buffer,
}

pub(crate) type Answer = Vec<(usize, State)>;

impl Request {
    /// Traverse rope chunks once. Carry at most one highlightable line
    /// over a leaf boundary. Skip oversize lines without joining them.
    pub(crate) fn run(&self, stop: impl Fn() -> bool) -> Option<Answer> {
        let Gap {
            start,
            state: mut current,
            top,
        } = self.gap;
        let stride = (top - start)
            .div_ceil(CHECKPOINTS / 2)
            .next_power_of_two()
            .max(STRIDE);
        let mut points = Vec::new();
        let mut runs = Vec::new();
        let mut carry = String::new();
        let mut skip = false;
        let mut index = start;
        for chunk in self.buffer.complete_chunks(start, top) {
            if stop() {
                return None;
            }
            for piece in chunk.split_inclusive('\n') {
                let Some(line) = piece.strip_suffix('\n') else {
                    skip |= carry.len() + piece.len() > 4 * LINE_LIMIT;
                    if !skip {
                        carry.push_str(piece)
                    }
                    continue;
                };
                if !skip {
                    if carry.is_empty() {
                        current = lex(self.lang, current, line, &mut runs);
                    } else {
                        carry.push_str(line);
                        current = lex(self.lang, current, &carry, &mut runs);
                    }
                }
                carry.clear();
                skip = false;
                index += 1;
                if index.is_multiple_of(stride) {
                    points.push((index, current))
                }
            }
        }
        debug_assert_eq!(index, top);
        if !top.is_multiple_of(stride) {
            points.push((top, current))
        }
        if stop() { None } else { Some(points) }
    }
}

impl Highlight {
    #[cfg(test)]
    pub(super) fn cached_runs(&self, index: usize) -> Option<(*const Run, usize)> {
        self.visible
            .get(&index)
            .filter(|v| !v.runs.is_empty())
            .map(|v| (v.runs.as_ptr(), v.scans))
    }

    #[cfg(test)]
    pub(crate) fn retains_buffer(&self) -> bool {
        self.buffer.is_some()
    }

    #[cfg(test)]
    pub(crate) fn coverage(&self) -> usize {
        self.visible.values().filter(|line| line.verified).count()
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> State {
        self.state
    }

    pub(crate) fn request(&self) -> Option<Request> {
        Some(Request {
            gap: self.pending?,
            lang: self.lang,
            buffer: self.buffer.as_ref()?.clone(),
        })
    }

    /// An edit below the scan cannot change its answer. Staying on the
    /// same document number alone does not establish that fact.
    pub(crate) fn relevant(&self, r: &Request) -> bool {
        self.pending.is_some_and(|gap| {
            r.lang == self.lang
                && r.gap.top > gap.start
                && r.gap.top <= gap.top
                && self
                    .buffer
                    .as_ref()
                    .is_some_and(|b| b.shared_lines(&r.buffer) >= r.gap.top)
        })
    }

    pub(crate) fn accept(&mut self, request: &Request, points: Answer) -> bool {
        if !self.relevant(request) {
            return false;
        }
        if self.checkpoints.len() + points.len() > CHECKPOINTS {
            self.checkpoints.clear()
        }
        self.checkpoints.extend(points);
        self.visible.clear();
        self.anchor = None;
        self.pending = None;
        true
    }

    /// Refresh a prefix of an unversioned snapshot. Reuse only the
    /// consecutive transitions proved identical in source and lexer state.
    /// A snapshot consumer can afford a bounded suffix comparison. Live
    /// editor frames always use `begin` and discard off-screen entries.
    pub fn begin_snapshot(&mut self, lang: Lang, b: &Buffer, end: usize) {
        let end = end.min(b.lines());
        let tail = if b.bytes() <= CHARACTER_BUDGET && b.lines() <= CHECKPOINTS && lang == self.lang
        {
            self.visible
                .last_key_value()
                .map_or(0, |(&i, _)| (i + 1).min(b.lines()))
        } else {
            0
        };
        self.begin(lang, b, 0, end.max(tail));
        if tail <= end || lang == Lang::Plain {
            return;
        }
        for i in 0..end {
            self.line(b, i);
        }
        let mut state = self.state;
        let mut verified = end;
        for i in end..tail {
            let Some(line) = self.visible.get_mut(&i) else {
                break;
            };
            if line.start != state || b.len(i) > LINE_LIMIT || b.line(i) != line.source {
                break;
            }
            state = line.end;
            line.verified = true;
            verified = i + 1;
        }
        self.visible.split_off(&verified);
        self.state = State::Normal;
        self.previous = None;
    }

    pub fn begin(&mut self, lang: Lang, b: &Buffer, top: usize, height: usize) {
        self.picture = None;
        if lang != self.lang {
            *self = Self {
                lang,
                ..Self::default()
            };
        }
        if lang == Lang::Plain {
            return;
        }
        let top = top.min(b.lines() - 1);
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
        let reuse = if verified >= top {
            self.anchor
                .filter(|&(line, _)| line == top)
                .map(|(_, st)| st)
                .or_else(|| {
                    self.visible
                        .get(&top)
                        .filter(|l| l.verified)
                        .map(|l| l.start)
                })
        } else {
            None
        };
        // A wrapped viewport can retain rows that were not visited on
        // the last frame. Invalidate their start states as seek targets,
        // but keep the bounded (source, state) -> (runs, end) transitions.
        self.visible.retain(|&i, line| {
            line.verified &= i <= verified;
            (top..top.saturating_add(height)).contains(&i)
        });
        if let Some(state) = reuse {
            if let Some(p) = self.pending.as_mut() {
                p.top = top;
            }
            self.state = state;
        } else if matches!(lang, Lang::Csv | Lang::Archive | Lang::Rtf) {
            self.state = State::Normal;
        } else {
            self.seek(b, top);
        }
        self.anchor = Some((top, self.state));
    }

    fn seek(&mut self, b: &Buffer, top: usize) {
        let (&line, &state) = self
            .checkpoints
            .range(..=top)
            .next_back()
            .unwrap_or((&0, &State::Normal));
        let mut start = top;
        let mut budget = CHARACTER_BUDGET;
        let window = if top - line > LOOKBACK {
            STRIDE
        } else {
            LOOKBACK
        };
        while start > line && top - start < window {
            let n = b.len(start - 1);
            if n <= LINE_LIMIT {
                if n > budget {
                    break;
                }
                budget -= n;
            }
            start -= 1;
        }
        self.pending = (start != line).then_some(Gap {
            start: line,
            state,
            top,
        });
        self.state = if start == line { state } else { State::Normal };
        for i in start..top {
            if b.len(i) <= LINE_LIMIT {
                self.state = lex(self.lang, self.state, &b.line(i), &mut self.scratch);
            }
            self.remember(i + 1);
        }
    }

    fn remember(&mut self, i: usize) {
        if self.pending.is_none() && i.is_multiple_of(STRIDE) {
            if self.checkpoints.len() >= CHECKPOINTS {
                self.checkpoints.clear()
            }
            self.checkpoints.insert(i, self.state);
        }
    }

    pub(super) fn painted(&self, i: usize) -> Option<&Painted> {
        self.visible.get(&i)?.painted.as_ref()
    }

    pub(super) fn remember_row(
        &mut self,
        i: usize,
        view: View,
        cells: &[super::Cell],
        extent: (usize, bool),
    ) {
        if let Some(line) = self.visible.get_mut(&i) {
            line.painted = Some(Painted {
                view,
                cells: cells.into(),
                extent,
            });
        }
    }

    pub fn line(&mut self, b: &Buffer, i: usize) -> &[Run] {
        if self.lang == Lang::Plain || b.len(i) > LINE_LIMIT {
            return &[];
        }
        if self.previous == Some(i) {
            return &self.visible[&i].runs;
        }
        self.remember(i);
        self.previous = Some(i);
        let line = self.visible.entry(i).or_default();
        let source = b.line(i);
        if source != line.source || self.state != line.start {
            #[cfg(test)]
            {
                line.scans += 1;
            }
            line.painted = None;
            line.source.clear();
            line.source.push_str(&source);
            line.start = self.state;
            line.end = lex(self.lang, self.state, &source, &mut line.runs);
        }
        line.verified = self.pending.is_none();
        self.state = line.end;
        &line.runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{buffer::Pos, syntax::Token};

    fn verify(cache: &mut Highlight, lang: Lang, b: &Buffer, top: usize, len: usize) {
        cache.begin(lang, b, top, len);
        if let Some(request) = cache.request() {
            let result = request.run(|| false).unwrap();
            assert!(cache.accept(&request, result));
            cache.begin(lang, b, top, len)
        }
        assert!(cache.request().is_none());
        let mut state = State::Normal;
        let mut reference = vec![];
        for line in 0..(top + len).min(b.lines()) {
            state = lex(lang, state, &b.line(line), &mut reference);
            if line >= top {
                for _ in 0..2 {
                    let got = cache.line(b, line);
                    assert_eq!(got, reference, "{lang:?} line {line}");
                    assert_eq!(cache.state, state);
                }
            }
        }
    }
    #[test]
    fn distant_jump_is_repaired_and_newer_text_wins() {
        let mut cache = Highlight::default();
        let mut b = Buffer::new(&format!(
            "SELECT /*\n{}{}\nSELECT x",
            "body\n".repeat(10000),
            "界".repeat(LINE_LIMIT + 8)
        ));
        let top = b.lines() - 1;
        cache.begin(Lang::Sql, &b, top, 10);
        let req = cache.request().unwrap();
        assert!(req.run(|| true).is_none());
        let _ = cache.line(&b, top);
        assert!(cache.checkpoints.is_empty());
        let answer = req.run(|| false).unwrap();
        assert!(cache.accept(&req, answer));
        verify(&mut cache, Lang::Sql, &b, top, 10);
        assert_eq!(cache.line(&b, top)[0].token, Token::Comment);
        b.replace(Pos::start(1), Pos::start(1), "*/");
        verify(&mut cache, Lang::Sql, &b, top, 10);
        assert_eq!(cache.line(&b, top)[0].token, Token::Keyword);
        b.replace(Pos::start(1), Pos::new(1, 2), "");
        cache.begin(Lang::Sql, &b, top, 10);
        let old = cache.request().unwrap();
        let answer = old.run(|| false).unwrap();
        b.replace(Pos::start(2), Pos::start(2), "*/");
        cache.begin(Lang::Sql, &b, top, 10);
        assert!(!cache.accept(&old, answer));
        verify(&mut cache, Lang::Sql, &b, top, 10);
        assert_eq!(cache.line(&b, top)[0].token, Token::Keyword);
    }

    #[test]
    fn recheck_state_without_relexing_unchanged_wide_lines() {
        let mut cache = Highlight::default();
        let row = "const k = obj.prop || 0; ".repeat(120) + "\n";
        let mut b = Buffer::new(&format!("start\n{}*/\nend", row.repeat(20)));
        verify(&mut cache, Lang::Js, &b, 0, 24);
        for _ in 0..6 {
            b.replace(Pos::ZERO, Pos::ZERO, "x");
            verify(&mut cache, Lang::Js, &b, 0, 24);
        }
        assert_eq!(cache.visible[&0].scans, 7);
        assert_eq!(cache.visible[&20].scans, 1);
        b.replace(Pos::ZERO, Pos::ZERO, "/*");
        cache.begin(Lang::Js, &b, 0, 24);
        cache.line(&b, 0);
        assert!(!cache.visible[&20].verified);
        // Jump to an unvisited cached row after the prefix changed.
        verify(&mut cache, Lang::Js, &b, 20, 3);
        assert_eq!(cache.visible[&20].scans, 2);
        assert_eq!(cache.visible[&22].scans, 1);
    }

    #[test]
    fn checkpoint_invalidation_survives_changes_in_wrap_and_height() {
        let mut cache = Highlight::default();
        let mut b = Buffer::new(&"x = 1\n".repeat(2500));
        let mut seed = 112277usize;
        for _ in 0..160 {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fffffff;
            let i = seed % 1737;
            let text = ["x = 1", "'''", "\"\"\"", "def f():", "# test", "s = 'x'"][seed % 6];
            match (seed / 15) % 3 {
                0 => b.replace(Pos::start(i), b.eol(i), text),
                1 => b.replace(Pos::start(i), Pos::start(i), &format!("{text}\n")),
                _ => b.replace(Pos::start(i), Pos::start(i + 1), ""),
            };
            verify(
                &mut cache,
                Lang::Python,
                &b,
                (seed / 123) % 2300,
                1 + seed % 48,
            );
        }
    }

    #[test]
    fn long_lines_pass_state_through_without_materialising_a_prefix() {
        let mut cache = Highlight::default();
        let mut b = Buffer::new(&format!("/*\n{}*/\nselect", "x".repeat(2000000)));
        verify(&mut cache, Lang::Sql, &b, 2, 1);
        assert_eq!(cache.state, State::Block(1));
        b.replace(Pos::start(0), b.eol(0), "");
        verify(&mut cache, Lang::Sql, &b, 2, 1);
        assert_eq!(cache.state, State::Normal);
    }
}
