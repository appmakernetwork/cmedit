//! In-place Gaussian approximation. Keep an output row or a small
//! column strip moving through bounded delay storage. A shadow made
//! from source alpha needs only one running sum, with the same rounding.
use super::{Budget, Pixel, Point};

// The widest possible window covers 1025 pixels. Even a fully
// opaque white channel fits in 27 bits after premultiplication.
#[derive(Default, Clone, Copy)]
struct Window<const ALPHA: bool>([u32; 4]);
impl<const ALPHA: bool> Window<ALPHA> {
    #[inline]
    fn weighted([r, g, b, a]: Pixel) -> [u32; 4] {
        let a = a as u32;
        if ALPHA {
            return [0, 0, 0, a];
        }
        [r as u32 * a, g as u32 * a, b as u32 * a, a]
    }
    #[inline]
    fn add(&mut self, p: Pixel) {
        for (sum, value) in self.0.iter_mut().zip(Self::weighted(p)) {
            *sum += value;
        }
    }
    #[inline]
    fn remove(&mut self, p: Pixel) {
        for (sum, value) in self.0.iter_mut().zip(Self::weighted(p)) {
            *sum -= value;
        }
    }
    #[inline]
    fn pixel(&self, r: u32) -> Pixel {
        let [red, green, blue, a] = self.0;
        let mean = ((a + r) / (2 * r + 1)) as u8;
        if ALPHA {
            return [0, 0, 0, mean];
        }
        if a == 0 {
            return [0; 4];
        }
        let channel = |s: u32| ((s + a / 2) / a) as u8;
        [channel(red), channel(green), channel(blue), mean]
    }
}

// Whole rows can be partitioned with chunks_mut. To split columns
// without transposing the image, hand each worker its slice of every
// row. Tall images use a single strided view to bound that index.
trait Lines {
    fn line(&mut self, i: usize) -> &mut [Pixel];
}
struct Strided<'a>(&'a mut [Pixel], usize);
impl Lines for Strided<'_> {
    #[inline]
    fn line(&mut self, i: usize) -> &mut [Pixel] {
        &mut self.0[i * self.1..]
    }
}
impl Lines for Vec<&mut [Pixel]> {
    #[inline]
    fn line(&mut self, i: usize) -> &mut [Pixel] {
        self[i]
    }
}

// Run one row or a strip of adjacent columns in place. Hold only the
// overwritten source pixels until they leave the sliding window. The
// bounded delay line is independent of image dimensions (at most 32 KiB
// plus one strip), including for the largest allowed blur radius.
fn strip<const ALPHA: bool, const N: usize>(
    data: &mut impl Lines,
    x: usize,
    len: usize,
    delay: &mut [[Pixel; N]],
    stop: &dyn Fn() -> bool,
) -> bool {
    let r = delay.len() - 1;
    let mut sums = [Window::<ALPHA>::default(); N];
    for i in 0..r.min(len) {
        for (s, &p) in sums.iter_mut().zip(&data.line(i)[x..x + N]) {
            s.add(p);
        }
    }
    let mut slot = 0;
    for i in 0..len {
        if i % (4096 / N) == 0 && stop() {
            return false;
        }
        if i + r < len {
            for (s, &p) in sums.iter_mut().zip(&data.line(i + r)[x..x + N]) {
                s.add(p);
            }
        }
        let previous = &mut delay[slot];
        if i > r {
            for (s, &p) in sums.iter_mut().zip(previous.iter()) {
                s.remove(p);
            }
        }
        let dest = &mut data.line(i)[x..x + N];
        previous.copy_from_slice(dest);
        for (s, p) in sums.iter().zip(dest) {
            *p = s.pixel(r as u32);
        }
        slot = if slot == r { 0 } else { slot + 1 };
    }
    true
}

const STRIP: usize = 16;
fn columns<const ALPHA: bool>(
    data: &mut impl Lines,
    w: usize,
    h: usize,
    radii: &[usize],
    stop: &dyn Fn() -> bool,
) -> bool {
    for &r in radii {
        let mut block = vec![[[0; 4]; STRIP]; r + 1];
        let mut x = 0;
        while x + STRIP <= w {
            if !strip::<ALPHA, _>(data, x, h, &mut block, stop) {
                return false;
            }
            x += STRIP;
        }
        if x < w {
            let mut single = vec![[[0; 4]; 1]; r + 1];
            if !(x..w).all(|i| strip::<ALPHA, _>(data, i, h, &mut single, stop)) {
                return false;
            }
        }
    }
    true
}
fn pass<const ALPHA: bool>(
    data: &mut [Pixel],
    w: usize,
    h: usize,
    horizontal: bool,
    radii: &[usize],
    budget: &mut Budget<'_>,
) -> bool {
    use crate::formats::image::{parallel_bands, parallelism};
    if radii.is_empty() {
        return true;
    }
    if !budget.spend(3 * w * h * radii.len()) {
        return false;
    }
    let cores = if w * h >= 256 * 1024 {
        parallelism()
    } else {
        1
    };
    if horizontal {
        let work = data.chunks_mut(h.div_ceil(cores) * w);
        return parallel_bands(work, cores > 1, budget.stop, |part, stop| {
            for &r in radii {
                let mut single = vec![[[0; 4]; 1]; r + 1];
                for line in part.chunks_exact_mut(w) {
                    if !strip::<ALPHA, _>(&mut Strided(line, 1), 0, w, &mut single, stop) {
                        return Err("Cancelled");
                    }
                }
            }
            Ok(())
        })
        .is_ok();
    }
    if cores == 1 || h > 4096 || w < cores * STRIP {
        return columns::<ALPHA>(&mut Strided(data, w), w, h, radii, budget.stop);
    }
    let width = w.div_ceil(cores).next_multiple_of(STRIP);
    let mut parts: Vec<_> = (0..w.div_ceil(width))
        .map(|_| Vec::with_capacity(h))
        .collect();
    for line in data.chunks_exact_mut(w) {
        for (part, window) in parts.iter_mut().zip(line.chunks_mut(width)) {
            part.push(window);
        }
    }
    parallel_bands(parts.into_iter(), true, budget.stop, |mut part, stop| {
        let w = part[0].len();
        columns::<ALPHA>(&mut part, w, h, radii, stop)
            .then_some(())
            .ok_or("Cancelled")
    })
    .is_ok()
}

