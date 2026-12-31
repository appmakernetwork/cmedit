//! Compact Font Format, version 1. Index offsets are always relative to
//! their own data block. No copying of subroutine or charstring programs.
use super::{
    names::{self, Encoding},
    program::{self, Cids, Dictionary, Pool, Program},
    u16_at,
};
use crate::vector::Matrix;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
};
#[derive(Default)]
pub(super) struct Index {
    pub len: usize,
    size: usize,
    offsets: usize,
    base: usize,
    end: usize,
}
fn offset(data: &[u8], at: usize, size: usize) -> Option<usize> {
    data.get(at..)?
        .get(..size)?
        .iter()
        .try_fold(0usize, |n, &v| n.checked_mul(256)?.checked_add(v as usize))
}
impl Index {
    fn read(data: &[u8], start: usize) -> Option<Self> {
        Self::read_offsets(data, start, data.len())
    }
    // A large CharStrings INDEX needs only its offset array in memory
    // to locate a glyph. Validate the payload against the table size.
    fn read_offsets(data: &[u8], start: usize, limit: usize) -> Option<Self> {
        let len = u16_at(data, start)?;
        if len == 0 {
            return Some(Self {
                end: start + 2,
                ..Default::default()
            });
        }
        let size = *data.get(start + 2)? as usize;
        if !(1..=4).contains(&size) {
            return None;
        }
        let offsets = start + 3;
        let base = offsets + (len + 1) * size - 1;
        let end = base.checked_add(offset(data, offsets + len * size, size)?)?;
        if end > limit {
            return None;
        }
        Some(Self {
            len,
            size,
            offsets,
            base,
            end,
        })
    }
    pub fn item<'a>(&self, data: &'a [u8], i: usize) -> Option<&'a [u8]> {
        data.get(self.range(data, i)?)
    }
    fn range(&self, data: &[u8], i: usize) -> Option<Range<usize>> {
        if i >= self.len {
            return None;
        }
        let start = self.offsets + i * self.size;
        let low = offset(data, start, self.size)?;
        let high = offset(data, start + self.size, self.size)?;
        if low == 0 || high < low || high > self.end - self.base {
            return None;
        }
        Some(self.base + low..self.base + high)
    }
}
fn real(data: &mut &[u8]) -> Option<f32> {
    let mut s = String::new();
    while s.len() < 64 {
        let (&pair, rest) = data.split_first()?;
        *data = rest;
        for n in [pair >> 4, pair & 15] {
            match n {
                0..=9 => s.push(char::from(b'0' + n)),
                10 => s.push('.'),
                11 => s.push('e'),
                12 => s.push_str("e-"),
                14 => s.push('-'),
                15 => return s.parse::<f32>().ok().filter(|n| n.is_finite()),
                _ => return None,
            }
        }
    }
    None
}
// DICT offsets into large CJK collections must retain all 32 integer bits.
type Dict = BTreeMap<u16, Vec<f64>>;
fn dict(mut s: &[u8]) -> Option<Dict> {
    let mut result = Dict::new();
    let mut stack = Vec::new();
    if s.len() > 65536 {
        return None;
    }
    while let Some((&op, rest)) = s.split_first() {
        s = rest;
        if op <= 21 {
            let key = if op == 12 {
                let (&a, rest) = s.split_first()?;
                s = rest;
                1200 + a as u16
            } else {
                op as u16
            };
            result.insert(key, std::mem::take(&mut stack));
        } else {
            if stack.len() >= 512 {
                return None;
            }
            stack.push(match op {
                29 => {
                    let (raw, rest) = s.split_at_checked(4)?;
                    s = rest;
                    i32::from_be_bytes(raw.try_into().ok()?) as f64
                }
                30 => real(&mut s)? as f64,
                _ => program::operand(op, &mut s, false)? as f64,
            });
        }
    }
    Some(result)
}
fn get(d: &Dict, key: u16) -> Option<f32> {
    d.get(&key)?.first().map(|v| *v as f32)
}
fn index(d: &Dict, key: u16) -> Option<usize> {
    d.get(&key)?
        .first()
        .copied()
        .filter(|n| *n >= 0. && *n <= super::MAX_BYTES as f64)
        .map(|n| n as usize)
}
fn matrix(d: &Dict) -> Option<Matrix> {
    let nums: [f64; 6] = d.get(&1207)?.as_slice().try_into().ok()?;
    let m = Matrix::new(nums.map(|x| x as f32));
    (m.valid() && m.det().abs() > 1e-12).then_some(m)
}
// Only absolute DICT offsets cross the removed CharStrings block.
// Local subroutine offsets remain relative to the private dictionary.
#[derive(Default, Clone, Copy)]
struct Cut {
    start: usize,
    end: usize,
}
impl Cut {
    fn position(self, offset: usize) -> Option<usize> {
        if offset < self.start {
            Some(offset)
        } else {
            Some(self.start + offset.checked_sub(self.end)?)
        }
    }
}
fn dictionary(data: &[u8], d: &Dict, matrix: Matrix, cut: Cut) -> Option<Dictionary> {
    let mut fd = Dictionary {
        matrix,
        ..Default::default()
    };
    if let Some(&[length, off]) = d.get(&18).map(Vec::as_slice) {
        let start = cut.position(off as usize)?;
        let privdict = dict(data.get(start..)?.get(..length as usize)?)?;
        fd.nominal = get(&privdict, 21).unwrap_or(0.);
        fd.default_width = get(&privdict, 20).unwrap_or(0.);
        if let Some(base) = index(&privdict, 19)
            && let Some(ix) = Index::read(data, start.checked_add(base)?)
        {
            fd.local = Pool::Indexed(ix)
        }
    }
    Some(fd)
}
fn charset(data: &[u8], p: usize, n: usize) -> Option<Vec<usize>> {
    let mut ids = vec![0];
    if p <= 2 {
        match p {
            0 => ids.extend(1..n),
            1 => ids.extend(EXPERT),
            _ => ids.extend(SUBSET),
        }
        ids.resize(n, 0);
        return Some(ids);
    }
    let format = *data.get(p)?;
    let mut pos = p + 1;
    while ids.len() < n {
        let base = u16_at(data, pos)?;
        pos += 2;
        let add = match format {
            0 => 0,
            1 => {
                pos += 1;
                *data.get(pos - 1)? as usize
            }
            2 => {
                pos += 2;
                u16_at(data, pos - 2)?
            }
            _ => return None,
        };
        ids.extend((base..=base + add).take(n - ids.len()));
    }
    Some(ids)
}
// Some CJK collections encode all 65,535 glyphs as one identity range.
// Keep that representation instead of expanding two large lookup tables.
fn cids(data: &[u8], p: usize, n: usize) -> Option<Cids> {
    if p == 0
        || (p > 2
            && data.get(p) == Some(&2)
            && u16_at(data, p + 1) == Some(1)
            && u16_at(data, p + 3)? + 2 >= n)
    {
        return Some(Cids::Identity(n));
    }
    let ids = charset(data, p, n)?;
    Some(Cids::Mapped(
        ids.into_iter()
            .enumerate()
            .map(|(i, cid)| (cid, i))
            .collect(),
    ))
}
fn fdselect(s: &[u8], p: usize, n: usize) -> Option<Vec<u8>> {
    match *s.get(p)? {
        0 => Some(s.get(p + 1..p + 1 + n)?.to_vec()),
        3 => {
            let mut out = vec![0; n];
            let mut next = 0;
            for i in 0..u16_at(s, p + 1)? {
                let a = p + 3 + 3 * i;
                let start = u16_at(s, a)?.max(next);
                let end = u16_at(s, a + 3)?.min(n);
                if start < end {
                    out[start..end].fill(s[a + 2]);
                    next = end
                }
            }
            Some(out)
        }
        _ => None,
    }
}
fn encoding(s: &[u8], p: usize, ids: &[usize], out: &mut Program) -> Option<()> {
    if p <= 1 {
        out.set_encoding(if p == 0 {
            Encoding::Standard
        } else {
            Encoding::Expert
        });
        return Some(());
    }
    let format = *s.get(p)?;
    let mut at = p + 2;
    let mut gid = 1;
    for _ in 0..*s.get(p + 1)? {
        let a = *s.get(at)?;
        at += 1;
        let span = if format & 127 == 1 {
            at += 1;
            *s.get(at - 1)?
        } else {
            0
        };
        for code in a..=a.saturating_add(span) {
            if gid < ids.len() {
                out.builtin.insert(code, gid);
            }
            gid += 1;
        }
    }
    if format & 128 != 0 {
        let n = *s.get(at)?;
        at += 1;
        let reverse: HashMap<_, _> = ids.iter().enumerate().map(|(i, &k)| (k, i)).collect();
        for _ in 0..n {
            let code = *s.get(at)?;
            let sid = u16_at(s, at + 1)?;
            at += 3;
            if let Some(&id) = reverse.get(&sid) {
                out.builtin.insert(code, id);
            }
        }
    }
    Some(())
}
struct Header {
    names: Index,
    strings: Index,
    global: Index,
    top: Dict,
    chars: usize,
}
fn header(s: &[u8]) -> Option<Header> {
    if *s.first()? != 1 || *s.get(2)? < 4 {
        return None;
    }
    let names = Index::read(s, s[2] as usize)?;
    let top = Index::read(s, names.end)?;
    let strings = Index::read(s, top.end)?;
    let global = Index::read(s, strings.end)?;
    let t = dict(top.item(s, 0)?)?;
    if index(&t, 1206).unwrap_or(2) != 2 {
        return None;
    }
    Some(Header {
        names,
        strings,
        global,
        chars: index(&t, 17)?,
        top: t,
    })
}
pub(super) fn parse(s: &[u8]) -> Option<Program> {
    let h = header(s)?;
    let cs = Index::read(s, h.chars)?;
    program(s, h, Pool::Indexed(cs), Cut::default())
}

