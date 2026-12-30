//! SVG morphology and distant diffuse lighting. Both passes operate
//! in place on a result slot, including when consumed by another effect.
use super::{Budget, Pixel, Point};
use std::collections::VecDeque;

// Keep the surviving extrema in a strictly monotone queue. Each
// sample enters and leaves at most once. A byte channel can have at
// most 256 different values even for a viewport-wide radius.
pub(super) fn morphology(
    data: &mut [Pixel],
    w: usize,
    radius: Point,
    dilate: bool,
    alpha_only: bool,
    budget: &mut Budget<'_>,
) -> bool {
    if radius.x <= 0. || radius.y <= 0. {
        return true;
    }
    let h = data.len() / w;
    if !budget.spend(data.len() * if alpha_only { 6 } else { 26 }) {
        return false;
    }
    if !alpha_only {
        for (i, p) in data.iter_mut().enumerate() {
            if i % 16384 == 0 && (budget.stop)() {
                return false;
            }
            let a = u16::from(p[3]);
            for c in &mut p[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    let channels: &[usize] = if alpha_only { &[3] } else { &[0, 1, 2, 3] };
    let mut queue = VecDeque::<(usize, u8)>::with_capacity(256.min(w.max(h)));
    for (size, lines, step, skip, r) in [(w, h, 1, w, radius.x), (h, w, w, 1, radius.y)] {
        let r = (r.ceil() as usize).min(size);
        for line in 0..lines {
            let base = line * skip;
            for &c in channels {
                queue.clear();
                for i in 0..size + r {
                    if i % 4096 == 0 && (budget.stop)() {
                        return false;
                    }
                    if i < size {
                        let v = data[base + i * step][c];
                        while queue
                            .back()
                            .is_some_and(|&(_, a)| if dilate { a <= v } else { a >= v })
                        {
                            queue.pop_back();
                        }
                        queue.push_back((i, v));
                    }
                    if i < r {
                        continue;
                    }
                    let center = i - r;
                    let lo = center.saturating_sub(r);
                    while queue.front().is_some_and(|&(j, _)| j < lo) {
                        queue.pop_front();
                    }
                    // The input is transparent black beyond its bounds.
                    data[base + center * step][c] = if !dilate && (center < r || i >= size) {
                        0
                    } else {
                        queue[0].1
                    };
                }
            }
        }
    }
    if !alpha_only {
        for (i, p) in data.iter_mut().enumerate() {
            if i % 16384 == 0 && (budget.stop)() {
                return false;
            }
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u32::from(*c) * 255 + a / 2) / a) as u8;
                }
            }
        }
    }
    true
}

