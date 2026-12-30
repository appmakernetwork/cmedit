//! Uncompressed BMP and Netpbm rows. The editor feeds whole scanlines
//! from a bounded scratch buffer. Embedded images use the same conversions
//! directly on the input slice.
use super::{Image, Pixel, Result, area};

// File header, BITMAPV5HEADER and all 256 RGBQUAD palette entries.
pub(crate) const PROBE_BYTES: usize = 14 + 124 + 4 * 256;

fn number(data: &mut &[u8]) -> Result<usize> {
    while let Some(c) = data.first() {
        if *c == b'#' {
            *data = &data[data
                .iter()
                .position(|c| *c == b'\n')
                .ok_or("Incomplete PNM comment")?..];
        } else if c.is_ascii_whitespace() {
            *data = &data[1..];
        } else {
            break;
        }
    }
    let mut n = 0;
    let mut len = 0;
    for b in data.iter().take_while(|c| c.is_ascii_digit()) {
        if len >= 8 {
            return Err("Oversize PNM number");
        }
        n = n * 10 + (b - b'0') as usize;
        len += 1;
    }
    if len == 0 {
        return Err("Expected PNM number");
    }
    *data = &data[len..];
    Ok(n)
}

enum Samples<'a> {
    Bmp { bits: usize, palette: &'a [u8] },
    Pnm { code: u8, max: usize },
}

pub(crate) struct Layout<'a> {
    pub offset: usize,
    width: usize,
    height: usize,
    stride: usize,
    bottom_up: bool,
    samples: Samples<'a>,
}

impl<'a> Layout<'a> {
    fn bmp(data: &'a [u8], len: usize) -> Result<Self> {
        if data.len() < 54 {
            return Err("Incomplete BMP");
        }
        let u32at = |n: usize| u32::from_le_bytes(data[n..n + 4].try_into().unwrap());
        let offset = u32at(10) as usize;
        let size = u32at(14) as usize;
        let w = u32at(18) as usize;
        let rows = u32at(22) as i32;
        let h = rows.unsigned_abs() as usize;
        area(w, h)?;
        if size < 40
            || offset < 54
            || size > offset - 14
            || data[26..28] != [1, 0]
            || !matches!(u32at(30), 0 | 3)
            || !matches!(&data[28..30], [1 | 4 | 8 | 24 | 32, 0])
        {
            return Err("Unsupported BMP encoding");
        }
        let bits = data[28] as usize;
        let stride = (w * bits).div_ceil(32) * 4;

        if offset > len || stride * h > len - offset {
            return Err("Truncated BMP");
        }
        // Skip any unused space between the colour table and the raster.
        let palette = if bits <= 8 {
            let start = 14 + size;
            data.get(start..offset.min(start + 4 * (1 << bits)))
                .ok_or("Invalid BMP palette offset")?
        } else {
            &[]
        };
        Ok(Self {
            width: w,
            height: h,
            stride,
            offset,
            bottom_up: rows > 0,
            samples: Samples::Bmp { bits, palette },
        })
    }

    fn pnm(data: &[u8], len: usize) -> Result<Self> {
        let code = data[1] - b'0';
        let mut src = &data[2..];
        let w = number(&mut src)?;
        let h = number(&mut src)?;
        let bitmap = matches!(code, 1 | 4);
        let rgb = matches!(code, 3 | 6);
        let max = if bitmap { 1 } else { number(&mut src)? };
        if !(1..=65535).contains(&max) || src.first().is_none_or(|c| !c.is_ascii_whitespace()) {
            return Err("Invalid PNM header");
        }
        src = if src.starts_with(b"\r\n") {
            &src[2..]
        } else {
            &src[1..]
        };

        area(w, h)?;
        let offset = data.len() - src.len();
        let samples = if code == 4 {
            w.div_ceil(8)
        } else if rgb {
            3 * w
        } else {
            w
        };
        if offset > len || samples * h > len - offset {
            return Err("Truncated PNM");
        }
        let stride = if code >= 5 && max > 255 {
            2 * samples
        } else {
            samples
        };
        if stride * h > len - offset {
            return Err("Incomplete PNM");
        }
        Ok(Self {
            width: w,
            height: h,
            stride,
            offset,
            bottom_up: false,
            samples: Samples::Pnm { code, max },
        })
    }

