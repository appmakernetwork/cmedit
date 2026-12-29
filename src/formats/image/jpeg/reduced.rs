//! Scaled integer inverse transforms. Each 8×8 coefficient block is
//! reconstructed directly at the requested size. A smaller IDCT averages
//! neighbouring outputs, so it uses a different subset of frequencies.
#[inline]
fn four([x0, x1, x2, x3, _, x5, x6, x7]: [i64; 8], bias: i64) -> [i64; 4] {
    let e = (x0 << 14) + bias;
    let t = x2 * 15137 - x6 * 6270;
    let a = x1 * 20995 + x3 * 7373 - x5 * 4926 - x7 * 4176;
    let b = x1 * 8697 - x3 * 17799 + x5 * 11893 - x7 * 1730;
    [e + t + a, e - t + b, e - t - b, e + t - a]
}
#[inline]
fn two([x0, x1, _, x3, _, x5, _, x7]: [i64; 8], bias: i64) -> [i64; 2] {
    let e = (x0 << 15) + bias;
    let t = x1 * 29692 - x3 * 10426 + x5 * 6967 - x7 * 5906;
    [e + t, e - t]
}
#[inline]
fn scaled<const N: usize>(
    c: &[i16; 64],
    q: &[u16; 64],
    out: &mut [u8],
    stride: usize,
    shift: u32,
    kernel: impl Fn([i64; 8], i64) -> [i64; N],
) {
    let mut work = [[0i64; 8]; N];
    let columns: &[usize] = if N == 4 {
        &[0, 1, 2, 3, 5, 6, 7]
    } else {
        &[0, 1, 3, 5, 7]
    };
    for &col in columns {
        let inputs = std::array::from_fn(|k| {
            let i = k * 8 + col;
            c[i] as i64 * q[i] as i64
        });
        let column = kernel(inputs, 1 << (shift - 1));
        for y in 0..N {
            work[y][col] = column[y] >> shift;
        }
    }
    let shift = shift + 7;
    let bias = (1 << (shift - 1)) + (128 << shift);
    for (y, row) in work.into_iter().enumerate() {
        let samples = kernel(row, bias).map(|v| (v >> shift).clamp(0, 255) as u8);
        out[y * stride..y * stride + N].copy_from_slice(&samples);
    }
}
pub(super) fn block(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize, side: usize) {
    // Every size gives a flat block the same level.
    if side == 1 || c[1..] == [0; 63] {
        let level = (((c[0] as i64 * q[0] as i64 + 4) >> 3) + 128).clamp(0, 255) as u8;
        for y in 0..side {
            out[y * stride..y * stride + side].fill(level);
        }
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if vector(c, q, out, stride, side) {
        return;
    }
    wide(c, q, out, stride, side);
}
/// False if a coefficient is too large for 32-bit sums, or without AVX2.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline]
fn vector(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize, side: usize) -> bool {
    use super::transform::avx2;
    if !std::is_x86_feature_detected!("avx2") {
        return false;
    }
    if side == 4 {
        // SAFETY: the CPU feature was checked above.
        return unsafe { avx2::half(c, q, out, stride) };
    }
    // SAFETY: as above.
    let Some(rows) = (unsafe { avx2::quarter(c, q) }) else {
        return false;
    };
    for (y, row) in rows.into_iter().enumerate() {
        let samples = two(row.map(i64::from), (1 << 19) + (128 << 20));
        out[y * stride..y * stride + 2]
            .copy_from_slice(&samples.map(|v| (v >> 20).clamp(0, 255) as u8));
    }
    true
}
fn wide(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize, side: usize) {
    match side {
        4 => scaled(c, q, out, stride, 12, four),
        2 => scaled(c, q, out, stride, 13, two),
        _ => unreachable!("JPEG block size"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_leave_room_for_both_passes_in_32_bits() {
        fn gain<const N: usize>(kernel: impl Fn([i64; 8], i64) -> [i64; N]) -> i64 {
            let mut sums = [0; N];
            for i in 0..8 {
                let mut input = [0; 8];
                input[i] = 1;
                for (sum, weight) in sums.iter_mut().zip(kernel(input, 0)) {
                    *sum += weight.abs();
                }
            }
            sums.into_iter().max().unwrap()
        }
        for (gain, limit, shift) in [(gain(four), 77_910, 12), (gain(two), 85_759, 13)] {
            assert_eq!(gain, limit);
            let first = (1024 * gain + (1 << (shift - 1))) >> shift;
            assert!(first < i64::from(i16::MAX));
            let second = first * gain + (1 << (shift + 6)) + (128 << (shift + 7));
            assert!(second <= i64::from(i32::MAX));
        }
    }

    #[test]
    fn reduced_blocks_match_the_wide_transform_at_limits() {
        let mut seed = 991u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as u16
        };
        for n in 0..4096 {
            let mut c = [0; 64];
            let mut q = [1; 64];
            for i in 0..64 {
                match n % 6 {
                    0 if i == 0 => (c[0], q[0]) = (random() as i16, random() | 1),
                    0 => (),
                    1 => c[i] = if random() & 1 == 0 { -1024 } else { 1023 },
                    2 => c[i] = (random() % 2048) as i16 - 1024,
                    3 => (c[i], q[i]) = (random() as i16, random() | 1),
                    4 => (c[i], q[i]) = ((random() % 15) as i16 - 7, random() % 128 + 1),
                    _ if i == n / 6 % 64 => (c[i], q[i]) = (1, u16::MAX),
                    _ => c[i] = (random() % 9) as i16 - 4,
                }
            }
            for side in [2, 4] {
                let stride = side + n % 7;
                let mut expected = [0x81; 64];
                let mut actual = expected;
                wide(&c, &q, &mut expected[1..], stride, side);
                block(&c, &q, &mut actual[1..], stride, side);
                assert_eq!(actual, expected, "block {n} to {side}");
            }
            let mut flat = [c[0]; 64];
            flat[1..].fill(0);
            let mut out = [0; 1];
            block(&flat, &q, &mut out, 1, 1);
            for side in [2, 4] {
                let mut samples = [0; 16];
                wide(&flat, &q, &mut samples, side, side);
                assert!(samples[..side * side].iter().all(|&v| v == out[0]));
            }
        }
    }
}
