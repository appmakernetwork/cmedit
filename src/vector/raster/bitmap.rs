//! Area-average a minified picture before sampling its unit square.
//! The same filter reduces PDF page storage and prepares visible texels
//! for drawing. Work and temporary memory are limited to the visible crop.
use super::{Budget, Context, Image, Matrix, Node, Pixel, Point, Rect, paint, try_blank};
use crate::vector::{ScanImage, ScanPixels};
use crate::{dialog::Rect as Crop, vector::geom::RowEdge};
use std::borrow::Cow;
mod rows;
pub(crate) use rows::ScanRows;

// First/last contributing source texels, with edge weights in 1/256ths.
#[derive(Clone, Copy)]
struct Span {
    first: usize,
    last: usize,
    left: u64,
    right: u64,
}

impl Span {
    fn new(index: usize, scale: f64, length: usize) -> Self {
        let lo = index as f64 * scale;
        let hi = lo + scale;
        let first = (lo.floor() as usize).min(length - 1);
        let last = (hi.ceil() as usize)
            .saturating_sub(1)
            .clamp(first, length - 1);
        let left = (((first + 1) as f64 - lo) * 256.).round_ties_even() as u64;
        let right = ((hi - last as f64) * 256.).round_ties_even() as u64;
        Self {
            first,
            last,
            left,
            right,
        }
    }
    fn mass(self) -> u64 {
        if self.first == self.last {
            self.left
        } else {
            self.left + self.right + 256 * (self.last - self.first - 1) as u64
        }
    }

    fn weight(&self, i: usize) -> u64 {
        if i == self.first {
            self.left
        } else if i == self.last {
            self.right
        } else {
            256
        }
    }

    fn add<const N: usize>(&self, src: &[[u8; N]], wy: u64, dst: &mut [u64; 4]) {
        // Premultiply before averaging. A fully transparent pixel must
        // contribute no colour, including at the edge of a soft mask.
        let mut add = |p: [u8; N], wx: u64| {
            let a = if N == 4 || N == 2 { p[N - 1] } else { 255 };
            let w = wx * wy * u64::from(a);
            dst[0] += u64::from(p[0]) * w;
            if N > 2 {
                dst[1] += u64::from(p[1]) * w;
                dst[2] += u64::from(p[2]) * w;
            }
            dst[3] += w;
        };
        // Opaque rows share one vertical weight. Sum their unweighted
        // interior first, then multiply once per channel and span.
        if (N == 1 || N == 3) && self.last > self.first + 1 {
            let mut inner = [0u64; 3];
            for p in &src[self.first + 1..self.last] {
                for k in 0..N {
                    inner[k] += u64::from(p[k]);
                }
            }
            let factor = 255 * wy;
            for k in 0..N {
                dst[k] += (u64::from(src[self.first][k]) * self.left
                    + u64::from(src[self.last][k]) * self.right
                    + inner[k] * 256)
                    * factor;
            }
            dst[3] += self.mass() * factor;
            return;
        }
        add(src[self.first], self.left);
        if self.last > self.first {
            for &p in &src[self.first + 1..self.last] {
                add(p, 256)
            }
            add(src[self.last], self.right);
        }
    }
}

fn average<const N: usize>(s: [u64; 4], norm: f64) -> Pixel {
    let alpha = (s[3] as f64 * norm + 0.5) as u8;
    if alpha == 0 {
        return [0; 4];
    }
    let k = 1. / s[3] as f64;
    let r = (s[0] as f64 * k + 0.5) as u8;
    if N <= 2 {
        [r, r, r, alpha]
    } else {
        [
            r,
            (s[1] as f64 * k + 0.5) as u8,
            (s[2] as f64 * k + 0.5) as u8,
            alpha,
        ]
    }
}