    /// A short probe can end in a comment, a CRLF or a palette. Defer
    /// those, and any PNM that could fail validation and reopen as text.
    pub(crate) fn probe(head: &'a [u8], len: usize) -> Option<Self> {
        if head.starts_with(b"BM") {
            return Self::bmp(head, len).ok();
        }
        if !matches!(head, [b'P', b'4'..=b'6', ..]) {
            return None;
        }
        let layout = Self::pnm(head, len).ok()?;
        if layout.offset >= head.len()
            || !matches!(
                layout.samples,
                Samples::Pnm { code: 4, .. }
                    | Samples::Pnm {
                        max: 255 | 65535,
                        ..
                    }
            )
        {
            return None;
        }
        Some(layout)
    }

    pub(crate) fn stream(
        &self,
        mut fill: impl FnMut(&mut [u8]) -> Result<()>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Image> {
        let mut img = self.image()?;
        // Always at least one row, even for very wide 16-bit images.
        let rows = (65536 / self.stride).max(1).min(self.height);
        let mut buf = vec![0; rows * self.stride];
        for y in (0..self.height).step_by(rows) {
            if stop() {
                return Err("Image decoding cancelled");
            }
            let chunk = &mut buf[..(self.height - y).min(rows) * self.stride];
            fill(chunk)?;
            self.paint(&mut img, y, chunk, stop)?;
        }
        Ok(img)
    }

    fn image(&self) -> Result<Image> {
        Image::new(
            self.width,
            self.height,
            match self.samples {
                Samples::Bmp { .. } => "BMP",
                Samples::Pnm { .. } => "PNM",
            },
        )
    }

    fn paint(
        &self,
        img: &mut Image,
        first: usize,
        bytes: &[u8],
        stop: &dyn Fn() -> bool,
    ) -> Result<()> {
        let w = self.width;
        for (i, row) in bytes.chunks_exact(self.stride).enumerate() {
            if stop() {
                return Err("Image decoding cancelled");
            }
            let y = if self.bottom_up {
                self.height - 1 - first - i
            } else {
                first + i
            };
            let dest = &mut img.pixels[y * w..(y + 1) * w];
            match self.samples {
                Samples::Bmp { bits, palette } => bmp_row(row, dest, bits, palette)?,
                Samples::Pnm { code, max } => pnm_row(row, dest, code, max)?,
            }
        }
        Ok(())
    }
}

fn bmp_row(row: &[u8], dest: &mut [Pixel], bits: usize, palette: &[u8]) -> Result<()> {
    if bits == 24 {
        for (pixel, &[b, g, r]) in dest.iter_mut().zip(row.as_chunks::<3>().0) {
            *pixel = [r, g, b, 255];
        }
    } else if bits == 32 {
        for (pixel, &[b, g, r, _]) in dest.iter_mut().zip(row.as_chunks::<4>().0) {
            *pixel = [r, g, b, 255];
        }
    } else if bits == 8 {
        let colours = palette.as_chunks::<4>().0;
        for (pixel, &index) in dest.iter_mut().zip(row) {
            let &[b, g, r, _] = colours
                .get(index as usize)
                .ok_or("Invalid BMP palette index")?;
            *pixel = [r, g, b, 255];
        }
    } else {
        // Indexed rasters pack the most significant index first.
        let mask = (1usize << bits) - 1;
        for (x, pixel) in dest.iter_mut().enumerate() {
            let at = x * bits;
            let index = (row[at / 8] as usize >> (8 - bits - at % 8)) & mask;
            let p = palette
                .get(4 * index..4 * index + 4)
                .ok_or("Invalid BMP palette index")?;
            *pixel = [p[2], p[1], p[0], 255];
        }
    }
    Ok(())
}

fn pnm_row(row: &[u8], dest: &mut [Pixel], code: u8, max: usize) -> Result<()> {
    let rgb = code == 6;
    let grey = |v| [v, v, v, 255];
    if code == 4 {
        for (pixels, &bits) in dest.chunks_mut(8).zip(row) {
            let group: [Pixel; 8] =
                std::array::from_fn(|i| grey(if bits & (128 >> i) == 0 { 255 } else { 0 }));
            pixels.copy_from_slice(&group[..pixels.len()]);
        }
    } else if matches!(max, 255 | 65535) {
        // Full-range samples need neither range checks nor a division by
        // a runtime maximum. Truncate 16-bit values as in the scalar path.
        let scale = |bytes| (u16::from_be_bytes(bytes) / 257) as u8;
        match (rgb, max) {
            (true, 255) => {
                for (p, &[r, g, b]) in dest.iter_mut().zip(row.as_chunks::<3>().0) {
                    *p = [r, g, b, 255];
                }
            }
            (false, 255) => {
                for (p, &v) in dest.iter_mut().zip(row) {
                    *p = grey(v);
                }
            }
            (true, _) => {
                for (p, &[r, g, b]) in dest
                    .iter_mut()
                    .zip(row.as_chunks::<2>().0.as_chunks::<3>().0)
                {
                    *p = [scale(r), scale(g), scale(b), 255];
                }
            }
            (false, _) => {
                for (p, &v) in dest.iter_mut().zip(row.as_chunks::<2>().0) {
                    *p = grey(scale(v));
                }
            }
        }
    } else {
        let mut src = row;
        let sample = || {
            let (v, tail) = if max > 255 {
                (u16::from_be_bytes([src[0], src[1]]) as usize, &src[2..])
            } else {
                (src[0] as usize, &src[1..])
            };
            src = tail;
            Ok(v)
        };
        scaled(dest, code, max, sample)?;
    }
    Ok(())
}

fn scaled(
    dest: &mut [Pixel],
    code: u8,
    max: usize,
    mut next: impl FnMut() -> Result<usize>,
) -> Result<()> {
    let mut sample = || -> Result<u8> {
        let v = next()?;
        if v > max {
            return Err("PNM sample out of range");
        }
        Ok(if code == 1 {
            ((1 - v) * 255) as u8
        } else {
            (v * 255 / max) as u8
        })
    };
    for p in dest {
        let r = sample()?;
        *p = if matches!(code, 3 | 6) {
            [r, sample()?, sample()?, 255]
        } else {
            [r, r, r, 255]
        };
    }
    Ok(())
}

pub(super) fn read(data: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
    let layout = if data.starts_with(b"BM") {
        Layout::bmp(data, data.len())?
    } else {
        Layout::pnm(data, data.len())?
    };
    let mut img = layout.image()?;
    let mut src = &data[layout.offset..];
    if let Samples::Pnm {
        code: code @ 1..=3,
        max,
    } = layout.samples
    {
        for chunk in img.pixels.chunks_mut(65536) {
            if stop() {
                return Err("Image decoding cancelled");
            }
            scaled(chunk, code, max, || number(&mut src))?;
        }
    } else {
        layout.paint(&mut img, 0, &src[..layout.stride * layout.height], stop)?;
    }
    Ok(img)
}

#[cfg(test)]
mod tests {
    use super::super::read;
    use super::Layout;
    use std::io::Read;

