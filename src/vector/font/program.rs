//! The common, non-executable subset of Type 1 and Type 2 charstrings.
//! Unknown operators cannot run PostScript. All subroutines of a glyph,
//! including composed accents, consume one work allowance.
use super::{
    cff::Index,
    names::{self, Encoding},
};
use crate::vector::{Matrix, Path, Point};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

#[derive(Default)]
pub(super) enum Pool {
    #[default]
    Empty,
    Indexed(Index),
    /// Document-local CID glyphs. Keep the font's original glyph numbers
    /// so the metrics, kerning, FDSelect and cache keys remain valid.
    Selected(usize, BTreeMap<usize, Range<usize>>),
    Owned(Vec<Vec<u8>>),
}
impl Pool {
    pub fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::Indexed(i) => i.len,
            Self::Selected(n, _) => *n,
            Self::Owned(v) => v.len(),
        }
    }
    fn get<'a>(&'a self, data: &'a [u8], gid: usize) -> Option<&'a [u8]> {
        match self {
            Self::Empty => None,
            Self::Indexed(index) => index.item(data, gid),
            Self::Selected(_, ranges) => data.get(ranges.get(&gid)?.clone()),
            Self::Owned(v) => v.get(gid).map(Vec::as_slice),
        }
    }
    fn sub<'a>(&'a self, data: &'a [u8], value: f32, type1: bool) -> Option<&'a [u8]> {
        let bias = if type1 {
            0
        } else {
            match self.len() {
                0..1240 => 107,
                1240..33900 => 1131,
                _ => 32768,
            }
        };
        let idx = (value as i32).checked_add(bias)?;
        self.get(data, usize::try_from(idx).ok()?)
    }
}
#[derive(Default)]
pub(super) struct Dictionary {
    pub matrix: Matrix,
    pub local: Pool,
    pub default_width: f32,
    pub nominal: f32,
}
pub(super) enum Cids {
    Identity(usize),
    Mapped(HashMap<usize, usize>),
}
impl Cids {
    pub fn glyph(&self, cid: usize) -> Option<usize> {
        match self {
            Self::Identity(n) => (cid < *n).then_some(cid),
            Self::Mapped(map) => map.get(&cid).copied(),
        }
    }
}
#[derive(Default)]
pub(super) struct Program {
    pub type1: bool,
    pub cid: Option<Cids>,
    pub names: Vec<String>,
    pub builtin: HashMap<u8, usize>,
    pub glyphs: Pool,
    pub global: Pool,
    pub dictionaries: Vec<Dictionary>,
    pub selector: Vec<u8>,
    pub ps_name: String,
    pub family: String,
    pub style: String,
    pub full_name: String,
    pub fixed: bool,
    pub italic: bool,
    pub angle: f32,
    pub bbox: Option<[f32; 4]>,
    pub underline_pos: Option<f32>,
    pub underline_thickness: Option<f32>,
}
impl Program {
    pub fn set_encoding(&mut self, encoding: Encoding) {
        let ids: HashMap<_, _> = self
            .names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.as_str(), i))
            .collect();
        self.builtin = (0..=255u8)
            .filter_map(|c| Some((c, *ids.get(names::name(encoding, c as usize)?)?)))
            .collect()
    }
    pub fn outline(&self, bytes: &[u8], id: usize, width_only: bool) -> (Path, f32) {
        let mut budget = 200_000;
        self.draw(bytes, id, width_only, &mut budget, 0)
            .unwrap_or_default()
    }
    fn draw(
        &self,
        bytes: &[u8],
        id: usize,
        width_only: bool,
        budget: &mut usize,
        depth: usize,
    ) -> Option<(Path, f32)> {
        if depth > 4 || *budget == 0 {
            return None;
        }
        let fd = *self.selector.get(id).unwrap_or(&0) as usize;
        let d = self.dictionaries.get(fd)?;
        let mut state = State {
            width_only,
            type1: self.type1,
            ..Default::default()
        };
        let mut cx = Ctx {
            program: self,
            bytes,
            d,
            budget,
        };
        let result = state.execute(&mut cx, self.glyphs.get(bytes, id)?, 0);
        let transform = Matrix::scale(1., -1.) * d.matrix;
        let width = state.width.unwrap_or(d.default_width) * d.matrix.0;
        if width_only {
            return Some((Path::default(), width));
        }
        state.close();
        if let Some((delta, base, accent)) = state.seac
            && result.is_some()
        {
            let glyph = |code| {
                let key = names::name(Encoding::Standard, code)?;
                self.names.iter().position(|n| n == key)
            };
            if let (Some(b), Some(a)) = (glyph(base), glyph(accent)) {
                let (mut path, _) = self.draw(bytes, b, false, budget, depth + 1)?;
                let (accent, _) = self.draw(bytes, a, false, budget, depth + 1)?;
                let shift = transform.map(delta) - transform.map(Point::default());
                path.0
                    .extend(accent.map(Matrix::translate(shift.x, shift.y)).0);
                return Some((path, width));
            }
        }
        Some((state.path.map(transform), width))
    }
}
struct Ctx<'a, 'b> {
    program: &'a Program,
    bytes: &'a [u8],
    d: &'a Dictionary,
    budget: &'b mut usize,
}
#[derive(Default)]
struct State {
    type1: bool,
    width_only: bool,
    stack: Vec<f32>,
    temp: [f32; 32],
    other: Vec<f32>,
    path: Path,
    at: Point,
    open: bool,
    side: f32,
    width: Option<f32>,
    flex: Option<Vec<Point>>,
    seac: Option<(Point, usize, usize)>,
    stems: usize,
}
pub(super) fn operand(op: u8, data: &mut &[u8], type1: bool) -> Option<f32> {
    let mut take = |n| {
        let (b, rest) = data.split_at_checked(n)?;
        *data = rest;
        Some(b)
    };
    Some(match op {
        28 => i16::from_be_bytes(take(2)?.try_into().ok()?) as f32,
        29 => i32::from_be_bytes(take(4)?.try_into().ok()?) as f32,
        32..=246 => op as f32 - 139.,
        247..=250 => (op - 247) as f32 * 256. + take(1)?[0] as f32 + 108.,
        251..=254 => -((op - 251) as f32 * 256. + take(1)?[0] as f32 + 108.),
        255 => {
            i32::from_be_bytes(take(4)?.try_into().ok()?) as f32 / if type1 { 1. } else { 65536. }
        }
        _ => return None,
    })
}
impl State {
    fn close(&mut self) {
        if self.open {
            self.path.close();
            self.open = false
        }
    }
    fn begin(&mut self) {
        if !self.open {
            self.path.mov(self.at);
            self.open = true
        }
    }
    fn mov(&mut self, x: f32, y: f32) {
        self.at = self.at + Point::new(x, y);
        if let Some(f) = self.flex.as_mut() {
            if f.len() < 8 {
                f.push(self.at)
            }
        } else {
            self.close()
        }
    }
    fn line(&mut self, x: f32, y: f32) {
        self.begin();
        self.at = self.at + Point::new(x, y);
        self.path.line(self.at)
    }
    fn curve(&mut self, [a, b, c, d, e, f]: [f32; 6]) {
        self.begin();
        let p = self.at + Point::new(a, b);
        let q = p + Point::new(c, d);
        self.at = q + Point::new(e, f);
        self.path.cubic(p, q, self.at)
    }
    fn clear_op(&mut self, op: u16, v: &[f32]) {
        let x = v.first().copied().unwrap_or(0.);
        let y = v.get(1).copied().unwrap_or(0.);
        match op {
            1 | 3 | 18 | 19 | 20 | 23 => self.stems += v.len() / 2,
            4 => self.mov(0., x),
            21 => self.mov(x, y),
            22 => self.mov(x, 0.),
            5 | 25 => {
                let n = if op == 25 {
                    v.len().saturating_sub(6)
                } else {
                    v.len()
                };
                for pair in v[..n].as_chunks::<2>().0 {
                    self.line(pair[0], pair[1])
                }
                if let Ok(args) = v[n..].try_into() {
                    self.curve(args)
                }
            }
            6 | 7 => {
                for (i, &n) in v.iter().enumerate() {
                    if (op == 6) == i.is_multiple_of(2) {
                        self.line(n, 0.)
                    } else {
                        self.line(0., n)
                    }
                }
            }
            8 | 24 => {
                let (chunks, tail) = v.as_chunks::<6>();
                for &c in chunks {
                    self.curve(c)
                }
                if op == 24
                    && let &[dx, dy] = tail
                {
                    self.line(dx, dy)
                }
            }
            9 if self.type1 => self.close(),
            13 | 1207 if self.type1 => {
                let (dy, width) = if op == 13 {
                    (0., y)
                } else {
                    (y, v.get(2).copied().unwrap_or(0.))
                };
                self.side = x;
                self.width = Some(width);
                self.mov(x, dy)
            }
            14 if !self.type1 => {
                if let &[x, y, b, a] = v {
                    self.seac = Some((Point::new(x, y), b as usize, a as usize))
                }
            }
            26 | 27 | 30 | 31 => {
                let alternating = op >= 30;
                let mut h = op == 27 || op == 31;
                let initial = !alternating && v.len() % 4 == 1;
                let mut extra = if initial { x } else { 0. };
                let mut args = &v[usize::from(initial)..];
                while let [a, b, c, d, rest @ ..] = args {
                    let last = if alternating && rest.len() == 1 {
                        rest[0]
                    } else {
                        0.
                    };
                    self.curve(match (h, alternating) {
                        (true, false) => [*a, extra, *b, *c, *d, 0.],
                        (false, false) => [extra, *a, *b, *c, 0., *d],
                        (true, true) => [*a, 0., *b, *c, last, *d],
                        (false, true) => [0., *a, *b, *c, *d, last],
                    });
                    if alternating {
                        h = !h
                    }
                    extra = 0.;
                    args = rest;
                }
            }
            1206 if self.type1 => {
                if let &[bearing, x, y, b, a] = v {
                    self.seac = Some((
                        Point::new(self.side + x - bearing, y),
                        b as usize,
                        a as usize,
                    ))
                }
            }
            1233 if self.type1 => self.at = Point::new(x, y),
            1234 if v.len() == 7 => {
                self.curve([x, 0., y, v[2], v[3], 0.]);
                self.curve([v[4], 0., v[5], -v[2], v[6], 0.])
            }
            1235 if v.len() == 13 => {
                self.curve(v[..6].try_into().unwrap());
                self.curve(v[6..12].try_into().unwrap())
            }
            1236 if v.len() == 9 => {
                self.curve([x, y, v[2], v[3], v[4], 0.]);
                self.curve([v[5], 0., v[6], v[7], v[8], -y - v[3] - v[7]])
            }
            1237 if v.len() == 11 => {
                let dx = x + v[2] + v[4] + v[6] + v[8];
                let dy = y + v[3] + v[5] + v[7] + v[9];
                let (a, b) = if dx.abs() > dy.abs() {
                    (v[10], -dy)
                } else {
                    (-dx, v[10])
                };
                self.curve(v[..6].try_into().unwrap());
                self.curve([v[6], v[7], v[8], v[9], a, b])
            }
            _ => (),
        }
    }

