//! Selection geometry before the page and any enclosing Form matrices.
//! Retain the pen rather than transforming a bounding rectangle at each
//! nesting level. A shear must not eat the space between adjacent words.
use super::*;
use crate::{formats::Emphasis, vector::selection::ligature, width::combining};

#[derive(Clone)]
pub(in crate::formats::pdf) struct Span {
    pen: Matrix,
    advance: f32,
    size: f32,
    rise: f32,
    text: Arc<str>,
    style: Emphasis,
}
impl Span {
    pub(super) fn horizontal(
        pen: Matrix,
        gs: &State,
        advance: f32,
        text: Arc<str>,
        style: Emphasis,
    ) -> Self {
        Self {
            pen,
            advance: advance * gs.horiz,
            size: gs.size,
            rise: gs.rise,
            text,
            style,
        }
    }
    pub(super) fn vertical(device: Matrix, text: Arc<str>, style: Emphasis) -> Self {
        // W2 offsets have already located the em square. Turn the pen
        // downwards, retaining the same square for an upright CID glyph.
        Self {
            pen: device * Matrix(0., -1., 1., 0., 0., 0.8),
            advance: 1.,
            size: 1.,
            rise: 0.2,
            text,
            style,
        }
    }
    pub(super) fn space(&self) -> bool {
        &*self.text == " "
    }
    pub(in crate::formats::pdf) fn at(mut self, m: Matrix) -> Self {
        self.pen = m * self.pen;
        self
    }
    #[inline]
    pub(super) fn append(self, out: &mut Vec<Self>, letters: &mut usize) {
        // Common case retains the decoder's allocation. A code mapping to
        // several characters shares its actual advance evenly, including
        // tracking and word spacing. Nonspacing marks stay with their base.
        if let [c] = self.text.as_bytes()
            && (32..127).contains(c)
        {
            out.push(self);
            return;
        }
        self.expand(out, letters);
    }
    fn expand(mut self, out: &mut Vec<Self>, letters: &mut usize) {
        if self
            .text
            .chars()
            .any(|c| c < ' ' || c == '\x7f' || ligature(c).is_some())
        {
            let mut decoded = String::new();
            for c in self.text.chars() {
                if let Some(letters) = ligature(c) {
                    decoded.push_str(letters)
                } else if c == '\t' {
                    decoded.push(' ')
                } else if c >= ' ' && c != '\x7f' {
                    decoded.push(c)
                }
            }
            if decoded.is_empty() {
                return;
            }
            self.text = decoded.into();
        }
        // The input code has already cost one unit. Charge extra
        // scalars before splitting, including combining marks. Stop at
        // a code boundary so a clipped mapping cannot strand a mark.
        let extra = self.text.chars().count().saturating_sub(1);
        if extra > *letters {
            *letters = 0;
            return;
        }
        *letters -= extra;
        let cuts = self
            .text
            .char_indices()
            .skip(1)
            .filter(|&(_, c)| !combining(c) && !matches!(c, '\u{fe00}'..='\u{fe0f}'))
            .map(|(i, _)| i);
        let n = 1 + cuts.clone().count();
        if n == 1 {
            out.push(self);
            return;
        }
        let step = self.advance / n as f32;
        let mut start = 0;
        for (i, end) in cuts.chain([self.text.len()]).enumerate() {
            out.push(Self {
                pen: self.pen * Matrix::translate(i as f32 * step, 0.),
                text: PageGlyph::label(&self.text[start..end]),
                advance: step,
                ..self
            });
            start = end;
        }
    }
    pub(in crate::formats::pdf) fn finish(self, page: Matrix) -> Option<PageGlyph> {
        let m = page * self.pen;
        let along = Point::new(m.0, m.1);
        let up = Point::new(m.2, m.3);
        if !m.valid() || along.length() == 0. {
            return None;
        }
        // Measure along the baseline from pen to pen, across it using
        // the full ink band. Text rise moves the band, never the line.
        let start = Point::new(m.4, m.5);
        let delta = along * self.advance;
        let low = up * (self.rise - 0.2 * self.size);
        let high = up * (self.rise + 0.8 * self.size);
        let mut bounds = Rect::new(
            start.x + delta.x.min(0.),
            start.y + delta.y.min(0.),
            delta.x.abs(),
            delta.y.abs(),
        );
        let baseline = if along.x.abs() >= along.y.abs() {
            bounds.y += low.y.min(high.y);
            bounds.h += (high.y - low.y).abs();
            start.y
        } else {
            bounds.x += low.x.min(high.x);
            bounds.w += (high.x - low.x).abs();
            start.x
        };
        let size = (self.size * up.length()).max(0.01);
        if ![bounds.x, bounds.y, bounds.right(), bounds.bottom(), size]
            .into_iter()
            .all(f32::is_finite)
        {
            return None;
        }
        Some(PageGlyph {
            bounds,
            axis: along.unit() * size,
            baseline,
            text: self.text,
            style: self.style,
        })
    }
}
