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
    stroke: Option<super::retouch::Stroke>,
    angle: i16,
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
    Stroke(Patch, Option<Image>, Vec<usize>, Tool, Option<Point>),
    Empty,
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
            Work::Crop(_) => self.draft.clone(),
            _ => None,
        };
        Plan {
            work,
            img,
            layers: self.layers.clone(),
            stroke: if work == Work::Stroke {
                self.strokes.pop_front()
            } else {
                None
            },
            shape,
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
            (Work::Stroke, Output::Empty) => "Nothing to retouch".into(),
            (Work::Stroke, Output::Stroke(mut patch, merged, matched, t, offset)) => {
                if matches!(t, Tool::Clone | Tool::Heal) && self.source.is_some() {
                    self.source_offset = offset;
                }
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
        let rect = if self.work == Work::Stroke {
            let Some(r) = self.stroke.as_ref().ok_or("No stroke")?.area(base)? else {
                return Ok(Product {
                    work: self.work,
                    output: Output::Empty,
                    id: self.id,
                    state: self.state,
                });
            };
            Some(r)
        } else {
            None
        };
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
                let stroke = self.stroke.as_ref().unwrap();
                let s = &stroke.shape;
                // Read from the presented image, including source drawings, but
                // merge only the drawings whose ink the destination touches.
                let mut matched = vec![];
                let mut merged = None;
                for (i, layer) in self.layers.iter().enumerate() {
                    if stop() {
                        return Err("Cancelled");
                    }
                    if touches(layer, s, stroke.size) {
                        let img = merged.get_or_insert_with(|| base.clone());
                        Canvas::new(img).shape(layer, None);
                        matched.push(i)
                    }
                }
                let dest = merged.as_ref().unwrap_or(base);
                let patch = stroke.apply(dest, presented, rect.unwrap(), &stop)?;
                Output::Stroke(patch, merged, matched, s.tool, stroke.offset)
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
