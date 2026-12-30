//! Baseline 4:4:4 JFIF at the reference editor's quality 90. Quantize each
//! block in natural order, then code DC differences and zig-zag AC runs.
//! Alpha is composited over white. The input raster is already upright.
use super::{Image, ZZ, tables::*};
use std::{
    f64::consts::PI,
    io::{self, Write},
};

type Codes = [(u16, u8); 256];
fn huffman(out: &mut impl Write, id: u8, counts: &[u8; 16], values: &[u8]) -> io::Result<Codes> {
    out.write_all(&[255, 196, 0, (19 + values.len()) as u8, id])?;
    out.write_all(counts)?;
    out.write_all(values)?;
    let mut table = [(0, 0); 256];
    let (mut code, mut i) = (0u16, 0);
    for (len, &n) in counts.iter().enumerate() {
        code <<= 1;
        for _ in 0..n {
            table[values[i] as usize] = (code, len as u8 + 1);
            code = code.wrapping_add(1);
            i += 1
        }
    }
    Ok(table)
}
struct Writer {
    acc: u64,
    n: u32,
    bytes: Vec<u8>,
}
impl Writer {
    fn stuff(&mut self, b: u8) {
        self.bytes.push(b);
        if b == 255 {
            self.bytes.push(0);
        }
    }
    // A Huffman code and amplitude together take at most 27 bits.
    // Keep up to 31 pending bits, stuffing marker bytes a word at a time.
    #[inline]
    fn append(&mut self, bits: u32, n: u32) {
        self.acc = (self.acc << n) | u64::from(bits);
        self.n += n;
        if self.n >= 32 {
            self.n -= 32;
            let word = ((self.acc >> self.n) as u32).to_be_bytes();
            if word.contains(&255) {
                for b in word {
                    self.stuff(b);
                }
            } else {
                self.bytes.extend_from_slice(&word);
            }
        }
    }
    fn finish(&mut self) {
        let pad = (8 - self.n % 8) % 8;
        self.append((1 << pad) - 1, pad);
        while self.n > 0 {
            self.n -= 8;
            self.stuff((self.acc >> self.n) as u8);
        }
    }
    #[inline]
    fn emit(&mut self, (code, n): (u16, u8)) {
        self.append(u32::from(code), u32::from(n))
    }
    #[inline]
    fn value(&mut self, table: &Codes, run: usize, v: i32) {
        let n = 32 - v.unsigned_abs().leading_zeros();
        let (code, len) = table[run * 16 + n as usize];
        let amplitude = if v < 0 { v + (1 << n) - 1 } else { v };
        self.append(
            (u32::from(code) << n) | amplitude as u32,
            u32::from(len) + n,
        );
    }
    fn block(&mut self, values: &[i16; 64], last: &mut i32, dc: &Codes, ac: &Codes) {
        self.value(dc, 0, i32::from(values[0]) - *last);
        *last = i32::from(values[0]);
        let mut zeros = 0;
        for &i in &ZZ[1..] {
            let x = i32::from(values[i]);
            if x == 0 {
                zeros += 1;
                continue;
            }
            while zeros >= 16 {
                self.emit(ac[0xf0]);
                zeros -= 16
            }
            self.value(ac, zeros, x);
            zeros = 0
        }
        if zeros != 0 {
            self.emit(ac[0])
        }
    }
}
type Matrix = [[f64; 8]; 8];
#[inline]
fn flatten(c: u8, alpha: u8) -> f64 {
    // Division by the odd 255 never produces an exact half-integer.
    f64::from(255 - ((255 - u16::from(c)) * u16::from(alpha) + 127) / 255)
}

