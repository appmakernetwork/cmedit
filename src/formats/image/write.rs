//! PNG and JPEG export in bounded chunks. The caller owns the commit point.
use super::{Image, jpeg, png};
use crate::formats::{deflate::Zlib, inflate::crc32};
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
    let mut bytes = Vec::with_capacity(data.len() + 4);
    bytes.extend_from_slice(tag);
    bytes.extend_from_slice(data);
    out.write_all(&bytes)?;
    out.write_all(&crc32(&bytes).to_be_bytes())
}
fn write_png(img: &Image, out: &mut impl Write, stop: impl Fn() -> bool) -> io::Result<()> {
    // IHDR fixes the channel count for the entire stream. Scan in bounded
    // chunks before writing anything, keeping cancellation responsive.
    let mut opaque = true;
    for pixels in img.pixels.chunks(16_384) {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if pixels.iter().any(|p| p[3] != 255) {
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
    let mut z = Zlib::default();
    let mut pending = Vec::with_capacity(65536);
    let bytes = img.pixels.as_flattened();
    let mut previous = &[][..];
    for row in bytes.chunks_exact(4 * img.width) {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if previous == row {
            pending.push(2);
            let stride = if opaque { 3 } else { 4 };
            pending.resize(pending.len() + img.width * stride, 0);
        } else if opaque {
            // Sub works on adjacent RGB triples. Skip alpha directly from
            // the source instead of allocating another raster.
            pending.push(1);
            pending.reserve(3 * img.width);
            let mut left = [0; 3];
            for pixel in row.as_chunks::<4>().0 {
                let rgb = [pixel[0], pixel[1], pixel[2]];
                pending.extend_from_slice(&[
                    rgb[0].wrapping_sub(left[0]),
                    rgb[1].wrapping_sub(left[1]),
                    rgb[2].wrapping_sub(left[2]),
                ]);
                left = rgb;
            }
        } else {
            pending.push(1);
            pending.extend_from_slice(&row[..4]);
            pending.extend(row[4..].iter().zip(row).map(|(&a, &b)| a.wrapping_sub(b)))
        }
        previous = row;
        if pending.len() >= 65536 {
            chunk(out, b"IDAT", &z.feed(&pending))?;
            pending.clear()
        }
    }
    if !pending.is_empty() {
        chunk(out, b"IDAT", &z.feed(&pending))?
    }
    chunk(out, b"IDAT", &z.finish())?;
    chunk(out, b"IEND", &[])
}

#[cfg(test)]
mod tests {
    use super::*;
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
