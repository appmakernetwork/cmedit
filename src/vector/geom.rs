//! Y-down scene geometry. Matrix composition is outer × inner.
pub use crate::picture::Point;
use std::ops::{Add, Mul, Sub};

impl Add for Point {
    type Output = Self;
    #[inline]
    fn add(self, r: Self) -> Self {
        Self::new(self.x + r.x, self.y + r.y)
    }
}
impl Sub for Point {
    type Output = Self;
    #[inline]
    fn sub(self, r: Self) -> Self {
        Self::new(self.x - r.x, self.y - r.y)
    }
}
impl Mul<f32> for Point {
    type Output = Self;
    #[inline]
    fn mul(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k)
    }
}
impl Point {
    #[inline]
    pub fn dot(self, b: Self) -> f32 {
        self.x * b.x + self.y * b.y
    }
    #[inline]
    pub fn cross(self, b: Self) -> f32 {
        self.x * b.y - self.y * b.x
    }
    pub fn valid(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    pub fn length(self) -> f32 {
        // Horizontal and vertical axes are exact and common for text.
        if self.y == 0. {
            self.x.abs()
        } else if self.x == 0. {
            self.y.abs()
        } else {
            self.x.hypot(self.y)
        }
    }
    pub fn normal(self) -> Self {
        Self::new(-self.y, self.x)
    }
    pub fn unit(self) -> Self {
        self * (1. / self.length().max(1e-12))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub f32, pub f32, pub f32, pub f32, pub f32, pub f32);
impl Default for Matrix {
    fn default() -> Self {
        Self::ID
    }
}
impl Matrix {
    pub const ID: Self = Self(1., 0., 0., 1., 0., 0.);
    pub fn new([a, b, c, d, e, f]: [f32; 6]) -> Self {
        Self(a, b, c, d, e, f)
    }
    pub fn translate(x: f32, y: f32) -> Self {
        Self(1., 0., 0., 1., x, y)
    }
    pub fn scale(x: f32, y: f32) -> Self {
        Self(x, 0., 0., y, 0., 0.)
    }
    pub fn rotate(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self(c, s, -s, c, 0., 0.)
    }
    pub fn around(self, p: Point) -> Self {
        Self::translate(p.x, p.y) * self * Self::translate(-p.x, -p.y)
    }
    #[inline]
    pub fn map(self, p: Point) -> Point {
        Point::new(
            self.0 * p.x + self.2 * p.y + self.4,
            self.1 * p.x + self.3 * p.y + self.5,
        )
    }
    pub fn det(self) -> f32 {
        self.0 * self.3 - self.1 * self.2
    }
    pub fn max_scale(self) -> f32 {
        self.0.hypot(self.1).max(self.2.hypot(self.3))
    }
    pub fn valid(self) -> bool {
        [self.0, self.1, self.2, self.3, self.4, self.5]
            .iter()
            .all(|v| v.is_finite() && v.abs() < 1e15)
    }
    pub fn inverse(self) -> Option<Self> {
        let Self(a, b, c, d, e, f) = self;
        let k = self.det().recip();
        let m = Self(
            k * d,
            -k * b,
            -k * c,
            k * a,
            k * (f * c - e * d),
            k * (e * b - f * a),
        );
        m.valid().then_some(m)
    }
}
impl Mul for Matrix {
    type Output = Self;
    fn mul(self, r: Self) -> Self {
        let Self(a, b, c, d, e, f) = self;
        let Self(i, j, k, l, x, y) = r;
        Self(
            a * i + c * j,
            b * i + d * j,
            a * k + c * l,
            b * k + d * l,
            a * x + c * y + e,
            b * x + d * y + f,
        )
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn corners(self) -> [Point; 4] {
        [
            Point::new(self.x, self.y),
            Point::new(self.right(), self.y),
            Point::new(self.right(), self.bottom()),
            Point::new(self.x, self.bottom()),
        ]
    }
    pub fn right(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn matrix(self) -> Matrix {
        Matrix::translate(self.x, self.y) * Matrix::scale(self.w, self.h)
    }
    pub fn pad(self, d: f32) -> Self {
        Self::new(self.x - d, self.y - d, self.w + 2. * d, self.h + 2. * d)
    }
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    pub fn intersects(self, r: Self) -> bool {
        self.x < r.right() && r.x < self.right() && self.y < r.bottom() && r.y < self.bottom()
    }
    pub fn intersection(self, r: Self) -> Self {
        let x = self.x.max(r.x);
        let y = self.y.max(r.y);
        Self::new(
            x,
            y,
            (self.right().min(r.right()) - x).max(0.),
            (self.bottom().min(r.bottom()) - y).max(0.),
        )
    }
    pub fn union(self, r: Self) -> Self {
        let x = self.x.min(r.x);
        let y = self.y.min(r.y);
        Self::new(
            x,
            y,
            self.right().max(r.right()) - x,
            self.bottom().max(r.bottom()) - y,
        )
    }
    pub fn points(iter: impl IntoIterator<Item = Point>) -> Option<Self> {
        let (mut x, mut y, mut x2, mut y2) = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        for p in iter {
            if !p.valid() {
                return None;
            }
            x = x.min(p.x);
            y = y.min(p.y);
            x2 = x2.max(p.x);
            y2 = y2.max(p.y)
        }
        (x <= x2 && y <= y2).then(|| Self::new(x, y, x2 - x, y2 - y))
    }
    pub fn map(self, m: Matrix) -> Self {
        Self::points(self.corners().map(|p| m.map(p))).unwrap_or_default()
    }
    pub fn fit(self, dest: Self, aspect: &str) -> Matrix {
        if self.w <= 0. || self.h <= 0. {
            return Matrix::translate(dest.x - self.x, dest.y - self.y);
        }
        let (sx, sy) = (dest.w / self.w, dest.h / self.h);
        let (sx, sy) = if aspect.trim_start().starts_with("none") {
            (sx, sy)
        } else {
            let scale = if aspect.contains("slice") {
                sx.max(sy)
            } else {
                sx.min(sy)
            };
            (scale, scale)
        };
        let factor = |min, max| {
            if aspect.contains(min) {
                0.
            } else if aspect.contains(max) {
                1.
            } else {
                0.5
            }
        };
        let dx = (dest.w - self.w * sx) * factor("xMin", "xMax");
        let dy = (dest.h - self.h * sy) * factor("YMin", "YMax");
        Matrix::translate(dest.x + dx, dest.y + dy)
            * Matrix::scale(sx, sy)
            * Matrix::translate(-self.x, -self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verb {
    Move(Point),
    Line(Point),
    Cubic(Point, Point, Point),
    Close,
}
#[derive(Debug, Default, Clone)]
pub struct Path(pub Vec<Verb>);
impl Path {
    pub fn mov(&mut self, p: Point) {
        self.0.push(Verb::Move(p))
    }
    pub fn line(&mut self, p: Point) {
        self.0.push(Verb::Line(p))
    }
    pub fn cubic(&mut self, a: Point, b: Point, c: Point) {
        self.0.push(Verb::Cubic(a, b, c))
    }
    pub fn close(&mut self) {
        self.0.push(Verb::Close)
    }
    pub fn polygon(points: &[Point], closed: bool) -> Self {
        let mut path = Self(Vec::with_capacity(
            points.len() + usize::from(closed && !points.is_empty()),
        ));
        if let Some((first, rest)) = points.split_first() {
            path.mov(*first);
            for &p in rest {
                path.line(p)
            }
            if closed {
                path.close()
            }
        }
        path
    }
    pub fn rect(r: Rect) -> Self {
        Self::polygon(&r.corners(), true)
    }
    pub fn ellipse(center: Point, rx: f32, ry: f32) -> Self {
        // Start at three o'clock. The start and direction are visible
        // in a dash pattern and in text placed along the perimeter.
        if rx <= 0. || ry <= 0. {
            return Self::default();
        }
        let mut p = Self(Vec::with_capacity(6));
        let at = |x, y| center + Point::new(rx * x, ry * y);
        let k = 0.5522848;
        p.mov(at(1., 0.));
        p.cubic(at(1., k), at(k, 1.), at(0., 1.));
        p.cubic(at(-k, 1.), at(-1., k), at(-1., 0.));
        p.cubic(at(-1., -k), at(-k, -1.), at(0., -1.));
        p.cubic(at(k, -1.), at(1., -k), at(1., 0.));
        p.close();
        p
    }
    pub fn rounded(r: Rect, rx: f32, ry: f32) -> Self {
        if r.w <= 0. || r.h <= 0. {
            return Self::default();
        }
        if rx <= 0. || ry <= 0. {
            return Self::rect(r);
        }
        let (x, y, b, d) = (r.x, r.y, r.right(), r.bottom());
        let (u, v) = (rx.min(r.w / 2.), ry.min(r.h / 2.));
        let (ku, kv) = (u * 0.5522848, v * 0.5522848);
        let p = Point::new;
        let mut a = Self(Vec::with_capacity(10));
        a.mov(p(x + u, y));
        a.line(p(b - u, y));
        a.cubic(p(b - u + ku, y), p(b, y + v - kv), p(b, y + v));
        a.line(p(b, d - v));
        a.cubic(p(b, d - v + kv), p(b - u + ku, d), p(b - u, d));
        a.line(p(x + u, d));
        a.cubic(p(x + u - ku, d), p(x, d - v + kv), p(x, d - v));
        a.line(p(x, y + v));
        a.cubic(p(x, y + v - kv), p(x + u - ku, y), p(x + u, y));
        a.close();
        a
    }
    pub fn map(&self, m: Matrix) -> Self {
        use Verb::*;
        Self(
            self.0
                .iter()
                .map(|v| match *v {
                    Move(p) => Move(m.map(p)),
                    Line(p) => Line(m.map(p)),
                    Close => Close,
                    Cubic(a, b, c) => Cubic(m.map(a), m.map(b), m.map(c)),
                })
                .collect(),
        )
    }
    pub fn bounds(&self) -> Option<Rect> {
        let (mut lo, mut hi) = (
            Point::new(f32::INFINITY, f32::INFINITY),
            Point::new(f32::NEG_INFINITY, f32::NEG_INFINITY),
        );
        let mut add = |p: Point| {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y)
        };
        let mut last = Point::default();
        let mut start = last;
        // Validate even control points. One invalid coordinate invalidates
        // the command, not just the two edges that happen to meet there.
        let safe = |p: Point| p.x.abs() < 1e15 && p.y.abs() < 1e15;
        for v in &self.0 {
            match *v {
                Verb::Move(p) | Verb::Line(p) if !safe(p) => return None,
                Verb::Cubic(a, b, c) if !safe(a) || !safe(b) || !safe(c) => return None,
                Verb::Move(p) => {
                    start = p;
                    last = p;
                    add(p)
                }
                Verb::Line(p) => {
                    last = p;
                    add(p)
                }
                Verb::Close => last = start,
                Verb::Cubic(a, b, q) => {
                    add(q);
                    for (p0, p1, p2, p3) in [(last.x, a.x, b.x, q.x), (last.y, a.y, b.y, q.y)] {
                        // Near-quadratic cubics have one very distant root.
                        // Subtracting nearly equal f32 values for the other
                        // one can chop the top off a cropped curve.
                        let [p0, p1, p2, p3] = [p0, p1, p2, p3].map(f64::from);
                        let u = p3 - 3. * p2 + 3. * p1 - p0;
                        let v = p0 - 2. * p1 + p2;
                        let w = p1 - p0;
                        let roots = if u == 0. {
                            [-w / (2. * v), f64::NAN]
                        } else {
                            let k = -v - (v * v - u * w).sqrt().copysign(v);
                            [k / u, w / k]
                        };
                        for t in roots.map(|x| x as f32) {
                            if t > 0. && t < 1. {
                                let m = 1. - t;
                                add(last * (m * m * m)
                                    + a * (3. * t * m * m)
                                    + b * (3. * t * t * m)
                                    + q * (t * t * t))
                            }
                        }
                    }
                    last = q
                }
            }
        }
        // Stay conservative under cancellation (e.g. -1e11 through +10).
        let extent = |a: f32, b: f32| {
            let d = b - a;
            if a + d < b { d.next_up() } else { d }
        };
        (lo.valid() && hi.valid())
            .then(|| Rect::new(lo.x, lo.y, extent(lo.x, hi.x), extent(lo.y, hi.y)))
    }
    /// Flatten into separate source-space contours. Absolute tolerance
    /// comes from the caller's current view transform.
    pub fn contours(&self, tolerance: f32) -> Option<Vec<Contour>> {
        self.contours_limited(tolerance, 262_144)
    }
    pub(super) fn contours_limited(&self, tolerance: f32, mut left: usize) -> Option<Vec<Contour>> {
        let (mut contours, mut points) = (vec![], vec![]);
        let mut last = Point::default();
        let mut has_segment = false;
        for verb in &self.0 {
            if left == 0 {
                return None;
            }
            left -= 1;
            if matches!(verb, Verb::Move(_) | Verb::Close) && !points.is_empty() {
                if *verb == Verb::Close {
                    last = points[0]
                }
                // A moveto alone is not a stroke. A zero-length line or
                // close still has caps, even when only one point remains.
                if has_segment || *verb == Verb::Close {
                    contours.push(Contour {
                        points: std::mem::take(&mut points),
                        closed: *verb == Verb::Close,
                    });
                } else {
                    points.clear()
                }
                has_segment = false;
            }
            match *verb {
                Verb::Move(p) => {
                    points.push(p);
                    last = p
                }
                Verb::Line(p) => {
                    has_segment = true;
                    if points.is_empty() {
                        points.push(last)
                    }
                    if last != p {
                        points.push(p)
                    }
                    last = p
                }
                Verb::Cubic(a, b, p) => {
                    has_segment = true;
                    if points.is_empty() {
                        points.push(last)
                    }
                    split(
                        &mut points,
                        [last, a, b, p],
                        tolerance.max(1e-7),
                        &mut left,
                        0,
                    )?;
                    last = p;
                }
                Verb::Close => {}
            }
        }
        if has_segment && !points.is_empty() {
            contours.push(Contour {
                points,
                closed: false,
            })
        }
        Some(contours)
    }
}
fn split(
    out: &mut Vec<Point>,
    [p, a, b, q]: [Point; 4],
    tol: f32,
    left: &mut usize,
    depth: usize,
) -> Option<()> {
    if *left == 0 {
        return None;
    }
    *left -= 1;
    let d = q - p;
    // Include reversals along the chord in the flatness test.
    let u = (a - p) * 3. - d;
    let v = (b - q) * 3. + d;
    if depth >= 14 || u.dot(u).max(v.dot(v)) <= 16. * tol * tol {
        if out.last() != Some(&q) {
            out.push(q)
        }
        return Some(());
    }
    let pa = (p + a) * 0.5;
    let ab = (a + b) * 0.5;
    let bq = (b + q) * 0.5;
    let t = (pa + ab) * 0.5;
    let s = (ab + bq) * 0.5;
    let mid = (t + s) * 0.5;
    split(out, [p, pa, t, mid], tol, left, depth + 1)?;
    split(out, [mid, s, bq, q], tol, left, depth + 1)
}
#[derive(Clone, Debug)]
pub struct Contour {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// Portion of one oriented edge inside a row. Keep the same arithmetic
/// on a shared edge in both directions, including at high zoom.
pub(super) struct RowEdge {
    pub(super) left: f32,
    pub(super) right: f32,
    height: f32,
}
impl RowEdge {
    pub(super) fn row(a: Point, b: Point, y: f32) -> Option<Self> {
        let (a, b, sign) = if a.y < b.y { (a, b, -1.) } else { (b, a, 1.) };
        let lo = a.y.max(y);
        let hi = b.y.min(y + 1.);
        if hi <= lo {
            return None;
        }
        let slope = (f64::from(b.x) - f64::from(a.x)) / (f64::from(b.y) - f64::from(a.y));
        let at = |v: f32| (f64::from(a.x) + (f64::from(v) - f64::from(a.y)) * slope) as f32;
        let (u, v) = (at(lo), at(hi));
        Some(Self {
            left: u.min(v),
            right: u.max(v),
            height: (hi - lo) * sign,
        })
    }
    // Signed area to the right of the edge within this pixel. The
    // part left of the column contributes its full height, the part
    // inside contributes a trapezoid, the rest contributes nothing.
    #[inline]
    pub(super) fn area(&self, x: f32) -> f32 {
        if x >= self.right {
            return self.height;
        }
        if x + 1. <= self.left {
            return 0.;
        }
        let (lo, hi) = (self.left - x, self.right - x);
        // Includes vertical edges at fractional x, where hi == lo.
        if lo >= 0. && hi <= 1. {
            return self.height * (1. - 0.5 * (hi + lo));
        }
        let (start, end) = (lo.max(0.), hi.min(1.));
        let trapezoid = (end - start) * (1. - 0.5 * (start + end));
        self.height * ((-lo).max(0.) + trapezoid) / (hi - lo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn axis_lengths_match_hypot_including_negative_zero_and_subnormals() {
        for x in [0., -0., f32::from_bits(1), -0.25, 1e20, -f32::MAX] {
            for y in [0., -0., 1., -2.] {
                assert_eq!(Point::new(x, y).length().to_bits(), x.hypot(y).to_bits());
                assert_eq!(Point::new(y, x).length().to_bits(), y.hypot(x).to_bits());
            }
        }
    }
}
