//! Filter successive bands of opaque source samples into one retained
//! picture. The first and last rows of adjacent bands may overlap. Use
//! global pixel coordinates so a band boundary never changes the filter.
use super::{Span, average};
use crate::formats::image::resample_rows;

type Result<T> = std::result::Result<T, &'static str>;
const SCRATCH: usize = 2 * 1024 * 1024;
const MEMORY: &str = "Not enough memory for the picture";

pub(crate) struct ScanRows<const N: usize, const M: usize> {
    original: (usize, usize),
    size: (usize, usize),
    columns: Vec<Span>,
    rows_per_band: usize,
    y: usize,
    buffer: Vec<u8>,
    pixels: Vec<[u8; M]>,
}

impl ScanRows<1, 1> {
    // The two axes are independent. The product of the smallest weights
    // gives the least alpha the ordinary RGBA filter can produce.
    pub(crate) fn opaque((width, height): (usize, usize), (w, h): (usize, usize)) -> bool {
        let sx = width as f64 / w as f64;
        let sy = height as f64 / h as f64;
        let least = |n, scale, len| {
            (0..n)
                .map(|i| Span::new(i, scale, len).mass())
                .min()
                .unwrap_or(0)
        };
        let weight = least(w, sx, width) * least(h, sy, height) * 255;
        (weight as f64 * (1. / (sx * sy * 65536.)) + 0.5) as u8 == 255
    }
}

// Mild minification is common on full-page scans. The filter covers at
// most three source rows and columns. Sum in 1/256 units before applying
// the common opaque alpha, preserving the RGBA filter's final rounding.
fn gray_row<const N: usize, const M: usize>(
    src: &[[u8; N]],
    width: usize,
    rows: Span,
    columns: &[Span],
    dest: &mut [[u8; M]],
    norm: f64,
) {
    let first = &src[..width];
    let offset = (rows.last - rows.first) * width;
    let last = &src[offset..offset + width];
    let middle = if offset > width {
        Some(&src[width..2 * width])
    } else {
        None
    };
    // At most three weights of 256 on each axis. The intensity and
    // the area times alpha are each at most 255 * 768 * 768.
    let height = rows.mass() as u32;
    let factors = |width: u32| {
        let area = height * width * 255;
        (1. / area as f64, (area as f64 * norm + 0.5) as u8)
    };
    // Rounding the two endpoints normally gives the first column's
    // weight or one of its neighbours. Share the reciprocal and alpha
    // across the row, with an exact fallback for other weights.
    let low = columns[0].mass() as u32 - 1;
    let table = [low, low + 1, low + 2].map(factors);
    for (&col, p) in columns.iter().zip(dest) {
        let sum = |row: &[[u8; N]]| {
            let mut sample = u32::from(row[col.first][0]) * col.left as u32;
            if col.first != col.last {
                sample += u32::from(row[col.last][0]) * col.right as u32;
                if col.last > col.first + 1 {
                    sample += u32::from(row[col.first + 1][0]) * 256;
                }
            }
            sample
        };
        let mut value = sum(first) * rows.left as u32;
        if offset > 0 {
            value += sum(last) * rows.right as u32;
        }
        if let Some(m) = middle {
            value += sum(m) * 256;
        }
        let mass = col.mass() as u32;
        let (scale, alpha) = table
            .get(mass.wrapping_sub(low) as usize)
            .copied()
            .unwrap_or_else(|| factors(mass));
        // The extra factor of 255 can exceed u32, but is exact in f64.
        p[0] = (value as f64 * 255. * scale + 0.5) as u8;
        if M == 2 {
            p[1] = alpha;
        }
    }
}

impl<const N: usize, const M: usize> ScanRows<N, M> {
    pub(crate) fn new(original: (usize, usize), size: (usize, usize)) -> Result<Option<Self>> {
        const { assert!((N == 1 && (M == 1 || M == 2)) || (N == 3 && M == 4)) };
        let (width, height) = original;
        let (w, h) = size;
        debug_assert!(w > 0 && w <= width && h > 0 && h <= height);
        let sy = height as f64 / h as f64;
        let stride = width * N;
        let rows = SCRATCH / stride;
        // A very tall filter footprint still uses the general decoder.
        if rows < sy.ceil() as usize + 2 {
            return Ok(None);
        }
        let rows_per_band = (((rows - 2) as f64 / sy) as usize).clamp(1, h);
        let mut buffer = Vec::new();
        buffer
            .try_reserve_exact(SCRATCH.min(stride * height))
            .map_err(|_| MEMORY)?;
        let mut columns = Vec::new();

        columns.try_reserve_exact(w).map_err(|_| MEMORY)?;
        columns.extend((0..w).map(|x| Span::new(x, width as f64 / w as f64, width)));
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(w * h).map_err(|_| MEMORY)?;
        Ok(Some(Self {
            original,
            size,
            columns,
            rows_per_band,
            y: 0,
            buffer,
            pixels,
        }))
    }

