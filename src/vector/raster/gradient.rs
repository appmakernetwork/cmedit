//! Large ramps use a small lookup table. Fully covered pixels can
//! also share a precomposited table on matching backgrounds. Every
//! transition and subpixel edge still uses the original interpolation.
use super::{Blend, Gradient, Matrix, Pixel, Point};
use crate::vector::{GradientKind, Spread};

#[derive(Default)]
pub(super) struct Ramp {
    samples: usize,
    table: Vec<Pixel>,
    flat: Vec<Pixel>,
    backdrop: Pixel,
    opaque: bool,
}
impl Ramp {
    pub(super) fn reset(&mut self) {
        self.table.clear();
        self.samples = 0;
    }

    fn prepare(&mut self, g: &Gradient, dest: &[Pixel], blend: Blend, opacity: f32) {
        use crate::vector::paint::TRANSITION;
        g.build_table(&mut self.table);
        self.flat.clear();
        self.opaque =
            blend == Blend::Normal && opacity == 1. && g.stops.iter().all(|s| s.1[3] == 255);
        if blend != Blend::Normal || dest.len() < 64 || self.opaque {
            return;
        }
        self.backdrop = dest[dest.len() / 2];
        if dest.iter().step_by(8).take(12).all(|&p| p == self.backdrop) {
            self.flat.extend(self.table.iter().map(|&s| {
                if s == TRANSITION {
                    return s;
                }
                let mut p = self.backdrop;
                blend.over(&mut p, s, opacity);
                p
            }));
        }
    }
}
impl Gradient {
    pub(super) fn paint_row(
        &self,
        inv: Matrix,
        (x, y): (usize, usize),
        ramp: &mut Ramp,
        coverage: &mut [f32],
        dest: &mut [Pixel],
        (blend, opacity): (Blend, f32),
    ) {
        if ramp.samples >= 16384
            && ramp.table.is_empty()
            && (2..=64).contains(&self.stops.len())
            && self.stops.iter().all(|v| v.0.is_finite())
            && self.stops.windows(2).all(|v| v[0].0 <= v[1].0)
        {
            ramp.prepare(self, dest, blend, opacity);
        }
        if coverage.len() >= 32 && self.spread == Spread::Pad && !ramp.table.is_empty() {
            match self.kind {
                GradientKind::Linear(a, b) => {
                    let d = b - a;
                    let denom = d.dot(d);
                    if denom >= 1e-16 {
                        return self.blocks((x, y), ramp, coverage, dest, (blend, opacity), |p| {
                            (inv.map(p) - a).dot(d) / denom
                        });
                    }
                }
                GradientKind::Radial {
                    focal,
                    inner,
                    center,
                    radius,
                } if inner == 0. && radius > 0. => {
                    let d = center - focal;
                    let a = d.dot(d) - radius * radius;
                    // A point focus inside the growing circle gives one
                    // nonnegative root. The discriminant is at least b².
                    if a <= -1e-9 && a.is_finite() {
                        return self.blocks((x, y), ramp, coverage, dest, (blend, opacity), |p| {
                            let v = inv.map(p) - focal;
                            let b = v.dot(d);
                            (b - (b * b - a * v.dot(v)).sqrt()) / a
                        });
                    }
                }
                _ => {}
            }
        }
        for (i, (v, d)) in coverage.iter_mut().zip(dest).enumerate() {
            let weight = std::mem::take(v);
            if weight > 0. {
                ramp.samples += 1;
                let p = inv.map(Point::new((i + x) as f32 + 0.5, y as f32 + 0.5));
                let color = self.lookup(p, &ramp.table);
                blend.over(d, color, weight * opacity);
            }
        }
    }

