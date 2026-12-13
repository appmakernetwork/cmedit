//! GPOS pair positioning. Resolve a small list of offsets once per face,
//! then search coverage, glyph pairs and classes directly in the font.
//! Never allocate a matrix indexed by counts supplied in a font file.
use super::{u16_at as u, u32_at as wide};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Pairs(Vec<Vec<usize>>);

fn target(s: &[u8], base: usize, at: usize) -> Option<usize> {
    let off = u(s, at)?;
    (off > 0 && base + off < s.len()).then_some(base + off)
}
fn items(s: &[u8], at: usize, step: usize, limit: usize) -> impl Iterator<Item = usize> {
    let n = u(s, at)
        .unwrap_or_default()
        .min(limit)
        .min(s.len().saturating_sub(at + 2) / step);
    (0..n).map(move |i| at + 2 + i * step)
}
fn default_language(s: &[u8], list: usize) -> Option<usize> {
    items(s, list, 6, 256)
        .filter_map(|r| {
            let script = target(s, list, r + 4)?;
            let language = target(s, script, script)?;
            let order = match s.get(r..r + 4)? {
                b"latn" => 0,
                b"DFLT" => 1,
                _ => 2,
            };
            Some((order, language))
        })
        .min_by_key(|t| t.0)
        .map(|t| t.1)
}
impl Pairs {
    pub fn read(s: &[u8]) -> Self {
        Self::parse(s).unwrap_or_default()
    }
    fn parse(s: &[u8]) -> Option<Self> {
        if u(s, 0)? != 1 {
            return None;
        }
        let lang = default_language(s, u(s, 4)?)?;
        let features = u(s, 6)?;
        let lookups = u(s, 8)?;
        let mut ids = BTreeSet::new();
        for p in items(s, lang + 4, 2, 1024) {
            let id = u(s, p)?;
            let r = features + 2 + 6 * id;
            if id >= u(s, features)? || s.get(r..r + 4) != Some(b"kern") {
                continue;
            }
            let Some(f) = target(s, features, r + 4) else {
                continue;
            };
            for i in items(s, f + 2, 2, 64) {
                ids.insert(u(s, i)?);
                if ids.len() > 64 {
                    ids.pop_last();
                }
            }
        }
        let mut result = Vec::new();
        let mut left = 512;
        for id in ids {
            if left == 0 || id >= u(s, lookups)? {
                break;
            }
            let Some(lookup) = target(s, lookups, lookups + 2 + id * 2) else {
                continue;
            };
            let kind = u(s, lookup)?;
            if !matches!(kind, 2 | 9) {
                continue;
            }
            let tables = items(s, lookup + 4, 2, 512)
                .filter_map(|p| {
                    let pos = target(s, lookup, p)?;
                    if kind == 2 {
                        return Some(pos);
                    }
                    if u(s, pos)? != 1 || u(s, pos + 2)? != 2 {
                        return None;
                    }
                    let off = wide(s, pos + 4)?;
                    let result = pos.checked_add(off)?;
                    (off > 0 && result < s.len()).then_some(result)
                })
                .take(left)
                .collect::<Vec<_>>();
            if !tables.is_empty() {
                left -= tables.len();
                result.push(tables)
            }
        }
        Some(Self(result))
    }
    pub fn adjustment(&self, s: &[u8], a: usize, b: usize) -> i32 {
        self.0
            .iter()
            .filter_map(|list| list.iter().find_map(|&p| pair(s.get(p..)?, a, b)))
            .sum()
    }
}

fn lookup(
    s: &[u8],
    start: usize,
    count: usize,
    stride: usize,
    g: usize,
    ranges: bool,
) -> Option<usize> {
    let (mut lo, mut hi) = (0, count.min(s.len().saturating_sub(start) / stride));
    while lo < hi {
        let i = (lo + hi) / 2;
        let p = start + i * stride;
        let first = u(s, p)?;
        let last = if ranges { u(s, p + 2)? } else { first };
        if g < first {
            hi = i;
        } else if g > last {
            lo = i + 1;
        } else {
            return Some(i);
        }
    }
    None
}
fn index(s: &[u8], glyph: usize, class: bool) -> Option<usize> {
    match u(s, 0)? {
        1 if class => {
            let i = glyph.checked_sub(u(s, 2)?)?;
            if i >= u(s, 4)? {
                return None;
            }
            u(s, 6 + 2 * i)
        }
        1 => lookup(s, 4, u(s, 2)?, 2, glyph, false),
        2 => {
            let i = lookup(s, 4, u(s, 2)?, 6, glyph, true)?;
            let p = 4 + 6 * i;
            let base = u(s, p + 4)?;
            if class {
                Some(base)
            } else {
                Some(base + glyph - u(s, p)?)
            }
        }
        _ => None,
    }
}
fn pair(s: &[u8], a: usize, b: usize) -> Option<i32> {
    let coverage = index(s.get(u(s, 2)?..)?, a, false)?;
    let first = u(s, 4)?;
    let size = |v: usize| 2 * (v & 255).count_ones() as usize;
    let stride = size(first) + size(u(s, 6)?);
    let rec = match u(s, 0)? {
        1 if coverage < u(s, 8)? => {
            let ps = u(s, 10 + 2 * coverage)?;
            let i = lookup(s, ps + 2, u(s, ps)?, stride + 2, b, false)?;
            ps + 4 + i * (stride + 2)
        }
        2 => {
            let i = index(s.get(u(s, 8)?..)?, a, true).unwrap_or(0);
            let j = index(s.get(u(s, 10)?..)?, b, true).unwrap_or(0);
            let n = u(s, 14)?;
            if i >= u(s, 12)? || j >= n {
                return None;
            }
            16usize.checked_add((i * n + j).checked_mul(stride)?)?
        }
        _ => return None,
    };
    if rec.checked_add(stride)? > s.len() {
        return None;
    }
    Some(if first & 4 != 0 {
        u(s, rec + size(first & 3))? as i16 as i32
    } else {
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_pair_and_class_fixtures() {
        let s = include_bytes!("../../../tests/data/font/pairs.gpos");
        let p = Pairs::read(s);
        for (l, r, k) in [
            (1, 2, -55),
            (1, 3, -30),
            (4, 2, 20),
            (2, 1, 0),
            (4, 3, 0),
            (1, 5, -7),
            (10, 20, -40),
            (12, 21, -10),
            (11, 22, 0),
            (11, 23, -40),
            (13, 20, 5),
            (14, 20, 0),
            (6, 6, 0),
        ] {
            assert_eq!(p.adjustment(s, l, r), k, "pair {l} {r}")
        }
        let t = include_bytes!("../../../tests/data/font/latn.gpos");
        assert_eq!(Pairs::read(t).adjustment(t, 1, 2), -50);
        for end in 0..s.len() {
            let t = &s[..end];
            let _ = Pairs::read(t).adjustment(t, 10, 23);
        }
        for i in 0..s.len() {
            let mut t = *s;
            t[i] ^= 255;
            let _ = Pairs::read(&t).adjustment(&t, 10, 23);
        }
    }
}
