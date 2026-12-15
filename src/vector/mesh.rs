//! Gouraud shading. Integrate coverage across all triangles and composite
//! the mesh once. Otherwise a shared edge leaves a seam through translucent
//! shading. The scratch space covers only a bounded band of visible pixels.
use super::{Image, Kind, Matrix, Node, Pixel, Point, Rect, raster::Budget};

#[derive(Clone, Copy, Debug)]
pub struct Triangle<C = Pixel> {
    pub points: [Point; 3],
    pub colors: [C; 3],
}

#[derive(Default, Clone, Copy)]
struct Sample {
    color: Pixel,
    coverage: f32,
    center: bool,
}

const ROOM_PER_SAMPLE: usize = size_of::<Sample>().div_ceil(size_of::<Pixel>());

pub(super) fn fits_row(width: usize, room: usize) -> bool {
    width <= room / ROOM_PER_SAMPLE
}

/// Portion of one oriented edge inside a row. Keep the same arithmetic
/// on a shared edge in both directions, including at high zoom.
struct Edge {
    left: f32,
    right: f32,
    height: f32,
}
impl Edge {
    fn row(a: Point, b: Point, y: f32) -> Option<Self> {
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
    fn area(&self, x: f32) -> f32 {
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

pub(super) fn draw(
    m: Matrix,
    img: &mut Image,
    node: &Node,
    room: usize,
    budget: &mut Budget<'_>,
) -> bool {
    match &node.op {
        Kind::Mesh(tris) => shade(tris, m, img, node, room, budget, |[a, b, c], [u, v, w]| {
            std::array::from_fn(|i| {
                (a[i] as f32 * u + b[i] as f32 * v + c[i] as f32 * w).round() as u8
            })
        }),
        Kind::RampMesh(tris, ramp) => {
            shade(tris, m, img, node, room, budget, |[a, b, c], [u, v, w]| {
                let t = (a * u + b * v + c * w).clamp(0., 1.) * 255.;
                let i = (t as usize).min(254);
                let f = t - i as f32;
                std::array::from_fn(|k| {
                    ((1. - f) * ramp[i][k] as f32 + f * ramp[i + 1][k] as f32).round() as u8
                })
            })
        }
        _ => unreachable!(),
    }
}

fn shade<C: Copy>(
    tris: &[Triangle<C>],
    m: Matrix,
    img: &mut Image,
    node: &Node,
    room: usize,
    budget: &mut Budget<'_>,
    color: impl Fn([C; 3], [f32; 3]) -> Pixel,
) -> bool {
    if !budget.spend(tris.len() * 3) {
        return false;
    }
    let Some(r) = Rect::points(tris.iter().flat_map(|t| t.points).map(|p| m.map(p))) else {
        return true;
    };
    let left = r.x as usize;
    let top = r.y as usize;
    let right = (r.right().ceil() as usize).min(img.width);
    let bottom = (r.bottom().ceil() as usize).min(img.height);
    if left >= right || top >= bottom {
        return true;
    }
    let width = right - left;
    let rows = (bottom - top).min((room / ROOM_PER_SAMPLE).min(128 * 1024) / width);
    let mut scratch = vec![Sample::default(); width * rows];
    for start in (top..bottom).step_by(rows) {
        let end = bottom.min(start + rows);
        if !budget.spend((end - start) * width) {
            return false;
        }
        for tri in tris {
            if !budget.spend(6) {
                return false;
            }
            let [a, b, c] = tri.points.map(|p| m.map(p));
            let area = (b - a).cross(c - a);
            if area.abs() < 1e-7 || !area.is_finite() {
                continue;
            }
            let y0 = start.max(a.y.min(b.y).min(c.y) as usize);
            let y1 = end.min(a.y.max(b.y).max(c.y).ceil() as usize);
            let inv = area.recip();
            for y in y0..y1 {
                let edges = [(a, b), (b, c), (c, a)].map(|(p, q)| Edge::row(p, q, y as f32));
                let mut x0 = right;
                let mut x1 = left;
                for edge in edges.iter().flatten() {
                    x0 = x0.min(edge.left as usize);
                    x1 = x1.max(edge.right.ceil() as usize);
                }
                let x0 = x0.max(left);
                let x1 = x1.min(right);
                if !budget.spend(6 + 5 * x1.saturating_sub(x0)) {
                    return false;
                }
                if x0 >= x1 {
                    continue;
                }
                let offset = (y - start) * width + x0 - left;
                for (i, s) in scratch[offset..][..x1 - x0].iter_mut().enumerate() {
                    let x = (x0 + i) as f32;
                    let coverage = edges.iter().flatten().map(|e| e.area(x)).sum::<f32>().abs();
                    if coverage <= 0. {
                        continue;
                    }
                    s.coverage += coverage;
                    let p = Point::new(x + 0.5, y as f32 + 0.5);
                    let u = (c - b).cross(p - b) * inv;
                    let v = (a - c).cross(p - c) * inv;
                    let w = 1. - u - v;
                    let inside = u >= 0. && v >= 0. && w >= 0.;
                    // A centre sample wins over an antialiasing fringe.
                    // Outside the triangle, clamp to its colour range.
                    if inside || !s.center {
                        let weights = if inside {
                            [u, v, w]
                        } else {
                            let t = [u, v, w].map(|x| x.max(0.));
                            let sum = t.iter().sum::<f32>();
                            t.map(|x| x / sum)
                        };
                        s.color = color(tri.colors, weights);
                        s.center = inside;
                    }
                }
            }
        }
        for y in start..end {
            let offset = y * img.width + left;
            let row = &mut img.pixels[offset..][..width];
            for (p, s) in row.iter_mut().zip(&mut scratch[(y - start) * width..]) {
                let sample = std::mem::take(s);
                if sample.coverage > 0. {
                    node.blend
                        .over(p, sample.color, sample.coverage.min(1.) * node.opacity)
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::{Scene, render_limited};
    use std::sync::Arc;

    #[test]
    fn a_dense_ramp_mesh_stops_at_the_raster_budget() {
        let tris: Vec<_> = (0..6000)
            .map(|k| Triangle {
                points: [
                    Point::new(-5., -5.),
                    Point::new(120., (k % 7) as f32),
                    Point::new((k % 11) as f32, 130.),
                ],
                colors: [0., 0.5, 1.],
            })
            .collect();
        let colors = std::array::from_fn(|i| [i as u8, i as u8, i as u8, 255]);
        let scene = Scene::new(
            100.,
            100.,
            vec![Node::new(Kind::RampMesh(tris.into(), Arc::new(colors)))],
        );
        let raster =
            render_limited(&scene, 100, 100, Matrix::ID, [0; 4], &|| false, 300000).unwrap();
        assert!(raster.exhausted);
    }
}
