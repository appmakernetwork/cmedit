use super::*;
use crate::formats::pdf::color::Space as ColorSpace;
pub(in crate::formats::pdf) type Space = ColorSpace;

#[derive(Clone)]
pub(in crate::formats::pdf) struct Paint {
    pub space: Arc<Space>,
    pub brush: Brush,
    pub alpha: f32,
}
impl Default for Paint {
    fn default() -> Self {
        Self {
            space: Arc::new(Space::Gray),
            brush: BLACK.into(),
            alpha: 1.,
        }
    }
}
impl Paint {
    /// Patterns are anchored in the stream's initial coordinate system.
    pub fn at(&self, m: Matrix) -> Brush {
        match &self.brush {
            Brush::Solid(c) => Brush::Solid(*c),
            Brush::Sampled(img, transform) => {
                Brush::Sampled(img.clone(), m.inverse().unwrap_or_default() * *transform)
            }
            Brush::Gradient(g) => Brush::Gradient(Arc::new(Gradient {
                transform: m.inverse().unwrap_or_default() * g.transform,
                ..(**g).clone()
            })),
            Brush::Pattern {
                transform,
                tile,
                items,
            } => Brush::Pattern {
                transform: m.inverse().unwrap_or_default() * *transform,
                tile: *tile,
                items: items.clone(),
            },
        }
    }
    pub fn color(&self) -> Option<Pixel> {
        if let Brush::Solid(c) = self.brush {
            Some(c)
        } else {
            None
        }
    }
}
#[derive(Clone)]
pub(in crate::formats::pdf) struct State {
    pub m: Matrix,
    pub fill: Paint,
    pub stroke: Paint,
    pub pen: Pen,
    pub blend: Blend,
    pub mask: Option<(Arc<[Node]>, bool)>,
    pub font: Option<Arc<PdfFont>>,
    pub size: f32,
    pub rise: f32,
    pub horiz: f32,
    pub leading: f32,
    pub tracking: f32,
    pub word: f32,
    pub mode: u8,
}
impl Default for State {
    fn default() -> Self {
        Self {
            m: Matrix::ID,
            fill: Paint::default(),
            stroke: Paint::default(),
            pen: Pen {
                miter: 10.,
                ..Pen::default()
            },
            blend: Blend::Normal,
            mask: None,
            font: None,
            size: 12.,
            rise: 0.,
            horiz: 1.,
            leading: 0.,
            tracking: 0.,
            word: 0.,
            mode: 0,
        }
    }
}
impl State {
    pub fn set_cap(&mut self, n: f32) {
        self.pen.cap = match n as u8 {
            1 => Cap::Round,
            2 => Cap::Square,
            _ => Cap::Butt,
        }
    }
    pub fn set_join(&mut self, n: f32) {
        self.pen.join = match n as u8 {
            1 => Join::Round,
            2 => Join::Bevel,
            _ => Join::Miter,
        }
    }
    pub fn dashes(&mut self, a: &Value, b: &Value) {
        let dash: Vec<_> = a.array().iter().take(64).filter_map(Value::num).collect();
        self.pen.dash = if dash.iter().any(|&v| v < 0.) || dash.iter().all(|&v| v == 0.) {
            Arc::default()
        } else {
            dash.into()
        };
        self.pen.offset = b.num().unwrap_or(0.);
    }
    pub fn wrap(&self, mut n: Node, alpha: f32) -> Node {
        if self.mask.is_some() {
            n = Node::new(Kind::Group(Group {
                children: Arc::new([n]),
                mask: self.mask.clone(),
                ..Default::default()
            }))
        }
        n.blend = self.blend;
        n.alpha(alpha)
    }
}

