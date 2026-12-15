//! Scalable equation marks. Construct tall delimiters and roots from
//! their content's measured ink so the strokes stay at the surrounding
//! text's weight instead of stretching a single glyph vertically.
use super::*;

impl MathBox {
    pub(super) fn path(&mut self, node: Node) {
        let object = Object {
            w: self.width,
            h: self.height(),
            descent: self.below,
            float: None,
            rotate: 0.,
            boxes: vec![],
            labels: vec![],
            graphic: Graphic::Shape(vec![node]),
        };
        self.body
            .push(Item::new(0., 0., Op::Object(Arc::new(object))));
    }

    pub(super) fn radical(
        body: Self,
        degree: Self,
        style: Style,
        em: f32,
        x_height: f32,
        t: f32,
        color: Pixel,
    ) -> Self {
        let clearance = (3. * t).max(portion(x_height, 1, if style.display() { 3 } else { 4 }));
        let top = -body.above.max(x_height) - clearance - t;
        let bottom = (body.below + t).max(2. * t);
        let h = (bottom - top).max(4. * t);
        let hook = (portion(em, 48, 100) + portion(h, 1, 9))
            .clamp(portion(em, 55, 100), portion(em, 95, 100));
        let degree_right = portion(hook, 42, 100) - portion(em, 1, 14);
        let dx = (degree.width - degree_right).max(0.);
        let end = dx + hook;
        let lead = end + portion(em, 1, 16);
        let right = lead + body.width + portion(em, 1, 10);
        let mid = top + 0.54 * h;
        let tick = dx + 0.18 * hook;
        let vertex = dx + 0.46 * hook;
        let shape = Path::polygon(
            &[
                Point::new(dx, mid + 0.04 * h),
                Point::new(tick, mid - 0.06 * h),
                Point::new(vertex + 0.15 * t, bottom - 1.4 * t),
                Point::new(end - 0.35 * t, top),
                Point::new(right, top),
                Point::new(right, top + t),
                Point::new(end + 0.35 * t, top + t),
                Point::new(vertex + 0.25 * t, bottom),
                Point::new(vertex - 1.045 * t, bottom),
                Point::new(tick - 1.045 * t, mid - 0.02 * h),
                Point::new(dx + 0.25 * t, mid + 0.08 * h),
            ],
            true,
        );
        let mut out = Self {
            above: -top,
            below: bottom,
            width: right + portion(em, 1, 16),
            ..Self::default()
        };
        if degree.width > 0. {
            let x = dx + degree_right - degree.width;
            let y = bottom - portion(h, 55, 100) - degree.below;
            out.add(degree, x, y);
        }
        out.path(Node::fill(shape, color));
        out.add(body, lead, 0.);
        out
    }

    fn fence(c: char, em: f32, above: f32, below: f32, color: Pixel) -> Option<Self> {
        let h = (above + below).max(1.);
        let t = (0.052 * em + 0.008 * h).min(0.085 * em).max(0.45);
        let width = quant(match c {
            '[' | ']' | '⌈' | '⌉' | '⌊' | '⌋' => {
                (0.26 * em + 0.02 * h).clamp(0.28 * em, 0.46 * em)
            }
            '(' | ')' => (0.22 * em + 0.055 * h).clamp(0.30 * em, 0.58 * em),
            '{' | '}' => (0.34 * em + 0.04 * h).clamp(0.38 * em, 0.64 * em),
            '⟨' | '⟩' | '〈' | '〉' => (0.28 * em + 0.05 * h).clamp(0.34 * em, 0.62 * em),
            '|' => (0.26 * em).max(3. * t),
            '‖' => (0.42 * em).max(2. * t + 0.26 * em),
            _ => return None,
        });
        let mut out = Self {
            width,
            above,
            below,
            single: true,
            ..Self::default()
        };
        let y = -above;
        let mid = (below - above) / 2.;
        let mirror = "]⌉⌋)}⟩〉".contains(c);
        let p = |x: f32, y| Point::new(if mirror { width - x } else { x }, y);
        let mut path = Path::default();
        match c {
            '[' | ']' | '⌈' | '⌉' | '⌊' | '⌋' => {
                let x = 0.22 * width;
                let w = 1.15 * t;
                let start = if mirror { width - x - w } else { x };
                let cap = if mirror { 0.12 * width } else { x };
                out.line(Rect::new(start, y, w, h), color);
                if !matches!(c, '⌊' | '⌋') {
                    out.line(Rect::new(cap, y, 0.66 * width, t), color);
                }
                if !matches!(c, '⌈' | '⌉') {
                    out.line(Rect::new(cap, below - t, 0.66 * width, t), color);
                }
            }
            '(' | ')' => {
                let (l, r) = (width * 0.14, width * 0.86);
                let thick = (width * 0.38).min(t * 1.45);
                let tip = 0.35 * t;
                path.mov(p(r, y));
                path.cubic(p(l, y + h * 0.2), p(l, below - h * 0.2), p(r, below));
                path.line(p(r + tip, below - t * 0.15));
                path.cubic(
                    p(l + thick, below - h * 0.2),
                    p(l + thick, y + h * 0.2),
                    p(r + tip, y + t * 0.15),
                );
                path.close();
                out.path(Node::fill(path, color));
            }
            '{' | '}' => {
                let q = (0.22 * h).min(0.45 * em);
                let (l, m, r) = (0.12 * width, 0.48 * width, 0.88 * width);
                let (a, b) = (y + 0.5 * t, below - 0.5 * t);
                path.mov(p(r, a));
                path.cubic(p(m, a), p(m, a + 0.35 * q), p(m, a + q));
                path.line(p(m, mid - q));
                path.cubic(p(m, mid - 0.35 * q), p(m, mid), p(l, mid));
                path.cubic(p(m, mid), p(m, mid + 0.35 * q), p(m, mid + q));
                path.line(p(m, b - q));
                path.cubic(p(m, b - 0.35 * q), p(m, b), p(r, b));
                out.path(Node::stroke(path, color, t));
            }
            '|' | '‖' => {
                let gap = if c == '‖' { (0.12 * em + t) / 2. } else { 0. };
                let x = (width - t) / 2.;
                out.line(Rect::new(x - gap, y, t, h), color);
                if gap > 0. {
                    out.line(Rect::new(x + gap, y, t, h), color);
                }
            }
            _ => {
                path.mov(p(0.85 * width, y));
                path.line(p(0.15 * width, mid));
                path.line(p(0.85 * width, below));
                out.path(Node::stroke(path, color, t));
            }
        }
        Some(out)
    }
}

impl Composer<'_, '_> {
    pub(super) fn delimiter(
        &mut self,
        symbol: &str,
        em: f32,
        top: f32,
        bottom: f32,
        grow: bool,
    ) -> MathBox {
        let Some(ch) = symbol.chars().next() else {
            return MathBox::default();
        };
        if self.left == 0 {
            return MathBox::default();
        }
        let tall = grow && top + bottom > portion(em, 118, 100) && !matches!(ch, ',' | ';');
        if tall && let Some(mark) = MathBox::fence(ch, em, top, bottom, self.base.color) {
            self.left -= 1;
            return mark;
        }
        let mut part = self.text(ch.encode_utf8(&mut [0; 4]), em, None);
        if !tall {
            return part;
        }
        let scale = ((top + bottom) / part.height().max(1.)).clamp(0.5, 32.);
        for item in &mut part.body {
            item.m = Matrix::scale(1., scale) * item.m;
        }
        let dy = part.above * scale - top;
        part.above *= scale;
        part.below *= scale;
        part.shift(dy)
    }
}