// Use one-device-pixel Sobel differences. A missing neighbour drops
// its weight and a one-sided derivative doubles the surviving difference.
// This gives the separate edge and corner factors in Filter Effects §9.10.
pub(super) fn diffuse(
    data: &mut [Pixel],
    w: usize,
    surface: f32,
    constant: f32,
    light: [f32; 3],
    color: Pixel,
    budget: &mut Budget<'_>,
) -> bool {
    if !budget.spend(12 * data.len()) {
        return false;
    }
    let h = data.len() / w;
    let [lx, ly, lz] = light.map(f64::from);
    let scale = -f64::from(surface) / 255.;
    let mut above = vec![0u8; w];
    let mut line = vec![0u8; w];
    for y in 0..h {
        if (budget.stop)() {
            return false;
        }
        let (dst, rest) = data[y * w..].split_at_mut(w);
        for (v, p) in line.iter_mut().zip(dst.iter()) {
            *v = p[3];
        }
        let up = y > 0;
        let down = y + 1 < h;
        let rows = i32::from(up) + i32::from(down);
        for (x, p) in dst.iter_mut().enumerate() {
            let left = x.saturating_sub(1);
            let right = (x + 1).min(w - 1);
            let cols = (right - left) as i32;
            let top = |j: usize| i32::from(if up { above[j] } else { line[j] });
            let bottom = |j: usize| i32::from(if down { rest[j][3] } else { line[j] });
            let mut gx = 2 * (i32::from(line[right]) - i32::from(line[left]));
            if up {
                gx += top(right) - top(left);
            }
            if down {
                gx += bottom(right) - bottom(left);
            }
            let mut gy = 2 * (bottom(x) - top(x));
            if x > 0 {
                gy += bottom(left) - top(left);
            }
            if x + 1 < w {
                gy += bottom(right) - top(right);
            }
            let nx = scale * f64::from(gx * 2) / f64::from((2 + rows) * cols.max(1));
            let ny = scale * f64::from(gy * 2) / f64::from((2 + cols) * rows.max(1));
            let dot = (lx * nx + ly * ny + lz) / (nx * nx + ny * ny + 1.).sqrt();
            let amount = f64::from(constant) * dot.max(0.);
            let channel = |v: u8| (f64::from(v) * amount).round() as u8;
            *p = [channel(color[0]), channel(color[1]), channel(color[2]), 255];
        }
        std::mem::swap(&mut above, &mut line);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_extrema_equal_the_full_premultiplied_neighbourhood() {
        let (w, h) = (17, 13);
        for dilate in [true, false] {
            for alpha in [true, false] {
                let src: Vec<Pixel> = (0..w * h)
                    .map(|i| {
                        let mut p = [(i * 189) as u8, (i * 97) as u8, i as u8, (i * 13) as u8];
                        if alpha {
                            p[..3].fill(0);
                        }
                        p
                    })
                    .collect();
                for (rx, ry) in [(1usize, 1usize), (2, 4), (7, 3), (999, 999)] {
                    let mut actual = src.clone();
                    let mut fuel = (w * h * if alpha { 6 } else { 26 }) as u64 + 1;
                    assert!(morphology(
                        &mut actual,
                        w,
                        Point::new(rx as f32 - 0.4, ry as f32),
                        dilate,
                        alpha,
                        &mut Budget {
                            fuel: &mut fuel,
                            stop: &|| false
                        }
                    ));
                    assert_eq!(fuel, 1);
                    for (i, &out) in actual.iter().enumerate() {
                        let x = i % w;
                        let y = i / w;
                        if !dilate && (x < rx || x + rx >= w || y < ry || y + ry >= h) {
                            assert_eq!(out, [0; 4]);
                            continue;
                        }
                        let mut best = [if dilate { 0u32 } else { 255 }; 4];
                        for v in y.saturating_sub(ry)..(y + ry + 1).min(h) {
                            for u in x.saturating_sub(rx)..(x + rx + 1).min(w) {
                                let p = src[v * w + u].map(u32::from);
                                for c in 0..4 {
                                    let value = if c == 3 {
                                        p[c]
                                    } else {
                                        (p[c] * p[3] + 127) / 255
                                    };
                                    best[c] = if dilate {
                                        best[c].max(value)
                                    } else {
                                        best[c].min(value)
                                    };
                                }
                            }
                        }
                        let a = best[3];
                        let channel = |c: usize| ((best[c] * 255 + a / 2) / a.max(1)) as u8;
                        assert_eq!(out, [channel(0), channel(1), channel(2), a as u8]);
                    }
                }
            }
        }
    }
    #[test]
    fn diffuse_light_uses_source_alpha_even_at_corners_and_one_pixel_edges() {
        // Unit x slope in the normal's horizontal component, illuminated
        // vertically. Corners and straight edges give the same derivative.
        for (w, h) in [(3, 3), (3, 1), (1, 3), (1, 1)] {
            let mut pixels: Vec<Pixel> = (0..w * h)
                .map(|i| [255, i as u8, 0, ((i % w) * 85) as u8])
                .collect();
            let mut fuel = 12 * pixels.len() as u64 + 1;
            assert!(diffuse(
                &mut pixels,
                w,
                1.5,
                1.,
                [0., 0., 1.],
                [255, 120, 0, 255],
                &mut Budget {
                    fuel: &mut fuel,
                    stop: &|| false
                }
            ));
            let p = if w > 1 {
                [180, 85, 0, 255]
            } else {
                [255, 120, 0, 255]
            };
            assert_eq!(pixels, vec![p; w * h]);
            assert_eq!(fuel, 1);
        }
    }
    #[test]
    fn no_op_radii_leave_colours_alone_and_heavy_filters_obey_limits() {
        let src = vec![[214, 78, 143, 3]; 128];
        let mut data = src.clone();
        let mut fuel = 100;
        let mut budget = Budget {
            fuel: &mut fuel,
            stop: &|| false,
        };
        assert!(morphology(
            &mut data,
            16,
            Point::new(0., 2.),
            true,
            false,
            &mut budget
        ));
        assert!(!morphology(
            &mut data,
            16,
            Point::new(1., 2.),
            true,
            true,
            &mut budget
        ));
        assert_eq!(data, src);
        for stopped in [false, true] {
            let mut fuel = if stopped { 1_000_000 } else { 100 };
            let mut b = Budget {
                fuel: &mut fuel,
                stop: &|| stopped,
            };
            assert!(!diffuse(
                &mut data,
                16,
                1.,
                1.,
                [0., 1., 0.],
                [255; 4],
                &mut b
            ));
            assert_eq!(data, src);
        }
    }
}
