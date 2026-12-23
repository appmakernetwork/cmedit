//! The integer IDCT, chroma filtering and colour conversion follow
//! Cmedit.Image's idct8 / upH2V2 etc. Use wide intermediate values so that
//! even an extreme coefficient and a 16-bit quantizer cannot overflow.
use super::{Frame, Image, Metadata, Result};
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod avx2;

// Use the same fixed-point butterfly, constants and order of rounding
// for both a single i64 and a vector of eight i32s.
#[inline(always)]
fn butterfly<T: Copy>(
    [x0, x1, x2, x3, x4, x5, x6, x7]: [T; 8],
    bias: T,
    add: impl Fn(T, T) -> T,
    sub: impl Fn(T, T) -> T,
    mul: impl Fn(T, i32) -> T,
) -> [T; 8] {
    let rot = mul(add(x2, x6), 4433);
    let e2 = sub(rot, mul(x6, 15137));
    let e3 = add(rot, mul(x2, 6270));
    let e0 = add(mul(add(x0, x4), 8192), bias);
    let e1 = add(mul(sub(x0, x4), 8192), bias);
    let (a0, a1, a2, a3) = (add(e0, e3), add(e1, e2), sub(e1, e2), sub(e0, e3));
    let (s71, s53, s73, s51) = (add(x7, x1), add(x5, x3), add(x7, x3), add(x5, x1));
    let rot = mul(add(s73, s51), 9633);
    let m71 = mul(s71, -7373);
    let m53 = mul(s53, -20995);
    let m73 = sub(rot, mul(s73, 16069));
    let m51 = sub(rot, mul(s51, 3196));
    let b0 = add(add(mul(x7, 2446), m71), m73);
    let b1 = add(add(mul(x5, 16819), m53), m51);
    let b2 = add(add(mul(x3, 25172), m53), m73);
    let b3 = add(add(mul(x1, 12299), m71), m51);
    [
        add(a0, b3),
        add(a1, b2),
        add(a2, b1),
        add(a3, b0),
        sub(a3, b0),
        sub(a2, b1),
        sub(a1, b2),
        sub(a0, b3),
    ]
}
#[inline]
fn idct(x: [i64; 8], bias: i64) -> [i64; 8] {
    butterfly(x, bias, |a, b| a + b, |a, b| a - b, |a, k| a * i64::from(k))
}
pub(super) fn block(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) {
    if c[1..] == [0; 63] {
        let v = (((c[0] as i64 * q[0] as i64 + 4) >> 3) + 128).clamp(0, 255) as u8;
        for y in 0..8 {
            out[y * stride..y * stride + 8].fill(v);
        }
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU feature was checked above.
        if unsafe { avx2::block(c, q, out, stride) } {
            return;
        }
    }
    wide(c, q, out, stride);
}
fn wide(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) {
    let mut tmp = [[0i64; 8]; 8];
    for col in 0..8 {
        let x = std::array::from_fn(|y| c[8 * y + col] as i64 * q[8 * y + col] as i64);
        let result = if x[1..] == [0; 7] {
            [x[0] * 4; 8]
        } else {
            idct(x, 1 << 10).map(|a| a >> 11)
        };
        for y in 0..8 {
            tmp[y][col] = result[y]
        }
    }
    for (y, x) in tmp.into_iter().enumerate() {
        let pixels = if x[1..] == [0; 7] {
            [((x[0] + 16 + (128 << 5)) >> 5).clamp(0, 255) as u8; 8]
        } else {
            idct(x, (1 << 17) + (128 << 18)).map(|a| (a >> 18).clamp(0, 255) as u8)
        };
        out[y * stride..y * stride + 8].copy_from_slice(&pixels)
    }
}
fn rgb(y: i32, cb: i32, cr: i32) -> [i32; 3] {
    let (b, r) = (cb - 128, cr - 128);
    [
        y + ((91881 * r + 32768) >> 16),
        y + ((32768 - 22554 * b - 46802 * r) >> 16),
        y + ((116130 * b + 32768) >> 16),
    ]
    .map(|v| v.clamp(0, 255))
}