#[inline]
fn quantize(value: f64) -> i16 {
    // A half-unit bias rounds ties away from zero. Use its predecessor
    // so the value just below 0.5 cannot round up to 1 during addition.
    // At exact ties the addition still rounds to the adjacent integer.
    ((value + 0.5f64.next_down().copysign(value)) as i32).clamp(-1023, 1023) as i16
}
fn fdct(source: &Matrix, basis: &Matrix, q: &[u8; 64]) -> [i16; 64] {
    // Accumulate eight independent output columns at a time. Both
    // passes still sum each dot product in the original order.
    let mut horiz = [[0.; 8]; 8];
    for (dst, row) in horiz.iter_mut().zip(source) {
        for (&sample, coeffs) in row.iter().zip(basis) {
            for (d, &k) in dst.iter_mut().zip(coeffs) {
                *d += sample * k;
            }
        }
    }
    let mut result = [0; 64];
    for (y, row) in result.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let mut dots = [0.; 8];
        for (samples, coeffs) in horiz.iter().zip(basis) {
            for (d, &v) in dots.iter_mut().zip(samples) {
                *d += v * coeffs[y];
            }
        }
        for x in 0..8 {
            let value = dots[x] / q[y * 8 + x] as f64;
            row[x] = quantize(value);
        }
    }
    result
}
fn basis() -> Matrix {
    std::array::from_fn(|x| {
        std::array::from_fn(|v| {
            if v == 0 {
                0.5 / std::f64::consts::SQRT_2
            } else {
                0.5 * ((2 * x + 1) as f64 * v as f64 * PI / 16.).cos()
            }
        })
    })
}
pub(crate) const DEFAULT_QUALITY: i32 = 90;
pub fn write(img: &Image, out: &mut impl Write, stop: impl Fn() -> bool) -> io::Result<()> {
    write_quality(img, out, stop, DEFAULT_QUALITY)
}

pub(crate) fn write_quality(
    img: &Image,
    out: &mut impl Write,
    stop: impl Fn() -> bool,
    quality: i32,
) -> io::Result<()> {
    let w = u16::try_from(img.width).map_err(|_| io::Error::other("JPEG width exceeds 65535"))?;
    let h = u16::try_from(img.height).map_err(|_| io::Error::other("JPEG height exceeds 65535"))?;
    if stop() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    out.write_all(b"\xff\xd8\xff\xe0\x00\x10JFIF\0\x01\x01\0\x00\x01\x00\x01\x00\x00")?;
    // IJG quality scaling. At the editor default this is the original 20%.
    let q = quality.clamp(1, 100);
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    let quant = [STD_LUMA_QUANT, STD_CHROMA_QUANT]
        .map(|q| q.map(|v| ((i32::from(v) * scale + 50) / 100).clamp(1, 255) as u8));
    for (n, q) in quant.iter().enumerate() {
        out.write_all(&[255, 219, 0, 67, n as u8])?;
        out.write_all(&ZZ.map(|i| q[i]))?
    }
    out.write_all(&[255, 192, 0, 17, 8])?;
    out.write_all(&h.to_be_bytes())?;
    out.write_all(&w.to_be_bytes())?;
    out.write_all(&[3, 1, 17, 0, 2, 17, 1, 3, 17, 1])?;
    let codes = [
        (
            huffman(out, 0, &DC_LUMA_BITS, &DC_LUMA_VALS)?,
            huffman(out, 16, &AC_LUMA_BITS, &AC_LUMA_VALS)?,
        ),
        (
            huffman(out, 1, &DC_CHROMA_BITS, &DC_CHROMA_VALS)?,
            huffman(out, 17, &AC_CHROMA_BITS, &AC_CHROMA_VALS)?,
        ),
    ];
    out.write_all(&[255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0])?;
    let mut bits = Writer {
        acc: 0,
        n: 0,
        bytes: Vec::with_capacity(65536),
    };
    let basis = basis();
    let mut dc = [0; 3];
    let cols = img.width.div_ceil(8);
    let count = cols * img.height.div_ceil(8);
    const BATCH: usize = 128;
    super::super::parallel::ordered(
        count.div_ceil(BATCH),
        img.pixels.len() >= 256 * 1024,
        |i, batch: &mut Vec<Unit>| {
            let first = i * BATCH;
            batch.clear();
            batch.extend(
                (first..count.min(first + BATCH))
                    .map(|n| transform(img, n % cols * 8, n / cols * 8, &basis, &quant)),
            );
        },
        |batch| {
            if stop() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            for planes in batch {
                for (k, values) in planes.iter().enumerate() {
                    let (d, a) = &codes[k.min(1)];
                    bits.block(values, &mut dc[k], d, a);
                }
                if bits.bytes.len() > 60 * 1024 {
                    out.write_all(&bits.bytes)?;
                    bits.bytes.clear();
                }
            }
            Ok(())
        },
    )?;
    bits.finish();
    out.write_all(&bits.bytes)?;
    out.write_all(&[255, 217])
}

#[inline]
fn convert([r, g, b, a]: [u8; 4]) -> [f64; 3] {
    let [r, g, b] = [r, g, b].map(|c| flatten(c, a));
    [
        0.299 * r + 0.587 * g + 0.114 * b - 128.,
        -0.168736 * r - 0.331264 * g + 0.5 * b,
        0.5 * r - 0.418688 * g - 0.081312 * b,
    ]
}

