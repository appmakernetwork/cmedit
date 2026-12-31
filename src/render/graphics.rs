//! Pixel overlays for images. Graphical menus are placed above the
//! picture. A cell-only popup falls back to the complete cell model.
use super::transport::{self, Command, Transport};
use crate::{
    caps::Protocol,
    editor::Editor,
    formats::image::{Image, Mode, fit_samples},
};
use crate::{formats::deflate::Packed, picture::retouch::Live};
use std::{borrow::Cow, fmt::Write};
mod animation;
pub(super) use animation::Deferred;
use animation::Upload;
mod sprites;
mod tools;
pub(super) use sprites::{Icon, Sprites};
pub(super) use tools::Tools;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placement {
    protocol: Protocol,
    vector: bool,
    frame: usize,
    photo: Option<crate::document::photo::Placement>,
    upload: Upload,
    doc: u64,
    generation: u64,
    overlay: u64,
    drag: Option<crate::dialog::Rect>,
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    cell_w: usize,
    cell_h: usize,
    pan_x: usize,
    pan_y: usize,
    full_w: usize,
    full_h: usize,
}
pub(super) const DELETE: &str = "\x1b_Ga=d,d=A\x1b\\";

pub(super) struct Samples<'a> {
    img: &'a Image,
    columns: Vec<usize>,
    rows: Vec<usize>,
    photo: Option<crate::dialog::Rect>,
}

impl Samples<'_> {
    pub(super) fn len(&self) -> usize {
        self.columns.len() * self.rows.len()
    }
    pub(super) fn pixels(&self) -> impl Iterator<Item = [u8; 4]> + '_ {
        // For photographs the next sample starts at this box's far
        // edge. Magnification still takes at least one source pixel.
        self.rows.iter().enumerate().flat_map(move |(row, &y)| {
            let end = self.photo.map(|r| {
                self.rows
                    .get(row + 1)
                    .copied()
                    .unwrap_or(r.y + r.h)
                    .max(y + 1)
            });
            self.columns
                .iter()
                .enumerate()
                .map(move |(col, &x)| match (self.photo, end) {
                    (Some(r), Some(y1)) => {
                        let x1 = self
                            .columns
                            .get(col + 1)
                            .copied()
                            .unwrap_or(r.x + r.w)
                            .max(x + 1);
                        self.img.box_mean(x, x1, y, y1)
                    }
                    _ => self.img.pixels[y * self.img.width + x],
                })
        })
    }
}

