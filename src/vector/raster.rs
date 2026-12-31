//! Scan convert a display list into a bounded RGBA viewport. Compute exact
//! horizontal coverage on subscanlines. The active edge list and coverage
//! row are reused for every path. No allocation scales with offscreen area.
use super::{
    Blend, Brush, Gradient, Group, Image, Kind, Matrix, Node, Pen, Pixel, Point, Rect, Rule, Scene,
    filter, paint, stroke,
};
use crate::formats::image::Mode;

mod area;
mod bands;
mod bitmap;
mod glyph;
mod gradient;
mod scan;
mod solid;
mod stamp;
pub(crate) use bitmap::{ScanRows, prescale};
use scan::Sweep;
const MAX_PIXELS: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 48;
const SAMPLES: usize = 8;
const MAX_CUTS: usize = 32;
// Runs of related commands share a worker team. Also cap the number
// of teams any one render can start, regardless of file structure.
const MAX_SPLITS: usize = 128;

#[derive(Debug)]
pub struct Output {
    pub image: Image,
    pub skipped: usize,
    pub exhausted: bool,
}
impl Output {
    pub(crate) fn warning(&self) -> Option<&'static str> {
        if self.skipped > 0 {
            Some(if self.exhausted {
                "Partial picture — image not drawn, rendering incomplete (limit)"
            } else {
                "Partial picture — image not drawn"
            })
        } else {
            self.exhausted
                .then_some("Partial picture — rendering incomplete (limit)")
        }
    }
}

/// Keep the reference allowance of three live float RGBA canvases,
/// including the destination. Charge every sample against that allowance
/// even when the physical representation needs only four bytes.
const SAMPLE_BYTES: usize = std::mem::size_of::<[f32; 4]>();
fn default_max_layer_bytes(w: usize, h: usize) -> usize {
    w.saturating_mul(h)
        .saturating_mul(3 * SAMPLE_BYTES)
        .clamp(16 << 20, 512 << 20)
}
fn layer_room(w: usize, h: usize) -> usize {
    (default_max_layer_bytes(w, h) / SAMPLE_BYTES).saturating_sub(w * h)
}

#[cfg(test)]
pub(super) fn blank(w: usize, h: usize, bg: Pixel) -> Image {
    try_blank(w, h, bg).unwrap()
}

// The geometric layer budget cannot account for system fonts, other
// documents or a smaller process address-space limit. Reserve the whole
// destination before touching it, including temporary layers.
pub(super) fn try_blank(w: usize, h: usize, bg: Pixel) -> Result<Image, &'static str> {
    let len = w.checked_mul(h).ok_or("Invalid vector image dimensions")?;
    let pixels = crate::formats::image::try_pixels(len, bg)?;
    Ok(Image {
        width: w,
        height: h,
        pixels,
        kind: "Vector",
        mode: Mode::Auto,
        x: 0,
        y: 0,
        zoom: 0,
    })
}
pub fn render(
    scene: &Scene,
    w: usize,
    h: usize,
    view: Matrix,
    bg: Pixel,
    stop: &dyn Fn() -> bool,
) -> Result<Output, &'static str> {
    let fuel = (w as u64)
        .saturating_mul(h as u64)
        .saturating_mul(400)
        .clamp(120_000_000, 1_600_000_000);
    render_limited(scene, w, h, view, bg, stop, fuel)
}
pub(crate) fn render_limited(
    scene: &Scene,
    w: usize,
    h: usize,
    view: Matrix,
    bg: Pixel,
    stop: &dyn Fn() -> bool,
    fuel: u64,
) -> Result<Output, &'static str> {
    if w == 0 || h == 0 || w > 65536 || h > 65536 || w > MAX_PIXELS / h {
        return Err("Invalid vector image dimensions");
    }
    if !view.valid() {
        return Err("Invalid view transform");
    }
    if stop() {
        return Err("Cancelled");
    }
    let mut canvas = try_blank(w, h, bg)?;
    let mut cx = Context {
        stop,
        skipped: 0,
        fuel,
        room: layer_room(w, h),
        #[cfg(test)]
        remaining: usize::MAX,
        #[cfg(test)]
        commands: 0,
        scan: Scan::default(),
        glyphs: Default::default(),
    };
    let ok = cx.draw_nodes(&mut canvas, &scene.nodes, view, 0, bg == [0; 4]);
    if stop() {
        return Err("Cancelled");
    }
    Ok(Output {
        image: canvas,
        skipped: cx.skipped,
        exhausted: !ok,
    })
}

// Each worker owns a disjoint slice of whole rows. Keep the device
// coordinates of all edges and samples, including across band boundaries.
struct Rows<'a> {
    pixels: &'a mut [Pixel],
    split: bool,
    width: usize,
    first: usize,
    end: usize,
}
impl<'a> Rows<'a> {
    fn all(image: &'a mut Image) -> Self {
        Self {
            width: image.width,
            first: 0,
            end: image.height,
            pixels: &mut image.pixels,
            split: true,
        }
    }
    #[inline]
    fn row(&mut self, y: usize) -> &mut [Pixel] {
        &mut self.pixels[(y - self.first) * self.width..][..self.width]
    }
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    first: f32,
    // End heights are strictly positive after clipping. Keep the
    // winding in that otherwise unused sign bit, reducing the edge
    // array from 32 to 24 bytes per entry on 64-bit platforms.
    signed_end: f32,
    x: f64,
    slope: f64,
}
impl Edge {
    #[inline]
    fn end(&self) -> f32 {
        self.signed_end.abs()
    }
    #[inline]
    fn forward(&self) -> bool {
        self.signed_end.is_sign_positive()
    }
}
#[derive(Default)]
struct Scan {
    splits: usize,
    edges: Vec<Edge>,
    stamps: stamp::Cache,
    sweep: Sweep,
}
struct Prepared<'a> {
    edges: &'a [Edge],
    ink: Ink<'a>,
    rule: Rule,
    opacity: f32,
    blend: Blend,
}

