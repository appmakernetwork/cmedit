//! Superscripts, subscripts and limits share a baseline and a minimum
//! clearance. Single symbols use the font's x-height, taller expressions
//! must also clear the actual ink of their base.
use super::{Class, MathBox, Style, portion, quant};

pub(super) struct Scripts {
    pub style: Style,
    pub em: f32,
    pub x_height: f32,
    pub rule: f32,
}

impl Scripts {
    fn shifts(&self, base: &MathBox, sub: &MathBox, sup: &MathBox, operator: bool) -> (f32, f32) {
        let em = self.em;
        let upper = sup.height() > 0.;
        let lower = sub.height() > 0.;
        let (u, v) = if operator {
            (
                base.above - portion(em, 28, 100),
                base.below - portion(em, 12, 100),
            )
        } else if base.single {
            (0., 0.)
        } else {
            (
                base.above - quant(0.386 * em),
                base.below + quant(0.05 * em),
            )
        };
        let mut up = if upper {
            u.max(self.style.superscript(em))
                .max(sup.below + portion(self.x_height, 1, 4))
        } else {
            0.
        };
        let mut down = if lower {
            v.max(quant(if upper || operator { 0.247 } else { 0.15 } * em))
                .max(sub.above - portion(self.x_height, 4, 5))
        } else {
            0.
        };
        if upper && lower {
            let gap = up - sup.below + down - sub.above;
            if gap < 4. * self.rule {
                let missing = 4. * self.rule - gap;
                if operator {
                    let delta = -portion(-missing, 1, 2);
                    up += delta;
                    down += delta;
                } else {
                    let raise = (portion(self.x_height, 4, 5) - up + sup.below).clamp(0., missing);
                    up += raise;
                    down += missing - raise;
                }
            }
        }
        (up, down)
    }

    pub fn attach(&self, base: MathBox, sub: MathBox, sup: MathBox, before: bool) -> MathBox {
        let (u, v) = self.shifts(&base, &sub, &sup, false);
        let mut out = MathBox {
            first: base.first,
            last: base.last,
            italic_end: before && base.italic_end,
            ..MathBox::default()
        };
        let x = base.width;
        if before {
            let w = sub.width.max(sup.width);
            let top = w - sup.width;
            let bottom = w - sub.width;
            out.add(sup, top, -u);
            out.add(sub, bottom, v);
            out.add(
                base,
                if w > 0. {
                    w + portion(self.em, 1, 18)
                } else {
                    0.
                },
                0.,
            );
        } else {
            let italic = if base.italic_end {
                portion(self.em, 1, 16)
            } else {
                0.
            };
            out.add(base, 0., 0.);
            if sup.height() > 0. {
                out.add(sup, x + italic, -u);
            }
            if sub.height() > 0. {
                out.add(sub, x, v);
            }
            out.width += portion(self.em, 1, 24);
        }
        out
    }

    pub fn limits(
        &self,
        op: MathBox,
        sub: MathBox,
        sup: MathBox,
        stacked: bool,
        integral: bool,
    ) -> MathBox {
        let mut out = MathBox::default().atom(Class::Operator);
        if stacked {
            let gap = portion(self.em, 12, 100).max(portion(self.rule, 5, 2));
            let w = op.width.max(sup.width).max(sub.width);
            let x = portion(w - op.width, 1, 2);
            let top = op.above + gap + sup.below;
            let bottom = op.below + gap + sub.above;
            out.add(op, x, 0.);
            if sup.height() > 0. {
                let left = portion(w - sup.width, 1, 2);
                out.add(sup, left, -top);
            }
            if sub.height() > 0. {
                let left = portion(w - sub.width, 1, 2);
                out.add(sub, left, bottom);
            }
        } else {
            let (u, v) = self.shifts(&op, &sub, &sup, true);
            let x = op.width;
            out.add(op, 0., 0.);
            if sup.height() > 0. {
                out.add(
                    sup,
                    x + portion(self.em, 1, if integral { 10 } else { 20 }),
                    -u,
                );
            }
            if sub.height() > 0. {
                out.add(sub, x + portion(self.em, 1, 24), v);
            }
        }
        out
    }
}
