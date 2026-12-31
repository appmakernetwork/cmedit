//! Streaming literal search. KMP keeps the scan linear even on repetitive
//! single-line inputs. Fold to one scalar per character so offsets always
//! address the original buffer, including after a dotted capital I.
use crate::buffer::{Buffer, Pos, is_word};
use std::collections::VecDeque;

pub const LIVE_LIMIT: usize = 4 * 1024 * 1024;
pub const COUNT_CAP: usize = 1000;
const OUTPUT_LIMIT: usize = 256 * 1024 * 1024;

fn fold(c: char, case: bool) -> char {
    if case { c } else { crate::characters::lower(c) }
}

/// Comparing a known selection needs neither a copy nor a KMP index.
pub(crate) fn same_text(term: &str, chars: impl Iterator<Item = char>, case: bool) -> bool {
    term.chars()
        .map(|c| fold(c, case))
        .eq(chars.map(|c| fold(c, case)))
}

/// A generation's cancellation token stays set. Check even in a single
/// giant row containing no hits, without a function call per character.
pub(crate) fn interruptible(
    chars: impl Iterator<Item = char>,
    stopped: impl Fn() -> bool,
) -> impl Iterator<Item = char> {
    chars
        .enumerate()
        .take_while(move |(i, _)| !i.is_multiple_of(8192) || !stopped())
        .map(|(_, c)| c)
}

#[derive(Debug)]
pub struct Pattern {
    term: Vec<char>,
    prefix: Vec<usize>,
    case: bool,
    word: bool,
}

impl Pattern {
    pub fn new(term: &str, case: bool, word: bool) -> Self {
        let term: Vec<_> = term.chars().map(|c| fold(c, case)).collect();
        Self::build(term, Vec::new(), case, word)
    }

