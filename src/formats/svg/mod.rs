//! Parse an editable SVG source into a bounded, immutable display list.
//! The same list can be rasterised repeatedly for cells, graphics and print.
mod css;
mod dom;
mod filters;
mod markers;
mod paint;
pub mod path;
mod text;
mod values;

use crate::vector::*;
use dom::{Element, Tree};
pub use dom::{LIMIT, decode, decompress, sniff};
use std::{collections::HashMap, sync::Arc};
pub(crate) use values::blend;
pub use values::color;
use values::{bounds, length, opacity};

type Resources<'a> = dyn Fn(&str) -> Option<Vec<u8>> + 'a;
const BLACK: Pixel = [0, 0, 0, 255];
const WHITE: Pixel = [255; 4];
const MAX_DEPTH: usize = 40;

pub fn is_path(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|v| v.eq_ignore_ascii_case("svg") || v.eq_ignore_ascii_case("svgz"))
}
pub fn parse(data: &[u8]) -> Result<Scene, &'static str> {
    parse_with(&decode(data)?, &|_| None, &|| false)
}
pub fn parse_with(
    s: &str,
    resources: &Resources<'_>,
    stop: &dyn Fn() -> bool,
) -> Result<Scene, &'static str> {
    parse_with_fonts(s, resources, &|name, _, _| Some(font::bundled(name)), stop)
}
pub fn parse_with_fonts(
    s: &str,
    resources: &Resources<'_>,
    fonts: &font::Resolver<'_>,
    stop: &dyn Fn() -> bool,
) -> Result<Scene, &'static str> {
    if s.len() > LIMIT {
        return Err("SVG exceeds 16 MiB");
    }
    let mut work = Work {
        stop,
        resources,
        fonts: font::Book::provided(fonts),
        bytes: LIMIT * 2,
        pixels: 16 * 1024 * 1024,
        steps: 300_000,
        verbs: 2_000_000,
        chars: 200_000,
        notes: vec![],
    };
    let mut scene = compile(s, &mut work, 0)?;
    if stop() {
        return Err("Cancelled");
    }
    scene.missing_fonts = work.fonts.missing;
    scene.warnings = work.notes;
    Ok(scene)
}
struct Work<'a> {
    stop: &'a dyn Fn() -> bool,
    resources: &'a Resources<'a>,
    fonts: font::Book<'a>,
    bytes: usize,
    pixels: usize,
    steps: usize,
    verbs: usize,
    chars: usize,
    notes: Vec<String>,
}
impl Work<'_> {
    fn warn(&mut self, note: &str) {
        if self.notes.len() < 12 && !self.notes.iter().any(|v| v == note) {
            self.notes.push(note.to_owned())
        }
    }
    fn charge(&mut self, count: usize) -> bool {
        if count > self.steps || (self.stop)() {
            self.steps = 0;
            self.warn("SVG too complex. Expansion limit reached");
            return false;
        }
        self.steps -= count;
        true
    }
    fn geometry(&mut self, path: Path) -> Option<Arc<Path>> {
        if path.0.len() > self.verbs {
            self.warn("SVG path limit reached");
            self.steps = 0;
            return None;
        }
        self.verbs -= path.0.len();
        Some(path.into())
    }
}
fn dimensions(root: &Element) -> Rect {
    let w = length(root.get("width"), 100., 16.);
    let h = length(root.get("height"), 100., 16.);
    let (width, height) = match (bounds(root.get("viewBox")), w, h) {
        (Some(r), None, None) => (r.w, r.h),
        (Some(r), Some(w), None) => (w, w * r.h / r.w),
        (Some(r), None, Some(h)) => (h * r.w / r.h, h),
        (_, w, h) => (w.unwrap_or(100.), h.unwrap_or(100.)),
    };
    Rect::new(0., 0., width, height)
}
fn compile(s: &str, work: &mut Work<'_>, level: usize) -> Result<Scene, &'static str> {
    if level > 4 {
        return Err("Nested SVG image limit");
    }
    let tree = Tree::read(s, work.stop)?;
    let dest = dimensions(tree.get(0));
    if !sized(dest) {
        return Err("Empty or invalid SVG viewport");
    }
    let mut cx = Builder {
        tree: &tree,
        work,
        level,
        active: vec![],
        paths: HashMap::new(),
        arc_points: HashMap::new(),
        instances: HashMap::new(),
        glyphs: HashMap::new(),
        images: HashMap::new(),
    };
    let root = Style {
        size: Point::new(dest.w, dest.h),
        em: 16.,
        shift: 0.,
        current: BLACK,
        alpha: 1.,
        props: vec![],
        clip: false,
    };
    let items = cx.element(0, &root, Some(dest));
    Ok(Scene::new(dest.w, dest.h, items.into_iter().collect()))
}
fn sized(r: Rect) -> bool {
    r.w > 0. && r.h > 0. && r.w.is_finite() && r.h.is_finite()
}
fn inherited(k: &str) -> bool {
    matches!(
        k,
        "fill"
            | "fill-rule"
            | "fill-opacity"
            | "visibility"
            | "stroke"
            | "stroke-opacity"
            | "stroke-width"
            | "stroke-linejoin"
            | "stroke-linecap"
            | "stroke-miterlimit"
            | "stroke-dasharray"
            | "stroke-dashoffset"
            | "paint-order"
            | "clip-rule"
            | "marker"
            | "marker-start"
            | "marker-mid"
            | "marker-end"
            | "font-family"
            | "font-weight"
            | "font-style"
            | "font-kerning"
            | "text-anchor"
            | "letter-spacing"
            | "word-spacing"
            | "dominant-baseline"
            | "text-decoration"
            | "xml:space"
            | "image-rendering"
            | "white-space"
    )
}
#[derive(Clone)]
struct Style<'a> {
    size: Point,
    em: f32,
    shift: f32,
    current: Pixel,
    alpha: f32,
    props: Vec<(&'a str, &'a str)>,
    clip: bool,
}
impl<'a> Style<'a> {
    fn child(&self, e: &'a Element) -> Self {
        let mut st = self.clone();
        for (k, v) in &e.attrs {
            let (k, v) = (k.as_str(), v.trim());
            let k = if k == "alignment-baseline" {
                "dominant-baseline"
            } else {
                k
            };
            if !inherited(k)
                || v == "inherit"
                || (matches!(k, "fill" | "stroke")
                    && v != "none"
                    && !v.starts_with("url(")
                    && color(v, self.current).is_none())
            {
                continue;
            }
            if let Some(item) = st.props.iter_mut().find(|a| a.0 == k) {
                item.1 = v
            } else {
                st.props.push((k, v))
            }
        }
        let size = e.get("font-size");
        st.em = match size {
            "larger" => self.em * 1.2,
            "smaller" => self.em / 1.2,
            "small" => 13.,
            "medium" => 16.,
            "large" => 18.,
            _ => length(size, self.em, self.em).unwrap_or(self.em),
        }
        .clamp(0., 1e6);
        st.shift = match e.get("baseline-shift").trim() {
            "baseline" => 0.,
            "sub" => self.shift + 0.2 * st.em,
            "super" => self.shift - 0.4 * st.em,
            v => self.shift - length(v, st.em, st.em).unwrap_or(0.),
        };
        st.current = color(e.get("color"), self.current).unwrap_or(self.current);
        st.alpha = match e.get("opacity") {
            "inherit" => self.alpha,
            value => opacity(value),
        };
        st
    }
    fn prop(&self, key: &str) -> &'a str {
        self.props.iter().find(|p| p.0 == key).map_or("", |p| p.1)
    }
    fn visible(&self) -> bool {
        !matches!(self.prop("visibility"), "hidden" | "collapse")
    }
    fn diag(&self) -> f32 {
        self.size.length() * std::f32::consts::FRAC_1_SQRT_2
    }
    fn x(&self, s: &str) -> f32 {
        length(s, self.size.x, self.em).unwrap_or(0.)
    }
    fn y(&self, s: &str) -> f32 {
        length(s, self.size.y, self.em).unwrap_or(0.)
    }
    fn d(&self, s: &str) -> f32 {
        if let Some(percent) = s
            .trim()
            .strip_suffix('%')
            .and_then(|p| p.parse::<f64>().ok())
            .filter(|n| n.is_finite() && n.abs() <= 1e8)
        {
            return ((self.size.x as f64).hypot(self.size.y as f64)
                * std::f64::consts::FRAC_1_SQRT_2
                * percent
                / 100.) as f32;
        }
        length(s, self.diag(), self.em).unwrap_or(0.)
    }
    fn pos(&self, e: &Element) -> Point {
        Point::new(self.x(e.get("x")), self.y(e.get("y")))
    }
    fn rect(&self, e: &Element) -> Rect {
        let p = self.pos(e);
        Rect::new(p.x, p.y, self.x(e.get("width")), self.y(e.get("height")))
    }
    fn scaled(&self, r: Rect) -> Self {
        Self {
            size: Point::new(r.w, r.h),
            ..self.clone()
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
struct Instance<'a> {
    id: usize,
    size: [u32; 3],
    color: Pixel,
    props: Vec<(&'a str, &'a str)>,
    clip: bool,
}
struct Builder<'a, 'b, 'c> {
    tree: &'a Tree,
    work: &'b mut Work<'c>,
    level: usize,
    active: Vec<usize>,
    paths: HashMap<usize, Arc<Path>>,
    arc_points: HashMap<usize, Vec<usize>>,
    instances: HashMap<Instance<'a>, (Node, usize)>,
    glyphs: HashMap<(u16, usize), Arc<Path>>,
    images: HashMap<usize, (Node, Rect)>,
}
fn combine(mut nodes: Vec<Node>) -> Option<Node> {
    match nodes.len() {
        0 => None,
        1 => nodes.pop(),
        _ => Some(Node::group(nodes)),
    }
}
fn clip_rect(node: Node, dest: Rect) -> Node {
    Node::new(Kind::Group(Group {
        children: Arc::new([node]),
        clip: Some(Arc::new([Node::fill(Path::rect(dest), WHITE)])),
        ..Group::default()
    }))
}
fn eligible(e: &Element) -> bool {
    e.get("requiredExtensions").is_empty()
        && e.attr("systemLanguage").is_none_or(|langs| {
            langs.split(',').any(|l| {
                l.trim()
                    .split('-')
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case("en"))
            })
        })
        && !e.get("requiredFeatures").contains("Script")
}
fn url(s: &str) -> Option<(&str, &str)> {
    let (id, tail) = s.trim_start().strip_prefix("url(")?.split_once(')')?;
    Some((id.trim().trim_matches(['\'', '"']), tail.trim()))
}
impl<'a> Builder<'a, '_, '_> {
    fn get(&self, i: usize) -> &'a Element {
        self.tree.get(i)
    }
    fn reference(&self, s: &str) -> Option<usize> {
        self.tree.by_id(url(s)?.0)
    }
    fn enter(&mut self, i: usize) -> bool {
        if self.active.contains(&i) || self.active.len() >= MAX_DEPTH {
            self.work.warn("Cyclic or deep SVG reference");
            return false;
        }
        if !self.work.charge(1) {
            return false;
        }
        self.active.push(i);
        true
    }
    fn definition(&self, i: usize, base: &Style<'a>) -> Style<'a> {
        let mut path = vec![i];
        while let Some(p) = self.get(*path.last().unwrap()).parent {
            path.push(p)
        }
        let mut st = Style {
            size: base.size,
            em: 16.,
            shift: 0.,
            current: BLACK,
            props: vec![],
            alpha: 1.,
            clip: false,
        };
        for &j in path.iter().rev() {
            st = st.child(self.get(j))
        }
        st
    }
    fn children(&mut self, e: &Element, st: &Style<'a>) -> Option<Node> {
        let mut out = vec![];
        for &id in &e.children {
            if self.work.steps == 0 {
                break;
            }
            if let Some(node) = self.element(id, st, None) {
                out.push(node)
            }
        }
        combine(out)
    }
    fn element(&mut self, i: usize, parent: &Style<'a>, target: Option<Rect>) -> Option<Node> {
        if !self.enter(i) {
            return None;
        }
        let result = self.draw(i, parent, target);
        self.active.pop();
        result
    }
    fn draw(&mut self, i: usize, parent: &Style<'a>, target: Option<Rect>) -> Option<Node> {
        let e = self.get(i);
        if e.get("display") == "none" || !eligible(e) {
            return None;
        }
        let st = parent.child(e);
        if st.alpha <= 0. && !st.clip {
            return None;
        }
        let mut geometry = None;
        let raw = match e.tag.as_str() {
            "svg" | "symbol" => {
                if e.tag == "symbol" && target.is_none() {
                    return None;
                }
                let p = st.pos(e);
                let dest = target.unwrap_or_else(|| {
                    Rect::new(
                        p.x,
                        p.y,
                        length(e.get("width"), st.size.x, st.em).unwrap_or(st.size.x),
                        length(e.get("height"), st.size.y, st.em).unwrap_or(st.size.y),
                    )
                });
                if !sized(dest) {
                    return None;
                }
                let source = bounds(e.get("viewBox")).unwrap_or(Rect::new(0., 0., dest.w, dest.h));
                let child = self
                    .children(e, &st.scaled(source))?
                    .at(source.fit(dest, e.get("preserveAspectRatio")));
                Some(if i == 0 || e.get("overflow") != "visible" {
                    clip_rect(child, dest)
                } else {
                    child
                })
            }
            "a" | "g" => self.children(e, &st),
            "switch" => e
                .children
                .iter()
                .find(|&&j| eligible(self.get(j)))
                .and_then(|&j| self.element(j, &st, None)),
            "use" => self.instance(e, &st),
            "rect" | "circle" | "ellipse" | "line" | "polygon" | "polyline" | "path"
                if st.visible() =>
            {
                let path = self.shape(i, &st)?;
                if !self.work.charge(path.0.len() / 64) {
                    return None;
                }
                geometry = path.bounds();
                self.paint_shape(i, &st, path, geometry?)
            }
            "image" if st.visible() && !st.clip => self.image(i, &st),
            "text" => self.text(i, &st),
            "foreignObject" | "script" => {
                self.work.warn(if e.tag == "foreignObject" {
                    "Skipped unsupported SVG foreignObject"
                } else {
                    "Skipped non-static SVG script"
                });
                None
            }
            _ => None,
        };
        let raw = raw.or_else(|| (!e.get("filter").is_empty()).then(|| Node::group(vec![])))?;
        self.decorate(raw, e, &st, geometry)
            .map(|n| n.at(path::transform(e.get("transform")).unwrap_or_default()))
    }
    fn instance(&mut self, e: &Element, st: &Style<'a>) -> Option<Node> {
        let id = self.tree.by_id(e.href())?;
        if self.active.contains(&id) {
            self.work.warn("Cyclic SVG use");
            return None;
        }
        let target = self.get(id);
        let p = st.pos(e);
        let m = Matrix::translate(p.x, p.y);
        if matches!(target.tag.as_str(), "symbol" | "svg") {
            let size = |key: &str, b| {
                length(e.get(key), b, st.em)
                    .or_else(|| length(target.get(key), b, st.em))
                    .unwrap_or(b)
            };
            let r = Rect::new(0., 0., size("width", st.size.x), size("height", st.size.y));
            return self.element(id, st, Some(r)).map(|node| node.at(m));
        }
        let key = Instance {
            id,
            size: [st.size.x.to_bits(), st.size.y.to_bits(), st.em.to_bits()],
            color: st.current,
            props: st.props.clone(),
            clip: st.clip,
        };
        if let Some((item, n)) = self.instances.get(&key) {
            return self.work.charge(*n).then(|| item.clone().at(m));
        }
        let prev = self.work.steps;
        let node = self.element(id, st, None)?;
        if self.instances.len() < 4096 {
            self.instances
                .insert(key, (node.clone(), prev - self.work.steps));
        }
        Some(node.at(m))
    }
    fn shape(&mut self, id: usize, st: &Style<'a>) -> Option<Arc<Path>> {
        if let Some(path) = self.paths.get(&id) {
            return Some(path.clone());
        }
        let e = self.get(id);
        let path = match e.tag.as_str() {
            "path" => {
                let (p, arc) = path::with_arcs(e.get("d"));
                if !arc.is_empty() {
                    self.arc_points.insert(id, arc);
                }
                p
            }
            "polygon" | "polyline" => {
                Path::polygon(&path::points(e.get("points")), e.tag == "polygon")
            }
            "rect" => {
                let rect = st.rect(e);
                if !sized(rect) {
                    return None;
                }
                let rx = length(e.get("rx"), st.size.x, st.em);
                let ry = length(e.get("ry"), st.size.y, st.em);
                if rx.is_some_and(|n| n < 0.) || ry.is_some_and(|n| n < 0.) {
                    return None;
                }
                Path::rounded(rect, rx.or(ry).unwrap_or(0.), ry.or(rx).unwrap_or(0.))
            }
            "line" => Path::polygon(
                &[
                    Point::new(st.x(e.get("x1")), st.y(e.get("y1"))),
                    Point::new(st.x(e.get("x2")), st.y(e.get("y2"))),
                ],
                false,
            ),
            "circle" | "ellipse" => {
                let p = Point::new(st.x(e.get("cx")), st.y(e.get("cy")));
                let r = st.d(e.get("r"));
                let (rx, ry) = if e.tag == "circle" {
                    (r, r)
                } else {
                    let x = length(e.get("rx"), st.size.x, st.em);
                    let y = length(e.get("ry"), st.size.y, st.em);
                    (x.or(y)?, y.or(x)?)
                };
                if rx <= 0. || ry <= 0. {
                    return None;
                }
                Path::ellipse(p, rx, ry)
            }
            _ => return None,
        };
        let p = self.work.geometry(path)?;
        if matches!(e.tag.as_str(), "path" | "polygon" | "polyline") {
            self.paths.insert(id, p.clone());
        }
        Some(p)
    }
}

#[cfg(test)]
#[path = "../../../tests/original/svg_path.rs"]
pub(crate) mod original_svg_path;

#[cfg(test)]
#[path = "../../../tests/original/svg.rs"]
pub(crate) mod original_svg;