enum Ink<'a> {
    Color(Pixel),
    Gradient(&'a Gradient, Matrix),
    Sampled(bitmap::Texture<'a>),
    Tile(Image, Matrix),
}
impl Ink<'_> {
    fn sample(&self, p: Point) -> Pixel {
        match self {
            Self::Color(c) => *c,
            Self::Sampled(t) => t.sample(p, false),
            Self::Gradient(g, inv) => g.sample(inv.map(p)),
            Self::Tile(img, inv) => {
                let q = inv.map(p);
                paint::bitmap(
                    img,
                    q.x.rem_euclid(1.) * img.width as f32,
                    q.y.rem_euclid(1.) * img.height as f32,
                    true,
                    true,
                )
            }
        }
    }
}

pub(super) struct Budget<'a> {
    pub fuel: &'a mut u64,
    pub stop: &'a dyn Fn() -> bool,
}
impl Budget<'_> {
    #[inline]
    pub fn spend(&mut self, n: usize) -> bool {
        let prev = *self.fuel;
        *self.fuel = prev.saturating_sub(n as u64);
        *self.fuel > 0 && (prev >> 14 == *self.fuel >> 14 || !(self.stop)())
    }
}

struct Context<'a> {
    stop: &'a dyn Fn() -> bool,
    skipped: usize,
    fuel: u64,
    room: usize,
    // Only the original raster tests observe the minimum remaining
    // allowance and the number of commands started before exhaustion.
    #[cfg(test)]
    remaining: usize,
    #[cfg(test)]
    commands: usize,
    scan: Scan,
    glyphs: glyph::Cache,
}
// At small text sizes a thin underline otherwise straddles the baseline
// and disappears into the letters. Hint the rule in device space so
// zoom, rotation and geometricPrecision retain the original metrics.
#[inline]
fn fill_matrix(node: &Node, mut m: Matrix, r: Rect) -> Matrix {
    if node.hint_underline
        && m.1 == 0.
        && m.2 == 0.
        && (2. ..=f32::from(node.hint_ppem)).contains(&m.3)
        && r.h > 0.
    {
        let top = m.5.round_ties_even() + (m.3 * r.y).round().max(1.);
        m.3 = (m.3 * r.h).round().max(1.) / r.h;
        m.5 = top - m.3 * r.y;
    }
    m
}

// Conservative bounds for an isolated layer. If a filter can generate
// colour outside its source, or inspecting the group costs too much,
// use the parent extent. Never crop a shadow down to its source path.
fn ink_bounds(nodes: &[Node], m: Matrix, left: &mut usize, depth: usize) -> Option<Rect> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut total: Option<Rect> = None;
    for node in nodes {
        *left = left.checked_sub(1)?;
        let t = m * node.m;
        let r = match &node.op {
            Kind::Group(g) if g.filters.is_empty() => ink_bounds(&g.children, t, left, depth + 1)?,
            Kind::Group(_) => return None,
            Kind::Mesh(tg) => {
                *left = left.checked_sub(tg.len())?;
                node.bounds()?.map(m)
            }
            Kind::RampMesh(tg, _) => {
                *left = left.checked_sub(tg.len())?;
                node.bounds()?.map(m)
            }
            Kind::Image(..) | Kind::Scan(..) => Rect::new(0., 0., 1., 1.).map(t),
            Kind::Fill(p, ..) | Kind::Stroke(p, ..) => {
                *left = left.checked_sub(p.0.len())?;
                let local = p.bounds()?;
                let b = local.map(fill_matrix(node, t, local));
                if let Kind::Stroke(_, _, pen) = &node.op {
                    let k = if pen.fixed {
                        1.
                    } else {
                        t.max_scale() * std::f32::consts::SQRT_2
                    };
                    let pad = pen.width.abs() * pen.miter.max(1.) * k;
                    if !pad.is_finite() {
                        return None;
                    }
                    b.pad(pad.max(1.))
                } else {
                    b
                }
            }
        };
        total = Some(total.map_or(r, |s| s.union(r)))
    }
    total
}
// Weighted combination of premultiplied colours. For a non-isolated
// group this interpolates the already-composited result with its original
// backdrop. For a knockout the source already contains shape coverage.
fn combine(dst: Pixel, src: Pixel, keep: f32, take: f32) -> Pixel {
    let a = dst[3] as f32 * keep;
    let b = src[3] as f32 * take;
    let total = a + b;
    if total < 0.5 {
        return [0; 4];
    }
    let mut pixel = [0; 4];
    for i in 0..3 {
        pixel[i] = ((dst[i] as f32 * a + src[i] as f32 * b) / total).round() as u8;
    }
    pixel[3] = total.round() as u8;
    pixel
}

// A PDF page crop and its body clip can each span almost the whole
// viewport. Compute opaque rectangle coverage without a third scratch layer.
fn clip_rect(nodes: &[Node], parent: Matrix) -> Option<(Point, Point)> {
    use super::Verb::{Close, Line, Move};
    let [node] = nodes else { return None };
    let Kind::Fill(path, Brush::Solid([_, _, _, 255]), _) = &node.op else {
        return None;
    };
    let [Move(a), Line(b), Line(c), Line(d), Close] = path.0.as_slice() else {
        return None;
    };
    let m = parent * node.m;
    if node.opacity != 1. || node.blend != Blend::Normal || node.glyph.is_some() || !m.valid() {
        return None;
    }
    let [a, b, c, d] = [*a, *b, *c, *d].map(|p| m.map(p));
    if ![a, b, c, d].iter().all(|p| p.valid())
        || !((a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x)
            || (a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y))
    {
        return None;
    }
    Some((
        Point::new(a.x.min(c.x), a.y.min(c.y)),
        Point::new(a.x.max(c.x), a.y.max(c.y)),
    ))
}

