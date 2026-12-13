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
    Fill(Arc<Path>, Brush, Rule),
    Stroke(Arc<Path>, Brush, Arc<Pen>),
    Image(Arc<Image>, bool),
    Group(Group),
}

#[derive(Debug, Clone)]
pub struct Node {
    pub op: Kind,
    pub m: Matrix,
    pub opacity: f32,
    pub blend: Blend,
}
impl Node {
    pub fn new(op: Kind) -> Self {
        Self {
            op,
            m: Matrix::ID,
            opacity: 1.,
            blend: Blend::Normal,
        }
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
    pub text: Arc<str>,
}
impl PageGlyph {
    pub fn at(mut self, m: Matrix) -> Self {
        self.bounds = self.bounds.map(m);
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
