//! Anti-aliased drawing in device space with source-over compositing.
use super::{Point, Shape, Tool, font::Font};
use crate::{dialog::Rect, formats::image::Image};
type Pixel = [u8; 4];
#[cfg(test)]
thread_local! {
    pub(super) static SAMPLES:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
}

pub(crate) fn rounded(img: &mut Image, b: Rect, radius: usize, color: Pixel) {
    let r = radius.min(b.w / 2).min(b.h / 2);
    for y in 0..b.h {
        let dy = r.saturating_sub(y.min(b.h - 1 - y));
        for x in 0..b.w {
            let dx = r.saturating_sub(x.min(b.w - 1 - x));
            let p = &mut img.pixels[(b.y + y) * img.width + b.x + x];
            if dx == 0 || dy == 0 {
                *p = color;
            } else {
                let dist = (dx as f32 - 0.5).hypot(dy as f32 - 0.5);
                let alpha = (r as f32 + 0.5 - dist).clamp(0., 1.);
                let mut c = color;
                c[3] = (alpha * 255.).round() as u8;
                Canvas::over(p, c);
            }
        }
    }
}

pub struct Canvas<'a> {
    pub w: usize,
    pub h: usize,
    target: Target<'a>,
    clip: Rect,
    scale: Point,
    translation: Point,
}
enum Target<'a> {
    Surface(&'a mut [Pixel]),
    Visitor(&'a mut dyn FnMut(usize, usize, Pixel)),
}

impl Shape {
    pub(crate) fn stroke_radius(&self, scale: f32) -> f32 {
        (self.style.width * scale * 0.5).clamp(0.125, 512.)
    }
    pub(crate) fn badge_radius(&self, scale: f32) -> f32 {
        (self.style.width * 4. * scale).max(0.5)
    }
}
impl<'a> Canvas<'a> {
    pub fn new(img: &'a mut Image) -> Self {
        Self {
            w: img.width,
            h: img.height,
            clip: Rect {
                x: 0,
                y: 0,
                w: img.width,
                h: img.height,
            },
            target: Target::Surface(&mut img.pixels),
            scale: Point::new(1., 1.),
            translation: Point::default(),
        }
    }
    /// Keep device coordinates absolute. Translating a shape into a tiny
    /// temporary surface would change floating-point edge rounding.
    pub(super) fn clipped(
        (w, h): (usize, usize),
        clip: Rect,
        visitor: &'a mut dyn FnMut(usize, usize, Pixel),
    ) -> Self {
        Self {
            w,
            h,
            clip,
            target: Target::Visitor(visitor),
            scale: Point::new(1., 1.),
            translation: Point::default(),
        }
    }
    pub fn view(&mut self, scale: Point, offset: Point) {
        self.scale = scale;
        self.translation = offset
    }
    /// Device pixels that drawing may change.
    pub(super) fn clip(&self) -> Rect {
        self.clip
    }
    fn project(&self, p: Point) -> Point {
        Point::new(
            p.x * self.scale.x - self.translation.x,
            p.y * self.scale.y - self.translation.y,
        )
    }
    pub fn dot(&mut self, x: i32, y: i32, color: Pixel, coverage: f32) {
        let (x, y) = (x as usize, y as usize);
        if !self.clip.contains(x, y) {
            return;
        }
        let mut ink = color;
        ink[3] = (color[3] as f32 * coverage.clamp(0., 1.)).round() as u8;
        if ink[3] == 0 {
            return;
        }
        match &mut self.target {
            Target::Surface(pixels) => Self::over(&mut pixels[y * self.w + x], ink),
            Target::Visitor(visitor) => visitor(x, y, ink),
        }
    }
    pub(crate) fn over(dest: &mut Pixel, color: Pixel) {
        let a = color[3] as u32;
        if a == 0 {
            return;
        }
        if a == 255 {
            *dest = color;
            return;
        }
        let b = (255 - a) * dest[3] as u32;
        let total = 255 * a + b;
        for j in 0..3 {
            dest[j] = ((color[j] as u32 * 255 * a + dest[j] as u32 * b + total / 2) / total) as u8
        }
        dest[3] = ((total + 127) / 255) as u8
    }
    fn scan(&mut self, a: Point, b: Point, margin: f32, color: Pixel, sdf: impl Fn(Point) -> f32) {
        let (x, y) = (
            (a.x.min(b.x) - margin).floor().max(0.) as usize,
            (a.y.min(b.y) - margin).floor().max(0.) as usize,
        );
        let (right, bottom) = (
            (a.x.max(b.x) + margin).ceil() as usize,
            (a.y.max(b.y) + margin).ceil() as usize,
        );
        let r = self.clip;
        let left = x.max(r.x);
        let right = right.min(r.x + r.w);
        if left >= right {
            return;
        }
        #[cfg(test)]
        SAMPLES
            .set(SAMPLES.get() + (right - left) * bottom.min(r.y + r.h).saturating_sub(y.max(r.y)));
        for yy in y.max(r.y)..bottom.min(r.y + r.h) {
            for xx in left..right {
                let v = 0.5 - sdf(Point::new(xx as f32 + 0.5, yy as f32 + 0.5));
                if v > 0. {
                    self.dot(xx as i32, yy as i32, color, v)
                }
            }
        }
    }
    pub(super) fn line(&mut self, a: Point, b: Point, r: f32, color: Pixel) {
        // Keep thin diagonal lines proportional to length rather than area.
        let len = a.distance(b);
        let parts = (len / (r * 4.).max(24.)).ceil().clamp(1., 4096.) as usize;
        for i in 0..parts {
            let p = a.lerp(b, i as f32 / parts as f32);
            let q = a.lerp(b, (i + 1) as f32 / parts as f32);
            self.scan(p, q, r + 1., color, |t| t.segment(p, q) - r)
        }
    }
    fn label(&mut self, s: &Shape, origin: Point, caret: Option<usize>) {
        let Some((font, bold, italic)) = Font::styled(&s.style) else {
            return;
        };
        let size = (s.style.size * self.scale.y).clamp(2., 1024.);
        let color = s.style.color;
        let bold = bold.then(|| (size * 0.045).max(1.));
        let width = size * f32::from(s.style.stroke) / 100.;
        let pad = if s.style.outline > 0 { width * 0.5 } else { 0. } + bold.unwrap_or(0.);
        let r = self.clip();
        let (left, top) = (r.x as f32 - pad, r.y as f32 - pad);
        let (right, bottom) = ((r.x + r.w) as f32 + pad, (r.y + r.h) as f32 + pad);
        let visible = |p: Point| {
            p.x + size * 2. > left && p.x - size < right && p.y + size > top && p.y - size < bottom
        };
        if s.style.outline > 0 {
            // As in the original, the outline is a single round-joined
            // stroke along every glyph contour, under all of the fills.
            // Half its width lies outside the letters. Automatic ink is
            // translucent and contrasts with the text colour.
            let mut ink = match s.style.outline {
                2 => [0, 0, 0, 255],
                3 => [255; 4],
                _ => contrast(color),
            };
            if s.style.outline == 1 {
                ink[3] = 140
            }
            let mut contours = vec![];
            layout(s, &font, size, origin, None, |mark| {
                if let Mark::Glyph(c, at) = mark
                    && visible(at)
                {
                    #[cfg(test)]
                    super::font::original_label::capture(c, at, ink);
                    font.glyph_contours(at, c, size, italic, &mut contours);
                    if let Some(dx) = bold {
                        let at = Point::new(at.x + dx, at.y);
                        font.glyph_contours(at, c, size, italic, &mut contours)
                    }
                }
            });
            let pen = crate::vector::Pen {
                width,
                cap: crate::vector::Cap::Round,
                join: crate::vector::Join::Round,
                ..Default::default()
            };
            let mut edges = vec![];
            // The expansion has a fixed point budget. Past it, the
            // outline is left incomplete rather than slowing the frame.
            let _ = crate::vector::stroke_outline(
                &contours,
                crate::vector::Matrix::ID,
                &pen,
                |a, b| edges.push((a, b)),
            );
            Font::fill(self, &edges, ink);
        }
        layout(s, &font, size, origin, caret, |mark| match mark {
            Mark::Caret(at) => self.line(
                Point::new(at.x, at.y - size * 0.8),
                Point::new(at.x, at.y + size * 0.18),
                1.,
                color,
            ),
            Mark::Glyph(c, at) if visible(at) => {
                font.glyph(self, at, c, size, italic, color);
                if let Some(dx) = bold {
                    font.glyph(self, Point::new(at.x + dx, at.y), c, size, italic, color)
                }
            }
            Mark::Glyph(..) => {}
        });
    }
    pub fn crop_frame(&mut self, frame: super::Frame) {
        // Shade only the discarded area. Use the inverse of precisely the
        // transform applied to the full-resolution image on acceptance.
        let (w, h) = (frame.w as f32 / 2., frame.h as f32 / 2.);
        for y in 0..self.h {
            for x in 0..self.w {
                let q = frame.local(Point::new(
                    (x as f32 + 0.5 + self.translation.x) / self.scale.x,
                    (y as f32 + 0.5 + self.translation.y) / self.scale.y,
                ));
                let dx = (w - q.x.abs()) * self.scale.x;
                let dy = (h - q.y.abs()) * self.scale.y;
                if dx.min(dy) < 0. {
                    self.dot(x as i32, y as i32, [10, 12, 23, 152], 1.)
                } else if dx.min(dy) < 1.5 {
                    self.dot(x as i32, y as i32, [255; 4], 1.)
                } else if dx.min(dy) < 2.5 {
                    self.dot(x as i32, y as i32, [20, 24, 35, 200], 1.)
                } else if ((q.x.abs() - w / 3.).abs() * self.scale.x)
                    .min((q.y.abs() - h / 3.).abs() * self.scale.y)
                    < 0.55
                {
                    self.dot(x as i32, y as i32, [147, 160, 177, 176], 1.)
                }
            }
        }
        for x in [-1., 1.] {
            for y in [-1., 1.] {
                let q = self.project(frame.corner(x, y));
                self.line(q, q, 4., [20, 25, 33, 255]);
                self.line(q, q, 3., [255, 255, 255, 255]);
            }
        }
    }
    // With integer edges every pixel centre is at least half a pixel
    // from a boundary. Draw the covered spans directly, skipping the empty
    // interior of an outline even for very large annotations.
    fn integer_rectangle(&mut self, a: Point, b: Point, edge: f32, color: Pixel) {
        let x0 = a.x.min(b.x);
        let x1 = a.x.max(b.x);
        let y0 = a.y.min(b.y);
        let y1 = a.y.max(b.y);
        let clip = self.clip;
        let left = ((x0 - edge) as usize).max(clip.x);
        let right = ((x1 + edge) as usize).min(clip.x + clip.w);
        let gap_start = ((x0 + edge) as usize).min(right);
        let gap_end = ((x1 - edge) as usize).max(left);
        let top = ((y0 - edge) as usize).max(clip.y);
        let bottom = ((y1 + edge) as usize).min(clip.y + clip.h);
        if right <= left || bottom <= top {
            return;
        }
        for y in top..bottom {
            let gap = edge > 0.
                && gap_start < gap_end
                && y >= (y0 + edge) as usize
                && y < ((y1 - edge) as usize);
            let mut span = |l, r| {
                for x in l..r {
                    self.dot(x as i32, y as i32, color, 1.);
                }
            };
            if gap {
                span(left, gap_start);
                span(gap_end, right);
            } else {
                span(left, right);
            }
        }
    }
    pub fn shape(&mut self, s: &Shape, caret: Option<usize>) {
        use Tool::*;
        let a = self.project(s.a());
        let b = self.project(s.b());
        let r = s.stroke_radius(self.scale.y);
        let mut color = s.style.color;
        match s.tool {
            Clone | Heal => {
                let radius = (s.style.width * self.scale.y * 0.5).max(1.);
                let tint = if s.tool == Heal {
                    [0, 213, 194, 114]
                } else {
                    [74, 162, 252, 128]
                };
                self.line(a, a, radius, tint);
                for pair in s.points.windows(2) {
                    self.line(self.project(pair[0]), self.project(pair[1]), radius, tint)
                }
            }
            Pen | Marker => {
                if s.tool == Marker {
                    color[3] = 90
                }
                if s.points.len() < 2 {
                    self.line(a, a, r, color)
                }
                for pair in s.points.windows(2) {
                    self.line(self.project(pair[0]), self.project(pair[1]), r, color)
                }
            }
            Line | Arrow => {
                self.line(a, b, r, color);
                if s.tool == Arrow {
                    let d = (b.y - a.y).atan2(b.x - a.x);
                    let head = (r * 8.).max(10.).min(a.distance(b) * 0.6);
                    for angle in [d + 0.52, d - 0.52] {
                        self.line(
                            b,
                            Point::new(b.x - angle.cos() * head, b.y - angle.sin() * head),
                            r,
                            color,
                        )
                    }
                }
            }
            Rect | Crop | Blur | Pixelate | Select | Oval => {
                let mid = a.lerp(b, 0.5);
                let (w, h) = ((b.x - a.x).abs() * 0.5, (b.y - a.y).abs() * 0.5);
                let filled = s.style.fill && matches!(s.tool, Rect | Oval);
                let edge = if matches!(s.tool, Rect | Oval) { r } else { 1. };
                if s.tool == Rect
                    && (filled || edge.fract() == 0.)
                    && [a.x, a.y, b.x, b.y].iter().all(|n| n.fract() == 0.)
                {
                    self.integer_rectangle(a, b, if filled { 0. } else { edge }, color);
                    return;
                }
                self.scan(a, b, edge + 1., color, |p| {
                    let (x, y) = ((p.x - mid.x).abs(), (p.y - mid.y).abs());
                    let distance = if s.tool == Oval {
                        let (rx, ry) = (w.max(0.5), h.max(0.5));
                        let f = ((x / rx).powi(2) + (y / ry).powi(2)).sqrt();
                        let grad = ((x / (rx * rx)).powi(2) + (y / (ry * ry)).powi(2)).sqrt();
                        (f - 1.) * f / grad.max(1e-5)
                    } else {
                        (x - w).max(y - h)
                    };
                    // A filled shape has no additional outline. Extending
                    // the fill by a stroke radius also changes heal samples.
                    if filled {
                        distance
                    } else {
                        distance.abs() - edge
                    }
                })
            }
            Number => {
                // As in the original badgeCmds: a disc, a translucent ring
                // and centred bold digits that contrast with the disc. The
                // original's system sans falls back to Fine Bold, as here.
                // Only the digit outline comes from the style.
                let radius = s.badge_radius(self.scale.y);
                self.scan(a, a, radius + 1., color, |p| p.distance(a) - radius);
                let mut ink = contrast(color);
                let ring = ink;
                ink[3] = 230;
                self.scan(a, a, radius + 1., ink, |p| {
                    (p.distance(a) - radius * 0.94).abs() - radius * 0.06
                });
                let size = if s.text.chars().count() >= 2 {
                    0.95
                } else {
                    1.15
                } * radius;
                let mut label = Shape::new(
                    Tool::Text,
                    super::Style {
                        color: ring,
                        size: size / self.scale.y,
                        bold: true,
                        outline: s.style.badge_outline,
                        stroke: s.style.badge_stroke,
                        ..Default::default()
                    },
                    a,
                );
                label.text = s.text.clone();
                let Some((font, ..)) = Font::styled(&label.style) else {
                    return;
                };
                let width = label.text_width(&label.text, size);
                // The baseline sits 0.36 em below the centre, which centres
                // a figure 0.72 em tall.
                let top = a.y + 0.36 * size - size * font.ascent();
                self.label(&label, Point::new(a.x - width * 0.5, top), None)
            }
            Text => self.label(s, a, caret),
            Erase => {}
        }
    }
}

enum Mark {
    Glyph(char, Point),
    Caret(Point),
}
/// Place each glyph origin and the caret, in drawing order.
fn layout(
    s: &Shape,
    font: &Font,
    size: f32,
    origin: Point,
    caret: Option<usize>,
    mut mark: impl FnMut(Mark),
) {
    let mut index = 0;
    let mut y = origin.y + size * font.ascent();
    let width = s.justify_width(size);
    let mut lines = s.text.split('\n').peekable();
    while let Some(text) = lines.next() {
        let gap = s.word_gap(text, size, width, lines.peek().is_none());
        let mut x = origin.x - s.align_offset(text, size);
        let mut prev = None;
        for c in text.chars() {
            let (kern, advance) = font.advance(prev, c, size, s.style.kern);
            x += kern;
            if Some(index) == caret {
                mark(Mark::Caret(Point::new(x, y)))
            }
            mark(Mark::Glyph(c, Point::new(x, y)));
            x += advance + size * s.style.spacing as f32 / 100.;
            if c == ' ' {
                x += gap;
            }
            index += 1;
            prev = Some(c)
        }
        if Some(index) == caret {
            mark(Mark::Caret(Point::new(x, y)))
        }
        index += 1;
        y += size * 1.18;
    }
}

/// Black or white, whichever reads better on `c` (the original contrastOn).
pub(crate) fn contrast(c: Pixel) -> Pixel {
    let l = 0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2]);
    if l > 150. { [0, 0, 0, 255] } else { [255; 4] }
}
