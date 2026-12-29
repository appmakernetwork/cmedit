//! Unhinted TrueType outlines, including point-matched components.
//! The optional hinting pass shares this decoder. Visits and points share a
//! budget so recursive and empty-component fans also terminate.
use super::{Face, u16_at as u, u32_at as wide};
use crate::vector::{Matrix, Path, Point, Rect};

pub(super) struct Reader<'a>(pub(super) &'a [u8]);
impl Reader<'_> {
    fn byte(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }
    fn word(&mut self) -> Option<usize> {
        Some(u16::from_be_bytes([self.byte()?, self.byte()?]) as usize)
    }
    fn fraction(&mut self) -> Option<f32> {
        Some(self.word()? as i16 as f32 / 16384.)
    }
    fn coord(&mut self, flag: u8, short: u8, same: u8) -> Option<i32> {
        Some(if flag & short != 0 {
            let byte = self.byte()? as i32;
            if flag & same != 0 { byte } else { -byte }
        } else if flag & same != 0 {
            0
        } else {
            self.word()? as i16 as i32
        })
    }
}
impl Reader<'_> {
    pub(super) fn component(&mut self) -> Option<(usize, usize, i32, i32, Matrix)> {
        let flags = self.word()?;
        let sub = self.word()?;
        let xy = flags & 2 != 0;
        let mut arg = || -> Option<i32> {
            if flags & 1 == 0 {
                let a = self.byte()?;
                Some(if xy { a as i8 as i32 } else { a as i32 })
            } else {
                let a = self.word()?;
                Some(if xy { a as i16 as i32 } else { a as i32 })
            }
        };
        let (a, b) = (arg()?, arg()?);
        let m = if flags & 8 != 0 {
            let k = self.fraction()?;
            Matrix::scale(k, k)
        } else if flags & 64 != 0 {
            Matrix::scale(self.fraction()?, self.fraction()?)
        } else if flags & 128 != 0 {
            Matrix(
                self.fraction()?,
                self.fraction()?,
                self.fraction()?,
                self.fraction()?,
                0.,
                0.,
            )
        } else {
            Matrix::ID
        };

        Some((flags, sub, a, b, m))
    }
}
#[derive(Default)]
pub(super) struct Outline {
    pub(super) points: Vec<(Point, bool)>,
    pub(super) ends: Vec<usize>,
}
impl Outline {
    pub(super) fn simple(&mut self, s: &[u8], n: usize, left: &mut usize) -> Option<()> {
        if n == 0 {
            return Some(());
        }
        let len = u(s, 8 + 2 * n)? + 1;
        *left = left.checked_sub(len)?;
        let base = self.points.len();
        let mut prev = 0;
        for j in 0..n {
            let end = u(s, 10 + j * 2)? + 1;
            if end <= prev || end > len {
                return None;
            }
            self.ends.push(base + end);
            prev = end;
        }
        let p = 10 + 2 * n;
        let mut data = Reader(s.get(p + 2 + u(s, p)?..)?);
        let mut flags = Vec::with_capacity(len);
        while flags.len() < len {
            let f = data.byte()?;
            let count = 1 + if f & 8 != 0 { data.byte()? as usize } else { 0 };
            if flags.len() + count > len {
                return None;
            }
            flags.resize(flags.len() + count, f)
        }
        let (mut x, mut y) = (0i32, 0i32);
        self.points.reserve(len);
        for &f in &flags {
            x = x.checked_add(data.coord(f, 2, 16)?)?;
            self.points.push((Point::new(x as f32, 0.), f & 1 != 0))
        }
        for (p, &f) in self.points[base..].iter_mut().zip(&flags) {
            y = y.checked_add(data.coord(f, 4, 32)?)?;
            p.0.y = y as f32
        }
        Some(())
    }
    fn append(&mut self, face: &Face, glyph: usize, depth: usize, left: &mut usize) -> Option<()> {
        if *left < 64 || depth > 10 {
            return Some(());
        }
        *left -= 64;
        let s = face.glyf(glyph)?;
        if s.is_empty() {
            return Some(());
        }
        let n = u(s, 0)? as i16;
        if n >= 0 {
            return self.simple(s, n as usize, left);
        }
        let base = self.points.len();
        let mut data = Reader(s.get(10..)?);
        for _ in 0..1024 {
            if *left < 64 || depth >= 10 {
                break;
            }
            let (flags, sub, a, b, m) = data.component()?;
            let xy = flags & 2 != 0;
            let child = self.points.len();
            self.append(face, sub, depth + 1, left)?;
            let delta = if xy {
                let offset = Point::new(a as f32, b as f32);
                if flags & 0x1800 == 0x800 {
                    m.map(offset)
                } else {
                    offset
                }
            } else if let (Some(&(p, _)), Some(&(q, _))) = (
                self.points[base..child].get(a as usize),
                self.points[child..].get(b as usize),
            ) {
                p - m.map(q)
            } else {
                Point::default()
            };
            for (p, _) in &mut self.points[child..] {
                *p = m.map(*p) + delta
            }
            if flags & 32 == 0 {
                break;
            }
        }
        Some(())
    }
    pub fn read(face: &Face, glyph: usize) -> Option<Self> {
        let mut out = Self::default();
        let mut fuel = 200_000;
        out.append(face, glyph, 0, &mut fuel)?;
        Some(out)
    }
    pub fn control_box(&self) -> Option<Rect> {
        Rect::points(self.points.iter().map(|p| p.0))
    }
    pub fn path(&self, em: f32) -> Path {
        let scale = Matrix::scale(1. / em, -1. / em);
        let mut path = Path::default();
        let mut start = 0usize;
        for &end in &self.ends {
            let mut pts = &self.points[start..end];
            start = end;
            if pts.is_empty() {
                continue;
            }
            let first = pts[0];
            let last = pts[pts.len() - 1];
            let from = if first.1 {
                pts = &pts[1..];
                first.0
            } else if last.1 {
                pts = &pts[..pts.len() - 1];
                last.0
            } else {
                (first.0 + last.0) * 0.5
            };
            let mut at = from;
            let mut ctrl = None;
            path.mov(scale.map(from));
            for &(to, on) in pts.iter().chain(std::iter::once(&(from, true))) {
                if let Some(c) = ctrl {
                    let p = if on { to } else { (c + to) * 0.5 };
                    path.cubic(
                        scale.map(at + (c - at) * (2. / 3.)),
                        scale.map(p + (c - p) * (2. / 3.)),
                        scale.map(p),
                    );
                    at = p;
                } else if on {
                    if to != from {
                        path.line(scale.map(to))
                    }
                    at = to;
                }
                ctrl = (!on).then_some(to)
            }
            path.close();
        }
        path
    }
}
impl Face {
    pub(super) fn glyf(&self, gid: usize) -> Option<&[u8]> {
        if gid >= self.count {
            return None;
        }
        let loc = self.table(b"loca");
        let data = self.table(b"glyf");
        let read = |i: usize| {
            if self.long_loca {
                wide(loc, i * 4)
            } else {
                u(loc, i * 2).map(|v| v * 2)
            }
        };
        data.get(read(gid)?..read(gid + 1)?)
    }
    /// Cheap baseline-relative extent in em units. Tall or composite
    /// glyphs already have their ink bounds in the glyf header.
    pub fn vertical_bounds(&self, gid: usize) -> Option<(f32, f32)> {
        let b = self.glyf(gid)?;
        if u(b, 0)? == 0 {
            return None;
        }
        // TrueType uses a y-up baseline. Both extrema change sign in
        // page space, including a positive yMin on raised operators.
        let top = -(u(b, 8)? as i16 as f32) / self.units;
        let bottom = -(u(b, 4)? as i16 as f32) / self.units;
        (top <= bottom).then_some((top, bottom))
    }
    /// Font-unit bounds used by the independent glyph checker. Composites
    /// can have rounded headers even when their transformed points differ.
    pub fn outline_bounds(&self, gid: usize) -> Option<(bool, Rect, Rect)> {
        let b = self.glyf(gid)?;
        let count = u(b, 0)? as i16;
        if count == 0 {
            return None;
        }
        let a = |n| u(b, n).map(|v| v as i16 as f32);
        let x = a(2)?;
        let y = a(4)?;
        Some((
            count > 0,
            Rect::new(x, y, a(6)? - x, a(8)? - y),
            Outline::read(self, gid)?.control_box()?,
        ))
    }
}
