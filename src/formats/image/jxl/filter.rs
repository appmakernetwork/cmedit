//! Restoration works in short bands. Preserve the last three unfiltered
//! rows across a band boundary so the vertical kernels never read their
//! own earlier output.
use super::{
    Frame, Header, Result, Stop, Surface, check,
    tables::{UP2, UP4, UP8},
};

pub(super) fn mirror(i: isize, n: usize) -> usize {
    let r = i.rem_euclid(2 * n as isize) as usize;
    if r < n { r } else { 2 * n - 1 - r }
}
type Sample = [f32; 3];

#[inline]
fn gaborish(data: &[Sample], i: usize, stride: usize, ws: [f32; 6], g: Sample) -> Sample {
    std::array::from_fn(|c| {
        let row = data[i - 1][c] + data[i + 1][c] + data[i - stride][c] + data[i + stride][c];
        let diag = data[i - stride - 1][c]
            + data[i - stride + 1][c]
            + data[i + stride - 1][c]
            + data[i + stride + 1][c];
        (data[i][c] + row * ws[c * 2] + diag * ws[c * 2 + 1]) * g[c]
    })
}

#[inline]
fn diff(a: Sample, b: Sample) -> Sample {
    std::array::from_fn(|c| (a[c] - b[c]).abs())
}
#[inline]
fn epf<const CROSS: bool>(
    data: &[Sample],
    i: usize,
    stride: usize,
    offsets: &[isize],
    scale: Sample,
    inv: f32,
) -> Sample {
    let mut total = 1.;
    let mut sum = data[i];
    for &delta in offsets {
        let j = i.wrapping_add_signed(delta);
        let mut d = diff(data[i], data[j]);
        if CROSS {
            let top = diff(data[i - stride], data[j - stride]);
            let right = diff(data[i + 1], data[j + 1]);
            let left = diff(data[i - 1], data[j - 1]);
            let down = diff(data[i + stride], data[j + stride]);
            for c in 0..3 {
                d[c] = top[c] + right[c] + d[c] + left[c] + down[c];
            }
        }
        let weight = (1. + (scale[0] * d[0] + scale[1] * d[1] + scale[2] * d[2]) * inv).max(0.);
        total += weight;
        for (s, &v) in sum.iter_mut().zip(&data[j]) {
            *s += weight * v;
        }
    }
    sum.map(|v| v / total)
}
pub(super) enum Strength<'a> {
    Uniform(f32),
    Blocks(&'a [f32], usize),
}
pub(super) fn restore(
    img: &mut Surface,
    f: &Frame,
    strength: Strength<'_>,
    stop: Stop<'_>,
) -> Result<()> {
    let (w, h, stride) = (img.w, img.h, img.stride);
    let [a, b, c] = img.colour.as_mut_slice() else {
        return Ok(());
    };
    let sigma = |x: usize, y: usize| match strength {
        Strength::Uniform(v) => v,
        Strength::Blocks(p, sw) => p[(y / 8) * sw + x / 8],
    };
    let active = f.iters != 0
        && match strength {
            Strength::Uniform(v) => v >= 0.3,
            Strength::Blocks(p, _) => p.iter().any(|&v| v >= 0.3),
        };
    if f.gab.is_none() && !active {
        return Ok(());
    }
    let ws = f.gab.unwrap_or_default();
    let g = std::array::from_fn(|c| 1. / (1. + 4. * ws[c * 2] + 4. * ws[c * 2 + 1]));
    let row = w + 6;
    let s = row as isize;
    let wide = [
        -2 * s,
        -s - 1,
        -s,
        -s + 1,
        -2,
        -1,
        1,
        2,
        s - 1,
        s,
        s + 1,
        2 * s,
    ];
    let narrow = [-s, s, -1, 1];
    const HEIGHT: usize = 16;
    // The final band can borrow up to three extra rows so bottom-edge
    // mirroring never needs an already overwritten input row.
    let mut pixels = vec![[0.; 3]; row * (HEIGHT + 9)];
    for pass in [3, 0, 1, 2] {
        let mul = match pass {
            3 if f.gab.is_some() => 1.,
            0 if active && f.iters >= 3 => f.sigma[1],
            1 if active => 1.,
            2 if active && f.iters >= 2 => f.sigma[2],
            _ => continue,
        };
        let mut start = 0;
        while start < h {
            let count = if h - start <= HEIGHT + 3 {
                h - start
            } else {
                HEIGHT
            };
            if start > 0 {
                pixels.copy_within(HEIGHT * row..(HEIGHT + 3) * row, 0);
            }
            for y in if start == 0 { 0 } else { 3 }..count + 6 {
                let yy = mirror((start + y) as isize - 3, h);
                let dst = &mut pixels[y * row..(y + 1) * row];
                for (x, value) in dst.iter_mut().enumerate() {
                    let xx = if (3..w + 3).contains(&x) {
                        x - 3
                    } else {
                        mirror(x as isize - 3, w)
                    };
                    let i = yy * stride + xx;
                    *value = [a[i], b[i], c[i]];
                }
            }
            for y in start..start + count {
                check(stop)?;
                let mut i = (y - start + 3) * row + 3;
                let border = y % 8 == 0 || y % 8 == 7;
                for x in 0..w {
                    let [p, q, r] = if pass == 3 {
                        gaborish(&pixels, i, row, ws, g)
                    } else {
                        let sg = sigma(x, y);
                        if sg < 0.3 {
                            i += 1;
                            continue;
                        }
                        let factor = if border || x % 8 == 0 || x % 8 == 7 {
                            mul * f.sigma[3]
                        } else {
                            mul
                        };
                        let inv = 6.6 * (std::f32::consts::FRAC_1_SQRT_2 - 1.) / sg * factor;
                        match pass {
                            0 => epf::<true>(&pixels, i, row, &wide, f.scale, inv),
                            1 => epf::<true>(&pixels, i, row, &narrow, f.scale, inv),
                            _ => epf::<false>(&pixels, i, row, &narrow, f.scale, inv),
                        }
                    };
                    let j = stride * y + x;
                    a[j] = p;
                    b[j] = q;
                    c[j] = r;
                    i += 1;
                }
            }
            start += count;
        }
    }
    Ok(())
}