/// Read just the used Type 2 programs of a large CID-keyed font. Unlike
/// name-keyed glyphs these have no seac references to other glyphs. Keep
/// all the subroutines and the original glyph IDs. Unsupported layouts
/// go through the ordinary whole-file reader.
pub(super) fn selected(
    bytes: &mut Vec<u8>,
    table: Range<usize>,
    ids: &BTreeSet<usize>,
    read: &mut impl FnMut(usize, &mut [u8]) -> Option<()>,
) -> Option<Program> {
    let mut prefix = vec![0; table.len().min(384 * 1024)];
    read(table.start, &mut prefix)?;
    let h = header(&prefix)?;
    if !h.top.contains_key(&1230) || h.chars < h.global.end {
        return None;
    }
    let cs = Index::read_offsets(&prefix, h.chars, table.len())?;
    let cut = Cut {
        start: h.chars,
        end: cs.end,
    };
    let mut size = h.chars + (table.len() - cs.end);
    let mut ranges = BTreeMap::new();
    for &id in ids {
        let source = cs.range(&prefix, id)?;
        let end = size.checked_add(source.len())?;
        if end > 4 * 1024 * 1024 {
            return None;
        }
        ranges.insert(id, size..end);
        size = end;
    }
    if size > 4 * 1024 * 1024 || size > table.len() {
        return None;
    }
    let start = bytes.len();
    bytes.try_reserve_exact(size).ok()?;
    bytes.resize(start + size, 0);
    let out = &mut bytes[start..];
    out[..h.chars].copy_from_slice(&prefix[..h.chars]);
    let tail = table.len() - cs.end;
    read(table.start + cs.end, &mut out[h.chars..h.chars + tail])?;
    for (&id, dest) in &ranges {
        let source = cs.range(&prefix, id)?;
        read(table.start + source.start, &mut out[dest.clone()])?;
    }
    program(
        &out[..h.chars + tail],
        h,
        Pool::Selected(cs.len, ranges),
        cut,
    )
}

