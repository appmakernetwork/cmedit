//! Greedy subsequence scoring from the beginning of the label and from
//! the basename. Ties keep the first run. Only visible winners need the
//! matched scalar positions.
use crate::characters::{is_upper, lower};

#[derive(Clone, Copy, Debug)]
pub(super) struct Prepared {
    pub len: usize,
    base: usize,
    packed: u32,
    pub discovered: bool,
}

fn boundary(prev: char, c: char) -> bool {
    matches!(prev, '/' | '_' | '-' | '.' | ' ') || is_upper(c) && !is_upper(prev)
}
fn basename(s: &str) -> usize {
    s.rfind('/').map_or(0, |i| i + 1)
}

impl Prepared {
    /// A plain ASCII path stores lower-case characters with the high
    /// bit set at word boundaries. Offset into one shared byte vector.
    pub fn new(s: &str, bytes: &mut Vec<u8>, discovered: bool) -> Self {
        let base = basename(s);
        if s.len() <= 256 && s.is_ascii() {
            // At most 50,020 stored paths of at most 256 bytes each.
            let packed = bytes.len() as u32;
            let mut prev = '/';
            bytes.extend(s.bytes().map(|b| {
                let start = boundary(prev, b as char);
                prev = b as char;
                b.to_ascii_lowercase() | (u8::from(start) << 7)
            }));
            Self {
                len: s.len(),
                base,
                packed,
                discovered,
            }
        } else {
            Self {
                len: s.chars().count(),
                base,
                packed: u32::MAX,
                discovered,
            }
        }
    }
    pub fn score(self, q: &[char], s: &str, bytes: &[u8]) -> Option<i64> {
        if q.is_empty() {
            return Some(0);
        }
        if q.len() > self.len {
            return None;
        }
        if self.packed == u32::MAX {
            return best(q, s, self.base).map(|v| v.0);
        }
        let start = self.packed as usize;
        let path = &bytes[start..start + self.len];
        best_of(self.base, |from| {
            let hits = path[from..]
                .iter()
                .enumerate()
                .map(|(i, &b)| (from + i, (b & 127) as char, b >= 128));
            scan(q, self.base, hits)
        })
        .map(|v| v.0)
    }
}

fn scan(
    q: &[char],
    base: usize,
    input: impl Iterator<Item = (usize, char, bool)>,
) -> Option<(i64, bool)> {
    let (mut at, mut score, mut gap) = (0, 0, 0);
    let mut prev = 0;
    let mut in_base = false;
    for (i, (byte, ch, boundary)) in input.enumerate() {
        if ch != q[at] {
            continue;
        }
        score += 10 + if boundary { 12 } else { 0 };
        if at == 0 {
            in_base = byte >= base;
            if in_base {
                score += 24
            }
            if byte == base {
                score += 8
            }
        } else if i == prev + 1 {
            score += 8
        } else {
            gap += i - prev - 1
        }
        at += 1;
        prev = i;
        if at == q.len() {
            return Some((score - gap.min(40) as i64, in_base));
        }
    }
    None
}

fn best_of(base: usize, try_from: impl Fn(usize) -> Option<(i64, bool)>) -> Option<(i64, usize)> {
    let (full, inside) = try_from(0)?;
    if !inside
        && let Some((anchored, _)) = try_from(base)
        && anchored > full
    {
        return Some((anchored, base));
    }
    Some((full, 0))
}

pub(super) fn best(q: &[char], s: &str, base: usize) -> Option<(i64, usize)> {
    if q.is_empty() {
        return Some((0, 0));
    }
    best_of(base, |from| {
        let mut prev = '/';
        let items = s[from..].char_indices().map(|(i, c)| {
            let start = boundary(prev, c);
            prev = c;
            (from + i, lower(c), start)
        });
        scan(q, base, items)
    })
}

pub(super) fn score(q: &[char], path: &str) -> Option<i64> {
    best(q, path, basename(path)).map(|v| v.0)
}
pub fn fuzzy(query: &str, path: &str) -> Option<i64> {
    score(&query.chars().map(lower).collect::<Vec<_>>(), path)
}

pub fn fuzzy_match(query: &str, path: &str) -> Option<(i64, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, vec![]));
    }
    let q: Vec<_> = query.chars().map(lower).collect();
    let (score, from) = best(&q, path, basename(path))?;
    let mut positions = Vec::with_capacity(q.len());
    let offset = path[..from].chars().count();
    for (i, c) in path[from..].chars().enumerate() {
        if lower(c) == q[positions.len()] {
            positions.push(offset + i);
            if positions.len() == q.len() {
                break;
            }
        }
    }
    Some((score, positions))
}
