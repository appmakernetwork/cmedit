//! JPEG XL spline overlays. Bound the encoded coefficients, the sampled
//! path and actual raster work separately, before extending each buffer.
use super::{Bits, Code, Frame, Result, Stop, Surface, bits::signed, check};
use std::f32::consts::{PI, SQRT_2};
const LIMIT: &str = "JPEG XL spline limit exceeded";
#[derive(Clone, Copy, Debug, PartialEq)]
struct Point(f32, f32);
impl Point {
    fn mix(self, other: Self, t: f32) -> Self {
        Self(
            self.0 + (other.0 - self.0) * t,
            self.1 + (other.1 - self.1) * t,
        )
    }
    fn sq(self, b: Self) -> f32 {
        (self.0 - b.0).powi(2) + (self.1 - b.1).powi(2)
    }
    fn reflect(self, b: Self) -> Self {
        Self(self.0 + self.0 - b.0, self.1 + self.1 - b.1)
    }
}

struct Curve {
    points: Vec<Point>,
    length: u64,
    coeffs: [[i32; 32]; 4],
}

impl Curve {
    fn work(&self, adjust: i32, corr: [f32; 2]) -> u128 {
        let adj = u128::from(adjust.unsigned_abs());
        let mag = |n: i32| {
            let n = u128::from(n.unsigned_abs());
            if adjust >= 0 {
                (n * 8).div_ceil(adj + 8)
            } else {
                (n * (adj + 8)).div_ceil(8)
            }
        };
        let width = self.coeffs[3]
            .iter()
            .map(|&v| mag(v).max(1).pow(2))
            .sum::<u128>();
        let [x, y, b] =
            [0usize, 1, 2].map(|idx| self.coeffs[idx].iter().map(|&v| mag(v)).sum::<u128>());
        let [cx, cb] = corr.map(|c| c.abs().min(1e9).ceil() as u128);
        let colour = (x + cx * y).max(b + cb * y).max(y);
        let bits = (128 - colour.leading_zeros()).max(1) as u128;
        u128::from(self.length)
            .saturating_mul(width)
            .saturating_mul(bits)
    }
    // Centripetal Catmull-Rom with mirrored end points. Feed each knot
    // directly into the arc-length sampler instead of constructing a second
    // vector of sixteen intermediate points per segment.
    fn samples(&self, budget: &mut usize, stop: Stop<'_>) -> Result<Vec<(Point, f32)>> {
        let mut last = self.points[0];
        let mut out = vec![(last, 1.)];
        let mut arc = 0.;
        for (i, pair) in self.points.windows(2).enumerate() {
            if i & 255 == 0 {
                check(stop)?
            }
            let p1 = pair[0];
            let p2 = pair[1];
            let p0 = if i == 0 {
                p1.reflect(p2)
            } else {
                self.points[i - 1]
            };
            let p3 = self
                .points
                .get(i + 2)
                .copied()
                .unwrap_or_else(|| p2.reflect(p1));
            let p = [p0, p1, p2, p3];
            let mut t = [0.; 4];
            for k in 0..3 {
                t[k + 1] = t[k] + p[k].sq(p[k + 1]).powf(0.25);
                if t[k + 1] <= t[k] {
                    return Err("Degenerate JPEG XL spline");
                }
            }
            for step in 1..=16 {
                let knot = t[1] + step as f32 / 16. * (t[2] - t[1]);
                let fraction = |a: usize, b: usize| (knot - t[a]) / (t[b] - t[a]);
                let a = [0, 1, 2].map(|k| p[k].mix(p[k + 1], fraction(k, k + 1)));
                let b = [0, 1].map(|k| a[k].mix(a[k + 1], fraction(k, k + 2)));
                let next = if step == 16 {
                    p2
                } else {
                    b[0].mix(b[1], fraction(1, 2))
                };
                loop {
                    let dist = last.sq(next).sqrt();
                    if arc + dist < 1. {
                        arc += dist;
                        last = next;
                        break;
                    }
                    if !dist.is_finite() || dist <= 0. {
                        return Err(LIMIT);
                    }
                    let pos = last.mix(next, (1. - arc) / dist);
                    if pos == last || *budget == 0 {
                        return Err(LIMIT);
                    }
                    *budget -= 1;
                    if *budget & 16383 == 0 {
                        check(stop)?
                    }
                    out.push((pos, 1.));
                    last = pos;
                    arc = 0.;
                }
            }
        }
        if self.points.len() > 1 {
            out.push((last, arc));
        }
        Ok(out)
    }
}