// The least covered pixel of an axis-aligned rectangle lies at a
// corner. Test the result after the same 8-bit quantisation used for
// the mask, including small roundoff in fitted view transforms.
fn mask_rect(img: &mut Image, lo: Point, hi: Point, stop: &dyn Fn() -> bool) -> bool {
    let overlap = |i: usize, start: f32, end: f32| {
        let p = i as f32;
        (end.min(p + 1.) - start.max(p)).max(0.)
    };
    let edge = |len: usize, a: f32, b: f32| overlap(0, a, b).min(overlap(len - 1, a, b));
    let dx = edge(img.width, lo.x, hi.x);
    let dy = edge(img.height, lo.y, hi.y);
    if (255. * (dy * dx)).round() == 255. {
        return true;
    }
    let x0 = (lo.x as usize).min(img.width);
    let x1 = (hi.x.ceil() as usize).clamp(x0, img.width);
    for (j, row) in img.pixels.chunks_exact_mut(img.width).enumerate() {
        if stop() {
            return false;
        }
        let dy = overlap(j, lo.y, hi.y);
        if dy == 0. || x0 == x1 {
            row.fill([0; 4]);
            continue;
        }
        row[..x0].fill([0; 4]);
        row[x1..].fill([0; 4]);
        let mask = |pixel: &mut Pixel, dx: f32| {
            let alpha = (255. * (dy * dx)).round();
            pixel[3] = paint::byte(pixel[3] as f32 * (alpha / 255.));
            if pixel[3] == 0 {
                *pixel = [0; 4];
            }
        };
        mask(&mut row[x0], overlap(x0, lo.x, hi.x));
        if x1 > x0 + 1 {
            mask(&mut row[x1 - 1], overlap(x1 - 1, lo.x, hi.x));
            if dy < 1. {
                for p in &mut row[x0 + 1..x1 - 1] {
                    mask(p, 1.);
                }
            } else {
                for p in &mut row[x0 + 1..x1 - 1] {
                    if p[3] == 0 {
                        *p = [0; 4];
                    }
                }
            }
        }
    }
    true
}

