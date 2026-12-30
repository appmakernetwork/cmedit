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
// Store each short band in the same planar layout as the image. A
// restoration strength applies to eight adjacent samples, so compute
// them together, retaining the scalar order of every floating-point sum.
type Block = [f32; 8];

fn gaborish(data: &[f32], out: &mut [f32], i: usize, stride: usize, ws: &[f32], g: f32) {
    let line = |at: usize| data[at - 1..at + out.len() + 1].windows(3);
    let src = line(i).zip(line(i - stride)).zip(line(i + stride));
    for (dst, ((centre, top), bottom)) in out.iter_mut().zip(src) {
        let row = centre[0] + centre[2] + top[1] + bottom[1];
        let diag = top[0] + top[2] + bottom[0] + bottom[2];
        *dst = (centre[1] + row * ws[0] + diag * ws[1]) * g;
    }
}

#[inline(always)]
fn eight(data: &[f32], i: usize) -> Block {
    *data[i..].first_chunk::<8>().unwrap()
}
#[inline(always)]
fn diff(data: &[f32], i: usize, j: usize) -> Block {
    let a = eight(data, i);
    let b = eight(data, j);
    std::array::from_fn(|x| (a[x] - b[x]).abs())
}
#[inline(always)]
fn distance<const CROSS: bool>(data: &[f32], i: usize, j: usize, stride: usize) -> Block {
    let centre = diff(data, i, j);
    if !CROSS {
        return centre;
    }
    let top = diff(data, i - stride, j - stride);
    let right = diff(data, i + 1, j + 1);
    let left = diff(data, i - 1, j - 1);
    let bottom = diff(data, i + stride, j + stride);
    std::array::from_fn(|x| top[x] + right[x] + centre[x] + left[x] + bottom[x])
}

fn epf<const CROSS: bool>(
    data: &[Vec<f32>; 3],
    i: usize,
    stride: usize,
    offsets: &[isize],
    scale: [f32; 3],
    inv: Block,
) -> [Block; 3] {
    let mut total = [1.; 8];
    let mut sum = [eight(&data[0], i), eight(&data[1], i), eight(&data[2], i)];
    for &delta in offsets {
        let j = i.wrapping_add_signed(delta);
        let a = distance::<CROSS>(&data[0], i, j, stride);
        let b = distance::<CROSS>(&data[1], i, j, stride);
        let c = distance::<CROSS>(&data[2], i, j, stride);
        let weight: Block = std::array::from_fn(|x| {
            (1. + (scale[0] * a[x] + scale[1] * b[x] + scale[2] * c[x]) * inv[x]).max(0.)
        });
        for x in 0..8 {
            total[x] += weight[x];
        }
        for (plane, acc) in data.iter().zip(&mut sum) {
            let values = eight(plane, j);
            for x in 0..8 {
                acc[x] += weight[x] * values[x];
            }
        }
    }
    for block in &mut sum {
        for x in 0..8 {
            block[x] /= total[x];
        }
    }
    sum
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
    let (w, h) = (img.w, img.h);
    let band = if w * h >= 256 * 1024 && w <= 8192 && h >= 128 {
        h.div_ceil(4)
    } else {
        h
    };
    restore_bands(img, f, strength, stop, band)
}