pub(super) struct Splines {
    curves: Vec<Curve>,
    adjustment: i32,
}
impl Splines {
    pub fn read(b: &mut Bits<'_>, f: &Frame, stop: Stop<'_>) -> Result<Self> {
        let pixels = f.w * f.h;
        let code = Code::read(b, 6)?;
        let mut s = code.start(b, 65536)?;
        let n = 1 + s.sym(2, 0)?;
        if n > (pixels / 4).min(65536) {
            return Err(LIMIT);
        }
        let (mut x, mut y) = (s.sym(1, 0)? as i64, s.sym(1, 0)? as i64);
        let mut starts = vec![(x, y)];
        for _ in 1..n {
            x += signed(s.sym(1, 0)?) as i64;
            y += signed(s.sym(1, 0)?) as i64;
            starts.push((x, y))
        }
        let adjustment = signed(s.sym(0, 0)?);
        let mut remaining = (pixels / 2).min(1 << 20);
        let mut curves = Vec::with_capacity(n);
        for (mut x, mut y) in starts {
            check(stop)?;
            let count = s.sym(3, 0)?;
            remaining = remaining.checked_sub(count).ok_or(LIMIT)?;
            let mut points = vec![Point(x as f32, y as f32)];
            let (mut dx, mut dy) = (0i64, 0i64);
            let mut length = 0u64;
            for _ in 0..count {
                dx += signed(s.sym(4, 0)?) as i64;
                dy += signed(s.sym(4, 0)?) as i64;
                if dx == 0 && dy == 0 {
                    return Err("Duplicate JPEG XL spline point");
                }
                x = x.checked_add(dx).ok_or(LIMIT)?;
                y = y.checked_add(dy).ok_or(LIMIT)?;
                length = length
                    .saturating_add(dx.unsigned_abs())
                    .saturating_add(dy.unsigned_abs());
                if length > 1 << 30 {
                    return Err(LIMIT);
                }
                points.push(Point(x as f32, y as f32));
            }
            let mut coeffs = [[0; 32]; 4];
            for plane in &mut coeffs {
                for v in plane {
                    *v = signed(s.sym(5, 0)?)
                }
            }
            curves.push(Curve {
                points,
                length,
                coeffs,
            });
        }
        s.finish()?;
        Ok(Self { curves, adjustment })
    }

