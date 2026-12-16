//! A crop lives in image coordinates. Fit the requested rectangle at
//! its current angle without overwriting it: rotating back restores the
//! uncropped size. Only the final raster has integer dimensions.
use super::{Image, Point, Shape, Style, Tool};

type Dims = (usize, usize);
const EPS: f64 = 1e-6;

#[derive(Debug, Clone, Copy)]
pub struct Frame {
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub sin: f64,
    pub cos: f64,
}

impl Frame {
    pub fn new(img: &Image, shape: &Shape, angle: i16) -> Self {
        Self::from_shape(shape, angle).fit((img.width, img.height))
    }
    pub(crate) fn from_shape(shape: &Shape, angle: i16) -> Self {
        let (a, b) = shape.bounds();
        let (x, y, right, bottom) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
        Self::rect(
            (x + right) * 0.5,
            (y + bottom) * 0.5,
            right - x,
            bottom - y,
            angle,
        )
    }
    pub(crate) fn rect(cx: f64, cy: f64, w: f64, h: f64, angle: i16) -> Self {
        let (sin, cos) =
            (f64::from(angle.clamp(-450, 450)) * std::f64::consts::PI / 1800.).sin_cos();
        Self {
            cx,
            cy,
            w,
            h,
            sin,
            cos,
        }
    }
    pub(crate) fn shape(self, style: Style) -> Shape {
        let mut shape = Shape::new(
            Tool::Crop,
            style,
            Point::new(
                (self.cx - self.w * 0.5) as f32,
                (self.cy - self.h * 0.5) as f32,
            ),
        );
        shape.extend(Point::new(
            (self.cx + self.w * 0.5) as f32,
            (self.cy + self.h * 0.5) as f32,
        ));
        shape
    }
    pub fn center(self) -> Point {
        Point::new(self.cx as f32, self.cy as f32)
    }
    pub fn out_size(self) -> Dims {
        (
            ((self.w + EPS) as usize).max(1),
            ((self.h + EPS) as usize).max(1),
        )
    }
    fn axes(self, p: Point) -> (f64, f64) {
        let x = p.x as f64 - self.cx;
        let y = p.y as f64 - self.cy;
        (x * self.cos + y * self.sin, y * self.cos - x * self.sin)
    }
    pub fn local(self, p: Point) -> Point {
        let (x, y) = self.axes(p);
        Point::new(x as f32, y as f32)
    }
    fn offset(self, u: f64, v: f64) -> Self {
        Self {
            cx: self.cx + u * self.cos - v * self.sin,
            cy: self.cy + u * self.sin + v * self.cos,
            ..self
        }
    }
    pub fn corner(self, x: f32, y: f32) -> Point {
        self.offset(self.w * 0.5 * x as f64, self.h * 0.5 * y as f64)
            .center()
    }
    fn extent(self) -> (f64, f64) {
        let (c, s) = (self.cos.abs(), self.sin.abs());
        (
            (self.w * c + self.h * s) * 0.5,
            (self.h * c + self.w * s) * 0.5,
        )
    }
    fn inside(self, (w, h): Dims) -> bool {
        let (dx, dy) = self.extent();
        self.cx >= dx - EPS
            && self.cx + dx <= w as f64 + EPS
            && self.cy >= dy - EPS
            && self.cy + dy <= h as f64 + EPS
    }
    fn snap(mut self, dims: Dims) -> Self {
        if self.sin == 0. {
            let edges = |c: f64, length: f64, limit: usize| {
                let bound = |a: f64| (a + 0.5).floor().clamp(0., limit as f64);
                let (lo, hi) = (bound(c - length * 0.5), bound(c + length * 0.5));
                ((lo + hi) * 0.5, hi - lo)
            };
            (self.cx, self.w) = edges(self.cx, self.w, dims.0);
            (self.cy, self.h) = edges(self.cy, self.h, dims.1);
        }
        self
    }
    pub(crate) fn fit(mut self, dims: Dims) -> Self {
        let (w, h) = (dims.0 as f64, dims.1 as f64);
        self.cx = self.cx.clamp(0., w);
        self.cy = self.cy.clamp(0., h);
        self.w = self.w.max(0.);
        self.h = self.h.max(0.);
        let (x, y) = self.extent();
        let mut scale = 1f64;
        if x > 0. {
            scale = scale.min(self.cx.min(w - self.cx) / x)
        }
        if y > 0. {
            scale = scale.min(self.cy.min(h - self.cy) / y)
        }
        self.w *= scale;
        self.h *= scale;
        self.snap(dims)
    }
    pub(crate) fn moved(mut self, dims: Dims, dx: f32, dy: f32) -> Self {
        let (x, y) = self.extent();
        let slide = |a: f64, r: f64, n: usize| {
            if r * 2. >= n as f64 {
                n as f64 * 0.5
            } else {
                a.clamp(r, n as f64 - r)
            }
        };
        self.cx = slide(self.cx + dx as f64, x, dims.0);
        self.cy = slide(self.cy + dy as f64, y, dims.1);
        self.snap(dims)
    }
    pub(crate) fn resize(
        self,
        dims: Dims,
        min: f64,
        side: (i8, i8),
        from: Point,
        to: Point,
    ) -> Self {
        let (u, v) = self.axes(from);
        let (x, y) = self.axes(to);
        let edge = |size: f64, sign: i8, delta: f64| {
            let length = (size + delta * f64::from(sign)).max(min.clamp(0., size));
            ((length - size) * f64::from(sign) * 0.5, length)
        };
        fit_drag(dims, |a, b| {
            let (dx, w) = edge(self.w, side.0, a * (x - u));
            let (dy, h) = edge(self.h, side.1, b * (y - v));
            Self {
                w,
                h,
                ..self.offset(dx, dy)
            }
        })
    }
    pub(crate) fn draw(dims: Dims, angle: i16, from: Point, to: Point) -> Self {
        let f = Self::rect(
            (from.x as f64).clamp(0., dims.0 as f64),
            (from.y as f64).clamp(0., dims.1 as f64),
            0.,
            0.,
            angle,
        );
        let (u, v) = f.axes(to);
        fit_drag(dims, |a, b| {
            let (x, y) = (a * u, b * v);
            Self {
                w: x.abs(),
                h: y.abs(),
                ..f.offset(x * 0.5, y * 0.5)
            }
        })
    }
}

