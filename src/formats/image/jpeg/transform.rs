//! The integer IDCT, chroma filtering and colour conversion follow
//! Cmedit.Image's idct8 / upH2V2 etc. Use wide intermediate values so that
//! even an extreme coefficient and a 16-bit quantizer cannot overflow.
use super::{Component, Frame, Image, Result};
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

fn block(c: &[i16; 64], q: &[u16; 64], out: &mut [u8], stride: usize) {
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
impl Component {
    pub(super) fn reconstruct(&mut self) -> Result<()> {
        let q = self
            .quant
            .as_ref()
            .ok_or("Missing JPEG quantization table")?;
        let stride = 8 * self.cols;
        self.samples = vec![0; self.blocks.len() * 64];
        for (i, c) in self.blocks.iter().enumerate() {
            let offset = (i / self.cols) * 8 * stride + i % self.cols * 8;
            block(c, q, &mut self.samples[offset..], stride);
        }
        self.blocks = vec![];
        Ok(())
    }
    fn sample(&self, x: usize, y: usize, mh: usize, mv: usize) -> i32 {
        let u = x * self.h / mh;
        let v = y * self.v / mv;
        let get = |s: usize, t: usize| self.samples[t * self.cols * 8 + s] as i32;
        let neighbour = |p: usize, i: usize, n: usize| {
            if p.is_multiple_of(2) {
                i.saturating_sub(1)
            } else {
                (i + 1).min(n - 1)
            }
        };
        let c = get(u, v);
        if self.h * 2 == mh && self.width > 2 {
            let a = neighbour(x, u, self.width);
            if self.v * 2 == mv {
                let b = neighbour(y, v, self.height);
                (9 * c + 3 * get(u, b) + 3 * get(a, v) + get(a, b) + 8 - (x & 1) as i32) >> 4
            } else if self.v == mv {
                (3 * c + get(a, v) + 1 + (x & 1) as i32) >> 2
            } else {
                c
            }
        } else if self.h == mh && self.v * 2 == mv {
            (3 * c + get(u, neighbour(y, v, self.height)) + 1 + (y & 1) as i32) >> 2
        } else {
            c
        }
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
    for c in &mut frame.parts {
        c.reconstruct()?;
    }
    let (w, h) = (frame.width, frame.height);
    let mut raw = Vec::with_capacity(w * h * n);
    for y in 0..h {
        for x in 0..w {
            let get = |i: usize| frame.parts[i].sample(x, y, frame.h, frame.v);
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

pub(super) fn pixels(
    mut frame: Frame,
    jfif: bool,
    adobe: Option<u8>,
    orientation: u8,
) -> Result<Image> {
    let n = frame.parts.len();
    let is_rgb = n == 3
        && !jfif
        && adobe.map_or_else(|| frame.parts.iter().map(|p| p.id).eq(*b"RGB"), |v| v == 0);
    for c in &mut frame.parts {
        c.reconstruct()?;
    }
    let (w, h) = (frame.width, frame.height);
    let (ow, oh) = if orientation >= 5 { (h, w) } else { (w, h) };
    let mut img = Image::new(ow, oh, "JPEG")?;
    for y in 0..h {
        for x in 0..w {
            let get = |i: usize| frame.parts[i].sample(x, y, frame.h, frame.v);
            let a = get(0);
            let [r, g, b] = match n {
                1 => [a; 3],
                3 if is_rgb => [a, get(1), get(2)],
                3 => rgb(a, get(1), get(2)),
                _ => {
                    let inks = if adobe == Some(2) {
                        rgb(a, get(1), get(2)).map(|v| 255 - v)
                    } else {
                        [a, get(1), get(2)]
                    };
                    let rem = |v| if adobe.is_some() { v } else { 255 - v };
                    let k = rem(get(3));
                    inks.map(|v| (rem(v) * k + 127) / 255)
                }
            };
            let (xx, yy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                8 => (y, w - 1 - x),
                _ => (x, y),
            };
            img.pixels[yy * ow + xx] = [r as u8, g as u8, b as u8, 255];
        }
    }
    Ok(img)
}