pub(super) fn run<const ALPHA: bool>(
    data: &mut [Pixel],
    w: usize,
    h: usize,
    radius: Point,
    budget: &mut Budget<'_>,
) -> bool {
    // Three sliding windows approximate a Gaussian in linear time.
    for (horizontal, sigma) in [(true, radius.x), (false, radius.y)] {
        let sigma = sigma.abs().min(512.);
        let r = ((4. * sigma * sigma + 1.).sqrt() - 1.) * 0.5;
        let low = r.floor();
        let n = (3. * (sigma * sigma - low * (low + 1.)) / (2. * (low + 1.))).round() as usize;
        let radii = [0, 1, 2].map(|k| low as usize + usize::from(k < n));
        let count = radii.partition_point(|&r| r > 0);
        if !pass::<ALPHA>(data, w, h, horizontal, &radii[..count], budget) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_place_blur_matches_a_fresh_window_at_every_pixel() {
        for (w, h) in [
            (1, 1),
            (15, 2),
            (16, 27),
            (17, 19),
            (65, 37),
            (3, 1027),
            (1027, 3),
        ] {
            let image: Vec<Pixel> = (0..w * h)
                .map(|i| {
                    [
                        (i * 149) as u8,
                        i as u8,
                        233,
                        if i % 7 == 0 { 0 } else { (i * 83) as u8 },
                    ]
                })
                .collect();
            for r in [1, 6, 31, 512] {
                for horizontal in [true, false] {
                    let mut out = image.clone();
                    let mut fuel = 3 * (w * h) as u64 + 1;
                    assert!(pass::<false>(
                        &mut out,
                        w,
                        h,
                        horizontal,
                        &[r],
                        &mut Budget {
                            fuel: &mut fuel,
                            stop: &|| false
                        }
                    ));
                    assert_eq!(fuel, 1);
                    for (i, &p) in out.iter().enumerate() {
                        let (pos, len, stride) = if horizontal {
                            (i % w, w, 1)
                        } else {
                            (i / w, h, w)
                        };
                        let mut sums = [0u64; 4];
                        for j in pos.saturating_sub(r)..=(pos + r).min(len - 1) {
                            let src = image[i + j * stride - pos * stride];
                            let a = u64::from(src[3]);
                            for k in 0..3 {
                                sums[k] += u64::from(src[k]) * a;
                            }
                            sums[3] += a;
                        }
                        let a = sums[3];
                        let c = |k: usize| ((sums[k] + a / 2) / a.max(1)) as u8;
                        assert_eq!(
                            p,
                            [
                                c(0),
                                c(1),
                                c(2),
                                ((a + r as u64) / (2 * r + 1) as u64) as u8
                            ]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn bounded_column_workers_equal_the_strided_pass_including_the_tail() {
        let (w, h) = (347, 769);
        let mut actual: Vec<Pixel> = (0..w * h)
            .map(|i| [i as u8, (i / 7) as u8, 29, (i * 73) as u8])
            .collect();
        let mut expected = actual.clone();
        let radii = [4, 3, 3];
        let mut fuel = 3 * (w * h * radii.len()) as u64 + 1;
        assert!(pass::<false>(
            &mut actual,
            w,
            h,
            false,
            &radii,
            &mut Budget {
                fuel: &mut fuel,
                stop: &|| false
            }
        ));
        assert_eq!(fuel, 1);
        assert!(columns::<false>(
            &mut Strided(&mut expected, w),
            w,
            h,
            &radii,
            &|| false
        ));
        assert!(actual == expected);
    }

    #[test]
    fn the_alpha_specialisation_is_bit_exact_on_both_axes() {
        let (w, h) = (737, 397);
        for radius in [Point::new(3.4, 2.7), Point::new(17., 1.2)] {
            let mut general: Vec<Pixel> = (0..w * h).map(|i| [0, 0, 0, (i * 187) as u8]).collect();
            let mut alpha = general.clone();
            let mut fuel = 1_000_000_000;
            let mut budget = Budget {
                fuel: &mut fuel,
                stop: &|| false,
            };
            assert!(run::<false>(&mut general, w, h, radius, &mut budget));
            assert!(run::<true>(&mut alpha, w, h, radius, &mut budget));
            assert!(general == alpha);
        }
    }
}
