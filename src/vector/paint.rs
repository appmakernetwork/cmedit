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
// Every byte conversion saturates to [0, 255]. For non-negative
// values the predecessor of 0.5 rounds to nearest with ties upward,
// including the two floats immediately around half a unit.
#[inline]
pub(super) fn byte(x: f32) -> u8 {
    (x + 0.5f32.next_down()) as u8
}

const CELLS: usize = 8192;
pub(super) const TRANSITION: Pixel = [255, 0, 255, 0];

impl Gradient {
    #[inline]
    pub fn sample(&self, p: Point) -> Pixel {
        self.project(p).map_or([0; 4], |t| self.at(t))
    }
    #[inline(always)]
    fn project(&self, p: Point) -> Option<f32> {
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
                        return None;
                    }
                    let k = k.sqrt();
                    let (l, r) = ((-b - k) / a, (-b + k) / a);
                    if inner + l.max(r) * dr >= 0. {
                        l.max(r)
                    } else if inner + l.min(r) * dr >= 0. {
                        l.min(r)
                    } else {
                        return None;
                    }
                }
            }
        };
        let t = match self.spread {
            Spread::PadStart | Spread::None if t > 1. => return None,
            Spread::PadEnd | Spread::None if t < 0. => return None,
            Spread::Pad | Spread::PadStart | Spread::PadEnd | Spread::None => t.clamp(0., 1.),
            Spread::Repeat => t.rem_euclid(1.),
            Spread::Reflect => 1. - (t.rem_euclid(2.) - 1.).abs(),
        };
        Some(t)
    }

    fn at(&self, t: f32) -> Pixel {
        let n = self.stops.partition_point(|(pos, _)| *pos <= t);
        if n == 0 {
            return self.stops.first().map_or([0; 4], |s| s.1);
        }
        let (u, left) = self.stops[n - 1];
        let Some(&(v, right)) = self.stops.get(n) else {
            return left;
        };
        let q = ((t - u) / (v - u).max(1e-12)).clamp(0., 1.);
        std::array::from_fn(|k| byte((left[k] as f32) * (1. - q) + (right[k] as f32) * q))
    }
    // A table cell is used only if *all* input parameters in it
    // quantize to the same colour. Crossings and hard stops always
    // take the exact interpolation path.
    pub(super) fn build_table(&self, table: &mut Vec<Pixel>) {
        debug_assert!(table.is_empty());
        table.reserve_exact(CELLS + 1);
        let mut index = 0;
        for i in 0..CELLS {
            let lo = i as f32 / CELLS as f32;
            let hi = (i + 1) as f32 / CELLS as f32;
            while index < self.stops.len() && self.stops[index].0 <= lo {
                index += 1;
            }
            let Some(&(v, right)) = self.stops.get(index) else {
                table.push(self.stops.last().unwrap().1);
                continue;
            };
            if hi >= v {
                table.push(TRANSITION);
            } else if index == 0 {
                table.push(right);
            } else {
                let (u, left) = self.stops[index - 1];
                let q = |t: f32| ((t - u) / (v - u).max(1e-12)).clamp(0., 1.);
                let (a, b) = (q(lo), q(hi));
                let mut color = [0; 4];
                for k in 0..4 {
                    let mix = |t: f32| left[k] as f32 * (1. - t) + right[k] as f32 * t;
                    let (p, q) = (mix(a), mix(b));
                    // Interpolation before rounding is monotone. The two
                    // products, sum and 1-t introduce less than 0.0001
                    // absolute error for byte channels. Leave extra room
                    // for rounding at both ends of the interval.
                    let c = byte(p.min(q) - 0.001);
                    if c != byte(p.max(q) + 0.001) {
                        color = TRANSITION;
                        break;
                    }
                    color[k] = c;
                }
                table.push(color);
            }
        }
        table.push(self.at(1.));
    }

    #[inline(always)]
    pub(super) fn lookup(&self, p: Point, table: &[Pixel]) -> Pixel {
        let Some(t) = self.project(p) else {
            return [0; 4];
        };
        self.quantized(t, table)
    }
    #[inline(always)]
    pub(super) fn quantized(&self, t: f32, table: &[Pixel]) -> Pixel {
        Self::cached(t, table).unwrap_or_else(|| self.at(t))
    }
    #[inline(always)]
    pub(super) fn cached(t: f32, table: &[Pixel]) -> Option<Pixel> {
        if t >= 0.
            && let Some(&c) = table.get((t * CELLS as f32) as u32 as usize)
            && c != TRANSITION
        {
            Some(c)
        } else {
            None
        }
    }
}