pub(in crate::formats::pdf) struct Frame {
    pub resources: Value,
    pub gs: State,
    pub visible: Rect,
    /// Local content coordinates to page points. A repeating tile's
    /// final size depends on the paint, so only absolute image caps apply.
    pub to_scene: Option<Matrix>,
    pub nodes: Vec<Node>,
    pub glyphs: Vec<text::Span>,
    pub marked: Vec<bool>,
    pub saved: Vec<(State, usize)>,
    pub overflow: usize,
    pub stencil: bool,
    pub path: Path,
    pub pos: Point,
    pub start: Point,
    pub pending: Option<Rule>,
    pub clips: Vec<(usize, Arc<[Node]>)>,
    pub tm: Matrix,
    pub line: Matrix,
    pub text_clip: Vec<Node>,
}
impl Frame {
    pub fn new(resources: Value, gs: State, visible: Rect) -> Self {
        Self {
            resources,
            gs,
            visible,
            to_scene: None,
            nodes: vec![],
            glyphs: vec![],
            saved: vec![],
            overflow: 0,
            marked: vec![],
            stencil: false,
            path: Path::default(),
            pos: Point::default(),
            start: Point::default(),
            pending: None,
            clips: vec![],
            tm: Matrix::ID,
            line: Matrix::ID,
            text_clip: vec![],
        }
    }
    pub fn hidden(&self) -> usize {
        usize::from(self.marked.last() == Some(&true))
    }
    pub fn push(&mut self, node: Node, alpha: f32) {
        self.nodes.push(self.gs.wrap(node, alpha))
    }
    pub fn clip(&mut self, clip: impl Into<Arc<[Node]>>) {
        if self.clips.len() < 32 {
            self.clips.push((self.nodes.len(), clip.into()))
        }
    }
    pub fn unclip(&mut self, depth: usize) {
        while self.clips.len() > depth {
            let (index, clip) = self.clips.pop().unwrap();
            let nodes = self.nodes.split_off(index);
            if !nodes.is_empty() {
                self.nodes.push(Node::new(Kind::Group(Group {
                    children: nodes.into(),
                    clip: Some(clip),
                    ..Default::default()
                })))
            }
        }
    }
    fn close(&mut self) {
        self.path.close();
        self.pos = self.start
    }
    pub fn path_op(&mut self, op: &[u8], args: &[Value]) -> Option<()> {
        self.pos = match op {
            b"m" => {
                let [x, y] = nums(args)?;
                self.start = Point::new(x, y);
                self.path.mov(self.start);
                self.start
            }
            b"l" => {
                let [x, y] = nums(args)?;
                let p = Point::new(x, y);
                self.path.line(p);
                p
            }
            b"c" => {
                let [x, y, a, b, u, v] = nums(args)?;
                let p = Point::new(u, v);
                self.path.cubic(Point::new(x, y), Point::new(a, b), p);
                p
            }
            b"v" => {
                let [x, y, u, v] = nums(args)?;
                let p = Point::new(u, v);
                self.path.cubic(self.pos, Point::new(x, y), p);
                p
            }
            b"y" => {
                let [x, y, u, v] = nums(args)?;
                let p = Point::new(u, v);
                self.path.cubic(Point::new(x, y), p, p);
                p
            }
            b"re" => {
                let [x, y, w, h] = nums(args)?;
                self.start = Point::new(x, y);
                self.path.0.extend(Path::rect(Rect::new(x, y, w, h)).0);
                self.start
            }
            _ => {
                self.close();
                self.start
            }
        };
        Some(())
    }
    pub fn draw_path(&mut self, op: &[u8]) {
        if matches!(op, b"s" | b"b" | b"b*") {
            self.close()
        }
        let path = Arc::new(std::mem::take(&mut self.path));
        let m = self.gs.m;
        if !path.0.is_empty() {
            let fill = matches!(op, b"f" | b"f*" | b"F" | b"b" | b"b*" | b"B" | b"B*");
            let stroke = matches!(op, b"s" | b"S" | b"b" | b"b*" | b"B" | b"B*");
            let rule = if op.ends_with(b"*") {
                Rule::EvenOdd
            } else {
                Rule::Nonzero
            };
            if fill {
                let n = Node::new(Kind::Fill(path.clone(), self.gs.fill.at(m), rule)).at(m);
                self.push(n, self.gs.fill.alpha)
            }
            if stroke {
                let n = Node::new(Kind::Stroke(
                    path.clone(),
                    self.gs.stroke.at(m),
                    Arc::new(self.gs.pen.clone()),
                ))
                .at(m);
                self.push(n, self.gs.stroke.alpha)
            }
        }
        if let Some(rule) = self.pending.take() {
            self.clip(vec![Node::new(Kind::Fill(path, WHITE.into(), rule)).at(m)])
        }
    }
}
