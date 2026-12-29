//! Office Math composition in local baseline coordinates. Keep fractions,
//! radicals, scripts, delimiters and arrays as boxes until placement.
use super::{
    lines::{Item, Op, grid, pt, quant},
    model::*,
    node::Element as E,
    style::Sheet,
    *,
};
use crate::vector::{Matrix, Node, Path, Pixel, Point, Rect};
mod arrays;
mod draw;
mod letters;
mod row;
mod scripts;
use row::{Class, Style, pack, portion};
use scripts::Scripts;

pub(super) const MATH_DEPTH: usize = 32;
const MATH_WORK: usize = 16384;
const MAX_RUN: usize = 4096;
const MAX_CHARS: usize = 16384;
const MAX_GLYPHS: usize = 16384;

#[derive(Default)]
struct MathBox {
    width: f32,
    above: f32,
    below: f32,
    body: Vec<Item>,
    first: Class,
    last: Class,
    single: bool,
    italic_end: bool,
    alignment: Option<f32>,
}
impl MathBox {
    fn add(&mut self, other: Self, x: f32, y: f32) {
        if self.alignment.is_none() {
            self.alignment = other.alignment.map(|a| a + x);
        }
        self.width = self.width.max(other.width + x);
        self.above = self.above.max(other.above - y);
        self.below = self.below.max(other.below + y);
        let shift = Matrix::translate(x, y);
        self.body.extend(other.body.into_iter().map(|mut it| {
            it.m = shift * it.m;
            it
        }))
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
    chars: usize,
    glyphs: usize,
    upright: bool,
    normal: Format,
    base: Format,
    axis_ratio: f32,
    x_height_ratio: f32,
}
fn prop<'a>(e: &'a E<'a>, pr: &str, key: &str, default: &str) -> String {
    let text = e.child(pr).and_then(|n| n.child(key)).map(E::val);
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
        if s.is_empty() {
            return MathBox::default();
        }
        let props = n.and_then(|run| run.all("rPr").find(|p| p.ns != node::Ns::Word));
        let word = n.and_then(|run| run.all("rPr").find(|p| p.ns == node::Ns::Word));
        let normal = n.is_some_and(|e| e.ns == node::Ns::Word)
            || props.is_some_and(|p| p.flag("nor") == Some(true));
        let literal = props.is_some_and(|p| p.flag("lit") == Some(true));
        let mut fmt = if normal {
            self.normal.clone()
        } else {
            self.base.clone()
        };
        if let Some(pr) = word {
            if normal {
                fmt = self.sheet.run(&fmt, Some(pr));
            } else if let Some(color) = pr.child("color") {
                fmt.color = self.sheet.theme.color(color, "val").unwrap_or(fmt.color);
            }
        }
        if let Some(color) = props.and_then(|p| p.child("color")) {
            fmt.color = self.sheet.theme.color(color, "val").unwrap_or(fmt.color);
        }
        let style = props.map(|p| p.get("sty")).unwrap_or_default();
        let script = props.map(|p| p.get("scr")).unwrap_or_default();
        let auto = style.is_empty() && !normal && !literal && !self.upright;
        let bold = matches!(style.as_ref(), "b" | "bi");
        let italic = matches!(style.as_ref(), "i" | "bi");
        fmt.size = em;
        fmt.script = 0;
        fmt.shift = 0.;
        let variable = |c: char| c.is_ascii_alphabetic() || matches!(c, 'α'..='ω');
        // Retain regular math faces for their encoded mathematical
        // alphabets. A missing variant can still use a styled face.
        let styled = if !normal && !literal && (bold || italic || auto && s.chars().any(variable)) {
            let mut wanted = fmt.clone();
            wanted.style.bold = bold;
            wanted.style.italic = italic || auto;
            Some(self.sheet.font(wanted))
        } else {
            None
        };
        let mut font = self.sheet.font(fmt);
        let mut substituted = false;
        let mut used = 0usize;
        let mut text = String::new();
        for c in s.chars().take(MAX_RUN) {
            if self.glyphs == 0 {
                self.sheet.warn("equation glyph budget reached");
                break;
            }
            self.glyphs -= 1;
            used += 1;
            let ch = if normal || literal {
                c
            } else {
                letters::styled(c, &script, bold, italic || auto && variable(c))
                    .filter(|&ch| font.face.glyph(ch).is_some())
                    .unwrap_or(c)
            };
            substituted |= ch != c;
            text.push(ch);
        }
        if used == 0 {
            return MathBox::default();
        }
        if !substituted
            && let Some(fallback) = styled
            && fallback.face.count > 0
            && !Arc::ptr_eq(&font.face, &fallback.face)
        {
            font = fallback;
        }
        let glyphs = font.shape(&text);
        let width = pt(glyphs.iter().map(lines::Glyph::units).sum());
        let ink = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .filter_map(|ch| font.face.vertical_bounds(font.face.glyph(ch)?))
            .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)));
        let (top, bottom) = ink.unwrap_or((-font.face.metrics.ascent, -font.face.metrics.descent));
        let above = quant((-top * em).max(0.));
        let below = quant((bottom * em).max(0.));
        MathBox {
            width,
            above,
            below,
            body: vec![Item::new(
                0.,
                0.,
                Op::Text(font, glyphs.into(), lines::TextRole::Drawing),
            )],
            single: text.chars().count() == 1,
            italic_end: italic
                || auto
                    && s.chars()
                        .next_back()
                        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, 'α'..='ω')),
            ..MathBox::default()
        }
    }
    fn run(&mut self, e: &E<'_>, style: Style, depth: usize) -> MathBox {
        if depth > MATH_DEPTH {
            self.sheet.warn("Equation nesting limit reached");
            return MathBox::default();
        }
        if self.left == 0 || (e.ns == node::Ns::Word && matches!(e.name, "del" | "moveFrom")) {
            return MathBox::default();
        }
        self.left -= 1;
        let em = style.em(self.base.size);
        let t = quant((0.055 * em).max(0.35));
        let color = self.base.color;
        let script = style.scripts();
        let axis = quant(em * self.axis_ratio);
        let x_height = quant(em * self.x_height_ratio);
        let child = |cx: &mut Self, name: &str, size: Style| {
            e.child(name)
                .map_or_else(MathBox::default, |c| cx.run(c, size, depth + 1))
        };
        let mut out = MathBox::default();
        match e.name {
            "r" => {
                let mut atoms = Vec::new();
                self.atoms(e, em, &mut atoms);
                return pack(atoms, style, em);
            }
            "t" => return self.text(&e.text, em, None),
            "f" => {
                let kind = prop(e, "fPr", "type", "bar");
                let display = style.display();
                let size = if kind == "lin" {
                    style
                } else {
                    style.smaller()
                };
                let top = child(self, "num", size);
                let bottom = child(self, "den", if kind == "lin" { size } else { size.cramp() });
                if kind == "lin" {
                    out.append(top);
                    out.append(self.text("/", em, None));
                    out.append(bottom)
                } else if kind == "skw" {
                    let slash = portion(em, 35, 100);
                    let x = top.width;
                    out.add(top, 0., -portion(em, 1, 4));
                    out.add(bottom, x + slash, portion(em, 1, 5));
                    let path = Path::polygon(
                        &[
                            Point::new(x + 0.1 * slash, 0.9 * out.below),
                            Point::new(x + 0.9 * slash, -0.9 * out.above),
                        ],
                        false,
                    );
                    out.path(Node::stroke(path, color, t));
                    out = out.atom(Class::Inner);
                } else {
                    let bar = kind != "noBar";
                    let pad = portion(em, 1, 10);
                    let overhang = if bar { portion(em, 1, 12) } else { 0. };
                    let width = top.width.max(bottom.width) + 2. * (pad + overhang);
                    let x = portion(width - top.width, 1, 2);
                    let mut up = quant(if display { 0.677 } else { 0.394 } * em);
                    let mut down = quant(if display { 0.686 } else { 0.345 } * em);
                    let clearance =
                        (if display { 3. * t } else { portion(t, 3, 2) }) - portion(-t, 1, 2);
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
                    let x = portion(width - bottom.width, 1, 2);
                    out.add(bottom, x, down);
                    if kind != "noBar" {
                        out.line(Rect::new(pad, -axis - t / 2., width - 2. * pad, t), color)
                    }
                    out.width = width;
                    out = out.atom(Class::Inner);
                }
            }
            "rad" => {
                let body = child(self, "e", style.cramp());
                let index = if e.child("radPr").and_then(|p| p.flag("degHide")) == Some(true) {
                    MathBox::default()
                } else {
                    child(self, "deg", script.scripts())
                };
                return MathBox::radical(body, index, style, em, x_height, t, color);
            }
            "sSup" | "sSub" | "sSubSup" | "sPre" => {
                let base = child(self, "e", style);
                let sub = child(self, "sub", script.cramp());
                let sup = child(self, "sup", script);
                return Scripts {
                    style,
                    em,
                    x_height,
                    rule: t,
                }
                .attach(base, sub, sup, e.name == "sPre");
            }
            "limLow" | "limUpp" => {
                let base = child(self, "e", style);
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
                let pr = e.child("naryPr");
                let flag = |k| pr.and_then(|p| p.flag(k)) == Some(true);
                let ch = pr.and_then(|p| p.get("chr").chars().next()).unwrap_or('∫');
                let integral = "∫∬∭∮∯∰".contains(ch);
                let body = child(self, "e", style);
                let mut scale = match (style.display(), integral) {
                    (true, true) => 1.85,
                    (true, false) => 1.55,
                    (false, true) => 1.25,
                    _ if style.script_size() => 1.,
                    _ => 1.15,
                };
                if flag("grow") && body.height() > em {
                    scale = f32::max(scale, body.height() / em).min(3.);
                }
                let size = (2. * em * scale).round_ties_even().clamp(2., 3276.) / 2.;
                let raw = self.text(ch.encode_utf8(&mut [0; 4]), size, None);
                let delta = portion(raw.above - raw.below, 1, 2) - axis;
                let op = raw.shift(delta);
                let sub = if flag("subHide") {
                    MathBox::default()
                } else {
                    child(self, "sub", script.cramp())
                };
                let sup = if flag("supHide") {
                    MathBox::default()
                } else {
                    child(self, "sup", script)
                };
                let stacked = match prop(e, "naryPr", "limLoc", "").as_str() {
                    "undOvr" => true,
                    "subSup" => false,
                    _ => !integral,
                };
                let op = Scripts {
                    style,
                    em,
                    x_height,
                    rule: t,
                }
                .limits(op, sub, sup, stacked, integral);
                if body.width == 0. {
                    return op;
                }
                return pack(vec![op, body], style, em);
            }
            "d" => {
                let left = prop(e, "dPr", "begChr", "(");
                let right = prop(e, "dPr", "endChr", ")");
                let sep = prop(e, "dPr", "sepChr", "|");
                if e.all("e").nth(256).is_some() {
                    self.sheet.warn("delimiter elements capped");
                }
                let parts = e
                    .all("e")
                    .take(256)
                    .map(|part| self.run(part, style, depth + 1))
                    .collect::<Vec<_>>();
                let above = parts.iter().map(|b| b.above).fold(0., f32::max);
                let below = parts.iter().map(|b| b.below).fold(0., f32::max);
                let margin = portion(em, 6, 100);
                let grow = e.child("dPr").and_then(|p| p.flag("grow")) != Some(false);
                let (top, bottom) = if grow && prop(e, "dPr", "shp", "centered") == "match" {
                    (
                        (axis + em / 2.).max(above + margin),
                        (em / 2. - axis).max(below + margin),
                    )
                } else {
                    let mut half = portion(em, 55, 100);
                    if grow {
                        half = half.max((above - axis).max(below + axis) + margin);
                    }
                    (axis + half, (half - axis).max(0.))
                };
                out.append(self.delimiter(&left, em, top, bottom, grow));
                for (i, part) in parts.into_iter().enumerate() {
                    if i > 0 {
                        out.append(self.delimiter(&sep, em, top, bottom, grow));
                    }
                    out.append(part);
                }
                out.append(self.delimiter(&right, em, top, bottom, grow));
                out = out.atom(Class::Inner);
            }
            "m" | "eqArr" => return self.array(e, style, depth),
            "oMathPara" if e.all("oMath").nth(1).is_some() => return self.array(e, style, depth),
            "fName" => {
                let old = self.upright;
                self.upright = true;
                let mut atoms = vec![];
                for entry in &e.children {
                    if !entry.name.ends_with("Pr") {
                        atoms.push(self.run(entry, style, depth + 1));
                    }
                }
                self.upright = old;
                return pack(atoms, style, em);
            }
            "bar" | "acc" | "groupChr" | "borderBox" => {
                let b = child(self, "e", style);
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
                    let pr = e.child("borderBoxPr");
                    let flag = |key| pr.and_then(|p| p.flag(key)) == Some(true);
                    for (key, rect) in [
                        ("hideTop", Rect::new(r.x, r.y, r.w, t)),
                        ("hideBot", Rect::new(r.x, r.bottom() - t, r.w, t)),
                        ("hideLeft", Rect::new(r.x, r.y, t, r.h)),
                        ("hideRight", Rect::new(r.right() - t, r.y, t, r.h)),
                    ] {
                        if !flag(key) {
                            out.line(rect, color);
                        }
                    }
                    if flag("strikeH") {
                        out.line(Rect::new(r.x, r.y + (r.h - t) * 0.5, r.w, t), color);
                    }
                    if flag("strikeV") {
                        out.line(Rect::new(r.x + (r.w - t) * 0.5, r.y, t, r.h), color);
                    }
                    for (key, from, to) in [("strikeBLTR", 3, 1), ("strikeTLBR", 0, 2)] {
                        if flag(key) {
                            out.path(Node::stroke(
                                Path::polygon(&[r.corners()[from], r.corners()[to]], false),
                                color,
                                t,
                            ));
                        }
                    }
                } else {
                    out.line(Rect::new(0., y, width, t), color)
                }
            }
            "phant"
                if e.child("phantPr")
                    .is_some_and(|c| c.flag("show") == Some(false)) =>
            {
                out = child(self, "e", style);
                out.body.clear();
                let flag = |key| e.child("phantPr").and_then(|p| p.flag(key)) == Some(true);
                if flag("zeroWid") {
                    out.width = 0.;
                }
                if flag("zeroAsc") {
                    out.above = 0.;
                }
                if flag("zeroDesc") {
                    out.below = 0.;
                }
            }
            _ => {
                let mut atoms = Vec::new();
                for c in &e.children {
                    if self.left == 0 {
                        break;
                    }
                    if c.name.ends_with("Pr") {
                        continue;
                    }
                    if c.name == "r" {
                        self.left -= 1;
                        self.atoms(c, em, &mut atoms);
                    } else {
                        atoms.push(self.run(c, style, depth + 1))
                    }
                }
                return pack(atoms, style, em);
            }
        }
        out
    }
}
fn compose(e: &E<'_>, sheet: &mut Sheet<'_>, font: &Font) -> MathBox {
    let display = e.name == "oMathPara";
    let family = e
        .child("mathPr")
        .map(|p| p.get("mathFont"))
        .filter(|v| !v.is_empty() && v.len() <= 512)
        .map_or_else(|| sheet.math_family.clone(), |v| style::key(&v));
    let base = Format {
        family,
        size: font.fmt.size,
        color: font.fmt.color,
        ..Format::default()
    };
    let face = sheet.font(base.clone());
    let bounds = |ch| face.face.vertical_bounds(face.face.glyph(ch)?);
    let axis_ratio = ['−', '-']
        .into_iter()
        .find_map(|c| {
            let (a, b) = bounds(c)?;
            let v = -(a + b) * 0.5;
            (0.10..=0.55).contains(&v).then_some(v)
        })
        .unwrap_or(0.25);
    let x_height_ratio = bounds('x')
        .map(|(a, _)| -a)
        .filter(|v| (0.25..=0.70).contains(v))
        .unwrap_or(0.45);
    let mut cx = Composer {
        sheet,
        left: MATH_WORK,
        normal: font.fmt.clone(),
        chars: MAX_CHARS,
        glyphs: MAX_GLYPHS,
        upright: false,
        axis_ratio,
        x_height_ratio,
        base,
    };
    let result = cx.run(e, Style::new(display), 0);
    if cx.left == 0 {
        cx.sheet.warn("equation work budget reached");
    }
    result
}
pub fn equation(e: &E<'_>, sheet: &mut Sheet<'_>, font: &Font, obj: &mut Object) {
    let eq = compose(e, sheet, font);
    let display = e.name == "oMathPara";
    obj.w = eq.width.clamp(1., 32000.);
    obj.h = eq.height().clamp(1., 32000.);
    obj.descent = eq.below.min(obj.h);
    let transform = Matrix::translate(0., eq.above);
    obj.boxes = eq.body.iter().map(|it| it.at(transform)).collect();
    obj.graphic =
        Graphic::Equation(
            display.then(|| match prop(e, "oMathParaPr", "jc", "center").as_str() {
                "left" => Align::Left,
                "right" => Align::Right,
                _ => Align::Center,
            }),
        )
}

