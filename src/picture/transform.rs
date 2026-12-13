//! Raster operations. History holds inverse turns, at most three whole
//! snapshots and reversible rectangular patches for local retouches.
use super::{Change, Image, Patch, Picture, Pixel, Point, Shape, Tool};
use std::f32::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Right,
    Left,
    Half,
    Horizontal,
    Vertical,
}
impl Turn {
    pub fn label(self) -> &'static str {
        match self {
            Self::Right => "Rotate Right 90°",
            Self::Left => "Rotate Left 90°",
            Self::Half => "Rotate 180°",
            Self::Horizontal => "Flip Horizontal",
            Self::Vertical => "Flip Vertical",
        }
    }
    pub fn inverse(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            _ => self,
        }
    }
}
fn blank(img: &Image, w: usize, h: usize) -> Image {
    Image {
        width: w,
        height: h,
        mode: img.mode,
        kind: img.kind,
        pixels: vec![[0; 4]; w * h],
        x: 0,
        y: 0,
        zoom: 0,
    }
}
pub(super) fn turn(img: &Image, mode: Turn) -> Image {
    let (w, h) = (img.width, img.height);
    let mut out = if matches!(mode, Turn::Left | Turn::Right) {
        blank(img, h, w)
    } else {
        blank(img, w, h)
    };
    for y in 0..h {
        for x in 0..w {
            let idx = match mode {
                Turn::Right => x * h + h - 1 - y,
                Turn::Left => (w - 1 - x) * h + y,
                Turn::Half => w * h - 1 - (y * w + x),
                Turn::Horizontal => y * w + w - 1 - x,
                Turn::Vertical => (h - 1 - y) * w + x,
            };
            out.pixels[idx] = img.pixels[y * w + x]
        }
    }
    out
}
fn sample(img: &Image, x: i32, y: i32) -> Pixel {
    let x = x.clamp(0, img.width as i32 - 1) as usize;
    let y = y.clamp(0, img.height as i32 - 1) as usize;
    img.pixels[y * img.width + x]
}
fn add(acc: &mut [f32; 4], pixel: Pixel, weight: f32) {
    let opacity = pixel[3] as f32 * weight;
    for i in 0..3 {
        acc[i] += pixel[i] as f32 * opacity
    }
    acc[3] += opacity
}
fn rgba(acc: [f32; 4], weight: f32) -> Pixel {
    if acc[3] < 0.0001 {
        return [0; 4];
    }
    [
        (acc[0] / acc[3]).round() as u8,
        (acc[1] / acc[3]).round() as u8,
        (acc[2] / acc[3]).round() as u8,
        (acc[3] / weight).round() as u8,
    ]
}
fn bilinear(img: &Image, x: f32, y: f32) -> Pixel {
    let (xx, yy) = (x.floor() as i32, y.floor() as i32);
    let (dx, dy) = (x - xx as f32, y - yy as f32);
    let mut acc = [0.; 4];
    for (j, wy) in [1. - dy, dy].into_iter().enumerate() {
        for (i, wx) in [1. - dx, dx].into_iter().enumerate() {
            add(&mut acc, sample(img, xx + i as i32, yy + j as i32), wx * wy)
        }
    }
    rgba(acc, 1.)
}
fn weights(src: usize, dest: usize, i: usize) -> Vec<(usize, f32)> {
    let s = src as f32 / dest as f32;
    let mid = (i as f32 + 0.5) * s - 0.5;
    let scale = s.max(1.);
    let radius = 3. * scale;
    let start = ((mid - radius).ceil() as i32).max(0) as usize;
    let end = ((mid + radius).floor() as usize).min(src - 1);
    let mut out = Vec::with_capacity(end + 1 - start);
    let mut sum = 0.;
    for j in start..=end {
        let x = (mid - j as f32).abs() / scale;
        let w = if x < 1e-5 {
            1.
        } else if x >= 3. {
            0.
        } else {
            let a = x * PI;
            a.sin() * (a / 3.).sin() * 3. / (a * a)
        };
        sum += w;
        out.push((j, w))
    }
    for (_, v) in &mut out {
        *v /= sum
    }
    out
}
pub(crate) fn scale(
    img: &Image,
    w: usize,
    h: usize,
    stop: &impl Fn() -> bool,
) -> Result<Image, &'static str> {
    if w == img.width && h == img.height {
        return Ok(img.clone());
    }
    // Resample the axis producing the smaller intermediate first.
    let horizontal = w * img.height <= img.width * h;
    let (iw, ih) = if horizontal {
        (w, img.height)
    } else {
        (img.width, h)
    };
    let mut temp = blank(img, iw, ih);
    let mut dest = blank(img, w, h);
    fn pass(src: &Image, dst: &mut Image, horizontal: bool, stop: &impl Fn() -> bool) {
        let (n, m, lines) = if horizontal {
            (src.width, dst.width, dst.height)
        } else {
            (src.height, dst.height, dst.width)
        };
        let lookup: Vec<_> = (0..m).map(|i| weights(n, m, i)).collect();
        for y in 0..lines {
            if stop() {
                return;
            }
            for (x, weights) in lookup.iter().enumerate() {
                let mut acc = [0.; 4];
                for &(j, w) in weights {
                    let offset = if horizontal {
                        y * src.width + j
                    } else {
                        j * src.width + y
                    };
                    add(&mut acc, src.pixels[offset], w)
                }
                let at = if horizontal {
                    y * dst.width + x
                } else {
                    x * dst.width + y
                };
                dst.pixels[at] = rgba(acc, 1.)
            }
        }
    }
    pass(img, &mut temp, horizontal, stop);
    if stop() {
        return Err("Cancelled");
    }
    pass(&temp, &mut dest, !horizontal, stop);
    Ok(dest)
}
#[derive(Clone, Copy)]
pub struct Frame {
    pub center: Point,
    pub sin: f32,
    pub cos: f32,
    pub w: usize,
    pub h: usize,
}
impl Frame {
    pub fn new(img: &Image, shape: &Shape, angle: i16) -> Self {
        let (a, b) = shape.bounds();
        let center = a.lerp(b, 0.5);
        let rad = angle as f32 * PI / 1800.;
        let (sin, cos) = rad.sin_cos();
        let (w, h) = ((b.x - a.x).max(1.), (b.y - a.y).max(1.));
        let fit_x = 2. * center.x.min(img.width as f32 - center.x) / (cos * w + sin.abs() * h);
        let fit_y = 2. * center.y.min(img.height as f32 - center.y) / (cos * h + sin.abs() * w);
        let factor = fit_x.min(fit_y).clamp(0., 1.);
        let w = ((w * factor) as usize).max(1);
        let h = ((h * factor) as usize).max(1);
        Self {
            center,
            sin,
            cos,
            w,
            h,
        }
    }
    pub fn local(self, p: Point) -> Point {
        let (x, y) = (p.x - self.center.x, p.y - self.center.y);
        Point::new(x * self.cos + y * self.sin, -x * self.sin + y * self.cos)
    }
    pub fn corner(self, x: f32, y: f32) -> Point {
        let (x, y) = (x * self.w as f32 * 0.5, y * self.h as f32 * 0.5);
        Point::new(
            self.center.x + x * self.cos - y * self.sin,
            self.center.y + x * self.sin + y * self.cos,
        )
    }
}
fn crop(img: &Image, shape: &Shape, angle: i16) -> Image {
    let Frame {
        center,
        sin,
        cos,
        w,
        h,
    } = Frame::new(img, shape, angle);
    let mut out = blank(img, w, h);
    for y in 0..h {
        for x in 0..w {
            let u = x as f32 + 0.5 - w as f32 * 0.5;
            let v = y as f32 + 0.5 - h as f32 * 0.5;
            let sx = center.x + cos * u - sin * v - 0.5;
            let sy = center.y + sin * u + cos * v - 0.5;
            out.pixels[y * w + x] = if angle == 0 {
                sample(img, sx.round() as i32, sy.round() as i32)
            } else {
                bilinear(img, sx, sy)
            }
        }
    }
    out
}
fn retouch(
    img: &Image,
    presented: &Image,
    s: &Shape,
    source: Option<Point>,
    brush: usize,
    radius: usize,
    stop: &impl Fn() -> bool,
) -> Result<Patch, &'static str> {
    let (a, b) = s.bounds();
    let region = matches!(s.tool, Tool::Blur | Tool::Pixelate);
    let radius = radius.clamp(1, 96);
    let r = if region { 0. } else { brush as f32 * 0.5 };
    let (x0, y0) = (
        ((a.x - r).floor() as usize).min(img.width - 1),
        ((a.y - r).floor() as usize).min(img.height - 1),
    );
    let x1 = ((b.x + r).ceil() as usize).clamp(x0 + 1, img.width);
    let y1 = ((b.y + r).ceil() as usize).clamp(y0 + 1, img.height);
    let w = x1 - x0;
    let h = y1 - y0;
    let mut data = Vec::with_capacity(w * h);
    for row in img.pixels.chunks_exact(img.width).skip(y0).take(h) {
        data.extend_from_slice(&row[x0..x1])
    }
    match s.tool {
        Tool::Pixelate => {
            for y in (0..h).step_by(radius) {
                if stop() {
                    return Err("Cancelled");
                }
                for x in (0..w).step_by(radius) {
                    let mut sum = [0.; 4];
                    let mut n = 0.;
                    for j in y..h.min(y + radius) {
                        for i in x..w.min(x + radius) {
                            add(&mut sum, data[j * w + i], 1.);
                            n += 1.
                        }
                    }
                    for j in y..h.min(y + radius) {
                        data[j * w + x..j * w + w.min(x + radius)].fill(rgba(sum, n))
                    }
                }
            }
        }
        Tool::Blur => {
            // Two running box sums, independent of the blur radius.
            let mut buf = vec![[0u8; 4]; w * h];
            for y in 0..h {
                if stop() {
                    return Err("Cancelled");
                }
                blur_line(&data, &mut buf, y * w, w, 1, radius)
            }
            for x in 0..w {
                if stop() {
                    return Err("Cancelled");
                }
                blur_line(&buf, &mut data, x, h, w, radius)
            }
        }
        _ => {
            let first = s.a();
            let mut dab = |p: Point| {
                // Estimate the clean neighbourhood from a ring outside the brush.
                let mut bg = [0.; 4];
                for k in 0..48 {
                    let angle = k as f32 * PI / 24.;
                    let (sn, cs) = angle.sin_cos();
                    add(
                        &mut bg,
                        sample(
                            presented,
                            (p.x + cs * r * 1.35) as i32,
                            (p.y + sn * r * 1.35) as i32,
                        ),
                        1.,
                    )
                }
                let surround = rgba(bg, 48.);
                for y in ((p.y - r) as usize).max(y0)..((p.y + r).ceil() as usize).min(y1) {
                    for x in ((p.x - r) as usize).max(x0)..((p.x + r).ceil() as usize).min(x1) {
                        let distance = Point::new(x as f32 + 0.5, y as f32 + 0.5).distance(p);
                        let amount = ((r - distance) / (r * 0.22).max(1.)).clamp(0., 1.);
                        if amount == 0. {
                            continue;
                        }
                        let paint = source.map_or(surround, |src| {
                            sample(
                                presented,
                                (src.x + x as f32 - first.x).round() as i32,
                                (src.y + y as f32 - first.y).round() as i32,
                            )
                        });
                        let dst = &mut data[(y - y0) * w + (x - x0)];
                        for i in 0..4 {
                            dst[i] = (paint[i] as f32 * amount + dst[i] as f32 * (1. - amount))
                                .round() as u8
                        }
                    }
                }
            };
            dab(first);
            for pair in s.points.windows(2) {
                let n = (pair[0].distance(pair[1]) / (r * 0.3).max(1.)).ceil() as usize;
                for i in 1..=n {
                    if stop() {
                        return Err("Cancelled");
                    }
                    dab(pair[0].lerp(pair[1], i as f32 / n as f32))
                }
            }
        }
    }
    Ok(Patch {
        x: x0,
        y: y0,
        width: w,
        data,
    })
}
fn blur_line(src: &[Pixel], dst: &mut [Pixel], base: usize, n: usize, step: usize, r: usize) {
    let mut sum = [0.; 4];
    let mut count = 0.;
    for i in 0..r.min(n) {
        add(&mut sum, src[base + step * i], 1.);
        count += 1.
    }
    for i in 0..n {
        if i + r < n {
            add(&mut sum, src[base + step * (i + r)], 1.);
            count += 1.
        }
        if i > r {
            add(&mut sum, src[base + step * (i - r - 1)], -1.);
            count -= 1.
        }
        dst[base + step * i] = rgba(sum, count)
    }
}

