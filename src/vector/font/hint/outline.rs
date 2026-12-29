//! Simple and compound glyph loading. Composite offsets and attachment
//! points are computed separately in unscaled and hinted coordinates.
use super::super::glyf::Reader;
use super::*;
struct Loaded {
    raw: Outline,
    positions: Vec<V>,
}
fn signed(s: &[u8], at: usize) -> i64 {
    u16_at(s, at).unwrap_or_default() as i16 as i64
}
fn metrics(s: &[u8], n: usize, id: usize) -> (i64, i64) {
    let adv = u16_at(s, 4 * id.min(n.saturating_sub(1))).unwrap_or_default() as i64;
    let pos = if id < n {
        4 * id + 2
    } else {
        4 * n + 2 * (id - n)
    };
    (signed(s, pos), adv)
}
fn phantoms(face: &Face, id: usize, data: &[u8]) -> [V; 4] {
    let (lsb, width) = metrics(face.table(b"hmtx"), face.hmetrics, id);
    let left = signed(data, 2) - lsb;
    let vn = u16_at(face.table(b"vhea"), 34).unwrap_or_default();
    let (top, height) = if vn > 0 && !face.table(b"vmtx").is_empty() {
        let (tsb, advance) = metrics(face.table(b"vmtx"), vn, id);
        (signed(data, 8) + tsb, advance)
    } else {
        let os = face.table(b"OS/2");
        let (s, k) = if os.len() >= 72 {
            (os, 68)
        } else {
            (face.table(b"hhea"), 4)
        };
        let asc = signed(s, k);
        (asc, (asc - signed(s, k + 2)).abs())
    };
    [
        V(left, 0),
        V(left + width, 0),
        V(0, top),
        V(0, top - height),
    ]
}
fn instructions(data: &[u8]) -> Option<&[u8]> {
    data.get(2..2 + u16_at(data, 0)?)
}
fn units(p: Point) -> V {
    V(p.x.round_ties_even() as i64, p.y.round_ties_even() as i64)
}
impl Size {
    fn load(
        &self,
        face: &Face,
        id: usize,
        depth: u8,
        fuel: &mut usize,
        points: &mut usize,
    ) -> Option<Loaded> {
        if depth > 10 {
            return None;
        }
        *points = points.checked_sub(1)?;
        let bytes = face.glyf(id)?;
        let mut raw = Outline::default();
        let mut positions = vec![];
        if bytes.len() < 10 {
            return Some(Loaded { raw, positions });
        }
        let n = signed(bytes, 0);
        let scale = self.prepared.scale;
        let mut code = &[][..];
        if n >= 0 {
            let n = n as usize;
            raw.simple(bytes, n, points)?;
            if n > 0 {
                code = instructions(bytes.get(10 + n * 2..)?)?
            }
            positions.extend(raw.points.iter().map(|&(p, _)| units(p).scale(scale)));
        } else {
            let mut input = Reader(bytes.get(10..)?);
            for _ in 0..1024 {
                let (flags, child, a, b, m) = input.component()?;
                let mut part = self.load(face, child, depth + 1, fuel, points)?;
                let i = raw.points.len();
                for (p, _) in &mut part.raw.points {
                    *p = m.map(*p)
                }
                if m != crate::vector::Matrix::ID {
                    for v in &mut part.positions {
                        *v = units(m.map(Point::new(v.0 as f32, v.1 as f32)));
                        v.0 = wrap(v.0);
                        v.1 = wrap(v.1)
                    }
                }
                let (offset, device) = if flags & 2 != 0 {
                    let arg = Point::new(a as f32, b as f32);
                    let d = if flags & 0x1800 == 0x800 {
                        m.map(arg)
                    } else {
                        arg
                    };
                    let mut pt = units(d).scale(scale);
                    if flags & 4 != 0 {
                        pt.1 = pix(pt.1)
                    }
                    (d, pt)
                } else if a >= 0
                    && b >= 0
                    && (a as usize) < i
                    && (b as usize) < part.positions.len()
                {
                    (
                        raw.points[a as usize].0 - part.raw.points[b as usize].0,
                        positions[a as usize] - part.positions[b as usize],
                    )
                } else {
                    (Point::default(), V::default())
                };
                raw.points
                    .extend(part.raw.points.into_iter().map(|(p, on)| (p + offset, on)));
                raw.ends
                    .extend(part.raw.ends.into_iter().map(|end| end + i));
                positions.extend(part.positions.into_iter().map(|pt| pt + device));
                if flags & 32 == 0 {
                    if flags & 256 != 0 {
                        code = instructions(input.0)?
                    }
                    break;
                }
            }
        }
        if !code.is_empty() {
            *fuel = fuel.checked_sub(self.cost() / 32 + positions.len())?;
            let mut vm = self.prepared.clone();
            vm.composite = n < 0;
            vm.fuel = (*fuel).min(STEPS);
            let available = vm.fuel;
            vm.ends = raw.ends.clone();
            let z = &mut vm.zones[1];
            z.reserve(raw.points.len() + 4);
            for (&(p, on), &at) in raw.points.iter().zip(&positions) {
                z.push(Pt {
                    units: if n < 0 { at } else { units(p) },
                    current: at,
                    original: at,
                    on,
                    touched: 0,
                });
            }
            for (i, unit) in phantoms(face, id, bytes).into_iter().enumerate() {
                let v = unit.scale(scale);
                let current = if i < 2 {
                    V(pix(v.0), v.1)
                } else {
                    V(v.0, pix(v.1))
                };
                z.push(Pt {
                    units: if n < 0 { v } else { unit },
                    current,
                    original: v,
                    on: true,
                    touched: 0,
                })
            }
            let _ = vm.run(code, 0);
            *fuel = fuel.saturating_sub(available - vm.fuel);
            for (i, (point, pos)) in raw.points.iter_mut().zip(&mut positions).enumerate() {
                let t = vm.zones[1][i];
                point.1 = t.on;
                *pos = t.current
            }
        }
        Some(Loaded { raw, positions })
    }
    pub fn vertical_points(&self, face: &Face, id: usize) -> Option<Vec<i32>> {
        let mut steps = STEPS;
        let got = self.load(face, id, 0, &mut steps, &mut 200_000)?;
        Some(got.positions.into_iter().map(|v| v.1 as i32).collect())
    }
    pub fn path(&self, face: &Face, id: usize) -> Option<Path> {
        let mut steps = STEPS;
        self.path_checked(face, id, &mut steps)
    }
    pub(crate) fn path_checked(&self, face: &Face, id: usize, steps: &mut usize) -> Option<Path> {
        let before = (*steps).min(STEPS);
        let mut fuel = before;
        let mut points = 200000.min(*steps);
        let result = self.load(face, id, 0, &mut fuel, &mut points);
        *steps = steps.saturating_sub(before - fuel + 200000.min(*steps) - points);
        let mut got = result?;
        let scale = face.units as f64 / (64. * self.ppem_y);
        for ((p, _), v) in got.raw.points.iter_mut().zip(got.positions) {
            p.y = (v.1 as f64 * scale) as f32
        }
        Some(got.raw.path(face.units))
    }
}