pub(super) fn restore_bands(
    img: &mut Surface,
    f: &Frame,
    strength: Strength<'_>,
    stop: Stop<'_>,
    band: usize,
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
    let g: [f32; 3] = std::array::from_fn(|c| 1. / (1. + 4. * ws[c * 2] + 4. * ws[c * 2 + 1]));
    // Each lane can read up to three samples either side. Only the
    // visible part of a partial final block is written back.
    let row = w.next_multiple_of(8) + 6;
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
    for pass in [3, 0, 1, 2] {
        let mul = match pass {
            3 if f.gab.is_some() => 1.,
            0 if active && f.iters >= 3 => f.sigma[1],
            1 if active => 1.,
            2 if active && f.iters >= 2 => f.sigma[2],
            _ => continue,
        };
        // Snapshot just three original rows on either side of each
        // boundary before the workers get disjoint mutable slices.
        let mut edges = Vec::new();
        if band < h {
            for top in (0..h).step_by(band) {
                let end = (top + band).min(h);
                let mut border: [Vec<f32>; 3] = std::array::from_fn(|_| Vec::with_capacity(w * 6));
                for j in 0..6 {
                    let y = if j < 3 { top + j } else { end + j };
                    let first = mirror(y as isize - 3, h) * stride;
                    for (dst, src) in border.iter_mut().zip([&*a, &*b, &*c]) {
                        dst.extend_from_slice(&src[first..first + w]);
                    }
                }
                edges.push(border);
            }
        }
        let n = h * stride;
        let part = band * stride;
        let jobs = a[..n]
            .chunks_mut(part)
            .zip(b[..n].chunks_mut(part))
            .zip(c[..n].chunks_mut(part))
            .enumerate();
        super::parallel::run(jobs, band < h, |(k, ((a, b), c))| {
            let mut pixels: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.; row * (HEIGHT + 9)]);
            let first = k * band;
            let end = first + a.len() / stride;
            let mut start = first;
            while start < end {
                let count = if end - start <= HEIGHT + 3 {
                    end - start
                } else {
                    HEIGHT
                };
                if start > first {
                    for plane in &mut pixels {
                        plane.copy_within(HEIGHT * row..(HEIGHT + 3) * row, 0);
                    }
                }
                for y in if start == first { 0 } else { 3 }..count + 6 {
                    let yy = mirror((start + y) as isize - 3, h);
                    let saved = if band == h {
                        None
                    } else if start + y < first + 3 {
                        Some((start + y - first) * w)
                    } else if start + y >= end + 3 {
                        Some((start + y - end) * w)
                    } else {
                        None
                    };
                    for (channel, src) in [&*a, &*b, &*c].into_iter().enumerate() {
                        let dst = &mut pixels[channel][y * row..(y + 1) * row];
                        let line = if let Some(offset) = saved {
                            &edges[k][channel][offset..offset + w]
                        } else {
                            let i = (yy - first) * stride;
                            &src[i..i + w]
                        };
                        dst[3..3 + w].copy_from_slice(line);
                        for x in 0..3 {
                            dst[x] = line[mirror(x as isize - 3, w)];
                            dst[3 + w + x] = line[mirror((w + x) as isize, w)];
                        }
                    }
                }
                for y in start..start + count {
                    check(stop)?;
                    let i = (y - start + 3) * row + 3;
                    let j = stride * (y - first);
                    let mut dest = [&mut a[j..j + w], &mut b[j..j + w], &mut c[j..j + w]];
                    if pass == 3 {
                        for channel in 0..3 {
                            gaborish(
                                &pixels[channel],
                                dest[channel],
                                i,
                                row,
                                &ws[2 * channel..],
                                g[channel],
                            );
                        }
                        continue;
                    }
                    let border = matches!(y % 8, 0 | 7);
                    for x in (0..w).step_by(8) {
                        let sg = sigma(x, y);
                        if sg < 0.3 {
                            continue;
                        }
                        let strength = 6.6 * (std::f32::consts::FRAC_1_SQRT_2 - 1.) / sg;
                        let edge = strength * (mul * f.sigma[3]);
                        let mut inv = [if border { edge } else { strength * mul }; 8];
                        inv[0] = edge;
                        inv[7] = edge;
                        let values = match pass {
                            0 => epf::<true>(&pixels, i + x, row, &wide, f.scale, inv),
                            1 => epf::<true>(&pixels, i + x, row, &narrow, f.scale, inv),
                            _ => epf::<false>(&pixels, i + x, row, &narrow, f.scale, inv),
                        };
                        let n = (w - x).min(8);
                        for (dst, block) in dest.iter_mut().zip(&values) {
                            dst[x..x + n].copy_from_slice(&block[..n]);
                        }
                    }
                }
                start += count;
            }
            Ok(())
        })?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_preserving_filter_matches_scalar_arithmetic_in_every_lane() {
        let stride = 17;
        let data: [Vec<f32>; 3] = std::array::from_fn(|c| {
            (0..stride * 9)
                .map(|i| ((i * 107 + c * 19) % 237) as f32 / 256.)
                .collect()
        });
        let inv: Block = [-0.017, -0.002, -0.01, -0.05, -0.023, -0.07, -0.03, -0.017];
        let scale = [12., 2., 4.];
        let i = 4 * stride + 3;
        let s = stride as isize;
        let offsets = [
            -s * 2,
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
            s * 2,
        ];
        for cross in [true, false] {
            let got = if cross {
                epf::<true>(&data, i, stride, &offsets, scale, inv)
            } else {
                epf::<false>(&data, i, stride, &offsets, scale, inv)
            };
            for (x, &factor) in inv.iter().enumerate() {
                let centre = i + x;
                let mut sum = data.each_ref().map(|p| p[centre]);
                let mut total = 1.;
                for delta in offsets {
                    let j = centre.wrapping_add_signed(delta);
                    let d = data.each_ref().map(|plane| {
                        let diff = |offset| {
                            let a = centre.wrapping_add_signed(offset);
                            (plane[a] - plane[a.wrapping_add_signed(delta)]).abs()
                        };
                        if cross {
                            diff(-s) + diff(1) + diff(0) + diff(-1) + diff(s)
                        } else {
                            diff(0)
                        }
                    });
                    let weight = (1.
                        + (scale[0] * d[0] + scale[1] * d[1] + scale[2] * d[2]) * factor)
                        .max(0.);
                    total += weight;
                    for c in 0..3 {
                        sum[c] += weight * data[c][j];
                    }
                }
                for c in 0..3 {
                    assert_eq!(got[c][x].to_bits(), (sum[c] / total).to_bits());
                }
            }
        }
    }
}
