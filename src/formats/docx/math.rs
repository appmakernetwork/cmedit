//! Office Math composition in local baseline coordinates. Keep fractions,
//! radicals, scripts, delimiters and arrays as boxes until placement.
use super::{
    lines::{Item, Op},
    model::*,
    node::Element as E,
    style::Sheet,
    *,
};
use crate::vector::{Matrix, Node, Path, Pixel, Point, Rect};

#[derive(Default)]
struct MathBox {
    width: f32,
    above: f32,
    below: f32,
    body: Vec<Item>,
}
impl MathBox {
    fn add(&mut self, other: Self, x: f32, y: f32) {
        self.width = self.width.max(other.width + x);
        self.above = self.above.max(other.above - y);
        self.below = self.below.max(other.below + y);
        let shift = Matrix::translate(x, y);
        self.body.extend(other.body.iter().map(|it| it.at(shift)))
    }
    fn append(&mut self, other: Self) {
        self.add(other, self.width, 0.)
    }
    fn shift(mut self, dy: f32) -> Self {
        let m = Matrix::translate(0., dy);
        for item in &mut self.body {
            item.m = m * item.m
        }
        self.above = (self.above - dy).max(0.);
        self.below = (self.below + dy).max(0.);
        self
    }
    fn line(&mut self, r: Rect, color: Pixel) {
        self.body.push(Item::fill(r, color));
        self.above = self.above.max(-r.y);
        self.below = self.below.max(r.bottom());
        self.width = self.width.max(r.right())
    }
    fn height(&self) -> f32 {
        self.above + self.below
    }
}
struct Composer<'a, 'b> {
    sheet: &'a mut Sheet<'b>,
    left: usize,
    base: Format,
}
fn prop<'a>(e: &'a E<'a>, pr: &str, key: &str, default: &str) -> String {
    let text = e.child(pr).map(|n| n.get(key));
    text.as_deref()
        .unwrap_or(default)
        .chars()
        .take(12)
        .collect()
}
impl Composer<'_, '_> {
    fn text(&mut self, s: &str, em: f32, n: Option<&E<'_>>) -> MathBox {
        if self.left == 0 || s.is_empty() {
            return MathBox::default();
        }
        let mut fmt = self.base.clone();
        if let Some(pr) = n.and_then(|c| c.child("rPr")) {
            self.sheet.theme.character(&mut fmt, pr);
            if let Some(style) = pr.child("sty") {
                fmt.style.italic = matches!(style.val().as_ref(), "i" | "bi");
                fmt.style.bold = matches!(style.val().as_ref(), "b" | "bi")
            }
        }
        fmt.size = em;
        fmt.script = 0;
        fmt.shift = 0.;
        if s.len() == 1 && s.chars().next().is_some_and(char::is_alphabetic) {
            fmt.style.italic = true
        }
        let font = self.sheet.font(fmt);
        let text = s.chars().take(self.left.min(8192)).collect::<String>();
        self.left = self.left.saturating_sub(text.len());
        let glyphs = font.shape(&text);
        let width = glyphs.iter().map(|g| g.advance).sum();
        let above = font.face.metrics.ascent * em;
        let below = -font.face.metrics.descent * em;
        MathBox {
            width,
            above,
            below,
            body: vec![Item::new(0., 0., Op::Text(font, glyphs.into(), false))],
        }
    }
    fn run(&mut self, e: &E<'_>, em: f32, depth: usize) -> MathBox {
        if self.left == 0 || depth > 32 {
            return MathBox::default();
        }
        self.left -= 1;
        let t = (0.055 * em).max(0.35);
        let color = self.base.color;
        let script = (em * 1.4).round().max(8.) * 0.5;
        let axis = em * 0.26;
        let child = |cx: &mut Self, name: &str, size: f32| {
            e.child(name)
                .map_or_else(MathBox::default, |c| cx.run(c, size, depth + 1))
        };
        let mut out = MathBox::default();
        match e.name {
            "r" => {
                for c in e.all("t") {
                    out.append(self.text(&c.text, em, Some(e)))
                }
            }
            "t" => return self.text(&e.text, em, None),
            "f" => {
                let kind = prop(e, "fPr", "type", "bar");
                let top = child(self, "num", em);
                let bottom = child(self, "den", em);
                if kind == "lin" || kind == "skw" {
                    out.append(top);
                    out.append(self.text("/", em, None));
                    out.append(bottom)
                } else {
                    let width = top.width.max(bottom.width) + em * 0.18;
                    let x = (width - top.width) * 0.5;
                    let up = (top.below + axis + 3.5 * t).max(0.677 * em);
                    let down = (bottom.above - axis + 3.5 * t).max(0.686 * em);
                    out.add(top, x, -up);
                    let x = (width - bottom.width) * 0.5;
                    out.add(bottom, x, down);
                    if kind != "noBar" {
                        out.line(Rect::new(0., -axis - t / 2., width, t), color)
                    }
                    out.width = width
                }
            }
            "rad" => {
                let body = child(self, "e", em);
                let index = child(self, "deg", script * 0.8);
                let dx = (index.width - 0.3 * em).max(0.);
                let height = body.height() + 3. * t;
                let top = -body.above - t * 1.8;
                let lead = dx + em * 0.74;
                let bottom = body.below;
                let path = Path::polygon(
                    &[
                        Point::new(dx, top + height * 0.54),
                        Point::new(dx + em * 0.16, top + height * 0.44),
                        Point::new(dx + em * 0.35, bottom),
                        Point::new(lead, top),
                        Point::new(lead + body.width + em * 0.1, top),
                    ],
                    false,
                );
                let sign = Object {
                    w: lead,
                    h: height,
                    descent: bottom,
                    float: None,
                    rotate: 0.,
                    boxes: vec![],
                    labels: vec![],
                    graphic: Graphic::Shape(vec![Node::stroke(path, color, t)]),
                };
                out.body.push(Item::new(0., 0., Op::Object(Arc::new(sign))));
                out.above = -top + t;
                out.below = bottom + t;
                out.add(index, 0., top + height * 0.34);
                out.add(body, lead, 0.);
                out.width += 0.1 * em
            }
            "sSup" | "sSub" | "sSubSup" | "sPre" => {
                let base = child(self, "e", em);
                let sub = child(self, "sub", script);
                let sup = child(self, "sup", script);
                let up = (base.above * 0.56).max(0.4 * em) + sup.below * 0.5;
                let down = (base.below + 0.14 * em).max(0.25 * em);
                let pre = e.name == "sPre";
                let x = if pre { 0. } else { base.width + em * 0.03 };
                let dx = if pre {
                    sup.width.max(sub.width) + 0.08 * em
                } else {
                    0.
                };
                out.add(base, dx, 0.);
                out.add(sub, x, down);
                out.add(sup, x, -up);
                out.width += 0.05 * em
            }
            "limLow" | "limUpp" => {
                let base = child(self, "e", em);
                let limit = child(self, "lim", script);
                let w = base.width.max(limit.width);
                let y = if e.name == "limLow" {
                    base.below + limit.above + t
                } else {
                    -base.above - limit.below - t
                };
                let x = (w - limit.width) * 0.5;
                let start = (w - base.width) * 0.5;
                out.add(base, start, 0.);
                out.add(limit, x, y);
            }
            "nary" => {
                let symbol = prop(e, "naryPr", "chr", "∫");
                let base = self.text(&symbol, em * 1.45, None);
                let hi = child(self, "sup", script);
                let lo = child(self, "sub", script);
                let limits = prop(e, "naryPr", "limLoc", "undOvr") == "undOvr";
                let width = if limits {
                    base.width.max(hi.width).max(lo.width)
                } else {
                    base.width
                };
                let top = if limits {
                    -base.above - hi.below
                } else {
                    -base.above * 0.75
                };
                let bottom = if limits {
                    base.below + lo.above
                } else {
                    base.below
                };
                let shift = |w| if limits { (width - w) * 0.5 } else { width };
                let x = shift(hi.width);
                let y = shift(lo.width);
                let z = (width - base.width) * 0.5;
                out.add(base, z, 0.);
                out.add(hi, x, top);
                out.add(lo, y, bottom);
                out.width += em * 0.12;
                out.append(child(self, "e", em))
            }
            "d" => {
                let left = prop(e, "dPr", "begChr", "(");
                let right = prop(e, "dPr", "endChr", ")");
                let sep = prop(e, "dPr", "sepChr", "|");
                let mut inner = MathBox::default();
                for (i, part) in e.all("e").take(64).enumerate() {
                    if i > 0 {
                        inner.append(self.text(&sep, em, None))
                    }
                    inner.append(self.run(part, em, depth + 1))
                }
                let size = inner.height().clamp(em, 6. * em);
                let center = (inner.below - inner.above) * 0.5;
                let mut delimiter = |s: &str| {
                    let part = self.text(s, size, None);
                    let delta = center + (part.above - part.below) * 0.5;
                    part.shift(delta)
                };
                out.append(delimiter(&left));
                out.append(inner);
                out.append(delimiter(&right))
            }
            "m" | "eqArr" => {
                let mut matrix = vec![];
                let mut widths = [0f32; 32];
                for row in e
                    .children
                    .iter()
                    .filter(|c| matches!(c.name, "mr" | "e"))
                    .take(64)
                {
                    let mut cells = vec![];
                    if row.name == "e" {
                        let item = self.run(row, em, depth + 1);
                        widths[0] = widths[0].max(item.width);
                        cells.push(item)
                    } else {
                        for (i, n) in row.all("e").take(32).enumerate() {
                            let cell = self.run(n, em, depth + 1);
                            widths[i] = widths[i].max(cell.width);
                            cells.push(cell)
                        }
                    }
                    matrix.push(cells)
                }
                let mut y = 0.;
                for row in matrix {
                    let a = row.iter().map(|c| c.above).fold(0., f32::max);
                    let d = row.iter().map(|c| c.below).fold(0., f32::max);
                    let mut x = 0.;
                    y += a;
                    for (i, cell) in row.into_iter().enumerate() {
                        let pos = x + (widths[i] - cell.width) * 0.5;
                        out.add(cell, pos, y);
                        x += widths[i] + 0.72 * em
                    }
                    y += d + em * 0.18
                }
                let offset = -out.height() * 0.5 - axis;
                out = out.shift(offset);
            }
            "bar" | "acc" | "groupChr" | "borderBox" => {
                let b = child(self, "e", em);
                let width = b.width;
                let upper = prop(e, "barPr", "pos", "top") != "bot";
                let y = if upper {
                    -b.above - 2. * t
                } else {
                    b.below + 2. * t
                };
                out.add(b, 0., 0.);
                if e.name == "acc" || e.name == "groupChr" {
                    let sign = prop(e, &format!("{}Pr", e.name), "chr", "^");
                    let accent = self.text(&sign, em * 0.85, None);
                    let x = (width - accent.width) * 0.5;
                    out.add(accent, x, y + em * 0.3)
                } else if e.name == "borderBox" {
                    let r = Rect::new(-t, -out.above - t, width + 2. * t, out.height() + 2. * t);
                    let frame = Object {
                        w: r.w,
                        h: r.h,
                        descent: 0.,
                        float: None,
                        rotate: 0.,
                        boxes: vec![],
                        labels: vec![],
                        graphic: Graphic::Shape(vec![Node::stroke(Path::rect(r), color, t)]),
                    };
                    out.body
                        .push(Item::new(0., 0., Op::Object(Arc::new(frame))));
                } else {
                    out.line(Rect::new(0., y, width, t), color)
                }
            }
            "phant"
                if e.child("phantPr")
                    .is_some_and(|c| c.flag("show") == Some(false)) =>
            {
                out = child(self, "e", em);
                out.body.clear()
            }
            _ => {
                for c in &e.children {
                    if c.name.ends_with("Pr") || self.left == 0 {
                        continue;
                    }
                    out.append(self.run(c, em, depth + 1))
                }
            }
        }
        out
    }
}
pub fn equation(e: &E<'_>, sheet: &mut Sheet<'_>, font: &Font, obj: &mut Object) {
    let mut base = font.fmt.clone();
    base.family = "Cambria Math, DejaVu Serif".into();
    let mut cx = Composer {
        sheet,
        left: 16384,
        base,
    };
    let eq = cx.run(e, font.size(), 0);
    obj.w = eq.width.clamp(1., 32000.);
    obj.h = eq.height().clamp(1., 32000.);
    obj.descent = eq.below.min(obj.h);
    let transform = Matrix::translate(0., eq.above);
    obj.boxes = eq.body.iter().map(|it| it.at(transform)).collect();
    obj.graphic = Graphic::Shape(vec![])
}
