//! Large JPEG view. Zoom and crop live in the original file's upright
//! coordinates, independently of which decode currently supplies the pixels.
use super::{Document, Place};
use crate::{
    dialog::Rect,
    formats::image::{Image, jpeg_fit_scale},
    picture::Action,
};

pub(crate) type Size = (usize, usize);
const PAYLOAD: usize = 1_200_000;
pub(crate) fn opening(full: Size) -> usize {
    let (w, h) = full;
    [8, 4, 2]
        .into_iter()
        .find(|&d| w.div_ceil(d) * h.div_ceil(d) >= PAYLOAD)
        .unwrap_or(1)
        .max(jpeg_fit_scale(full))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub area: Rect,
    pub source: Rect,
    pub pixels: Size,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Photo {
    pub full: Size,
    pub den: usize,
    first: usize,
    pub crop: Option<Rect>,
    pub refinements: u8,
    pub failed: bool,
    pub pending: Option<Action>,
    /// A tool was selected while the full JPEG was being read. Vector edits
    /// may proceed, but no operation can bake or export the preview.
    pub annotating: bool,
    pub invalid_dimensions: bool,
}

fn entire((w, h): Size) -> Rect {
    Rect { x: 0, y: 0, w, h }
}
fn round(v: f64) -> usize {
    v.round_ties_even() as usize
}

impl Photo {
    pub fn new(full: Size, den: usize) -> Self {
        Self {
            full,
            den,
            first: den,
            crop: None,
            refinements: 0,
            failed: false,
            pending: None,
            annotating: false,
            invalid_dimensions: false,
        }
    }
    pub fn finest(&self) -> usize {
        jpeg_fit_scale(self.full)
    }
    pub fn current(&self) -> Rect {
        self.crop.unwrap_or_else(|| entire(self.full))
    }
    // A partial sample at the far edge counts as a whole one. Interior
    // boundaries round by the actual IDCT denominator, not a width ratio.
    pub fn source(&self) -> Rect {
        let edge = |x: usize, n: usize| {
            if x >= n {
                n.div_ceil(self.den)
            } else {
                (2 * x + self.den) / (2 * self.den)
            }
        };
        let axis = |x, n, w| {
            let a = edge(x, w).min(w.div_ceil(self.den) - 1);
            (a, edge(x + n, w).saturating_sub(a).max(1))
        };
        let r = self.current();
        let (x, w) = axis(r.x, r.w, self.full.0);
        let (y, h) = axis(r.y, r.h, self.full.1);
        Rect { x, y, w, h }
    }
    /// Fit into cell boundaries before limiting the size of the transmitted
    /// raster. Kitty can stretch that image back into the same placement.
    pub fn placement(&self, (cols, rows): Size, (cw, ch): Size) -> Placement {
        let r = self.current();
        let mut scale =
            (cols as f64 * cw as f64 / r.w as f64).min(rows as f64 * ch as f64 / r.h as f64);
        if self.crop.is_none() {
            scale = scale.min(1.)
        }
        let w = round(r.w as f64 * scale / cw as f64).clamp(1, cols);
        let h = round(r.h as f64 * scale / ch as f64).clamp(1, rows);
        let area = Rect {
            x: (cols - w) / 2,
            y: (rows - h) / 2,
            w,
            h,
        };
        let (a, b) = ((w * cw) as f64, (h * ch) as f64);
        let cap = (PAYLOAD as f64 / (a * b))
            .sqrt()
            .min(1.)
            .min(r.w as f64 / a)
            .min(r.h as f64 / b);
        let (mut x, mut y) = (round(a * cap).max(1), round(b * cap).max(1));
        let source = self.source();
        let k = (source.w as f64 / x as f64).min(source.h as f64 / y as f64);
        if k < 1. {
            x = round(x as f64 * k).clamp(1, source.w);
            y = round(y as f64 * k).clamp(1, source.h);
        }
        Placement {
            area,
            source,
            pixels: (x, y),
        }
    }
    pub fn need(&self, view: Size, cell: Option<Size>) -> usize {
        if self.pending.is_some() || self.annotating {
            return self.finest();
        }
        // Measure the requested payload before shrinking it to the current
        // decode, or a coarse image could never request its replacement.
        let (pw, ph) = if let Some(cell) = cell {
            Self { den: 1, ..*self }.placement(view, cell).pixels
        } else {
            let rect = self.cell_fit(view, None);
            (rect.w, rect.h)
        };
        let r = self.current();
        let suitable = [8, 4, 2]
            .into_iter()
            .find(|&d| r.w * 16 >= pw * d * 15 && r.h * 16 >= ph * d * 15)
            .unwrap_or(1);
        suitable.max(self.finest())
    }
    fn aspect(cell: Option<Size>) -> f64 {
        cell.map_or(1., |(w, h)| (h as f64 / (2 * w) as f64).clamp(0.7, 1.6))
    }
    /// Vertical coordinates here count half blocks.
    pub fn cell_fit(&self, (cols, rows): Size, cell: Option<Size>) -> Rect {
        let cap = cell
            .filter(|_| self.crop.is_none())
            .map(|(cw, _)| 1. / cw as f64);
        self.fit_cells((cols, rows), Self::aspect(cell), cap)
    }
    fn fit_cells(&self, (cols, rows): Size, aspect: f64, cap: Option<f64>) -> Rect {
        let r = self.current();
        let mut scale = (cols as f64 / r.w as f64).min((2 * rows) as f64 * aspect / r.h as f64);
        if let Some(cap) = cap {
            scale = scale.min(cap);
        }
        let w = round(r.w as f64 * scale).clamp(1, cols);
        let h = round(r.h as f64 * scale / aspect).clamp(1, 2 * rows);
        Rect {
            x: (cols - w) / 2,
            y: (2 * rows - h) / 2,
            w,
            h,
        }
    }
    pub fn wheel(&mut self, view: Size, cell: Option<Size>, (col, row): Size, inside: bool) {
        let (fw, fh) = self.full;
        let r = self.current();
        let fit = self.cell_fit(view, cell);
        let original = Self {
            crop: None,
            ..*self
        }
        .cell_fit(view, cell);
        let s = fit.w as f64 / r.w as f64;
        let base = original.w as f64 / fw as f64;
        let max = base.max(view.0 as f64 / 4.);
        if inside && s >= max {
            return;
        }
        let scale = if inside {
            (s * 1.25).min(max)
        } else {
            s / 1.25
        };
        if scale <= base * 1.0001 {
            self.crop = None;
            return;
        }
        let aspect = Self::aspect(cell);
        let axis =
            |full: usize, start: usize, len: usize, px: f64, at: usize, shown: usize, unit: f64| {
                let cursor = start as f64
                    + ((px - at as f64) * len as f64 / shown as f64).clamp(0., len as f64);
                let n = round(unit / scale).clamp(1, full);
                let pos = round(cursor - px / scale).min(full - n);
                (pos, n)
            };
        let (x, w) = axis(fw, r.x, r.w, col as f64 + 0.5, fit.x, fit.w, view.0 as f64);
        let y0 = (2 * row + 1) as f64;
        let y1 =
            r.y as f64 + ((y0 - fit.y as f64) * r.h as f64 / fit.h as f64).clamp(0., r.h as f64);
        let h = round((2 * view.1) as f64 * aspect / scale).clamp(1, fh);
        let y = round(y1 - y0 * aspect / scale).min(fh - h);
        self.crop = Some(Rect { x, y, w, h });
    }
    pub fn pan(&mut self, view: Size, dx: isize, dy: isize) {
        let Some(r) = &mut self.crop else {
            return;
        };
        let axis = |from: usize, delta: isize, n: usize, cells: usize, limit: usize| {
            from.saturating_add_signed(delta.saturating_mul(n.div_ceil(cells) as isize))
                .min(limit - n)
        };
        r.x = axis(r.x, dx, r.w, view.0, self.full.0);
        r.y = axis(r.y, dy, r.h, view.1, self.full.1);
    }
    // A photo crop needs four original pixel coordinates. A tagged
    // reading position keeps bookmarks, persisted places and navigation
    // using one format. Older cell offsets fall back to fit for large JPEGs.
    pub fn place(&self, zoom: i8) -> Option<Place> {
        let r = self.crop?;
        let packed = [r.w, r.h, r.x, r.y]
            .into_iter()
            .fold(0u64, |a, n| (a << 16) | n as u64);
        Some(Place {
            unit: 65536 + zoom.clamp(1, 3) as usize,
            line: packed.try_into().ok()?,
            ..Default::default()
        })
    }
    pub fn restore(&mut self, place: Place) -> i8 {
        self.crop = None;
        if !(65537..=65539).contains(&place.unit) {
            return 0;
        }
        let v = place.line as u64;
        let [w, h, x, y] = [48, 32, 16, 0].map(|n| ((v >> n) & 65535u64) as usize);
        if w == 0 || h == 0 || x + w > self.full.0 || y + h > self.full.1 {
            return 0;
        }
        self.crop = Some(Rect { x, y, w, h });
        (place.unit - 65536) as i8
    }
    pub fn box_zoom(
        &mut self,
        view: Size,
        cell: Option<Size>,
        a: crate::vector::Point,
        b: crate::vector::Point,
    ) {
        let fit = self.cell_fit(view, cell);
        let src = self.current();
        let (cw, ch) = cell.unwrap_or((8, 16));
        let axis = |a: f32, b: f32, unit: f64, start: usize, n: usize, span: usize| {
            let edge = |v: f32| {
                round(((v as f64 / unit - start as f64) / n as f64).clamp(0., 1.) * span as f64)
            };
            let x = edge(a.min(b)).min(span - 1);
            (x, edge(a.max(b)).saturating_sub(x).max(1))
        };
        let (dx, w) = axis(a.x, b.x, cw as f64, fit.x, fit.w, src.w);
        let (dy, h) = axis(a.y, b.y, ch as f64 / 2., fit.y, fit.h, src.h);
        self.crop = Some(Rect {
            x: src.x + dx,
            y: src.y + dy,
            w,
            h,
        });
    }
    pub fn actual(&mut self, view: Size, cell: Option<Size>, width: bool) {
        let (fw, fh) = self.full;
        let (cw, ch) = cell.unwrap_or((1, 2));
        let w = if width { fw } else { (view.0 * cw).min(fw) };
        let h = if width {
            round(fw as f64 * (view.1 * ch) as f64 / (view.0 * cw) as f64).clamp(1, fh)
        } else {
            (view.1 * ch).min(fh)
        };
        self.crop = Some(Rect {
            x: (fw - w) / 2,
            y: 0,
            w,
            h,
        });
    }
}

impl Document {
    /// Keep the decode scale for annotations and undo even after Save As.
    /// Only the original source needs protection from a reduced write.
    pub(crate) fn reduced_source(&self) -> bool {
        self.photo.as_ref().is_some_and(|p| p.failed || p.den > 1)
            && !self.picture.as_ref().is_some_and(|edit| edit.written)
    }
    pub(crate) fn track_photo(&mut self, full: Size, den: usize) -> Result<(), &'static str> {
        if self.image.as_ref().is_none_or(|img| {
            (img.width, img.height) != (full.0.div_ceil(den), full.1.div_ceil(den))
        }) {
            return Err("JPEG dimensions changed while reading");
        }
        self.photo = Some(Box::new(Photo::new(full, den)));
        Ok(())
    }
    pub(crate) fn park_photo(&mut self) {
        // Text is already user input. A partial pointer gesture has no
        // release once the document no longer owns the canvas.
        if let Some(edit) = self.picture.as_mut() {
            edit.cancel_panel_drag();
            edit.hover = None;
            edit.place_text();
            if edit.dragging && !edit.cropping {
                edit.cancel();
            }
        }
        let Some(p) = self.photo.as_mut() else {
            return;
        };
        p.pending = None;
        p.refinements = 0;
        if p.den == p.first || self.picture.as_ref().is_some_and(|state| state.pinned()) {
            return;
        }
        let Some(img) = self.image.as_mut() else {
            return;
        };
        let k = p.first / p.den;
        let (width, height) = (img.width.div_ceil(k), img.height.div_ceil(k));
        let mut pixels = Vec::with_capacity(width * height);
        for y in (0..img.height).step_by(k) {
            for x in (0..img.width).step_by(k) {
                pixels.push(img.box_mean(x, (x + k).min(img.width), y, (y + k).min(img.height)));
            }
        }
        *img = Image {
            width,
            height,
            pixels,
            mode: img.mode,
            zoom: img.zoom,
            x: img.x,
            y: img.y,
            kind: img.kind,
        }
        .into();
        p.den = p.first;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const VIEW: Size = (119, 37);
    const CELL: Size = (8, 16);

    #[test]
    fn original_28mp_wheel_trace_and_right_edge_rounding() {
        assert_eq!(opening((6000, 4753)), 4);
        assert_eq!(opening((4096, 4096)), 2);
        assert_eq!(opening((1280, 1014)), 1);
        let mut p = Photo::new((6000, 4753), 4);
        assert_eq!(p.placement(VIEW, CELL).pixels, (744, 592));
        for _ in 0..7 {
            assert!(p.need(VIEW, Some(CELL)) > 1);
            p.wheel(VIEW, Some(CELL), (59, 18), true);
        }
        assert_eq!(p.need(VIEW, Some(CELL)), 1);
        assert_eq!(
            p.current(),
            Rect {
                x: 2219,
                y: 1874,
                w: 1614,
                h: 1003
            }
        );
        let before = p.source();
        assert_eq!(
            before,
            Rect {
                x: 555,
                y: 469,
                w: 403,
                h: 250
            }
        );
        p.den = 1;
        assert_eq!(p.placement(VIEW, CELL).pixels, (952, 592));
        p.den = 4;
        p.crop = Some(Rect {
            x: 5999,
            y: 4752,
            w: 1,
            h: 1,
        });
        assert_eq!(
            p.source(),
            Rect {
                x: 1499,
                y: 1188,
                w: 1,
                h: 1
            }
        );
    }

    #[test]
    fn bookmark_coordinates_validate_and_round_trip_at_different_scales() {
        let mut p = Photo::new((6000, 4753), 1);
        p.wheel(VIEW, Some(CELL), (18, 3), true);
        let encoded = p.place(3).unwrap();
        let mut q = Photo::new(p.full, 4);
        assert_eq!(
            q.restore(Place::parse(&format!("{}:{}", encoded.unit, encoded.line)).unwrap()),
            3
        );
        assert_eq!(p.crop, q.crop);
        assert_eq!(
            q.restore(Place {
                unit: 65539,
                line: usize::MAX,
                ..Default::default()
            }),
            0
        );
        assert!(q.crop.is_none());
        assert_eq!(Photo::new((40, 40), 1).restore(encoded), 0);
    }
    #[test]
    fn crop_and_payload_do_not_escape_the_decode() {
        for (w, h) in [
            (5999, 4751),
            (1, 40000),
            (40000, 2),
            (6400, 6400),
            (997, 39991),
        ] {
            let mut p = Photo::new((w, h), opening((w, h)));
            for i in 0..125 {
                let v = (1 + i * 31 % 151, 1 + i * 13 % 57);
                p.wheel(v, Some(CELL), (i % v.0, (i / 2) % v.1), i % 4 != 2);
                p.pan(v, i as isize % 9 - 4, i as isize % 5 - 2);
                let g = p.placement(v, CELL);
                let r = g.source;
                assert!(
                    r.w > 0
                        && r.h > 0
                        && r.x + r.w <= w.div_ceil(p.den)
                        && r.y + r.h <= h.div_ceil(p.den)
                );
                assert!(g.pixels.0 <= r.w && g.pixels.1 <= r.h);
                assert!(g.area.x + g.area.w <= v.0 && g.area.y + g.area.h <= v.1);
            }
        }
    }
    #[test]
    fn parking_a_refined_photo_discards_the_full_raster_and_keeps_the_crop() {
        let mut d = Document::default();
        let mut p = Photo::new((5, 3), 2);
        p.den = 1;
        p.refinements = 1;
        p.crop = Some(Rect {
            x: 1,
            y: 1,
            w: 3,
            h: 1,
        });
        d.photo = Some(Box::new(p));
        d.image = Some(
            Image {
                kind: "JPEG",
                width: 5,
                height: 3,
                pixels: (0..15).map(|v| [v; 4]).collect(),
                zoom: 3,
                x: 0,
                y: 0,
                mode: crate::formats::image::Mode::Auto,
            }
            .into(),
        );
        d.park_photo();
        let image = d.image.as_ref().unwrap();
        assert_eq!((image.width, image.height), (3, 2));
        assert_eq!(
            image.pixels,
            [[3; 4], [5; 4], [6; 4], [10; 4], [12; 4], [14; 4]]
        );
        let q = d.photo.as_ref().unwrap();
        assert_eq!((q.den, q.refinements, q.crop), (2, 0, p.crop));
        assert!(d.track_photo((9, 9), 2).is_err());
    }
}

#[cfg(test)]
#[path = "../../tests/original/fit.rs"]
pub(crate) mod original_fit;