    // Project a small block of pixel centres before the first dependent
    // table read. Independent projections can be vectorized together.
    fn blocks(
        &self,
        (x, y): (usize, usize),
        ramp: &Ramp,
        coverage: &mut [f32],
        dest: &mut [Pixel],
        (blend, opacity): (Blend, f32),
        project: impl Fn(Point) -> f32,
    ) {
        const N: usize = 16;
        let coordinates = |j: usize| -> [f32; N] {
            let left = (x + j * N) as f32 + 0.5;
            std::array::from_fn(|i| project(Point::new(left + i as f32, y as f32 + 0.5)))
        };
        let table = if ramp.opaque { &ramp.table } else { &ramp.flat };
        if !table.is_empty()
            && coverage.len() >= 96
            && (ramp.opaque || dest.iter().all(|p| *p == ramp.backdrop))
            && coverage.iter().all(|v| *v == 1.)
        {
            coverage.fill(0.);
            for (j, pixels) in dest.chunks_mut(N).enumerate() {
                for (p, t) in pixels.iter_mut().zip(coordinates(j)) {
                    let t = t.clamp(0., 1.);
                    if let Some(q) = Self::cached(t, table) {
                        *p = q;
                    } else {
                        blend.over(p, self.quantized(t, &ramp.table), opacity);
                    }
                }
            }
            return;
        }
        for (j, (weights, pixels)) in coverage.chunks_mut(N).zip(dest.chunks_mut(N)).enumerate() {
            for ((v, d), t) in weights.iter_mut().zip(pixels).zip(coordinates(j)) {
                let weight = std::mem::take(v);
                if weight > 0. {
                    let t = t.clamp(0., 1.);
                    if weight == 1.
                        && (ramp.opaque || *d == ramp.backdrop)
                        && let Some(p) = Self::cached(t, table)
                    {
                        *d = p;
                    } else {
                        blend.over(d, self.quantized(t, &ramp.table), weight * opacity);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_blocks_equal_independent_samples_across_stops_and_backdrops() {
        let (a, b) = (Point::new(0.18, 0.47), Point::new(0.49, 0.37));
        let mut ramp = Ramp::default();
        for kind in [
            GradientKind::Linear(a, b),
            GradientKind::Radial {
                focal: a,
                inner: 0.,
                center: b,
                radius: 0.7,
            },
            GradientKind::Radial {
                focal: a,
                inner: 0.,
                center: a,
                radius: 0.02,
            },
            GradientKind::Radial {
                focal: a,
                inner: 0.2,
                center: b,
                radius: 0.28,
            },
        ] {
            for alpha in [255, 107, 0] {
                let g = Gradient {
                    transform: Matrix::ID,
                    kind,
                    spread: Spread::Pad,
                    stops: vec![
                        (0., [244, 0, 20, 255]),
                        (0.45, [255, 0, 255, alpha]),
                        (0.45, [52, 220, 28, alpha]),
                        (0.463, [132, 91, 231, alpha]),
                        (1., [0, 0, 147, 255]),
                    ]
                    .into(),
                };
                for (mode, opacity) in [
                    (Blend::Normal, 1.),
                    (Blend::Normal, 0.31),
                    (Blend::Multiply, 0.6),
                ] {
                    let inv = Matrix(0.0007, 0.00005, -0.0004, 0.007, 0.037, 0.021);
                    ramp.reset();
                    ramp.samples = 16384;
                    for y in [24, 40, 46, 12, 101] {
                        let mut row = vec![[40, 120, 50, 255]; 1279];
                        let mut weights = vec![1.; row.len()];
                        if y != 24 {
                            row[32] = [31, 82, 90, 0];
                            row[485] = [50, 0, 0, 77];
                            weights[294] = 0.3;
                            weights[470] = 0.;
                            weights[1031] = 0.97;
                        }
                        let mut expected = row.clone();
                        for (i, (d, &v)) in expected.iter_mut().zip(&weights).enumerate() {
                            let p = inv.map(Point::new(i as f32 + 3.5, y as f32 + 0.5));
                            mode.over(d, g.sample(p), v * opacity);
                        }
                        g.paint_row(
                            inv,
                            (3, y),
                            &mut ramp,
                            &mut weights,
                            &mut row,
                            (mode, opacity),
                        );
                        assert!(weights.iter().all(|&v| v == 0.));
                        if let Some(i) = row.iter().zip(&expected).position(|(p, q)| p != q) {
                            panic!(
                                "pixel {i},{y} {kind:?} {mode:?} {alpha} {:?} vs {:?}",
                                row[i], expected[i]
                            );
                        }
                    }
                }
            }
        }
    }
}