    pub fn paint(
        &self,
        f: &Frame,
        img: &mut Surface,
        corr: [f32; 2],
        stop: Stop<'_>,
    ) -> Result<()> {
        if img.colour.len() != 3 {
            return Ok(());
        }
        let area = self.curves.iter().fold(0u128, |a, c| {
            a.saturating_add(c.work(self.adjustment, corr))
        });
        if area > limit(f.w * f.h) {
            return Err(LIMIT);
        }
        let mut samples_left = 2 * 1024 * 1024;
        let mut work = 256usize * 1024 * 1024;
        let v = self.adjustment as f32 / 8.;
        let factor = if v >= 0. { 1. / (1. + v) } else { 1. - v };
        for curve in &self.curves {
            check(stop)?;
            let samples = curve.samples(&mut samples_left, stop)?;
            let length = samples.len() as f32 - 2. + samples.last().unwrap().1;
            let mut coeffs = [0usize, 1, 2, 3].map(|c| {
                curve.coeffs[c].map(|q| q as f32 * [0.0042, 0.075, 0.07, 0.3333][c] * factor)
            });
            let [xs, ys, bs, _] = &mut coeffs;
            for ((x, y), b) in xs.iter_mut().zip(ys).zip(bs) {
                *x += corr[0] * *y;
                *b += corr[1] * *y;
            }
            for (index, (Point(x, y), len)) in samples.into_iter().enumerate() {
                if index & 511 == 0 {
                    check(stop)?
                }
                let t = if length > 0. {
                    31. * (index as f32 / length).min(1.)
                } else {
                    0.
                };
                let mut decoded = [0.; 4];
                for (k, _) in coeffs[0].iter().enumerate().skip(1) {
                    let basis = (k as f32 * (PI / 32.) * (t + 0.5)).cos();
                    for c in 0..4 {
                        decoded[c] += SQRT_2 * coeffs[c][k] * basis
                    }
                }
                for c in 0..4 {
                    decoded[c] += coeffs[c][0];
                }
                let sigma = decoded[3];
                if sigma == 0. {
                    continue;
                }
                let colour = [decoded[0] * len, decoded[1] * len, decoded[2] * len];
                let mx = colour.into_iter().fold(0.01, f32::max);
                let radius = (2. * (10f32.ln() * 3. + mx)).sqrt() * sigma.abs();
                let x0 = (x - radius + 0.5) as usize;
                let x1 = ((x + radius + 1.5) as usize).min(img.w);
                let y0 = (y - radius + 0.5) as usize;
                let y1 = ((y + radius + 1.5) as usize).min(img.h);
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                work = work.checked_sub((x1 - x0) * (y1 - y0)).ok_or(LIMIT)?;
                let inv = 1. / sigma;
                for yy in y0..y1 {
                    if yy & 127 == 0 {
                        check(stop)?
                    }
                    for xx in x0..x1 {
                        let d = 0.5 * Point(x, y).sq(Point(xx as f32, yy as f32)).sqrt();
                        let a = erf((d + 0.35355338) * inv) - erf((d - 0.35355338) * inv);
                        let i = yy * img.stride + xx;
                        for (p, v) in img.colour.iter_mut().zip(colour) {
                            p[i] += 0.25 * v * sigma * a * a
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
fn limit(pixels: usize) -> u128 {
    (1u128 << 42).min(pixels as u128 * 1024 + (1 << 32))
}
fn erf(x: f32) -> f32 {
    let v = x.abs();
    let a = (((v * 0.07773944 + 0.00020526002) * v + 0.23212022) * v + 0.2778208) * v + 1.;
    let inverse = 1. / (a * a);
    x.signum() * (1. - inverse * inverse)
}

#[cfg(test)]
pub(super) fn area_case(length: u64, coeffs: [[i32; 32]; 4], corr: [f32; 2]) -> (u128, u128) {
    (
        Curve {
            length,
            points: vec![],
            coeffs,
        }
        .work(0, corr),
        limit(1 << 30),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_spline_area_guards() {
        let mut c = Curve {
            length: 1_000_000,
            points: vec![],
            coeffs: [[0; 32]; 4],
        };
        assert_eq!(c.work(0, [0.; 2]), 32_000_000);
        c.length = 100;
        c.coeffs[1][0] = 1;
        c.coeffs[3] = [1; 32];
        assert_eq!(c.work(0, [0.; 2]), 3200);
        c.length = 1 << 60;
        c.coeffs = [[i32::MAX; 32]; 4];
        assert!(c.work(0, [1.; 2]) > limit(1 << 30));
        assert!(c.work(i32::MIN, [1.; 2]) > limit(1 << 30));
    }
    #[test]
    fn curve_sampling_and_paint_are_local_and_bounded() {
        let mut c = Curve {
            length: 6,
            points: vec![Point(1., 3.), Point(7., 3.)],
            coeffs: [[0; 32]; 4],
        };
        c.coeffs[1][0] = 12;
        c.coeffs[3][0] = 3;
        assert!(c.samples(&mut 3, &|| false).is_err());
        let data = c.samples(&mut 128, &|| false).unwrap();
        for (j, (Point(x, y), _)) in data.iter().take(6).enumerate() {
            assert!((*x - 1. - j as f32).abs() < 0.001);
            assert!((*y - 3.).abs() < 0.001)
        }
        let (w, h) = (16, 16);
        let mut img = Surface {
            w,
            h,
            stride: w,
            domain: super::super::Domain::Xyb,
            colour: vec![vec![0.; 256]; 3],
            extra: vec![],
        };
        let mut b = Bits::new(include_bytes!(
            "../../../../tests/fixtures/images/JxlLossy.jxl"
        ));
        let ih = super::super::Header::read(&mut b).unwrap();
        let f = Frame::read(&mut b, &ih).unwrap();
        let splines = Splines {
            curves: vec![c],
            adjustment: 0,
        };
        splines.paint(&f, &mut img, [0., 1.], &|| false).unwrap();
        assert!(img.colour[1][3 * w + 4] > 0.1);
        assert_eq!(img.colour[2], img.colour[1]);
        assert_eq!(img.colour[1][15 * w + 4], 0.);
    }
}