    fn other_subr(&mut self) -> Option<()> {
        let sub = self.stack.pop()? as i32;
        let n = (self.stack.pop()? as usize).min(self.stack.len());
        let params = self.stack.split_off(self.stack.len() - n);
        self.other.clear();
        match sub {
            1 => {
                self.begin();
                self.flex = Some(vec![])
            }
            2 => (),
            0 => {
                if let Some(f) = self.flex.take()
                    && let &[_, x, y] = params.as_slice()
                {
                    self.other.extend([y, x]);
                    if f.len() == 7 {
                        self.path.cubic(f[1], f[2], f[3]);
                        self.path.cubic(f[4], f[5], f[6]);
                        self.at = f[6]
                    } else {
                        self.at = Point::new(x, y);
                        self.path.line(self.at)
                    }
                }
            }
            _ => self.other.extend(params.into_iter().rev()),
        }
        Some(())
    }
    fn arithmetic(&mut self, op: u16) -> Option<()> {
        let stack = &mut self.stack;
        let value = match op {
            1203 | 1204 | 1210 | 1211 | 1212 | 1215 | 1224 => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                match op {
                    1203 => u8::from(a != 0. && b != 0.) as f32,
                    1204 => u8::from(a != 0. || b != 0.) as f32,
                    1210 => a + b,
                    1211 => a - b,
                    1212 => {
                        if b != 0. {
                            a / b
                        } else {
                            0.
                        }
                    }
                    1215 => u8::from(a == b) as f32,
                    _ => a * b,
                }
            }
            1205 => u8::from(stack.pop()? == 0.) as f32,
            1209 => stack.pop()?.abs(),
            1214 => -stack.pop()?,
            1218 => {
                stack.pop()?;
                return Some(());
            }
            1220 => {
                let i = stack.pop()? as usize;
                let x = stack.pop()?;
                *self.temp.get_mut(i)? = x;
                return Some(());
            }
            1221 => *self.temp.get(stack.pop()? as usize)?,
            1222 => {
                let d = stack.pop()?;
                let c = stack.pop()?;
                let b = stack.pop()?;
                let a = stack.pop()?;
                if c <= d { a } else { b }
            }
            1223 => 0.5,
            1226 => stack.pop()?.max(0.).sqrt(),
            1227 => *stack.last()?,
            1228 => {
                let n = stack.len().checked_sub(2)?;
                stack.swap(n, n + 1);
                return Some(());
            }
            1229 => {
                let i = stack.pop()? as usize;
                stack.iter().rev().nth(i).copied().unwrap_or(0.)
            }
            1230 => {
                let j = stack.pop()? as i32;
                let n = stack.pop()? as usize;
                let base = stack.len().checked_sub(n)?;
                if n == 0 {
                    return None;
                }
                stack[base..].rotate_right(j.rem_euclid(n as i32) as usize);
                return Some(());
            }
            _ => return None,
        };
        if !value.is_finite() {
            return None;
        }
        stack.push(value);
        Some(())
    }
    // Some(true) ends the entire glyph. Some(false) returns to the caller.
    fn execute(&mut self, cx: &mut Ctx<'_, '_>, mut data: &[u8], depth: usize) -> Option<bool> {
        if depth > 10 {
            return None;
        }
        while let Some((&b, rest)) = data.split_first() {
            data = rest;
            *cx.budget = cx.budget.checked_sub(1)?;
            if self.stack.len() > 512 || self.path.0.len() > 65536 {
                return None;
            }
            if b >= 32 || b == 28 && !self.type1 {
                self.stack.push(operand(b, &mut data, self.type1)?);
                continue;
            }
            let op = if b == 12 {
                let (&next, rest) = data.split_first()?;
                data = rest;
                1200 + next as u16
            } else {
                b as u16
            };
            match op {
                10 | 29 => {
                    let pool = if op == 10 {
                        &cx.d.local
                    } else {
                        &cx.program.global
                    };
                    let sub = pool.sub(cx.bytes, self.stack.pop()?, self.type1)?;
                    if self.execute(cx, sub, depth + 1)? {
                        return Some(true);
                    }
                    continue;
                }
                11 => return Some(false),
                1216 if self.type1 => {
                    self.other_subr()?;
                    continue;
                }
                1217 if self.type1 => {
                    if let Some(x) = self.other.pop() {
                        self.stack.push(x)
                    }
                    continue;
                }
                1203..=1205 | 1209..=1212 | 1214 | 1215 | 1218 | 1220..=1224 | 1226..=1230 => {
                    self.arithmetic(op)?;
                    continue;
                }
                _ => (),
            }
            let mut args = std::mem::take(&mut self.stack);
            if self.width.is_none() && !self.type1 && matches!(op, 1 | 3 | 4 | 14 | 18..=23) {
                let given = match op {
                    21 => args.len() > 2,
                    22 | 4 => args.len() > 1,
                    14 => matches!(args.len(), 1 | 5),
                    _ => args.len() % 2 == 1,
                };
                self.width = Some(if given {
                    cx.d.nominal + args.remove(0)
                } else {
                    cx.d.default_width
                });
            }
            self.clear_op(op, &args);
            args.clear();
            self.stack = args;
            if op == 14 || self.seac.is_some() || self.width_only && self.width.is_some() {
                return Some(true);
            }
            if matches!(op, 19 | 20) && !self.type1 {
                data = data.get(self.stems.div_ceil(8)..)?
            }
            if !self.at.valid() {
                return None;
            }
        }
        Some(false)
    }
}
