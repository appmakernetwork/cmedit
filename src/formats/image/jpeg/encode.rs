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
    acc: u32,
    n: usize,
    bytes: Vec<u8>,
}
impl Writer {
    fn emit(&mut self, (bits, n): (u16, u8)) {
        self.acc = self.acc << n | u32::from(bits);
        self.n += n as usize;
        while self.n >= 8 {
            self.n -= 8;
            let b = (self.acc >> self.n) as u8;
            self.bytes.push(b);
            if b == 255 {
                self.bytes.push(0)
            }
        }
    }
    fn value(&mut self, table: &Codes, run: usize, v: i32) {
        let n = 32 - v.unsigned_abs().leading_zeros();
        self.emit(table[run * 16 + n as usize]);
        if n != 0 {
            let bits = if v < 0 { v + (1 << n) - 1 } else { v };
            self.emit((bits as u16, n as u8))
        }
    }
    fn block(&mut self, values: &[i32; 64], last: &mut i32, dc: &Codes, ac: &Codes) {
        self.value(dc, 0, values[0] - *last);
        *last = values[0];
        let mut zeros = 0;
        for &i in &ZZ[1..] {
            let x = values[i];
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
fn fdct(source: &Matrix, basis: &Matrix, q: &[u8; 64]) -> [i32; 64] {
    let mut horiz = [[0.; 8]; 8];
    for (v, b) in basis.iter().enumerate() {
        for (y, row) in source.iter().enumerate() {
            horiz[v][y] = row.iter().zip(b).map(|(x, k)| x * k).sum()
        }
    }
    let mut result = [0; 64];
    for (y, b) in basis.iter().enumerate() {
        for (x, col) in horiz.iter().enumerate() {
            let n = y * 8 + x;
            let value = col.iter().zip(b).map(|(x, k)| x * k).sum::<f64>() / q[n] as f64;
            result[n] = (value.round() as i32).clamp(-1023, 1023)
        }
    }
    result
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
    let basis: Matrix = std::array::from_fn(|v| {
        std::array::from_fn(|x| {
            if v == 0 {
                0.5 / std::f64::consts::SQRT_2
            } else {
                0.5 * ((2 * x + 1) as f64 * v as f64 * PI / 16.).cos()
            }
        })
    });
    let mut dc = [0; 3];
    for top in (0..img.height).step_by(8) {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        for left in (0..img.width).step_by(8) {
            let mut planes = [[[0.; 8]; 8]; 3];
            let [luma, cb, cr] = &mut planes;
            for (y, ((ys, us), vs)) in luma.iter_mut().zip(cb).zip(cr).enumerate() {
                let first = (top + y).min(img.height - 1) * img.width;
                for (x, ((yp, up), vp)) in ys.iter_mut().zip(us).zip(vs).enumerate() {
                    let [r, g, b, a] = img.pixels[first + (left + x).min(img.width - 1)];
                    let [r, g, b] =
                        [r, g, b].map(|c| 255. - ((255 - c) as f64 * a as f64 / 255.).round());
                    *yp = 0.299 * r + 0.587 * g + 0.114 * b - 128.;
                    *up = -0.168736 * r - 0.331264 * g + 0.5 * b;
                    *vp = 0.5 * r - 0.418688 * g - 0.081312 * b;
                }
            }
            for k in 0..3 {
                let index = k.min(1);
                let values = fdct(&planes[k], &basis, &quant[index]);
                bits.block(&values, &mut dc[k], &codes[index].0, &codes[index].1)
            }
            if bits.bytes.len() > 60 * 1024 {
                out.write_all(&bits.bytes)?;
                bits.bytes.clear()
            }
        }
    }
    if bits.n > 0 {
        let pad = 8 - bits.n;
        bits.emit(((1 << pad) - 1, pad as u8))
    }
    out.write_all(&bits.bytes)?;
    out.write_all(&[255, 217])
}
