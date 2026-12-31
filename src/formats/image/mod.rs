//! Bounded image readers. A raster owns pixels in row-major order, with
//! straight alpha. No filename, process, terminal or filesystem access here.
use crate::document::Place;
mod gif;
pub(crate) use gif::stream as stream_gif;
pub(crate) mod packed;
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
pub(crate) use parallel::{
    cores as parallelism, run_checked as resample_rows, run_checked as parallel_bands,
};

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
const MEMORY: &str = "Not enough memory for the picture";

/// A decoder's pixel limit cannot account for other open documents or
/// an address-space limit. The caller has checked its own shape budget.
pub(crate) fn try_pixels(len: usize, bg: Pixel) -> Result<Vec<Pixel>> {
    let pixels = if len != 0 && bg == [0; 4] {
        // Let the allocator supply untouched zero pages for sparse layers.
        // Reserving and then filling the entire canvas faults every page in.
        let layout = std::alloc::Layout::array::<Pixel>(len).map_err(|_| MEMORY)?;
        // SAFETY: Pixel is [u8; 4], so this checked layout is nonempty
        // and every all-zero element is valid. The global allocator is
        // also Vec's allocator. Transfer sole ownership with the exact
        // element type, length and capacity used to allocate the block.
        unsafe {
            let ptr = std::alloc::alloc_zeroed(layout).cast::<Pixel>();
            if ptr.is_null() {
                return Err(MEMORY);
            }
            Vec::from_raw_parts(ptr, len, len)
        }
    } else {
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_| MEMORY)?;
        pixels.resize(len, bg);
        pixels
    };
    Ok(pixels)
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
            pixels: try_pixels(n, [0; 4])?,
            kind,
            zoom: 0,
            x: 0,
            y: 0,
        })
    }
    pub(crate) fn reduced(&self, k: usize, stop: &dyn Fn() -> bool) -> Option<Self> {
        let (width, height) = (self.width.div_ceil(k), self.height.div_ceil(k));
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(width * height).ok()?;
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
        if x1 - x0 == 2 && y1 - y0 == 2 {
            let at = y0 * self.width + x0;
            let a = self.pixels[at];
            let b = self.pixels[at + 1];
            let c = self.pixels[at + self.width];
            let d = self.pixels[at + self.width + 1];
            return std::array::from_fn(|i| {
                ((a[i] as u16 + b[i] as u16 + c[i] as u16 + d[i] as u16) / 4) as u8
            });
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
pub(crate) fn gif_signature(bytes: &[u8]) -> bool {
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
    } else if bytes.starts_with(b"BM") || recognized(bytes) {
        packed::read(bytes, stop)
    } else {
        Err("Unknown image type")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixel_storage_checks_layout_before_allocating() {
        for bg in [[0; 4], [12, 34, 56, 255]] {
            assert_eq!(try_pixels(usize::MAX / 2, bg).unwrap_err(), MEMORY);
            assert!(try_pixels(0, bg).unwrap().is_empty());
            assert_eq!(try_pixels(12, bg).unwrap(), [bg; 12]);
        }
    }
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
}

#[cfg(test)]
#[path = "../../../tests/original/bands.rs"]
pub(crate) mod original_bands;
