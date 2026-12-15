//! Styles used for the series itself and for its legend key.
use super::*;
use crate::vector::{Cap, Join, Pen};

#[derive(Clone)]
pub(super) struct Line {
    pub color: Pixel,
    pub pen: Arc<Pen>,
}
impl Line {
    pub fn new(color: Pixel, width: f32) -> Self {
        Self {
            color,
            pen: Arc::new(Pen {
                width,
                ..Pen::default()
            }),
        }
    }

    pub fn round(color: Pixel, width: f32) -> Self {
        Self {
            color,
            pen: Arc::new(Pen {
                width,
                cap: Cap::Round,
                join: Join::Round,
                ..Pen::default()
            }),
        }
    }

    pub fn read(props: Option<&E<'_>>, theme: &style::Theme, fallback: Pixel) -> Option<Self> {
        let ln = props?.child("ln")?;
        let width = (ln.number("w").unwrap_or(12700.) / 12700.).clamp(0., 100.);
        let color = if ln.child("noFill").is_some() || width == 0. {
            EMPTY
        } else {
            draw::solid(ln, theme).unwrap_or(fallback)
        };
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
        let dash = draw::dash_pattern(&ln.get("prstDash"))
            .iter()
            .map(|v| v * width)
            .collect();
        Some(Self {
            color,
            pen: Arc::new(Pen {
                width,
                cap,
                join,
                dash,
                ..Pen::default()
            }),
        })
    }

    pub fn stroke(&self, out: &mut Vec<Node>, path: impl Into<Arc<Path>>) {
        if self.color[3] != 0 {
            out.push(Node::new(Kind::Stroke(
                path.into(),
                self.color.into(),
                self.pen.clone(),
            )));
        }
    }
    pub fn segment(&self, out: &mut Vec<Node>, a: Point, b: Point) {
        self.stroke(out, Path::polygon(&[a, b], false))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Symbol {
    None,
    Circle,
    Square,
    Diamond,
    Triangle,
    Cross,
    Plus,
    Star,
    Dash,
    Dot,
}

pub(super) struct Marker {
    pub symbol: Symbol,
    radius: f32,
    fill: Option<Pixel>,
    outline: Option<Line>,
}
impl Marker {
    pub fn read(ser: &E<'_>, index: usize, auto: bool, theme: &style::Theme, color: Pixel) -> Self {
        let mk = ser.child("marker");
        let symbols = [
            Symbol::Circle,
            Symbol::Square,
            Symbol::Diamond,
            Symbol::Triangle,
            Symbol::Cross,
            Symbol::Plus,
        ];
        let symbol = match mk.map(|m| m.get("symbol")).as_deref() {
            Some("none") => Symbol::None,
            Some("circle") => Symbol::Circle,
            Some("square") => Symbol::Square,
            Some("diamond") => Symbol::Diamond,
            Some("triangle") => Symbol::Triangle,
            Some("plus") => Symbol::Plus,
            Some("x") => Symbol::Cross,
            Some("star") => Symbol::Star,
            Some("dash") => Symbol::Dash,
            Some("dot") => Symbol::Dot,
            Some("" | "auto") => symbols[index % 6],
            _ if auto => symbols[index % 6],
            _ => Symbol::None,
        };
        let props = mk.and_then(|m| m.child("spPr"));
        Self {
            symbol,
            radius: mk.and_then(|m| m.num("size")).unwrap_or(5).clamp(3, 72) as f32 * 0.5,
            fill: props.and_then(|p| fill(p, theme)),
            outline: Line::read(props, theme, color),
        }
    }
    pub fn legend(&self) -> Self {
        Self {
            symbol: self.symbol,
            radius: 2.,
            fill: None,
            outline: None,
        }
    }
    pub fn draw(&self, out: &mut Vec<Node>, center: Point, color: Pixel) {
        let r = self.radius;
        let x = Point::new(r, 0.);
        let y = Point::new(0., r);
        let path = match self.symbol {
            Symbol::None => return,
            Symbol::Circle => Path::ellipse(center, r, r),
            Symbol::Dot => {
                let d = (r * 0.55).max(1.);
                Path::ellipse(center, d, d)
            }
            Symbol::Square => Path::rect(Rect::new(center.x - r, center.y - r, r * 2., r * 2.)),
            Symbol::Diamond => {
                Path::polygon(&[center - y, center + x, center + y, center - x], true)
            }
            Symbol::Triangle => Path::polygon(
                &[center - y, center + x + y * 0.85, center - x + y * 0.85],
                true,
            ),
            sym => {
                let mut path = Path::default();
                let mut arm = |v| {
                    path.mov(center - v);
                    path.line(center + v);
                };
                if sym != Symbol::Cross {
                    arm(x);
                }
                if matches!(sym, Symbol::Plus | Symbol::Star) {
                    arm(y);
                }
                if matches!(sym, Symbol::Cross | Symbol::Star) {
                    arm((x + y) * 0.75);
                    arm((x - y) * 0.75);
                }
                let ink = self.outline.as_ref().map_or(color, |l| l.color);
                Line::round(ink, (r * 0.35).max(1.)).stroke(out, path);
                return;
            }
        };
        painted(out, path, self.fill.unwrap_or(color), self.outline.as_ref());
    }
}

pub(super) fn painted(out: &mut Vec<Node>, path: Path, color: Pixel, outline: Option<&Line>) {
    let path = Arc::new(path);
    if color[3] != 0 {
        out.push(Node::fill(path.clone(), color))
    }
    if let Some(line) = outline {
        line.stroke(out, path);
    }
}

// Catmull-Rom interpolation with repeated endpoints. A gap is a separate
// path so it cannot contribute a tangent to the next run.
pub(super) fn curve(points: &[Point], smooth: bool) -> Path {
    if !smooth || points.len() < 2 {
        return Path::polygon(points, false);
    }
    let mut path = Path::default();
    path.mov(points[0]);
    for (i, pair) in points.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let prev = points[i.saturating_sub(1)];
        let next = points.get(i + 2).copied().unwrap_or(b);
        path.cubic(a + (b - prev) * (1. / 6.), b - (next - a) * (1. / 6.), b);
    }
    path
}

fn radial(angle: f32) -> Point {
    Point::new(angle.cos(), angle.sin())
}
fn arc(path: &mut Path, c: Point, r: f32, start: f32, sweep: f32) {
    let count = (sweep.abs() / FRAC_PI_2).ceil().clamp(1., 4.) as usize;
    let step = sweep / count as f32;
    let k = (4. / 3.) * (step * 0.25).tan();
    for i in 0..count {
        let a = radial(start + i as f32 * step) * r;
        let b = radial(start + (i + 1) as f32 * step) * r;
        path.cubic(c + a + a.normal() * k, c + b - b.normal() * k, c + b);
    }
}
pub(super) fn slice(c: Point, outer: f32, inner: f32, start: f32, sweep: f32) -> Path {
    let mut path = Path::default();
    let full = sweep >= TAU - 0.00001746;
    let p = c + radial(start) * outer;
    if inner > 0. || full {
        path.mov(p)
    } else {
        path.mov(c);
        path.line(p)
    }
    arc(&mut path, c, outer, start, sweep);
    if inner > 0. {
        let q = c + radial(start + sweep) * inner;
        if full {
            path.close();
            path.mov(q);
        } else {
            path.line(q);
        }
        arc(&mut path, c, inner, start + sweep, -sweep);
    }
    path.close();
    path
}
