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
    match side {
        4 => scaled(c, q, out, stride, 12, four),
        2 => scaled(c, q, out, stride, 13, two),
        1 => out[0] = (((c[0] as i64 * q[0] as i64 + 4) >> 3) + 128).clamp(0, 255) as u8,
        _ => unreachable!("JPEG block size"),
    }
}