    /// User-submitted replacements can exceed the interactive Find limit.
    /// Reserve both index arrays before populating either one.
    pub(crate) fn try_new(term: &str, case: bool, word: bool) -> Result<Self, &'static str> {
        const MEMORY: &str = "Not enough memory for the search";
        let len = term.chars().count();
        let mut chars = Vec::new();
        let mut prefix = Vec::new();
        chars.try_reserve_exact(len).map_err(|_| MEMORY)?;
        prefix.try_reserve_exact(len).map_err(|_| MEMORY)?;
        chars.extend(term.chars().map(|c| fold(c, case)));
        Ok(Self::build(chars, prefix, case, word))
    }

    fn build(term: Vec<char>, mut prefix: Vec<usize>, case: bool, word: bool) -> Self {
        prefix.resize(term.len(), 0);
        let mut j = 0;
        for i in 1..term.len() {
            while j > 0 && term[j] != term[i] {
                j = prefix[j - 1]
            }
            if term[j] == term[i] {
                j += 1
            }
            prefix[i] = j;
        }
        Self {
            term,
            prefix,
            case,
            word,
        }
    }

    pub fn matches(&self, text: &str) -> bool {
        self.term
            .iter()
            .copied()
            .eq(text.chars().map(|c| fold(c, self.case)))
    }

    pub fn indices<'a>(
        &'a self,
        chars: impl Iterator<Item = char> + 'a,
        overlap: bool,
    ) -> impl Iterator<Item = usize> + 'a {
        let mut iter = chars.enumerate().peekable();
        let mut j = 0;
        let n = self.term.len();
        let mut boundaries = VecDeque::new();
        std::iter::from_fn(move || {
            if n == 0 {
                return None;
            }
            while let Some((i, c)) = iter.next() {
                let mut before = false;
                if self.word {
                    if boundaries.len() == n {
                        before = boundaries.pop_front().unwrap()
                    }
                    boundaries.push_back(is_word(c));
                }
                let c = fold(c, self.case);
                while j > 0 && c != self.term[j] {
                    j = self.prefix[j - 1]
                }
                if c == self.term[j] {
                    j += 1
                }
                if j == n {
                    let valid =
                        !self.word || (!before && iter.peek().is_none_or(|&(_, ch)| !is_word(ch)));
                    j = if overlap || !valid {
                        self.prefix[j - 1]
                    } else {
                        0
                    };
                    if valid {
                        return Some(i + 1 - n);
                    }
                }
            }
            None
        })
    }

    /// Scan only the visible range and enough context to cover a term
    /// straddling either edge, including the whole-word boundary on each side.
    pub(crate) fn visible_spans(
        &self,
        buf: &Buffer,
        line: usize,
        from: usize,
        end: usize,
    ) -> Vec<std::ops::Range<usize>> {
        let n = self.term.len();
        let start = from.saturating_sub(n + 1);
        let chars = buf
            .chars_from(Pos::new(line, start))
            .take(end.saturating_sub(start) + n + 1);
        self.indices(chars, false)
            .map(|i| start + i..start + i + n)
            .filter(|span| span.end > from && span.start < end)
            .collect()
    }

    pub fn find(&self, buf: &Buffer, from: Pos, backward: bool) -> Option<Found> {
        let at = buf.offset(from);
        let mut preferred = None;
        let mut wrapped = None;
        let mut count = 0;
        let countable = buf.chars() <= LIVE_LIMIT && !self.term.contains(&'\n');
        for start in self.indices(buf.stream(), true) {
            count += 1;
            let dest = if (start < at) == backward {
                &mut preferred
            } else {
                &mut wrapped
            };
            if backward || dest.is_none() {
                *dest = Some((start, count))
            }
            if (!countable || count > COUNT_CAP)
                && preferred.is_some()
                && (!backward || start >= at)
            {
                break;
            }
        }
        let (start, index) = preferred.or(wrapped)?;
        Some(Found {
            a: buf.pos(start),
            b: buf.pos(start + self.term.len()),
            ordinal: (countable && count <= COUNT_CAP).then_some((index, count)),
        })
    }

    /// Copy untouched text once. The replacement string is not searched again.
    pub fn replace_all(
        &self,
        buf: &Buffer,
        replacement: &str,
    ) -> Result<Option<Replacement>, &'static str> {
        self.replace_checked(buf, replacement, || false)
    }
    pub(crate) fn replace_checked(
        &self,
        buf: &Buffer,
        replacement: &str,
        stopped: impl Fn() -> bool,
    ) -> Result<Option<Replacement>, &'static str> {
        let mut src = interruptible(buf.stream(), &stopped);
        let mut out = String::new();
        let mut consumed = 0;
        let mut count = 0;
        let mut end = 0;
        let replacement_len = replacement.chars().count();
        for offset in self.indices(interruptible(buf.stream(), &stopped), false) {
            let gap = offset - consumed;
            if out
                .len()
                .saturating_add(replacement.len())
                .saturating_add(gap)
                > OUTPUT_LIMIT
            {
                return Err("Replace All result exceeds 256 MiB");
            }
            for c in src.by_ref().take(gap) {
                append(&mut out, c)?;
            }
            if out.len() + replacement.len() > OUTPUT_LIMIT {
                return Err("Replace All result exceeds 256 MiB");
            }
            out.try_reserve(replacement.len())
                .map_err(|_| REPLACE_MEMORY)?;
            out.push_str(replacement);
            src.by_ref().nth(self.term.len() - 1);
            consumed = offset + self.term.len();
            end += gap + replacement_len;
            count += 1;
        }
        if stopped() {
            return Err("Cancelled");
        }
        if count == 0 {
            return Ok(None);
        }
        for c in src {
            append(&mut out, c)?;
        }
        if stopped() {
            return Err("Cancelled");
        }
        Ok(Some(Replacement {
            text: out,
            end,
            count,
        }))
    }
}

const REPLACE_MEMORY: &str = "Not enough memory for the replacement";

fn append(out: &mut String, c: char) -> Result<(), &'static str> {
    if out.len() + c.len_utf8() > OUTPUT_LIMIT {
        return Err("Replace All result exceeds 256 MiB");
    }
    out.try_reserve(c.len_utf8()).map_err(|_| REPLACE_MEMORY)?;
    out.push(c);
    Ok(())
}

