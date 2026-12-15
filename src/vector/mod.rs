//! Bounded, resolution-independent drawing commands shared by document
//! readers. All coordinates are local to the containing group, y down.
mod filter;
mod mesh;
pub use mesh::Triangle;
pub mod font;
mod geom;
pub mod pages;
mod paint;
mod raster;
pub mod selection;
mod stroke;
pub mod view;
use crate::formats::image::Image;
pub use filter::{Filter, Op, Primitive, Source};
pub use geom::{Contour, Matrix, Path, Point, Rect, Verb};
pub use paint::{Blend, Brush, Gradient, GradientKind, Pixel, Spread};
pub use raster::{Output, render};
pub(crate) use raster::{prescale, render_limited};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Rule {
    #[default]
    Nonzero,
    EvenOdd,
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Cap {
    #[default]
    Butt,
    Round,
    Square,
}
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Join {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Clone, Debug)]
pub struct Pen {
    pub width: f32,
    pub cap: Cap,
    pub join: Join,
    pub miter: f32,
    pub dash: Arc<[f32]>,
    pub offset: f32,
    pub fixed: bool,
    /// Widen subpixel strokes to one device pixel after measuring dashes
    /// in user space. Unlike a non-scaling stroke this still grows on zoom.
    pub adjust: bool,
}
impl Default for Pen {
    fn default() -> Self {
        Self {
            width: 1.,
            cap: Cap::Butt,
            join: Join::Miter,
            miter: 4.,
            dash: Default::default(),
            offset: 0.,
            fixed: false,
            adjust: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Group {
    pub knockout: bool,
    pub children: Arc<[Node]>,
    pub clip: Option<Arc<[Node]>>,
    pub mask: Option<(Arc<[Node]>, bool)>,
    pub filters: Arc<[Filter]>,
}
#[derive(Clone, Debug)]
pub enum Kind {
    Mesh(Arc<[Triangle]>),
    /// Interpolate the parameter at each pixel before applying a PDF colour function.
    RampMesh(Arc<[Triangle<f32>]>, Arc<[Pixel; 256]>),
    Fill(Arc<Path>, Brush, Rule),
    Stroke(Arc<Path>, Brush, Arc<Pen>),
    Image(Arc<Image>, bool),
    Group(Group),
}

#[derive(Clone)]
pub struct GlyphRef {
    face: Arc<font::Face>,
    id: usize,
}
impl std::fmt::Debug for GlyphRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Glyph")
            .field(&self.face.ps_name)
            .field(&self.id)
            .finish()
    }
}
#[derive(Debug, Clone)]
pub struct Node {
    pub glyph: Option<GlyphRef>,
    pub op: Kind,
    pub m: Matrix,
    pub opacity: f32,
    pub blend: Blend,
}
impl Node {
    pub fn new(op: Kind) -> Self {
        Self {
            glyph: None,
            op,
            m: Matrix::ID,
            opacity: 1.,
            blend: Blend::Normal,
        }
    }
    pub fn glyph(mut self, face: Arc<font::Face>, id: usize) -> Self {
        self.glyph = Some(GlyphRef { face, id });
        self
    }
    pub fn fill(path: impl Into<Arc<Path>>, brush: impl Into<Brush>) -> Self {
        Self::new(Kind::Fill(path.into(), brush.into(), Rule::Nonzero))
    }
    pub fn stroke(path: impl Into<Arc<Path>>, brush: impl Into<Brush>, width: f32) -> Self {
        Self::new(Kind::Stroke(
            path.into(),
            brush.into(),
            Arc::new(Pen {
                width,
                ..Pen::default()
            }),
        ))
    }
    pub fn image(img: Arc<Image>, r: Rect) -> Self {
        // A bitmap occupies a unit square in its local coordinate system.
        Self::new(Kind::Image(img, true)).at(r.matrix())
    }
    pub fn group(items: impl Into<Arc<[Node]>>) -> Self {
        Self::new(Kind::Group(Group {
            children: items.into(),
            ..Group::default()
        }))
    }
    pub fn at(mut self, m: Matrix) -> Self {
        self.m = m * self.m;
        self
    }
    pub fn alpha(mut self, opacity: f32) -> Self {
        self.opacity *= opacity.clamp(0., 1.);
        self
    }
    pub fn bounds(&self) -> Option<Rect> {
        match &self.op {
            Kind::Fill(path, ..) | Kind::Stroke(path, ..) => path.bounds(),
            Kind::Group(g) => g
                .children
                .iter()
                .filter_map(Self::bounds)
                .reduce(Rect::union),
            Kind::Mesh(tris) => Rect::points(tris.iter().flat_map(|t| t.points)),
            Kind::RampMesh(tris, _) => Rect::points(tris.iter().flat_map(|t| t.points)),
            Kind::Image(..) => Some(Rect::new(0., 0., 1., 1.)),
        }
        .map(|r| r.map(self.m))
    }
}

/// A selectable run or glyph. All boxes use the displayed page's
/// top-left coordinate system, including rotated pages.
#[derive(Clone, Debug)]
pub struct PageGlyph {
    pub bounds: Rect,
    /// Vector along the writing direction, one em long. A selection
    /// rectangle can be much taller than this beside an inline picture.
    pub axis: Point,
    /// The line's page-space y coordinate, or x for vertical writing.
    pub baseline: f32,
    pub style: crate::formats::Emphasis,
    pub text: Arc<str>,
}
impl PageGlyph {
    /// Most page characters need just one byte. Reuse a bounded set of
    /// labels without retaining any document string or a per-page map.
    pub(crate) fn label(s: &str) -> Arc<str> {
        use std::sync::OnceLock;
        static ASCII: [OnceLock<Arc<str>>; 128] = [const { OnceLock::new() }; 128];
        if let [byte] = s.as_bytes() {
            ASCII[*byte as usize].get_or_init(|| Arc::from(s)).clone()
        } else {
            Arc::from(s)
        }
    }
    pub fn direction(&self) -> usize {
        let p = self.axis;
        if p.x.abs() >= p.y.abs() {
            if p.x >= 0. { 0 } else { 2 }
        } else if p.y >= 0. {
            1
        } else {
            3
        }
    }
    pub fn at(mut self, m: Matrix) -> Self {
        let r = self.bounds;
        let origin = match self.direction() {
            0 => Point::new(r.x, self.baseline),
            1 => Point::new(self.baseline, r.y),
            2 => Point::new(r.right(), self.baseline),
            _ => Point::new(self.baseline, r.bottom()),
        };
        self.bounds = self.bounds.map(m);
        self.axis = Point::new(
            m.0 * self.axis.x + m.2 * self.axis.y,
            m.1 * self.axis.x + m.3 * self.axis.y,
        );
        let origin = m.map(origin);
        self.baseline = if self.axis.x.abs() >= self.axis.y.abs() {
            origin.y
        } else {
            origin.x
        };
        self
    }
}
#[derive(Debug, Default, Clone)]
pub struct Scene {
    pub glyphs: Arc<[PageGlyph]>,
    pub width: f32,
    pub height: f32,
    pub nodes: Arc<[Node]>,
    pub warnings: Vec<String>,
}
impl Scene {
    pub fn new(width: f32, height: f32, nodes: Vec<Node>) -> Self {
        Self {
            width,
            height,
            glyphs: Arc::new([]),
            nodes: nodes.into(),
            warnings: vec![],
        }
    }
    pub fn view_box(&self) -> Rect {
        Rect::new(0., 0., self.width, self.height)
    }
}

pub mod strip;

impl Scene {
    /// Conservative estimate for admission to the neighbouring-page cache.
    /// Count shared data again on each visit, stopping at the admission
    /// limit. Walk on the producer thread, never on the input/render loop.
    pub fn retained_bytes(&self) -> usize {
        self.measure_with(|group| &group.children)
    }