impl Context<'_> {
    fn draw(&mut self, img: &mut Image, items: &[Node], parent: Matrix, depth: usize) -> bool {
        self.draw_nodes(img, items, parent, depth, false)
    }

    fn draw_nodes(
        &mut self,
        img: &mut Image,
        items: &[Node],
        parent: Matrix,
        depth: usize,
        clear: bool,
    ) -> bool {
        #[cfg(test)]
        {
            self.remaining = self.remaining.min(self.room);
        }
        if depth > MAX_DEPTH {
            self.skipped += 1;
            return true;
        }
        let viewport = Rect::new(0., 0., img.width as f32, img.height as f32);
        for (index, node) in items.iter().enumerate() {
            if self.fuel < 1 || (self.stop)() {
                return false;
            }
            self.fuel -= 1;
            #[cfg(test)]
            {
                self.commands += 1;
            }
            let m = parent * node.m;
            if !m.valid() || node.opacity <= 0. || !node.opacity.is_finite() {
                continue;
            }
            match &node.op {
                Kind::Fill(path, brush, _) | Kind::Stroke(path, brush, _) => {
                    let (pen, rule) = match &node.op {
                        Kind::Fill(_, _, r) => (None, *r),
                        Kind::Stroke(_, _, p) => (Some(&**p), Rule::Nonzero),
                        _ => unreachable!(),
                    };
                    self.fuel = self.fuel.saturating_sub(path.0.len() as u64);
                    let Some(bounds) = path.bounds() else {
                        self.skipped += usize::from(!path.0.is_empty());
                        continue;
                    };
                    let m = fill_matrix(node, m, bounds);
                    let pad = pen.map_or(0., |p: &Pen| {
                        p.width.abs() * p.miter.max(1.) * if p.fixed { 1. } else { m.max_scale() }
                    });
                    if pad.is_finite()
                        && !bounds
                            .map(m)
                            .pad(if node.glyph.is_some() { 2. } else { 1. + pad })
                            .intersects(viewport)
                    {
                        continue;
                    }
                    if node.glyph.is_some()
                        && let Some(done) = self.glyphs.draw(
                            node,
                            m,
                            img,
                            &mut self.scan,
                            &mut Budget {
                                fuel: &mut self.fuel,
                                stop: self.stop,
                            },
                        )
                    {
                        if !done {
                            return false;
                        }
                        continue;
                    }
                    let Some(contours) = path.contours(0.035 / m.max_scale().max(0.0001)) else {
                        self.skipped += 1;
                        self.fuel = self.fuel.saturating_sub(262_144);
                        continue;
                    };
                    let ink = match brush {
                        Brush::Solid(c) => Ink::Color(*c),
                        Brush::Sampled(src, transform) => {
                            match self.texture(
                                img,
                                m * *transform,
                                bitmap::Source::color(src),
                                true,
                            ) {
                                Ok(Some(t)) => Ink::Sampled(t),
                                Ok(None) => continue,
                                Err(()) => return false,
                            }
                        }
                        Brush::Gradient(g) => {
                            let Some(inv) = (m * g.transform).inverse() else {
                                continue;
                            };
                            Ink::Gradient(g, inv)
                        }
                        Brush::Pattern {
                            transform,
                            tile,
                            items,
                        } => {
                            let t = m * *transform * tile.matrix();
                            let Some(inv) = t.inverse() else { continue };
                            let (w, h) = (
                                (t.0.hypot(t.1).round() as usize).clamp(1, 2048),
                                (t.2.hypot(t.3).round() as usize).clamp(1, 2048),
                            );
                            if w * h > self.room || tile.w <= 0. || tile.h <= 0. {
                                self.skipped += 1;
                                continue;
                            }
                            self.room -= w * h;
                            self.fuel = self.fuel.saturating_sub((w * h) as u64);
                            let Ok(mut tmp) = try_blank(w, h, [0; 4]) else {
                                self.skipped += 1;
                                return false;
                            };
                            let view = tile.fit(Rect::new(0., 0., w as f32, h as f32), "none");
                            if !self.draw(&mut tmp, items, view, depth + 1) {
                                return false;
                            }
                            self.room += w * h;
                            Ink::Tile(tmp, inv)
                        }
                    };
                    if self
                        .scan
                        .outline(&contours, m, pen, img.height, 600_000)
                        .is_none()
                    {
                        self.fuel = self.fuel.saturating_sub(600_000);
                        self.skipped += 1;
                        continue;
                    }
                    self.fuel = self.fuel.saturating_sub(self.scan.edges.len() as u64 * 2);
                    let mut budget = Budget {
                        fuel: &mut self.fuel,
                        stop: self.stop,
                    };
                    if !self.scan.draw(
                        &mut Rows::all(img),
                        ink,
                        rule,
                        node.opacity,
                        node.blend,
                        &mut budget,
                    ) {
                        return false;
                    }
                }
                Kind::Mesh(_) | Kind::RampMesh(..) => {
                    if !super::mesh::fits_row(img.width, self.room) {
                        self.skipped += 1;
                        continue;
                    }
                    let mut budget = Budget {
                        fuel: &mut self.fuel,
                        stop: self.stop,
                    };
                    if !super::mesh::draw(m, img, node, self.room, &mut budget) {
                        return false;
                    }
                }
                Kind::Image(src, smooth) => {
                    if !self.bitmap(img, node, m, bitmap::Source::color(src), *smooth) {
                        return false;
                    }
                }
                Kind::Scan(src, smooth) => {
                    if !self.bitmap(img, node, m, bitmap::Source::Scan(src), *smooth) {
                        return false;
                    }
                }
                Kind::Group(g) => {
                    if !self.group(img, g, m, node, depth + 1, clear && index == 0) {
                        return false;
                    }
                }
            }
        }
        true
    }
    fn group(
        &mut self,
        img: &mut Image,
        g: &Group,
        m: Matrix,
        node: &Node,
        depth: usize,
        clear: bool,
    ) -> bool {
        if node.blend == Blend::Normal
            && g.mask.is_none()
            && g.clip.is_none()
            && g.filters.is_empty()
            && !g.knockout
        {
            if node.opacity >= 1. {
                return self.draw_nodes(img, &g.children, m, depth, clear);
            }
            // A single normally blended leaf needs only one coverage
            // conversion. Do not round its antialiased alpha twice.
            if let [child] = &*g.children
                && child.blend == Blend::Normal
                && matches!(
                    child.op,
                    Kind::Fill(..) | Kind::Stroke(..) | Kind::Image(..) | Kind::Scan(..)
                )
            {
                return self.draw(img, &[child.clone().alpha(node.opacity)], m, depth);
            }
        }
        // Restrict all temporary images, including the mask and the
        // filter chain, to the actual affected region.
        let mut r = Rect::new(0., 0., img.width as f32, img.height as f32);
        if let Some(b) = ink_bounds(&g.children, m, &mut 16384, 0)
            && let Some(area) = filter::layer_bounds(&g.filters, m, b, self.room)
        {
            r = r.intersection(area.pad(1.))
        }
        if g.filters.is_empty()
            && let Some(clip) = &g.clip
            && let Some(b) = ink_bounds(clip, m, &mut 16384, 0)
        {
            r = r.intersection(b.pad(1.))
        }
        if r.w <= 0. || r.h <= 0. {
            return true;
        }
        let (x, y) = (r.x as usize, r.y as usize);
        let w = (r.right().ceil() as usize).min(img.width).saturating_sub(x);
        let h = (r.bottom().ceil() as usize)
            .min(img.height)
            .saturating_sub(y);
        if w == 0 || h == 0 {
            return true;
        }
        let m = Matrix::translate(-(x as f32), -(y as f32)) * m;
        let count = w * h;
        if count > self.room {
            self.skipped += 1;
            self.fuel = self.fuel.saturating_sub(count as u64);
            return self.fuel > 0;
        }
        self.fuel = self.fuel.saturating_sub(count as u64);
        // The first isolated group on an empty destination can draw
        // there directly. A full-size filter then has space for two
        // simultaneous results, e.g. a softened mask and its lighting.
        let isolated_canvas = w == img.width
            && h == img.height
            && !g.backdrop
            && !g.knockout
            && g.mask.is_none()
            && node.opacity == 1.
            && node.blend == Blend::Normal;
        if clear && isolated_canvas && !g.filters.is_empty() && g.clip.is_none() {
            if !self.clear_layer(img, &g.children, m, depth) {
                img.pixels.fill([0; 4]);
                return false;
            }
            let mut budget = Budget {
                fuel: &mut self.fuel,
                stop: self.stop,
            };
            if !filter::apply(img, &g.filters, m, self.room, &mut budget) {
                self.skipped += 1;
            }
            // Normal source-over leaves transparent destination pixels
            // transparent black, even when a filter produced hidden RGB.
            for row in img.pixels.chunks_exact_mut(w) {
                if (self.stop)() {
                    return false;
                }
                for p in row {
                    if p[3] == 0 {
                        *p = [0; 4];
                    }
                }
            }
            return self.fuel > 0;
        }
        // PDF pages typically put a clipped isolated group on white
        // paper. A uniform backing can be reconstructed exactly after
        // drawing, so the destination itself can be the isolated layer.
        if isolated_canvas
            && (clear || depth == 1)
            && g.filters.is_empty()
            && let Some((lo, hi)) = g.clip.as_deref().and_then(|c| clip_rect(c, m))
            && (clear || img.pixels.iter().all(|&p| p == [255; 4]))
        {
            if !clear {
                img.pixels.fill([0; 4]);
            }
            if !self.clear_layer(img, &g.children, m, depth) || !mask_rect(img, lo, hi, self.stop) {
                // An incomplete isolated group is never published.
                img.pixels.fill(if clear { [0; 4] } else { [255; 4] });
                return false;
            }
            if !clear {
                for row in img.pixels.chunks_exact_mut(w) {
                    if (self.stop)() {
                        return false;
                    }
                    for p in row {
                        let a = u16::from(p[3]);
                        // Exact normal source-over on opaque white.
                        for c in &mut p[..3] {
                            *c = 255 - (((255 - u16::from(*c)) * a + 127) / 255) as u8;
                        }
                        p[3] = 255;
                    }
                }
            }
            self.fuel = self.fuel.saturating_sub(count as u64);
            return self.fuel > 0;
        }
        self.room -= count;
        let Ok(mut tmp) = try_blank(w, h, [0; 4]) else {
            self.skipped += 1;
            return false;
        };
        let backdrop =
            g.backdrop && !g.knockout && g.filters.is_empty() && node.blend == Blend::Normal;
        if backdrop {
            for (row, line) in tmp.pixels.chunks_exact_mut(w).enumerate() {
                let at = (row + y) * img.width + x;
                line.copy_from_slice(&img.pixels[at..at + w]);
            }
        }
        if g.knockout && g.children.len() > 1 {
            if count > self.room {
                self.room += count;
                self.skipped += 1;
                return self.fuel > 0;
            }
            self.room -= count;
            let Ok(mut piece) = try_blank(w, h, [0; 4]) else {
                self.skipped += 1;
                return false;
            };
            for child in g.children.iter() {
                self.fuel = self.fuel.saturating_sub(2 * count as u64);
                piece.pixels.fill([0; 4]);
                if !self.draw(&mut piece, std::slice::from_ref(child), m, depth) {
                    return false;
                }
                // Knock out the previous shape only where the new
                // child covers it. Paint opacity is distinct from shape.
                let alpha = match &child.op {
                    Kind::Fill(_, Brush::Solid(c), _) | Kind::Stroke(_, Brush::Solid(c), _) => c[3],
                    _ => 255,
                };
                let opaque = (child.opacity * alpha as f32).round().max(1.);
                for (dest, &src) in tmp.pixels.iter_mut().zip(&piece.pixels) {
                    if src[3] > 0 {
                        let keep = (1. - src[3] as f32 / opaque).max(0.);
                        *dest = if keep == 0. {
                            src
                        } else {
                            combine(*dest, src, keep, 1.)
                        };
                    }
                }
            }
            self.room += count;
        } else {
            let done = if backdrop {
                self.draw(&mut tmp, &g.children, m, depth)
            } else {
                self.clear_layer(&mut tmp, &g.children, m, depth)
            };
            if !done {
                return false;
            }
        }
        if !g.filters.is_empty() {
            let mut budget = Budget {
                fuel: &mut self.fuel,
                stop: self.stop,
            };
            if !filter::apply(&mut tmp, &g.filters, m, self.room, &mut budget) {
                self.skipped += 1
            }
        }
        for (mask, luma) in g
            .clip
            .as_deref()
            .map(|c| (c, false))
            .into_iter()
            .chain(g.mask.as_ref().map(|(nodes, b)| (&**nodes, *b)))
        {
            if !backdrop
                && !luma
                && let Some((lo, hi)) = clip_rect(mask, m)
            {
                self.fuel = self.fuel.saturating_sub(count as u64);
                if !mask_rect(&mut tmp, lo, hi, self.stop) {
                    return false;
                }
                continue;
            }
            if self.room < count {
                self.room += count;
                self.skipped += 1;
                return true;
            }
            self.room -= count;
            self.fuel = self.fuel.saturating_sub(count as u64 * 2);
            let Ok(mut cover) = try_blank(w, h, [0; 4]) else {
                self.skipped += 1;
                return false;
            };
            if !self.draw(&mut cover, mask, m, depth) {
                return false;
            }
            for (i, (v, c)) in tmp.pixels.iter_mut().zip(cover.pixels).enumerate() {
                let value = if luma {
                    (c[0] as u32 * 54 + c[1] as u32 * 183 + c[2] as u32 * 19) as f32 / 65280.
                } else {
                    1.
                };
                let opacity = value * c[3] as f32 / 255.;
                if backdrop {
                    let old = img.pixels[(i / w + y) * img.width + x + i % w];
                    *v = combine(old, *v, 1. - opacity, opacity);
                } else {
                    v[3] = paint::byte(v[3] as f32 * opacity);
                }
            }
            self.room += count;
        }
        let (opacity, blend) = (node.opacity, node.blend);
        let parallel = count >= 131072
            && self.scan.splits < MAX_SPLITS
            && (backdrop || blend != Blend::Normal || opacity < 1.);
        self.scan.splits += usize::from(parallel);
        let width = img.width;
        let band = (65536 / w).max(1);
        let work = img.pixels[y * width..(y + h) * width]
            .chunks_mut(width * band)
            .enumerate();
        let result =
            crate::formats::image::parallel_bands(work, parallel, self.stop, |(i, part), stop| {
                let source = &tmp.pixels[i * band * w..];
                for (out, src) in part.chunks_exact_mut(width).zip(source.chunks_exact(w)) {
                    if stop() {
                        return Err("Cancelled");
                    }
                    for (v, &s) in out[x..x + w].iter_mut().zip(src) {
                        if backdrop {
                            *v = combine(*v, s, 1. - opacity, opacity);
                        } else if s[3] != 0 {
                            blend.over(v, s, opacity);
                        }
                    }
                }
                Ok(())
            });
        if result.is_err() {
            return false;
        }
        self.room += count;
        self.fuel > 0
    }
}

