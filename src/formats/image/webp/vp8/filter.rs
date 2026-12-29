//! VP8 deblocking and 4:2:0 chroma reconstruction.
use super::{Image, Plane, Result};

struct Filter {
    simple: bool,
    limit: i32,
    inner: i32,
    variance: i32,
}
fn signed(x: i32) -> i32 {
    x.clamp(-128, 127)
}
fn byte(x: i32) -> u8 {
    x.clamp(0, 255) as u8
}
impl Filter {
    fn edge(&self, data: &mut [u8], i: usize, s: usize, outer: bool) {
        let p0 = data[i - s] as i32;
        let p1 = data[i - 2 * s] as i32;
        let q0 = data[i] as i32;
        let q1 = data[i + s] as i32;
        let limit = self.limit + if outer { 4 } else { 0 };
        if 2 * (p0 - q0).abs() + (p1 - q1).abs() / 2 > limit {
            return;
        }
        let variance = (p1 - p0).abs().max((q1 - q0).abs());
        if !self.simple {
            let p2 = data[i - 3 * s] as i32;
            let p3 = data[i - 4 * s] as i32;
            let q2 = data[i + 2 * s] as i32;
            let q3 = data[i + 3 * s] as i32;
            if [p3 - p2, p2 - p1, q3 - q2, q2 - q1, variance]
                .iter()
                .any(|v| v.abs() > self.inner)
            {
                return;
            }
            if variance <= self.variance {
                if outer {
                    let v = signed(signed(p1 - q1) + 3 * (q0 - p0));
                    let [a, b, c] = [27, 18, 9].map(|k| (k * v + 63) >> 7);
                    data[i - 3 * s] = byte(p2 + c);
                    data[i - 2 * s] = byte(p1 + b);
                    data[i - s] = byte(p0 + a);
                    data[i] = byte(q0 - a);
                    data[i + s] = byte(q1 - b);
                    data[i + 2 * s] = byte(q2 - c);
                } else {
                    let v = signed(3 * (q0 - p0));
                    let a = signed(v + 4) >> 3;
                    let b = signed(v + 3) >> 3;
                    let c = (a + 1) >> 1;
                    data[i - 2 * s] = byte(p1 + c);
                    data[i - s] = byte(p0 + b);
                    data[i] = byte(q0 - a);
                    data[i + s] = byte(q1 - c);
                }
                return;
            }
        }
        let v = signed(3 * (q0 - p0) + signed(p1 - q1));
        data[i] = byte(q0 - (signed(v + 4) >> 3));
        data[i - s] = byte(p0 + (signed(v + 3) >> 3));
    }
}
pub(super) fn apply(
    planes: &mut [Plane; 3],
    filters: &[(u8, bool)],
    cols: usize,
    simple: bool,
    sharp: i32,
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    for (index, &(level, inner)) in filters.iter().enumerate() {
        if index % 256 == 0 && stop() {
            return Err("Image decoding cancelled");
        }
        if level == 0 {
            continue;
        }
        let level = i32::from(level);
        let il = if sharp == 0 {
            level
        } else {
            (9 - sharp).min(level >> if sharp > 4 { 2 } else { 1 })
        }
        .max(1);
        let filter = Filter {
            simple,
            limit: 2 * level + il,
            inner: il,
            variance: if level >= 40 {
                2
            } else if level >= 15 {
                1
            } else {
                0
            },
        };
        let x = index % cols;
        let y = index / cols;
        for pl in planes.iter_mut().take(if simple { 1 } else { 3 }) {
            let start = (y * pl.stride + x) * pl.size;
            for (has_border, step, along) in [(x > 0, 1, pl.stride), (y > 0, pl.stride, 1)] {
                for j in (0..pl.size).step_by(4) {
                    if !(if j == 0 { has_border } else { inner }) {
                        continue;
                    }
                    for i in 0..pl.size {
                        filter.edge(&mut pl.data, start + j * step + i * along, step, j == 0);
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn rgba(
    w: usize,
    h: usize,
    [y, u, v]: &[Plane; 3],
    stop: &dyn Fn() -> bool,
) -> Result<Image> {
    let mut out = Image::new(w, h, "WebP")?;
    let near = |i: usize, len: usize| {
        if i & 1 == 0 {
            (i / 2).saturating_sub(1)
        } else {
            (i / 2 + 1).min((len - 1) / 2)
        }
    };
    for (row, line) in out.pixels.chunks_exact_mut(w).enumerate() {
        if stop() {
            return Err("Image decoding cancelled");
        }
        let a = row / 2 * u.stride;
        let b = near(row, h) * u.stride;
        for (x, p) in line.iter_mut().enumerate() {
            let l = x / 2;
            let r = near(x, w);
            let up = |plane: &Plane| {
                let s = &plane.data;
                (9 * s[a + l] as i32
                    + 3 * (s[a + r] as i32 + s[b + l] as i32)
                    + s[b + r] as i32
                    + 8)
                    >> 4
            };
            // BT.601 limited-range coefficients, rounded at six fractional bits.
            let yy = (y.data[row * y.stride + x] as i32 * 19077) >> 8;
            let uu = up(u);
            let vv = up(v);
            *p = [
                byte((yy + ((vv * 26149) >> 8) - 14234) >> 6),
                byte((yy - ((uu * 6419) >> 8) - ((vv * 13320) >> 8) + 8708) >> 6),
                byte((yy + ((uu * 33050) >> 8) - 17685) >> 6),
                255,
            ];
        }
    }
    Ok(out)
}