impl Placement {
    pub(super) fn active(e: &Editor) -> Option<Self> {
        let img = e.overlay_image()?;
        let (protocol, cell_w, cell_h) = e.overlay_protocol(img)?;
        let l = e.layout();
        let (cw, ch) = (l.view.width, l.view.height);
        // Vector workers have already cropped the scene. The target
        // describes the physical box even if its raster was downsampled.
        let g = if let Some(v) = e.doc().vector.as_ref().filter(|v| v.visible) {
            let (width, height) = if v.pages.as_ref().is_some_and(|p| p.width) {
                (cw, ch)
            } else {
                let target = v.pixels.as_ref()?.target;
                (target.width / cell_w, target.height / cell_h)
            };
            crate::formats::image::Geometry {
                width,
                height,
                left: 0,
                top: 0,
            }
        } else {
            img.pixel_geometry(cw, ch, cell_w, cell_h)
        };
        let photo = e
            .doc()
            .photo
            .as_ref()
            .filter(|_| !e.doc().picture.as_ref().is_some_and(|p| p.pinned()))
            .map(|p| p.placement((cw, ch), (cell_w, cell_h)));
        let (w, h) = photo.map_or((cw.min(g.width), ch.min(g.height)), |p| {
            (p.area.w, p.area.h)
        });
        Some(Self {
            protocol,
            photo,
            vector: e.doc().showing_vector() && !e.doc().pages().is_some_and(|p| p.width),
            frame: e.doc().playing().map_or(0, |a| a.index()),
            upload: Upload::for_editor(e),
            doc: e.doc().id,
            generation: if e.doc().showing_vector() {
                if let Some(p) = e.doc().pages().filter(|p| p.width) {
                    p.sheet.as_ref()?.serial
                } else {
                    e.doc().vector.as_ref()?.pixels.as_ref()?.serial
                }
            } else {
                e.doc().picture.as_ref().map_or(0, |p| p.generation)
            },
            overlay: if protocol == Protocol::Sixel {
                e.doc().pages().map_or_else(
                    || e.doc().picture.as_ref().map_or(0, |p| p.overlay),
                    |p| p.version,
                )
            } else {
                0
            },
            drag: if protocol == Protocol::Sixel {
                super::pages::drag(e)
            } else {
                None
            },
            x: l.left + (cw - w) / 2,
            y: l.top + (ch - h) / 2,
            w,
            h,
            cell_w,
            cell_h,
            pan_x: g.left,
            pan_y: g.top,
            full_w: g.width,
            full_h: g.height,
        })
    }
    pub(super) fn native_rect(self) -> crate::dialog::Rect {
        crate::dialog::Rect {
            x: self.x * self.cell_w,
            y: self.y * self.cell_h,
            w: self.w * self.cell_w,
            h: self.h * self.cell_h,
        }
    }
    pub(super) fn raster(
        self,
        img: &Image,
        picture: Option<&crate::picture::Picture>,
        live: Option<&Live>,
    ) -> Image {
        if let Some(pic) = picture {
            return Self {
                protocol: Protocol::Sixel,
                ..self
            }
            .composite(img, pic, false, live);
        }
        let r = self.native_rect();
        let mut surface = super::strips::empty(r.w, r.h);
        for (y, row) in surface.pixels.chunks_exact_mut(r.w).enumerate() {
            for (x, p) in row.iter_mut().enumerate() {
                *p = self.pixel(img, x, y)
            }
        }
        surface
    }
    pub(super) fn kitty(self) -> bool {
        self.protocol == Protocol::Kitty
    }
    fn raster_size(self) -> (usize, usize) {
        let (w, h) = (self.w * self.cell_w, self.h * self.cell_h);
        if self.kitty() {
            fit_samples(
                w,
                h,
                if self.vector {
                    crate::caps::VECTOR_PIXELS
                } else {
                    crate::caps::STILL_PIXELS
                },
            )
        } else {
            (w, h)
        }
    }
    fn pixel(self, img: &Image, x: usize, y: usize) -> [u8; 4] {
        self.sample(img, x, y, self.w * self.cell_w, self.h * self.cell_h)
    }
    fn sample(self, img: &Image, x: usize, y: usize, w: usize, h: usize) -> [u8; 4] {
        if let Some(p) = self.photo {
            return img.sample_box(p.source, x, y, w, h);
        }
        let (sx, sy) = self.source_pixel(img, x, y, w, h);
        img.pixels[sy * img.width + sx]
    }

    /// Map the centre of an upload sample through the visible cell crop
    /// to the original image. Avoid rounding the pan to an upload pixel.
    fn source_pixel(self, img: &Image, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
        let axis = |i: usize, out: usize, pan: usize, view: usize, full: usize, n: usize| {
            let at = 2 * pan as u64 * out as u64 + (2 * i as u64 + 1) * view as u64;
            (at * n as u64 / (2 * full as u64 * out as u64)) as usize
        };
        let sx = axis(x, w, self.pan_x, self.w, self.full_w, img.width);
        let sy = axis(y, h, self.pan_y, self.h, self.full_h, img.height);
        (sx, sy)
    }

    /// Kitty needs only the cell-aligned rectangle containing the stroke.
    /// Pan is relative to the entire image, including the clipped part.
    fn brush_placement(self, img: &Image, live: &Live) -> Option<Self> {
        let axis = |lo: usize, n: usize, size: usize, pan: usize, full: usize, view: usize| {
            let start = lo * full / size;
            let end = ((lo + n) * full).div_ceil(size);
            let left = start.max(pan);
            let right = end.min(pan + view);
            (left < right).then(|| (left - pan, left, right - left))
        };
        let r = live.bounds;
        let (dx, pan_x, w) = axis(r.x, r.w, img.width, self.pan_x, self.full_w, self.w)?;
        let (dy, pan_y, h) = axis(r.y, r.h, img.height, self.pan_y, self.full_h, self.h)?;
        Some(Self {
            x: self.x + dx,
            y: self.y + dy,
            pan_x,
            pan_y,
            w,
            h,
            ..self
        })
    }