// Fit the horizontal and vertical drag independently. A corner can
// continue sliding down the edge of the image after reaching its side.
fn fit_drag(dims: Dims, build: impl Fn(f64, f64) -> Frame) -> Frame {
    fn largest(ok: impl Fn(f64) -> bool) -> f64 {
        if ok(1.) {
            return 1.;
        }
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..40 {
            let mid = (lo + hi) * 0.5;
            if ok(mid) { lo = mid } else { hi = mid }
        }
        lo
    }
    let x = largest(|v| build(v, 0.).inside(dims));
    let y = largest(|v| build(x, v).inside(dims));
    let x = x.max(largest(|v| build(v, y).inside(dims)));
    build(x, y).snap(dims)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CropHit {
    Draw,
    Move,
    Resize(i8, i8),
    Turn,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CropDrag {
    pub handle: CropHit,
    pub from: Point,
    pub start: Frame,
    pub previous: Frame,
    pub scale: f32,
}

impl CropDrag {
    pub fn at(self, dims: Dims, angle: i16, q: Point, released: bool) -> Frame {
        match self.handle {
            CropHit::Draw => {
                let f = Frame::draw(dims, angle, self.from, q);
                let least = (8. / self.scale as f64).min(dims.0.min(dims.1) as f64);
                if released && f.w.min(f.h) + EPS < least {
                    self.previous
                } else {
                    f
                }
            }
            CropHit::Move => self.start.moved(dims, q.x - self.from.x, q.y - self.from.y),
            CropHit::Resize(x, y) => {
                self.start
                    .resize(dims, 8. / self.scale as f64, (x, y), self.from, q)
            }
            CropHit::Turn => self.previous,
        }
    }
}

pub(crate) fn crop_hit(frame: Frame, q: Point, scale: Point, handle: f32, reach: f32) -> CropHit {
    let local = frame.local(q);
    let x = (local.x.abs() - frame.w as f32 * 0.5) * scale.x;
    let y = (local.y.abs() - frame.h as f32 * 0.5) * scale.y;
    let side = |d: f32, x: f32| {
        if d.abs() > handle {
            0
        } else if x < 0. {
            -1
        } else {
            1
        }
    };
    if x <= handle && y <= handle {
        return match (side(x, local.x), side(y, local.y)) {
            (0, 0) => CropHit::Move,
            (a, b) => CropHit::Resize(a, b),
        };
    }
    if x.min(y) >= -handle && x.max(y) <= reach {
        CropHit::Turn
    } else {
        CropHit::Draw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resizing_holds_the_opposite_corner_even_when_turned() {
        let from = Frame::rect(100., 60., 70., 40., 150);
        let to = from.resize(
            (200, 120),
            8.,
            (1, 1),
            from.corner(1., 1.),
            Point::new(500., 500.),
        );
        assert_eq!(from.corner(-1., -1.), to.corner(-1., -1.));
        assert!(to.w > from.w && to.h > from.h && to.inside((200, 120)));
    }
    #[test]
    fn full_frame_fraction_is_only_dropped_at_output() {
        let f = Frame::rect(50., 35., 100., 70., 110).fit((100, 70));
        assert_ne!(f.w.fract(), 0.);
        assert_eq!(f.out_size(), (f.w as usize, f.h as usize));
        assert!(f.inside((100, 70)));
    }
}