    // The same traversal can exercise a back-edge under test without
    // constructing a strong Arc cycle or using unsafe code.
    fn measure_with<'a>(&'a self, children: impl Fn(&'a Group) -> &'a [Node] + Copy) -> usize {
        const LIMIT: usize = 128 * 1024 * 1024;
        fn nodes<'a>(
            items: &'a [Node],
            children: impl Fn(&'a Group) -> &'a [Node] + Copy,
            depth: u8,
            total: &mut usize,
            fonts: &mut std::collections::HashSet<usize>,
        ) {
            if depth > 48 {
                *total = LIMIT;
                return;
            }
            *total += std::mem::size_of_val(items);
            for item in items {
                if *total >= LIMIT {
                    break;
                }
                if let Some(h) = &item.glyph
                    && fonts.insert(Arc::as_ptr(&h.face) as usize)
                {
                    *total += h.face.bytes()
                }
                match &item.op {
                    Kind::Mesh(m) => *total += std::mem::size_of_val(m.as_ref()),
                    Kind::RampMesh(m, ramp) => {
                        *total +=
                            std::mem::size_of_val(m.as_ref()) + std::mem::size_of_val(ramp.as_ref())
                    }
                    Kind::Image(i, _) => *total += i.pixels.capacity() * 4,
                    Kind::Stroke(path, brush, _) | Kind::Fill(path, brush, _) => {
                        *total += path.0.capacity() * size_of::<Verb>() + 32;
                        if let Kind::Stroke(_, _, p) = &item.op {
                            *total += size_of::<Pen>() + p.dash.len() * 4
                        }
                        match brush {
                            Brush::Solid(_) => (),
                            Brush::Sampled(i, _) => *total += i.pixels.capacity() * 4,
                            Brush::Gradient(g) => {
                                *total += size_of::<Gradient>() + g.stops.len() * 8
                            }
                            Brush::Pattern { items, .. } => {
                                nodes(items, children, depth + 1, total, fonts)
                            }
                        }
                    }
                    Kind::Group(g) => {
                        *total += g.filters.len() * 1152;
                        nodes(children(g), children, depth + 1, total, fonts);
                        if let Some(clip) = &g.clip {
                            nodes(clip, children, depth + 1, total, fonts)
                        }
                        if let Some((mask, _)) = &g.mask {
                            nodes(mask, children, depth + 1, total, fonts)
                        }
                    }
                }
            }
        }
        let mut total = std::mem::size_of_val(&*self.glyphs);
        for g in self.glyphs.iter() {
            total += g.text.len() + 24;
            if total >= LIMIT {
                return LIMIT;
            }
        }
        nodes(
            &self.nodes,
            children,
            0,
            &mut total,
            &mut Default::default(),
        );
        total.min(LIMIT)
    }
}

#[cfg(test)]
#[path = "../../tests/original/raster.rs"]
pub(crate) mod original_raster;

#[cfg(test)]
#[path = "../../tests/original/pdf_sharing.rs"]
pub(crate) mod original_pdf_sharing;