pub struct Found {
    pub a: Pos,
    pub b: Pos,
    pub ordinal: Option<(usize, usize)>,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Replacement {
    pub text: String,
    pub end: usize,
    pub count: usize,
}

pub(crate) fn replace_text(
    buf: &Buffer,
    term: &str,
    replacement: std::borrow::Cow<'_, str>,
    case: bool,
) -> Result<Option<Replacement>, &'static str> {
    // Select All followed by Replace All has at most one possible hit.
    // Compare scalar counts because case folding can change UTF-8 lengths.
    let length = buf.stream_len();
    if !term.is_empty() && term.len() >= length && term.chars().count() >= length {
        if !same_text(term, buf.stream(), case) {
            return Ok(None);
        }
        if replacement.len() > OUTPUT_LIMIT {
            return Err("Replace All result exceeds 256 MiB");
        }
        let text = match replacement {
            std::borrow::Cow::Owned(text) => text,
            std::borrow::Cow::Borrowed(s) => {
                let mut text = String::new();
                text.try_reserve_exact(s.len())
                    .map_err(|_| REPLACE_MEMORY)?;
                text.push_str(s);
                text
            }
        };
        let end = text.chars().count();
        return Ok(Some(Replacement {
            text,
            end,
            count: 1,
        }));
    }
    Pattern::try_new(term, case, false)?.replace_all(buf, &replacement)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whole_document_replacement_agrees_with_the_indexed_search() {
        for text in ["İx\n🌐", "\n\n\n", "x\n\nx\n", "", "İx"] {
            let buf = Buffer::new(text);
            for term in [
                "",
                "x",
                "X",
                "ix",
                "\n",
                "x\n",
                "İx\n",
                "ix\n🌐",
                "İx\n🌐",
                "İx\n🌐a",
                text,
            ] {
                for case in [false, true] {
                    assert_eq!(
                        replace_text(&buf, term, "ø\n🌲".into(), case),
                        Pattern::new(term, case, false).replace_all(&buf, "ø\n🌲"),
                        "{text:?} {term:?} {case}"
                    );
                }
            }
        }
    }
    #[test]
    fn cancelled_literal_never_returns_a_partial_edit() {
        for term in ["missing", "start", "end", "aaa"] {
            let buf = Buffer::new(&format!("start{}end", "a".repeat(200_000)));
            let checks = std::cell::Cell::new(0);
            let pattern = Pattern::new(term, true, false);
            let edit = pattern.replace_checked(&buf, "b", || {
                checks.set(checks.get() + 1);
                checks.get() >= 4
            });
            assert_eq!(edit, Err("Cancelled"));
        }
    }
    #[test]
    fn replace_all_text() {
        for (case, word, term, repl, text, count, out, end) in [
            (true, false, "ab", "X", "ab_ab_AB", 2, "X_X_AB", 3),
            (false, false, "ab", "X", "ab_Ab_AB", 3, "X_X_X", 5),
            (
                false,
                false,
                "foo",
                "X",
                "İstanbul foo bar",
                1,
                "İstanbul X bar",
                10,
            ),
            (
                true,
                true,
                "cat",
                "DOG",
                "cat category cat",
                2,
                "DOG category DOG",
                16,
            ),
            (false, false, "a\nb", "Z", "a\nb\na\nB", 2, "Z\nZ", 3),
            (false, false, "aa", "b", "aaaaa", 2, "bba", 2),
        ] {
            assert_eq!(
                Pattern::new(term, case, word)
                    .replace_all(&Buffer::new(text), repl)
                    .unwrap(),
                Some(Replacement {
                    text: out.into(),
                    count,
                    end
                })
            );
        }
    }
    #[test]
    fn wrapping_and_overlap() {
        let p = Pattern::new("aaa", true, false);
        let b = Buffer::new("aaaa");
        assert_eq!(p.indices(b.stream(), true).collect::<Vec<_>>(), vec![0, 1]);
        assert_eq!(p.find(&b, b.end(), false).unwrap().a, Pos::ZERO);
        assert_eq!(p.find(&b, Pos::ZERO, true).unwrap().a, Pos::new(0, 1));
        assert_eq!(p.find(&b, Pos::new(0, 1), true).unwrap().a, Pos::ZERO);
    }
}
