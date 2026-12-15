use super::{Mask, Point, Rect, Stop, Tip, check};

impl Mask {
    /// Maximum coverage of the swept discs. Paint a point once even when
    /// the path doubles back or the terminal reports every mouse move.
    pub(super) fn rasterize(
        rect: Rect,
        tip: impl Into<Tip>,
        points: &[Point],
        stop: Stop<'_>,
    ) -> Result<Self, &'static str> {
        let (core, rim) = tip.into().radii()?;
        if points.is_empty() {
            return Err("Invalid retouch stroke");
        }
        let mut mask = Self {
            rect,
            coverage: vec![0; rect.w * rect.h],
        };
        let mut a = points[0];
        // Keep the last point, even if the final segment is very short.
        for (i, &b) in points
            .iter()
            .enumerate()
            .skip(usize::from(points.len() > 1))
        {
            let (ax, ay) = (a.x as f64, a.y as f64);
            let (bx, by) = (b.x as f64, b.y as f64);
            let (vx, vy) = (bx - ax, by - ay);
            let len2 = vx * vx + vy * vy;
            if len2 < 0.0625 && i + 1 < points.len() {
                continue;
            }
            a = b;
            let inv = if len2 < 1e-12 { 0. } else { 1. / len2 };
            let y0 = ((ay.min(by) - rim).floor() as usize).max(rect.y);
            let y1 = ((ay.max(by) + rim).floor() as usize)
                .saturating_add(1)
                .min(rect.y + rect.h);
            for y in y0..y1 {
                check(stop)?;
                let dy = y as f64 + 0.5 - ay;
                // Only the part of the segment within a radius of this row
                // can contribute. Keep long diagonal drags linear in length.
                let (min_x, max_x) = if vy.abs() > rim {
                    let x_at = |d: f64| ax + vx * (d / vy).clamp(0., 1.);
                    let p = x_at(dy - rim);
                    let q = x_at(dy + rim);
                    (p.min(q), p.max(q))
                } else {
                    (ax.min(bx), ax.max(bx))
                };
                let x0 = ((min_x - rim).floor() as usize).max(rect.x);
                let x1 = ((max_x + rim).floor() as usize)
                    .saturating_add(1)
                    .min(rect.x + rect.w);
                if x0 >= x1 {
                    continue;
                }
                let start = (y - rect.y) * rect.w + x0 - rect.x;
                for (i, c) in mask.coverage[start..start + x1 - x0].iter_mut().enumerate() {
                    if *c == 255 {
                        continue;
                    }
                    let dx = (x0 + i) as f64 + 0.5 - ax;
                    let t = ((dx * vx + dy * vy) * inv).clamp(0., 1.);
                    let (ex, ey) = (dx - t * vx, dy - t * vy);
                    let d2 = ex * ex + ey * ey;
                    if d2 < rim * rim {
                        if d2 <= core * core {
                            *c = 255;
                        } else {
                            let u = (rim - d2.sqrt()) / (rim - core);
                            let coverage = (u * u * (3. - 2. * u) * 255. + 0.5) as u8;
                            *c = (*c).max(coverage);
                        }
                    }
                }
            }
        }
        Ok(mask)
    }

    pub(super) fn at(&self, x: usize, y: usize) -> u8 {
        let r = self.rect;
        if r.contains(x, y) {
            self.coverage[(y - r.y) * r.w + x - r.x]
        } else {
            0
        }
    }
}