fn reduce<const N: usize>(
    pixels: &[[u8; N]],
    (width, height): (usize, usize),
    (w, h): (usize, usize),
    crop: Crop,
    scratch: bool,
    stop: &dyn Fn() -> bool,
) -> Option<Image> {
    const { assert!(N >= 1 && N <= 4) };
    debug_assert!(0 < w && w <= width && 0 < h && h <= height);
    debug_assert!(crop.x + crop.w <= w && crop.y + crop.h <= h);
    let sx = width as f64 / w as f64;
    let sy = height as f64 / h as f64;
    let norm = 1. / (sx * sy * 65536.);
    let mut out = try_blank(crop.w, crop.h, [0; 4]).ok()?;
    let columns: Vec<_> = if scratch {
        (crop.x..crop.x + crop.w)
            .map(|x| Span::new(x, sx, width))
            .collect()
    } else {
        // A clipped scan can leave exactly one layer free. Recompute
        // the horizontal weights to avoid retaining a second array.
        Vec::new()
    };
    let work = (sx * sy * crop.w as f64) as usize;
    let rows_per_band = (128 * 1024 / work.max(1)).max(1);
    // One destination row can cover millions of texels. Poll at least
    // every ~64K source samples, even when the row is the entire crop.
    let poll_mask = (32768 / (sx * sy).ceil() as usize).next_power_of_two() - 1;
    let jobs = out.pixels.chunks_mut(rows_per_band * crop.w).enumerate();
    crate::formats::image::resample_rows(
        jobs,
        work * crop.h >= 512 * 1024,
        stop,
        |(band, part), stopped| {
            for (j, row) in part.chunks_exact_mut(crop.w).enumerate() {
                let rows = Span::new(crop.y + band * rows_per_band + j, sy, height);
                if stopped() {
                    return Err("Cancelled");
                }
                for (i, dest) in row.iter_mut().enumerate() {
                    let column = columns
                        .get(i)
                        .copied()
                        .unwrap_or_else(|| Span::new(i + crop.x, sx, width));
                    let mut sum = [0; 4];
                    for y in rows.first..=rows.last {
                        if i & poll_mask == 0 && stopped() {
                            return Err("Cancelled");
                        }
                        column.add(&pixels[y * width..][..width], rows.weight(y), &mut sum);
                    }
                    *dest = average::<N>(sum, norm);
                }
            }
            Ok(())
        },
    )
    .ok()?;
    Some(out)
}

/// Convert straight RGBA, opaque RGB or grayscale samples directly
/// into the bounded picture retained by the document.
pub(crate) fn prescale<const N: usize>(
    src: &[[u8; N]],
    size: (usize, usize),
    (w, h): (usize, usize),
    stop: &dyn Fn() -> bool,
) -> Option<Image> {
    reduce(src, size, (w, h), Crop { x: 0, y: 0, w, h }, true, stop)
}

