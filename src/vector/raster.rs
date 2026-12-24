//! Scan convert a display list into a bounded RGBA viewport. Compute exact
//! horizontal coverage on subscanlines. The active edge list and coverage
//! row are reused for every path. No allocation scales with offscreen area.
use super::{
    Blend, Brush, Gradient, Group, Image, Kind, Matrix, Node, Pen, Pixel, Point, Rect, Rule, Scene,
    filter, paint, stroke,
};
use crate::formats::image::Mode;

mod bitmap;
mod glyph;
pub(crate) use bitmap::prescale;
const MAX_PIXELS: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 48;
const SAMPLES: usize = 8;
const MAX_CUTS: usize = 32;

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

pub(super) fn blank(w: usize, h: usize, bg: Pixel) -> Image {
    Image {
        width: w,
        height: h,
        pixels: vec![bg; w * h],
        kind: "Vector",
        mode: Mode::Auto,
        x: 0,
        y: 0,
        zoom: 0,
    }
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
    let mut canvas = blank(w, h, bg);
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
    let ok = cx.draw(&mut canvas, &scene.nodes, view, 0);
    if stop() {
        return Err("Cancelled");
    }
    Ok(Output {
        image: canvas,
        skipped: cx.skipped,
        exhausted: !ok,
    })
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    first: f32,
    end: f32,
    x: f64,
    slope: f64,
    winding: i32,
}
#[derive(Default)]
struct Scan {
    edges: Vec<Edge>,
    active: Vec<Edge>,
    cross: Vec<(f32, i32)>,
    row: Vec<f32>,
}
impl Scan {
    fn edge(&mut self, mut a: Point, mut b: Point, h: usize) {
        if a.y == b.y || !a.valid() || !b.valid() {
            return;
        }
        let winding = if a.y > b.y {
            std::mem::swap(&mut a, &mut b);
            -1
        } else {
            1
        };
        let first = a.y.max(0.);
        let end = b.y.min(h as f32);
        if end <= first {
            return;
        }
        // Clip before interpolation. Large offscreen endpoints must not
        // round away an entire on-screen interval.
        let slope = (b.x as f64 - a.x as f64) / (b.y as f64 - a.y as f64);
        let x = a.x as f64 + (first as f64 - a.y as f64) * slope;
        self.edges.push(Edge {
            first,
            end,
            x,
            slope,
            winding,
        });
    }
    fn span(&mut self, x0: f32, x1: f32, height: f32, l: &mut usize, r: &mut usize) {
        let w = self.row.len();
        let a = x0.clamp(0., w as f32);
        let b = x1.clamp(0., w as f32);
        if b <= a || !a.is_finite() || !b.is_finite() {
            return;
        }
        let i = a as usize;
        let j = b.ceil() as usize;
        *l = (*l).min(i);
        *r = (*r).max(j);
        if j <= i + 1 {
            self.row[i] += height * (b - a)
        } else {
            self.row[i] += height * ((i + 1) as f32 - a);
            for v in &mut self.row[i + 1..j - 1] {
                *v += height
            }
            self.row[j - 1] += height * (b - (j - 1) as f32)
        }
    }