    #[test]
    fn streamed_rows_match_slices_including_bottom_up_and_partial_blocks() {
        let mut bmp = vec![0; 54];
        bmp[..2].copy_from_slice(b"BM");
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18..22].copy_from_slice(&257u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&199i32.to_le_bytes());
        bmp[26] = 1;
        bmp[28] = 24;
        for (mut data, bytes) in [
            (bmp, 199 * 772),
            (b"P6\n# binary\n257 199\r\n255\r\n".to_vec(), 199 * 771),
            (b"P5\n65536 2\n65535\n".to_vec(), 2 * 131072),
        ] {
            let start = data.len();
            data.extend((0..bytes).map(|i| (i * 117) as u8));
            let head = &data[..1024];
            let layout = Layout::probe(head, data.len()).unwrap();
            assert_eq!(layout.offset, start);
            assert!(Layout::probe(head, data.len() - 1).is_none());
            assert!(Layout::probe(head, 0).is_none());
            let mut input = &data[start..];
            let mut reads = 0;
            let out = layout
                .stream(
                    |buf| {
                        reads += 1;
                        assert!(buf.len() <= layout.stride.max(65536));
                        input.read_exact(buf).map_err(|_| "truncated")
                    },
                    &|| false,
                )
                .unwrap();
            assert!(reads > 1 && input.is_empty());
            assert_eq!(out.pixels, read(&data).unwrap().pixels);
            assert_eq!(
                layout.stream(|_| Err("short"), &|| false).unwrap_err(),
                "short"
            );
            assert_eq!(
                layout.stream(|_| panic!(), &|| true).unwrap_err(),
                "Image decoding cancelled"
            );
        }
    }

    #[test]
    fn partial_headers_and_text_candidates_defer_to_the_full_reader() {
        for head in [
            b"P6\n1 1\n255\r".as_slice(),
            b"P6\n# very long",
            b"P5\n5 7\n18\nabc",
            b"P3\n1 1\n255\n0 0 0",
            b"BM",
        ] {
            assert!(Layout::probe(head, 1 << 20).is_none());
        }
    }

