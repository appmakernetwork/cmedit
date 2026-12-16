//! Shadings, coloured and uncoloured tiling patterns, and device colours.
use super::*;
use crate::formats::{
    image::{Image, Mode},
    pdf::function::Function,
};
mod mesh;

impl Engine<'_> {
    pub(super) fn paint(&mut self, f: &mut Frame, op: &[u8], args: &[Value]) {
        let stroke = op[0].is_ascii_uppercase();
        let prev = if stroke { &f.gs.stroke } else { &f.gs.fill };
        let space = match op {
            b"rg" | b"RG" => Arc::new(Space::Rgb),
            b"g" | b"G" => Arc::new(Space::Gray),
            b"k" | b"K" => Arc::new(Space::Cmyk),
            b"cs" | b"CS" => {
                let Some(v) = args.last() else { return };
                Arc::new(Space::read(self.file, &f.resources, v, &mut self.streams))
            }
            _ => prev.space.clone(),
        };
        let values: Vec<_> = args.iter().take(16).filter_map(Value::num).collect();
        let palette = if values.is_empty() {
            match *space {
                Space::Cmyk => space.pixel(&[0., 0., 0., 1.]),
                Space::Tint(..) => space.pixel(&[1.; 16]),
                _ => space.pixel(&[]),
            }
        } else {
            space.pixel(&values)
        };
        let brush = if matches!(*space, Space::Pattern(_)) && matches!(op, b"scn" | b"SCN") {
            let name = args.last().map_or("", Value::name);
            self.pattern(f, name, palette)
                .unwrap_or(Brush::Solid([0; 4]))
        } else {
            Brush::Solid(palette)
        };
        let target = if stroke {
            &mut f.gs.stroke
        } else {
            &mut f.gs.fill
        };
        *target = Paint {
            space,
            brush,
            alpha: target.alpha,
        }
    }
    fn pattern(&mut self, f: &Frame, name: &str, c: Pixel) -> Option<Brush> {
        let reference = self.resource(f, "Pattern", name).clone();
        let d = self.file.resolve(&reference);
        let transform = self.file.field(d, "Matrix").matrix();
        match self.file.field(d, "PatternType").int()? {
            1 => {
                let r = self.file.field(d, "BBox").rect()?;
                let w = self.file.field(d, "XStep").num().unwrap_or(r.w).abs();
                let h = self.file.field(d, "YStep").num().unwrap_or(r.h).abs();
                if w <= 0. || h <= 0. {
                    return None;
                }
                let stencil = self.file.field(d, "PaintType").int() == Some(2);
                let mut state = State::default();
                if stencil {
                    state.fill.brush = c.into();
                    state.stroke.brush = c.into()
                }
                let tile = self.subscene(reference.id()?, &f.resources, state, stencil, None)?;
                Some(Brush::Pattern {
                    transform,
                    tile: Rect::new(r.x, r.y, w, h),
                    items: Arc::new([tile.node]),
                })
            }
            2 => self.gradient(f, d.get("Shading"), transform),
            _ => None,
        }
    }
    fn gradient(&mut self, f: &Frame, source: &Value, transform: Matrix) -> Option<Brush> {
        let file = self.file;
        let d = file.resolve(source);
        let coords = file.field(d, "Coords");
        let kind = match file.field(d, "ShadingType").int()? {
            1 => return self.sample(f, d, transform),
            2 => {
                let [x, y, a, b] = coords.nums()?;
                GradientKind::Linear(Point::new(x, y), Point::new(a, b))
            }
            3 => {
                let [x, y, r, a, b, t] = coords.nums()?;
                GradientKind::Radial {
                    focal: Point::new(x, y),
                    inner: r,
                    center: Point::new(a, b),
                    radius: t,
                }
            }
            _ => return None,
        };
        let extend = file.field(d, "Extend");
        let spread = match (extend.at(0).flag(), extend.at(1).flag()) {
            (false, false) => Spread::None,
            (true, true) => Spread::Pad,
            (true, false) => Spread::PadStart,
            (false, true) => Spread::PadEnd,
        };
        let space = Space::read(file, &f.resources, d.get("ColorSpace"), &mut self.streams);
        let func = Function::read(file, d.get("Function"), &mut self.streams)?;
        let [a, b] = file.field(d, "Domain").nums().unwrap_or([0., 1.]);
        let n = 256;
        self.tokens = self.tokens.saturating_sub(n * (func.cost() + space.cost()));
        if self.exhausted() {
            return None;
        }
        let mut stops: Vec<(f32, Pixel)> = Vec::new();
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let c = space.pixel(&func.eval(&[a + (b - a) * t]));
            stops.push((t, c));
        }
        // Most shadings are a straight linear ramp.
        let (a, b) = (stops[0].1, stops[n].1);
        if stops.iter().all(|&(t, c)| {
            (0..4).all(|k| ((a[k] as f32 * (1. - t) + b[k] as f32 * t) - c[k] as f32).abs() <= 1.25)
        }) {
            stops = vec![(0., a), (1., b)]
        }
        Some(Brush::Gradient(Arc::new(Gradient {
            transform,
            kind,
            spread,
            stops: stops.into(),
        })))
    }
    fn sample(&mut self, f: &Frame, d: &Value, transform: Matrix) -> Option<Brush> {
        let file = self.file;
        let space = Space::read(file, &f.resources, d.get("ColorSpace"), &mut self.streams);
        let func = Function::read(file, d.get("Function"), &mut self.streams)?;
        let [x, a, y, b] = file.field(d, "Domain").nums().unwrap_or([0., 1., 0., 1.]);
        let m = file.field(d, "Matrix").matrix();
        if x == a || y == b {
            return None;
        }
        let n = 128.min(
            ((self.tokens as f32 / (func.cost() + space.cost()) as f32).sqrt() as usize).max(1),
        );
        self.tokens = self
            .tokens
            .saturating_sub(n * n * (func.cost() + space.cost()));
        self.pixels = self.pixels.checked_sub(n * n)?;
        let mut pixels = Vec::with_capacity(n * n);
        for j in 0..n {
            if (self.stop)() {
                return None;
            }
            for i in 0..n {
                let u = x + (a - x) * (i as f32 + 0.5) / n as f32;
                let v = y + (b - y) * (j as f32 + 0.5) / n as f32;
                pixels.push(space.pixel(&func.eval(&[u, v])))
            }
        }
        let img = Image {
            width: n,
            height: n,
            pixels,
            mode: Mode::Auto,
            x: 0,
            y: 0,
            zoom: 0,
            kind: "PDF shading",
        };
        Some(Brush::Sampled(
            Arc::new(img),
            transform * m * Rect::new(x, y, a - x, b - y).matrix(),
        ))
    }
    pub(super) fn shade(&mut self, f: &mut Frame, name: &str) {
        let Some(inv) = f.gs.m.inverse() else { return };
        let source = self.resource(f, "Shading", name).clone();
        let file = self.file;
        let d = file.resolve(&source);
        let bbox = file.field(d, "BBox").rect();
        let kind = file.field(d, "ShadingType").int().unwrap_or(0);
        let node = match kind {
            1..=3 => self.gradient(f, &source, Matrix::ID).map(|brush| {
                Node::fill(
                    Path::rect(bbox.unwrap_or_else(|| f.visible.map(inv))),
                    brush,
                )
            }),
            4..=7 => self.mesh(f, &source, kind),
            _ => None,
        };
        if let Some(n) = node {
            self.commands = self.commands.saturating_sub(1);
            let n = if let Some(r) = bbox
                && !matches!(kind, 1..=3)
            {
                clip(n, r)
            } else {
                n
            };
            f.push(n.at(f.gs.m), f.gs.fill.alpha)
        } else {
            self.warn("Unsupported PDF shading")
        }
    }
}