pub(super) fn bitmap(img: &Image, x: f32, y: f32, smooth: bool, wrap: bool) -> Pixel {
    bitmap_with((img.width, img.height), x, y, smooth, wrap, |i| {
        img.pixels[i]
    })
}

pub(super) fn bitmap_with(
    (width, height): (usize, usize),
    x: f32,
    y: f32,
    smooth: bool,
    wrap: bool,
    pixel: impl Fn(usize) -> Pixel,
) -> Pixel {
    let at = |x: i32, y: i32| {
        let axis = |i: i32, w: usize| {
            if wrap {
                i.rem_euclid(w as i32) as usize
            } else {
                i.clamp(0, w as i32 - 1) as usize
            }
        };
        pixel(axis(y, height) * width + axis(x, width))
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
            result[i] = byte(value * 255. / total);
        }
        result[3] = byte(total * 255.);
        result
    }
    fn over_mode(self, d: &mut Pixel, s: Pixel, coverage: f32) {
        if s[3] == 0 || coverage <= 0. {
            return;
        }
        let unit = |p: Pixel| {
            [
                p[0] as f32 / 255.,
                p[1] as f32 / 255.,
                p[2] as f32 / 255.,
                p[3] as f32 / 255.,
            ]
        };
        let [r, g, b, alpha] = unit(*d);
        let [u, v, w, opacity] = unit(s);
        let a = opacity * coverage.clamp(0., 1.);
        if d[3] == 255 {
            // Opaque layers keep their full alpha. The blend equation
            // reduces to an interpolation in straight colour space.
            let dest = [r, g, b];
            let mixed = self.blend(dest, [u, v, w]);
            for k in 0..3 {
                d[k] = byte((dest[k] * (1. - a) + a * mixed[k]) * 255.);
            }
        } else {
            *d = self.composite([r, g, b, alpha], [u, v, w, a]);
        }
    }
    #[inline(always)]
    pub fn over(self, d: &mut Pixel, s: Pixel, coverage: f32) {
        if self != Self::Normal && d[3] != 0 {
            self.over_mode(d, s, coverage);
            return;
        }
        if coverage >= 1. && s[3] == 255 {
            *d = s;
            return;
        }
        let a = u32::from(byte(coverage.clamp(0., 1.) * s[3] as f32));
        if a == 0 {
            return;
        }
        if d[3] == 0 || a == 255 {
            *d = [s[0], s[1], s[2], a as u8];
            return;
        }
        let da = u32::from(d[3]);
        if da == 255 {
            // The common opaque backdrop cancels a factor of 255.
            for i in 0..3 {
                d[i] = ((d[i] as u32 * (255 - a) + s[i] as u32 * a + 127) / 255) as u8;
            }
            return;
        }
        let weight = da * (255 - a);
        let total = a * 255 + weight;
        for i in 0..3 {
            d[i] = ((d[i] as u32 * weight + s[i] as u32 * a * 255 + total / 2) / total) as u8
        }
        d[3] = ((total + 127) / 255) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_preserves_gradient_thresholds_duplicate_stops_and_alpha() {
        let points = [
            (0., [240, 18, 0, 255]),
            (0.01, [0, 255, 77, 23]),
            (0.09999, [251, 4, 16, 0]),
            (0.1, [80, 219, 232, 195]),
            (0.1, [9, 91, 0, 178]),
            (0.75, [238, 91, 255, 16]),
            (0.99999, [8, 4, 128, 128]),
            (1., [255, 0, 255, 0]),
        ];
        let mut g = Gradient {
            transform: Matrix::ID,
            spread: Spread::Pad,
            kind: GradientKind::Linear(Point::default(), Point::new(1., 0.)),
            stops: points.into(),
        };
        let mut table = vec![];
        g.build_table(&mut table);
        assert!(table.iter().filter(|p| **p != TRANSITION).count() > CELLS / 2);
        for mode in [Spread::Pad, Spread::Reflect, Spread::Repeat, Spread::None] {
            g.spread = mode;
            let check = |x| {
                let p = Point::new(x, 0.);
                assert_eq!(g.lookup(p, &table), g.sample(p), "{mode:?} at {x:?}");
            };
            for (t, _) in points {
                for x in [t.next_down(), t, t.next_up()] {
                    check(x)
                }
            }
            for i in 0..=CELLS {
                let t = i as f32 / CELLS as f32;
                for x in [
                    t.next_down(),
                    t,
                    t.next_up(),
                    t + 0.59 / CELLS as f32,
                    t - 1.,
                    t + 1.,
                ] {
                    check(x);
                }
            }
        }
        for n in 0..=255 {
            let x = n as f32 + 0.5;
            for v in [x.next_down(), x, x.next_up()] {
                assert_eq!(byte(v), v.round() as u8);
            }
        }
    }

    #[test]
    fn artistic_blends_preserve_the_full_opaque_composite() {
        use Blend::*;
        for mode in [
            Multiply, Screen, Overlay, Darken, Lighten, Dodge, Burn, HardLight, SoftLight,
            Difference, Exclusion, Hue, Saturation, Color, Luminosity,
        ] {
            for v in 0..=255u8 {
                for a in [0, 1, 28, 127, 254, 255] {
                    let mut d = [v, 255 - v, v.wrapping_mul(79), 255];
                    let s = [v.wrapping_add(85), v, 255 - v, a];
                    let mut f = s.map(|c| c as f32 / 255.);
                    f[3] *= 0.89;
                    let want = mode.composite(d.map(|c| c as f32 / 255.), f);
                    mode.over(&mut d, s, 0.89);
                    assert_eq!(d, want, "{mode:?} {v} {a}");
                }
            }
        }
    }

    #[test]
    fn opaque_backdrop_matches_general_alpha_compositing() {
        for a in 0..=255u8 {
            for v in 0..=255u8 {
                let mut d = [v, v.wrapping_mul(97), 255 - v, 255];
                let s = [v.wrapping_add(100), 255 - v, v, a];
                let mut want = d;
                let weight = 255 * (255 - u32::from(a));
                let total = u32::from(a) * 255 + weight;
                for i in 0..3 {
                    want[i] = ((u32::from(d[i]) * weight
                        + u32::from(s[i]) * u32::from(a) * 255
                        + total / 2)
                        / total) as u8;
                }
                Blend::Normal.over(&mut d, s, 1.);
                assert_eq!(d, want);
            }
        }
    }

    #[test]
    fn normal_alpha_agrees_with_rounding_at_every_threshold() {
        for a in 1..=255u8 {
            for n in 0..=a {
                let half = (n as f32 + 0.5) / a as f32;
                for coverage in [half.next_down(), half, half.next_up(), 1.] {
                    let mut dst = [0; 4];
                    Blend::Normal.over(&mut dst, [4, 5, 6, a], coverage);
                    let alpha = (coverage.clamp(0., 1.) * a as f32).round() as u8;
                    assert_eq!(dst, if alpha == 0 { [0; 4] } else { [4, 5, 6, alpha] });
                }
            }
        }
    }
}
