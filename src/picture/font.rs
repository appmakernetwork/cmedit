//! Picture labels and graphical text share the document font decoder.
//! Keep a prepared size within one label or row rasterisation.
use super::{Point, paint::Canvas};
use crate::vector::{
    Contour, Matrix,
    font::{self, Face, hint::Size},
};
use std::{cell::RefCell, sync::Arc};
type Edge = (Point, Point);
#[derive(Clone, Copy)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
}
pub(crate) struct Font {
    face: Arc<Face>,
    size: RefCell<Option<(u32, Option<Size>)>>,
}

/// The line decoration positions and the glyph origin share a baseline.
#[derive(Clone, Copy)]
pub(crate) struct CellMetrics {
    size: f32,
    base: f32,
    pub underline: usize,
    pub strike: usize,
    pub stroke: usize,
}

impl CellMetrics {
    #[cfg(test)]
    pub(crate) fn ppem_baseline(&self) -> (f32, f32) {
        (self.size, self.base)
    }
    pub(crate) fn new(face: &Face, w: usize, h: usize, mono: bool) -> Self {
        let asc = face.metrics.ascent.max(0.5);
        let desc = (-face.metrics.descent).max(0.);
        let size = if mono {
            let step = face
                .glyph('M')
                .map(|g| face.advance(g))
                .filter(|&a| a > 0.1)
                .unwrap_or(0.6);
            (h as f32 / (asc + desc).max(1.))
                .min(w as f32 / step)
                .floor()
                .max(1.)
        } else {
            (h as f32 * 0.8).round().min(2. * w as f32).max(1.)
        };
        let base = ((h as f32 + (asc - desc) * size) * 0.5)
            .round_ties_even()
            .clamp(0., h.saturating_sub(1) as f32);
        let stroke = (h as f32 / 14.).round_ties_even().clamp(1., 2.) as usize;
        let last = h.saturating_sub(stroke);
        let underline =
            (base as usize + (desc * size * 0.45).round_ties_even().max(1.) as usize).min(last);
        let strike = (base as usize)
            .saturating_sub((asc * size * 0.36).round_ties_even() as usize)
            .min(last);
        Self {
            size,
            base,
            underline,
            strike,
            stroke,
        }
    }
}
impl Font {
    pub(crate) fn fine(bold: bool) -> Self {
        let id = font::text::style(false, bold, false);
        Self::new(font::text::embedded(id).clone())
    }
    /// Fit and centre a single kerned run using the actual face metrics.
    pub(crate) fn centered(
        &self,
        canvas: &mut Canvas<'_>,
        rect: crate::dialog::Rect,
        text: &str,
        size: f32,
        color: super::Pixel,
    ) {
        self.aligned(canvas, rect, text, size, color, Align::Center);
    }
    pub(crate) fn aligned(
        &self,
        canvas: &mut Canvas<'_>,
        rect: crate::dialog::Rect,
        text: &str,
        size: f32,
        color: super::Pixel,
        align: Align,
    ) {
        self.positioned(rect, text, size, align, |at, c, size| {
            self.glyph(canvas, at, c, size, false, color)
        })
    }
    pub(crate) fn positioned(
        &self,
        rect: crate::dialog::Rect,
        text: &str,
        size: f32,
        align: Align,
        mut draw: impl FnMut(Point, char, f32),
    ) {
        if text.is_empty() || rect.w == 0 || rect.h == 0 {
            return;
        }
        let mut prev = None;
        let mut em = 0.;
        for c in text.chars() {
            let (kern, advance) = self.advance(prev, c, 1., true);
            em += kern + advance;
            prev = Some(c);
        }
        let size = size.min(rect.w as f32 / em.max(0.01));
        let slack = (rect.w as f32 - em * size).max(0.);
        let mut x = rect.x as f32
            + match align {
                Align::Left => 0.,
                Align::Center => (slack * 0.5).round(),
                Align::Right => slack.round(),
            };
        let m = &self.face.metrics;
        let y = rect.y as f32 + ((rect.h as f32 + (m.ascent + m.descent) * size) * 0.5).round();
        prev = None;
        for c in text.chars() {
            let (kern, advance) = self.advance(prev, c, size, true);
            x += kern;
            draw(Point::new(x, y), c, size);
            x += advance;
            prev = Some(c);
        }
    }