type Unit = [[i16; 64]; 3];
fn transform(img: &Image, left: usize, top: usize, basis: &Matrix, quant: &[[u8; 64]; 2]) -> Unit {
    let first = img.pixels[top * img.width + left];
    let right = (left + 8).min(img.width);
    let solid = (top..(top + 8).min(img.height)).all(|row| {
        let i = row * img.width;
        img.pixels[i + left..i + right].iter().all(|&v| v == first)
    });
    if solid {
        // A constant block has no AC energy. Preserve the summation
        // order of both DC passes, including for a replicated edge.
        let dc = |value: f64| (0..8).fold(0., |sum, _| sum + value * basis[0][0]);
        let mut result = [[0; 64]; 3];
        for (k, v) in convert(first).into_iter().enumerate() {
            result[k][0] = quantize(dc(dc(v)) / f64::from(quant[k.min(1)][0]));
        }
        return result;
    }
    let mut planes = [[[0.; 8]; 8]; 3];
    let [luma, cb, cr] = &mut planes;
    for (y, ((ys, us), vs)) in luma
        .iter_mut()
        .zip(cb.iter_mut())
        .zip(cr.iter_mut())
        .enumerate()
    {
        let first = (top + y).min(img.height - 1) * img.width;
        for (x, ((yp, up), vp)) in ys.iter_mut().zip(us).zip(vs).enumerate() {
            [*yp, *up, *vp] = convert(img.pixels[first + (left + x).min(img.width - 1)]);
        }
    }
    [
        fdct(luma, basis, &quant[0]),
        fdct(cb, basis, &quant[1]),
        fdct(cr, basis, &quant[1]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compositing_and_quantization_match_the_reference_rounding() {
        for c in 0..=255u8 {
            for alpha in 0..=255u8 {
                assert_eq!(
                    flatten(c, alpha),
                    255. - (f64::from(255 - c) * f64::from(alpha) / 255.).round()
                );
            }
        }
        for n in -2048..=2048 {
            let half = f64::from(n) + 0.5;
            for v in [half.next_down(), half, half.next_up(), f64::from(n)] {
                assert_eq!(
                    quantize(v),
                    (v.round() as i32).clamp(-1023, 1023) as i16,
                    "{v}"
                );
            }
        }
    }

    #[test]
    fn grouped_dct_preserves_the_order_of_each_dot_product() {
        let basis = basis();
        for seed in 0..32 {
            let src: Matrix = std::array::from_fn(|y| {
                std::array::from_fn(|x| {
                    if seed < 8 {
                        f64::from(seed) - 4.5
                    } else {
                        ((y * 53 + x * 39 + seed as usize * 17) % 257) as f64 - 128.
                    }
                })
            });
            for q in [[1; 64], STD_LUMA_QUANT, STD_CHROMA_QUANT] {
                let got = fdct(&src, &basis, &q);
                for (i, &val) in got.iter().enumerate() {
                    let dot = src
                        .iter()
                        .enumerate()
                        .map(|(y, row)| {
                            row.iter()
                                .enumerate()
                                .map(|(x, v)| v * basis[x][i % 8])
                                .sum::<f64>()
                                * basis[y][i / 8]
                        })
                        .sum::<f64>();
                    assert_eq!(
                        val,
                        ((dot / f64::from(q[i])).round() as i32).clamp(-1023, 1023) as i16
                    );
                }
            }
        }
    }

    #[test]
    fn word_writes_stuff_markers_and_pad_the_last_byte_with_ones() {
        for tail in 0..32 {
            let mut writer = Writer {
                bytes: vec![],
                acc: 0,
                n: 0,
            };
            let mut raw = Vec::new();
            for n in (1..=27).chain(0..=tail).filter(|&n| n <= 27) {
                let bits = (0x03ff_01ffu32.rotate_left(n)) & ((1 << n) - 1);
                writer.append(bits, n);
                raw.extend((0..n).rev().map(|k| ((bits >> k) & 1) as u8));
            }
            writer.finish();
            raw.resize(raw.len().next_multiple_of(8), 1);
            let mut expected = Vec::new();
            for byte in raw.as_chunks::<8>().0 {
                let v = byte.iter().fold(0u8, |a, b| a * 2 + b);
                expected.push(v);
                if v == 255 {
                    expected.push(0);
                }
            }
            assert_eq!(writer.bytes, expected);
        }
    }
}
