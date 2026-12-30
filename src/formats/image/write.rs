//! PNG and JPEG export in bounded chunks. The caller owns the commit point.
use super::{Image, jpeg, png};
use crate::formats::{
    deflate,
    inflate::{adler32, crc_update},
};
use std::{
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    Png,
    Jpeg,
}
impl Encoding {
    pub fn for_name(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "jpg" | "jpeg" | "jpe" => Some(Self::Jpeg),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
        }
    }
    pub fn write(
        self,
        img: &Image,
        output: &mut impl Write,
        stop: impl Fn() -> bool,
    ) -> io::Result<()> {
        if !img.valid_raster() {
            return Err(io::Error::other("Invalid image dimensions"));
        }
        match self {
            Self::Png => write_png(img, output, stop),
            Self::Jpeg => jpeg::write(img, output, stop),
        }
    }
}
fn chunk(out: &mut impl Write, tag: &[u8; 4], data: &[u8]) -> io::Result<()> {
    out.write_all(&(data.len() as u32).to_be_bytes())?;
    let crc = !crc_update(crc_update(!0, tag), data);
    out.write_all(tag)?;
    out.write_all(data)?;
    out.write_all(&crc.to_be_bytes())
}
fn write_png(img: &Image, out: &mut impl Write, stop: impl Fn() -> bool) -> io::Result<()> {
    // IHDR fixes the channel count for the entire stream. Scan in bounded
    // chunks before writing anything, keeping cancellation responsive.
    let mut opaque = true;
    for pixels in img.pixels.chunks(16_384) {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        // Reduce groups of alphas before branching. Stop at the
        // first nonopaque group, without missing the final partial one.
        let (groups, tail) = pixels.as_chunks::<8>();
        if groups
            .iter()
            .any(|g| g.iter().fold(255, |a, p| a & p[3]) != 255)
            || tail.iter().any(|p| p[3] != 255)
        {
            opaque = false;
            break;
        }
    }
    out.write_all(png::MAGIC)?;
    let mut header = [0; 13];
    header[..4].copy_from_slice(&(img.width as u32).to_be_bytes());
    header[4..8].copy_from_slice(&(img.height as u32).to_be_bytes());
    header[8] = 8;
    header[9] = if opaque { 2 } else { 6 };
    chunk(out, b"IHDR", &header)?;
    // Keep the same IDAT boundaries as the streaming encoder. Each
    // batch starts on a scanline and uses an independent DEFLATE history.
    let stride = 1 + img.width * if opaque { 3 } else { 4 };
    let rows = 65536usize.div_ceil(stride);
    let count = img.height.div_ceil(rows);
    let mut adler = 1;
    super::parallel::ordered(
        count,
        count >= 8,
        |i, batch: &mut Band| {
            let start = i * rows;
            let end = img.height.min(start + rows);
            batch.filter(img, opaque, start, end, stride);
            batch
                .blocks
                .encode::<true>(&batch.raw, i == 0, &mut batch.bytes);
        },
        |batch| {
            if stop() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            adler = adler32(adler, &batch.raw);
            chunk(out, b"IDAT", &batch.bytes)
        },
    )?;
    chunk(out, b"IDAT", &deflate::footer(adler))?;
    chunk(out, b"IEND", &[])
}

#[derive(Default)]
struct Band {
    raw: Vec<u8>,
    bytes: Vec<u8>,
    blocks: deflate::Blocks,
}
impl Band {
    fn filter(&mut self, img: &Image, opaque: bool, start: usize, end: usize, stride: usize) {
        self.raw.resize((end - start) * stride, 0);
        let w = img.width;
        for (y, filtered) in (start..end).zip(self.raw.chunks_exact_mut(stride)) {
            let row = &img.pixels[y * w..(y + 1) * w];
            if y > 0 && row == &img.pixels[(y - 1) * w..y * w] {
                filtered[0] = 2;
                filtered[1..].fill(0);
            } else if opaque {
                filtered[0] = 1;
                rgb_sub(row, &mut filtered[1..]);
            } else {
                filtered[0] = 1;
                let bytes = row.as_flattened();
                filtered[1..5].copy_from_slice(&bytes[..4]);
                for ((dst, &v), &left) in filtered[5..].iter_mut().zip(&bytes[4..]).zip(bytes) {
                    *dst = v.wrapping_sub(left);
                }
            }
        }
    }
}

fn rgb_sub(row: &[[u8; 4]], output: &mut [u8]) {
    debug_assert_eq!(row.len() * 3, output.len());
    #[cfg(target_arch = "x86_64")]
    let i = if row.len() >= 16 && std::is_x86_feature_detected!("ssse3") {
        // SAFETY: feature checked here. The vector loop processes only
        // complete input and output blocks, including on short rows.
        unsafe { rgb_blocks(row, output) }
    } else {
        0
    };
    #[cfg(not(target_arch = "x86_64"))]
    let i = 0;
    let mut left = if i == 0 { [0; 4] } else { row[i - 1] };
    for (p, triplet) in row[i..].iter().zip(output[i * 3..].as_chunks_mut::<3>().0) {
        *triplet = [
            p[0].wrapping_sub(left[0]),
            p[1].wrapping_sub(left[1]),
            p[2].wrapping_sub(left[2]),
        ];
        left = *p;
    }
}