    fn source(mono: bool, sans: bool) -> &'static font::BundledFace {
        #[cfg(test)]
        if let Some(slot) = original_label::slot() {
            return slot;
        }
        font::bundled_face(if sans {
            "sans-serif"
        } else if mono {
            "monospace"
        } else {
            "fine"
        })
    }
    pub(crate) fn request_labels() {
        for (mono, sans) in [(false, false), (true, false), (false, true)] {
            let _ = Self::try_face(mono, sans);
        }
    }
    pub(crate) fn ready(style: super::Style) -> Result<(), &'static str> {
        #[cfg(test)]
        if original_label::face().is_some() {
            return Ok(());
        }
        Self::source(style.mono, style.sans).ready()
    }
    /// The face for a label, and whether bold and italic must still be
    /// synthesised. Fine and Mono have real bold and italic faces. A
    /// double-struck bold steps diagonal edges, which an outline shows.
    pub(crate) fn styled(style: &super::Style) -> Option<(Self, bool, bool)> {
        let regular = Self::try_face(style.mono, style.sans)?;
        #[cfg(test)]
        if original_label::face().is_some() {
            return Some((regular, style.bold, style.italic));
        }
        if style.sans || !(style.bold || style.italic) {
            return Some((regular, style.bold, style.italic));
        }
        let id = font::text::style(style.mono, style.bold, style.italic);
        Some((Self::new(font::text::embedded(id).clone()), false, false))
    }
    pub fn face(mono: bool, sans: bool) -> Self {
        Self::try_face(mono, sans).expect("built-in TrueType font")
    }
    pub(crate) fn try_face(mono: bool, sans: bool) -> Option<Self> {
        #[cfg(test)]
        FACE_REQUESTS.set(FACE_REQUESTS.get() + 1);
        #[cfg(test)]
        if let Some(f) = original_label::face() {
            return Some(Self::new(f));
        }
        Self::source(mono, sans).load().map(Self::new)
    }
    pub fn ascent(&self) -> f32 {
        let a = self.face.metrics.ascent;
        if a > 0.3 && a < 2. { a } else { 0.8 }
    }
    pub fn new(face: Arc<Face>) -> Self {
        Self {
            face,
            size: RefCell::new(None),
        }
    }
    pub(crate) fn id(&self, c: char) -> usize {
        self.face.glyph(c).unwrap_or(0)
    }
    pub fn advance(&self, previous: Option<char>, c: char, size: f32, kern: bool) -> (f32, f32) {
        let id = self.id(c);
        let adj = previous
            .filter(|_| kern)
            .map_or(0., |prev| self.face.kern(self.id(prev), id));
        (adj * size, self.face.advance(id) * size)
    }
    fn outline(&self, id: usize, origin: Point, size: f32, skew: f32, edges: &mut Vec<Edge>) {
        self.contours(id, origin, size, skew, |points| {
            if let Some(&last) = points.last() {
                let mut a = last;
                for &b in points {
                    if a.y != b.y {
                        edges.push((a, b))
                    }
                    a = b
                }
            }
        })
    }
    /// Visit each closed contour in device space, hinted as for the fill.
    fn contours(
        &self,
        id: usize,
        mut origin: Point,
        size: f32,
        skew: f32,
        mut visit: impl FnMut(&[Point]),
    ) {
        let mut prepared = self.size.borrow_mut();
        if prepared.as_ref().is_none_or(|t| t.0 != size.to_bits()) {
            *prepared = Some((
                size.to_bits(),
                Size::new(&self.face, size as f64, size as f64),
            ))
        }
        let hint = prepared
            .as_ref()
            .and_then(|t| t.1.as_ref())
            .filter(|_| skew == 0.);
        if hint.is_some() {
            origin.y = origin.y.round_ties_even()
        }
        let path = hint
            .and_then(|h| h.path(&self.face, id))
            .unwrap_or_else(|| self.face.path(id));
        let m = Matrix(size, 0., -skew * size, size, origin.x, origin.y);
        let Some(contours) = path.contours(0.035 / size.max(0.01)) else {
            return;
        };
        let mut points = vec![];
        for contour in contours {
            points.clear();
            points.extend(contour.points.iter().map(|&p| m.map(p)));
            visit(&points)
        }
    }
    // The fixed grid is also used for editable fields and hotkeys. Place
    // the baseline from the face, and account for hinted overhangs before
    // rasterisation. Cropping a glyph mask first loses the outer strokes.
    pub(crate) fn cell(&self, canvas: &mut Canvas<'_>, c: char, mono: bool) {
        let (w, h) = (canvas.w as f32, canvas.h as f32);
        let CellMetrics { size, base, .. } = CellMetrics::new(&self.face, canvas.w, canvas.h, mono);
        let advance = self.face.advance(self.id(c));
        let mut edges = Vec::new();
        self.outline(
            self.id(c),
            Point::new(((w - advance * size) * 0.5).round_ties_even(), base),
            size,
            0.,
            &mut edges,
        );
        if edges.is_empty() {
            return;
        }
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0f32, 0f32);
        for &(a, b) in &edges {
            left = left.min(a.x).min(b.x);
            top = top.min(a.y).min(b.y);
            right = right.max(a.x).max(b.x);
            bottom = bottom.max(a.y).max(b.y);
        }
        let fit = |lo: f32, hi: f32, limit: f32| {
            let scale = (limit / (hi - lo).max(0.01)).min(1.);
            let offset = (-lo * scale).max(0.).min(limit - hi * scale);
            (scale, offset)
        };
        if left < 0. || top < 0. || right > w || bottom > h {
            let (sx, dx) = fit(left, right, w);
            let (sy, dy) = fit(top, bottom, h);
            for (a, b) in &mut edges {
                for p in [a, b] {
                    p.x = p.x * sx + dx;
                    p.y = p.y * sy + dy;
                }
            }
        }
        Self::fill(canvas, &edges, [255; 4]);
    }

    pub fn glyph(
        &self,
        canvas: &mut Canvas<'_>,
        at: Point,
        c: char,
        size: f32,
        italic: bool,
        color: [u8; 4],
    ) {
        #[cfg(test)]
        original_label::capture(c, at, color);
        if c.is_whitespace() {
            return;
        }
        let mut edges = vec![];
        self.outline(
            self.id(c),
            at,
            size,
            if italic { 0.18 } else { 0. },
            &mut edges,
        );
        Self::fill(canvas, &edges, color);
    }

    /// Add the outline of `c` as drawn by `glyph` to `out`.
    pub(crate) fn glyph_contours(
        &self,
        at: Point,
        c: char,
        size: f32,
        italic: bool,
        out: &mut Vec<Contour>,
    ) {
        if c.is_whitespace() {
            return;
        }
        let skew = if italic { 0.18 } else { 0. };
        self.contours(self.id(c), at, size, skew, |points| {
            out.push(Contour {
                points: simplify(points, 0.2),
                closed: true,
            })
        })
    }

    /// Fill edges with the nonzero rule. Overlapping polygons, as from a
    /// stroke expansion, are painted once.
    pub(crate) fn fill(canvas: &mut Canvas<'_>, edges: &[Edge], color: super::Pixel) {
        if edges.is_empty() {
            return;
        }
        let mut crossings = Vec::new();
        let clip = canvas.clip();
        let top = edges
            .iter()
            .map(|e| e.0.y.floor() as i32)
            .min()
            .unwrap()
            .max(clip.y as i32);
        let bottom = edges
            .iter()
            .map(|e| e.0.y.ceil() as i32)
            .max()
            .unwrap()
            .min(canvas.h.min(clip.y + clip.h) as i32);
        if top >= bottom {
            return;
        }
        let left = edges
            .iter()
            .map(|e| e.0.x.floor() as i32)
            .min()
            .unwrap()
            .max(clip.x as i32);
        let right = edges
            .iter()
            .map(|e| e.0.x.ceil() as i32)
            .max()
            .unwrap()
            .min(canvas.w.min(clip.x + clip.w) as i32);
        if left >= right {
            return;
        }
        // List each edge under the rows it crosses, in input order, so a
        // stroke expansion with many edges costs only what each row meets.
        let rows = (bottom - top) as usize;
        let span = |&(a, b): &Edge| {
            let (lo, hi) = (a.y.min(b.y), a.y.max(b.y));
            let first = (lo.floor() as i32).clamp(top, bottom);
            (first, (hi.ceil() as i32).clamp(first, bottom))
        };
        let mut start = vec![0usize; rows + 1];
        for e in edges {
            let (first, end) = span(e);
            for count in &mut start[(first - top) as usize..(end - top) as usize] {
                *count += 1
            }
        }
        let mut sum = 0;
        for count in &mut start {
            (*count, sum) = (sum, sum + *count);
        }
        let mut row = vec![0u32; sum];
        let mut next = start.clone();
        for (i, e) in edges.iter().enumerate() {
            let (first, end) = span(e);
            for r in (first - top) as usize..(end - top) as usize {
                row[next[r]] = i as u32;
                next[r] += 1;
            }
        }
        let mut coverage = vec![0.; (right - left) as usize];
        for y in top..bottom {
            coverage.fill(0.);
            let r = (y - top) as usize;
            let near = &row[start[r]..start[r + 1]];
            for step in 0..4 {
                let yy = y as f32 + (step as f32 + 0.5) * 0.25;
                crossings.clear();
                for &(a, b) in near.iter().map(|&i| &edges[i as usize]) {
                    if (a.y <= yy) != (b.y <= yy) {
                        crossings.push((
                            a.x + (yy - a.y) * (b.x - a.x) / (b.y - a.y),
                            if a.y < b.y { 1 } else { -1 },
                        ))
                    }
                }
                crossings.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
                let (mut winding, mut start) = (0, 0f32);
                for &(x, d) in &crossings {
                    if winding == 0 {
                        start = x
                    }
                    winding += d;
                    if winding == 0 {
                        for j in (start.floor() as i32).max(left)..(x.ceil() as i32).min(right) {
                            coverage[(j - left) as usize] +=
                                ((j as f32 + 1.).min(x) - (j as f32).max(start)) * 0.25
                        }
                    }
                }
            }
            for (i, &v) in coverage.iter().enumerate() {
                if v > 0. {
                    canvas.dot(left + i as i32, y, color, v)
                }
            }
        }
    }
}