use super::paint::Canvas;
use std::sync::Arc;

/// A request carries no mutable state or untrusted paths. Only the driver
/// interprets it, using the immutable base and layers of the active document.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Work {
    Stroke,
    Rotate(Turn),
    History(bool, Turn),
    Resize(usize, usize),
    Crop(Option<bool>),
}
pub struct Plan {
    work: Work,
    img: Arc<Image>,
    layers: Vec<Arc<Shape>>,
    shape: Option<Shape>,
    source: Option<Point>,
    angle: i16,
    brush: usize,
    radius: usize,
    state: u64,
    id: u64,
}
pub struct Product {
    pub work: Work,
    pub id: u64,
    pub state: u64,
    output: Output,
}
enum Output {
    Image(Image),
    Stroke(Patch, Option<Image>, Vec<usize>, Tool),
}
impl Picture {
    pub fn pending_turn(&self, redo: bool) -> Option<Turn> {
        let next = if redo {
            self.future.last()
        } else {
            self.history.back()
        }?;
        if let Change::Turn(t) = next.change {
            Some(t)
        } else {
            None
        }
    }
    pub fn plan(&mut self, id: u64, img: Arc<Image>, work: Work) -> Plan {
        let shape = match work {
            Work::Stroke => self.strokes.pop_front(),
            Work::Crop(_) => self.draft.clone(),
            _ => None,
        };
        Plan {
            work,
            img,
            layers: self.layers.clone(),
            source: self
                .source_offset
                .zip(shape.as_ref())
                .map(|(d, s)| Point::new(d.x + s.a().x, d.y + s.a().y))
                .or(self.source),
            shape,
            brush: self.brush,
            radius: self.radius,
            state: self.state,
            angle: self.angle,
            id,
        }
    }
    fn replace(&mut self, img: &mut Image, other: Image, label: &'static str) {
        self.record(label, Change::Snapshot(std::mem::replace(img, other)));
        self.layers.clear();
        self.cancel();
        self.source = None;
        self.source_offset = None;
        self.selected = None;
    }
    pub fn land(&mut self, img: &mut Image, product: Product) -> String {
        let work = product.work;
        match (work, product.output) {
            (Work::Stroke, Output::Stroke(mut patch, merged, matched, t)) => {
                let label = t.name();
                let count = matched.len();
                if let Some(next) = merged {
                    self.record(label, Change::Snapshot(std::mem::replace(img, next)));
                    for i in matched.into_iter().rev() {
                        self.layers.remove(i);
                    }
                }
                for (y, line) in patch.data.chunks_mut(patch.width).enumerate() {
                    let start = (patch.y + y) * img.width + patch.x;
                    img.pixels[start..start + patch.width].swap_with_slice(line)
                }
                if count == 0 {
                    self.record(label, Change::Pixels(patch));
                    format!("{label} applied — Ctrl+Z undoes")
                } else {
                    format!(
                        "{label} merged {count} drawing{} — Ctrl+Z undoes",
                        if count == 1 { "" } else { "s" }
                    )
                }
            }
            (Work::History(redo, _), Output::Image(next)) => {
                self.undo_prepared(img, redo, Some(next))
            }
            (Work::Rotate(t), Output::Image(next)) => {
                if self.layers.is_empty() {
                    self.record(t.label(), Change::Turn(t.inverse()));
                    *img = next;
                    self.source = None;
                    self.source_offset = None;
                    self.selected = None;
                } else {
                    self.replace(img, next, t.label())
                }
                format!("{} — Ctrl+Z undoes", t.label())
            }
            (Work::Crop(_), Output::Image(next)) => {
                let angle = self.angle;
                self.replace(img, next, "Crop");
                self.tool = Tool::Pen;
                let mut s = format!("Cropped to {}×{}", img.width, img.height);
                if angle != 0 {
                    s.push_str(&format!(" and straightened {:.1}°", angle as f32 / 10.))
                }
                s
            }
            (Work::Resize(w, h), Output::Image(next)) => {
                self.replace(img, next, "Resize");
                format!("Resized to {w}×{h} — Ctrl+Z undoes")
            }
            _ => unreachable!(),
        }
    }
}
impl Plan {
    pub fn run(self, stop: impl Fn() -> bool) -> Result<Product, &'static str> {
        if stop() {
            return Err("Cancelled");
        }
        let base = &*self.img;
        let flat;
        let presented = if self.layers.is_empty() || matches!(self.work, Work::History(..)) {
            base
        } else {
            let mut next = base.clone();
            let mut paint = Canvas::new(&mut next);
            for layer in &self.layers {
                if stop() {
                    return Err("Cancelled");
                }
                paint.shape(layer, None)
            }
            flat = next;
            &flat
        };
        let output = match self.work {
            Work::History(_, t) | Work::Rotate(t) => Output::Image(turn(presented, t)),
            Work::Resize(w, h) => {
                if w == 0 || h == 0 || w > 65535 || h > 65535 || w > 16 * 1024 * 1024 / h {
                    return Err("Invalid dimensions or too many pixels");
                }
                if (base.width, base.height) == (w, h) {
                    return Err("Size unchanged");
                }
                Output::Image(scale(presented, w, h, &stop)?)
            }
            Work::Crop(_) => Output::Image(crop(
                presented,
                self.shape.as_ref().ok_or("Drag a crop frame first")?,
                self.angle,
            )),
            Work::Stroke => {
                let s = self.shape.ok_or("No stroke")?;
                if s.tool == Tool::Clone && self.source.is_none() {
                    return Err("Alt+click sets the source");
                }
                // Read from the presented image, including source drawings, but
                // merge only the drawings whose ink the destination touches.
                let mut matched = vec![];
                let mut merged = None;
                for (i, layer) in self.layers.iter().enumerate() {
                    if stop() {
                        return Err("Cancelled");
                    }
                    if touches(layer, &s, self.brush) {
                        let img = merged.get_or_insert_with(|| base.clone());
                        Canvas::new(img).shape(layer, None);
                        matched.push(i)
                    }
                }
                let dest = merged.as_ref().unwrap_or(base);
                let patch = retouch(
                    dest,
                    presented,
                    &s,
                    self.source,
                    self.brush,
                    self.radius,
                    &stop,
                )?;
                Output::Stroke(patch, merged, matched, s.tool)
            }
        };
        if stop() {
            return Err("Cancelled");
        }
        Ok(Product {
            work: self.work,
            output,
            id: self.id,
            state: self.state,
        })
    }
}
fn touches(layer: &Shape, stroke: &Shape, brush: usize) -> bool {
    let (a, b) = layer.bounds();
    let (c, d) = stroke.bounds();
    let pad = layer.style.width * if layer.tool == Tool::Marker { 2. } else { 0.5 } + 2.;
    let region = matches!(stroke.tool, Tool::Blur | Tool::Pixelate);
    let r = if region { 0. } else { brush as f32 * 0.5 };
    if a.x - pad > d.x + r || a.y - pad > d.y + r || b.x + pad < c.x - r || b.y + pad < c.y - r {
        return false;
    }
    if region {
        return true;
    }
    let hit = |q: Point| {
        let x = q.x.clamp(a.x, b.x);
        let y = q.y.clamp(a.y, b.y);
        let distance = Point::new(x, y).distance(q);
        if distance > r + pad {
            return false;
        }
        if layer.tool == Tool::Rect && !layer.style.fill {
            return (q.x - a.x)
                .abs()
                .min((q.x - b.x).abs())
                .min((q.y - a.y).abs())
                .min((q.y - b.y).abs())
                <= r + pad;
        }
        true
    };
    hit(stroke.a())
        || stroke.points.windows(2).any(|pair| {
            let n = (pair[0].distance(pair[1]) / r.max(1.)).ceil() as usize;
            (1..=n).any(|i| hit(pair[0].lerp(pair[1], i as f32 / n as f32)))
        })
}
