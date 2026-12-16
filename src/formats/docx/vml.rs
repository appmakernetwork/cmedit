//! Legacy Word drawings. Only paint the local preview of an OLE object.
//! VML coordinates are relative to the nearest group's coordinate system.
use super::{
    draw::Frame,
    model::*,
    node::{Element as E, Ns},
    *,
};
use crate::vector::{Kind, Matrix, Node, Path, Pen, Pixel, Point};
mod path;

pub(super) const CUT: &str = "WordArt text truncated to 1024 characters";

fn number(value: &str) -> Option<f32> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(-1e9, 1e9))
}
fn length(s: &str) -> Option<f32> {
    let s = s.trim();
    for (unit, ratio) in [
        ("pt", 1.),
        ("in", 72.),
        ("cm", 72. / 2.54),
        ("mm", 72. / 25.4),
        ("px", 0.75),
        ("pc", 12.),
    ] {
        if let Some(n) = s.strip_suffix(unit) {
            return number(n).map(|x| x * ratio);
        }
    }
    number(s)
}
fn fraction(s: &str) -> Option<f32> {
    if let Some(n) = s.strip_suffix('f') {
        number(n).map(|x| x / 65536.)
    } else if let Some(n) = s.strip_suffix('%') {
        number(n).map(|x| x * 0.01)
    } else {
        number(s)
    }
}
fn pair(s: &str) -> Option<Point> {
    let (a, b) = s.split_once(',')?;
    Some(Point::new(length(a)?, length(b)?))
}
fn css<'a>(s: &'a str, k: &str) -> &'a str {
    s.split(';')
        .take(128)
        .filter_map(|p| p.split_once(':'))
        .filter(|(key, _)| key.trim().eq_ignore_ascii_case(k))
        .map(|(_, v)| v.trim())
        .last()
        .unwrap_or_default()
}
fn color(e: &E<'_>, k: &str, default: Pixel) -> Pixel {
    crate::formats::svg::color(
        e.attr(k)
            .split_ascii_whitespace()
            .next()
            .unwrap_or_default(),
        default,
    )
    .unwrap_or(default)
}
fn off(s: &str) -> bool {
    matches!(s, "false" | "off" | "f" | "0" | "none")
}
fn visual(n: &E<'_>) -> bool {
    n.ns == Ns::Vml
        && matches!(
            n.name,
            "shape" | "rect" | "roundrect" | "oval" | "line" | "polyline" | "group" | "arc"
        )
}
fn line(e: &E<'_>) -> (Point, Point) {
    (
        pair(&e.attr("from")).unwrap_or_default(),
        pair(&e.attr("to")).unwrap_or(Point::new(72., 0.)),
    )
}
fn bounds(e: &E<'_>, style: &str, default: Rect) -> Rect {
    if e.name == "line" {
        let (a, b) = line(e);
        return Rect::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs().min(3168.),
            (a.y - b.y).abs().min(3168.),
        );
    }
    let get = |name, f| length(css(style, name)).unwrap_or(f).clamp(-1e6, 1e6);
    Rect::new(
        get("left", 0.),
        get("top", 0.),
        get("width", default.w).max(0.),
        get("height", default.h).max(0.),
    )
}
fn coords(e: &E<'_>, default: &str) -> Rect {
    let p = pair(&e.attr("coordorigin")).unwrap_or_default();
    let q = pair(&e.attr("coordsize"))
        .or_else(|| pair(default))
        .unwrap_or_default();
    let size = |v| if v > 0. && v <= 1e8 { v } else { 1000. };
    Rect::new(p.x, p.y, size(q.x), size(q.y))
}
fn angle(s: &str) -> f64 {
    let raw = css(s, "rotation");
    let v = raw
        .strip_suffix("fd")
        .and_then(number)
        .map(|v| v / 65536.)
        .or_else(|| number(raw))
        .unwrap_or_default();
    (v as f64).rem_euclid(360.).to_radians()
}
fn position(s: &str) -> Option<Float> {
    if !matches!(css(s, "position"), "absolute" | "relative") {
        return None;
    }
    let axis = |relative, align, margin, fallback| Anchor {
        outside: None,
        absolute: css(s, relative) == "page",
        paragraph: matches!(css(s, relative), "text" | "char" | "line"),
        align: match css(s, align) {
            "bottom" => Align::Right,
            v => Align::parse(v),
        },
        offset: length(css(s, margin))
            .or_else(|| length(css(s, fallback)))
            .unwrap_or_default()
            .clamp(-32000., 32000.),
    };
    let z = css(s, "z-index").parse::<i32>().unwrap_or_default();
    Some(Float {
        horizontal: axis(
            "mso-position-horizontal-relative",
            "mso-position-horizontal",
            "margin-left",
            "left",
        ),
        vertical: axis(
            "mso-position-vertical-relative",
            "mso-position-vertical",
            "margin-top",
            "top",
        ),
        behind: z < 0,
        z: z.max(0) as u32,
        ..Default::default()
    })
}