/// Douglas-Peucker on a closed contour. Each dropped point lies within
/// `tolerance` of the chord that replaces it.
fn simplify(points: &[Point], tolerance: f32) -> Vec<Point> {
    let n = points.len();
    if n < 4 {
        return points.to_vec();
    }
    // Split the ring at its first point and the point farthest from it.
    let far = (1..n)
        .max_by(|&i, &j| {
            let d = |k: usize| points[k].distance(points[0]);
            d(i).total_cmp(&d(j))
        })
        .unwrap_or(n / 2);
    let mut keep = vec![false; n + 1];
    keep[0] = true;
    keep[far] = true;
    keep[n] = true;
    let at = |i: usize| points[i % n];
    let mut stack = vec![(0, far), (far, n)];
    while let Some((a, b)) = stack.pop() {
        let (mut best, mut index) = (tolerance, None);
        for i in a + 1..b {
            let d = at(i).segment(at(a), at(b));
            if d > best {
                (best, index) = (d, Some(i))
            }
        }
        if let Some(i) = index {
            keep[i] = true;
            stack.extend([(a, i), (i, b)])
        }
    }
    (0..n).filter(|&i| keep[i]).map(|i| points[i]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_fonts_have_valid_contours_and_metrics() {
        for (mono, sans) in [(true, false), (false, false), (false, true)] {
            let f = Font::face(mono, sans);
            let mut seen = std::collections::HashSet::new();
            let mut edges = vec![];
            for c in ('\0'..='\u{ffff}').chain(['🦀']) {
                let id = f.id(c);
                if !seen.insert(id) {
                    continue;
                }
                edges.clear();
                let (offset, w) = f.advance(Some('A'), c, 18., true);
                assert!(w.is_finite() && offset.is_finite());
                f.outline(id, Point::default(), 18., 0.12, &mut edges);
                assert!(edges.iter().all(|(a, b)| a.distance(*b).is_finite()));
            }
            assert!(seen.len() > 150);
            assert_ne!(f.id('A'), f.id('B'));
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static FACE_REQUESTS:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
}

#[cfg(test)]
#[path = "../../tests/original/label.rs"]
pub(crate) mod original_label;
