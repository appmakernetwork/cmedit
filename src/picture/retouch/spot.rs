//! Automatic spot healing chooses one nearby source for the entire stroke.
//! Compare the two-pixel border around the mark. Reject large overlaps,
//! out-of-picture sources and poor matches, then fall back to interpolation.
use super::{Image, Mask, Stop, check, expand, sample::Offset};

const BORDER: usize = 2;
const MAX_COARSE: usize = 448;
const MAX_REFINE: usize = 64;
const MAX_RING: usize = 256;
const MAX_INSIDE: usize = 128;
const PENALTY: f64 = 3. * 255. * 255.;
type Position = (usize, usize);
type Delta = (isize, isize);

struct Samples {
    ring: Vec<Position>,
    inside: Vec<Position>,
}

impl Mask {
    fn samples(&self, dims: (usize, usize), stop: Stop<'_>) -> Result<Samples, &'static str> {
        let r = self.rect;
        let area = expand(r, BORDER, BORDER, dims);
        // Dilate runs, rather than searching 25 neighbours for each pixel.
        // A byte per pixel lets us select equally spaced samples in scanline
        // order without retaining lists of every point in a big stroke.
        let mut class = vec![0u8; area.w * area.h];
        let ox = r.x - area.x;
        let oy = r.y - area.y;
        for (j, row) in self.coverage.chunks_exact(r.w).enumerate() {
            check(stop)?;
            let y = oy + j;
            let mut i = 0;
            while i < r.w {
                if row[i] == 0 {
                    i += 1;
                    continue;
                }
                let left = (ox + i).saturating_sub(BORDER);
                while i < r.w && row[i] != 0 {
                    i += 1;
                }
                let right = (ox + i + BORDER).min(area.w);
                for k in y.saturating_sub(BORDER)..(y + BORDER + 1).min(area.h) {
                    class[k * area.w + left..k * area.w + right].fill(1);
                }
            }
        }
        for (j, row) in self.coverage.chunks_exact(r.w).enumerate() {
            let start = (oy + j) * area.w + ox;
            for (c, &cov) in class[start..start + r.w].iter_mut().zip(row) {
                if cov > 0 {
                    *c = 2;
                }
            }
        }
        let select = |value: u8, cap: usize| {
            let n = class.iter().filter(|&&c| c == value).count();
            let count = cap.min(n);
            let mut selected = Vec::with_capacity(count);
            let mut pos = 0;
            for (i, &c) in class.iter().enumerate() {
                if c == value {
                    if pos == selected.len() * n / count {
                        selected.push((area.x + i % area.w, area.y + i / area.w));
                    }
                    pos += 1;
                }
            }
            selected
        };
        Ok(Samples {
            ring: select(1, MAX_RING),
            inside: select(2, MAX_INSIDE),
        })
    }

    pub(super) fn spot_offset(
        &self,
        img: &Image,
        stop: Stop<'_>,
    ) -> Result<Option<Offset>, &'static str> {
        let Samples { ring, inside } = self.samples((img.width, img.height), stop)?;
        if ring.is_empty() || inside.is_empty() {
            return Ok(None);
        }
        let inv_ring = 1. / ring.len() as f64;
        let inv_inside = 1. / inside.len() as f64;
        let score = |(dx, dy): Delta| -> Option<(f64, f64)> {
            if dx == 0 && dy == 0 {
                return None;
            }
            let shifted = |(x, y): Position| {
                let sx = x.wrapping_add_signed(dx);
                let sy = y.wrapping_add_signed(dy);
                (sx < img.width && sy < img.height).then_some((sx, sy))
            };
            let mut overlap = 0;
            for &p in &inside {
                let (x, y) = shifted(p)?;
                overlap += usize::from(self.at(x, y) > 0);
            }
            let fraction = overlap as f64 * inv_inside;
            if fraction >= 0.5 {
                return None;
            }
            let mut sum = 0.;
            for &(x, y) in &ring {
                if let Some((sx, sy)) = shifted((x, y)) {
                    let a = img.pixels[y * img.width + x];
                    let b = img.pixels[sy * img.width + sx];
                    for c in 0..3 {
                        sum += (a[c] as i32 - b[c] as i32).pow(2) as f64;
                    }
                } else {
                    sum += PENALTY;
                }
            }
            let error = sum * inv_ring;
            Some((
                error + fraction * PENALTY + 0.01 * distance((dx, dy)) as f64,
                error,
            ))
        };
        let rx = (img.width - 1).min((2 * self.rect.w).max(8)) as isize;
        let ry = (img.height - 1).min((2 * self.rect.h).max(8)) as isize;
        let total = (2 * rx + 1) as f64 * (2 * ry + 1) as f64;
        let step = (total / MAX_COARSE as f64).sqrt().ceil() as usize;
        let mut best: Option<(Delta, f64, f64)> = None;
        for pass in 0..2 {
            let candidates = if pass == 0 {
                candidates((0, 0), rx, ry, step, MAX_COARSE)
            } else {
                let Some((centre, _, _)) = best else { break };
                if step <= 1 {
                    break;
                }
                let radius = step.min(4) as isize;
                candidates(centre, radius, radius, 1, MAX_REFINE)
            };
            for p in candidates {
                check(stop)?;
                if let Some((cost, error)) = score(p)
                    && best.is_none_or(|(_, b, _)| cost < b)
                {
                    best = Some((p, cost, error));
                }
            }
        }
        Ok(best.and_then(|((dx, dy), _, error)| {
            (error <= 3. * 90. * 90.).then_some(Offset::Integer(dx, dy))
        }))
    }
}

fn distance((x, y): Delta) -> i64 {
    (x as i64).pow(2) + (y as i64).pow(2)
}

fn candidates((x, y): Delta, rx: isize, ry: isize, step: usize, limit: usize) -> Vec<Delta> {
    let mut out = vec![];
    for j in (-ry..=ry).step_by(step) {
        for i in (-rx..=rx).step_by(step) {
            if i != 0 || j != 0 {
                out.push((x + i, y + j))
            }
        }
    }
    // Nearest first, then scanline order for equal distances and scores.
    let key = |&p: &Delta| (distance(p), p.1, p.0);
    if out.len() > limit {
        out.select_nth_unstable_by_key(limit, key);
        out.truncate(limit);
    }
    out.sort_unstable_by_key(key);
    out
}