// Subtract the previous RGBA pixel in each lane *before* discarding
// alpha. Pack four twelve-byte pieces into exactly three registers.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn rgb_blocks(row: &[[u8; 4]], output: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    let rgb = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    let mut last = _mm_setzero_si128();
    let blocks = row.as_chunks::<16>().0;
    for (input, out) in blocks.iter().zip(output.as_chunks_mut::<48>().0) {
        // SAFETY: 16 RGBA pixels cover all 64 bytes, without padding.
        let [a, b, c, d] = unsafe { std::mem::transmute::<[[u8; 4]; 16], [__m128i; 4]>(*input) };
        let diff = |x, prev| _mm_shuffle_epi8(_mm_sub_epi8(x, _mm_alignr_epi8::<12>(x, prev)), rgb);
        let v = [
            _mm_or_si128(diff(a, last), _mm_slli_si128::<12>(diff(b, a))),
            _mm_or_si128(
                _mm_srli_si128::<4>(diff(b, a)),
                _mm_slli_si128::<8>(diff(c, b)),
            ),
            _mm_or_si128(
                _mm_srli_si128::<8>(diff(c, b)),
                _mm_slli_si128::<4>(diff(d, c)),
            ),
        ];
        // SAFETY: three registers supply exactly 48 valid bytes.
        *out = unsafe { std::mem::transmute::<[__m128i; 3], [u8; 48]>(v) };
        last = d;
    }
    blocks.len() * 16
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sub_filter_removes_alpha_after_computing_each_pixel_difference() {
        let row: Vec<_> = (0..600)
            .map(|i| {
                [
                    (i * 53) as u8,
                    (i ^ 179) as u8,
                    (i * i) as u8,
                    (i * 11) as u8,
                ]
            })
            .collect();
        for offset in 0..4 {
            for w in (1..70).chain([255, 256, 257, 531]) {
                let input = &row[offset..offset + w];
                let mut out = vec![99; 3 * w + 2];
                rgb_sub(input, &mut out[1..=3 * w]);
                let mut prev = [0; 4];
                for (pixel, bytes) in input.iter().zip(out[1..].as_chunks::<3>().0) {
                    for c in 0..3 {
                        assert_eq!(bytes[c], pixel[c].wrapping_sub(prev[c]));
                    }
                    prev = *pixel;
                }
                assert_eq!((out[0], out[3 * w + 1]), (99, 99));
            }
        }
    }

    #[test]
    fn parallel_exports_keep_byte_order_and_cancel_between_batches() {
        use super::super::parallel::OVERRIDE;
        let mut img = Image::new(531, 507, "fixture").unwrap();
        for (i, p) in img.pixels.iter_mut().enumerate() {
            let (x, y) = (i % 531, i / 531);
            *p = [x as u8, (y / 5) as u8, (x * y) as u8, 255];
        }
        for enc in [Encoding::Png, Encoding::Jpeg] {
            for alpha in [255, 117] {
                img.pixels[0][3] = alpha;
                let mut serial = vec![];
                OVERRIDE.set(Some(1));
                enc.write(&img, &mut serial, || false).unwrap();
                OVERRIDE.set(Some(4));
                let mut parallel = vec![];
                enc.write(&img, &mut parallel, || false).unwrap();
                assert_eq!(serial, parallel);
                if enc == Encoding::Png {
                    assert_eq!(super::super::read(&parallel).unwrap().pixels, img.pixels);
                }
                let calls = std::cell::Cell::new(0);
                let mut cancelled = vec![];
                let err = enc
                    .write(&img, &mut cancelled, || calls.replace(calls.get() + 1) == 3)
                    .unwrap_err();
                assert_eq!(err.kind(), io::ErrorKind::Interrupted);
                assert!(cancelled.len() < serial.len());
                OVERRIDE.set(None);
            }
        }
    }

    #[test]
    fn png_checks_the_last_pixel_and_preserves_repeated_rows() {
        let mut img = Image::new(257, 256, "fixture").unwrap();
        for row in img.pixels.chunks_exact_mut(img.width) {
            for (x, px) in row.iter_mut().enumerate() {
                *px = [x as u8, 255 - x as u8, 47, 255];
            }
        }
        for (alpha, expected) in [(255, 2), (254, 6), (0, 6)] {
            img.pixels.last_mut().unwrap()[3] = alpha;
            let mut out = Vec::new();
            Encoding::Png.write(&img, &mut out, || false).unwrap();
            assert_eq!(out[25], expected);
            assert_eq!(super::super::read(&out).unwrap().pixels, img.pixels);
        }
        let mut out = Vec::new();
        let calls = std::cell::Cell::new(0);
        let err = Encoding::Png
            .write(&img, &mut out, || calls.replace(1) == 1)
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(out.is_empty());
    }
    #[test]
    fn rgba_round_trips_and_jpeg_is_upright_444() {
        for (w, h) in [(1, 1), (7, 31), (231, 104), (512, 221)] {
            let mut img = Image::new(w, h, "fixture").unwrap();
            for y in 0..h {
                for x in 0..w {
                    img.pixels[y * w + x] = [
                        (x * 255 / w) as u8,
                        (y * 255 / h) as u8,
                        85,
                        if x > 10 { 255 } else { 0 },
                    ]
                }
            }
            for enc in [Encoding::Png, Encoding::Jpeg] {
                let mut bytes = vec![];
                enc.write(&img, &mut bytes, || false).unwrap();
                let loaded = super::super::read(&bytes).unwrap();
                assert_eq!((loaded.width, loaded.height), (w, h));
                if enc == Encoding::Png {
                    assert_eq!(img.pixels, loaded.pixels)
                } else {
                    let total: usize = img
                        .pixels
                        .iter()
                        .zip(&loaded.pixels)
                        .map(|(a, b)| {
                            let expected = if a[3] == 0 { [255; 4] } else { *a };
                            expected
                                .iter()
                                .zip(b)
                                .map(|(c, d)| c.abs_diff(*d) as usize)
                                .sum::<usize>()
                        })
                        .sum();
                    assert!(total < w * h * 10, "JPEG colour error {total}")
                }
            }
        }
    }
}