    /// Only composite visible pixels. Even a zoomed-in drawing on a 16 MP
    /// photograph is bounded by the size of the viewport.
    fn composite(
        self,
        img: &Image,
        p: &crate::picture::Picture,
        draft: bool,
        live: Option<&Live>,
    ) -> Image {
        use crate::picture::{Point, Shape, paint::Canvas};
        let (w, h) = self.raster_size();
        let pixels = if draft {
            vec![[0; 4]; w * h]
        } else {
            (0..h)
                .flat_map(|y| (0..w).map(move |x| self.sample(img, x, y, w, h)))
                .collect()
        };
        let mut surface = Image {
            width: w,
            height: h,
            pixels,
            mode: Mode::Auto,
            kind: "Preview",
            zoom: 0,
            x: 0,
            y: 0,
        };
        // The base, annotations and draft must use the same sub-pixel
        // cell size even when a terminal stretches a bounded upload.
        let (cw, ch) = (w as f32 / self.w as f32, h as f32 / self.h as f32);
        let scale = Point::new(
            self.full_w as f32 * cw / img.width as f32,
            self.full_h as f32 * ch / img.height as f32,
        );
        let pan = Point::new(self.pan_x as f32 * cw, self.pan_y as f32 * ch);
        // Zoomed in, draw at the picture's own resolution and enlarge it,
        // so each image pixel shows exactly what will be saved.
        let snap = (scale.x > 1. || scale.y > 1.) && self.photo.is_none();
        let shapes = |surface: &mut Image, shapes: &mut dyn Iterator<Item = &Shape>| {
            if !snap {
                let mut c = Canvas::new(surface);
                c.view(scale, pan);
                shapes.for_each(|s| c.shape(s, None));
                return;
            }
            let (x0, y0) = self.source_pixel(img, 0, 0, w, h);
            let (x1, y1) = self.source_pixel(img, w - 1, h - 1, w, h);
            let (lw, lh) = (x1 + 1 - x0, y1 + 1 - y0);
            let mut layer = Image {
                width: lw,
                height: lh,
                pixels: vec![[0; 4]; lw * lh],
                mode: Mode::Auto,
                kind: "Preview",
                zoom: 0,
                x: 0,
                y: 0,
            };
            let mut c = Canvas::new(&mut layer);
            c.view(Point::new(1., 1.), Point::new(x0 as f32, y0 as f32));
            let mut any = false;
            for s in shapes {
                c.shape(s, None);
                any = true
            }
            if !any {
                return;
            }
            for (y, row) in surface.pixels.chunks_exact_mut(w).enumerate() {
                for (x, dest) in row.iter_mut().enumerate() {
                    let (sx, sy) = self.source_pixel(img, x, y, w, h);
                    Canvas::over(dest, layer.pixels[(sy - y0) * lw + sx - x0]);
                }
            }
        };
        if !draft {
            shapes(
                &mut surface,
                &mut p
                    .layers
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| Some(i) != p.replacing)
                    .map(|(_, s)| &**s),
            );
        }
        if (draft || !self.kitty())
            && let Some(brush) = live
        {
            for (y, row) in surface.pixels.chunks_exact_mut(w).enumerate() {
                for (x, dest) in row.iter_mut().enumerate() {
                    let (sx, sy) = self.source_pixel(img, x, y, w, h);
                    if let Some(pixel) = brush.pixel(sx, sy) {
                        if brush.tint && !draft {
                            Canvas::over(dest, pixel);
                        } else {
                            *dest = pixel;
                        }
                    }
                }
            }
        } else if (draft || !self.kitty())
            && let Some(s) = p.draft.as_ref()
        {
            if p.cropping {
                let mut c = Canvas::new(&mut surface);
                c.view(scale, pan);
                c.crop_frame(crate::picture::Frame::new(img, s, p.angle))
            } else {
                shapes(&mut surface, &mut std::iter::once(s))
            }
        }
        surface
    }
    pub(super) fn preview(
        self,
        img: &Image,
        p: &crate::picture::Picture,
        live: Option<&Live>,
        tx: &mut Transport,
        out: &mut String,
    ) {
        let area = if let Some(brush) = live {
            let Some(sub) = self.brush_placement(img, brush) else {
                return;
            };
            sub
        } else {
            self
        };
        let surface = area.composite(img, p, true, live);
        tx.upload(out, 99970, &surface);
        let _ = write!(
            out,
            "\x1b7\x1b[{};{}H\x1b_Ga=p,q=2,C=1,i=99970,p=1,c={},r={},z=2\x1b\\\x1b8",
            area.y + 1,
            area.x + 1,
            area.w,
            area.h
        );
    }
    pub(super) fn draw<'a>(
        self,
        (img, packed): (&'a Image, &'a Packed),
        e: &'a Editor,
        live: Option<&Live>,
        tx: &mut Transport,
        out: &mut String,
        stream: Option<&mut Vec<transport::Inline<'a>>>,
    ) {
        if self.upload != Upload::Still {
            self.draw_animation(img, e, tx, out, stream);
        } else if !self.kitty()
            && (self.drag.is_some()
                || e.doc()
                    .pages()
                    .is_some_and(|p| !p.selection.boxes.is_empty()))
        {
            let (w, h) = (self.w * self.cell_w, self.h * self.cell_h);
            let mut surface = Image {
                width: w,
                height: h,
                pixels: (0..h)
                    .flat_map(|y| (0..w).map(move |x| self.pixel(img, x, y)))
                    .collect(),
                mode: Mode::Auto,
                kind: "Selection",
                zoom: 0,
                x: 0,
                y: 0,
            };
            let l = e.layout();
            super::pages::burn(
                e,
                &mut surface,
                (self.x - l.left) * self.cell_w,
                (self.y - l.top) * self.cell_h,
            );
            Self {
                pan_x: 0,
                pan_y: 0,
                full_w: self.w,
                full_h: self.h,
                ..self
            }
            .draw_base(&surface, &Packed::Untried, tx, out);
        } else if let Some(p) = e.doc().picture.as_deref()
            && (!p.layers.is_empty() || !self.kitty() && (p.draft.is_some() || live.is_some()))
        {
            let surface = self.composite(img, p, false, live);
            Self {
                pan_x: 0,
                pan_y: 0,
                full_w: self.w,
                full_h: self.h,
                ..self
            }
            .draw_base(&surface, &Packed::Untried, tx, out);
        } else {
            self.base(img, packed, tx, out, stream);
        }
    }
    fn draw_base(self, img: &Image, packed: &Packed, tx: &mut Transport, out: &mut String) {
        self.base(img, packed, tx, out, None);
    }
    fn base<'a>(
        self,
        img: &'a Image,
        packed: &'a Packed,
        tx: &mut Transport,
        out: &mut String,
        stream: Option<&mut Vec<transport::Inline<'a>>>,
    ) {
        let _ = write!(out, "\x1b7\x1b[{};{}H", self.y + 1, self.x + 1);
        let (w, h) = self.raster_size();
        match self.protocol {
            Protocol::Kitty => {
                let (w, h) = self.photo.map_or((w, h), |p| p.pixels);
                tx.begin(1, w, h);
                let command = Command::Display(self.w, self.h);
                if let Some(stream) = stream
                    && w * h >= 16384
                {
                    if let Some(packet) = self.inline(img, (w, h), packed, command, tx, out) {
                        stream.push(transport::Inline {
                            offset: out.len(),
                            source: transport::Source::Ready(packet),
                        });
                    }
                } else {
                    self.kitty_payload(img, (w, h), packed, command, tx, out);
                }
            }
            Protocol::Sixel => {
                if let Some(parts) = stream
                    && w * h >= 16384
                {
                    parts.push(transport::Inline {
                        offset: out.len(),
                        source: transport::Source::Sixel(self.samples(img, w, h)),
                    });
                } else {
                    self.sixel(img, out, w, h);
                }
            }
        }
        out.push_str("\x1b8");
    }
    fn direct(self, img: &Image, w: usize, h: usize) -> bool {
        self.photo.is_none()
            && self.pan_x == 0
            && self.pan_y == 0
            && self.full_w == self.w
            && self.full_h == self.h
            && (img.width, img.height) == (w, h)
    }
    // Direct images already have an immutable backing store. For a
    // zoomed or fitted image, only build a second raster if a negotiated
    // transport needs one. Raw Kitty also works with a single chunk.
    fn inline<'a>(
        self,
        img: &'a Image,
        (w, h): (usize, usize),
        packed: &'a Packed,
        command: Command,
        tx: &mut Transport,
        out: &mut String,
    ) -> Option<transport::Packet<'a>> {
        let mut samples = None;
        let ready = if self.direct(img, w, h) {
            Some((Cow::Borrowed(img.pixels.as_flattened()), packed))
        } else {
            let map = samples.insert(self.samples(img, w, h));
            let mut pixels = Vec::new();
            if tx.enabled() && pixels.try_reserve_exact(w * h).is_ok() {
                pixels.extend(map.pixels());
                Some((Cow::Owned(pixels.into_flattened()), &Packed::Untried))
            } else {
                None
            }
        };
        let data = if let Some((pixels, packed)) = ready
            && let Ok(bytes) = tx.begin_packet(pixels, packed, (w, h), command, out)
        {
            transport::Body::Bytes(bytes?)
        } else {
            let source = samples.unwrap_or_else(|| self.samples(img, w, h));
            if tx.zlib
                && let Ok(scratch) = crate::formats::deflate::Bands::new()
            {
                command.write(out, (w, h), None, true);
                tx.mode = "kitty zlib";
                transport::Body::Banded(source, scratch)
            } else {
                command.write(out, (w, h), None, false);
                transport::Body::Samples(source)
            }
        };
        Some(transport::Packet {
            frame: command.frame(),
            data,
        })
    }

    fn samples(self, img: &Image, w: usize, h: usize) -> Samples<'_> {
        // Every row of a cropped image shares the same column mapping.
        let (columns, rows) = if let Some(photo) = self.photo {
            let r = photo.source;
            (
                (0..w).map(|x| r.x + x * r.w / w).collect(),
                (0..h).map(|y| r.y + y * r.h / h).collect(),
            )
        } else {
            (
                (0..w)
                    .map(|x| self.source_pixel(img, x, 0, w, h).0)
                    .collect(),
                (0..h)
                    .map(|y| self.source_pixel(img, 0, y, w, h).1)
                    .collect(),
            )
        };
        Samples {
            img,
            columns,
            rows,
            photo: self.photo.map(|p| p.source),
        }
    }

    fn kitty_payload(
        self,
        img: &Image,
        (w, h): (usize, usize),
        packed: &Packed,
        command: Command,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if self.direct(img, w, h) {
            // The page worker has already rendered at device size.
            tx.send(img.pixels.as_flattened(), packed, (w, h), command, out);
        } else if tx.enabled() {
            // Only negotiated transports need a contiguous sampled raster.
            let samples = self.samples(img, w, h);
            let mut pixels = Vec::with_capacity(w * h);
            pixels.extend(samples.pixels());
            tx.send(
                pixels.as_flattened(),
                &Packed::Untried,
                (w, h),
                command,
                out,
            );
        } else {
            command.write(out, (w, h), None, false);
            let mut chunk = Vec::with_capacity(3072);
            for y in 0..h {
                for x in 0..w {
                    chunk.extend_from_slice(&self.sample(img, x, y, w, h));
                    let last = y + 1 == h && x + 1 == w;
                    if chunk.len() == 3072 || last {
                        transport::chunk(out, &chunk, last, command.frame());
                        chunk.clear()
                    }
                }
            }
        }
    }
    pub(super) fn tile(
        img: &Image,
        r: crate::dialog::Rect,
        cw: usize,
        ch: usize,
        out: &mut String,
    ) {
        let p = Self {
            protocol: Protocol::Sixel,
            vector: false,
            doc: 0,
            frame: 0,
            photo: None,
            upload: Upload::Still,
            generation: 0,
            overlay: 0,
            drag: None,
            x: r.x,
            y: r.y,
            w: r.w,
            h: r.h,
            cell_w: cw,
            cell_h: ch,
            pan_x: 0,
            pan_y: 0,
            full_w: r.w,
            full_h: r.h,
        };
        p.sixel(img, out, r.w * cw, r.h * ch)
    }
    fn sixel(self, img: &Image, out: &mut String, w: usize, h: usize) {
        sixel(out, w, h, |x, y| self.pixel(img, x, y))
    }
}

