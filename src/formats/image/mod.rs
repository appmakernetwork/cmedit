//! Bounded image readers. A raster owns pixels in row-major order, with
//! straight alpha. No filename, process, terminal or filesystem access here.
use crate::document::Place;
mod gif;
#[cfg(test)]
pub(crate) use gif::frames as gif_frames;
mod jpeg;
#[cfg(test)]
pub(crate) use jpeg::original_pdf_jpeg;
#[cfg(test)]
pub(crate) use jpeg::{DEFAULT_QUALITY, metadata, write_quality};
pub(crate) use jpeg::{
    camera_preview, document_samples as jpeg_document_samples, view as jpeg_view,
};
mod jxl;
pub use jpeg::{
    dimensions as jpeg_dimensions, fit_scale as jpeg_fit_scale,
    orientation_hint as jpeg_orientation, samples as jpeg_samples, scaled as jpeg_scaled,
    stored as jpeg_stored,
};
mod parallel;

/// Pixel and scan estimate for a JPEG or its leading bytes. Like the
/// original hint, this counts SOS markers without decoding coefficients.
/// The loader can still schedule JPEGs conservatively, even with a short header.
pub fn jpeg_cost_hint(bytes: &[u8]) -> Option<(usize, usize)> {
    let (w, h) = jpeg_dimensions(bytes)?;
    Some((
        w.checked_mul(h)?,
        bytes.windows(2).filter(|m| *m == [0xff, 0xda]).count(),
    ))
}
pub(crate) mod png;
pub(crate) use png::unfilter;
mod prefix;
mod webp;
mod write;
pub use write::Encoding;
pub const MAX_FILE: usize = 64 * 1024 * 1024;
pub const MAX_PNG: usize = 192 * 1024 * 1024;
pub(crate) fn fits_pixels(limit: usize, w: usize, h: usize) -> bool {
    w > 0 && h > 0 && w <= limit / h
}
/// Keep the placement's aspect ratio and stay within the sample budget,
/// even when the short side of a very thin frame rounds up to one pixel.
pub(crate) fn fit_samples(w: usize, h: usize, cap: usize) -> (usize, usize) {
    if h == 0 || w <= cap / h {
        return (w, h);
    }
    let factor = (cap as f64 / (w as f64 * h as f64)).sqrt();
    let w = ((w as f64 * factor).round() as usize).clamp(1, cap);
    let h = ((h as f64 * factor).round() as usize).clamp(1, cap / w);
    (w, h)
}

