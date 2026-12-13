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
    display: bool,
}
fn prop<'a>(e: &'a E<'a>, pr: &str, key: &str, default: &str) -> String {
    let text = e.child(pr).map(|n| n.get(key));
    text.as_deref()
        .unwrap_or(default)
        .chars()
        .take(12)
        .collect()
}
// Most mathematical faces are regular-only. Their italic variables
// and bold digits are encoded in the Mathematical Alphanumeric Symbols.
fn alphabet(c: char, bold: bool, italic: bool) -> Option<char> {
    if c == '-' {
        return Some('−');
    }
    if bold && c.is_ascii_digit() {
        return char::from_u32(0x1d7ce + c as u32 - '0' as u32);
    }
    let (latin, greek) = match (bold, italic) {
        (true, false) => (0x1d400, 0x1d6a8),
        (false, true) => (0x1d434, 0x1d6e2),
        (true, true) => (0x1d468, 0x1d71c),
        _ => return None,
    };
    match c {
        'h' if !bold => Some('ℎ'),
        'A'..='Z' => char::from_u32(latin + c as u32 - 'A' as u32),
        'a'..='z' => char::from_u32(latin + 26 + c as u32 - 'a' as u32),
        'Α'..='Ω' => char::from_u32(greek + c as u32 - 'Α' as u32),
        'α'..='ω' => char::from_u32(greek + 26 + c as u32 - 'α' as u32),
        _ => None,
    }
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
        let auto = !n
            .and_then(|c| c.child("rPr"))
            .is_some_and(|p| p.child("sty").is_some() || p.child("nor").is_some());
        let bold = fmt.style.bold;
        let italic = fmt.style.italic;
        fmt.style.bold = false;
        fmt.style.italic = false;
        let font = self.sheet.font(fmt);
        let text = s
            .chars()
            .take(self.left.min(8192))
            .map(|c| {
                let variable = c.is_ascii_alphabetic() || matches!(c, 'α'..='ω');
                alphabet(c, bold, italic || auto && variable)
                    .filter(|&ch| font.face.glyph(ch).is_some())
                    .unwrap_or(c)
            })
            .collect::<String>();
        self.left = self.left.saturating_sub(text.len());
        let glyphs = font.shape(&text);
        let width = glyphs.iter().map(|g| g.advance).sum();
        let ink = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .filter_map(|ch| font.face.vertical_bounds(font.face.glyph(ch)?))
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)));
        let (top, bottom) = ink.unwrap_or((-font.face.metrics.ascent, -font.face.metrics.descent));
        let above = (-top * em).max(0.);
        let below = (bottom * em).max(0.);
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
                let display = self.display && depth <= 2;
                let size = if display || kind == "lin" { em } else { script };
                let top = child(self, "num", size);
                let bottom = child(self, "den", size);
                if kind == "lin" || kind == "skw" {
                    out.append(top);
                    out.append(self.text("/", em, None));
                    out.append(bottom)
                } else {
                    let bar = kind != "noBar";
                    let width =
                        top.width.max(bottom.width) + em * if bar { 0.2 + 1. / 6. } else { 0.2 };
                    let x = (width - top.width) * 0.5;
                    let mut up = if display { 0.677 } else { 0.394 } * em;
                    let mut down = if display { 0.686 } else { 0.345 } * em;
                    let clearance = if display { 3.5 * t } else { 2.0 * t };
                    if bar {
                        up = (top.below + axis + clearance).max(up);
                        down = (bottom.above - axis + clearance).max(down);
                    } else {
                        let missing =
                            (top.below + bottom.above + if display { 7. * t } else { 3. * t }
                                - up
                                - down)
                                .max(0.)
                                * 0.5;
                        up += missing;
                        down += missing;
                    }
                    out.add(top, x, -up);
                    let x = (width - bottom.width) * 0.5;
                    out.add(bottom, x, down);
                    if kind != "noBar" {
                        out.line(
                            Rect::new(em * 0.1, -axis - t / 2., width - em * 0.2, t),
                            color,
                        )
                    }
                    out.width = width
                }
            }
            "rad" => {
                let body = child(self, "e", em);
                let index = child(self, "deg", script * 0.8);
                let dx = (index.width - 0.3 * em).max(0.);
                let top = -body.above.max(0.45 * em) - 4. * t;
                let bottom = (body.below + t).max(2. * t);
                let height = bottom - top;
                let lead = dx + (0.48 * em + height / 9.).clamp(0.55 * em, 0.95 * em) + em / 16.;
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
                out.above = -top;
                out.below = bottom;
                let degree_y = bottom - height * 0.55 - index.below;
                out.add(index, 0., degree_y);
                out.add(body, lead, 0.);
                out.width += 0.1 * em
            }
            "sSup" | "sSub" | "sSubSup" | "sPre" => {
                let base = child(self, "e", em);
                let sub = child(self, "sub", script);
                let sup = child(self, "sup", script);
                let mut up = (base.above - 0.386 * em)
                    .max(
                        if self.display && depth <= 2 {
                            0.413
                        } else {
                            0.363
                        } * em,
                    )
                    .max(sup.below + 0.1125 * em);
                let mut down = (base.below + 0.05 * em)
                    .max(if sup.body.is_empty() { 0.15 } else { 0.247 } * em)
                    .max(sub.above - 0.36 * em);
                if sup.body.is_empty() {
                    up = 0.;
                }
                if sub.body.is_empty() {
                    down = 0.;
                }
                if up > 0. && down > 0. {
                    let missing = (4. * t + sup.below + sub.above - up - down).max(0.);
                    let raise = (0.36 * em - up + sup.below).clamp(0., missing);
                    up += raise;
                    down += missing - raise;
                }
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
                let integral = symbol.starts_with(['∫', '∬', '∭', '∮', '∯', '∰']);
                let scale = match (self.display, integral) {
                    (true, true) => 1.85,
                    (true, false) => 1.55,
                    (false, true) => 1.25,
                    _ => 1.15,
                };
                let base = self.text(&symbol, (em * scale * 2.).round() / 2., None);
                let delta = (base.above - base.below) * 0.5 - axis;
                let base = base.shift(delta);
                let gap = (em * 0.12).max(t * 2.5);
                let hi = child(self, "sup", script);
                let lo = child(self, "sub", script);
                let limits = prop(e, "naryPr", "limLoc", "undOvr") == "undOvr";
                let width = if limits {
                    base.width.max(hi.width).max(lo.width)
                } else {
                    base.width
                };
                let top = if limits {
                    -base.above - gap - hi.below
                } else {
                    -base.above * 0.75
                };
                let bottom = if limits {
                    base.below + gap + lo.above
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
                let half = if e.child("dPr").and_then(|p| p.flag("grow")) == Some(false) {
                    0.55 * em
                } else {
                    ((inner.above - axis).max(inner.below + axis) + em * 0.06).max(0.55 * em)
                };
                let mut delimiter = |s: &str| {
                    let mut part = self.text(s, em, None);
                    let factor = (2. * half / part.height().max(1.)).clamp(0.5, 32.);
                    for item in &mut part.body {
                        item.m = Matrix::scale(1., factor) * item.m;
                    }
                    part.above *= factor;
                    part.below *= factor;
                    let delta = (part.above - part.below) * 0.5 - axis;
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
                    let a = row.iter().map(|c| c.above).fold(em * 0.70, f32::max);
                    let d = row.iter().map(|c| c.below).fold(em * 0.25, f32::max);
                    let mut x = 0.;
                    y += a;
                    for (i, cell) in row.into_iter().enumerate() {
                        let pos = x + (widths[i] - cell.width) * 0.5;
                        out.add(cell, pos, y);
                        x += widths[i] + 0.8 * em
                    }
                    out.below = out.below.max(y + d);
                    y += d + em * if e.name == "m" { 0.25 } else { 0.35 }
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
    base.family = sheet.math_family.clone();
    let mut cx = Composer {
        sheet,
        left: 16384,
        display: e.name == "oMathPara",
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