#[cfg(test)]
#[path = "../../tests/original/raster_limits.rs"]
pub(super) mod original_limits;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::Path;

    #[test]
    fn small_effects_keep_their_input_offsets_and_intermediate_halo() {
        use crate::vector::{Filter, Primitive, Source};
        let src = Node::fill(
            Path::rect(Rect::new(44., 58., 20., 15.)),
            [11, 25, 222, 233],
        );
        let region = Rect::new(101., 108., 45., 62.);
        let draw = |mut chain: Vec<Filter>, crop: bool| {
            if !crop {
                // A primitive with no declared region forces a full-page
                // temporary. The last operation observes exactly the same
                // result after its predecessors have clipped to their regions.
                let input = Source::Result(chain.len() - 1);
                chain.push(Filter {
                    input,
                    linear_rgb: false,
                    op: Primitive::Offset(Point::default()),
                    region: None,
                });
            }
            let group = Group {
                children: [src.clone()].into(),
                filters: chain.into(),
                ..Default::default()
            };
            let scene = Scene::new(301., 267., vec![Node::new(Kind::Group(group))]);
            let out = render(&scene, 301, 267, Matrix::ID, [0; 4], &|| false).unwrap();
            assert!(out.warning().is_none());
            out.image.pixels
        };
        let shift = Point::new(79., 81.);
        let r = Point::new(3., 5.);
        let step = |input, op| Filter {
            input,
            op,
            linear_rgb: false,
            region: Some(region),
        };
        for chain in [
            vec![step(
                Source::Graphic,
                Primitive::Shadow(shift, r, [0, 0, 0, 200]),
            )],
            vec![
                step(Source::Graphic, Primitive::Offset(shift)),
                step(Source::Result(0), Primitive::Blur(r)),
            ],
            vec![
                step(Source::Alpha, Primitive::Offset(shift)),
                step(
                    Source::Result(0),
                    Primitive::Morphology {
                        radius: r,
                        dilate: true,
                    },
                ),
            ],
            vec![step(
                Source::Graphic,
                Primitive::Diffuse {
                    surface: 2.,
                    constant: 1.,
                    light: [0., 0., 1.],
                    color: [255, 0, 0, 255],
                },
            )],
        ] {
            let actual = draw(chain.clone(), true);
            assert!(actual.iter().any(|p| p[3] > 0));
            assert!(actual == draw(chain, false));
        }
    }

    #[test]
    fn many_small_filters_fit_without_lifting_the_page_budget() {
        let mut source = String::from(
            "<svg width='800' height='800'><defs><filter id='f'><feGaussianBlur stdDeviation='2'/></filter></defs>",
        );
        for i in 0..49 {
            let (x, y) = (41 + i % 7 * 110, 41 + i / 7 * 110);
            source.push_str(&format!(
                "<rect x='{x}' y='{y}' width='20' height='18' filter='url(#f)'/>"
            ));
        }
        source.push_str("</svg>");
        let scene = crate::formats::svg::parse(source.as_bytes()).unwrap();
        let picture = render(&scene, 800, 800, Matrix::ID, [0; 4], &|| false).unwrap();
        assert!(picture.warning().is_none());
        for i in 0..49 {
            let (x, y) = (41 + i % 7 * 110, 41 + i / 7 * 110);
            let a = picture.image.pixels[(y + 8) * 800 + x - 1][3];
            assert!(0 < a && a < 128);
        }
    }

    #[test]
    fn full_svg_viewport_leaves_room_for_blur_and_rejects_partial_groups() {
        let src = br#"<svg width="640" height="600">
          <defs><filter id="soft"><feGaussianBlur stdDeviation="2"/></filter></defs>
          <rect x="160" y="120" width="320" height="360" filter="url(#soft)"/>
        </svg>"#;
        let scene = crate::formats::svg::parse(src).unwrap();
        let result = render(&scene, 640, 600, Matrix::ID, [0; 4], &|| false).unwrap();
        assert!(result.warning().is_none());
        let edge = result.image.pixels[300 * 640 + 159][3];
        assert!(edge > 0 && edge < 128);
        assert_eq!(result.image.pixels[300 * 640 + 320], [0, 0, 0, 255]);

        let scene = crate::formats::svg::parse(
            br#"<svg width="32" height="32"><rect width="32" height="32"/></svg>"#,
        )
        .unwrap();
        let partial = render_limited(&scene, 32, 32, Matrix::ID, [0; 4], &|| false, 1500).unwrap();
        assert!(partial.exhausted);
        assert!(partial.image.pixels.iter().all(|p| *p == [0; 4]));
    }

    #[test]
    fn a_fractional_terminal_fit_preserves_full_canvas_filter_space() {
        use crate::vector::view::{Grid, View};
        let scene=crate::formats::svg::parse(br#"<svg width="1440" height="1120">
            <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="1440" height="1120">
            <feGaussianBlur stdDeviation="6"/></filter></defs>
            <rect x="100" y="40" width="620" height="1000" filter="url(#f)"/></svg>"#).unwrap();
        let mut view = View::svg(false);
        view.scene = Some(scene.into());
        for (w, h) in [(120, 37), (82, 42)] {
            let grid = Grid {
                w,
                h,
                cw: 8,
                ch: 16,
            };
            let t = view.geometry(grid).unwrap().target(true);
            let result = render(
                view.scene.as_ref().unwrap(),
                t.width,
                t.height,
                t.transform,
                [0; 4],
                &|| false,
            )
            .unwrap();
            assert!(result.warning().is_none());
            let middle = t.height / 2 * t.width + t.width / 2;
            assert!((40..180).contains(&result.image.pixels[middle][3]));
        }
    }

    #[test]
    fn a_first_group_can_share_the_viewport_with_two_live_filter_results() {
        let scene = crate::formats::svg::parse(
            br##"<svg width="640" height="600">
            <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="640" height="600">
              <feMorphology in="SourceAlpha" operator="dilate" radius="8" result="expanded"/>
              <feGaussianBlur in="expanded" stdDeviation="2" result="soft"/>
              <feDiffuseLighting in="soft" surfaceScale="1" lighting-color="#00ff00">
                <feDistantLight elevation="60" azimuth="30"/>
              </feDiffuseLighting>
              <feComposite operator="in" in2="soft" result="shaped"/>
              <feComposite in="SourceGraphic" in2="shaped"/>
            </filter></defs>
            <g><rect x="100" y="100" width="410" height="400" fill="red" filter="url(#f)"/>
               <rect x="120" y="120" width="34" height="34" fill="blue"/></g>
        </svg>"##,
        )
        .unwrap();
        let output = render(&scene, 640, 600, Matrix::ID, [0; 4], &|| false).unwrap();
        assert!(scene.warnings.is_empty() && output.warning().is_none());
        let at = |x: usize, y: usize| output.image.pixels[y * 640 + x];
        assert!(at(96, 180)[1] > 0 && at(96, 180)[3] > 0);
        assert_eq!(at(190, 180), [255, 0, 0, 255]);
        assert_eq!(at(130, 130), [0, 0, 255, 255]);
        assert_eq!(at(4, 5), [0; 4]);
    }
    #[test]
    fn canvas_reservation_rejects_overflow_and_preserves_the_background() {
        assert!(try_blank(usize::MAX, 2, [0; 4]).is_err());
        assert!(try_blank(usize::MAX / 2, 1, [0; 4]).is_err());
        let empty = try_blank(0, 4, [0; 4]).unwrap();
        assert!(empty.pixels.is_empty());
        let mut transparent = try_blank(512, 513, [0; 4]).unwrap();
        assert!(transparent.pixels.iter().all(|p| *p == [0; 4]));
        transparent.pixels.push([1; 4]);
        assert_eq!(transparent.pixels[512 * 513], [1; 4]);
        let small = try_blank(2, 3, [7, 21, 56, 170]).unwrap();
        assert_eq!(small.pixels, [[7, 21, 56, 170]; 6]);
    }

    #[test]
    fn clipped_white_page_preserves_isolation_and_rounding() {
        use std::sync::Arc;
        let r = Rect::new(0., 0., 32., 32.);
        let mut child = Node::fill(Path::rect(r), [20, 143, 227, 139]);
        child.blend = Blend::Multiply;
        let shade = Node::fill(Path::rect(Rect::new(3.1, 0.2, 12., 4.)), [162, 72, 59, 107]);
        let layer = Node::new(Kind::Group(Group {
            children: Arc::new([child, shade]),
            clip: Some(Arc::new([Node::fill(
                Path::rect(Rect::new(0.45, 1.25, 31., 30.)),
                [255; 4],
            )])),
            ..Default::default()
        }));
        // A nested group uses the ordinary explicit temporary layer.
        let paint = |node| {
            let scene = Scene::new(32., 32., vec![Node::fill(Path::rect(r), [255; 4]), node]);
            let out = render(&scene, 32, 32, Matrix::ID, [0; 4], &|| false).unwrap();
            assert!(!out.exhausted && out.skipped == 0);
            out.image.pixels
        };
        assert_eq!(paint(layer.clone()), paint(Node::group(vec![layer])));
    }

    #[test]
    fn clipping_partial_pixel_corners_and_empty_edges_in_place() {
        let mut img = blank(6, 6, [111, 123, 222, 255]);
        assert!(mask_rect(
            &mut img,
            Point::new(1.5, 0.5),
            Point::new(5.75, 4.5),
            &|| false
        ));
        assert_eq!(img.pixels[0], [0; 4]);
        assert_eq!(img.pixels[1], [111, 123, 222, 64]);
        assert_eq!(img.pixels[5][3], 96);
        assert_eq!(img.pixels[30], [0; 4]);
        let mut almost = blank(1, 1, [11, 22, 33, 255]);
        assert!(mask_rect(
            &mut almost,
            Point::new(0.0011, 0.0011),
            Point::new(1., 1.),
            &|| false
        ));
        assert_eq!(almost.pixels[0][3], 254);
    }

    #[test]
    fn full_clip_preserves_the_isolated_backdrop_and_fractional_edges() {
        let rect = |x| Path::rect(Rect::new(x, 0., 8., 8.));
        let mut child = Node::fill(rect(0.), [120, 30, 50, 255]);
        child.blend = Blend::Multiply;
        let draw = |x, bg| {
            let root = Node::new(Kind::Group(Group {
                children: [child.clone()].into(),
                clip: Some([Node::fill(rect(x), [255; 4])].into()),
                ..Group::default()
            }));
            render(
                &Scene::new(8., 8., vec![root]),
                8,
                8,
                Matrix::ID,
                bg,
                &|| false,
            )
            .unwrap()
            .image
            .pixels[0]
        };
        assert_eq!(draw(0., [0; 4]), [120, 30, 50, 255]);
        assert_eq!(draw(0., [40, 60, 90, 255]), [120, 30, 50, 255]);
        assert_eq!(draw(0.5, [0; 4]), [120, 30, 50, 128]);
    }

    #[test]
    fn offscreen_crossing_keys_preserve_order_and_signed_zero() {
        use super::scan::ordered_bits;
        let xs = [-1e30f32, -0.25, -0., 0., 0.5, 1024., 1e30];
        let keys = xs.map(|x| ordered_bits(x.to_bits() as i32));
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(keys.map(|k| ordered_bits(k) as u32), xs.map(f32::to_bits));
    }

    #[test]
    fn short_edges_leave_no_crossing_after_their_last_subscanline() {
        for rule in [Rule::Nonzero, Rule::EvenOdd] {
            let mut image = blank(6, 3, [0; 4]);
            let mut scan = Scan::default();
            for (left, right, top, bottom) in [
                (2.25, 4.75, 0., 0.5),
                (0.5, 1.5, 0.75, 1.),
                (-2., 2., 1., 1.5),
            ] {
                scan.edge(Point::new(left, top), Point::new(left, bottom), 3);
                scan.edge(Point::new(right, bottom), Point::new(right, top), 3);
            }
            let mut fuel = 1000;
            assert!(scan.draw(
                &mut Rows::all(&mut image),
                Ink::Color([255; 4]),
                rule,
                1.,
                Blend::Normal,
                &mut Budget {
                    fuel: &mut fuel,
                    stop: &|| false
                },
            ));
            let alpha: Vec<_> = image.pixels.iter().map(|p| p[3]).collect();
            assert_eq!(&alpha[..6], &[32, 32, 96, 128, 96, 0]);
            assert_eq!(&alpha[6..12], &[128, 128, 0, 0, 0, 0]);
            assert_eq!(&alpha[12..], &[0; 6]);
        }
    }

    #[test]
    fn clipped_scan_fits_the_last_layer_and_matches_the_unclipped_picture() {
        // The destination and clip use two of three full-size canvases.
        // There is room for the minified scan but no more column storage.
        let (w, h) = (640, 600);
        assert_eq!(layer_room(w, h), 2 * w * h);
        let mut src = blank(2 * w, 2 * h, [255; 4]);
        for (y, row) in src.pixels.chunks_exact_mut(2 * w).enumerate() {
            for (x, p) in row.iter_mut().enumerate() {
                if (x + y) % 2 == 0 {
                    *p = [0, 32, 128, 255];
                }
            }
        }
        let rect = Rect::new(0., 0., w as f32, h as f32);
        let picture = Node::image(src.into(), rect);
        let clipped = Node::new(Kind::Group(Group {
            children: vec![picture.clone()].into(),
            clip: Some(vec![Node::fill(Path::rect(rect), [255; 4])].into()),
            ..Group::default()
        }));
        let draw = |n, view, bg| {
            let scene = Scene::new(rect.w, rect.h, vec![n]);
            let result = render(&scene, w, h, view, bg, &|| false).unwrap();
            assert!(result.warning().is_none());
            result.image.pixels
        };
        // A coloured backdrop still needs the separate clip layer.
        let desk = [51, 53, 57, 255];
        let pixels = draw(clipped.clone(), Matrix::ID, desk);
        assert_eq!(pixels[0], [128, 144, 192, 255]);
        assert_eq!(pixels, draw(picture.clone(), Matrix::ID, desk));
        // Zooming into a white page adds a border of filter taps on all
        // four sides. A separate clip layer leaves too little space for
        // that border. The scan must stay visible and match a direct draw.
        let zoom = Matrix(1.25, 0., 0., 1.25, -60., -80.);
        let pixels = draw(clipped, zoom, [255; 4]);
        assert!(pixels.iter().any(|p| p[0] < 190));
        assert_eq!(pixels, draw(picture, zoom, [255; 4]));
    }

    #[test]
    fn fractional_rectangles_match_the_general_sweep_and_budget() {
        let draw = |[l, t, r, b]: [f32; 4], fast, mut fuel| {
            let mut image = blank(13, 11, [85, 28, 41, 205]);
            let mut scan = Scan::default();
            scan.edge(Point::new(l, t), Point::new(l, b), 11);
            scan.edge(Point::new(r, b), Point::new(r, t), 11);
            let mut rows = Rows::all(&mut image);
            let mut budget = Budget {
                fuel: &mut fuel,
                stop: &|| false,
            };
            let color = [183, 88, 101, 255];
            let done = if fast {
                scan.draw(
                    &mut rows,
                    Ink::Color(color),
                    Rule::Nonzero,
                    1.,
                    Blend::Normal,
                    &mut budget,
                )
            } else {
                scan.sweep.paint(
                    &mut rows,
                    &Prepared {
                        edges: &scan.edges,
                        ink: Ink::Color(color),
                        rule: Rule::Nonzero,
                        opacity: 1.,
                        blend: Blend::Normal,
                    },
                    None,
                    &mut budget,
                )
            };
            (done, fuel, image.pixels)
        };
        for rect in [
            [0., 0., 12.81, 10.35],
            [-1.2, 2.4, 12.6, 7.5],
            [7.04, 0.16, 7.96, 0.71],
            [11.7, 3., 10.2, 4.71],
            [0.3, 0.2, 22.9, 20.7],
            [-11.5, -1., -0.1, 12.5],
            [2.5, 0., 2.5, 10.5],
            [0.25, 1., 0.76, 11.],
        ] {
            for fuel in [1, 5, 10, 11, 17, 28, 90, 5000] {
                assert_eq!(
                    draw(rect, true, fuel),
                    draw(rect, false, fuel),
                    "{rect:?}, {fuel}"
                );
            }
        }
    }

    #[test]
    fn solid_rectangles_match_scan_conversion_including_fuel_and_clipping() {
        let draw = |x, y, right, bottom, opacity, mut fuel| {
            let mut image = blank(12, 15, [0; 4]);
            let mut scan = Scan::default();
            scan.edge(Point::new(x, y), Point::new(x, bottom), image.height);
            scan.edge(
                Point::new(right, bottom),
                Point::new(right, y),
                image.height,
            );
            let ok = scan.draw(
                &mut Rows::all(&mut image),
                Ink::Color([1, 2, 3, 255]),
                Rule::Nonzero,
                opacity,
                Blend::Normal,
                &mut Budget {
                    fuel: &mut fuel,
                    stop: &|| false,
                },
            );
            (image.pixels, ok, fuel)
        };
        for (a, b, c, d) in [
            (0., 0., 12., 15.),
            (-4., 2., 7., 10.),
            (10., 3., 6., 14.),
            (9., 9., 20., 20.),
            (3., -9., 5., 6.),
        ] {
            for fuel in [1, 5, 16, 21, 90, 5000] {
                // Saturates to full alpha in the general path.
                assert_eq!(
                    draw(a, b, c, d, 1., fuel),
                    draw(a, b, c, d, 1f32.next_up(), fuel)
                );
            }
        }
    }
}
