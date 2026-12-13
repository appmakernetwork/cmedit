//! The integer IDCT, chroma filtering and colour conversion follow
//! Cmedit.Image's idct8 / upH2V2 etc. Use wide intermediate values so that
//! even an extreme coefficient and a 16-bit quantizer cannot overflow.
use super::{Frame, Image, Metadata, Result};
#[inline]
fn idct([x0, x1, x2, x3, x4, x5, x6, x7]: [i64; 8], bias: i64) -> [i64; 8] {
    let rot = (x2 + x6) * 4433;
    let (e2, e3) = (rot - x6 * 15137, rot + x2 * 6270);
    let (e0, e1) = (((x0 + x4) << 13) + bias, ((x0 - x4) << 13) + bias);
    let (a0, a1, a2, a3) = (e0 + e3, e1 + e2, e1 - e2, e0 - e3);
    let (s71, s53, s73, s51) = (x7 + x1, x5 + x3, x7 + x3, x5 + x1);
    let rot = (s73 + s51) * 9633;
    let (m71, m53, m73, m51) = (
        -7373 * s71,
        -20995 * s53,
        rot - s73 * 16069,
        rot - s51 * 3196,
    );
    let (b0, b1, b2, b3) = (
        x7 * 2446 + m71 + m73,
        x5 * 16819 + m53 + m51,
        x3 * 25172 + m53 + m73,
        x1 * 12299 + m71 + m51,
    );
    [
        a0 + b3,
        a1 + b2,
        a2 + b1,
        a3 + b0,
        a3 - b0,
        a2 - b1,
        a1 - b2,
        a0 - b3,
    ]
}

pub(super) fn block(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) {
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
        c.reconstruct(&|| false)?;
    }
    let (w, h) = (frame.width, frame.height);
    let mut raw = Vec::with_capacity(w * h * n);
    for y in 0..h {
        let rows = frame.rows(y);
        for x in 0..w {
            let get = |i: usize| rows[i].sample(x);
            if n == 1 {
                raw.push(get(0) as u8);
                continue;
            }
            let abc = [get(0), get(1), get(2)];
            let samples = if transform {
                let [a, b, c] = abc;
                let v = rgb(a, b, c);
                if n == 4 { v.map(|c| 255 - c) } else { v }
            } else {
                abc
            };
            raw.extend(samples.map(|v| v as u8));
            if n == 4 {
                raw.push(get(3) as u8)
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
    pub fn draw(&mut self, frame: &Frame, y: usize, dst: &mut [[u8; 4]]) {
        let [a, b, c, _] = frame.rows(y);
        let [r, g, buff] = &mut self.lines;
        let luma = a.expanded(r);
        let cb = b.expanded(g);
        let cr = c.expanded(buff);
        for (((pixel, &v), &u), &w) in dst.iter_mut().zip(luma).zip(cb).zip(cr) {
            let [x, y, z] = if self.rgb {
                [v, u, w]
            } else {
                rgb(v as i32, u as i32, w as i32).map(|v| v as u8)
            };
            *pixel = [x, y, z, 255];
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
            image,
        }
    }
    pub fn rgb(&self) -> bool {
        self.is_rgb
    }
    pub fn draw(&mut self, frame: &Frame, from: usize, to: usize) {
        let (w, h) = (self.width, self.height);
        let n = frame.parts.len();
        let adobe = self.meta.adobe;
        for y in from..to.min(h) {
            if n == 3 && self.meta.orientation == 1 {
                self.colour
                    .draw(frame, y, &mut self.image.pixels[y * w..(y + 1) * w]);
                continue;
            }
            let rows = frame.rows(y);
            let pixel = |x: usize| {
                let get = |i: usize| rows[i].sample(x);
                let a = get(0);
                let [r, g, b] = match n {
                    1 => [a; 3],
                    3 if self.is_rgb => [a, get(1), get(2)],
                    3 => rgb(a, get(1), get(2)),
                    _ => {
                        let inks = if adobe.is_some_and(|v| v != 0) {
                            rgb(a, get(1), get(2)).map(|v| 255 - v)
                        } else {
                            [a, get(1), get(2)]
                        };
                        let rem = |v| if adobe.is_some() { v } else { 255 - v };
                        let k = rem(get(3));
                        inks.map(|v| (rem(v) * k + 127) / 255)
                    }
                };
                [r as u8, g as u8, b as u8, 255]
            };
            if self.meta.orientation == 1 {
                for (x, dst) in self.image.pixels[y * w..(y + 1) * w].iter_mut().enumerate() {
                    *dst = pixel(x);
                }
                continue;
            }
            for x in 0..w {
                let (xx, yy) = match self.meta.orientation {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (h - 1 - y, x),
                    7 => (h - 1 - y, w - 1 - x),
                    8 => (y, w - 1 - x),
                    _ => (x, y),
                };
                self.image.pixels[yy * self.image.width + xx] = pixel(x);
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
        c.reconstruct(stop)?;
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
    parallel::run(frame.parts.iter_mut(), true, |c| c.reconstruct(stop))?;
    let mut output = Output::new(&frame, meta);
    let (width, height) = (output.width, output.height);
    let rgb = output.rgb();
    let rows = height.div_ceil(4);
    let groups = output.image.pixels.chunks_mut(width * rows).enumerate();
    parallel::run(groups, true, |(n, band)| {
        let mut writer = Colour::new(width, rgb);
        for (i, line) in band.chunks_exact_mut(width).enumerate() {
            if stop() {
                return Err("Image decoding cancelled");
            }
            writer.draw(&frame, n * rows + i, line);
        }
        Ok(())
    })?;
    Ok(output.image)
}
