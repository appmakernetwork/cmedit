//! Expand strokes in user space. Every emitted polygon has the same winding,
//! so overlaps at joins are painted once, including translucent strokes.
use super::{Cap, Contour, Join, Matrix, Pen, Point};
use std::f32::consts::TAU;

struct Outline<'a> {
    pen: &'a Pen,
    radius: f32,
    circle: usize,
    m: Matrix,
    left: usize,
    emit: &'a mut dyn FnMut(Point, Point),
}
impl Outline<'_> {
    fn polygon(&mut self, pts: &[Point]) -> Option<()> {
        self.left = self.left.checked_sub(pts.len())?;
        if pts.len() < 3 {
            return Some(());
        }
        let forward = (pts[1] - pts[0]).cross(pts[2] - pts[1]) >= 0.;
        let mut last = self.m.map(*pts.last()?);
        for p in pts {
            let next = self.m.map(*p);
            if forward {
                (self.emit)(last, next)
            } else {
                (self.emit)(next, last)
            }
            last = next;
        }
        Some(())
    }
    fn disk(&mut self, c: Point) -> Option<()> {
        self.left = self.left.checked_sub(self.circle)?;
        let mut last = self.m.map(c + Point::new(self.radius, 0.));
        let start = last;
        for i in 1..self.circle {
            let (s, t) = (TAU * i as f32 / self.circle as f32).sin_cos();
            let next = self.m.map(c + Point::new(t, s) * self.radius);
            (self.emit)(last, next);
            last = next
        }
        (self.emit)(last, start);
        Some(())
    }
    fn join(&mut self, a: Point, b: Point, c: Point) -> Option<()> {
        let (u, v) = ((b - a).unit(), (c - b).unit());
        let cross = u.cross(v);
        if cross.abs() < 0.00001 && u.dot(v) > 0. {
            return Some(());
        }
        let r = if cross > 0. {
            -self.radius
        } else {
            self.radius
        };
        let (p, q) = (b + u.normal() * r, b + v.normal() * r);
        if self.pen.join == Join::Round {
            // Only fill the outside sector. A full disk would extend past
            // a nearby butt cap on a flattened curve.
            let delta = cross.atan2(u.dot(v));
            let steps = (self.circle as f32 * delta.abs() / TAU).ceil().max(1.) as usize;
            let mut prev = p;
            for i in 1..=steps {
                let next = if i == steps {
                    q
                } else {
                    b + Matrix::rotate(delta * i as f32 / steps as f32).map(p - b)
                };
                self.polygon(&[b, prev, next])?;
                prev = next
            }
            return Some(());
        }
        if self.pen.join == Join::Miter && cross.abs() > 0.00001 {
            let pivot = p + u * ((q - p).cross(v) / cross);
            if pivot.distance(b) <= self.pen.miter * self.radius {
                return self.polygon(&[b, p, pivot, q]);
            }
        }
        self.polygon(&[b, p, q])
    }
    fn solid(&mut self, pts: &[Point], closed: bool) -> Option<()> {
        let n = pts.len();
        if n == 0 {
            return Some(());
        }
        if n == 1 {
            return match self.pen.cap {
                Cap::Round => self.disk(pts[0]),
                Cap::Square => {
                    let p = pts[0];
                    let r = self.radius;
                    self.polygon(&super::Rect::new(p.x - r, p.y - r, 2. * r, 2. * r).corners())
                }
                _ => Some(()),
            };
        }
        let n = if closed && pts.first() == pts.last() {
            n - 1
        } else {
            n
        };
        for i in 0..(n - 1 + usize::from(closed)) {
            let (mut a, mut b) = (pts[i], pts[(i + 1) % n]);
            let u = (b - a).unit() * self.radius;
            let v = u.normal();
            if i != 0 || closed {
                self.join(pts[(i + n - 1) % n], a, b)?
            }
            if !closed && self.pen.cap == Cap::Square {
                if i == 0 {
                    a = a - u
                }
                if i + 2 == n {
                    b = b + u
                }
            }
            self.polygon(&[a - v, b - v, b + v, a + v])?;
        }
        if !closed && self.pen.cap == Cap::Round {
            self.disk(pts[0])?;
            self.disk(pts[n - 1])?
        }
        Some(())
    }
    fn dashed(
        &mut self,
        points: &[Point],
        closed: bool,
        pattern: &[f32],
        cycle: f32,
        adjust: Option<Matrix>,
    ) -> Option<()> {
        let map = |p| adjust.map_or(p, |m| m.map(p));
        let mut index = 0;
        let mut remaining = pattern[0];
        let mut offset = self.pen.offset.rem_euclid(cycle);
        while offset >= remaining {
            self.left = self.left.checked_sub(1)?;
            offset -= remaining;
            index += 1;
            remaining = pattern[index % pattern.len()]
        }
        remaining -= offset;
        let mut drawn = vec![map(points[0])];
        for i in 1..points.len() + usize::from(closed) {
            let mut at = points[i - 1];
            let end = points[i % points.len()];
            let mut dist = (end - at).length();
            while dist > 0.00001 {
                self.left = self.left.checked_sub(1)?;
                let n = remaining.min(dist);
                let next = if n == dist {
                    end
                } else {
                    at.lerp(end, n / dist)
                };
                if index % 2 == 0 && n > 0. {
                    drawn.push(map(next))
                }
                dist -= n;
                remaining -= n;
                at = next;
                if remaining <= 0.00001 {
                    if index % 2 == 0 {
                        self.solid(&drawn, false)?
                    }
                    index += 1;
                    remaining = pattern[index % pattern.len()];
                    drawn.clear();
                    drawn.push(map(at));
                }
            }
        }
        if index % 2 == 0 && drawn.len() > 1 {
            self.solid(&drawn, false)?
        }
        Some(())
    }
}
pub(super) fn expand(
    contours: &[Contour],
    m: Matrix,
    p: &Pen,
    mut emit: impl FnMut(Point, Point),
) -> Option<()> {
    let mut radius = p.width * 0.5;
    let hair = radius <= 0. || (p.adjust && !p.fixed && p.width * m.det().abs() < m.max_scale());
    let fixed = p.fixed || hair;
    if hair {
        radius = 0.5
    }
    let size = if fixed {
        radius
    } else {
        radius * m.max_scale()
    };
    let mut edge = Outline {
        pen: p,
        radius,
        circle: ((size.sqrt() * 6.).ceil() as usize).clamp(8, 128),
        m: if fixed { Matrix::ID } else { m },
        left: 600_000,
        emit: &mut emit,
    };
    let dash = &p.dash;
    let cycle = dash.iter().sum::<f32>() * if dash.len() % 2 == 1 { 2. } else { 1. };
    let pattern = cycle > 0.0001 && cycle.is_finite() && dash.iter().all(|v| *v >= 0.);
    for contour in contours {
        let mapped;
        let dashed = pattern && contour.points.len() >= 2;
        let adjust = hair && !p.fixed && dashed;
        let pts = if fixed && !adjust {
            mapped = contour.points.iter().map(|q| m.map(*q)).collect::<Vec<_>>();
            &mapped
        } else {
            &contour.points
        };
        if dashed {
            edge.dashed(pts, contour.closed, dash, cycle, adjust.then_some(m))?
        } else {
            edge.solid(pts, contour.closed)?
        }
    }
    Some(())
}
