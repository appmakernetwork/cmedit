//! Parse an editable SVG source into a bounded, immutable display list.
//! The same list can be rasterised repeatedly for cells, graphics and print.
mod css;
mod dom;
mod fallback;
mod filters;
mod markers;
mod paint;
pub mod path;
mod text;
mod values;

use crate::vector::*;
use dom::{Element, Tree};
pub use dom::{LIMIT, decode, decompress, sniff};
pub(crate) use dom::{decode_checked, encoded};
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
    parse_with_text_fonts(s, resources, &|name, b, i, _| fonts(name, b, i), stop)
}
pub(crate) fn parse_with_text_fonts(
    s: &str,
    resources: &Resources<'_>,
    fonts: &font::TextResolver<'_>,
    stop: &dyn Fn() -> bool,
) -> Result<Scene, &'static str> {
    if s.len() > LIMIT {
        return Err("SVG exceeds 16 MiB");
    }
    let tree = Tree::read(s, stop)?;
    let chars = std::cell::OnceCell::new();
    let letters = || chars.get_or_init(|| fallback::letters(&tree, stop)).clone();
    let resolve = |name: &str, b, i| fonts(name, b, i, &letters);
    let mut work = Work {
        stop,
        resources,
        fonts: font::Book::provided(&resolve),
        bytes: LIMIT * 2,
        pixels: 16 * 1024 * 1024,
        steps: 300_000,
        verbs: 2_000_000,
        chars: 200_000,
        notes: vec![],
    };
    let mut scene = build(&tree, &mut work, 0)?;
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
    fn charge_verbs(&mut self, n: usize) -> Option<()> {
        if n > self.verbs {
            self.warn("SVG path limit reached");
            self.steps = 0;
            return None;
        }
        self.verbs -= n;
        Some(())
    }
    fn geometry(&mut self, path: Path) -> Option<Arc<Path>> {
        self.charge_verbs(path.0.len())?;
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
    build(&tree, work, level)
}
fn build(tree: &Tree<'_>, work: &mut Work<'_>, level: usize) -> Result<Scene, &'static str> {
    let dest = dimensions(tree.get(0));
    if !sized(dest) {
        return Err("Empty or invalid SVG viewport");
    }
    let mut cx = Builder {
        tree,
        work,
        level,
        active: vec![],
        paths: HashMap::new(),
        rectangle: None,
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
        props: Properties::default(),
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
            | "text-rendering"
            | "xml:space"
            | "image-rendering"
            | "white-space"
    )
}
// Plain shapes usually have a fill, a stroke or both. Keep those
// values in the style itself instead of cloning a heap allocation for
// each element. All fields participate in a <use> instance cache key.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
struct Properties<'a> {
    fill: &'a str,
    stroke: &'a str,
    fill_opacity: &'a str,
    other: Vec<(&'a str, &'a str)>,
}
impl<'a> Properties<'a> {
    fn set(&mut self, k: &'a str, v: &'a str) {
        match k {
            "fill" => self.fill = v,
            "stroke" => self.stroke = v,
            "fill-opacity" => self.fill_opacity = v,
            _ => {
                if let Some(item) = self.other.iter_mut().find(|a| a.0 == k) {
                    item.1 = v
                } else {
                    self.other.push((k, v))
                }
            }
        }
    }
}
#[derive(Clone)]
struct Style<'a> {
    size: Point,
    em: f32,
    shift: f32,
    current: Pixel,
    alpha: f32,
    props: Properties<'a>,
    clip: bool,
}
impl<'a> Style<'a> {
    fn child(&self, e: &'a Element) -> Self {
        let mut st = self.clone();
        e.properties(|k, v| {
            let k = if k == "alignment-baseline" {
                "dominant-baseline"
            } else {
                k
            };
            if !inherited(k) {
                return;
            }
            let v = v.trim();
            if v == "inherit" {
                return;
            }
            let v = match k {
                // Empty values are the initial black fill, absent stroke and
                // full opacity. Invalid or unset paints retain the parent.
                "fill" | "stroke" | "fill-opacity" | "stroke-opacity"
                    if v.eq_ignore_ascii_case("initial") =>
                {
                    ""
                }
                "fill" | "stroke" if v.eq_ignore_ascii_case("none") => "none",
                "fill" | "stroke" if !v.starts_with("url(") && color(v, self.current).is_none() => {
                    return;
                }
                "fill-opacity" | "stroke-opacity" if values::fraction(v).is_none() => return,
                _ => v,
            };
            st.props.set(k, v);
        });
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
        st.current = values::current_color(e.get("color"), self.current);
        st.alpha = match e.get("opacity").trim() {
            v if v.eq_ignore_ascii_case("inherit") => self.alpha,
            value => opacity(value),
        };
        st
    }
    #[inline]
    fn prop(&self, key: &str) -> &'a str {
        match key {
            "fill" => self.props.fill,
            "stroke" => self.props.stroke,
            "fill-opacity" => self.props.fill_opacity,
            _ => self
                .props
                .other
                .iter()
                .find(|p| p.0 == key)
                .map_or("", |p| p.1),
        }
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
        length(
            s,
            if s.trim_end().ends_with('%') {
                self.diag()
            } else {
                0.
            },
            self.em,
        )
        .unwrap_or(0.)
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
    props: Properties<'a>,
    clip: bool,
}
struct Builder<'a, 'b, 'c> {
    tree: &'a Tree<'a>,
    work: &'b mut Work<'c>,
    level: usize,
    active: Vec<usize>,
    paths: HashMap<usize, Arc<Path>>,
    rectangle: Option<(Rect, Arc<Path>)>,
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
    fn get(&self, i: usize) -> &'a Element<'a> {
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
        while let Some(p) = self.get(*path.last().unwrap()).parent() {
            path.push(p)
        }
        let mut st = Style {
            size: base.size,
            em: 16.,
            shift: 0.,
            current: BLACK,
            props: Properties::default(),
            alpha: 1.,
            clip: false,
        };
        for &j in path.iter().rev() {
            st = st.child(self.get(j))
        }
        st
    }
    fn children(&mut self, e: &Element, st: &Style<'a>) -> Option<Node> {
        let mut out = Vec::with_capacity(e.children.len().min(128));
        for &id in &e.children {
            if self.work.steps == 0 {
                break;
            }
            if let Some(node) = self.element(id, st, None) {
                if out.len() >= 128
                    && out.len() == out.capacity()
                    && out.len() * 2 > e.children.len()
                {
                    out.reserve_exact(e.children.len() - out.len());
                }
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
        let raw = match e.tag {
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
                if let Some(r) = Self::cell_rect(e, &st) {
                    let (path, at) = if let Some((prev, shape)) = &self.rectangle
                        && (r.w, r.h) == (prev.w, prev.h)
                    {
                        self.work.charge_verbs(shape.0.len())?;
                        (shape.clone(), Matrix::translate(r.x - prev.x, r.y - prev.y))
                    } else {
                        // Keep the original user-space path for the first
                        // instance, just as for an unshared rectangle.
                        let shape = self.work.geometry(Path::rect(r))?;
                        self.rectangle = Some((r, shape.clone()));
                        (shape, Matrix::ID)
                    };
                    geometry = Some(r);
                    self.paint_shape(i, &st, path, r).map(|n| n.at(at))
                } else {
                    let path = self.shape(i, &st)?;
                    if !self.work.charge(path.0.len() / 64) {
                        return None;
                    }
                    geometry = path.bounds();
                    self.paint_shape(i, &st, path, geometry?)
                }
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
        let node = self.decorate(raw, e, &st, geometry)?;
        Some(
            if let Some(t) = e.attr("transform").and_then(path::transform) {
                node.at(t)
            } else {
                node
            },
        )
    }
    // Charts often position the same solid cell thousands of times.
    // Keep one geometry and an independent translation per command.
    // Paint servers and markers can depend on absolute coordinates.
    fn cell_rect(e: &Element, st: &Style<'_>) -> Option<Rect> {
        if e.tag != "rect"
            || st.clip
            || !e.get("rx").is_empty()
            || !e.get("ry").is_empty()
            || !matches!(st.prop("stroke"), "" | "none")
            || st.prop("fill").starts_with("url(")
            || ["marker", "marker-start", "marker-mid", "marker-end"]
                .iter()
                .any(|k| st.prop(k).starts_with("url("))
        {
            return None;
        }
        let r = st.rect(e);
        (sized(r)
            && [r.x, r.y, r.w, r.h]
                .iter()
                .all(|v| v.abs() <= 65536. && v.fract() == 0.))
        .then_some(r)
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
        if matches!(target.tag, "symbol" | "svg") {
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
        if !self.paths.is_empty()
            && let Some(path) = self.paths.get(&id)
        {
            return Some(path.clone());
        }
        let e = self.get(id);
        let path = match e.tag {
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
        if !self.tree.ids.is_empty() && matches!(e.tag, "path" | "polygon" | "polyline") {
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

#[cfg(test)]
mod fast_path_tests {
    use super::*;

    #[test]
    fn chart_cells_share_geometry_but_keep_placement_paint_and_clip_space() {
        fn paths<'a>(nodes: &'a [Node], result: &mut Vec<&'a Arc<Path>>) {
            for n in nodes {
                match &n.op {
                    Kind::Group(g) => paths(&g.children, result),
                    Kind::Fill(p, ..) => result.push(p),
                    _ => {}
                }
            }
        }
        let scene=parse(br##"<svg width="20" height="6" xmlns="http://www.w3.org/2000/svg">
        <defs>
          <linearGradient id="g" gradientUnits="userSpaceOnUse" x1="11" x2="15">
            <stop stop-color="black"/><stop offset="1" stop-color="white"/>
          </linearGradient>
          <clipPath id="c" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath>
        </defs>
        <rect x="1" y="1" width="4" height="4" fill="red"/>
        <rect x="6" y="1" width="4" height="4" fill="blue" clip-path="url(#c)"/>
        <rect x="11" y="1" width="4" height="4" fill="url(#g)"/>
        <rect x="16" y="1" width="4" height="4" fill="#ffaa01" marker-start="url(#missing)"/>
        </svg>"##).unwrap();
        let mut items = vec![];
        paths(&scene.nodes, &mut items);
        assert_eq!(items.len(), 4);
        assert!(Arc::ptr_eq(items[0], items[1]));
        assert_eq!(items[0].bounds(), Some(Rect::new(1., 1., 4., 4.)));
        assert_eq!(items[2].bounds().unwrap().x, 11.);
        assert_eq!(items[3].bounds().unwrap().x, 16.);
        let rendered = render(&scene, 20, 6, Matrix::ID, [0; 4], &|| false).unwrap();
        let p = &rendered.image.pixels[40..60];
        assert_eq!(p[1], [255, 0, 0, 255]);
        assert_eq!(p[6], [0, 0, 255, 255]);
        assert_eq!(p[8], [0; 4]);
        assert!(p[11][0] < 64 && p[14][0] > 192);
        assert_eq!(p[16], [255, 170, 1, 255]);
    }
    #[test]
    fn morphology_and_distant_light_compose_and_unimplemented_sources_warn() {
        let svg = |ops: &str| {
            parse(format!(r#"<svg width="7" height="5">
            <filter id="f" x="0" y="0" width="7" height="5" filterUnits="userSpaceOnUse" color-interpolation-filters="sRGB">{ops}</filter>
            <rect filter="url(#f)" x="3" y="2" width="1" height="1"/></svg>"#).as_bytes()).unwrap()
        };
        let scene = svg(
            r#"<feMorphology in="SourceAlpha" operator="dilate" radius="1" result="mask"/>
            <feDiffuseLighting style="lighting-color: red" surfaceScale="0"><feDistantLight elevation="90"/></feDiffuseLighting>
            <feComposite in2="mask" operator="in"/>"#,
        );
        assert!(scene.warnings.is_empty());
        let out = render(&scene, 7, 5, Matrix::ID, [0; 4], &|| false).unwrap();
        assert!(!out.exhausted);
        for (i, &p) in out.image.pixels.iter().enumerate() {
            let inside = (2..5).contains(&(i % 7)) && (1..4).contains(&(i / 7));
            assert_eq!(p, if inside { [255, 0, 0, 255] } else { [0; 4] });
        }
        for effect in [
            "<feDiffuseLighting><feSpotLight/></feDiffuseLighting>",
            "<feDiffuseLighting kernelUnitLength='1'><feDistantLight/></feDiffuseLighting>",
            "<feDiffuseLighting/>",
        ] {
            assert!(
                svg(effect)
                    .warnings
                    .iter()
                    .any(|w| w.contains("diffuse lighting"))
            );
        }
    }
}