    fn draw(
        &mut self,
        dst: &mut Image,
        ink: Ink<'_>,
        rule: Rule,
        opacity: f32,
        blend: Blend,
        budget: &mut Budget<'_>,
    ) -> bool {
        if self.edges.is_empty() {
            return true;
        }
        self.edges
            .sort_unstable_by(|a, b| a.first.total_cmp(&b.first));
        self.row.resize(dst.width, 0.);
        let mut i = 0;
        self.active.clear();
        let mut y = self.edges[0].first as usize;
        while y < dst.height && (i < self.edges.len() || !self.active.is_empty()) {
            let top = y as f32;
            let bottom = top + 1.;
            self.active.retain(|e| e.end > top);
            while i < self.edges.len() && self.edges[i].first < bottom {
                self.active.push(self.edges[i]);
                i += 1;
            }
            // Split at actual endpoints, so a very thin horizontal
            // stroke cannot fall between samples. Vertical edges need
            // no subdivision. Limit additional cuts per row, including
            // for a malicious path with thousands of tiny segments.
            let mut cuts = [0f32; SAMPLES + 1 + MAX_CUTS];
            let steps = if self.active.iter().all(|e| e.slope == 0.) {
                1
            } else {
                SAMPLES
            };
            for (k, v) in cuts[..=steps].iter_mut().enumerate() {
                *v = top + k as f32 / steps as f32;
            }
            let mut n = steps + 1;
            for e in &self.active {
                for cut in [e.first, e.end] {
                    if top < cut && cut < bottom && n < cuts.len() {
                        cuts[n] = cut;
                        n += 1;
                    }
                }
            }
            if n > steps + 1 {
                cuts[..n].sort_unstable_by(f32::total_cmp);
            }
            let (mut l, mut r) = (dst.width, 0);
            for part in cuts[..n].windows(2) {
                let height = part[1] - part[0];
                if height <= 0. {
                    continue;
                }
                let middle = (part[0] as f64 + part[1] as f64) * 0.5;
                self.cross.clear();
                if !budget.spend(1 + self.active.len() * 2) {
                    return false;
                }
                for e in &self.active {
                    if middle >= e.first as f64 && middle < e.end as f64 {
                        let x = e.x + (middle - e.first as f64) * e.slope;
                        self.cross.push((x as f32, e.winding));
                    }
                }
                self.cross.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                let mut level = 0;
                let mut start = 0.;
                for n in 0..self.cross.len() {
                    let (x, winding) = self.cross[n];
                    let last = level;
                    if rule == Rule::EvenOdd {
                        level ^= 1
                    } else {
                        level += winding
                    }
                    if last == 0 {
                        start = x
                    }
                    if level == 0 && x > start {
                        if !budget.spend((x - start).min(dst.width as f32) as usize) {
                            return false;
                        }
                        self.span(start, x, height, &mut l, &mut r)
                    }
                }
            }
            if r > l {
                let row = &mut dst.pixels[y * dst.width..][..dst.width];
                for (i, v) in self.row[l..r].iter_mut().enumerate() {
                    let weight = std::mem::take(v);
                    if weight <= 0. {
                        continue;
                    }
                    let color = ink.sample(Point::new((i + l) as f32 + 0.5, y as f32 + 0.5));
                    blend.over(&mut row[l + i], color, weight * opacity)
                }
            }
            y += 1;
            if self.active.is_empty() && i < self.edges.len() {
                y = y.max(self.edges[i].first as usize)
            }
        }
        true
    }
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
            Kind::Image(..) => Rect::new(0., 0., 1., 1.).map(t),
            Kind::Fill(p, ..) | Kind::Stroke(p, ..) => {
                *left = left.checked_sub(p.0.len())?;
                let b = p.bounds()?.map(t);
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

impl Context<'_> {
    fn draw(&mut self, img: &mut Image, items: &[Node], parent: Matrix, depth: usize) -> bool {
        #[cfg(test)]
        {
            self.remaining = self.remaining.min(self.room);
        }
        if depth > MAX_DEPTH {
            self.skipped += 1;
            return true;
        }
        let viewport = Rect::new(0., 0., img.width as f32, img.height as f32);
        for node in items {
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
                            match self.texture(img, m * *transform, src, true) {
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
                            let mut tmp = blank(w, h, [0; 4]);
                            let view = tile.fit(Rect::new(0., 0., w as f32, h as f32), "none");
                            if !self.draw(&mut tmp, items, view, depth + 1) {
                                return false;
                            }
                            self.room += w * h;
                            Ink::Tile(tmp, inv)
                        }
                    };
                    self.scan.edges.clear();
                    if let Some(pen) = pen {
                        if stroke::expand(&contours, m, pen, |a, b| {
                            self.scan.edge(a, b, img.height)
                        })
                        .is_none()
                        {
                            self.fuel = self.fuel.saturating_sub(600_000);
                            self.skipped += 1;
                            continue;
                        }
                    } else {
                        for contour in &contours {
                            if let Some(last) = contour.points.last() {
                                let mut a = m.map(*last);
                                for &v in &contour.points {
                                    let b = m.map(v);
                                    self.scan.edge(a, b, img.height);
                                    a = b
                                }
                            }
                        }
                    }
                    self.fuel = self.fuel.saturating_sub(self.scan.edges.len() as u64 * 2);
                    let mut budget = Budget {
                        fuel: &mut self.fuel,
                        stop: self.stop,
                    };
                    if !self
                        .scan
                        .draw(img, ink, rule, node.opacity, node.blend, &mut budget)
                    {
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
                    if !self.bitmap(img, node, m, src, *smooth) {
                        return false;
                    }
                }
                Kind::Group(g) => {
                    if !self.group(img, g, m, node, depth + 1) {
                        return false;
                    }
                }
            }
        }
        true
    }
    fn group(&mut self, img: &mut Image, g: &Group, m: Matrix, node: &Node, depth: usize) -> bool {
        if node.blend == Blend::Normal
            && g.mask.is_none()
            && g.clip.is_none()
            && g.filters.is_empty()
            && !g.knockout
        {
            if node.opacity >= 1. {
                return self.draw(img, &g.children, m, depth);
            }
            // A single normally blended leaf needs only one coverage
            // conversion. Do not round its antialiased alpha twice.
            if let [child] = &*g.children
                && child.blend == Blend::Normal
                && matches!(
                    child.op,
                    Kind::Fill(..) | Kind::Stroke(..) | Kind::Image(..)
                )
            {
                return self.draw(img, &[child.clone().alpha(node.opacity)], m, depth);
            }
        }
        // Restrict all temporary images, including the mask and the
        // filter chain, to the actual affected region.
        let mut r = Rect::new(0., 0., img.width as f32, img.height as f32);
        if g.filters.is_empty()
            && let Some(b) = ink_bounds(&g.children, m, &mut 16384, 0)
        {
            r = r.intersection(b.pad(1.))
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
        self.room -= count;
        self.fuel = self.fuel.saturating_sub(count as u64);
        let mut tmp = blank(w, h, [0; 4]);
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
            let mut piece = blank(w, h, [0; 4]);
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
        } else if !self.draw(&mut tmp, &g.children, m, depth) {
            return false;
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
                let overlap = |i: usize, start: f32, end: f32| {
                    let p = i as f32;
                    (end.min(p + 1.) - start.max(p)).max(0.)
                };
                for (j, row) in tmp.pixels.chunks_exact_mut(w).enumerate() {
                    if (self.stop)() {
                        return false;
                    }
                    let dy = overlap(j, lo.y, hi.y);
                    for (i, pixel) in row.iter_mut().enumerate() {
                        let alpha = (255. * (dy * overlap(i, lo.x, hi.x))).round();
                        pixel[3] = (pixel[3] as f32 * (alpha / 255.)).round() as u8;
                    }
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
            let mut cover = blank(w, h, [0; 4]);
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
                    v[3] = (v[3] as f32 * opacity).round() as u8;
                }
            }
            self.room += count;
        }
        for (row, source) in tmp.pixels.chunks_exact(w).enumerate() {
            if (self.stop)() {
                return false;
            }
            let begin = (row + y) * img.width + x;
            for (v, &src) in img.pixels[begin..begin + w].iter_mut().zip(source) {
                if backdrop {
                    *v = combine(*v, src, 1. - node.opacity, node.opacity);
                } else {
                    node.blend.over(v, src, node.opacity)
                }
            }
        }
        self.room += count;
        self.fuel > 0
    }
}

#[cfg(test)]
#[path = "../../tests/original/raster_limits.rs"]
pub(super) mod original_limits;