/// Document streams apply their Decode and colour-space mappings to
/// unconverted samples. The PDF image matrix also owns the orientation.
pub(super) fn samples(
    mut frame: Frame,
    jfif: bool,
    adobe: Option<u8>,
    convert: Option<bool>,
    stop: &dyn Fn() -> bool,
) -> Result<(usize, usize, usize, Vec<u8>)> {
    let n = frame.parts.len();
    let transform = adobe.map_or_else(
        || {
            convert.unwrap_or_else(|| {
                n == 3 && (jfif || !frame.parts.iter().map(|p| p.id).eq(*b"RGB"))
            })
        },
        |v| v != 0,
    );
    frame.prepare(false)?;
    for c in &mut frame.parts {
        c.reconstruct(frame.progressive, stop)?;
    }
    let (w, h) = (frame.width, frame.height);
    // Raw document streams need the original sample count. Write directly
    // into their final storage, without an intermediate RGBA image.
    let mut raw = vec![0; w * h * n];
    let check = |y: usize| {
        if y.is_multiple_of(16) && stop() {
            Err("Image decoding cancelled")
        } else {
            Ok(())
        }
    };
    match n {
        1 => {
            for (y, dst) in raw.chunks_exact_mut(w).enumerate() {
                check(y)?;
                dst.copy_from_slice(frame.gray(y));
            }
        }
        3 => {
            let mut colour = Colour::new(w, !transform);
            for (y, dst) in raw.as_chunks_mut::<3>().0.chunks_exact_mut(w).enumerate() {
                check(y)?;
                colour.draw(&frame, y, dst);
            }
        }
        _ => {
            for (y, dst) in raw.as_chunks_mut::<4>().0.chunks_exact_mut(w).enumerate() {
                check(y)?;
                let [a, b, c, k] = frame.rows(y);
                for (x, px) in dst.iter_mut().enumerate() {
                    let [u, v, w] = [a, b, c].map(|row| row.sample(x));
                    let [r, g, b] = if transform {
                        rgb(u, v, w).map(|c| 255 - c)
                    } else {
                        [u, v, w]
                    };
                    *px = [r as u8, g as u8, b as u8, k.sample(x) as u8];
                }
            }
        }
    }
    Ok((w, h, n, raw))
}

