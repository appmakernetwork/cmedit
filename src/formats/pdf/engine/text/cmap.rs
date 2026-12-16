//! Numeric codes, ToUnicode mappings and CID widths. Store large ranges
//! as intervals. A two-element PDF range can span billions of codes.
use crate::formats::pdf::{Lexer, number, object::Value, string_bytes};
use std::{collections::BTreeMap, sync::Arc};

pub(super) struct Intervals<T>(BTreeMap<u32, (u32, T)>);
impl<T> Default for Intervals<T> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}
impl<T: Clone> Intervals<T> {
    pub fn insert(&mut self, lo: u32, hi: u32, value: T) {
        if lo > hi || self.0.len() >= 65536 {
            return;
        }
        if let Some((&start, (end, old))) = self.0.range(..lo).next_back()
            && *end >= lo
        {
            let (end, old) = (*end, old.clone());
            self.0.insert(start, (lo - 1, old.clone()));
            if end > hi {
                self.0.insert(hi + 1, (end, old));
            }
        }
        while let Some((&s, _)) = self.0.range(lo..=hi).next() {
            let (end, old) = self.0.remove(&s).unwrap();
            if end > hi {
                self.0.insert(hi + 1, (end, old));
                break;
            }
        }
        self.0.insert(lo, (hi, value));
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn get(&self, c: u32) -> Option<&T> {
        self.0
            .range(..=c)
            .next_back()
            .and_then(|(_, (hi, v))| (c <= *hi).then_some(v))
    }
}
pub(super) fn widths(values: &[Value], vertical: bool) -> Intervals<[f32; 3]> {
    let mut table = Intervals::default();
    let n = if vertical { 3 } else { 1 };
    let mut items = values.iter().take(131072);
    let mut budget = 65536;
    let read =
        |v: &[Value]| std::array::from_fn(|i| v.get(i).and_then(Value::num).unwrap_or(0.) * 0.001);
    // Width intervals can cover the full unsigned CID space. Never
    // materialize a collection indexed by the upper endpoint.
    let cid = |v: &Value| {
        v.num()
            .filter(|x| *x >= 0. && *x <= u32::MAX as f32 && x.fract() == 0.)
            .map(|x| x as u32)
    };
    while let (Some(lo), Some(next)) = (items.next().and_then(cid), items.next()) {
        if budget == 0 {
            break;
        }
        if let Some(end) = cid(next) {
            let mut val = [0.; 3];
            for x in &mut val[..n] {
                *x = items.next().and_then(Value::num).unwrap_or(0.) * 0.001
            }
            table.insert(lo, end, val);
            budget -= 1
        } else {
            for (i, v) in next.array().chunks(n).take(budget).enumerate() {
                let Some(key) = lo.checked_add(i as u32) else {
                    break;
                };
                table.insert(key, key, read(v));
                budget -= 1
            }
        }
    }
    table
}
#[derive(Default)]
pub(in crate::formats::pdf::engine) struct Map {
    space: Vec<(usize, u32, u32)>,
    ids: Intervals<(u32, u32)>,
    unicode: Intervals<(u32, Arc<[u8]>)>,
    pub vertical: bool,
}
fn code(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0u32, |n, b| (n << 8) + *b as u32)
}
fn raw(t: &[u8]) -> Option<(u32, usize)> {
    if !t.starts_with(b"<") || t.len() > 16 {
        return None;
    }
    let b = string_bytes(t);
    (1..=4).contains(&b.len()).then(|| (code(&b), b.len()))
}
impl Map {
    pub(super) fn len(&self) -> usize {
        self.space.len() + self.ids.len() + self.unicode.len()
    }
    pub fn read(s: &[u8]) -> Self {
        let mut l = Lexer::new(s);
        let mut map = Self::default();
        let mut tokens = 500_000;
        let mut left = 2 * 1024 * 1024usize;
        while let Some(t) = l.next() {
            if tokens == 0 || left == 0 {
                break;
            }
            tokens -= 1;
            match t {
                b"/WMode" => map.vertical = l.next() == Some(b"1"),
                b"begincodespacerange"
                | b"beginbfchar"
                | b"beginbfrange"
                | b"begincidchar"
                | b"begincidrange" => {
                    let is_range = t.ends_with(b"range");
                    loop {
                        if tokens == 0 || left == 0 {
                            break;
                        }
                        tokens -= 1;
                        let Some((a, n)) = l.next().and_then(raw) else {
                            break;
                        };
                        let end = if is_range {
                            let Some((z, _)) = l.next().and_then(raw) else {
                                break;
                            };
                            z
                        } else {
                            a
                        };
                        if t == b"begincodespacerange" {
                            if map.space.len() < 256 {
                                map.space.push((n, a, end))
                            }
                            continue;
                        }
                        let Some(dst) = l.next() else { break };
                        if t.starts_with(b"begincid") {
                            if let Some(first) = number::<u32>(dst) {
                                map.ids.insert(a, end, (a, first))
                            }
                        } else if dst == b"[" {
                            let mut c = a;
                            while let Some(b) = l.next() {
                                if b == b"]" || left == 0 || tokens == 0 {
                                    break;
                                }
                                tokens -= 1;
                                if c <= end && b.len() <= 256 {
                                    left = left.saturating_sub(b.len());
                                    map.unicode.insert(c, c, (c, string_bytes(b).into()));
                                }
                                c = c.saturating_add(1)
                            }
                        } else if dst.len() <= 256 {
                            left = left.saturating_sub(dst.len());
                            map.unicode.insert(a, end, (a, string_bytes(dst).into()))
                        }
                    }
                }
                _ => (),
            }
        }
        map
    }
    pub fn take(&self, s: &[u8]) -> (u32, usize) {
        for &(n, lo, hi) in &self.space {
            if let Some(bytes) = s.get(..n) {
                let v = code(bytes);
                if (lo..=hi).contains(&v) {
                    return (v, n);
                }
            }
        }
        let n = s.len().min(2);
        (code(&s[..n]), n)
    }
    pub fn cid(&self, c: u32) -> u32 {
        if self.ids.0.is_empty() {
            c
        } else {
            self.ids
                .get(c)
                .map_or(0, |(from, base)| base.saturating_add(c - from))
        }
    }
    pub fn text(&self, c: u32) -> Option<String> {
        let (from, bytes) = self.unicode.get(c)?;
        let mut data = bytes.to_vec();
        let mut add = c - from;
        for b in data.iter_mut().rev() {
            let n = (*b as u64) + (add as u64);
            *b = n as u8;
            add = (n >> 8) as u32;
            if add == 0 {
                break;
            }
        }
        if data.len() == 1 {
            return Some(char::from(data[0]).to_string());
        }
        let text = char::decode_utf16(
            data.as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes),
        )
        .map(|r| r.unwrap_or('�'))
        .collect::<String>();
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_codespaces_and_surrogates() {
        let m=Map::read(b"2 begincodespacerange <00> <7f> <8100> <81ff> endcodespacerange 2 begincidrange <00> <7f> 100 <8100> <81ff> 400 endcidrange 1 beginbfchar <8101> <d83dde80> endbfchar 1 beginbfrange <21> <26> <0041> endbfrange");
        assert_eq!(m.take(&[65, 4]), (65, 1));
        assert_eq!(m.take(&[129, 1]), (0x8101, 2));
        assert_eq!(m.cid(0x8101), 401);
        assert_eq!(m.text(0x8101).as_deref(), Some("🚀"));
        assert_eq!(m.text(0x23).as_deref(), Some("C"))
    }
    #[test]
    fn ranges_are_spans_and_last_wins() {
        let mut t = Intervals::default();
        t.insert(0, 3_000_000, 10);
        t.insert(2, 3, 42);
        t.insert(1, 2, 37);
        assert_eq!(t.0.len(), 4);
        assert_eq!(
            [0, 1, 2, 3, 4, 2999999].map(|n| t.get(n).copied()),
            [Some(10), Some(37), Some(37), Some(42), Some(10), Some(10)]
        )
    }
}

#[cfg(test)]
#[path = "../../../../../tests/original/intervals.rs"]
pub(crate) mod original_intervals;