/// Only single-baseline display expressions can be split after composition.
/// Nested structures, matrices and literal runs stay together, and the page
/// reports an overflow when even a single group exceeds its measure.
pub(super) fn fit_equation(o: &Object, available: f32) -> Option<Object> {
    let Graphic::Equation(Some(align)) = o.graphic else {
        return None;
    };
    if o.w <= available || o.boxes.len() < 2 {
        return None;
    }
    let base = o.boxes[0].m.5;
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut edge = 0.;
    for (i, item) in o.boxes.iter().enumerate() {
        let Op::Text(_, ref letters, _) = item.op else {
            return None;
        };
        if (item.m.5 - base).abs() > 0.01 || item.m.4 < edge - 0.01 {
            return None;
        }
        if i > 0
            && let [op] = letters.as_ref()
            && matches!(Class::of(op.ch), Class::Binary | Class::Relation)
        {
            pieces.push((start, i, edge));
            start = i;
        }
        edge = item.m.4 + pt(letters.iter().map(lines::Glyph::units).sum());
    }
    if pieces.is_empty() {
        return None;
    }
    pieces.push((start, o.boxes.len(), edge));
    let mut rows = Vec::new();
    let mut start = 0;
    let mut right = 0.;
    for (i, _, end) in pieces {
        if i > start && end - o.boxes[start].m.4 > available {
            rows.push((start, i, right - o.boxes[start].m.4));
            start = i;
        }
        right = end;
    }
    rows.push((start, o.boxes.len(), right - o.boxes[start].m.4));
    let height = o.h.max(1.) * 1.35;
    if rows.len() <= 1 || rows.len() > 256 || height * rows.len() as f32 > 32000. {
        return None;
    }
    let width = rows.iter().map(|r| r.2).fold(0f32, f32::max);
    let mut fitted = o.clone();
    fitted.w = width;
    fitted.h += height * (rows.len() - 1) as f32;
    for (line, (i, j, w)) in rows.into_iter().enumerate() {
        let dx = match align {
            Align::Right => width - w,
            Align::Center => (width - w) * 0.5,
            _ => 0.,
        } - o.boxes[i].m.4;
        let shift = Matrix::translate(dx, line as f32 * height);
        for item in &mut fitted.boxes[i..j] {
            item.m = shift * item.m;
        }
    }
    Some(fitted)
}

#[cfg(test)]
#[path = "../../../tests/original/word_math.rs"]
pub(crate) mod original_word_math;
