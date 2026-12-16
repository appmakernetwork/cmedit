//! DrawingML groups, local transforms, fills, outlines and text frames.
use super::{
    model::{BLACK, WHITE},
    node::Element as E,
    style::Theme,
    *,
};
use crate::vector::{
    Brush, Cap, Gradient, GradientKind, Join, Kind, Matrix, Node, Path, Pen, Pixel, Point, Rect,
    Spread, Verb,
};

pub(super) const SHAPE_DEPTH: u8 = 16;

pub struct Frame<'a> {
    pub body: &'a E<'a>,
    pub rect: Rect,
    pub transform: Matrix,
    pub align: f32,
    pub no_wrap: bool,
    pub color: Option<Pixel>,
}
pub(super) fn emu(n: &E<'_>, k: &str) -> f32 {
    n.emu(k).unwrap_or(0.)
}
pub fn color(e: &E<'_>, theme: &Theme) -> Option<Pixel> {
    let n = e.children.iter().find(|n| {
        matches!(
            n.name,
            "srgbClr" | "schemeClr" | "prstClr" | "sysClr" | "scrgbClr"
        )
    })?;
    let mut c = match n.name {
        "schemeClr" => theme.get(&n.val()),
        "sysClr" => style::rgb(&n.attr("lastClr")),
        "prstClr" => crate::formats::svg::color(&n.val(), BLACK),
        "scrgbClr" => Some([percent(n, "r"), percent(n, "g"), percent(n, "b"), 255]),
        _ => style::rgb(&n.val()),
    }?;
    for effect in n.children.iter().take(32) {
        let v = effect.pct("val").unwrap_or(100000.) * 0.00001;
        match effect.name {
            "alpha" => c[3] = (v * 255.) as u8,
            "alphaMod" => c[3] = (v * c[3] as f32) as u8,
            "satMod" => {
                // At fixed HSL hue and lightness, saturation scales each
                // channel's distance from the midpoint of the extrema.
                let [r, g, b, _] = c.map(f32::from);
                let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
                if hi > lo {
                    let mid = (lo + hi) * 0.5;
                    let k = v.clamp(0., 2. * mid.min(255. - mid) / (hi - lo));
                    for x in &mut c[..3] {
                        *x = (mid + (*x as f32 - mid) * k).round() as u8;
                    }
                }
            }
            "lumOff" => c = style::lightness(c, 1., v),
            "lumMod" => c = style::lightness(c, v, 0.),
            "tint" | "shade" => {
                for x in &mut c[..3] {
                    *x = match effect.name {
                        "tint" => 255. - (255. - *x as f32) * v,
                        _ => *x as f32 * v,
                    }
                    .round() as u8
                }
            }
            _ => (),
        }
    }
    Some(c)
}
fn percent(e: &E<'_>, key: &str) -> u8 {
    (e.pct(key).unwrap_or(0.) * 0.00255).round() as u8
}
pub fn solid(e: &E<'_>, theme: &Theme) -> Option<Pixel> {
    color(e.child("solidFill")?, theme)
}
fn shade(mut c: Pixel, by: f32) -> Pixel {
    for ch in &mut c[..3] {
        let k = *ch as f32;
        *ch = if by < 0. {
            k * (1. + by)
        } else {
            k + (255. - k) * by
        }
        .round() as u8;
    }
    c
}
fn paint(props: &E<'_>, theme: &Theme, r: Rect, amount: f32) -> Option<Brush> {
    if props.child("noFill").is_some() {
        return None;
    }
    if let Some(grad) = (props.name == "gradFill")
        .then_some(props)
        .or_else(|| props.child("gradFill"))
        && let Some(list) = grad.child("gsLst")
    {
        let mut stops: Vec<_> = list
            .all("gs")
            .take(128)
            .filter_map(|n| {
                Some((
                    (n.pct("pos")? / 100000.).clamp(0., 1.),
                    shade(color(n, theme)?, amount),
                ))
            })
            .collect();
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !stops.is_empty() {
            let kind = if grad.child("path").is_some() {
                GradientKind::Radial {
                    focal: Point::new(0.5, 0.5),
                    inner: 0.,
                    center: Point::new(0.5, 0.5),
                    radius: 0.7,
                }
            } else {
                let angle = (grad
                    .child("lin")
                    .and_then(|t| t.number("ang"))
                    .unwrap_or(0.)
                    / 60000.)
                    .to_radians();
                let (s, c) = angle.sin_cos();
                let center = Point::new(0.5, 0.5);
                let d = Point::new(c, s) * ((s.abs() + c.abs()) * 0.5);
                GradientKind::Linear(center - d, center + d)
            };
            return Some(Brush::Gradient(Arc::new(Gradient {
                transform: r.matrix(),
                kind,
                spread: Spread::Pad,
                stops: stops.into(),
            })));
        }
    }
    if let Some(pattern) = props.child("pattFill") {
        let fg = pattern
            .child("fgClr")
            .and_then(|c| color(c, theme))
            .unwrap_or(BLACK);
        let bg = pattern
            .child("bgClr")
            .and_then(|c| color(c, theme))
            .unwrap_or(WHITE);
        let rect = Rect::new(0., 0., 6., 6.);
        let line = match pattern.attr("prst").as_ref() {
            "horz" => Rect::new(0., 0., 6., 1.),
            "vert" => Rect::new(0., 0., 1., 6.),
            _ => return Some(Brush::Solid(shade(fg, amount))),
        };
        return Some(Brush::Pattern {
            tile: rect,
            transform: Matrix::ID,
            items: vec![
                Node::fill(Path::rect(rect), bg),
                Node::fill(Path::rect(line), fg),
            ]
            .into(),
        });
    }
    if props.name == "solidFill" {
        return color(props, theme).map(|c| Brush::Solid(shade(c, amount)));
    }
    solid(props, theme).map(|c| Brush::Solid(shade(c, amount)))
}
fn arrow(e: &E<'_>, a: Point, b: Point, w: f32, color: Pixel) -> Option<Node> {
    let kind = e.attr("type");
    if matches!(kind.as_ref(), "" | "none") || (b - a).length() < 0.001 {
        return None;
    }
    let scale=|k:&str|match e.attr(k).as_ref(){"sm"=>2.,"lg"=>5.,_=>3.}*w.max(0.85);
    let d = (b - a).unit() * scale("len");
    let n = d.unit().normal() * (scale("w") * 0.5);
    let tail = b - d;
    let path = match kind.as_ref() {
        "oval" => Path::ellipse(b - d * 0.5, n.length(), n.length()),
        "diamond" => Path::polygon(&[b, b - d * 0.5 + n, tail, b - d * 0.5 - n], true),
        "arrow" => {
            return Some(Node::stroke(
                Path::polygon(&[tail + n, b, tail - n], false),
                color,
                w,
            ));
        }
        "stealth" => Path::polygon(&[b, tail + n, b - d * 0.68, tail - n], true),
        _ => Path::polygon(&[b, tail + n, tail - n], true),
    };
    Some(Node::fill(path, color))
}
pub(super) fn dash_pattern(name: &str) -> &'static [f32] {
    match name {
        "dot" | "sysDot" => &[1., 2.],
        "dash" | "sysDash" => &[4., 3.],
        "lgDash" => &[8., 3.],
        "dashDot" | "sysDashDot" => &[4., 3., 1., 3.],
        "lgDashDot" => &[8., 3., 1., 3.],
        "lgDashDotDot" | "sysDashDotDot" => &[8., 3., 1., 3., 1., 3.],
        _ => &[],
    }
}
pub(super) fn line_pen(ln: &E<'_>, width: f32) -> Pen {
    let cap = match ln.attr("cap").as_ref() {
        "rnd" => Cap::Round,
        "sq" => Cap::Square,
        _ => Cap::Butt,
    };
    let join = if ln.child("round").is_some() {
        Join::Round
    } else if ln.child("bevel").is_some() {
        Join::Bevel
    } else {
        Join::Miter
    };
    let dash = if let Some(pattern) = ln.child("custDash") {
        // Both lengths are in thousandths of a percent of line width.
        // A zero-length dash is a dot with a round or square cap.
        pattern
            .all("ds")
            .take(32)
            .filter_map(|pair| {
                let (d, gap) = (pair.number("d")?, pair.number("sp")?);
                (d >= 0. && gap >= 0. && d + gap > 0.)
                    .then(|| [d, gap].map(|v| v / 100_000. * width))
            })
            .flatten()
            .collect()
    } else {
        dash_pattern(&ln.get("prstDash"))
            .iter()
            .map(|v| v * width)
            .collect()
    };
    Pen {
        width,
        cap,
        join,
        dash,
        ..Pen::default()
    }
}
fn stroke(out: &mut Vec<Node>, e: &E<'_>, theme: &Theme, path: Arc<Path>, m: Matrix) {
    if e.child("noFill").is_some() {
        return;
    }
    let width = e.emu("w").unwrap_or(0.75).min(1584.);
    if width <= 0. {
        return;
    }
    let color = solid(e, theme).unwrap_or(BLACK);
    let pen = line_pen(e, width);
    if let [Verb::Move(a), Verb::Line(b), ..] = path.0[..]
        && !path.0.contains(&Verb::Close)
    {
        for (k, p, q) in [("headEnd", b, a), ("tailEnd", a, b)] {
            if let Some(node) = e.child(k).and_then(|desc| arrow(desc, p, q, width, color)) {
                out.push(node.at(m))
            }
        }
    }
    out.push(Node::new(Kind::Stroke(path, color.into(), Arc::new(pen))).at(m))
}
fn transform(t: Option<&E<'_>>, w: f32, h: f32) -> Matrix {
    let Some(t) = t else { return Matrix::ID };
    let angle = units::angle(&t.attr("rot")) as f32;
    let sign = |k| {
        if matches!(t.attr(k).as_ref(), "1" | "true") {
            -1.
        } else {
            1.
        }
    };
    (Matrix::rotate(angle) * Matrix::scale(sign("flipH"), sign("flipV")))
        .around(Point::new(w * 0.5, h * 0.5))
}
// Style indices are one-based. 1001 is the first background fill.
fn reference<'a>(
    fmt: Option<&'a E<'_>>,
    style: Option<&E<'_>>,
    kind: &str,
    theme: &Theme,
) -> Option<(&'a E<'a>, Theme)> {
    let entry = style?.child(kind)?;
    let index = entry.int("idx")?;
    let (list, n) = match kind {
        "lnRef" => ("lnStyleLst", index),
        _ if index > 1000 => ("bgFillStyleLst", index - 1000),
        _ => ("fillStyleLst", index),
    };
    let item = fmt?
        .child(list)?
        .children
        .get(usize::try_from(n).ok()?.checked_sub(1)?)?;
    let mut bound = theme.clone();
    if let Some(c) = color(entry, theme) {
        bound.colors.insert("phClr".into(), c);
    }
    Some((item, bound))
}
struct Drawing<'a, 'b> {
    fmt: Option<&'b E<'b>>,
    media: Option<(&'b package::Package, &'b str)>,
    pictures: Vec<model::Picture>,
    layers: Vec<Node>,
    frames: Vec<Frame<'a>>,
    theme: &'b Theme,
    warn: &'b mut dyn FnMut(&'static str),
    remaining: usize,
}
impl<'a> Drawing<'a, '_> {
    fn shape(&mut self, e: &'a E<'a>, r: Rect, parent: Matrix, depth: u8) {
        if depth > SHAPE_DEPTH {
            (self.warn)("drawing group depth capped");
            return;
        }
        if self.remaining == 0 || self.layers.len() >= 8192 {
            (self.warn)("drawing shapes capped");
            return;
        }
        self.remaining -= 1;
        let group = e.child("grpSpPr");
        let pr = group.or_else(|| e.child("spPr"));
        let xfrm = pr.and_then(|p| p.child("xfrm"));
        let mut rect = r;
        if depth > 0
            && let Some(t) = xfrm
        {
            if let Some(off) = t.child("off") {
                rect.x = emu(off, "x");
                rect.y = emu(off, "y")
            }
            if let Some(ext) = t.child("ext") {
                rect.w = emu(ext, "cx").max(0.01);
                rect.h = emu(ext, "cy").max(0.01)
            }
        }
        let (w, h) = (rect.w, rect.h);
        let m = parent * Matrix::translate(rect.x, rect.y) * transform(xfrm, w, h);
        let local = Rect::new(0., 0., w, h);
        if group.is_some() || matches!(e.name, "wgp" | "grpSp" | "spTree") {
            let mut source = local;
            if let Some(t) = xfrm {
                if let Some(off) = t.child("chOff") {
                    source.x = emu(off, "x");
                    source.y = emu(off, "y")
                }
                if let Some(ext) = t.child("chExt") {
                    let (cx, cy) = (emu(ext, "cx"), emu(ext, "cy"));
                    if cx <= 0. || cy <= 0. {
                        return;
                    }
                    source.w = cx;
                    source.h = cy;
                }
            }
            let child = m * source.fit(local, "none");
            if !child.valid() {
                return;
            }
            for (i, shape) in e
                .children
                .iter()
                .filter(|c| matches!(c.name, "sp" | "wsp" | "grpSp" | "wgp" | "cxnSp" | "pic"))
                .enumerate()
            {
                if i == 1024 {
                    (self.warn)("drawing shapes capped");
                    break;
                }
                self.shape(shape, local, child, depth + 1);
            }
            return;
        }
        let Some(pr) = pr.or_else(|| (e.name == "pic").then_some(e)) else {
            return;
        };
        let fill_node = e
            .child("blipFill")
            .or_else(|| pr.child("blipFill"))
            .or_else(|| (e.name == "pic").then_some(e));
        let mut image = fill_node.and_then(|n| {
            let (pkg, base) = self.media?;
            objects::image(n, base, pkg)
        });
        if fill_node.is_some() && image.is_none() {
            (self.warn)("Unsupported or missing embedded picture");
            if e.name == "pic" {
                return;
            }
        }
        if pr
            .child("effectLst")
            .is_some_and(|n| !n.children.is_empty())
            || pr.child("effectDag").is_some()
        {
            (self.warn)("Shape effects are not shown");
        }
        if let Some(preset) = pr.child("prstGeom")
            && !geometry::known(&preset.attr("prst"))
        {
            // Never copy an untrusted shape name into the status line.
            (self.warn)("unknown preset shape drawn as a rectangle");
        }
        let style = e.child("style");
        let fill = (!pr.children.iter().any(|n| n.name.ends_with("Fill")))
            .then(|| reference(self.fmt, style, "fillRef", self.theme))
            .flatten();
        let (props, palette) = fill.as_ref().map_or((pr, self.theme), |(n, t)| (*n, t));
        if let Some(pat) = pr.child("pattFill")
            && !matches!(pat.attr("prst").as_ref(), "horz" | "vert")
        {
            (self.warn)("Unsupported pattern approximated with foreground colour");
        }
        let line = pr
            .child("ln")
            .is_none()
            .then(|| reference(self.fmt, style, "lnRef", self.theme))
            .flatten();
        let outline = pr
            .child("ln")
            .map(|l| (l, self.theme))
            .or_else(|| line.as_ref().map(|(n, t)| (*n, t)));
        let (layers, mut text) = geometry::paths(pr, w, h);
        for part in layers {
            if part.path.0.len() > self.remaining {
                self.remaining = 0;
                break;
            }
            self.remaining -= part.path.0.len();
            let path = Arc::new(part.path);
            if let Some(picture) = image.take() {
                self.pictures.push(model::Picture {
                    image: picture,
                    after: self.layers.len(),
                    area: local,
                    transform: m,
                    mask: path.clone(),
                });
            } else if let Some(by) = part.fill
                && let Some(brush) = paint(props, palette, local, by)
            {
                self.layers.push(Node::fill(path.clone(), brush).at(m))
            }
            if part.stroke
                && let Some((line, pal)) = outline
            {
                stroke(&mut self.layers, line, pal, path, m)
            }
        }
        if let Some(body) = e
            .child("txbx")
            .and_then(|b| b.child("txbxContent"))
            .or_else(|| e.child("txBody"))
        {
            // A single reflection of the shape must not mirror text. Undo
            // it around the preset text rectangle before applying insets.
            let reflected = xfrm.is_some_and(|xf| {
                let flipped = |k| matches!(xf.attr(k).as_ref(), "1" | "true");
                flipped("flipH") != flipped("flipV")
            });
            let mut transform = if reflected {
                m * Matrix::scale(-1., 1.).around(Point::new(text.x + text.w * 0.5, 0.))
            } else {
                m
            };
            let props = e.child("bodyPr").or_else(|| body.child("bodyPr"));
            let side = |k, def| props.and_then(|p| p.emu(k)).unwrap_or(def);
            let (l, t) = (side("lIns", 7.2), side("tIns", 3.6));
            text.x += l;
            text.y += t;
            text.w = (text.w - l - side("rIns", 7.2)).max(1.);
            text.h = (text.h - t - side("bIns", 3.6)).max(1.);
            let align = match props.map(|p| p.attr("anchor")).as_deref() {
                Some("ctr") => 0.5,
                Some("b") => 1.,
                _ => 0.,
            };
            let vertical = props.map(|p| p.attr("vert")).unwrap_or_default();
            if !matches!(vertical.as_ref(), "" | "horz") {
                (self.warn)("A vertical text box uses rotated text");
                let (dx, dy, angle) = if vertical == "vert270" {
                    (text.x, text.y + text.h, -std::f32::consts::FRAC_PI_2)
                } else {
                    (text.x + text.w, text.y, std::f32::consts::FRAC_PI_2)
                };
                transform = transform * Matrix::translate(dx, dy) * Matrix::rotate(angle);
                text = Rect::new(0., 0., text.h, text.w);
            }
            self.frames.push(Frame {
                color: style
                    .and_then(|s| s.child("fontRef"))
                    .and_then(|n| color(n, self.theme)),
                no_wrap: props.is_some_and(|p| p.attr("wrap") == "none"),
                body,
                rect: text,
                transform,
                align,
            })
        }
    }
}
#[cfg(test)]
pub fn drawing<'a>(
    e: &'a E<'a>,
    obj: &mut model::Object,
    theme: &Theme,
    warn: &mut dyn FnMut(&'static str),
) -> Vec<Frame<'a>> {
    drawing_in(e, obj, theme, None, None, warn)
}
pub fn drawing_in<'a>(
    e: &'a E<'a>,
    obj: &mut model::Object,
    theme: &Theme,
    fmt: Option<&E<'_>>,
    media: Option<(&package::Package, &str)>,
    warn: &mut dyn FnMut(&'static str),
) -> Vec<Frame<'a>> {
    fn shape_root<'a>(e: &'a E<'a>) -> Option<&'a E<'a>> {
        match e.name {
            "wgp" | "grpSp" | "wsp" | "sp" | "spTree" | "pic" => Some(e),
            "txbxContent" => None,
            _ => e.children.iter().find_map(shape_root),
        }
    }
    let root = shape_root(e);
    let Some(root) = root else {
        warn("unsupported drawing element");
        return vec![];
    };
    // A horizontal or vertical line may legitimately have one zero extent.
    obj.w = obj.w.max(0.);
    obj.h = obj.h.max(0.);
    if obj.w == 0. && obj.h == 0. {
        obj.graphic = model::Graphic::Shape(Arc::new([]));
        return vec![];
    }
    let mut d = Drawing {
        fmt,
        media,
        pictures: vec![],
        layers: vec![],
        theme,
        frames: vec![],
        warn,
        remaining: 65536,
    };
    d.shape(root, Rect::new(0., 0., obj.w, obj.h), Matrix::ID, 0);
    obj.graphic = if !d.pictures.is_empty() {
        model::Graphic::Composite(d.layers.into(), d.pictures.into())
    } else if root.name == "pic" && d.layers.is_empty() {
        model::Graphic::Placeholder
    } else {
        model::Graphic::Shape(d.layers.into())
    };
    obj.rotate = 0.;
    d.frames
}
