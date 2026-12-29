//! Projection, control-value point moves, deltas and IUP interpolation.
use super::*;
impl Machine {
    fn point(&self, zone: usize, id: usize) -> Option<Pt> {
        self.zones[zone].get(id).copied()
    }
    fn shift(&mut self, z: usize, p: usize, dy: i64, touch: u8) {
        if let Some(t) = self.zones[z].get_mut(p) {
            if self.iup != 3 {
                t.current.1 = wrap(t.current.1 + dy)
            }
            t.touched |= touch;
        }
    }
    fn move_by(&mut self, z: usize, p: usize, d: i64) {
        self.shift(
            z,
            p,
            muldiv(d, self.gs.free.1, self.gs.dot()),
            self.gs.axis(),
        )
    }
    fn origin(&mut self, z: usize, p: usize, value: V) {
        if let Some(t) = self.zones[z].get_mut(p) {
            t.original = value;
            t.current = value
        }
    }
    fn distance(&self, a: Pt, b: Pt, ip: bool) -> i64 {
        if self.gs.zp[..if ip { 3 } else { 2 }].contains(&0) {
            return self.gs.dual.dot(a.original - b.original);
        }
        let d = a.units - b.units;
        if self.composite {
            self.gs.dual.dot(d)
        } else if self.scale.0 == self.scale.1 {
            let v = self.gs.dual.dot(d);
            if ip { v } else { fix(v, self.scale.0) }
        } else {
            self.gs.dual.dot(d.scale(self.scale))
        }
    }
    fn absolute(&mut self, op: u8) {
        let z = self.gs.zp[0];
        let value = if op >= 0x3e {
            let i = self.index();
            self.cvt.get(i).copied()
        } else {
            Some(0)
        };
        let p = self.index();
        if let Some(v) = value {
            if op >= 0x3e && z == 0 {
                self.origin(z, p, self.gs.free.vector(v, UNIT))
            }
            if let Some(pt) = self.point(z, p) {
                let orig = self.gs.proj.dot(pt.current);
                let value = if op < 0x3e || op & 1 != 0 && (v - orig).abs() > self.gs.cut {
                    orig
                } else {
                    v
                };
                let target = if op & 1 != 0 {
                    self.gs.distance(value)
                } else {
                    value
                };
                self.move_by(z, p, target - orig)
            }
        }
        self.gs.rp[0] = p;
        self.gs.rp[1] = p;
    }
    fn relative(&mut self, op: u8) {
        let g = self.gs;
        let [z0, z1, _] = g.zp;
        let r = g.rp[0];
        let indirect = op >= 0xe0;
        let cvt = if indirect {
            let i = self.pop();
            if i == -1 {
                Some(0)
            } else {
                self.cvt.get(i as usize).copied()
            }
        } else {
            Some(0)
        };
        let p = self.index();
        if let (Some(base), Some(mut pt), Some(mut value)) =
            (self.point(z0, r), self.point(z1, p), cvt)
        {
            let single = |x: i64| {
                if (x - g.single).abs() < g.single_cut {
                    if x < 0 { -g.single } else { g.single }
                } else {
                    x
                }
            };
            let org = if indirect {
                value = single(value);
                if z1 == 0 {
                    self.origin(0, p, base.original + g.free.vector(value, UNIT));
                    pt = self.zones[0][p]
                }
                let d = g.dual.dot(pt.original - base.original);
                if g.auto_flip && value ^ d < 0 {
                    value = -value
                }
                if op & 4 != 0 && z0 == z1 && (value - d).abs() > g.cut {
                    value = d
                }
                d
            } else {
                value = single(self.distance(pt, base, false));
                value
            };
            if op & 4 != 0 {
                value = g.distance(value)
            }
            if op & 8 != 0 {
                value = if org >= 0 {
                    value.max(g.minimum)
                } else {
                    value.min(-g.minimum)
                }
            }
            let cur = g.proj.dot(pt.current - base.current);
            self.move_by(z1, p, value - cur);
        }
        self.gs.rp = [if op & 16 != 0 { p } else { r }, r, p]
    }
    fn interpolate(&mut self) -> Option<()> {
        let [z0, z1, z2] = self.gs.zp;
        let base = self.point(z0, self.gs.rp[1]);
        let edge = self.point(z1, self.gs.rp[2]);
        for _ in 0..self.pts()? {
            let p = self.index();
            if let (Some(a), Some(b), Some(t)) = (base, edge, self.point(z2, p)) {
                let range = self.distance(b, a, true);
                let old = self.distance(t, a, true);
                let now = self.gs.proj.dot(t.current - a.current);
                let target = if old == 0 {
                    0
                } else if range == 0 {
                    now
                } else {
                    muldiv(old, self.gs.proj.dot(b.current - a.current), range)
                };
                self.move_by(z2, p, target - now)
            }
        }
        Some(())
    }
    fn delta(&mut self, op: u8) -> Option<()> {
        let base = match op {
            0x5d | 0x73 => 0,
            0x71 | 0x74 => 16,
            _ => 32,
        };
        let count = self.pop().clamp(0, 65535) as usize;
        self.charge(count)?;
        let z = self.gs.zp[0];
        for _ in 0..count {
            let i = self.index();
            let arg = self.pop();
            if self.ppem.1 != self.gs.delta_base + base + ((arg >> 4) & 15) {
                continue;
            }
            let mut n = (arg & 15) - 8;
            if n >= 0 {
                n += 1
            }
            let amount = (n * 64) >> self.gs.delta_shift;
            if op >= 0x73 {
                if let Some(v) = self.cvt.get_mut(i) {
                    *v += amount
                }
            } else if self.iup != 3
                && let Some(t) = self.point(z, i)
                && (self.composite && self.gs.free.1 != 0 || t.touched & 2 != 0)
            {
                self.move_by(z, i, amount)
            }
        }
        Some(())
    }
    fn offset(&mut self, op: u8) -> Option<()> {
        let g = self.gs;
        let (zr, r) = if op & 1 == 0 {
            (g.zp[1], g.rp[2])
        } else {
            (g.zp[0], g.rp[1])
        };
        let amount = self
            .point(zr, r)
            .map(|t| muldiv(g.proj.dot(t.current - t.original), g.free.1, g.dot()));
        let z = g.zp[2];
        if op <= 0x33 {
            for _ in 0..self.pts()? {
                let p = self.index();
                if let Some(d) = amount {
                    self.shift(z, p, d, g.axis())
                }
            }
        } else {
            let idx = self.index();
            let Some(d) = amount else { return Some(()) };
            let (z, start, end, touch) = if op <= 0x35 {
                if z == 0 && idx == 0 {
                    (0, 0, self.zones[0].len(), true)
                } else if z == 1 && idx < self.ends.len() {
                    (
                        1,
                        if idx > 0 { self.ends[idx - 1] } else { 0 },
                        self.ends[idx],
                        true,
                    )
                } else {
                    return Some(());
                }
            } else if idx <= 1 {
                (
                    idx,
                    0,
                    if idx == 0 {
                        self.zones[0].len()
                    } else {
                        self.ends.last().copied().unwrap_or(0)
                    },
                    false,
                )
            } else {
                return Some(());
            };
            self.charge(end.saturating_sub(start))?;
            for p in start..end {
                if z != zr || r != p {
                    self.shift(z, p, d, if touch { g.axis() } else { 0 })
                }
            }
        }
        Some(())
    }
    fn iup_y(&mut self) -> Option<()> {
        self.charge(self.zones[1].len())?;
        let mut start = 0;
        let mut hits = Vec::new();
        for &end in &self.ends {
            let points = self.zones[1].get_mut(start..end)?;
            start = end;
            hits.clear();
            hits.extend((0..points.len()).filter(|&i| points[i].touched & 2 != 0));
            if hits.is_empty() {
                continue;
            }
            if let &[i] = hits.as_slice() {
                let delta = points[i].current.1 - points[i].original.1;
                for p in points {
                    if p.touched & 2 == 0 {
                        p.current.1 = wrap(p.current.1 + delta)
                    }
                }
                continue;
            }
            for k in 0..hits.len() {
                let i = hits[k];
                let j = hits[(k + 1) % hits.len()];
                let (mut a, mut b) = (points[i], points[j]);
                if a.units.1 > b.units.1 {
                    std::mem::swap(&mut a, &mut b)
                }
                let trivial = a.current.1 == b.current.1 || a.units.1 == b.units.1;
                let scale = if trivial {
                    0
                } else {
                    muldiv(b.current.1 - a.current.1, 65536, b.units.1 - a.units.1)
                };
                let mut n = (i + 1) % points.len();
                while n != j {
                    let p = &mut points[n];
                    let o = p.original.1;
                    p.current.1 = wrap(if o <= a.original.1 {
                        o + a.current.1 - a.original.1
                    } else if o >= b.original.1 {
                        o + b.current.1 - b.original.1
                    } else if trivial {
                        a.current.1
                    } else {
                        a.current.1 + fix(p.units.1 - a.units.1, scale)
                    });
                    n = (n + 1) % points.len()
                }
            }
        }
        Some(())
    }
    fn intersect(&mut self) {
        let [z0, z1, z2] = self.gs.zp;
        let (b1, b0, a1, a0, p) = (
            self.index(),
            self.index(),
            self.index(),
            self.index(),
            self.index(),
        );
        let (Some(a), Some(b), Some(c), Some(d)) = (
            self.point(z1, a0),
            self.point(z1, a1),
            self.point(z0, b0),
            self.point(z0, b1),
        ) else {
            return;
        };
        let u = b.current - a.current;
        let v = d.current - c.current;
        let off = c.current - a.current;
        let cross = |x: V, y: V| x.0 as f64 * y.1 as f64 - x.1 as f64 * y.0 as f64;
        let det = cross(u, v);
        let dot = u.0 as f64 * v.0 as f64 + u.1 as f64 * v.1 as f64;
        if let Some(q) = self.zones[z2].get_mut(p) {
            q.current.1 = if 19. * det.abs() > dot.abs() {
                wrap(
                    (a.current.1 as f64 + u.1 as f64 * cross(off, v) / det).round_ties_even()
                        as i64,
                )
            } else {
                (a.current.1 + b.current.1 + c.current.1 + d.current.1).div_euclid(4)
            };
            q.touched |= 3
        }
    }
    pub(super) fn point_op(&mut self, op: u8) -> Option<()> {
        let g = self.gs;
        let [z0, z1, z2] = g.zp;
        let r = g.rp[0];
        match op {
            0x0f => self.intersect(),
            0x27 => {
                let p2 = self.index();
                let p1 = self.index();
                if let (Some(a), Some(b)) = (self.point(z0, p2), self.point(z1, p1)) {
                    let d = g.proj.dot(a.current - b.current).div_euclid(2);
                    self.move_by(z1, p1, d);
                    self.move_by(z0, p2, -d)
                }
            }
            0x29 => {
                let p = self.index();
                if let Some(q) = self.zones[z0].get_mut(p) {
                    q.touched &= !g.axis()
                }
            }
            0x2e | 0x2f | 0x3e | 0x3f => self.absolute(op),
            0x30 | 0x31 if self.iup != 3 => {
                self.iup |= if op == 0x30 { 2 } else { 1 };
                if op == 0x30 {
                    self.iup_y()?
                }
            }
            0x32..=0x37 => self.offset(op)?,
            0x38 => {
                let dy = muldiv(self.pop(), g.free.1, UNIT);
                for _ in 0..self.pts()? {
                    let p = self.index();
                    if let Some(t) = self.point(z2, p) {
                        let allow = z2 == 0
                            || self.iup != 3
                                && (self.composite && g.free.1 != 0 || t.touched & 2 != 0);
                        if allow {
                            self.shift(z2, p, dy, g.axis())
                        } else {
                            self.shift(z2, p, 0, g.axis() & 1)
                        }
                    }
                }
            }
            0x39 => self.interpolate()?,
            0x3a | 0x3b => {
                let d = self.pop();
                let p = self.index();
                if let (Some(a), Some(mut b)) = (self.point(z0, r), self.point(z1, p)) {
                    if z1 == 0 {
                        self.origin(0, p, a.original + g.free.vector(d, g.dot()));
                        b = self.zones[0][p]
                    }
                    self.move_by(z1, p, d - g.proj.dot(b.current - a.current));
                    self.gs.rp = [if op & 1 != 0 { p } else { r }, r, p]
                }
            }
            0x3c => {
                for _ in 0..self.pts()? {
                    let p = self.index();
                    if let (Some(a), Some(b)) = (self.point(z0, r), self.point(z1, p)) {
                        self.move_by(z1, p, g.proj.dot(a.current - b.current))
                    }
                }
            }
            0x46 | 0x47 => {
                let p = self.index();
                let dist = self.point(z2, p).map_or(0, |t| {
                    if op == 0x46 {
                        g.proj.dot(t.current)
                    } else {
                        g.dual.dot(t.original)
                    }
                });
                self.push(dist)?
            }
            0x48 => {
                let v = self.pop();
                let p = self.index();
                if let Some(t) = self.point(z2, p) {
                    self.move_by(z2, p, v - g.proj.dot(t.current));
                    if z2 == 0 {
                        let t = &mut self.zones[0][p];
                        t.original = t.current
                    }
                }
            }
            0x49 | 0x4a => {
                let k = self.index();
                let l = self.index();
                let v = if let (Some(a), Some(b)) = (self.point(z0, l), self.point(z1, k)) {
                    if op == 0x49 {
                        g.proj.dot(a.current - b.current)
                    } else {
                        self.distance(a, b, false)
                    }
                } else {
                    0
                };
                self.push(v)?
            }
            0x5d | 0x71..=0x75 => self.delta(op)?,
            0x80 => {
                for _ in 0..self.pts()? {
                    let i = self.index();
                    if self.iup != 3
                        && let Some(p) = self.zones[z0].get_mut(i)
                    {
                        p.on = !p.on
                    }
                }
            }
            0x81 | 0x82 => {
                let hi = self.index();
                let lo = self.index();
                if self.iup != 3 && hi < self.zones[z0].len() && lo <= hi {
                    self.charge(1 + hi - lo)?;
                    for q in &mut self.zones[z0][lo..=hi] {
                        q.on = op == 0x81
                    }
                }
            }
            0xc0..=0xff => self.relative(op),
            _ => (),
        }
        Some(())
    }
}
