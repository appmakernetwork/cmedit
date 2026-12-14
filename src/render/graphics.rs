//! Pixel overlays for images. Graphical menus are placed above the
//! picture. A cell-only popup falls back to the complete cell model.
use super::transport::{self, Transport};
use crate::{
    caps::Protocol,
    editor::Editor,
    formats::image::{Image, Mode, fit_samples},
};
use crate::{formats::deflate::Packed, picture::retouch::Live};
use std::fmt::Write;
mod animation;
use animation::Upload;
mod sprites;
mod tools;
pub(super) use sprites::{Icon, Sprites};
pub(super) use tools::Tools;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placement {
    protocol: Protocol,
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
pub(super) const DELETE: &str = "\x1b_Ga=d,d=A,q=2\x1b\\";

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
            .map(|p| p.placement((cw, ch), (cell_w, cell_h)));
        let (w, h) = photo.map_or((cw.min(g.width), ch.min(g.height)), |p| {
            (p.area.w, p.area.h)
        });
        Some(Self {
            protocol,
            photo,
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
            fit_samples(w, h, crate::caps::STILL_PIXELS)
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
        use crate::picture::{Point, paint::Canvas};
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
        let mut c = Canvas::new(&mut surface);
        // The base, annotations and draft must use the same sub-pixel
        // cell size even when a terminal stretches a bounded upload.
        let (cw, ch) = (w as f32 / self.w as f32, h as f32 / self.h as f32);
        c.view(
            Point::new(
                self.full_w as f32 * cw / img.width as f32,
                self.full_h as f32 * ch / img.height as f32,
            ),
            Point::new(self.pan_x as f32 * cw, self.pan_y as f32 * ch),
        );
        if !draft {
            for (i, s) in p.layers.iter().enumerate() {
                if Some(i) != p.replacing {
                    c.shape(s, None)
                }
            }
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
                c.crop_frame(crate::picture::Frame::new(img, s, p.angle))
            } else {
                c.shape(s, None)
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
    pub(super) fn draw(
        self,
        img: &Image,
        packed: &Packed,
        e: &Editor,
        live: Option<&Live>,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if self.upload != Upload::Still {
            self.draw_animation(img, e, tx, out);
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
            self.draw_base(img, packed, tx, out)
        }
    }
    fn draw_base(self, img: &Image, packed: &Packed, tx: &mut Transport, out: &mut String) {
        let _ = write!(out, "\x1b7\x1b[{};{}H", self.y + 1, self.x + 1);
        let (w, h) = self.raster_size();
        match self.protocol {
            Protocol::Kitty => {
                let (w, h) = self.photo.map_or((w, h), |p| p.pixels);
                let _ = write!(
                    out,
                    "\x1b_Ga=T,f=32,i=1,q=2,s={w},v={h},c={},r={},",
                    self.w, self.h
                );
                tx.begin(1, w, h);
                self.kitty_payload(img, (w, h), packed, false, tx, out);
            }
            Protocol::Sixel => self.sixel(img, out, w, h),
        }
        out.push_str("\x1b8")
    }
    fn kitty_payload(
        self,
        img: &Image,
        (w, h): (usize, usize),
        packed: &Packed,
        frame: bool,
        tx: &mut Transport,
        out: &mut String,
    ) {
        if self.photo.is_none()
            && self.pan_x == 0
            && self.pan_y == 0
            && self.full_w == self.w
            && self.full_h == self.h
            && (img.width, img.height) == (w, h)
        {
            // The page worker has already rendered at device size.
            tx.send(img.pixels.as_flattened(), packed, frame, out);
        } else if tx.enabled() {
            // Only negotiated transports need a contiguous sampled raster.
            let mut pixels = Vec::with_capacity(w * h);
            for y in 0..h {
                for x in 0..w {
                    pixels.push(self.sample(img, x, y, w, h));
                }
            }
            tx.send(pixels.as_flattened(), &Packed::Untried, frame, out);
        } else {
            let mut chunk = Vec::with_capacity(3072);
            for y in 0..h {
                for x in 0..w {
                    chunk.extend_from_slice(&self.sample(img, x, y, w, h));
                    let last = y + 1 == h && x + 1 == w;
                    if chunk.len() == 3072 || last {
                        transport::chunk(out, &chunk, last, frame);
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

pub(super) fn sixel(out: &mut String, w: usize, h: usize, pixel: impl Fn(usize, usize) -> [u8; 4]) {
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    let mut planes = vec![0u8; w * 64];
    let mut defined = 0u64;
    for y in (0..h).step_by(6) {
        let mut used = 0u64;
        for dy in 0..6.min(h - y) {
            for x in 0..w {
                let [r, g, b, a] = pixel(x, y + dy);
                if a == 0 {
                    continue;
                }
                let level = |v: u8| {
                    ((v as usize * a as usize + 52 * (255 - a as usize) + 10837) / 21675).min(3)
                };
                let idx = 16 * level(r) + 4 * level(g) + level(b);
                used |= 1 << idx;
                planes[idx * w + x] |= 1 << dy;
            }
        }
        if y > 0 {
            out.push('-')
        }
        let mut first = true;
        while used != 0 {
            let index = used.trailing_zeros() as usize;
            used &= used - 1;
            if !first {
                out.push('$')
            }
            first = false;
            let _ = write!(out, "#{index}");
            if defined & (1 << index) == 0 {
                defined |= 1 << index;
                let _ = write!(
                    out,
                    ";2;{};{};{}",
                    index / 16 * 100 / 3,
                    (index / 4) % 4 * 100 / 3,
                    index % 4 * 100 / 3
                );
            }
            let plane = &mut planes[index * w..(index + 1) * w];
            let n = plane.iter().rposition(|&v| v != 0).unwrap() + 1;
            let mut pos = 0;
            while pos < n {
                let v = plane[pos];
                let mut end = pos + 1;
                while end < n && plane[end] == v && end - pos < 255 {
                    end += 1;
                }
                let c = (v + 63) as char;
                let run = end - pos;
                if run > 3 {
                    let _ = write!(out, "!{run}{c}");
                } else {
                    out.extend(std::iter::repeat_n(c, run))
                }
                pos = end;
            }
            plane[..n].fill(0)
        }
    }
    out.push_str("\x1b\\");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{Picture, Point, Shape, Style, Tool};

    #[test]
    fn large_kitty_crop_shares_one_transform_for_pixels_draft_and_committed_ink() {
        let p = Placement {
            protocol: Protocol::Kitty,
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
}
