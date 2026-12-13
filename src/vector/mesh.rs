//! Device-pixel interpolation for a PDF Gouraud triangle mesh. Use one
//! half-open edge convention for all triangles, so adjoining triangles
//! never composite the same semitransparent sample twice.
use super::{Image, Matrix, Node, Pixel, Point, Rect, raster::Budget};

#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub points: [Point; 3],
    pub colors: [Pixel; 3],
}
pub(super) fn draw(
    tris: &[Triangle],
    m: Matrix,
    img: &mut Image,
    node: &Node,
    budget: &mut Budget<'_>,
) -> bool {
    let screen = Rect::new(0., 0., img.width as f32, img.height as f32);
    for tri in tris {
        if !budget.spend(4) {
            return false;
        }
        let mut points = tri.points.map(|p| m.map(p));
        let mut colors = tri.colors;
        let Some(r) = Rect::points(points) else {
            continue;
        };
        let area = (points[1] - points[0]).cross(points[2] - points[0]);
        if area.abs() < 1e-7 || !area.is_finite() {
            continue;
        }
        if area < 0. {
            points.swap(1, 2);
            colors.swap(1, 2)
        }
        let r = r.intersection(screen);
        if r.w <= 0. || r.h <= 0. {
            continue;
        }
        let [a, b, c] = points;
        let weights = |p: Point| {
            [
                (c - b).cross(p - b),
                (a - c).cross(p - c),
                (b - a).cross(p - a),
            ]
        };
        let inclusive = [c - b, a - c, b - a].map(|d| d.y < 0. || d.y == 0. && d.x >= 0.);
        for y in r.y as usize..(r.bottom().ceil() as usize).min(img.height) {
            if !budget.spend(r.w.ceil() as usize * 3) {
                return false;
            }
            for x in r.x as usize..(r.right().ceil() as usize).min(img.width) {
                let w = weights(Point::new(x as f32 + 0.5, y as f32 + 0.5));
                if (0..3).any(|i| w[i] < 0. || w[i] == 0. && !inclusive[i]) {
                    continue;
                }
                let color = std::array::from_fn(|k| {
                    ((0..3).map(|i| w[i] * colors[i][k] as f32).sum::<f32>() / area.abs()).round()
                        as u8
                });
                node.blend
                    .over(&mut img.pixels[y * img.width + x], color, node.opacity)
            }
        }
    }
    true
}
