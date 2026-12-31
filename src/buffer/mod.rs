//! Non-empty logical lines, with zero-based character positions. The optional
//! final file terminator belongs to the document's file format, not its text.
mod geometry;
mod rope;
use crate::width::break_space;
pub(crate) use geometry::Query as WrapQuery;
use rope::Rope;
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, Ord, PartialOrd, Eq, PartialEq)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub const ZERO: Self = Self::new(0, 0);
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
    pub const fn start(line: usize) -> Self {
        Self::new(line, 0)
    }
}

#[derive(Debug)]
pub struct Buffer(Rope, std::sync::Mutex<Option<Box<geometry::Cache>>>);

impl Clone for Buffer {
    fn clone(&self) -> Self {
        Self(self.0.clone(), Default::default())
    }
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new("")
    }
}

impl PartialEq for Buffer {
    fn eq(&self, rhs: &Self) -> bool {
        self.0.same(&rhs.0)
    }
}
impl Eq for Buffer {}

pub fn normalize(s: &str) -> Cow<'_, str> {
    if !s.contains('\r') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    normalize_into(s, &mut out);
    Cow::Owned(out)
}

fn normalize_into(s: &str, out: &mut String) {
    let mut iter = s.split('\r');
    out.push_str(iter.next().unwrap());
    for piece in iter {
        out.push('\n');
        out.push_str(piece.strip_prefix('\n').unwrap_or(piece));
    }
}

pub fn byte_at(s: &str, col: usize) -> usize {
    if col >= s.len() {
        return s.len();
    }
    s.char_indices().nth(col).map_or(s.len(), |(i, _)| i)
}

fn class(c: char) -> u8 {
    if break_space(c) {
        0
    } else if is_word(c) {
        1
    } else {
        2
    }
}
pub use crate::characters::is_word;

#[derive(Default)]
pub(crate) struct Builder(rope::Builder);
impl Builder {
    pub(crate) fn push(&mut self, normalized: &str) {
        self.0.push(normalized)
    }
    pub(crate) fn push_chunk(&mut self, text: String) {
        self.0.push_chunk(text)
    }
    /// In-memory text, preserving all line breaks, including the last.
    pub(crate) fn into_buffer(self) -> Buffer {
        Buffer(self.0.into_rope(), Default::default())
    }
    pub(crate) fn finish(self) -> (Buffer, bool) {
        let (root, newline) = self.0.finish();
        (Buffer(root, Default::default()), newline)
    }
}

fn prepend_chunk(text: String, tail: Option<Rope>) -> Rope {
    let mut builder = rope::Builder::default();
    builder.push_chunk(text);
    let head = builder.into_rope();
    match tail {
        None => head,
        Some(tail) => Rope::join(head, tail),
    }
}