fn program(s: &[u8], h: Header, glyphs: Pool, cut: Cut) -> Option<Program> {
    let Header {
        names,
        strings,
        global,
        top: t,
        ..
    } = h;
    let count = glyphs.len();
    if count == 0 {
        return None;
    }
    let text = |s: &[u8]| String::from_utf8_lossy(&s[..s.len().min(255)]).into_owned();
    let sid = |id: usize| {
        if id < 391 {
            names::name(Encoding::CffStrings, id)
                .unwrap_or("")
                .to_owned()
        } else {
            text(strings.item(s, id - 391).unwrap_or(&[]))
        }
    };
    let field = |key| index(&t, key).map(sid).unwrap_or_default();
    let mut program = Program {
        ps_name: text(names.item(s, 0)?),
        family: field(3),
        style: field(4),
        full_name: field(2),
        angle: get(&t, 1202).filter(|v| v.is_finite()).unwrap_or_default(),
        bbox: t
            .get(&5)
            .and_then(|b| <[f64; 4]>::try_from(b.as_slice()).ok())
            .map(|b| b.map(|v| v as f32))
            .filter(|b| b.iter().all(|v| v.is_finite())),
        underline_pos: get(&t, 1203),
        underline_thickness: get(&t, 1204),
        fixed: get(&t, 1201) == Some(1.),
        global: Pool::Indexed(global),
        glyphs,
        ..Default::default()
    };
    let charset_pos = cut.position(index(&t, 15).unwrap_or(0))?;
    let m = matrix(&t);
    let default = Matrix::scale(0.001, 0.001);
    if t.contains_key(&1230) {
        program.cid = Some(cids(s, charset_pos, count)?);
        if let Some(table) = index(&t, 1236).and_then(|i| Index::read(s, cut.position(i)?)) {
            for i in 0..table.len.min(256) {
                let d = dict(table.item(s, i)?)?;
                let transform = match (m, matrix(&d)) {
                    (Some(a), Some(b)) => a * b,
                    (a, b) => a.or(b).unwrap_or(default),
                };
                program
                    .dictionaries
                    .push(dictionary(s, &d, transform, cut)?);
            }
        }
        if let Some(p) = index(&t, 1237) {
            program.selector = fdselect(s, cut.position(p)?, count)?
        }
    } else {
        let ids = charset(s, charset_pos, count)?;
        let mut room = 4 * 1024 * 1024usize;
        for &code in &ids {
            let key = sid(code);
            room = room.checked_sub(key.len())?;
            program.names.push(key)
        }
        encoding(s, index(&t, 16).unwrap_or(0), &ids, &mut program)?;
    }
    if program.dictionaries.is_empty() {
        program
            .dictionaries
            .push(dictionary(s, &t, m.unwrap_or(default), cut)?)
    }
    Some(program)
}