fn kernels(weights: &[f32], k: usize) -> Vec<[f32; 25]> {
    let n = k / 2;
    let mut out = vec![[0.; 25]; k * k];
    let mut idx = 0;
    for y in 0..5 * n {
        for x in y..5 * n {
            let v = weights[idx];
            idx += 1;
            out[y / 5 * k + x / 5][y % 5 * 5 + x % 5] = v;
            out[x / 5 * k + y / 5][x % 5 * 5 + y % 5] = v;
        }
    }
    for sy in 0..k {
        for sx in 0..k {
            let j = sy.min(k - 1 - sy) * k + sx.min(k - 1 - sx);
            let src = out[j];
            for (i, v) in out[sy * k + sx].iter_mut().enumerate() {
                let y = if sy >= n { 4 - i / 5 } else { i / 5 };
                let x = if sx >= n { 4 - i % 5 } else { i % 5 };
                *v = src[y * 5 + x];
            }
        }
    }
    out
}

pub(super) fn enlarge(
    ih: &Header,
    mut src: Vec<f32>,
    mut dims: (usize, usize, usize),
    mut bits: usize,
    stop: Stop<'_>,
) -> Result<(Vec<f32>, usize)> {
    while bits > 0 {
        let (w, h, stride) = dims;
        let step = bits.min(3);
        let k = 1 << step;
        let ow = w * k;
        let oh = h * k;
        if ow > 32 * 1024 * 1024 / oh {
            return Err("JPEG XL upsampling limit");
        }
        let default: [&[f32]; 3] = [&UP2, &UP4, &UP8];
        let values = &ih.kernels[step - 1];
        let kernels = kernels(
            if values.is_empty() {
                default[step - 1]
            } else {
                values
            },
            k,
        );
        let mut out = vec![0.; ow * oh];
        for y in 0..h {
            check(stop)?;
            let rows: [usize; 5] =
                std::array::from_fn(|j| mirror((y + j) as isize - 2, h) * stride);
            for x in 0..w {
                let mut input = [0.; 25];
                for (j, r) in rows.iter().enumerate() {
                    for i in 0..5 {
                        input[j * 5 + i] = src[*r + mirror((x + i) as isize - 2, w)];
                    }
                }
                let low = input.iter().copied().fold(f32::INFINITY, f32::min);
                let high = input.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                if low > high {
                    return Err("Invalid JPEG XL samples");
                }
                for (i, kernel) in kernels.iter().enumerate() {
                    let sum = kernel.iter().zip(&input).map(|(a, b)| a * b).sum::<f32>();
                    out[(y * k + i / k) * ow + x * k + i % k] = sum.clamp(low, high);
                }
            }
        }
        src = out;
        dims = (ow, oh, ow);
        bits -= step;
    }
    Ok((src, dims.2))
}
pub(super) fn upscale(ih: &Header, f: &Frame, img: &mut Surface, stop: Stop<'_>) -> Result<()> {
    if f.up <= 1 {
        return Ok(());
    }
    let dims = (img.w, img.h, img.stride);
    let stride = img.w * f.up;
    let rows = img.h * f.up;
    if stride * rows > 72 * 1024 * 1024 / (img.colour.len() + img.extra.len()) {
        return Err("JPEG XL upsampling exceeds channel limit");
    }
    for p in img.colour.iter_mut().chain(&mut img.extra) {
        *p = enlarge(
            ih,
            std::mem::take(p),
            dims,
            f.up.trailing_zeros() as usize,
            stop,
        )?
        .0;
    }
    img.w = stride.min(f.w);
    img.h = rows.min(f.h);
    img.stride = stride;
    Ok(())
}