impl Buffer {
    /// Join independently searchable sections. Share their rope leaves,
    /// copying only at a short boundary that can be coalesced.
    pub(crate) fn sections<'a>(parts: impl IntoIterator<Item = &'a Self>) -> Self {
        let mut parts = parts.into_iter();
        let Some(first) = parts.next() else {
            return Self::default();
        };
        let sep = Rope::new("\n");
        let root = parts.fold(first.0.clone(), |a, b| {
            Rope::join(Rope::join(a, sep.clone()), b.0.clone())
        });
        Self(root, Default::default())
    }
    /// Internal text retains every newline. Use from_file for disk content.
    pub fn new(text: &str) -> Self {
        Self(Rope::new(&normalize(text)), Default::default())
    }
    /// Move a large paste or replacement into independently releasable
    /// chunks. Take the tail first so its storage can be returned as we
    /// go. A surviving leaf must not pin the whole paste after an edit.
    pub(crate) fn from_owned(mut text: String) -> Result<Self, &'static str> {
        const CHUNK: usize = 512 * 1024 - 64;
        if text.len() < 128 * 1024 {
            return Ok(Self::new(&text));
        }
        let mut tail = None;
        while text.len() > CHUNK {
            let mut cut = text.ceil_char_boundary(text.len() - CHUNK);
            if text.as_bytes()[cut - 1..].starts_with(b"\r\n") {
                cut += 1;
            }
            let mut part = String::new();
            part.try_reserve_exact(text.len() - cut)
                .map_err(|_| "Not enough memory to insert text")?;
            normalize_into(&text[cut..], &mut part);
            text.truncate(cut);
            // Build this part's line index in the space just released.
            // The next fallible chunk allocation now accounts for it.
            text.shrink_to_fit();
            tail = Some(prepend_chunk(part, tail));
        }
        if text.contains('\r') {
            text = normalize(&text).into_owned();
        } else {
            text.shrink_to_fit();
        }
        Ok(Self(prepend_chunk(text, tail), Default::default()))
    }
    /// Journals already contain the in-memory LF separators. A literal
    /// CR in a line is user data, even immediately before a separator.
    pub(crate) fn from_journal(text: &str) -> Self {
        Self(Rope::new(text), Default::default())
    }

    pub fn from_file(text: &str) -> (Self, bool) {
        let text = normalize(text);
        match text.strip_suffix('\n') {
            Some(body) => (Self(Rope::new(body), Default::default()), true),
            None => (Self(Rope::new(&text), Default::default()), false),
        }
    }

    pub fn lines(&self) -> usize {
        self.0.size().breaks + 1
    }
    /// Characters in the searchable stream, including hard line breaks.
    pub(crate) fn stream_len(&self) -> usize {
        self.0.size().chars
    }
    pub fn chars(&self) -> usize {
        self.0.size().chars - self.0.size().breaks
    }
    pub fn bytes(&self) -> usize {
        self.0.size().bytes
    }
    pub fn is_empty(&self) -> bool {
        self.bytes() == 0
    }
    pub fn text(&self) -> Cow<'_, str> {
        self.0.range(0, self.bytes())
    }
    pub fn chunks(&self) -> impl Iterator<Item = &str> {
        self.0.slices(0, self.bytes())
    }

    /// Visit logical rows in order, including a final empty row. Borrow
    /// lines within a leaf directly and join only split rows. Report
    /// over-limit lines as None so callers can skip or handle them without
    /// first building an unbounded temporary string. Check for cancellation
    /// even when a single line spans thousands of leaves.
    pub fn visit_lines(
        &self,
        byte_limit: usize,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(usize, Option<&str>) -> bool,
    ) -> bool {
        let mut partial = String::new();
        let mut too_long = false;
        let mut row = 0;
        for chunk in self.chunks() {
            if cancelled() {
                return false;
            }
            for piece in chunk.split_inclusive('\n') {
                let body = piece.strip_suffix('\n');
                let s = body.unwrap_or(piece);
                too_long |= partial.len() + s.len() > byte_limit;
                if body.is_none() {
                    if !too_long {
                        partial.push_str(s);
                    }
                    continue;
                }
                let line = if too_long {
                    None
                } else if partial.is_empty() {
                    Some(s)
                } else {
                    partial.push_str(s);
                    Some(partial.as_str())
                };
                if !visit(row, line) {
                    return false;
                }
                partial.clear();
                too_long = false;
                row += 1;
            }
        }
        debug_assert_eq!(row + 1, self.lines());
        !cancelled() && visit(row, (!too_long).then_some(&partial))
    }

    /// The complete lines in [start, end), including their terminating
    /// LF. Neither endpoint can pass the start of the final logical line.
    pub(crate) fn complete_chunks(&self, start: usize, end: usize) -> impl Iterator<Item = &str> {
        debug_assert!(start <= end && end < self.lines());
        self.0
            .slices(self.0.line_start(start).bytes, self.0.line_start(end).bytes)
    }

    pub(crate) fn line_start_byte(&self, i: usize) -> usize {
        self.0.line_start(i).bytes
    }

    pub(crate) fn line_end_byte(&self, i: usize) -> usize {
        if i < self.0.size().breaks {
            self.line_start_byte(i + 1) - 1
        } else {
            self.bytes()
        }
    }

    /// Byte indexes from a reader refer to this exact rope and always
    /// land on scalar boundaries. Translate without copying the line.
    pub(crate) fn byte_pos(&self, byte: usize) -> Pos {
        let (leaf, prefix) = self.0.at(byte);
        let head = &leaf[..byte - prefix.bytes];
        let line = prefix.breaks + head.bytes().filter(|&b| b == b'\n').count();
        let col = prefix.chars + head.chars().count() - self.0.line_start(line).chars;
        Pos::new(line, col)
    }

    pub(crate) fn byte_range(&self, start: usize, end: usize) -> Cow<'_, str> {
        debug_assert!(start <= end && end <= self.bytes());
        self.0.range(start, end)
    }

    pub(crate) fn byte_chars(&self, start: usize, end: usize) -> impl Iterator<Item = char> {
        self.0.slices(start, end).flat_map(str::chars)
    }

    /// A limit may land inside a multi-byte character. Round only that
    /// end down, before asking the rope to join any split leaves.
    pub(crate) fn byte_prefix(&self, start: usize, end: usize, limit: usize) -> Cow<'_, str> {
        if end - start <= limit {
            return self.byte_range(start, end);
        }
        let cutoff = start + limit;
        let (leaf, prefix) = self.0.at(cutoff);
        self.byte_range(
            start,
            prefix.bytes + leaf.floor_char_boundary(cutoff - prefix.bytes),
        )
    }

    fn line_bounds(&self, i: usize) -> (usize, usize) {
        (self.line_start_byte(i), self.line_end_byte(i))
    }

    pub fn line(&self, i: usize) -> Cow<'_, str> {
        let (start, end) = self.line_bounds(i);
        self.0.range(start, end)
    }

    pub fn len(&self, i: usize) -> usize {
        let start = self.0.line_start(i).chars;
        let end = if i < self.0.size().breaks {
            self.0.line_start(i + 1).chars - 1
        } else {
            self.0.size().chars
        };
        end - start
    }

    pub fn end(&self) -> Pos {
        self.eol(self.lines() - 1)
    }
    pub fn eol(&self, i: usize) -> Pos {
        Pos::new(i, self.len(i))
    }
    pub fn clamp(&self, p: Pos) -> Pos {
        let i = p.line.min(self.lines() - 1);
        Pos::new(i, p.col.min(self.len(i)))
    }
    pub(crate) fn byte(&self, p: Pos) -> usize {
        let start = self.0.line_start(p.line);
        if p.col == 0 {
            start.bytes
        } else {
            self.0.char_byte(start.chars + p.col)
        }
    }

    pub fn chars_from(&self, p: Pos) -> impl Iterator<Item = char> {
        let p = self.clamp(p);
        self.0
            .slices(self.byte(p), self.line_bounds(p.line).1)
            .flat_map(str::chars)
    }

    fn range_bytes(&self, a: Pos, b: Pos) -> (usize, usize) {
        let a = self.byte(self.clamp(a));
        let b = self.byte(self.clamp(b));
        (a.min(b), a.max(b))
    }

    pub fn range(&self, a: Pos, b: Pos) -> Cow<'_, str> {
        let (lo, hi) = self.range_bytes(a, b);
        self.0.range(lo, hi)
    }

    pub(crate) fn range_chars(&self, a: Pos, b: Pos) -> impl Iterator<Item = char> {
        let (lo, hi) = self.range_bytes(a, b);
        self.byte_chars(lo, hi)
    }

    /// A dialog must own its editable seed, even across rope leaves.
    pub(crate) fn copy_range(
        &self,
        a: Pos,
        b: Pos,
    ) -> Result<String, std::collections::TryReserveError> {
        let mut result = String::new();
        self.copy_into(a, b, &mut result, false)?;
        Ok(result)
    }

    /// Reserve before changing the old clipboard. Repeated copies of the
    /// same selection can reuse its storage, even on a constrained host.
    pub(crate) fn copy_into(
        &self,
        a: Pos,
        b: Pos,
        dest: &mut String,
        newline: bool,
    ) -> Result<(), std::collections::TryReserveError> {
        let (lo, hi) = self.range_bytes(a, b);
        let size = hi - lo + usize::from(newline);
        dest.try_reserve_exact(size.saturating_sub(dest.len()))?;
        dest.clear();
        dest.extend(self.0.slices(lo, hi));
        if newline {
            dest.push('\n');
        }
        if dest.capacity() > 512 * 1024 && size < dest.capacity() / 2 {
            dest.shrink_to_fit();
        }
        Ok(())
    }

    /// Atomically replace an ordered or reversed range. Return the insertion end.
    pub fn replace(&mut self, a: Pos, b: Pos, text: &str) -> Pos {
        let a = self.clamp(a);
        let b = self.clamp(b);
        let start = a.min(b);
        let end = a.max(b);
        let text = normalize(text);
        geometry::Cache::changed(self.1.get_mut().unwrap(), start);
        self.0.replace(self.byte(start), self.byte(end), &text);
        if let Some((_, last)) = text.rsplit_once('\n') {
            let count = text.as_bytes().iter().filter(|&&b| b == b'\n').count();
            Pos::new(start.line + count, last.chars().count())
        } else {
            Pos::new(start.line, start.col + text.chars().count())
        }
    }

    pub(crate) fn splice(&mut self, a: Pos, b: Pos, insert: Self) -> Pos {
        let start = self.clamp(a.min(b));
        let end = self.clamp(a.max(b));
        let cursor = self.offset(start) + insert.stream_len();
        geometry::Cache::changed(self.1.get_mut().unwrap(), start);
        self.0.splice(self.byte(start), self.byte(end), insert.0);
        self.pos(cursor)
    }

    pub fn left(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        if p.col > 0 {
            Pos::new(p.line, p.col - 1)
        } else if p.line > 0 {
            self.eol(p.line - 1)
        } else {
            Pos::ZERO
        }
    }
    pub fn right(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        if p.col < self.len(p.line) {
            Pos::new(p.line, p.col + 1)
        } else if p.line + 1 < self.lines() {
            Pos::start(p.line + 1)
        } else {
            p
        }
    }

    pub fn word_left(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        if p.col == 0 {
            return self.left(p);
        }
        let pre = self.range(Pos::start(p.line), p);
        let mut it = pre.chars().rev().peekable();
        let mut col = p.col;
        while it.next_if(|&c| break_space(c)).is_some() {
            col -= 1
        }
        if let Some(&first) = it.peek() {
            let kind = class(first);
            col -= it.take_while(|&c| class(c) == kind).count();
        }
        Pos::new(p.line, col)
    }

    pub fn word_right(&self, p: Pos) -> Pos {
        let p = self.clamp(p);
        let mut it = self.chars_from(p).peekable();
        let Some(&first) = it.peek() else {
            return self.right(p);
        };
        let mut col = p.col;
        let kind = class(first);
        while it.next_if(|&c| class(c) == kind).is_some() {
            col += 1
        }
        col += it.take_while(|&c| break_space(c)).count();
        Pos::new(p.line, col)
    }

    pub(crate) fn reader_word_range(&self, p: Pos) -> (Pos, Pos) {
        let word = |c: &char| !c.is_ascii() || c.is_ascii_alphanumeric() || *c == '_';
        let line = self.line(p.line);
        let (before, after) = line.split_at(byte_at(&line, p.col));
        let right = after.chars().take_while(word).count();
        if right == 0 {
            return (p, p);
        }
        let left = before.chars().rev().take_while(word).count();
        (
            Pos::new(p.line, p.col - left),
            Pos::new(p.line, p.col + right),
        )
    }
    pub fn word_range(&self, p: Pos) -> (Pos, Pos) {
        let p = self.clamp(p);
        let line = self.line(p.line);
        let (before, after) = line.split_at(byte_at(&line, p.col));
        let Some(c) = after.chars().next().or_else(|| before.chars().next_back()) else {
            return (p, p);
        };
        let kind = class(c);
        let start = p.col
            - before
                .chars()
                .rev()
                .take_while(|&c| class(c) == kind)
                .count();
        let end = p.col + after.chars().take_while(|&c| class(c) == kind).count();
        (Pos::new(p.line, start), Pos::new(p.line, end))
    }

    pub fn line_range(&self, p: Pos) -> (Pos, Pos) {
        let l = p.line.min(self.lines() - 1);
        (
            Pos::start(l),
            if l + 1 < self.lines() {
                Pos::start(l + 1)
            } else {
                self.end()
            },
        )
    }

    pub fn brackets(&self, p: Pos) -> Option<(Pos, Pos)> {
        const LIMIT: usize = 200_000;
        const PAIRS: &str = "()[]{}";
        let p = self.clamp(p);
        if self.len(p.line) > LIMIT {
            return None;
        }
        let (pos, k) = [p, Pos::new(p.line, p.col.saturating_sub(1))]
            .into_iter()
            .find_map(|q| Some((q, PAIRS.find(self.chars_from(q).next()?)?)))?;
        let open = PAIRS.as_bytes()[k] as char;
        let close = PAIRS.as_bytes()[k ^ 1] as char;
        let forward = k % 2 == 0;
        let mut depth = 1;
        let mut budget = LIMIT;
        let mut i = pos.line;
        loop {
            let lo = if forward && i == pos.line {
                pos.col + 1
            } else {
                0
            };
            let hi = if !forward && i == pos.line {
                pos.col
            } else {
                self.len(i)
            };
            let n = (hi - lo).min(budget);
            let start = if forward { lo } else { hi - n };
            let text = self.range(Pos::new(i, start), Pos::new(i, start + n));
            let mut it = text.chars();
            for j in 0..n {
                let c = if forward { it.next()? } else { it.next_back()? };
                if c == open {
                    depth += 1
                }
                if c == close {
                    depth -= 1;
                    if depth == 0 {
                        return Some((pos, Pos::new(i, if forward { lo + j } else { hi - j - 1 })));
                    }
                }
            }
            if budget <= n + 1 {
                return None;
            }
            budget -= n + 1;
            if forward {
                i += 1;
                if i >= self.lines() {
                    return None;
                }
            } else {
                i = i.checked_sub(1)?
            }
        }
    }
}

#[cfg(test)]
mod tests;

impl Buffer {
    /// Character offsets include the implicit newline between adjacent lines.
    pub fn offset(&self, p: Pos) -> usize {
        let p = self.clamp(p);
        self.0.line_start(p.line).chars + p.col
    }
    pub fn pos(&self, offset: usize) -> Pos {
        let off = offset.min(self.0.size().chars);
        let mut lo = 0;
        let mut hi = self.lines();
        while lo + 1 < hi {
            let mid = (lo + hi) / 2;
            if self.0.line_start(mid).chars <= off {
                lo = mid
            } else {
                hi = mid
            }
        }
        Pos::new(lo, off - self.0.line_start(lo).chars)
    }
    pub fn stream(&self) -> impl Iterator<Item = char> {
        self.chunks().flat_map(str::chars)
    }
}

impl Buffer {
    pub fn simple(&self) -> bool {
        self.0.simple()
    }
    pub fn shared_lines(&self, other: &Self) -> usize {
        self.0.shared_lines(&other.0)
    }
}