mod sixel;
pub(super) use sixel::{encode as sixel, stream as stream_sixel};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{Picture, Point, Shape, Style, Tool};

    #[test]
    fn photo_sampling_matches_integer_box_averages_when_cropped_or_enlarged() {
        use crate::dialog::Rect;
        let mut e = Editor::new(32, 90, Default::default());
        e.caps.receive("_Gi=31;OK");
        e.caps.receive("[6;16;8t");
        let mut image = crate::render::strips::empty(79, 65);
        for (i, p) in image.pixels.iter_mut().enumerate() {
            *p = (i as u32).wrapping_mul(1_664_525).to_le_bytes();
        }
        e.doc_mut().load_frames(vec![(image, 0)]);
        let mut p = Placement::active(&e).unwrap();
        let img = e.overlay_image().unwrap();
        let source = Rect {
            x: 7,
            y: 5,
            w: 72,
            h: 60,
        };
        for (w, h) in [(36, 30), (1, 1), (31, 28), (72, 60), (144, 119), (80, 12)] {
            p.photo = Some(crate::document::photo::Placement {
                area: source,
                source,
                pixels: (w, h),
            });
            let map = p.samples(img, w, h);
            let mut actual = map.pixels();
            for y in 0..h {
                for x in 0..w {
                    let mut sums = [0u32; 4];
                    let mut n = 0;
                    let x0 = x * source.w / w;
                    let y0 = y * source.h / h;
                    for sy in y0..((y + 1) * source.h / h).max(y0 + 1) {
                        for sx in x0..((x + 1) * source.w / w).max(x0 + 1) {
                            let pixel = img.pixels[(sy + source.y) * img.width + sx + source.x];
                            for (sum, v) in sums.iter_mut().zip(pixel) {
                                *sum += u32::from(v);
                            }
                            n += 1;
                        }
                    }
                    assert_eq!(actual.next(), Some(sums.map(|sum| (sum / n) as u8)));
                }
            }
            assert_eq!(actual.next(), None);
        }
    }

    #[test]
    fn banded_transfer_preserves_alpha_samples_and_kitty_frame_boundaries() {
        use crate::formats::{deflate::Bands, inflate::zlib};
        use transport::{Body, Inline, Packet, Source, Stats};

        let mut e = Editor::new(32, 90, Default::default());
        e.caps.receive("_Gi=31;OK");
        e.caps.receive("[6;16;8t");
        let mut image = crate::render::strips::empty(565, 307);
        for (i, p) in image.pixels.iter_mut().enumerate() {
            *p = (i as u32).wrapping_mul(1_664_525).to_le_bytes();
        }
        e.doc_mut().load_frames(vec![(image, 0)]);
        let placement = Placement::active(&e).unwrap();
        let img = e.overlay_image().unwrap();
        let size = (437, 211);
        let raw: Vec<_> = (0..size.1)
            .flat_map(|y| {
                (0..size.0).flat_map(move |x| placement.sample(img, x, y, size.0, size.1))
            })
            .collect();
        for cmd in [Command::Display(90, 32), Command::Frame(80)] {
            let samples = placement.samples(img, size.0, size.1);
            let mut header = String::new();
            cmd.write(&mut header, size, None, true);
            let part = Inline {
                offset: header.len(),
                source: Source::Ready(Packet {
                    frame: cmd.frame(),
                    data: Body::Banded(samples, Bands::new().unwrap()),
                }),
            };
            let mut out = Vec::new();
            let n = transport::write_frame(
                header.as_bytes(),
                vec![part],
                &mut Stats::default(),
                &mut out,
            )
            .unwrap();
            assert_eq!(n, out.len());
            let wire = std::str::from_utf8(&out).unwrap();
            let mut packets = wire.split_terminator("\x1b\\").peekable();
            let mut compressed = vec![];
            let mut prefix = header.as_str();
            while let Some(packet) = packets.next() {
                let last = packets.peek().is_none();
                let (m, data) = packet
                    .strip_prefix(prefix)
                    .unwrap()
                    .split_once(';')
                    .unwrap();
                assert_eq!(m, if last { "m=0" } else { "m=1" });
                assert!(data.len() <= 4096 && (last || data.len() == 4096));
                crate::encoding::append64(data, &mut compressed).unwrap();
                prefix = if cmd.frame() {
                    "\x1b_Ga=f,q=2,"
                } else {
                    "\x1b_G"
                };
            }
            assert!(compressed.len() > 64 * 1024);
            assert!(zlib(&compressed, raw.len()).unwrap() == raw);
        }
    }

    #[test]
    fn large_kitty_crop_shares_one_transform_for_pixels_draft_and_committed_ink() {
        let p = Placement {
            protocol: Protocol::Kitty,
            vector: false,
            doc: 1,
            frame: 0,
            photo: None,
            upload: Upload::Still,
            generation: 0,
            overlay: 0,
            drag: None,
            x: 0,
            y: 1,
            w: 220,
            h: 60,
            cell_w: 10,
            cell_h: 22,
            pan_x: 55,
            pan_y: 20,
            full_w: 330,
            full_h: 100,
        };
        // Give each full-image cell one distinct source pixel.
        let mut img = crate::render::strips::empty(p.full_w, p.full_h);
        for (i, pixel) in img.pixels.iter_mut().enumerate() {
            *pixel = [(i % img.width) as u8, (i / img.width) as u8, 0, 255];
        }
        let (w, h) = p.raster_size();
        assert_eq!((p.native_rect().w, p.native_rect().h), (2200, 1320));
        assert!(w < 2200 && h < 1320 && w * h <= crate::caps::STILL_PIXELS);
        assert_eq!(p.source_pixel(&img, 0, 0, w, h), (55, 20));
        assert_eq!(p.source_pixel(&img, w - 1, h - 1, w, h), (274, 79));
        assert_eq!(p.sample(&img, w / 2, h / 2, w, h), [165, 50, 0, 255]);

        let mut pic = Picture::default();
        let ink = Shape::new(Tool::Pen, Style::default(), Point::new(165., 50.));
        pic.draft = Some(ink.clone());
        let draft = p.composite(&img, &pic, true, None);
        pic.place(ink.clone());
        let baked = p.composite(&img, &pic, false, None);
        for image in [&draft, &baked] {
            assert_eq!((image.width, image.height), (w, h));
            assert_eq!(image.pixels[h / 2 * w + w / 2], ink.style.color);
        }
        assert_eq!(draft.pixels[0], [0; 4]);
        assert_eq!(baked.pixels[0], [55, 20, 0, 255]);
        assert_eq!(baked.pixels[w * h - 1], [274_u16 as u8, 79, 0, 255]);
    }

    #[test]
    fn zoomed_in_drawings_show_the_pixels_that_will_be_saved() {
        // Each of the 40×30 image pixels covers 20×20 device pixels.
        let p = Placement {
            protocol: Protocol::Sixel,
            vector: false,
            doc: 1,
            frame: 0,
            photo: None,
            upload: Upload::Still,
            generation: 0,
            overlay: 0,
            drag: None,
            x: 0,
            y: 1,
            w: 30,
            h: 12,
            cell_w: 10,
            cell_h: 20,
            pan_x: 10,
            pan_y: 3,
            full_w: 80,
            full_h: 30,
        };
        let mut img = crate::render::strips::empty(40, 30);
        for (i, pixel) in img.pixels.iter_mut().enumerate() {
            *pixel = [(i * 7) as u8, (i * 3) as u8, 90, 255];
        }
        let mut pic = Picture::default();
        let mut oval = Shape::new(Tool::Oval, Style::default(), Point::new(16.3, 6.2));
        oval.points.push(Point::new(27.6, 14.9));
        oval.style.fill = true;
        pic.place(oval.clone());
        let mut pen = Shape::new(Tool::Pen, Style::default(), Point::new(18.5, 8.5));
        pen.style.width = 5.;
        pen.style.color = [20, 200, 60, 255];
        pic.draft = Some(pen.clone());
        let mut saved = Picture::default();
        saved.place(oval);
        saved.place(pen);
        let flat = saved.flattened(&img);
        let (w, h) = p.raster_size();
        // Sixel draws the draft over the committed drawings.
        let base = p.composite(&img, &pic, false, None);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = p.source_pixel(&img, x, y, w, h);
                let (got, want) = (base.pixels[y * w + x], flat.pixels[sy * 40 + sx]);
                assert!(
                    got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1),
                    "{got:?} at ({x}, {y}) shows image pixel ({sx}, {sy}) {want:?}"
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/original/wire.rs"]
pub(crate) mod original_wire;