pub fn input_limit(bytes: &[u8]) -> usize {
    if bytes.starts_with(png::MAGIC) {
        MAX_PNG
    } else {
        MAX_FILE
    }
}
const MAX_PIXELS: usize = 16 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;
type Pixel = [u8; 4];
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Ascii,
    Colour,
}
impl Mode {
    pub fn next(self, pixels: bool) -> Self {
        match self {
            Self::Auto => Self::Ascii,
            Self::Ascii => Self::Colour,
            Self::Colour if pixels => Self::Auto,
            Self::Colour => Self::Ascii,
        }
    }
    pub(crate) fn hint(self) -> &'static str {
        match self {
            Self::Auto => "Pixels",
            Self::Colour => "Colour",
            Self::Ascii => "ASCII",
        }
    }
    pub fn label(self, pixels: bool) -> &'static str {
        match self {
            Self::Auto if pixels => "pixels",
            Self::Ascii => "ASCII",
            _ => "colour",
        }
    }
}
#[derive(Debug, Clone)]
pub struct Image {
    pub mode: Mode,
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<Pixel>,
    pub kind: &'static str,
    pub zoom: i8,
    pub x: usize,
    pub y: usize,
}
#[derive(Debug)]
pub struct Geometry {
    pub width: usize,
    pub height: usize,
    pub left: usize,
    pub top: usize,
}
impl Image {
    pub(crate) fn valid_raster(&self) -> bool {
        raster_area(self.width, self.height).ok() == Some(self.pixels.len())
    }
    pub(crate) fn new(width: usize, height: usize, kind: &'static str) -> Result<Self> {
        let n = raster_area(width, height)?;
        Ok(Self {
            mode: Mode::Auto,
            width,
            height,
            pixels: vec![[0; 4]; n],
            kind,
            zoom: 0,
            x: 0,
            y: 0,
        })
    }
    pub(crate) fn reduced(&self, k: usize, stop: &dyn Fn() -> bool) -> Option<Self> {
        let (width, height) = (self.width.div_ceil(k), self.height.div_ceil(k));
        let mut pixels = Vec::with_capacity(width * height);
        for y in (0..self.height).step_by(k) {
            if stop() {
                return None;
            }
            for x in (0..self.width).step_by(k) {
                pixels.push(self.box_mean(x, (x + k).min(self.width), y, (y + k).min(self.height)));
            }
        }
        Some(Self {
            width,
            height,
            pixels,
            mode: self.mode,
            zoom: self.zoom,
            x: self.x,
            y: self.y,
            kind: self.kind,
        })
    }
    /// Floor-rounded integer box sampling for a valid source rectangle.
    pub(crate) fn sample_box(
        &self,
        r: crate::dialog::Rect,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> [u8; 4] {
        let x0 = r.x + x * r.w / w;
        let y0 = r.y + y * r.h / h;
        let x1 = (r.x + (x + 1) * r.w / w).max(x0 + 1);
        let y1 = (r.y + (y + 1) * r.h / h).max(y0 + 1);
        self.box_mean(x0, x1, y0, y1)
    }
    pub(crate) fn box_mean(&self, x0: usize, x1: usize, y0: usize, y1: usize) -> [u8; 4] {
        let n = (x1 - x0) * (y1 - y0);
        if n == 1 {
            return self.pixels[y0 * self.width + x0];
        }
        let mut total = [0u64; 4];
        for y in y0..y1 {
            for px in &self.pixels[y * self.width + x0..y * self.width + x1] {
                for i in 0..4 {
                    total[i] += px[i] as u64;
                }
            }
        }
        total.map(|n_sum| (n_sum / n as u64) as u8)
    }

    pub fn place(&self) -> Place {
        Place {
            unit: (self.zoom + 4) as usize + self.x.min(3124) * 32,
            line: self.y,
            ..Default::default()
        }
    }
    pub fn restore(&mut self, p: Place) {
        self.zoom = ((p.unit % 32) as i8 - 4).min(27);
        self.x = (p.unit / 32).min(1 << 25);
        self.y = p.line.min(1 << 25);
    }
    pub fn fit(&mut self, zoom: i8) {
        self.zoom = zoom.clamp(-4, 27);
        self.x = 0;
        self.y = 0;
    }
    pub fn geometry(&self, w: usize, h: usize) -> Geometry {
        self.geometry_with(w, h, 1, 2, false)
    }
    pub fn pixel_geometry(&self, w: usize, h: usize, cell_w: usize, cell_h: usize) -> Geometry {
        self.geometry_with(w, h, cell_w, cell_h, true)
    }
    fn geometry_with(
        &self,
        w: usize,
        h: usize,
        cell_w: usize,
        cell_h: usize,
        cap: bool,
    ) -> Geometry {
        let cell_w = cell_w.max(1) as f64;
        let cell_h = cell_h.max(1) as f64;
        let sx = w as f64 * cell_w / self.width as f64;
        let sy = h as f64 * cell_h / self.height as f64;
        let scale = if self.zoom == 1 {
            sx
        } else if self.zoom == 2 {
            1.
        } else {
            let level = if self.zoom >= 3 {
                self.zoom - 2
            } else {
                self.zoom
            };
            let fit = sx.min(sy).min(if cap { 1. } else { f64::INFINITY });
            (fit * 1.25f64.powi(level as i32)).min((w as f64 * cell_w / 4.).max(fit))
        };
        let width = ((scale * self.width as f64 / cell_w).round() as usize).max(1);
        let height = ((scale * self.height as f64 / cell_h).round() as usize).max(1);
        Geometry {
            width,
            height,
            left: self.x.min(width.saturating_sub(w)),
            top: self.y.min(height.saturating_sub(h)),
        }
    }
}
/// A streaming JPEG can supply 40 MP. The PNG row decoder and
/// streaming encoders can carry the same raster without another plane.
fn raster_area(w: usize, h: usize) -> Result<usize> {
    if (1..=20000).contains(&w) && (1..=20000).contains(&h) && w * h <= 40_000_000 {
        Ok(w * h)
    } else {
        area(w, h)
    }
}
fn area(w: usize, h: usize) -> Result<usize> {
    if w == 0 || h == 0 || w > 65536 || h > 65536 || w > MAX_PIXELS / h {
        return Err("Image exceeds dimension or pixel limit");
    }
    Ok(w * h)
}
pub fn recognized(bytes: &[u8]) -> bool {
    expensive(bytes)
        || (bytes.starts_with(b"BM") && bytes.len() >= 18 && bytes[6..10] == [0; 4])
        || matches!(bytes, [b'P', b'1'..=b'6', b' ' | b'\n' | b'\t' | b'\r', ..])
}
/// A tiny payload can describe millions of pixels. Start these readers on
/// the loader even when the compressed file falls below its normal cutoff.
pub(crate) fn expensive(bytes: &[u8]) -> bool {
    webp::sniff(bytes)
        || jxl::sniff(bytes)
        || gif_signature(bytes)
        || bytes.starts_with(png::MAGIC)
        || bytes.starts_with(&[255, 216, 255])
}
fn gif_signature(bytes: &[u8]) -> bool {
    bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")
}

/// Decode all complete frames for a full image view. Thumbnails and
/// embedded images should use `read` to avoid expanding an animation.
pub fn read_frames_with(
    bytes: &[u8],
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Vec<(Image, u32)>> {
    if bytes.len() > input_limit(bytes) {
        return Err("Image exceeds encoded size limit");
    }
    if gif_signature(bytes) {
        gif::frames(bytes, usize::MAX, stop)
    } else {
        read_with(bytes, stop).map(|im| vec![(im, 0)])
    }
}

/// Coarsest JPEG reconstruction that still supplies every preview pixel.
pub fn jpeg_preview_scale(full: (usize, usize), target: (usize, usize)) -> usize {
    [8, 4, 2, 1]
        .into_iter()
        .find(|&d| full.0.div_ceil(d) >= target.0 && full.1.div_ceil(d) >= target.1)
        .unwrap_or(1)
        .max(jpeg_fit_scale(full))
}
/// A display result carries any integrity warning with its pixels. Never
/// use recovered pixels to overwrite the file that produced them.
#[derive(Debug)]
pub struct Viewed {
    pub image: Image,
    pub warning: Option<&'static str>,
}
pub fn read_for_view(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Viewed> {
    if bytes.len() > input_limit(bytes) {
        return Err("Image exceeds encoded size limit");
    }
    if bytes.starts_with(png::MAGIC) {
        png::view(bytes, stop)
    } else if bytes.starts_with(&[255, 216, 255]) {
        jpeg_view(
            bytes,
            jpeg_dimensions(bytes).map_or(1, jpeg_fit_scale),
            stop,
        )
    } else {
        read_with(bytes, stop).map(|image| Viewed {
            image,
            warning: None,
        })
    }
}
pub fn read(bytes: &[u8]) -> Result<Image> {
    read_with(bytes, &|| false)
}
pub(crate) fn read_with(bytes: &[u8], stop: &(dyn Fn() -> bool + Sync)) -> Result<Image> {
    if stop() {
        return Err("Image decoding cancelled");
    }
    if bytes.len() > input_limit(bytes) {
        return Err("Image exceeds encoded size limit");
    }
    if webp::sniff(bytes) {
        webp::read(bytes, stop)
    } else if jxl::sniff(bytes) {
        jxl::read(bytes, stop)
    } else if bytes.starts_with(&[255, 216, 255]) {
        jpeg::read(bytes, stop)
    } else if bytes.starts_with(png::MAGIC) {
        png::read(bytes, stop)
    } else if gif_signature(bytes) {
        gif::read(bytes, stop)
    } else if bytes.starts_with(b"BM") {
        bmp(bytes, stop)
    } else if recognized(bytes) {
        pnm(bytes, stop)
    } else {
        Err("Unknown image type")
    }
}

fn bmp(data: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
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
    let bytes = data
        .get(offset..)
        .and_then(|s| s.get(..stride * h))
        .ok_or("Truncated BMP")?;
    let palette = data
        .get(14 + size..offset)
        .ok_or("Invalid BMP palette offset")?;
    let mut img = Image::new(w, h, "BMP")?;
    for (y, row) in bytes.chunks_exact(stride).enumerate() {
        if stop() {
            return Err("Image decoding cancelled");
        }
        let y = if rows < 0 { y } else { h - 1 - y };
        let dest = &mut img.pixels[y * w..(y + 1) * w];
        if bits <= 8 {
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
        } else {
            for (pixel, p) in dest.iter_mut().zip(row.chunks_exact(bits / 8)) {
                *pixel = [p[2], p[1], p[0], 255];
            }
        }
    }
    Ok(img)
}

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

fn pnm(data: &[u8], stop: &dyn Fn() -> bool) -> Result<Image> {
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
    let n = area(w, h)?;
    let min_len = if code == 4 {
        w.div_ceil(8) * h
    } else {
        n * (if rgb { 3 } else { 1 })
    };
    if src.len() < min_len {
        return Err("Truncated PNM");
    }
    let mut img = Image::new(w, h, "PNM")?;
    if code == 4 {
        for (y, row) in src.chunks_exact(w.div_ceil(8)).take(h).enumerate() {
            if stop() {
                return Err("Image decoding cancelled");
            }
            for x in 0..w {
                let c = if row[x / 8] & (128 >> (x % 8)) == 0 {
                    255
                } else {
                    0
                };
                img.pixels[y * w + x] = [c, c, c, 255]
            }
        }
        return Ok(img);
    }
    let mut sample = || -> Result<u8> {
        let v = if code < 4 {
            number(&mut src)?
        } else if max > 255 {
            let (b, tail) = src.split_at_checked(2).ok_or("Incomplete PNM")?;
            src = tail;
            u16::from_be_bytes([b[0], b[1]]) as usize
        } else {
            let (b, tail) = src.split_first().ok_or("Incomplete PNM")?;
            src = tail;
            *b as usize
        };
        if v > max {
            return Err("PNM sample out of range");
        }
        Ok(if bitmap {
            ((1 - v) * 255) as u8
        } else {
            (v * 255 / max) as u8
        })
    };
    for (i, p) in img.pixels.iter_mut().enumerate() {
        if i % 65536 == 0 && stop() {
            return Err("Image decoding cancelled");
        }
        let r = sample()?;
        *p = if rgb {
            [r, sample()?, sample()?, 255]
        } else {
            [r, r, r, 255]
        };
    }
    Ok(img)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn document_jpegs_remain_cancellable_through_the_last_sample_row() {
        for data in [
            include_bytes!("../../../tests/fixtures/images/jpegGray8.jpg").as_slice(),
            include_bytes!("../../../tests/fixtures/images/jpegColour420.jpg").as_slice(),
            include_bytes!("../../../tests/fixtures/images/jpegProgressive.jpg").as_slice(),
            include_bytes!("../../../tests/fixtures/images/jpegYcck420.jpg").as_slice(),
        ] {
            let calls = std::cell::Cell::new(0);
            let samples = jpeg_document_samples(data, None, &|| {
                calls.set(calls.get() + 1);
                false
            })
            .unwrap();
            assert_eq!(samples, jpeg_samples(data, None).unwrap());
            assert!(calls.get() > 1);
            let cancelled = jpeg_document_samples(data, None, &|| {
                calls.set(calls.get() - 1);
                calls.get() == 0
            });
            assert_eq!(cancelled.unwrap_err(), "Image decoding cancelled");
        }
    }
    #[test]
    fn cancelled_webp_stops_inside_the_codec() {
        for data in [
            include_bytes!("../../../tests/fixtures/images/WebPLL.webp").as_slice(),
            include_bytes!("../../../tests/fixtures/images/WebPLossy.webp").as_slice(),
        ] {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let count = AtomicUsize::new(0);
            let result = read_with(data, &|| count.fetch_add(1, Ordering::Relaxed) >= 1);
            assert_eq!(result.unwrap_err(), "Image decoding cancelled");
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
}

#[cfg(test)]
#[path = "../../../tests/original/bands.rs"]
pub(crate) mod original_bands;