pub(super) enum Source<'a> {
    Color(Cow<'a, Image>),
    Scan(&'a ScanImage),
}

impl<'a> Source<'a> {
    pub(super) fn color(im: &'a Image) -> Self {
        Self::Color(Cow::Borrowed(im))
    }
    fn size(&self) -> (usize, usize) {
        match self {
            Self::Color(im) => (im.width, im.height),
            Self::Scan(im) => (im.width, im.height),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Color(im) => im.pixels.len(),
            Self::Scan(im) => match &im.pixels {
                ScanPixels::Gray(p) => p.len(),
                ScanPixels::GrayAlpha(p) => p.len(),
                ScanPixels::Rgb(p) => p.len(),
            },
        }
    }
}

/// A picture clamps its taps at the edge of the square. A sampled paint
/// is instead transparent beyond its domain, even inside a filled path.
pub(super) struct Texture<'a> {
    src: Source<'a>,
    tex: Matrix,
    smooth: bool,
    visible: Rect,
}
impl Texture<'_> {
    pub(super) fn sample(&self, p: Point, clamp: bool) -> Pixel {
        let q = self.tex.map(p);
        let (w, h) = self.src.size();
        if !clamp && (q.x < 0. || q.y < 0. || q.x >= w as f32 || q.y >= h as f32) {
            return [0; 4];
        }
        // A grazing edge can map the pixel centre arbitrarily far
        // outside the picture. Clamp before forming the neighbour index.
        let x = q.x.clamp(0., w as f32);
        let y = q.y.clamp(0., h as f32);
        match &self.src {
            Source::Color(im) => paint::bitmap(im, x, y, self.smooth, false),
            Source::Scan(im) => {
                paint::bitmap_with((w, h), x, y, self.smooth, false, |i| match &im.pixels {
                    ScanPixels::Gray(p) => {
                        let [g] = p[i];
                        [g, g, g, 255]
                    }
                    ScanPixels::GrayAlpha(p) => {
                        let [g, a] = p[i];
                        [g, g, g, a]
                    }
                    ScanPixels::Rgb(p) => {
                        let [r, g, b] = p[i];
                        [r, g, b, 255]
                    }
                })
            }
        }
    }
}
impl Context<'_> {
    pub(super) fn texture<'a>(
        &mut self,
        dst: &Image,
        m: Matrix,
        src: Source<'a>,
        smooth: bool,
    ) -> Result<Option<Texture<'a>>, ()> {
        let Some(inv) = m.inverse() else {
            return Ok(None);
        };
        let (width, height) = src.size();
        let unit = Rect::new(0., 0., 1., 1.);
        let viewport = Rect::new(0., 0., dst.width as f32, dst.height as f32);
        let r = unit.map(m).intersection(viewport);
        if r.w <= 0. || r.h <= 0. || width == 0 || height == 0 {
            return Ok(None);
        }
        if width > src.len() / height {
            self.skipped += 1;
            return Ok(None);
        }
        let dim = |n: usize, scale: f32| ((scale - 1e-6).ceil() as usize).clamp(1, n);
        let w = dim(width, m.0.hypot(m.1));
        let h = dim(height, m.2.hypot(m.3));
        let mut tex = Matrix::scale(w as f32, h as f32) * inv;
        let mut budget = Budget {
            fuel: &mut self.fuel,
            stop: self.stop,
        };
        let (src, smooth) = if w == width && h == height {
            // At native size and above, use packed samples directly.
            (src, smooth)
        } else {
            // Leave a texel on either side for the bilinear taps.
            let crop = r
                .map(tex)
                .pad(1.)
                .intersection(Rect::new(0., 0., w as f32, h as f32));
            if crop.w <= 0. || crop.h <= 0. {
                return Ok(None);
            }
            let (x, y) = (crop.x as usize, crop.y as usize);
            let crop = Crop {
                x,
                y,
                w: (crop.right().ceil() as usize).min(w).saturating_sub(x),
                h: (crop.bottom().ceil() as usize).min(h).saturating_sub(y),
            };
            if crop.w == 0 || crop.h == 0 {
                return Ok(None);
            }
            let per_column = size_of::<Span>().div_ceil(size_of::<Pixel>());
            let scratch = crop.w * (crop.h + per_column) <= self.room;
            if crop.w * crop.h > self.room {
                self.skipped += 1;
                return Ok(None);
            }
            #[cfg(test)]
            {
                self.remaining = self
                    .remaining
                    .min(self.room - crop.w * (crop.h + if scratch { per_column } else { 0 }));
            }
            let touched =
                |n: usize, count: usize, size: usize| n.min((count * n).div_ceil(size) + 2);
            if !budget.spend(touched(width, crop.w, w) * touched(height, crop.h, h)) {
                return Err(());
            }
            let original = (width, height);
            let size = (w, h);
            let image = match src {
                Source::Color(im) => reduce(&im.pixels, original, size, crop, scratch, self.stop),
                Source::Scan(im) => match &im.pixels {
                    ScanPixels::Gray(p) => reduce(p, original, size, crop, scratch, self.stop),
                    ScanPixels::GrayAlpha(p) => reduce(p, original, size, crop, scratch, self.stop),
                    ScanPixels::Rgb(p) => reduce(p, original, size, crop, scratch, self.stop),
                },
            }
            .ok_or(())?;
            tex = Matrix::translate(-(x as f32), -(y as f32)) * tex;
            (Source::Color(Cow::Owned(image)), true)
        };
        Ok(Some(Texture {
            src,
            tex,
            smooth,
            visible: r,
        }))
    }
    pub(super) fn bitmap(
        &mut self,
        dst: &mut Image,
        node: &Node,
        m: Matrix,
        src: Source<'_>,
        smooth: bool,
    ) -> bool {
        let texture = match self.texture(dst, m, src, smooth) {
            Ok(Some(t)) => t,
            Ok(None) => return true,
            Err(()) => return false,
        };
        let r = texture.visible;
        let mut budget = Budget {
            fuel: &mut self.fuel,
            stop: self.stop,
        };
        let unit = Rect::new(0., 0., 1., 1.);
        let corners = unit.corners().map(|p| m.map(p));
        let axial = m.1 == 0. && m.2 == 0. || m.0 == 0. && m.3 == 0.;
        let left = r.x as usize;
        let right = (r.right().ceil() as usize).min(dst.width);
        for y in r.y as usize..(r.bottom().ceil() as usize).min(dst.height) {
            if !budget.spend(5 * right.saturating_sub(left) + 1) {
                return false;
            }
            let py = y as f32;
            let edges = (!axial)
                .then(|| [0, 1, 2, 3].map(|i| RowEdge::row(corners[i], corners[(i + 1) % 4], py)));
            let dy = r.bottom().min(py + 1.) - r.y.max(py);
            for x in left..right {
                let px = x as f32;
                let coverage = if let Some(edges) = &edges {
                    edges
                        .iter()
                        .flatten()
                        .map(|e| e.area(px))
                        .sum::<f32>()
                        .abs()
                } else {
                    dy * (r.right().min(px + 1.) - r.x.max(px))
                };
                if coverage <= 0. {
                    continue;
                }
                let color = texture.sample(Point::new(px + 0.5, py + 0.5), true);
                node.blend.over(
                    &mut dst.pixels[y * dst.width + x],
                    color,
                    node.opacity * coverage.min(1.),
                );
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_is_checked_inside_a_wide_single_row() {
        let src = vec![[0; 3]; 8192 * 32];
        let seen = std::cell::Cell::new(0);
        let result = prescale(&src, (8192, 32), (1024, 1), &|| {
            seen.set(seen.get() + 1);
            seen.get() >= 50
        });
        assert!(result.is_none());
        assert_eq!(seen.get(), 50);
    }

    #[test]
    fn direct_gray_and_rgb_sampling_match_opaque_rgba_at_every_reduction() {
        let (w, h) = (19, 13);
        let gray: Vec<_> = (0..w * h).map(|i| [(i * 79) as u8]).collect();
        let rgb: Vec<_> = gray.iter().map(|&[v]| [v, v ^ 73, 255 - v]).collect();
        let rgba: Vec<_> = rgb.iter().map(|&[r, g, b]| [r, g, b, 255]).collect();
        for x in 1..=w {
            for y in 1..=h {
                let gray = prescale(&gray, (w, h), (x, y), &|| false).unwrap();
                let rgb = prescale(&rgb, (w, h), (x, y), &|| false).unwrap();
                let rgba = prescale(&rgba, (w, h), (x, y), &|| false).unwrap();
                assert_eq!(rgb.pixels, rgba.pixels);
                for (&[r, _, _, a], p) in rgba.pixels.iter().zip(gray.pixels) {
                    assert_eq!(p, [r, r, r, a]);
                }
            }
        }
        let seen = std::cell::Cell::new(0);
        assert!(
            prescale(&rgb, (w, h), (1, 1), &|| {
                seen.set(seen.get() + 1);
                seen.get() >= 3
            })
            .is_none()
        );
        assert_eq!(seen.get(), 3);
    }
}
