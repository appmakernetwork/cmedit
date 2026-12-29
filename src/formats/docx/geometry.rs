//! ECMA-376 DrawingML geometry. The preset table contains the original
//! formulas and paths, including their adjustment handles. Document values
//! are evaluated at the requested dimensions with bounded work.
use super::node::Element as E;
use crate::vector::{Path, Point, Rect};
use std::{
    collections::HashMap,
    f64::consts::{FRAC_PI_2, TAU},
    sync::OnceLock,
};
const PRESETS: &str = include_str!("../../../assets/docx-presets.txt");
const EMU: f64 = 12700.;
const ANGLE: f64 = TAU / 21_600_000.;
type Entry = [&'static str; 4];
fn table() -> &'static HashMap<&'static str, Entry> {
    static INDEX: OnceLock<HashMap<&'static str, Entry>> = OnceLock::new();
    INDEX.get_or_init(|| {
        PRESETS
            .lines()
            .filter_map(|row| {
                let mut p = row.split('\t');
                Some((p.next()?, [p.next()?, p.next()?, p.next()?, p.next()?]))
            })
            .collect()
    })
}
pub(super) fn known(name: &str) -> bool {
    table().contains_key(name)
}
pub struct Layer {
    pub path: Path,
    pub fill: Option<f32>,
    pub stroke: bool,
}
fn clean(n: f64) -> f64 {
    if n.is_finite() {
        n.clamp(-1e15, 1e15)
    } else {
        0.
    }
}
struct Guides {
    values: HashMap<String, f64>,
    width: f64,
    height: f64,
    w: f32,
    h: f32,
}
impl Guides {
    fn new(w: f32, h: f32, a: f64, b: f64) -> Self {
        Self {
            w,
            h,
            width: if a > 0. { a } else { w as f64 * EMU },
            height: if b > 0. { b } else { h as f64 * EMU },
            values: HashMap::new(),
        }
    }
    fn get(&self, s: &str) -> f64 {
        if s.len() > 96 {
            return 0.;
        }
        if let Some(&x) = self.values.get(s) {
            return x;
        }
        let w = self.width;
        let h = self.height;
        match s {
            "t" | "l" => 0.,
            "w" | "r" => w,
            "h" | "b" => h,
            "hc" => w * 0.5,
            "vc" => h * 0.5,
            "ss" => w.min(h),
            "ls" => w.max(h),
            _ => {
                if let Some((multiple, frac)) = s.split_once("cd") {
                    let n = frac.parse::<u32>().unwrap_or(0).max(1);
                    return multiple.parse::<u32>().unwrap_or(1) as f64 * 21600000. / n as f64;
                }
                if let Some((dim, n)) = s.split_once('d')
                    && let Ok(d) = n.parse::<u32>()
                    && d > 0
                {
                    return match dim {
                        "w" => w,
                        "h" => h,
                        "ss" => w.min(h),
                        _ => 0.,
                    } / d as f64;
                }
                clean(s.parse().unwrap_or(0.))
            }
        }
    }
    fn eval(&self, f: &str) -> f64 {
        if f.len() > 512 {
            return 0.;
        }
        let mut it = f.split_ascii_whitespace();
        let op = it.next().unwrap_or("");
        let mut v = || self.get(it.next().unwrap_or(""));
        let (x, y, z) = (v(), v(), v());
        clean(match op {
            "*/" => x * y / z,
            "+-" => x + y - z,
            "+/" => (x + y) / z,
            "?:" => {
                if x > 0. {
                    y
                } else {
                    z
                }
            }
            "abs" => x.abs(),
            "at2" => y.atan2(x) / ANGLE,
            "cat2" => x * z.atan2(y).cos(),
            "sat2" => x * z.atan2(y).sin(),
            "cos" => x * (y * ANGLE).cos(),
            "sin" => x * (y * ANGLE).sin(),
            "tan" => x * (y * ANGLE).tan(),
            "max" => x.max(y),
            "min" => x.min(y),
            "mod" => x.hypot(y).hypot(z),
            "pin" => {
                if y < x {
                    x
                } else {
                    y.min(z)
                }
            }
            "sqrt" => x.max(0.).sqrt(),
            "val" => x,
            _ => self.get(op),
        })
    }
    fn add(&mut self, key: &str, formula: &str) {
        if key.len() <= 96 && self.values.len() < 512 {
            let value = self.eval(formula);
            self.values.insert(key.into(), value);
        }
    }
    fn defs(&mut self, s: &str) {
        for def in s.split(';').take(512) {
            if let Some((k, v)) = def.split_once(' ') {
                self.add(k, v)
            }
        }
    }
    fn apply(&mut self, e: &E<'_>, name: &str) {
        if let Some(list) = e.child(name) {
            for g in list.all("gd").take(512) {
                self.add(&g.attr("name"), &g.attr("fmla"))
            }
        }
    }
    fn point(&self, x: &str, y: &str) -> Point {
        let axis =
            |value: f64, full: f64, size: f32| (clean(value / full) as f32).clamp(-64., 64.) * size;
        Point::new(
            axis(self.get(x), self.width, self.w),
            axis(self.get(y), self.height, self.h),
        )
    }
    fn path(&self, commands: &str, left: &mut usize) -> Path {
        let mut tokens = commands.split_ascii_whitespace();
        let mut current = Point::default();
        let mut start = current;
        let mut out = Path::default();
        while let Some(op) = tokens.next() {
            if *left == 0 {
                break;
            }
            let mut pt = || self.point(tokens.next().unwrap_or(""), tokens.next().unwrap_or(""));
            let n = out.0.len();
            match op {
                "M" => {
                    current = pt();
                    start = current;
                    out.mov(current)
                }
                "L" => {
                    current = pt();
                    out.line(current)
                }
                "Q" => {
                    let a = pt();
                    let b = pt();
                    out.cubic(
                        current + (a - current) * (2. / 3.),
                        b + (a - b) * (2. / 3.),
                        b,
                    );
                    current = b
                }
                "C" => {
                    let a = pt();
                    let b = pt();
                    current = pt();
                    out.cubic(a, b, current)
                }
                "A" => {
                    let r = pt();
                    let angle = self.get(tokens.next().unwrap_or("")) * ANGLE;
                    let swing = self.get(tokens.next().unwrap_or("")) * ANGLE;
                    current = arc(&mut out, current, r, angle, swing);
                }
                "Z" => {
                    out.close();
                    current = start
                }
                _ => break,
            }
            // Each arc may expand into multiple cubics. Never return
            // part of a command if the whole arc does not fit.
            if out.0.len() - n > *left {
                out.0.truncate(n);
                *left = 0;
                break;
            }
            *left = left.saturating_sub((out.0.len() - n).max(1));
        }
        out
    }
}
pub(super) fn arc(path: &mut Path, p: Point, r: Point, start: f64, sweep: f64) -> Point {
    let (rx, ry) = (r.x.abs() as f64, r.y.abs() as f64);
    if rx < 0.0001 || ry < 0.0001 || sweep.abs() < 1e-9 {
        return p;
    }
    let param = |theta: f64| {
        let t = theta.rem_euclid(TAU);
        let a = (rx * t.sin()).atan2(ry * t.cos()).rem_euclid(TAU);
        theta - t
            + if t < 1e-12 {
                0.
            } else if TAU - t < 1e-12 {
                TAU
            } else {
                a
            }
    };
    let t = param(start);
    let dt = (param(start + sweep.clamp(-TAU, TAU)) - t).clamp(-TAU, TAU);
    let count = ((dt.abs() / FRAC_PI_2 - 1e-8).ceil() as usize).clamp(1, 16);
    let step = dt / count as f64;
    let k = (4. / 3. * (step * 0.25).tan()) as f32;
    let at = |a: f64| Point::new((rx * a.cos()) as f32, (ry * a.sin()) as f32);
    let tangent = |a: f64| Point::new((-rx * a.sin()) as f32, (ry * a.cos()) as f32);
    let center = p - at(t);
    let mut cur = p;
    for i in 0..count {
        let a = t + i as f64 * step;
        let b = a + step;
        let point = center + at(b);
        path.cubic(cur + tangent(a) * k, point - tangent(b) * k, point);
        cur = point
    }
    cur
}
pub fn paths(shape: &E<'_>, w: f32, h: f32) -> (Vec<Layer>, Rect) {
    let full = Rect::new(0., 0., w, h);
    let mut output = vec![];
    let mut left = 4096;
    if let Some(c) = shape.child("custGeom")
        && let Some(list) = c.child("pathLst")
    {
        for path in list.all("path").take(128) {
            if left == 0 {
                break;
            }
            let mut guides = Guides::new(
                w,
                h,
                path.number("w").unwrap_or(0.) as f64,
                path.number("h").unwrap_or(0.) as f64,
            );
            guides.apply(c, "avLst");
            guides.apply(c, "gdLst");
            let mut s = String::new();
            for cmd in path.children.iter().take(left) {
                let mut field = |v: &str| {
                    s.push_str(
                        if v.is_empty() || v.len() > 96 || v.contains(char::is_whitespace) {
                            "0"
                        } else {
                            v
                        },
                    );
                    s.push(' ')
                };
                match cmd.name {
                    "arcTo" => {
                        field("A");
                        for k in ["wR", "hR", "stAng", "swAng"] {
                            field(&cmd.attr(k))
                        }
                    }
                    "close" => field("Z"),
                    k => {
                        let (op, count) = match k {
                            "moveTo" => ("M", 1),
                            "lnTo" => ("L", 1),
                            "quadBezTo" => ("Q", 2),
                            "cubicBezTo" => ("C", 3),
                            _ => continue,
                        };
                        field(op);
                        for q in cmd.all("pt").take(count) {
                            field(&q.attr("x"));
                            field(&q.attr("y"))
                        }
                    }
                }
            }
            output.push(Layer {
                path: guides.path(&s, &mut left),
                fill: (path.attr("fill") != "none").then_some(0.),
                stroke: !matches!(path.attr("stroke").as_ref(), "0" | "false"),
            })
        }
        return (output, full);
    }
    let preset = shape.child("prstGeom");
    let name = preset.map(|e| e.attr("prst")).unwrap_or_default();
    let Some(&[defaults, vars, text, parts]) = table().get(name.as_ref()) else {
        return (
            vec![Layer {
                path: Path::rect(full),
                fill: Some(0.),
                stroke: true,
            }],
            full,
        );
    };
    let env = |a, b| {
        let mut g = Guides::new(w, h, a, b);
        g.defs(defaults);
        if let Some(e) = preset {
            g.apply(e, "avLst")
        }
        g.defs(vars);
        g
    };
    let g = env(0., 0.);
    let rect = if let [l, t, r, b] = text.split_ascii_whitespace().collect::<Vec<_>>()[..] {
        Rect::points([g.point(l, t), g.point(r, b)]).unwrap_or(full)
    } else {
        full
    };
    for part in parts.split(';').filter(|p| !p.is_empty()) {
        let mut tokens = part.splitn(5, ' ');
        let mut n = || {
            tokens
                .next()
                .and_then(|t| t.parse::<f64>().ok())
                .unwrap_or(0.)
        };
        let (a, b) = (n(), n());
        let fill = match tokens.next() {
            Some("None") => None,
            Some("Darken") => Some(-0.4),
            Some("DarkenLess") => Some(-0.2),
            Some("Lighten") => Some(0.4),
            Some("LightenLess") => Some(0.2),
            _ => Some(0.),
        };
        let stroke = tokens.next() == Some("1");
        let cmds = tokens.next().unwrap_or("");
        let path = if a > 0. || b > 0. {
            env(a, b).path(cmds, &mut left)
        } else {
            g.path(cmds, &mut left)
        };
        output.push(Layer { path, fill, stroke })
    }
    (output, rect)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_presets_have_bounded_finite_paths() {
        assert_eq!(table().len(), 130);
        for name in table().keys() {
            let xml = format!("<spPr><prstGeom prst='{name}'/></spPr>");
            let obj = super::super::node::tree(&xml).unwrap();
            for (w, h) in [(120., 42.), (8., 130.)] {
                let (layers, rect) = paths(&obj, w, h);
                assert!(rect.w.is_finite() && rect.h.is_finite());
                assert!(layers.iter().any(|l| !l.path.0.is_empty()), "{name}");
                for l in layers {
                    assert!(l.path.0.len() <= 4100);
                    assert!(l.path.bounds().is_some(), "{name}")
                }
            }
        }
    }
    #[test]
    fn guides_and_full_ellipse() {
        let env = Guides::new(45., 60., 0., 0.);
        assert_eq!(env.eval("*/ 1 1 0"), 0.);
        assert_eq!(env.eval("pin 0 999 10"), 10.);
        assert_eq!(env.eval("sqrt -5"), 0.);
        assert_eq!(env.eval("mod 3 0 4"), 5.);
        let mut path = Path::default();
        let start = Point::new(90., 10.);
        let end = arc(&mut path, start, Point::new(45., 10.), 0., TAU);
        assert!((start - end).length() < 0.001);
        assert_eq!(path.0.len(), 4)
    }
}

#[cfg(test)]
#[path = "../../../tests/original/word_presets.rs"]
pub(crate) mod original_word_presets;