#[derive(Default)]
pub(super) struct Types {
    defs: HashMap<String, (String, String)>,
    bytes: usize,
}
impl Types {
    pub fn record(&mut self, e: &E<'_>) {
        for n in e.all("shapetype").filter(|n| n.ns == Ns::Vml) {
            if self.defs.len() >= 256 || self.bytes >= 1 << 20 {
                break;
            }
            let id = n.attr("id");
            let path = n.attr("path");
            let size = n.attr("coordsize");
            if id.is_empty() || id.len() > 512 || path.len() > 65536 || size.len() > 64 {
                continue;
            }
            self.bytes += id.len() + path.len() + size.len();
            self.defs
                .insert(id.into_owned(), (path.into_owned(), size.into_owned()));
        }
    }
}

struct Drawing<'a, 'b> {
    types: &'b Types,
    layers: Vec<Node>,
    frames: Vec<Frame<'a>>,
    shapes: usize,
    verbs: usize,
    model: &'b mut Model,
}
impl<'a> Drawing<'a, '_> {
    fn shape(&mut self, e: &'a E<'a>, r: Rect, parent: Matrix, depth: u8) {
        if depth >= draw::SHAPE_DEPTH || self.shapes == 0 || self.verbs == 0 {
            self.model.warn("VML drawing limit reached");
            return;
        }
        self.shapes -= 1;
        let style = e.attr("style");
        let m = if depth == 0 {
            parent
        } else {
            parent
                * Matrix::translate(r.x, r.y)
                * Matrix::rotate(angle(&style) as f32).around(Point::new(r.w * 0.5, r.h * 0.5))
        };
        if !m.valid() {
            return;
        }
        let local = Rect::new(0., 0., r.w, r.h);
        if e.name == "group" {
            let space = coords(e, "");
            let child = m * space.fit(local, "none");
            for c in e.children.iter().filter(|n| visual(n)) {
                if self.shapes == 0 || self.verbs == 0 {
                    self.model.warn("VML drawing limit reached");
                    break;
                }
                self.shape(c, bounds(c, &c.attr("style"), space), child, depth + 1);
            }
            return;
        }
        let kind = e.attr("type");
        let template = self.types.defs.get(kind.trim_start_matches('#'));
        let source = e.attr("path");
        let commands = if source.is_empty() {
            template.map_or("", |(p, _)| p.as_str())
        } else {
            &source
        };
        let (path, fill, stroke) = match e.name {
            "line" => {
                let (a, b) = line(e);
                let offset = Point::new(r.x, r.y);
                (Path::polygon(&[a - offset, b - offset], false), false, true)
            }
            "polyline" => {
                let points: Vec<_> = e
                    .attr("points")
                    .split_ascii_whitespace()
                    .filter_map(pair)
                    .take(path::VERBS)
                    .collect();
                (Path::polygon(&points, false), true, true)
            }
            "oval" => (
                Path::ellipse(Point::new(r.w / 2., r.h / 2.), r.w / 2., r.h / 2.),
                true,
                true,
            ),
            "arc" => {
                let start = number(&e.attr("startangle")).unwrap_or(0.);
                let stop = number(&e.attr("endangle")).unwrap_or(90.);
                let a = (start as f64 - 90.).to_radians();
                let radius = Point::new(r.w / 2., r.h / 2.);
                let p = radius + Point::new(radius.x * a.cos() as f32, radius.y * a.sin() as f32);
                let mut path = Path::default();
                path.mov(p);
                geometry::arc(
                    &mut path,
                    p,
                    radius,
                    a,
                    ((stop - start) as f64).to_radians(),
                );
                (path, false, true)
            }
            "roundrect" => {
                let radius =
                    r.w.min(r.h) * fraction(&e.attr("arcsize")).unwrap_or(0.2).clamp(0., 0.5);
                (Path::rounded(local, radius, radius), true, true)
            }
            _ if !commands.is_empty() => path::custom(
                commands,
                coords(e, template.map_or("", |(_, size)| size)),
                local,
            ),
            _ => (Path::rect(local), true, true),
        };
        self.verbs = self.verbs.saturating_sub(path.0.len());
        let path = Arc::new(path);
        if fill && !off(&e.attr("filled")) {
            self.layers.push(Node::fill(path.clone(), pigment(e)).at(m));
        }
        if stroke && !off(&e.attr("stroked")) {
            let width = length(&e.attr("strokeweight"))
                .unwrap_or(1.)
                .clamp(0., 1584.);
            if width > 0. {
                let spec = e.child("stroke");
                let dash = spec.map(|n| n.attr("dashstyle")).unwrap_or_default();
                let pen = Pen {
                    width,
                    dash: draw::dash_pattern(&dash)
                        .iter()
                        .map(|x| x * width)
                        .collect(),
                    ..Default::default()
                };
                self.layers.push(
                    Node::new(Kind::Stroke(
                        path,
                        color(e, "strokecolor", BLACK).into(),
                        Arc::new(pen),
                    ))
                    .at(m),
                );
            }
        }
        if let Some(b) = e.child("textbox")
            && let Some(body) = b.child("txbxContent")
        {
            let mut sides = [7.2, 3.6, 7.2, 3.6];
            for (v, unit) in sides.iter_mut().zip(b.attr("inset").split(',')) {
                if let Some(x) = length(unit) {
                    *v = x.clamp(0., 3168.);
                }
            }
            let [l, t, right, bottom] = sides;
            self.frames.push(Frame {
                body,
                rect: Rect::new(l, t, (r.w - l - right).max(1.), (r.h - t - bottom).max(1.)),
                transform: m,
                align: 0.,
                color: None,
                no_wrap: false,
            });
        }
    }
}

