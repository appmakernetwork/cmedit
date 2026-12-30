//! Expand strokes in user space. Trace both sides of a polyline, or
//! emit consistently oriented pieces for round joins and degenerate
//! input. Nonzero fill paints overlapping translucent strokes once.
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
    // Walk the two parallel sides in opposite directions. Each join
    // contributes its exposed boundary only. The inner cut cannot
    // consume more than half of either incident segment: even two
    // adjacent sharp turns then leave those segments in order. As in
    // the original RasterGeom stroker, route a tight inner corner
    // through the centre instead. Nonzero fill handles the overlap.
    fn connected(&mut self, pts: &[Point], closed: bool) -> Option<()> {
        let n = pts.len();
        self.left = self.left.checked_sub(4 * (n - 1 + usize::from(closed)))?;
        let r = self.radius;
        let miter = 2. / self.pen.miter.max(1.).powi(2);
        let square = self.pen.cap == Cap::Square;
        let dir = |d: Point| {
            let len = d.length();
            (d * (1. / len.max(1e-12)), len)
        };
        let mut start = None;
        let mut tail = None;
        for reverse in [false, true] {
            let point = |i| pts[if reverse { n - 1 - i } else { i }];
            let mut prior = dir(point(0) - point(n - 1));
            let mut line = |p: Point| {
                let next = self.m.map(p);
                if let Some(last) = tail {
                    (self.emit)(last, next);
                } else {
                    start = Some(next);
                }
                tail = Some(next);
            };
            for i in 0..n {
                let p = point(i);
                let (a, len_a) = prior;
                if !closed && i + 1 == n {
                    let end = if square { p + a * r } else { p };
                    line(end - a.normal() * r);
                    break;
                }
                let (b, len_b) = dir(point(if i + 1 == n { 0 } else { i + 1 }) - p);
                prior = (b, len_b);
                if !closed && i == 0 {
                    let origin = if square { p - b * r } else { p };
                    line(origin - b.normal() * r);
                    continue;
                }
                let cr = a.cross(b);
                let dot = a.dot(b);
                let denom = 1. + dot;
                let use_miter = self.pen.join == Join::Miter && denom >= miter;
                // Keep the same expansion ceiling as the separate
                // segment rectangles and wedges.
                if !reverse && !(cr.abs() < 0.00001 && dot > 0.) {
                    self.left = self.left.checked_sub(if use_miter { 4 } else { 3 })?;
                }
                let outer = cr >= 0.;
                let meet = if outer {
                    use_miter
                } else {
                    2. * r * cr.abs() <= len_a.min(len_b) * denom
                };
                if cr == 0. && dot > 0. {
                    line(p - a.normal() * r);
                } else if denom > 1e-6 && meet {
                    // The bisector avoids subtracting two nearly equal
                    // offset endpoints at a shallow turn.
                    line(p - (a + b).normal() * (r / denom));
                } else {
                    line(p - a.normal() * r);
                    if !outer {
                        line(p);
                    }
                    line(p - b.normal() * r);
                }
            }
            if closed || reverse {
                (self.emit)(tail.take()?, start.take()?);
            }
        }
        if !closed && self.pen.cap == Cap::Round {
            self.disk(pts[0])?;
            self.disk(pts[n - 1])?;
        }
        Some(())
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
        let pts = &pts[..n];
        // A fixed-width transform or dash cut can collapse a segment.
        // Keep the original independent pieces when a direction or
        // an extreme miter would make the bisector ill-conditioned.
        let regular = |a: Point, b: Point| {
            let d = b - a;
            (1e-18..=1e30).contains(&d.dot(d))
        };
        if self.pen.join != Join::Round
            && n >= 3
            && self.pen.miter <= 1000.
            && self.radius <= 1e15
            && (!closed || regular(pts[0], pts[n - 1]))
            && pts.windows(2).all(|p| regular(p[0], p[1]))
        {
            self.connected(pts, closed)
        } else {
            self.pieces(pts, closed)
        }
    }
    fn pieces(&mut self, pts: &[Point], closed: bool) -> Option<()> {
        let n = pts.len();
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
        if !offset.is_finite() || offset >= cycle {
            offset = 0.
        }
        // A zero-length on interval exactly at the start is a dot when
        // it has a round or square cap. Do not skip it while phasing.
        while offset > 0. && offset >= remaining {
            self.left = self.left.checked_sub(1)?;
            offset -= remaining;
            index += 1;
            remaining = pattern[index % pattern.len()];
        }
        remaining -= offset;
        let start_on = index % 2 == 0;
        let mut first: Option<Vec<Point>> = None;
        let mut drawn = vec![map(points[0])];
        for i in 1..points.len() + usize::from(closed) {
            let a = points[i - 1];
            let b = points[i % points.len()];
            let distance = (b - a).length();
            if !distance.is_finite() || distance <= 0. {
                continue;
            }
            let mut pos = 0.;
            // Strict comparison leaves the endpoint in its own dash.
            // Never start another dot exactly at the end of the path.
            while distance - pos > remaining {
                self.left = self.left.checked_sub(1)?;
                pos += remaining;
                let p = map(a.lerp(b, pos / distance));
                if index % 2 == 0 {
                    if drawn.last() != Some(&p) {
                        drawn.push(p);
                    }
                    if closed && start_on && first.is_none() {
                        first = Some(std::mem::take(&mut drawn));
                    } else {
                        self.solid(&drawn, false)?;
                    }
                }
                index += 1;
                remaining = pattern[index % pattern.len()];
                drawn.clear();
                drawn.push(p);
            }
            remaining -= distance - pos;
            if index % 2 == 0 {
                drawn.push(map(b))
            }
        }
        if index % 2 == 0 {
            if let Some(begin) = first {
                // A dash spanning the closing vertex has a join there,
                // not two end caps. Only the first dash needs retaining.
                drawn.extend_from_slice(&begin[1..]);
                self.solid(&drawn, false)?;
            } else {
                self.solid(&drawn, closed && start_on)?;
            }
        } else if let Some(begin) = first {
            self.solid(&begin, false)?;
        }
        Some(())
    }
}
pub(crate) fn expand(
    contours: &[Contour],
    m: Matrix,
    p: &Pen,
    emit: impl FnMut(Point, Point),
) -> Option<()> {
    expand_limited(contours, m, p, 600_000, emit)
}
pub(super) fn expand_limited(
    contours: &[Contour],
    m: Matrix,
    p: &Pen,
    limit: usize,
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
        circle: ((size.sqrt() * 10.).ceil() as usize)
            .clamp(12, 128)
            .next_multiple_of(4),
        m: if fixed { Matrix::ID } else { m },
        left: limit,
        emit: &mut emit,
    };
    let dash = &p.dash;
    let repeats = 1 + dash.len() % 2;
    let cycle = dash.iter().sum::<f32>() * repeats as f32;
    let pattern = cycle > 0. && cycle.is_finite() && dash.iter().all(|v| *v >= 0.) && {
        // Estimate before expanding. CMeDit strokes excessively dense
        // patterns solid, bounding both tessellation and clock time.
        let mut intervals = contours.len() as f64;
        let map = |q| if p.fixed { m.map(q) } else { q };
        for contour in contours {
            let points = &contour.points;
            let mut length = 0.;
            for pair in points.windows(2) {
                length += f64::from(map(pair[0]).distance(map(pair[1])));
            }
            if contour.closed && points.len() > 1 {
                length += f64::from(map(points[0]).distance(map(points[points.len() - 1])));
            }
            intervals += length / f64::from(cycle);
        }
        intervals * (dash.len() * repeats) as f64 <= 100_000.
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(pts: &[Point], closed: bool, pen: &Pen, connected: bool) -> Vec<(Point, Point)> {
        let mut edges = vec![];
        let mut path = Outline {
            pen,
            radius: pen.width * 0.5,
            circle: 20,
            m: Matrix::ID,
            left: 600000,
            emit: &mut |a, b| edges.push((a, b)),
        };
        if connected {
            path.connected(pts, closed)
        } else {
            path.pieces(pts, closed)
        }
        .unwrap();
        edges
    }
    fn contains(edges: &[(Point, Point)], p: Point) -> bool {
        let mut level = 0;
        for &(a, b) in edges {
            if (p.y < a.y) != (p.y < b.y) {
                let dx = b.x as f64 - a.x as f64;
                let t = (p.y as f64 - a.y as f64) / (b.y as f64 - a.y as f64);
                if a.x as f64 + t * dx > p.x as f64 {
                    level += if b.y > a.y { 1 } else { -1 };
                }
            }
        }
        level != 0
    }
    #[test]
    fn joined_offsets_cover_the_segment_union_at_tight_turns_and_crossings() {
        for coords in [
            [(5., 5.), (20., 8.), (18., 23.), (8., 21.)],
            [(2., 4.), (23., 4.), (23., 5.), (8., 5.)],
            [(5., 5.), (23., 21.), (5., 21.), (23., 5.)],
            [(4., 4.), (20., 4.), (4., 4.), (15., 20.)],
            [(27., 10.), (4., 12.), (16., 12.1), (2., 19.)],
            [(9., 4.), (9., 24.), (9.2, 23.8), (9., 8.)],
        ] {
            let pts = coords.map(|(x, y)| Point::new(x, y));
            for closed in [false, true] {
                for (join, miter) in [(Join::Miter, 1.5), (Join::Miter, 8.), (Join::Bevel, 4.)] {
                    for cap in [Cap::Butt, Cap::Square, Cap::Round] {
                        let pen = Pen {
                            width: 5.,
                            cap,
                            join,
                            miter,
                            ..Pen::default()
                        };
                        let original = edges(&pts, closed, &pen, false);
                        let outline = edges(&pts, closed, &pen, true);
                        for i in 0..3600 {
                            let p = Point::new(
                                (i % 60) as f32 * 0.5 + 0.121,
                                (i / 60) as f32 * 0.5 + 0.217,
                            );
                            assert_eq!(
                                contains(&outline, p),
                                contains(&original, p),
                                "{coords:?} {closed:?} {pen:?} at {p:?}"
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn a_polyline_reduces_edges_without_bypassing_the_expansion_limit() {
        let pts: Vec<_> = (0..1001)
            .map(|i| Point::new(i as f32, (i % 2) as f32))
            .collect();
        let pen = Pen::default();
        assert_eq!(edges(&pts, false, &pen, true).len(), 2 * pts.len());
        let c = Contour {
            points: pts,
            closed: false,
        };
        assert!(expand_limited(&[c], Matrix::ID, &pen, 4000, |_, _| {}).is_none());
    }
}
