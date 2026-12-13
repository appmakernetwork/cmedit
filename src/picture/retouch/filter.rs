//! Separable box filters. Each pass rounds to straight RGBA before the
//! next pass. The running sums themselves are premultiplied integers.
use super::{Patch, Pixel, Pixels, Rect, Stop, Tool, check};

pub(super) fn patch(
    img: &Pixels<'_>,
    r: Rect,
    tool: Tool,
    size: usize,
    stop: Stop<'_>,
) -> Result<Patch, &'static str> {
    let block = if tool == Tool::Pixelate {
        Some(size.max(2))
    } else {
        None
    };
    let pass = |src: &[Pixel], dst: &mut [Pixel], step: usize| {
        let len = dst.len().div_ceil(step);
        let mut sums = [0i32; 4];
        let mut lo = 0;
        let mut hi = 0;
        for (j, pixel) in dst.iter_mut().step_by(step).enumerate() {
            let (left, right) = match block {
                Some(b) => (j - j % b, j - j % b + b),
                None => (j.saturating_sub(size), j + size + 1),
            };
            let mut add = |index: usize, sign: i32| {
                let p = src[index * step];
                let a = p[3] as i32 * sign;
                for c in 0..3 {
                    sums[c] += a * p[c] as i32;
                }
                sums[3] += a;
            };
            while lo < left {
                add(lo, -1);
                lo += 1;
            }
            while hi < right.min(len) {
                add(hi, 1);
                hi += 1;
            }
            let avg = |n: i32, d: i32| ((n + d / 2) / d.max(1)) as u8;
            let [red, green, blue, a] = sums;
            *pixel = [
                avg(red, a),
                avg(green, a),
                avg(blue, a),
                avg(a, (hi - lo) as i32),
            ];
        }
    };
    let mut tmp = vec![[0; 4]; r.w * r.h];
    let mut input = Vec::with_capacity(r.w);
    for (y, row) in tmp.chunks_exact_mut(r.w).enumerate() {
        check(stop)?;
        input.clear();
        img.row(r, y, &mut input);
        pass(&input, row, 1);
    }
    let mut data = vec![[0; 4]; tmp.len()];
    for x in 0..r.w {
        check(stop)?;
        pass(&tmp[x..], &mut data[x..], r.w);
    }
    Ok(Patch {
        x: r.x,
        y: r.y,
        width: r.w,
        data,
    })
}
