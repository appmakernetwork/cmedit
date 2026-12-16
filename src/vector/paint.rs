//! Straight RGBA at the command boundary. Compositing and interpolation
//! use alpha-weighted channels so transparent colours cannot bleed.
use super::{Image, Matrix, Node, Point, Rect};
use std::sync::Arc;
pub type Pixel = [u8; 4];

#[derive(Debug, Clone)]
pub enum Brush {
    Solid(Pixel),
    Gradient(Arc<Gradient>),
    /// A sampled function on a transformed unit square, transparent outside.
    Sampled(Arc<Image>, Matrix),
    Pattern {
        transform: Matrix,
        tile: Rect,
        items: Arc<[Node]>,
    },
}
impl Brush {
    /// Repeat a bounded pattern cell on an independent X/Y lattice.
    /// The caller supplies a node clipped to the cell (the PDF form
    /// carries this clip). Build only one period, in paint order.
    pub fn tiling(cell: Rect, step: (f32, f32), transform: Matrix, item: Node) -> Option<Self> {
        let (w, h) = step;
        if ![cell.w, cell.h, w, h]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.)
        {
            return None;
        }
        let nx = ((cell.w / w).ceil() as usize).max(1);
        let ny = ((cell.h / h).ceil() as usize).max(1);
        if nx.saturating_mul(ny) > 64 {
            return None;
        }
        let mut items = Vec::with_capacity(nx * ny);
        for j in (0..ny).rev() {
            for i in (0..nx).rev() {
                items.push(
                    item.clone()
                        .at(Matrix::translate(-(i as f32) * w, -(j as f32) * h)),
                );
            }
        }
        Some(Self::Pattern {
            tile: Rect::new(cell.x, cell.y, w, h),
            transform,
            items: items.into(),
        })
    }
}
impl From<Pixel> for Brush {
    fn from(c: Pixel) -> Self {
        Self::Solid(c)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Spread {
    #[default]
    Pad,
    PadStart,
    PadEnd,
    None,
    Repeat,
    Reflect,
}
#[derive(Clone, Copy, Debug)]
pub enum GradientKind {
    Linear(Point, Point),
    Radial {
        focal: Point,
        inner: f32,
        center: Point,
        radius: f32,
    },
}
#[derive(Debug, Clone)]
pub struct Gradient {
    pub transform: Matrix,
    pub kind: GradientKind,
    pub spread: Spread,
    pub stops: Arc<[(f32, Pixel)]>,
}
impl Gradient {
    pub fn sample(&self, p: Point) -> Pixel {
        let t = match self.kind {
            GradientKind::Linear(a, b) => {
                let d = b - a;
                if d.dot(d) < 1e-16 {
                    1.
                } else {
                    (p - a).dot(d) / d.dot(d)
                }
            }
            GradientKind::Radial {
                focal,
                inner,
                center,
                radius,
            } => {
                let d = center - focal;
                let v = p - focal;
                let dr = radius - inner;
                let a = d.dot(d) - dr * dr;
                let b = -v.dot(d) - dr * inner;
                let c = v.dot(v) - inner * inner;
                if a.abs() < 1e-9 {
                    if b.abs() < 1e-9 { 1. } else { -c / (2. * b) }
                } else {
                    let k = b * b - a * c;
                    if k < 0. {
                        return [0; 4];
                    }
                    let k = k.sqrt();
                    let (l, r) = ((-b - k) / a, (-b + k) / a);
                    if inner + l.max(r) * dr >= 0. {
                        l.max(r)
                    } else if inner + l.min(r) * dr >= 0. {
                        l.min(r)
                    } else {
                        return [0; 4];
                    }
                }
            }
        };
        let t = match self.spread {
            Spread::PadStart | Spread::None if t > 1. => return [0; 4],
            Spread::PadEnd | Spread::None if t < 0. => return [0; 4],
            Spread::Pad | Spread::PadStart | Spread::PadEnd | Spread::None => t.clamp(0., 1.),
            Spread::Repeat => t.rem_euclid(1.),
            Spread::Reflect => 1. - (t.rem_euclid(2.) - 1.).abs(),
        };
        let n = self.stops.partition_point(|(pos, _)| *pos <= t);
        if n == 0 {
            return self.stops.first().map_or([0; 4], |s| s.1);
        }
        let (u, left) = self.stops[n - 1];
        let Some(&(v, right)) = self.stops.get(n) else {
            return left;
        };
        let q = ((t - u) / (v - u).max(1e-12)).clamp(0., 1.);
        std::array::from_fn(|k| ((left[k] as f32) * (1. - q) + (right[k] as f32) * q).round() as u8)
    }
}

pub(super) fn bitmap(img: &Image, x: f32, y: f32, smooth: bool, wrap: bool) -> Pixel {
    let at = |x: i32, y: i32| {
        let axis = |i: i32, w: usize| {
            if wrap {
                i.rem_euclid(w as i32) as usize
            } else {
                i.clamp(0, w as i32 - 1) as usize
            }
        };
        img.pixels[axis(y, img.height) * img.width + axis(x, img.width)]
    };
    if !smooth {
        return at(x.floor() as i32, y.floor() as i32);
    }
    let (x, y) = (x - 0.5, y - 0.5);
    let (u, v) = (x - x.floor(), y - y.floor());
    let (x, y) = (x.floor() as i32, y.floor() as i32);
    // After area filtering, an aligned scan often maps texel centres
    // exactly onto device pixels. The three other taps have zero weight.
    if u == 0. && v == 0. {
        let p = at(x, y);
        return if p[3] == 0 { [0; 4] } else { p };
    }
    let mut sum = [0.; 4];
    for (c, w) in [
        (at(x, y), (1. - u) * (1. - v)),
        (at(x + 1, y), u * (1. - v)),
        (at(x, y + 1), (1. - u) * v),
        (at(x + 1, y + 1), u * v),
    ] {
        let a = c[3] as f32 * w;
        for k in 0..3 {
            sum[k] += c[k] as f32 * a
        }
        sum[3] += a
    }
    if sum[3] < 0.5 {
        return [0; 4];
    }
    [
        (sum[0] / sum[3]).round() as u8,
        (sum[1] / sum[3]).round() as u8,
        (sum[2] / sum[3]).round() as u8,
        sum[3].round() as u8,
    ]
}

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Darken,
    Lighten,
    Overlay,
    Dodge,
    Burn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}
type Color = [f32; 3];
fn lum(c: Color) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
fn saturation(c: Color) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}
fn set_lum(c: Color, l: f32) -> Color {
    let d = l - lum(c);
    let mut c = c.map(|v| v + d);
    let (min, max) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if min < 0. {
        c = c.map(|v| l + (v - l) * l / (l - min).max(1e-9))
    }
    if max > 1. {
        c = c.map(|v| l + (v - l) * (1. - l) / (max - l).max(1e-9))
    }
    c
}
fn set_sat(c: Color, s: f32) -> Color {
    let min = c[0].min(c[1]).min(c[2]);
    let scale = s / saturation(c).max(1e-9);
    c.map(|v| (v - min) * scale)
}
impl Blend {
    pub fn parse(name: &str) -> Self {
        use Blend::*;
        match name.trim().to_ascii_lowercase().replace('-', "").as_str() {
            "multiply" => Multiply,
            "screen" => Screen,
            "darken" => Darken,
            "lighten" => Lighten,
            "overlay" => Overlay,
            "colordodge" => Dodge,
            "colorburn" => Burn,
            "hardlight" => HardLight,
            "softlight" => SoftLight,
            "difference" => Difference,
            "exclusion" => Exclusion,
            "hue" => Hue,
            "saturation" => Saturation,
            "color" => Color,
            "luminosity" => Luminosity,
            _ => Normal,
        }
    }
    fn blend(self, d: Color, s: Color) -> Color {
        use Blend::*;
        let hard = |a: f32, b: f32| {
            if b <= 0.5 {
                2. * a * b
            } else {
                1. - 2. * (1. - a) * (1. - b)
            }
        };
        let channel = |i: usize| {
            let (a, b) = (d[i], s[i]);
            match self {
                Multiply => a * b,
                Screen => a + b - a * b,
                Darken => a.min(b),
                Lighten => a.max(b),
                Overlay => hard(b, a),
                HardLight => hard(a, b),
                Dodge if a == 0. => 0.,
                Dodge => (a / (1. - b)).min(1.),
                Burn if a == 1. => 1.,
                Burn => 1. - ((1. - a) / b).min(1.),
                SoftLight if b <= 0.5 => a - (1. - 2. * b) * a * (1. - a),
                SoftLight => {
                    a + (2. * b - 1.)
                        * ((if a <= 0.25 {
                            ((16. * a - 12.) * a + 4.) * a
                        } else {
                            a.sqrt()
                        }) - a)
                }
                Difference => (a - b).abs(),
                Exclusion => a + b - 2. * a * b,
                _ => b,
            }
        };
        match self {
            Hue => set_lum(set_sat(s, saturation(d)), lum(d)),
            Saturation => set_lum(set_sat(d, saturation(s)), lum(d)),
            Color => set_lum(s, lum(d)),
            Luminosity => set_lum(d, lum(s)),
            _ => std::array::from_fn(channel),
        }
    }
    /// Composite straight RGBA colours in the unit interval. Keep
    /// fractional channel values through the blend and coverage operations
    /// and quantize only the final pixel.
    pub fn composite(self, backdrop: [f32; 4], source: [f32; 4]) -> Pixel {
        let [r, g, b, alpha] = backdrop;
        let [u, v, w, opacity] = source;
        let d = [r, g, b];
        let s = [u, v, w];
        let a = opacity.clamp(0., 1.);
        let da = alpha.clamp(0., 1.);
        let weight = da * (1. - a);
        let total = a + weight;
        if total <= 0. {
            return [0; 4];
        }
        let blend = self.blend(d, s);
        let mut result = [0; 4];
        for i in 0..3 {
            let value = d[i] * weight + a * ((1. - da) * s[i] + da * blend[i]);
            result[i] = (value * 255. / total).round() as u8;
        }
        result[3] = (total * 255.).round() as u8;
        result
    }
    #[inline]
    pub fn over(self, d: &mut Pixel, s: Pixel, coverage: f32) {
        if self != Self::Normal && d[3] != 0 {
            let mut src = s.map(|v| v as f32 / 255.);
            src[3] *= coverage.clamp(0., 1.);
            *d = self.composite(d.map(|v| v as f32 / 255.), src);
            return;
        }
        let a = (coverage.clamp(0., 1.) * s[3] as f32).round() as u32;
        if a == 0 {
            return;
        }
        if d[3] == 0 || a == 255 {
            *d = [s[0], s[1], s[2], a as u8];
            return;
        }
        let da = u32::from(d[3]);
        let weight = da * (255 - a);
        let total = a * 255 + weight;
        for i in 0..3 {
            d[i] = ((d[i] as u32 * weight + s[i] as u32 * a * 255 + total / 2) / total) as u8
        }
        d[3] = ((total + 127) / 255) as u8
    }
}