pub(super) struct Colour {
    lines: [Vec<u8>; 3],
    rgb: bool,
}
impl Colour {
    pub fn new(w: usize, rgb: bool) -> Self {
        Self {
            lines: std::array::from_fn(|_| vec![0; w]),
            rgb,
        }
    }
    pub fn draw<const N: usize>(&mut self, frame: &Frame, y: usize, dst: &mut [[u8; N]]) {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        if std::is_x86_feature_detected!("avx2") {
            // SAFETY: only called on CPUs that support the target feature.
            return unsafe { self.draw_avx2(frame, y, dst) };
        }
        self.draw_line(frame, y, dst, |_, _, _, _| 0);
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[target_feature(enable = "avx2")]
    fn draw_avx2<const N: usize>(&mut self, frame: &Frame, y: usize, dst: &mut [[u8; N]]) {
        self.draw_line(frame, y, dst, |y, cb, cr, dst| {
            // Packed RGB samples keep the portable loop.
            if N == 4 {
                avx2::rgba(y, cb, cr, dst.as_flattened_mut().as_chunks_mut().0)
            } else {
                0
            }
        });
    }

    #[inline(always)]
    fn draw_line<const N: usize>(
        &mut self,
        frame: &Frame,
        y: usize,
        dst: &mut [[u8; N]],
        bulk: impl Fn(&[u8], &[u8], &[u8], &mut [[u8; N]]) -> usize,
    ) {
        let [a, b, c, _] = frame.rows(y);
        let [r, g, buff] = &mut self.lines;
        let luma = a.expanded(r);
        let cb = b.expanded(g);
        let cr = c.expanded(buff);
        // A vector path converts a prefix and leaves the odd pixels here.
        let done = if self.rgb { 0 } else { bulk(luma, cb, cr, dst) };
        let (dst, luma, cb, cr) = (&mut dst[done..], &luma[done..], &cb[done..], &cr[done..]);
        for (((pixel, &v), &u), &w) in dst.iter_mut().zip(luma).zip(cb).zip(cr) {
            let [x, y, z] = if self.rgb {
                [v, u, w]
            } else {
                rgb(v as i32, u as i32, w as i32).map(|v| v as u8)
            };
            pixel[..3].copy_from_slice(&[x, y, z]);
            if N == 4 {
                pixel[3] = 255;
            }
        }
    }
}
pub(super) struct Output {
    pub image: Image,
    width: usize,
    height: usize,
    meta: Metadata,
    is_rgb: bool,
    colour: Colour,
    scratch: Vec<[u8; 4]>,
}
impl Output {
    pub fn new(frame: &Frame, meta: Metadata) -> Self {
        let is_rgb = frame.parts.len() == 3
            && !meta.jfif
            && meta
                .adobe
                .map_or_else(|| frame.parts.iter().map(|c| c.id).eq(*b"RGB"), |v| v == 0);
        let (w, h) = (
            frame.width.div_ceil(frame.den),
            frame.height.div_ceil(frame.den),
        );
        let (ow, oh) = if meta.orientation >= 5 {
            (h, w)
        } else {
            (w, h)
        };
        // Checked by Frame::new against the JPEG-specific output budget.
        let image = Image {
            width: ow,
            height: oh,
            kind: "JPEG",
            mode: super::super::Mode::Auto,
            zoom: 0,
            x: 0,
            y: 0,
            pixels: vec![[0; 4]; w * h],
        };
        Self {
            width: w,
            height: h,
            meta,
            is_rgb,
            colour: Colour::new(w, is_rgb),
            scratch: Vec::new(),
            image,
        }
    }
    pub fn rgb(&self) -> bool {
        self.is_rgb
    }
    pub fn draw(&mut self, frame: &Frame, from: usize, to: usize) {
        let (w, h) = (self.width, self.height);
        let adobe = self.meta.adobe;
        let orientation = self.meta.orientation;
        let swapped = orientation >= 5;
        if swapped {
            self.scratch.resize(w, [0; 4]);
        }
        for y in from..to.min(h) {
            // Keep the conversion contiguous even for a rotated image.
            // Only 90-degree turns require a temporary scanline.
            let dy = if matches!(orientation, 3 | 4 | 6 | 7) {
                h - 1 - y
            } else {
                y
            };
            let dst = if swapped {
                &mut self.scratch[..]
            } else {
                &mut self.image.pixels[dy * w..(dy + 1) * w]
            };
            match frame.parts.len() {
                1 => {
                    for (&v, px) in frame.gray(y).iter().zip(dst.iter_mut()) {
                        *px = [v, v, v, 255];
                    }
                }
                3 => self.colour.draw(frame, y, dst),
                _ => {
                    let [a, b, c, k] = frame.rows(y);
                    for (x, px) in dst.iter_mut().enumerate() {
                        let [u, v, w] = [a, b, c].map(|row| row.sample(x));
                        let inks = if adobe.is_some_and(|v| v != 0) {
                            rgb(u, v, w).map(|c| 255 - c)
                        } else {
                            [u, v, w]
                        };
                        let rem = |v| if adobe.is_some() { v } else { 255 - v };
                        let key = rem(k.sample(x));
                        let [r, g, b] = inks.map(|v| ((rem(v) * key + 127) / 255) as u8);
                        *px = [r, g, b, 255];
                    }
                }
            }
            if matches!(orientation, 2 | 3 | 7 | 8) {
                dst.reverse();
            }
            if swapped {
                for (col, &px) in self.image.pixels.chunks_exact_mut(h).zip(&self.scratch) {
                    col[dy] = px;
                }
            }
        }
    }
}
pub(super) fn pixels(mut frame: Frame, meta: Metadata, stop: &dyn Fn() -> bool) -> Result<Image> {
    if let Some(image) = frame.streamed {
        return Ok(image);
    }
    frame.prepare(false)?;
    for c in &mut frame.parts {
        c.reconstruct(frame.progressive, stop)?;
    }
    let mut output = Output::new(&frame, meta);
    for top in (0..output.height).step_by(16) {
        if stop() {
            return Err("Image decoding cancelled");
        }
        output.draw(&frame, top, top + 16);
    }
    Ok(output.image)
}

/// Progressive scans have already filled the coefficient arrays. Rebuild
/// each component independently, release all coefficient storage, and then
/// colour disjoint scanlines directly into the destination.
pub(super) fn display(
    mut frame: Frame,
    meta: Metadata,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Image> {
    use super::super::parallel;
    if frame.streamed.is_some()
        || frame.parts.len() != 3
        || meta.orientation != 1
        || frame.width.div_ceil(frame.den) * frame.height.div_ceil(frame.den) < 256 * 1024
    {
        return pixels(frame, meta, stop);
    }
    frame.prepare(false)?;
    parallel::run(frame.parts.iter_mut(), true, |c| {
        c.reconstruct(frame.progressive, stop)
    })?;
    let mut output = Output::new(&frame, meta);
    let (width, height) = (output.width, output.height);
    let rgb = output.rgb();
    let rows = height.div_ceil(4);
    let groups = output.image.pixels.chunks_mut(width * rows).enumerate();
    parallel::leased(
        groups,
        || Colour::new(width, rgb),
        |(n, band), writer| {
            for (i, line) in band.chunks_exact_mut(width).enumerate() {
                if stop() {
                    return Err("Image decoding cancelled");
                }
                writer.draw(&frame, n * rows + i, line);
            }
            Ok(())
        },
    )?;
    Ok(output.image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_point_bound_includes_both_rounding_biases() {
        // A row of the 1D transform is a linear combination of these
        // basis responses. Bound every possible choice of signs.
        let mut sums = [0i64; 8];
        for i in 0..8 {
            let mut input = [0; 8];
            input[i] = 1;
            for (sum, weight) in sums.iter_mut().zip(idct(input, 0)) {
                *sum += weight.abs();
            }
        }
        let gain = sums.into_iter().max().unwrap();
        assert!(gain <= 62_000);
        let pass1 = 1024 * gain + (1 << 10);
        let pass2 = (pass1 >> 11) * gain + (1 << 17) + (128 << 18);
        assert!(pass1 <= i64::from(i32::MAX));
        // The vector transform stores the first pass in 16-bit lanes.
        assert!(pass1 >> 11 < i64::from(i16::MAX));
        assert!(pass2 <= i64::from(i32::MAX));
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn vector_colour_matches_every_chroma_pair_and_leaves_the_tail() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        // All chroma pairs with luma at both limits and in between.
        for offset in [0u8, 1, 97, 128, 254] {
            for cb in 0..=255u8 {
                let y: Vec<u8> = (0..=255u8)
                    .map(|i| {
                        if offset == 0 {
                            0
                        } else {
                            i.wrapping_mul(offset)
                        }
                    })
                    .collect();
                let cr: Vec<u8> = (0..=255).collect();
                let mut out = [[7; 4]; 256];
                // SAFETY: gated by the same detection as the real decoder.
                let n = unsafe { avx2::rgba(&y, &[cb; 256], &cr, &mut out[..]) };
                assert_eq!(n, 256);
                for i in 0..256 {
                    let [r, g, b] = rgb(y[i] as i32, cb as i32, cr[i] as i32).map(|v| v as u8);
                    assert_eq!(out[i], [r, g, b, 255], "{} {cb} {i}", y[i]);
                }
            }
        }
        let mut out = [[7; 4]; 40];
        // SAFETY: as above. The shortest slice limits the converted prefix.
        let n = unsafe { avx2::rgba(&[9; 39], &[128; 40], &[128; 33], &mut out) };
        assert_eq!(n, 32);
        assert_eq!(out[31], [9, 9, 9, 255]);
        assert_eq!(out[32], [7; 4]);
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn vector_transform_rejects_products_that_wrap_to_small_values() {
        if !std::is_x86_feature_detected!("avx2") {
            return;
        }
        for (value, step) in [(1, 65535), (-1, 65535), (2, 32768), (256, 256), (-4096, 48)] {
            for at in [0, 7, 8, 31, 63] {
                let mut c = [0; 64];
                let mut q = [1; 64];
                (c[at], q[at]) = (value, step);
                c[(at + 1) % 64] = 5;
                let mut out = [3; 64];
                // SAFETY: gated by the same detection as the real decoder.
                assert!(!unsafe { avx2::block(&c, &q, &mut out, 8) });
                assert_eq!(out, [3; 64]);
                let mut expected = [0; 64];
                wide(&c, &q, &mut expected, 8);
                block(&c, &q, &mut out, 8);
                assert_eq!(out, expected);
            }
        }
    }

    #[test]
    fn transform_matches_wide_at_limits_and_respects_row_padding() {
        let mut seed = 773u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as u16
        };
        for n in 0..2048 {
            let mut c = [0; 64];
            let mut q = [1; 64];
            for i in 0..64 {
                match n % 8 {
                    0 if i == 0 => {
                        c[0] = random() as i16;
                        q[0] = random() | 1;
                    }
                    0 => (),
                    1 => c[i] = if random() & 1 == 0 { -1024 } else { 1023 },
                    2 => c[i] = (random() % 2048) as i16 - 1024,
                    3 => {
                        c[i] = random() as i16;
                        q[i] = random() | 1;
                    }
                    4 => {
                        c[i] = (random() % 15) as i16 - 7;
                        q[i] = random() % 128 + 1;
                    }
                    5 => {
                        c[i] = (random() % 255) as i16 - 127;
                        if i == (n / 8) % 64 {
                            c[i] = 1024;
                        }
                    }
                    6 => {
                        c[i] = (random() % 255) as i16 - 127;
                        if i == (n / 8) % 64 {
                            c[i] = -1025;
                        }
                    }
                    _ => {
                        if i == (n / 8) % 64 {
                            c[i] = i16::MIN;
                            q[i] = u16::MAX;
                        }
                    }
                }
            }
            let stride = 8 + n % 11;
            let mut expected = [0x81; 152];
            let mut actual = expected;
            wide(&c, &q, &mut expected[1..], stride);
            block(&c, &q, &mut actual[1..], stride);
            assert_eq!(actual, expected, "block {n}");
            #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
            if std::is_x86_feature_detected!("avx2") {
                let mut packed = [0x81; 152];
                let fits = c
                    .iter()
                    .zip(q)
                    .all(|(&v, q)| (-1024..1024).contains(&(i32::from(v) * i32::from(q))));
                // SAFETY: gated by the same detection as the real decoder.
                let used = unsafe { avx2::block(&c, &q, &mut packed[1..], stride) };
                assert_eq!(used, fits);
                if fits {
                    assert_eq!(packed, expected);
                } else {
                    assert_eq!(packed, [0x81; 152]);
                }
            }
        }
    }
}
