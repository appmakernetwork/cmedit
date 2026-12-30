use super::*;
use values::{alpha, angle};

pub(super) fn region(e: &Element, st: &Style<'_>, bbox: Rect, local: bool) -> Rect {
    let pos = |k: &str, origin: f32, w: f32, base: f32| {
        length(e.get(k), if local { 1. } else { base }, st.em)
            .map_or(origin - 0.1 * w, |n| if local { origin + n * w } else { n })
    };
    let extent = |k: &str, w: f32, base: f32| {
        length(e.get(k), if local { 1. } else { base }, st.em)
            .map_or(1.2 * w, |n| if local { n * w } else { n })
    };
    Rect::new(
        pos("x", bbox.x, bbox.w, st.size.x),
        pos("y", bbox.y, bbox.h, st.size.y),
        extent("width", bbox.w, st.size.x),
        extent("height", bbox.h, st.size.y),
    )
}
fn value_or(e: &Element, k: &str, default: f32) -> f32 {
    path::number(&mut e.get(k)).unwrap_or(default)
}
fn matrix(kind: &str, value: &str) -> Option<[f32; 20]> {
    let mut m = [0.; 20];
    m[18] = 1.;
    let v = path::list(value, 21);
    match kind {
        "matrix" | "" => {
            m[0] = 1.;
            m[6] = 1.;
            m[12] = 1.;
            return Some(v.try_into().unwrap_or(m));
        }
        "saturate" => {
            let sat = v.first().copied().unwrap_or(1.).max(0.);
            for row in 0..3 {
                for (col, k) in [0.213, 0.715, 0.072].into_iter().enumerate() {
                    m[row * 5 + col] = k * (1. - sat) + if row == col { sat } else { 0. }
                }
            }
        }
        "hueRotate" => {
            let (s, c) = angle(value).unwrap_or(0.).sin_cos();
            for (i, d) in [
                -0.213, -0.715, 0.928, 0.143, 0.140, -0.283, -0.787, 0.715, 0.072,
            ]
            .into_iter()
            .enumerate()
            {
                let (row, col) = (i / 3, i % 3);
                let lum = [0.213, 0.715, 0.072][col];
                m[row * 5 + col] = lum * (1. - c) + (if col == row { c } else { 0. }) + d * s;
            }
        }
        "luminanceToAlpha" => m[15..19].copy_from_slice(&[0.2125, 0.7154, 0.0721, 0.]),
        _ => return None,
    }
    Some(m)
}
fn transfer(e: &Element) -> [u8; 256] {
    let vals = path::list(e.get("tableValues"), 1024);
    let n = vals.len();
    let (slope, intercept) = (value_or(e, "slope", 1.), value_or(e, "intercept", 0.));
    let (a, b, k) = (
        value_or(e, "amplitude", 1.),
        value_or(e, "exponent", 1.),
        value_or(e, "offset", 0.),
    );
    std::array::from_fn(|i| {
        let t = i as f32 / 255.;
        let y = match e.get("type") {
            "table" if n > 0 => {
                let f = t * (n - 1) as f32;
                let q = f as usize;
                let r = f - q as f32;
                vals[q] * (1. - r) + vals[(q + 1).min(n - 1)] * r
            }
            "discrete" if n > 0 => vals[((n as f32 * t) as usize).min(n - 1)],
            "linear" => slope * t + intercept,
            "gamma" => a * t.powf(b) + k,
            _ => t,
        };
        (255. * y).round() as u8
    })
}
fn function(name: &str, value: &str, st: &Style<'_>) -> Option<Primitive> {
    let mut v = value;
    let n = path::number(&mut v).unwrap_or(1.) * if v == "%" { 0.01 } else { 1. };
    Some(match name {
        "blur" => Primitive::Blur(Point::new(st.d(value), st.d(value))),
        "saturate" => Primitive::Matrix(matrix("saturate", &n.to_string())?),
        "grayscale" => Primitive::Matrix(matrix("saturate", &(1. - n).to_string())?),
        "hue-rotate" => Primitive::Matrix(matrix("hueRotate", value)?),
        "drop-shadow" => {
            let mut pos = vec![];
            let mut c = st.current;
            for word in value.split_ascii_whitespace().take(8) {
                if let Some(value) = length(word, st.diag(), st.em) {
                    pos.push(value)
                } else if let Some(pixel) = color(word, c) {
                    c = pixel
                }
            }
            let r = pos.get(2).copied().unwrap_or(0.);
            Primitive::Shadow(Point::new(*pos.first()?, *pos.get(1)?), Point::new(r, r), c)
        }
        "brightness" | "contrast" | "invert" | "opacity" => {
            let mut m = [0.; 20];
            m[18] = 1.;
            let (k, b) = match name {
                "contrast" => (n, (1. - n) * 0.5),
                "invert" => (1. - 2. * n, n),
                "opacity" => {
                    m[18] = n;
                    (1., 0.)
                }
                _ => (n, 0.),
            };
            for r in 0..3 {
                m[r * 6] = k;
                m[r * 5 + 4] = b
            }
            Primitive::Matrix(m)
        }
        _ => return None,
    })
}
fn previous(n: usize) -> Source {
    n.checked_sub(1).map_or(Source::Graphic, Source::Result)
}

