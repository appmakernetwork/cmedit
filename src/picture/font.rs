//! Picture labels and graphical text share the document font decoder.
//! Keep a prepared size within one label or row rasterisation.
use super::{Point, paint::Canvas};
use crate::vector::{
    Matrix,
    font::{self, Face, hint::Size},
};
use std::{cell::RefCell, sync::Arc};
type Edge = (Point, Point);
pub(crate) struct Font {
    face: Arc<Face>,
    size: RefCell<Option<(u32, Option<Size>)>>,
}
impl Font {
    pub fn face(mono: bool, sans: bool) -> Self {
        let family = if sans {
            "sans-serif"
        } else if mono {
            "monospace"
        } else {
            "fine"
        };
        Self::new(font::bundled(family))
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
    fn outline(&self, id: usize, mut origin: Point, size: f32, skew: f32, edges: &mut Vec<Edge>) {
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
        for contour in contours {
            if let Some(&last) = contour.points.last() {
                let mut a = m.map(last);
                for p in contour.points {
                    let b = m.map(p);
                    if a.y != b.y {
                        edges.push((a, b))
                    }
                    a = b
                }
            }
        }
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
        if edges.is_empty() {
            return;
        }
        let mut crossings = Vec::new();
        let top = edges
            .iter()
            .map(|e| e.0.y.floor() as i32)
            .min()
            .unwrap()
            .max(0);
        let bottom = edges
            .iter()
            .map(|e| e.0.y.ceil() as i32)
            .max()
            .unwrap()
            .min(canvas.h as i32);
        if top >= bottom {
            return;
        }
        let left = edges
            .iter()
            .map(|e| e.0.x.floor() as i32)
            .min()
            .unwrap()
            .max(0);
        let right = edges
            .iter()
            .map(|e| e.0.x.ceil() as i32)
            .max()
            .unwrap()
            .min(canvas.w as i32);
        if left >= right {
            return;
        }
        let mut coverage = vec![0.; (right - left) as usize];
        for y in top..bottom {
            coverage.fill(0.);
            for step in 0..4 {
                let yy = y as f32 + (step as f32 + 0.5) * 0.25;
                crossings.clear();
                for &(a, b) in &edges {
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