fn pigment(e: &E<'_>) -> Pixel {
    let mut c = color(e, "fillcolor", WHITE);
    if let Some(alpha) = e.child("fill").and_then(|n| fraction(&n.attr("opacity"))) {
        c[3] = (255. * alpha.clamp(0., 1.)).round() as u8;
    }
    c
}

fn word_art(
    e: &E<'_>,
    text: &E<'_>,
    obj: &mut Object,
    sheet: &mut style::Sheet<'_>,
    model: &mut Model,
) {
    let s = text.attr("string");
    let mut chars = s.chars();
    let label: String = chars.by_ref().take(1024).collect();
    let truncated = chars.next().is_some();
    if truncated {
        model.warn(CUT);
    }
    let style = text.attr("style");
    let mut fmt = sheet.base.run.clone();
    fmt.color = pigment(e);
    let family = css(&style, "font-family").trim_matches(['"', '\'']);
    if !family.is_empty() && family.len() <= 256 {
        fmt.family = style::key(family);
    }
    fmt.size = length(css(&style, "font-size"))
        .unwrap_or(36.)
        .clamp(1., 144.);
    fmt.style.italic = css(&style, "font-style") == "italic";
    fmt.style.bold = matches!(css(&style, "font-weight"), "bold" | "700" | "800" | "900");
    let mut font = sheet.font(fmt);
    // A watermark remains visible even when the host could not resolve
    // its decorative typeface. Its extent is set by the shape.
    if Arc::ptr_eq(&font.face, &crate::vector::font::Face::missing()) {
        font = Arc::new(Font {
            face: crate::vector::font::bundled(&font.fmt.family),
            fmt: font.fmt.clone(),
        });
    }
    let glyphs = font.shape(&label);
    let width = lines::pt(glyphs.iter().map(lines::Glyph::units).sum()).max(0.001);
    let [ascent, descent, _] = font.metrics();
    let height = (ascent + descent).max(0.001);
    let band = lines::Band {
        baseline: ascent,
        height,
        adjusted: None,
    };
    obj.graphic = Graphic::WordArt { truncated };
    obj.boxes.push(
        lines::Item::new(
            0.,
            ascent,
            lines::Op::Text(font, glyphs.into(), lines::TextRole::Body(band)),
        )
        .at(Matrix::scale(obj.w / width, obj.h / height)),
    );
}

pub(super) fn read<'a>(
    e: &'a E<'a>,
    obj: &mut Object,
    types: &Types,
    sheet: &mut style::Sheet<'_>,
    model: &mut Model,
) -> Vec<Frame<'a>> {
    let mut inputs = e.children.iter().filter(|n| visual(n));
    let Some(root) = inputs.next() else {
        return vec![];
    };
    if inputs.next().is_some() {
        model.warn("VML container has multiple shapes. Showing the first");
    }
    let s = root.attr("style");
    let mut rect = bounds(root, &s, Rect::new(0., 0., obj.w, obj.h));
    rect.w = rect.w.min(3168.);
    rect.h = rect.h.min(3168.);
    obj.w = rect.w;
    obj.h = rect.h;
    obj.rotate = angle(&s);
    obj.float = position(&s);
    if root.child("imagedata").is_some() {
        return vec![];
    }
    if let Some(text) = root.child("textpath") {
        word_art(root, text, obj, sheet, model);
        return vec![];
    }
    let mut drawing = Drawing {
        types,
        layers: vec![],
        frames: vec![],
        shapes: 512,
        verbs: 65536,
        model,
    };
    drawing.shape(root, rect, Matrix::ID, 0);
    obj.graphic = Graphic::Shape(drawing.layers.into());
    drawing.frames
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_finite() {
        let r = Rect::new(0., 0., 100., 100.);
        let inputs = [
            "m -7,-9 l 1,2 3,4 5,6 7,8 ".repeat(5000),
            "m 2,3 ae 1,1,200,500,0,23592960 ".repeat(9000),
            "m ☃,4 qb -7,-8 .9.9 --5 @5 2,7 x".into(),
        ];
        for s in inputs {
            let (p, _, _) = path::custom(&s, r, r);
            assert!(p.0.len() <= path::VERBS);
            if let Some(b) = p.bounds() {
                assert!(b.w <= 12800. && b.h <= 12800.);
            }
        }
    }
    #[test]
    fn units_and_opacity() {
        assert_eq!(length("1in"), Some(72.));
        assert_eq!(length("96px"), Some(72.));
        assert_eq!(length("infpt"), None);
        assert_eq!(fraction("32768f"), Some(0.5));
    }
}