impl<'a> Builder<'a, '_, '_> {
    pub(super) fn filter_chain(
        &mut self,
        mut value: &str,
        st: &Style<'a>,
        bbox: Rect,
    ) -> Option<Vec<Filter>> {
        let mut chain = vec![];
        if !value.starts_with("url(") {
            while !value.trim().is_empty() && chain.len() < 32 {
                let (name, rest) = value.trim().split_once('(')?;
                let (args, tail) = rest.split_once(')')?;
                value = tail;
                let Some(op) = function(name.trim(), args.trim(), st) else {
                    self.work.warn("Unsupported CSS filter");
                    return Some(vec![]);
                };
                chain.push(Filter {
                    op,
                    linear_rgb: false,
                    input: previous(chain.len()),
                    region: None,
                })
            }
            return Some(chain);
        }
        let id = self.reference(value)?;
        let e = self.get(id);
        if e.tag != "filter" || e.children.is_empty() {
            return None;
        }
        let extent = region(e, st, bbox, e.get("filterUnits") != "userSpaceOnUse");
        let local = e.get("primitiveUnits") == "objectBoundingBox";
        let mut names = HashMap::new();
        let (sx, sy) = if local { (bbox.w, bbox.h) } else { (1., 1.) };
        for &i in &e.children {
            if chain.len() >= 32 || !self.work.charge(1) {
                self.work.warn("SVG filter limit");
                break;
            }
            let p = self.get(i);
            let source = |name: &str| match name {
                "SourceGraphic" => Source::Graphic,
                "SourceAlpha" => Source::Alpha,
                "" => previous(chain.len()),
                key => names.get(key).copied().unwrap_or(Source::Clear),
            };
            if ["in", "in2"]
                .iter()
                .any(|k| p.get(k).starts_with("Background"))
            {
                self.work
                    .warn("Unsupported SVG filter input BackgroundImage or BackgroundAlpha");
                return Some(vec![]);
            }
            let input = source(p.get("in"));
            let other = source(p.get("in2"));
            let radius = |fallback: f32| {
                let v = path::list(p.get("stdDeviation"), 2);
                let r = v.first().copied().unwrap_or(fallback);
                Point::new(sx * r, sy * v.get(1).copied().unwrap_or(r))
            };
            let offset = |default| {
                Point::new(
                    sx * value_or(p, "dx", default),
                    sy * value_or(p, "dy", default),
                )
            };
            let c = alpha(
                color(p.get("flood-color"), st.current).unwrap_or(BLACK),
                opacity(p.get("flood-opacity")),
            );
            let op = match p.tag {
                "feGaussianBlur" => Primitive::Blur(radius(0.)),
                "feMorphology" => {
                    let v = path::list(p.get("radius"), 2);
                    let a = v.first().copied().unwrap_or(0.);
                    let b = v.get(1).copied().unwrap_or(a);
                    if a <= 0. || b <= 0. {
                        Primitive::Offset(Point::default())
                    } else {
                        Primitive::Morphology {
                            radius: Point::new(sx * a, sy * b),
                            dilate: p.get("operator") == "dilate",
                        }
                    }
                }
                "feDiffuseLighting" => {
                    let light = p.children.first().map(|&i| self.get(i));
                    let Some(light) = light.filter(|l| {
                        l.tag == "feDistantLight"
                            && p.children.len() == 1
                            && p.get("kernelUnitLength").is_empty()
                            && !local
                    }) else {
                        self.work
                            .warn("Unsupported SVG diffuse lighting source or kernel");
                        return Some(vec![]);
                    };
                    let (y, x) = value_or(light, "azimuth", 0.).to_radians().sin_cos();
                    let (z, xy) = value_or(light, "elevation", 0.).to_radians().sin_cos();
                    let col = p
                        .attr("lighting-color")
                        .unwrap_or_else(|| e.get("lighting-color"));
                    Primitive::Diffuse {
                        surface: value_or(p, "surfaceScale", 1.),
                        constant: value_or(p, "diffuseConstant", 1.).max(0.),
                        light: [x * xy, y * xy, z],
                        color: color(col, st.current).unwrap_or(WHITE),
                    }
                }
                "feOffset" => Primitive::Offset(offset(0.)),
                "feDropShadow" => Primitive::Shadow(offset(2.), radius(2.), c),
                "feFlood" => Primitive::Flood(c),
                "feColorMatrix" => Primitive::Matrix(matrix(p.get("type"), p.get("values"))?),
                "feBlend" => Primitive::Blend(other, blend(p.get("mode"))),
                "feMerge" => Primitive::Merge(
                    p.children
                        .iter()
                        .take(64)
                        .map(|&j| source(self.get(j).get("in")))
                        .collect(),
                ),
                "feComposite" => Primitive::Composite(
                    other,
                    match p.get("operator") {
                        "in" => Op::In,
                        "out" => Op::Out,
                        "atop" => Op::Atop,
                        "xor" => Op::Xor,
                        "lighter" => Op::Plus,
                        "arithmetic" => {
                            Op::Arithmetic(["k1", "k2", "k3", "k4"].map(|k| value_or(p, k, 0.)))
                        }
                        _ => Op::Over,
                    },
                ),
                "feComponentTransfer" => {
                    let mut lut = Box::new([std::array::from_fn(|i| i as u8); 4]);
                    for &j in p.children.iter().take(16) {
                        let f = self.get(j);
                        if let Some(channel) = ["feFuncR", "feFuncG", "feFuncB", "feFuncA"]
                            .iter()
                            .position(|&tag| f.tag == tag)
                        {
                            lut[channel] = transfer(f)
                        }
                    }
                    Primitive::Transfer(lut)
                }
                _ => {
                    self.work.warn(if p.tag == "feTurbulence" {
                        "Unsupported SVG filter feTurbulence"
                    } else {
                        "Unsupported SVG filter"
                    });
                    return Some(vec![]);
                }
            };
            let mut r = extent;
            let dim = |k: &str, base: f32, f: f32, t: f32| {
                length(p.get(k), if local { 1. } else { base }, st.em)
                    .map(|v| if local { v * f + t } else { v })
            };
            r.x = dim("x", st.size.x, sx, bbox.x).unwrap_or(r.x);
            r.y = dim("y", st.size.y, sy, bbox.y).unwrap_or(r.y);
            r.w = dim("width", st.size.x, sx, 0.).unwrap_or(r.w);
            r.h = dim("height", st.size.y, sy, 0.).unwrap_or(r.h);
            if let Some(key) = p.attr("result") {
                names.insert(key, Source::Result(chain.len()));
            }
            chain.push(Filter {
                input,
                op,
                linear_rgb: p
                    .attr("color-interpolation-filters")
                    .unwrap_or_else(|| e.get("color-interpolation-filters"))
                    != "sRGB",
                region: Some(extent.intersection(r)),
            })
        }
        Some(chain)
    }
}
