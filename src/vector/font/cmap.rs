//! Character to glyph mappings. Keep the encoded tables and search their
//! ranges in place. Expanding format 12 groups can multiply memory use.
use super::{names, u16_at as u, u32_at as wide};

#[derive(Clone, Debug)]
pub(super) struct Map {
    platform: usize,
    encoding: usize,
    start: usize,
    end: usize,
}
pub(super) fn read(s: &[u8]) -> Vec<Map> {
    let mut maps = vec![];
    for i in 0..u(s, 2).unwrap_or(0).min(256) {
        let pos = 4 + 8 * i;
        let Some(start) = wide(s, pos + 4) else { break };
        let Some(data) = s.get(start..) else { continue };
        let Some(size) = (match u(data, 0) {
            Some(0 | 2 | 4 | 6) => u(data, 2),
            Some(10 | 12 | 13) => wide(data, 4),
            _ => None,
        }) else {
            continue;
        };
        if size < 6 || size > data.len() {
            continue;
        }
        maps.push(Map {
            platform: u(s, pos).unwrap(),
            encoding: u(s, pos + 2).unwrap(),
            start,
            end: start + size,
        })
    }
    maps.sort_by_key(|m| match (m.platform, m.encoding) {
        (3, 10) | (0, 4 | 6) => 0,
        (3, 1) | (0, _) => 1,
        (3, 0) => 2,
        (1, 0) => 3,
        _ => 4,
    });
    maps.truncate(16);
    maps
}
impl Map {
    pub(super) fn get(
        &self,
        s: &[u8],
        platform: usize,
        encoding: usize,
        code: usize,
    ) -> Option<usize> {
        if (self.platform, self.encoding) != (platform, encoding) {
            return None;
        }
        lookup(s.get(self.start..self.end)?, code)
    }
    pub(super) fn glyph(&self, s: &[u8], ch: char) -> Option<usize> {
        let data = s.get(self.start..self.end)?;
        let c = ch as usize;
        match (self.platform, self.encoding) {
            (1, 0) => lookup(data, names::mac_code(ch)?),
            (3, 0) if c < 256 => lookup(data, c + 0xf000).or_else(|| lookup(data, c)),
            (0, _) | (3, 0 | 1 | 10) => lookup(data, c),
            _ => None,
        }
    }
}
fn lookup(s: &[u8], c: usize) -> Option<usize> {
    if c > 0x10ffff {
        return None;
    }
    let gid = match u(s, 0)? {
        0 if c < 256 => *s.get(6 + c)? as usize,
        2 if c <= 65535 => {
            let (hi, lo) = (c >> 8, c & 255);
            let key = u(s, 6 + 2 * if hi == 0 { lo } else { hi })?;
            if (hi == 0) != (key == 0) {
                return None;
            }
            let p = 518 + key;
            let offset = lo.checked_sub(u(s, p)?)?;
            if offset >= u(s, p + 2)? {
                return None;
            }
            let g = u(s, p + 6 + u(s, p + 6)? + 2 * offset)?;
            if g == 0 {
                return None;
            }
            (g + u(s, p + 4)?) & 65535
        }
        4 if c <= 65535 => {
            let n = u(s, 6)? / 2;
            let (mut lo, mut hi) = (0, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if u(s, 14 + mid * 2)? < c {
                    lo = mid + 1
                } else {
                    hi = mid
                }
            }
            if lo == n {
                return None;
            }
            let start = u(s, 16 + 2 * (n + lo))?;
            let offset = c.checked_sub(start)?;
            let delta = u(s, 16 + 2 * (2 * n + lo))?;
            let p = 16 + 2 * (3 * n + lo);
            let range = u(s, p)?;
            let g = if range == 0 {
                c
            } else {
                let v = u(s, p + range + 2 * offset)?;
                if v == 0 {
                    return None;
                }
                v
            };
            (g + delta) & 65535
        }
        6 => {
            let i = c.checked_sub(u(s, 6)?)?;
            if i >= u(s, 8)? {
                return None;
            }
            u(s, 10 + 2 * i)?
        }
        10 => {
            let i = c.checked_sub(wide(s, 12)?)?;
            if i >= wide(s, 16)? {
                return None;
            }
            u(s, 20 + 2 * i)?
        }
        kind @ (12 | 13) => {
            let n = wide(s, 12)?.min(s.len().saturating_sub(16) / 12);
            let (mut lo, mut hi) = (0, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if wide(s, 20 + 12 * mid)? < c {
                    lo = mid + 1
                } else {
                    hi = mid
                }
            }
            if lo == n {
                return None;
            }
            let base = 16 + 12 * lo;
            let offset = c.checked_sub(wide(s, base)?)?;
            wide(s, base + 8)?.checked_add(if kind == 13 { 0 } else { offset })?
        }
        _ => return None,
    };
    (gid > 0).then_some(gid)
}
pub(super) fn pair(s: &[u8], a: usize, b: usize) -> Option<i16> {
    if u(s, 0)? != 0 || a > 65535 || b > 65535 {
        return None;
    }
    let mut i = 4;
    for _ in 0..u(s, 2)?.min(64) {
        let len = u(s, i + 2)?;
        let t = s.get(i..i + len)?;
        if len < 6 {
            return None;
        }
        i += len;
        let flags = u(t, 4)?;
        if flags & 0xff07 != 1 {
            continue;
        }
        let key = (a << 16) + b;
        let (mut lo, mut hi) = (0, u(t, 6)?);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let p = 14 + 6 * mid;
            match wide(t, p)?.cmp(&key) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Some(u(t, p + 4)? as i16),
            }
        }
    }
    None
}