    #[test]
    fn ascii_and_binary_pnm() {
        let a = read(b"P3\n# test\n2 1 15\n15 0 0   0 8 0").unwrap();
        assert_eq!(a.pixels, [[255, 0, 0, 255], [0, 136, 0, 255]]);
        assert_eq!(
            read(b"P4\n2 1\n\x80").unwrap().pixels,
            [[0, 0, 0, 255], [255; 4]]
        );
        assert_eq!(
            read(b"P5\n1 1\n65535\n\x80\x00").unwrap().pixels,
            // The reference scales high-depth samples with integer division.
            [[127, 127, 127, 255]]
        );
        assert!(read(b"P6\n99999 99999\n255\n").is_err());
    }

    #[test]
    fn binary_pnm_rows_preserve_full_range_and_stop_at_the_last_sample() {
        for code in [5, 6] {
            for max in [255, 65535] {
                let mut data = format!("P{code}\r\n3 2\r\n{max}\r\n").into_bytes();
                let mut expected = Vec::new();
                for i in 0..6 {
                    let mut sample = |k: usize| {
                        let v = [10, 35, 0, 255, 127, 128][(i + k) % 6] as u8;
                        if max == 255 {
                            data.push(v);
                            v
                        } else {
                            let value = u16::from_be_bytes([v, 255 - v]);
                            data.extend(value.to_be_bytes());
                            (u32::from(value) * 255 / 65535) as u8
                        }
                    };
                    let r = sample(0usize);
                    expected.push(if code == 6 {
                        [r, sample(1), sample(2), 255]
                    } else {
                        [r, r, r, 255]
                    });
                }
                assert!(read(&data[..data.len() - 1]).is_err());
                data.extend_from_slice(b"P5\n1 1\n255\nX");
                assert_eq!(read(&data).unwrap().pixels, expected);
                let calls = std::cell::Cell::new(0);
                assert_eq!(
                    super::read(&data, &|| calls.replace(1) != 0).unwrap_err(),
                    "Image decoding cancelled"
                );
            }
        }
        assert_eq!(
            read(b"P5\n1 1\n30\n\x1f").unwrap_err(),
            "PNM sample out of range"
        );
        assert_eq!(
            read(b"P4\n9 2\n\xff\x7f\0\x80").unwrap().pixels[8..10],
            [[255; 4]; 2]
        );
    }

    #[test]
    fn indexed_bmp_probe_reads_the_whole_palette_but_not_the_gap() {
        let mut bmp = vec![0; super::PROBE_BYTES];
        bmp[..2].copy_from_slice(b"BM");
        bmp[10..14].copy_from_slice(&4096u32.to_le_bytes());
        bmp[14] = 124;
        bmp[18] = 2;
        bmp[22] = 1;
        bmp[26] = 1;
        bmp[28] = 8;
        bmp[super::PROBE_BYTES - 4..].copy_from_slice(&[17, 23, 43, 0]);
        assert!(Layout::probe(&bmp[..1024], 4100).is_none());
        let layout = Layout::probe(&bmp, 4100).unwrap();
        assert_eq!(layout.offset, 4096);
        let row = [0, 255, 99, 99];
        let out = layout
            .stream(
                |buf| {
                    buf.copy_from_slice(&row);
                    Ok(())
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(out.pixels, [[0, 0, 0, 255], [43, 23, 17, 255]]);
        bmp.resize(4096, 0);
        bmp.extend(row);
        assert_eq!(out.pixels, read(&bmp).unwrap().pixels);
    }

    #[test]
    fn bmp_rows_skip_padding_and_ignore_reserved_bytes() {
        for bits in [8, 24, 32] {
            let mut data = vec![0; 54];
            data[..2].copy_from_slice(b"BM");
            data[14] = 40;
            data[18] = 1;
            data[22] = 2;
            data[26] = 1;
            data[28] = bits;
            if bits == 8 {
                data[10] = 62;
                data.extend([3, 2, 1, 42, 6, 5, 4, 0, 0, 99, 99, 99, 1, 99, 99, 99]);
            } else {
                data[10] = 54;
                data.extend([3, 2, 1, 42, 6, 5, 4, 0]);
            }
            let [a, b] = [[1, 2, 3, 255], [4, 5, 6, 255]];
            assert_eq!(read(&data).unwrap().pixels, [b, a]);
            data[22..26].copy_from_slice(&(-2i32).to_le_bytes());
            assert_eq!(read(&data).unwrap().pixels, [a, b]);
            if bits == 8 {
                data[66] = 2;
                assert_eq!(read(&data).unwrap_err(), "Invalid BMP palette index");
            }
        }
    }
}