const EXPERT: &[usize] = &[
    1, 229, 230, 231, 232, 233, 234, 235, 236, 237, 238, 13, 14, 15, 99, 239, 240, 241, 242, 243,
    244, 245, 246, 247, 248, 27, 28, 249, 250, 251, 252, 253, 254, 255, 256, 257, 258, 259, 260,
    261, 262, 263, 264, 265, 266, 109, 110, 267, 268, 269, 270, 271, 272, 273, 274, 275, 276, 277,
    278, 279, 280, 281, 282, 283, 284, 285, 286, 287, 288, 289, 290, 291, 292, 293, 294, 295, 296,
    297, 298, 299, 300, 301, 302, 303, 304, 305, 306, 307, 308, 309, 310, 311, 312, 313, 314, 315,
    316, 317, 318, 158, 155, 163, 319, 320, 321, 322, 323, 324, 325, 326, 150, 164, 169, 327, 328,
    329, 330, 331, 332, 333, 334, 335, 336, 337, 338, 339, 340, 341, 342, 343, 344, 345, 346, 347,
    348, 349, 350, 351, 352, 353, 354, 355, 356, 357, 358, 359, 360, 361, 362, 363, 364, 365, 366,
    367, 368, 369, 370, 371, 372, 373, 374, 375, 376, 377, 378,
];
const SUBSET: &[usize] = &[
    1, 231, 232, 235, 236, 237, 238, 13, 14, 15, 99, 239, 240, 241, 242, 243, 244, 245, 246, 247,
    248, 27, 28, 249, 250, 251, 253, 254, 255, 256, 257, 258, 259, 260, 261, 262, 263, 264, 265,
    266, 109, 110, 267, 268, 269, 270, 272, 300, 301, 302, 305, 314, 315, 158, 155, 163, 320, 321,
    322, 323, 324, 325, 326, 150, 164, 169, 327, 328, 329, 330, 331, 332, 333, 334, 335, 336, 337,
    338, 339, 340, 341, 342, 343, 344, 345, 346,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_identity_range_needs_no_lookup_table() {
        let s = [0, 0, 0, 2, 0, 1, 255, 253];
        let map = cids(&s, 3, 65535).unwrap();
        assert!(matches!(map, Cids::Identity(65535)));
        assert_eq!(map.glyph(65534), Some(65534));
        assert_eq!(map.glyph(65535), None);
        let nonidentity = cids(&[0, 0, 0, 2, 0, 100, 0, 2], 3, 4).unwrap();
        assert_eq!(nonidentity.glyph(100), Some(1));
        assert_eq!(nonidentity.glyph(3), None);
    }
}
