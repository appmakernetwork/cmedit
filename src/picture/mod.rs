//! Full-resolution image editing. Vector drawings remain individually
//! addressable. Retouches keep pixel patches and turns store an inverse.
//! A save changes the saved state ID without collapsing the undo history.
mod crop;
pub(crate) mod font;
pub mod paint;
pub mod palette;
pub(crate) mod resize;
pub(crate) mod retouch;
mod transform;
use crate::{dialog::Field, formats::image::Image};
pub use crop::Frame;
pub(crate) use crop::{CropDrag, CropHit, crop_hit};
use std::{collections::VecDeque, sync::Arc};
pub(crate) use transform::scale;
pub use transform::{Plan, Product, Turn, Work};
pub type Pixel = [u8; 4];
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn distance(self, q: Self) -> f32 {
        (self.x - q.x).hypot(self.y - q.y)
    }
    pub fn lerp(self, b: Self, t: f32) -> Self {
        Self::new(self.x + (b.x - self.x) * t, self.y + (b.y - self.y) * t)
    }
    pub fn segment(self, a: Self, b: Self) -> f32 {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let t = ((self.x - a.x) * dx + (self.y - a.y) * dy) / (dx * dx + dy * dy).max(1e-9);
        self.distance(a.lerp(b, t.clamp(0., 1.)))
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Pen,
    Marker,
    Line,
    Arrow,
    Rect,
    Oval,
    Text,
    Number,
    Select,
    Erase,
    Crop,
    Blur,
    Pixelate,
    Clone,
    Heal,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Edit,
    Done,
    Pick(Tool),
    Turn(Turn),
    Resize,
    Undo,
    Redo,
    Source,
    ClearSource,
    Sample,
    Color,
    Size(i8),
    Fill,
    Apply,
    Cancel,
    Copy,
    Save,
    SaveAs,
    Delete,
    Duplicate,
    Swap,
    Bold,
    Italic,
    Mono,
    Kern,
    Palette,
    Fold,
    Slot(bool),
    Hue,
    Shade,
    Swatch(Pixel),
    Handle,
    Caption,
    Family(u8),
    Align(u8),
    Outline(u8),
    Stroke(i8),
    Spacing(i8),
    TextSize(i8),
    ResetText,
    ResetCrop,
    /// Step the next badge number, or type it with `NextNumber`.
    Number(i8),
    NextNumber,
    BadgeOutline(u8),
    BadgeStroke(i8),
    ResetNumber,
}
pub const TOOLS: &[(Tool, char, &str)] = &[
    (Tool::Pen, 'p', "Pen"),
    (Tool::Marker, 'm', "Mark"),
    (Tool::Line, 'l', "Line"),
    (Tool::Arrow, 'a', "Arrow"),
    (Tool::Rect, 'r', "Rect"),
    (Tool::Oval, 'o', "Oval"),
    (Tool::Text, 't', "Text"),
    (Tool::Number, 'n', "Num"),
    (Tool::Select, 'v', "Select"),
    (Tool::Erase, 'd', "Erase"),
    (Tool::Blur, 'b', "Blur"),
    (Tool::Pixelate, 'i', "Pixel"),
    (Tool::Clone, 's', "Clone"),
    (Tool::Heal, 'h', "Heal"),
    (Tool::Crop, 'x', "Crop"),
];
impl Tool {
    pub fn name(self) -> &'static str {
        if self == Self::Pixelate {
            return "Pixelate";
        }
        TOOLS.iter().find(|t| t.0 == self).unwrap().2
    }
    pub fn key(c: char) -> Option<Self> {
        TOOLS
            .iter()
            .find(|t| t.1 == c.to_ascii_lowercase())
            .map(|t| t.0)
    }
    /// Show a hover preview: a brush ring, or the number tool's stamp.
    pub(crate) fn hovers(self) -> bool {
        self.has_brush() || self == Self::Number
    }
    pub(crate) fn has_brush(self) -> bool {
        matches!(self, Self::Clone | Self::Heal | Self::Pen | Self::Marker)
    }
    pub fn retouch(self) -> bool {
        matches!(self, Self::Clone | Self::Heal | Self::Blur | Self::Pixelate)
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub color: Pixel,
    pub width: f32,
    pub size: f32,
    pub fill: bool,
    pub bold: bool,
    pub italic: bool,
    pub kern: bool,
    pub mono: bool,
    pub sans: bool,
    pub align: u8,
    pub outline: u8,
    pub stroke: i8,
    pub spacing: i16,
    /// The number tool's own outline and stroke, independent of text.
    pub badge_outline: u8,
    pub badge_stroke: i8,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            color: palette::SWATCHES[0],
            width: 3.,
            size: 18.,
            fill: false,
            bold: false,
            italic: false,
            kern: true,
            mono: false,
            sans: false,
            align: 0,
            outline: 0,
            stroke: 10,
            spacing: 0,
            badge_outline: 0,
            badge_stroke: 10,
        }
    }
}
impl Style {
    pub fn hex(&self) -> String {
        let [r, g, b, _] = self.color;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}
impl Style {
    pub(crate) fn preferences() -> Self {
        Self {
            bold: true,
            ..Default::default()
        }
    }
    pub(crate) fn decoded(self, den: usize) -> Self {
        let width = self.width / den.max(1) as f32;
        Self {
            width,
            size: 6. * width,
            ..self
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub tool: Tool,
    pub style: Style,
    pub points: Vec<Point>,
    pub text: String,
}
impl Shape {
    pub fn new(tool: Tool, style: Style, p: Point) -> Self {
        Self {
            tool,
            style,
            points: vec![p],
            text: String::new(),
        }
    }
    pub fn text_width(&self, line: &str, size: f32) -> f32 {
        let Some((f, ..)) = font::Font::styled(&self.style) else {
            return line.chars().count() as f32 * size;
        };
        let mut prev = None;
        line.chars()
            .map(|c| {
                let (k, w) = f.advance(prev, c, size, self.style.kern);
                prev = Some(c);
                k + w + size * self.style.spacing as f32 / 100.
            })
            .sum::<f32>()
            .max(0.)
    }
    pub fn align_offset(&self, line: &str, size: f32) -> f32 {
        if matches!(self.style.align, 0 | 3) {
            0.
        } else {
            self.text_width(line, size) * self.style.align as f32 * 0.5
        }
    }
    pub(super) fn justify_width(&self, size: f32) -> f32 {
        if self.style.align == 3 {
            self.text
                .split('\n')
                .map(|line| self.text_width(line, size))
                .fold(0., f32::max)
        } else {
            0.
        }
    }
    pub(super) fn word_gap(&self, line: &str, size: f32, width: f32, last: bool) -> f32 {
        if width == 0. || last {
            return 0.;
        }
        let n = line.matches(' ').count();
        if n > 0 {
            (width - self.text_width(line, size)).max(0.) / n as f32
        } else {
            0.
        }
    }
    pub fn caret(&self, mut index: usize) -> Point {
        let mut q = self.a();
        let mut lines = self.text.split('\n').peekable();
        while let Some(line) = lines.next() {
            let n = line.chars().count();
            if index <= n {
                let prefix = &line[..crate::buffer::byte_at(line, index)];
                let gap = self.word_gap(
                    line,
                    self.style.size,
                    self.justify_width(self.style.size),
                    lines.peek().is_none(),
                );
                q.x += self.text_width(prefix, self.style.size)
                    + gap * prefix.matches(' ').count() as f32
                    - self.align_offset(line, self.style.size);
                return q;
            }
            q.y += self.style.size * 1.18;
            index -= n + 1;
        }
        q
    }
    pub fn a(&self) -> Point {
        self.points[0]
    }
    pub fn b(&self) -> Point {
        *self.points.last().unwrap()
    }
    /// Constrain the draft and its final endpoint in source coordinates.
    /// Snap a line without changing its length. A box takes the larger side.
    fn constrained(&self, p: Point) -> Point {
        let a = self.a();
        let (dx, dy) = (p.x - a.x, p.y - a.y);
        match self.tool {
            Tool::Line | Tool::Arrow => {
                let step = std::f64::consts::FRAC_PI_4;
                let angle = ((dy as f64).atan2(dx as f64) / step).round_ties_even() * step;
                let len = (dx as f64).hypot(dy as f64);
                Point::new(
                    a.x + (len * angle.cos()) as f32,
                    a.y + (len * angle.sin()) as f32,
                )
            }
            Tool::Rect | Tool::Oval => {
                let side = dx.abs().max(dy.abs());
                Point::new(a.x + side.copysign(dx), a.y + side.copysign(dy))
            }
            _ => p,
        }
    }
    pub(crate) fn visible_drag(&self, scale: f32) -> bool {
        let (a, b) = (self.a(), self.b());
        match self.tool {
            Tool::Line | Tool::Arrow => a.distance(b) * scale >= 3.,
            Tool::Rect | Tool::Oval => (a.x - b.x).abs().min((a.y - b.y).abs()) * scale >= 2.,
            _ => true,
        }
    }
    pub fn extend(&mut self, p: Point) {
        self.drag_to(p, false, 1.);
    }
    pub(crate) fn drag_to(&mut self, p: Point, snap: bool, scale: f32) {
        let p = if snap { self.constrained(p) } else { p };
        if self.b() == p
            || matches!(self.tool, Tool::Pen | Tool::Marker) && self.b().distance(p) * scale < 0.5
        {
            return;
        }
        if self.points.len() > 1
            && !matches!(
                self.tool,
                Tool::Pen | Tool::Marker | Tool::Clone | Tool::Heal
            )
        {
            self.points[1] = p
        } else if self.points.len()
            < if matches!(self.tool, Tool::Clone | Tool::Heal) {
                retouch::MAX_POINTS
            } else {
                16384
            }
        {
            self.points.push(p)
        }
    }
    pub fn translate(&mut self, x: f32, y: f32) {
        for p in &mut self.points {
            p.x += x;
            p.y += y
        }
    }
    pub fn bounds(&self) -> (Point, Point) {
        let a = self.a();
        match self.tool {
            Tool::Text => {
                let w = self
                    .text
                    .split('\n')
                    .map(|s| self.text_width(s, self.style.size))
                    .fold(0f32, f32::max);
                let x = if self.style.align == 3 {
                    a.x
                } else {
                    a.x - w * self.style.align as f32 * 0.5
                };
                (
                    Point::new(x, a.y),
                    Point::new(
                        x + w,
                        a.y + self.text.split('\n').count() as f32 * self.style.size * 1.18,
                    ),
                )
            }
            Tool::Number => {
                let r = self.badge_radius(1.);
                (Point::new(a.x - r, a.y - r), Point::new(a.x + r, a.y + r))
            }
            _ => self.points.iter().fold((a, a), |(lo, hi), p| {
                (
                    Point::new(lo.x.min(p.x), lo.y.min(p.y)),
                    Point::new(hi.x.max(p.x), hi.y.max(p.y)),
                )
            }),
        }
    }
    pub fn hit(&self, p: Point) -> bool {
        let r = self.style.width * 0.5 + 4.;
        let (a, b) = self.bounds();
        if p.x < a.x - r || p.x > b.x + r || p.y < a.y - r || p.y > b.y + r {
            return false;
        }
        match self.tool {
            Tool::Rect if !self.style.fill => [p.x - a.x, b.x - p.x, p.y - a.y, b.y - p.y]
                .iter()
                .any(|v| v.abs() <= r),
            Tool::Pen | Tool::Marker | Tool::Line | Tool::Arrow => {
                self.a().distance(p) <= r
                    || self.points.windows(2).any(|w| p.segment(w[0], w[1]) <= r)
            }
            Tool::Oval => {
                let center = a.lerp(b, 0.5);
                let (x, y) = ((b.x - center.x).max(1.), (b.y - center.y).max(1.));
                let f = ((p.x - center.x) / x).hypot((p.y - center.y) / y);
                (self.style.fill && f <= 1.) || (f - 1.).abs() * x.min(y) <= r
            }
            _ => true,
        }
    }
}
#[derive(Debug, Clone)]
pub struct Patch {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub data: Vec<Pixel>,
}
#[derive(Debug)]
enum Change {
    Draw,
    Snapshot(Image),
    Pixels(Arc<retouch::Edits>),
    Turn(Turn),
}
#[derive(Debug)]
struct Step {
    name: &'static str,
    state: u64,
    change: Change,
    layers: Vec<Arc<Shape>>,
    expected: Option<Box<[std::sync::Weak<Shape>]>>,
    animation: Option<Box<crate::document::Animation>>,
    photo: Option<crate::document::photo::Photo>,
}
impl Step {
    fn bytes(&self) -> usize {
        // Charge both directions of the logical patch, as in the original
        // 64 MiB history policy. Keep just the side outside the live image.
        match &self.change {
            Change::Pixels(p) => 2 * p.bytes(),
            _ => 0,
        }
    }
    fn watch(&mut self, layers: &[Arc<Shape>]) {
        self.expected = Some(layers.iter().map(Arc::downgrade).collect());
    }
    fn matches(&self, layers: &[Arc<Shape>]) -> bool {
        self.expected.as_ref().is_none_or(|expected| {
            expected.len() == layers.len()
                && expected
                    .iter()
                    .zip(layers)
                    .all(|(a, b)| std::ptr::eq(a.as_ptr(), Arc::as_ptr(b)))
        })
    }
}
#[derive(Debug)]
pub struct Picture {
    pub editing: bool,
    pub tool: Tool,
    pub style: Style,
    pub secondary: Pixel,
    pub draft: Option<Shape>,
    pub text: Option<Field>,
    pub(crate) text_column: Option<usize>,
    pub selected: Option<usize>,
    pub replacing: Option<usize>,
    pub moving: Option<Point>,
    pub source: Option<Point>,
    pub pointer: Option<Point>,
    pub hover: Option<Point>,
    pub source_offset: Option<Point>,
    pub previous_tool: Tool,
    pub layers: Vec<Arc<Shape>>,
    pub(crate) strokes: VecDeque<retouch::Stroke>,
    pub(crate) stroke_id: u64,
    pub(crate) painting: Option<Arc<retouch::Stroke>>,
    pub generation: u64,
    pub overlay: u64,
    pub state: u64,
    saved: u64,
    counter: u64,
    pub written: bool,
    pub angle: i16,
    pub rotating: Option<(Point, i16)>,
    pub(crate) crop_drag: Option<CropDrag>,
    crop_dims: Option<(usize, usize)>,
    pub pointer_shape: &'static str,
    pub brush: usize,
    pub(crate) stroke_den: usize,
    pub source_pick: bool,
    pub cropping: bool,
    pub dragging: bool,
    pub(crate) drag_scale: f32,
    pub(crate) stroke_bounds: Option<(Point, Point)>,
    pub palette: bool,
    pub panel: palette::Panel,
    pub number: u32,
    history: VecDeque<Step>,
    future: Vec<Step>,
    retained: usize,
    snapshots: usize,
    history_trimmed: bool,
}
impl Default for Picture {
    fn default() -> Self {
        Self {
            editing: false,
            tool: Tool::Pen,
            style: Style::preferences(),
            secondary: [255; 4],
            draft: None,
            text: None,
            text_column: None,
            selected: None,
            replacing: None,
            moving: None,
            source: None,
            pointer: None,
            hover: None,
            source_offset: None,
            previous_tool: Tool::Pen,
            layers: vec![],
            strokes: VecDeque::new(),
            stroke_id: 0,
            painting: None,
            generation: 0,
            overlay: 0,
            state: 0,
            saved: 0,
            counter: 0,
            written: false,
            angle: 0,
            rotating: None,
            crop_drag: None,
            crop_dims: None,
            pointer_shape: "default",
            brush: 3,
            stroke_den: 1,
            source_pick: false,
            cropping: false,
            dragging: false,
            drag_scale: 1.,
            stroke_bounds: None,
            palette: true,
            panel: Default::default(),
            number: 1,
            history: VecDeque::new(),
            future: vec![],
            retained: 0,
            snapshots: 0,
            history_trimmed: false,
        }
    }
}
impl Picture {
    pub(crate) fn pinned(&self) -> bool {
        self.editing || self.written || !self.layers.is_empty() || self.depth() != (0, 0)
    }
    pub fn modified(&self) -> bool {
        self.state != self.saved || self.crop_pending()
    }
    pub(crate) fn crop_pending(&self) -> bool {
        let Some(shape) = self.draft.as_ref().filter(|_| self.cropping) else {
            return false;
        };
        let Some(dims) = self.crop_dims else {
            return true;
        };
        self.angle != 0 || Frame::from_shape(shape, 0).fit(dims).out_size() != dims
    }
    pub(crate) fn reset_crop(&mut self, dims: (usize, usize)) {
        self.angle = 0;
        self.rotating = None;
        self.dragging = false;
        self.crop_drag = None;
        self.crop_dims = Some(dims);
        let mut shape = Shape::new(Tool::Crop, self.style, Point::default());
        shape.extend(Point::new(dims.0 as f32, dims.1 as f32));
        self.draft = Some(shape);
        self.overlay += 1;
    }
    pub fn saved(&mut self) {
        self.saved = self.state;
        self.written = true
    }
    pub(crate) fn history_labels(&self) -> (Option<&'static str>, Option<&'static str>) {
        (
            self.history.back().map(|s| s.name),
            self.future.last().map(|s| s.name),
        )
    }
    pub fn depth(&self) -> (usize, usize) {
        (self.history.len(), self.future.len())
    }
    fn record(&mut self, name: &'static str, change: Change) {
        self.record_within(name, change, 64 * 1024 * 1024);
    }
    fn record_within(&mut self, name: &'static str, change: Change, budget: usize) {
        let step = Step {
            name,
            state: self.state,
            change,
            expected: None,
            animation: None,
            photo: None,
            layers: self.layers.clone(),
        };
        self.future.clear();
        self.retained += step.bytes();
        self.snapshots += usize::from(matches!(step.change, Change::Snapshot(_)));
        self.history.push_back(step);
        while self.history.len() > 1
            && (self.retained > budget || self.snapshots > 3 || self.history.len() > 2500)
        {
            self.history_trimmed = true;
            let step = self.history.pop_front().unwrap();
            self.retained -= step.bytes();
            self.snapshots -= usize::from(matches!(step.change, Change::Snapshot(_)))
        }
        self.counter += 1;
        self.state = self.counter;
        self.generation += 1;
    }
    pub fn undo(&mut self, img: &mut Image, redo: bool) -> String {
        self.undo_prepared(img, redo, None)
    }
    fn undo_prepared(&mut self, img: &mut Image, redo: bool, prepared: Option<Image>) -> String {
        self.apply_history(img, redo, prepared, None)
    }
    /// Promote each distinct drawing exactly once. A long undo trail can
    /// share thousands of handles to the same immutable shape.
    pub(crate) fn refine_vectors(&mut self, old: usize, new: usize, dims: (usize, usize)) {
        let scale = old as f32 / new as f32;
        let point = |p: &mut Point| {
            p.x *= scale;
            p.y *= scale;
        };
        let resize = |shape: &mut Shape| {
            shape.points.iter_mut().for_each(point);
            shape.style.width *= scale;
            shape.style.size *= scale;
        };
        let mut seen = std::collections::HashMap::new();
        for layer in self.layers.iter_mut().chain(
            self.history
                .iter_mut()
                .chain(&mut self.future)
                .flat_map(|s| s.layers.iter_mut()),
        ) {
            *layer = seen
                .entry(Arc::as_ptr(layer))
                .or_insert_with(|| {
                    let mut copy = (**layer).clone();
                    resize(&mut copy);
                    Arc::new(copy)
                })
                .clone();
        }
        if let Some(draft) = &mut self.draft {
            resize(draft);
        }
        for p in [
            &mut self.pointer,
            &mut self.source,
            &mut self.source_offset,
            &mut self.hover,
        ]
        .into_iter()
        .flatten()
        {
            point(p);
        }
        if self.crop_dims.is_some() {
            self.crop_dims = Some(dims);
        }
        self.stroke_den = new;
        self.generation += 1;
        self.overlay += 1;
    }
    pub(crate) fn swap_photo(
        &mut self,
        photo: &mut Option<Box<crate::document::photo::Photo>>,
        undo: bool,
    ) {
        let step = if undo {
            self.future.last_mut()
        } else {
            self.history.back_mut()
        };
        if let (Some(p), Some(old)) = (photo.as_deref_mut(), step.and_then(|s| s.photo.as_mut())) {
            std::mem::swap(p, old);
        }
    }
    pub(crate) fn update_photo(
        &mut self,
        photo: &mut Option<Box<crate::document::photo::Photo>>,
        work: Work,
        dims: (usize, usize),
    ) {
        if let Work::Patch(redo) | Work::History(redo, _) = work {
            self.swap_photo(photo, !redo);
        } else if let (Some(p), Some(step)) = (photo.as_deref_mut(), self.history.back_mut()) {
            step.photo = Some(*p);
            match work {
                Work::Resize(..) => {
                    let mut next = crate::document::photo::Photo::new(dims, 1);
                    next.failed = p.failed;
                    *p = next;
                }
                Work::Crop(_) => {
                    let full = |old: usize, n: usize| {
                        if n == old.div_ceil(p.den) {
                            old
                        } else {
                            n * p.den
                        }
                    };
                    p.full = (full(p.full.0, dims.0), full(p.full.1, dims.1));
                    p.crop = None;
                }
                Work::Rotate(Turn::Left | Turn::Right) => {
                    p.full = (p.full.1, p.full.0);
                    p.crop = None;
                }
                _ => {}
            }
        }
    }
    pub(crate) fn swap_animation(
        &mut self,
        animation: &mut Option<Box<crate::document::Animation>>,
        undo: bool,
    ) {
        let step = if undo {
            self.future.last_mut()
        } else {
            self.history.back_mut()
        };
        if let Some(step) = step
            && !matches!(step.change, Change::Draw)
        {
            std::mem::swap(animation, &mut step.animation);
        }
    }
    fn apply_history(
        &mut self,
        img: &mut Image,
        redo: bool,
        prepared: Option<Image>,
        pixels: Option<(Image, retouch::Edits)>,
    ) -> String {
        let change = if redo {
            self.future.last()
        } else {
            self.history.back()
        };
        if change.is_some_and(|step| !step.matches(&self.layers)) {
            return "Drawing history is out of sync".into();
        }
        self.cancel();
        self.selected = None;
        self.panel.revision += 1;
        let Some(mut step) = (if redo {
            self.future.pop()
        } else {
            self.history.pop_back()
        }) else {
            return if redo {
                "Nothing to redo"
            } else if self.history_trimmed {
                "Nothing to undo — older history was trimmed (2500 steps, 64 MiB, 3 snapshots)"
            } else {
                "Nothing to undo"
            }
            .into();
        };
        if let Change::Pixels(p) = &mut step.change {
            if let Some((image, patch)) = pixels {
                *img = image;
                *p = Arc::new(patch);
            } else if let Err(msg) = Arc::make_mut(p).swap(img) {
                if redo {
                    self.future.push(step)
                } else {
                    self.history.push_back(step)
                }
                return msg.into();
            }
        }
        if !redo {
            self.retained -= step.bytes();
            self.snapshots -= usize::from(matches!(step.change, Change::Snapshot(_)))
        }
        std::mem::swap(&mut step.layers, &mut self.layers);
        if step.expected.is_some() {
            step.watch(&self.layers);
        }
        std::mem::swap(&mut step.state, &mut self.state);
        match &mut step.change {
            Change::Snapshot(old) => std::mem::swap(old, img),
            Change::Turn(t) => {
                *img = prepared.unwrap_or_else(|| turn(img, *t));
                *t = t.inverse()
            }
            Change::Draw | Change::Pixels(_) => {}
        }
        let name = step.name;
        if redo {
            self.retained += step.bytes();
            self.snapshots += usize::from(matches!(step.change, Change::Snapshot(_)));
            self.history.push_back(step)
        } else {
            self.future.push(step)
        }
        self.generation += 1;
        format!("{name} {}", if redo { "redone" } else { "undone" })
    }
    pub fn cancel(&mut self) {
        self.hover = None;
        self.text = None;
        self.text_column = None;
        self.draft = None;
        self.cropping = false;
        self.angle = 0;
        self.rotating = None;
        self.crop_drag = None;
        self.crop_dims = None;
        self.pointer_shape = "default";
        self.source_pick = false;
        self.moving = None;
        self.dragging = false;
        self.stroke_bounds = None;
        if self.replacing.take().is_some() {
            self.generation += 1
        }
        self.overlay += 1;
    }
    pub fn pick(&mut self, t: Tool) -> String {
        let hover = self.hover;
        self.place_text();
        self.cancel();
        self.selected = None;
        if t.hovers() {
            self.hover = hover;
        }
        if t == Tool::Crop {
            self.previous_tool = self.tool
        }
        self.tool = t;
        if t == Tool::Crop {
            self.cropping = true;
            return "Crop: drag a frame or drag outside a corner to turn".into();
        }
        if t == Tool::Heal && self.source.is_none() {
            return "Heal: auto — drag over a spot".into();
        }
        if t == Tool::Clone && self.source.is_none() {
            return "Clone — Alt+click sets the source".into();
        }
        format!("{} — drag to draw", t.name())
    }
    pub fn place_text(&mut self) {
        if let Some(field) = self.text.take()
            && let Some(mut draft) = self.draft.take()
        {
            draft.text = field.text;
            self.place(draft)
        }
    }
    pub fn place(&mut self, shape: Shape) {
        if shape.tool == Tool::Text && shape.text.trim().is_empty() {
            if let Some(i) = self.replacing.take() {
                self.delete(i);
            }
            self.cancel();
            return;
        }
        if let Some(i) = self.replacing.take().filter(|&i| i < self.layers.len()) {
            if *self.layers[i] == shape {
                self.cancel();
                return;
            }
            self.record("Change drawing", Change::Draw);
            self.layers[i] = Arc::new(shape);
        } else if self.layers.len() < 2000 {
            if shape.tool == Tool::Number
                && let Ok(n) = shape.text.parse::<u32>()
            {
                self.number = self.number.max(n.saturating_add(1));
            }
            let name = if shape.tool == Tool::Number {
                "Number"
            } else {
                shape.tool.name()
            };
            self.record(name, Change::Draw);
            self.layers.push(Arc::new(shape))
        }
        self.cancel()
    }
    pub fn hit(&self, p: Point) -> Option<usize> {
        self.layers.iter().rposition(|s| s.hit(p))
    }
    pub fn delete(&mut self, i: usize) {
        if i < self.layers.len() {
            self.record("Remove drawing", Change::Draw);
            self.layers.remove(i);
            self.selected = None;
            self.cancel()
        }
    }
    pub fn change_selected(&mut self, action: Action) {
        if let Some(i) = self.selected
            && let Some(s) = self.layers.get(i)
        {
            let mut shape = (**s).clone();
            if action == Action::Duplicate {
                shape.translate(12., 12.);
                self.place(shape);
                self.selected = self.layers.len().checked_sub(1);
                return;
            }
            if action == Action::Delete {
                self.delete(i);
                return;
            }
            shape.style = self.style;
            self.replacing = Some(i);
            self.place(shape);
        }
    }
    pub fn flattened(&self, img: &Image) -> Image {
        let mut out = img.clone();
        let mut canvas = paint::Canvas::new(&mut out);
        for s in &self.layers {
            canvas.shape(s, None)
        }
        out
    }
}
use transform::turn;

#[cfg(test)]
#[path = "../../tests/original/transform.rs"]
pub(crate) mod original_transform;

#[cfg(test)]
#[path = "../../tests/original/annotation.rs"]
pub(crate) mod original_annotation;