    pub(crate) fn push(&mut self, mut bytes: &[u8], stop: &dyn Fn() -> bool) -> Result<()> {
        let (width, height) = self.original;
        let (w, h) = self.size;
        let sx = width as f64 / w as f64;
        let sy = height as f64 / h as f64;
        let norm = 1. / (sx * sy * 65536.);
        let stride = width * N;
        while !bytes.is_empty() {
            if self.y >= h {
                return Err("Extra PDF image data");
            }
            let start = self.y;
            let end = (start + self.rows_per_band).min(h);
            let top = Span::new(start, sy, height).first;
            let bottom = Span::new(end - 1, sy, height).last + 1;
            let needed = (bottom - top) * stride - self.buffer.len();
            let take = needed.min(bytes.len());
            self.buffer.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if take < needed {
                break;
            }
            let input = self.buffer.as_chunks::<N>().0;
            self.pixels.resize(end * w, [0; M]);
            let columns = &self.columns;
            let step = (128 * 1024 / ((width as f64 * sy) as usize)).max(1);
            let mask = (32768 / (sx * sy).ceil() as usize).next_power_of_two() - 1;
            let jobs = self.pixels[start * w..].chunks_mut(w * step).enumerate();
            resample_rows(
                jobs,
                input.len() >= 512 * 1024,
                stop,
                |(i, band), stopped| {
                    for (j, dest) in band.chunks_exact_mut(w).enumerate() {
                        let span = Span::new(start + i * step + j, sy, height);
                        if stopped() {
                            return Err("Cancelled");
                        }
                        if N == 1 && sx <= 2. && sy <= 2. && width <= 16384 {
                            gray_row(
                                &input[(span.first - top) * width..],
                                width,
                                span,
                                columns,
                                dest,
                                norm,
                            );
                            continue;
                        }
                        for (k, (col, p)) in columns.iter().zip(dest).enumerate() {
                            let mut sum = [0; 4];
                            for row in span.first..=span.last {
                                if k & mask == 0 && stopped() {
                                    return Err("Cancelled");
                                }
                                let offset = (row - top) * width;
                                col.add(&input[offset..offset + width], span.weight(row), &mut sum);
                            }
                            let color = average::<N>(sum, norm);
                            p[..N].copy_from_slice(&color[..N]);
                            if M > N {
                                p[N] = color[3];
                            }
                        }
                    }
                    Ok(())
                },
            )?;
            self.y = end;
            if end == h {
                break;
            }
            let next = Span::new(end, sy, height).first;
            let consumed = (next - top) * stride;
            self.buffer.copy_within(consumed.., 0);
            self.buffer.truncate(self.buffer.len() - consumed);
        }
        Ok(())
    }

    pub(crate) fn finish(self) -> Result<Vec<[u8; M]>> {
        if self.y == self.size.1 {
            Ok(self.pixels)
        } else {
            Err("Incomplete PDF image data")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::prescale;
    use super::*;

    fn decode<const N: usize, const M: usize>(
        src: &[[u8; N]],
        size: (usize, usize),
    ) -> Vec<[u8; M]> {
        let mut rows = ScanRows::<N, M>::new((19, 17), size).unwrap().unwrap();
        // Force overlapping bands, and split RGB triples and rows.
        rows.rows_per_band = 2;
        for part in src.as_flattened().chunks(13) {
            rows.push(part, &|| false).unwrap();
        }
        rows.finish().unwrap()
    }

    #[test]
    fn bands_match_the_complete_rgba_filter_at_all_scales() {
        let gray: Vec<_> = (0..19 * 17).map(|i| [(i * 153 + 31) as u8]).collect();
        let rgb: Vec<_> = gray.iter().map(|&[v]| [v, v ^ 211, 255 - v]).collect();
        let mut fractional = false;
        for w in 1..=19 {
            for h in 1..=17 {
                let size = (w, h);
                let src = (19, 17);
                let expected = prescale(&rgb, src, size, &|| false).unwrap().pixels;
                assert_eq!(decode::<3, 4>(&rgb, size), expected);
                let small = decode::<1, 2>(&gray, size);
                let opaque = ScanRows::<1, 1>::opaque(src, size);
                assert_eq!(opaque, expected.iter().all(|p| p[3] == 255));
                fractional |= !opaque;
                for (&p, &q) in small.iter().zip(&expected) {
                    assert_eq!(p, [q[0], q[3]]);
                }
                if opaque {
                    let bytes = decode::<1, 1>(&gray, size);
                    assert!(bytes.iter().zip(&small).all(|(p, q)| p[0] == q[0]));
                }
            }
        }
        assert!(fractional);
    }

    #[test]
    fn bright_gray_samples_and_unusual_weights_match_the_rgba_filter() {
        // White at 2:1 along both axes exceeds u32 if multiplied by alpha
        // before conversion. Also force both ends of the lookup fallback.
        let src = [[255], [255], [254], [255], [255], [255], [254], [255]];
        let rgba = src.map(|[v]| [v, v, v, 255]);
        let rows = Span::new(0, 2., 2);
        let norm = 1. / (4. * 65536.);
        let mut columns = [
            Span::new(0, 2., 4),
            Span::new(1, 2., 4),
            Span::new(0, 1.5, 4),
        ];
        for _ in 0..2 {
            let mut pixels = [[0; 2]; 3];
            gray_row(&src, 4, rows, &columns, &mut pixels, norm);
            for (col, pixel) in columns.iter().zip(pixels) {
                let mut sum = [0; 4];
                for row in rgba.as_chunks::<4>().0 {
                    col.add(row, 256, &mut sum);
                }
                let [v, _, _, alpha] = average::<4>(sum, norm);
                assert_eq!(pixel, [v, alpha]);
            }
            columns.reverse();
        }
    }

    #[test]
    fn cancelled_or_short_bands_do_not_produce_an_image() {
        let mut rows = ScanRows::<1, 2>::new((191, 177), (112, 130))
            .unwrap()
            .unwrap();
        rows.push(&[1; 307], &|| false).unwrap();
        assert!(rows.finish().is_err());
        let mut rows = ScanRows::<1, 2>::new((191, 177), (112, 130))
            .unwrap()
            .unwrap();
        assert_eq!(rows.push(&vec![0; 191 * 177], &|| true), Err("Cancelled"));
        assert!(
            ScanRows::<3, 4>::new((4096, 2000), (120, 1))
                .unwrap()
                .is_none()
        );
    }
}
