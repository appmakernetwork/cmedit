use super::*;
use values::{alpha, angle};

pub(super) fn region(e: &Element, st: &Style<'_>, bbox: Rect, local: bool) -> Rect {
    // The defaults are percentages too (-10%, -10%, 120%, 120%).
    // In user space they are relative to the viewport, even without ink.
    let bbox = if local {
        bbox
    } else {
        Rect::new(0., 0., st.size.x, st.size.y)
    };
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
fn tint(rgb: [[f32; 3]; 3], amount: f32) -> [f32; 20] {
    let mut m = [0.; 20];
    m[18] = 1.;
    for (row, coefficients) in rgb.into_iter().enumerate() {
        for (col, c) in coefficients.into_iter().enumerate() {
            m[row * 5 + col] = c * amount + if row == col { 1. - amount } else { 0. };
        }
    }
    m
}
fn saturate(n: f32) -> [f32; 20] {
    tint([[0.213, 0.715, 0.072]; 3], 1. - n)
}
fn matrix(kind: &str, mut value: &str) -> Option<[f32; 20]> {
    let mut m = [0.; 20];
    m[18] = 1.;
    match kind {
        "matrix" | "" => {
            m[0] = 1.;
            m[6] = 1.;
            m[12] = 1.;
            return Some(path::list(value, 21).try_into().unwrap_or(m));
        }
        "saturate" => {
            return Some(saturate(path::number(&mut value).unwrap_or(1.).max(0.)));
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
fn shadow(mut value: &str, st: &Style<'_>) -> Option<Primitive> {
    let mut lengths = [0.; 3];
    let mut count = 0;
    let mut ink = None;
    while !value.is_empty() {
        let mut end = value.find(char::is_whitespace).unwrap_or(value.len());
        // A functional colour is one token even with spaces in its arguments.
        if let Some(start) = value[..end].find('(') {
            end = start + css::separator(&value[start + 1..], ')')? + 2;
        }
        let word = &value[..end];
        value = value[end..].trim_start();
        if let Some(x) = length(word, 0., st.em).filter(|_| !word.ends_with('%')) {
            *lengths.get_mut(count)? = x;
            count += 1;
        } else if ink.is_none() && (count == 0 || value.is_empty()) {
            ink = Some(color(word, st.current)?);
        } else {
            return None;
        }
    }
    let [dx, dy, r] = lengths;
    (count >= 2 && r >= 0.).then(|| {
        Primitive::Shadow(
            Point::new(dx, dy),
            Point::new(r, r),
            ink.unwrap_or(st.current),
        )
    })
}
fn function<'a>(text: &'a str, st: &Style<'_>) -> Option<(Primitive, &'a str)> {
    let (name, rest) = text.split_once('(')?;
    let end = css::separator(rest, ')')?;
    let value = rest[..end].trim();
    let amount = || {
        if value.is_empty() {
            return Some(1.);
        }
        let (n, scale) = value.strip_suffix('%').map_or((value, 1.), |n| (n, 0.01));
        let n = n.parse::<f32>().ok()?;
        (n.is_finite() && n >= 0.).then_some(n * scale)
    };
    let op = match name {
        "blur" => {
            let r = if value.is_empty() {
                0.
            } else {
                length(value, 0., st.em)?
            };
            if r < 0. || value.ends_with('%') {
                return None;
            }
            Primitive::Blur(Point::new(r, r))
        }
        "saturate" => Primitive::Matrix(saturate(amount()?)),
        "grayscale" => Primitive::Matrix(tint([[0.2126, 0.7152, 0.0722]; 3], amount()?.min(1.))),
        "sepia" => Primitive::Matrix(tint(
            [
                [0.393, 0.769, 0.189],
                [0.349, 0.686, 0.168],
                [0.272, 0.534, 0.131],
            ],
            amount()?.min(1.),
        )),
        "hue-rotate" => Primitive::Matrix(matrix("hueRotate", value)?),
        "drop-shadow" => shadow(value, st)?,
        "brightness" | "contrast" | "invert" | "opacity" => {
            let mut m = [0.; 20];
            m[18] = 1.;
            let n = amount()?;
            let (k, b) = match name {
                "contrast" => (n, (1. - n) * 0.5),
                "invert" => (1. - 2. * n.min(1.), n.min(1.)),
                "opacity" => {
                    m[18] = n.min(1.);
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
    };
    Some((op, rest[end + 1..].trim_start()))
}
fn previous(n: usize) -> Source {
    n.checked_sub(1).map_or(Source::Graphic, Source::Result)
}

// Paint inputs use the filtered element's computed paint and its own
// opacity. The element's group opacity still applies after filtering.
fn solid_paint(st: &Style<'_>, stroke: bool) -> Option<Source> {
    let (key, alpha_key) = if stroke {
        ("stroke", "stroke-opacity")
    } else {
        ("fill", "fill-opacity")
    };
    let pigment = match st.prop(key) {
        "" if !stroke => BLACK,
        "" | "none" => return Some(Source::Clear),
        value => color(value, st.current)?,
    };
    let paint = alpha(pigment, opacity(st.prop(alpha_key)));
    Some(if paint[3] == 0 {
        Source::Clear
    } else {
        Source::Paint(paint)
    })
}

// A single definition or ancestor may be read by every filtered shape.
// Bound repeated scans and hashes of raw XML attributes before trimming.
fn token(value: &str) -> Option<&str> {
    (value.len() <= 1024).then(|| value.trim())
}

fn linear_rgb(e: &Element) -> Option<bool> {
    let space = token(e.attr("color-interpolation-filters")?)?;
    if space.eq_ignore_ascii_case("sRGB") {
        Some(false)
    } else if space.eq_ignore_ascii_case("linearRGB") || matches!(space, "auto" | "initial") {
        Some(true)
    } else {
        None
    }
}

impl<'a> Builder<'a, '_, '_> {
    pub(super) fn filter_chain(
        &mut self,
        value: &str,
        st: &Style<'a>,
        bbox: Rect,
    ) -> Option<Vec<Filter>> {
        let mut chain = vec![];
        if value.len() > 65536 {
            self.work.warn("SVG filter limit");
            return Some(chain);
        }
        let mut value = value.trim();
        if value.eq_ignore_ascii_case("none") {
            return Some(chain);
        }
        if !value.starts_with("url(") {
            while !value.is_empty() {
                if chain.len() >= 32 || !self.work.charge(1) {
                    self.work.warn("SVG filter limit");
                    return Some(vec![]);
                }
                let Some((op, tail)) = function(value, st) else {
                    self.work.warn("Unsupported CSS filter");
                    return Some(vec![]);
                };
                value = tail;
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
        let relative = e.get("filterUnits") != "userSpaceOnUse";
        let local = e.get("primitiveUnits") == "objectBoundingBox";
        // SVG 2, Object bounding box units. An empty group or a horizontal
        // line has no usable object box, even if the line has a stroke.
        // A user-space filter can still generate pixels from an empty source.
        if (relative || local) && !sized(bbox) {
            return Some(chain);
        }
        let extent = region(e, st, bbox, relative);
        // Inherit from the filter definition, including its <defs> and <svg>
        // ancestors. A primitive can override this for its own operation.
        let linear = std::iter::successors(Some(id), |&index| self.get(index).parent())
            .find_map(|index| linear_rgb(self.get(index)))
            .unwrap_or(true);
        let mut names = HashMap::new();
        let (sx, sy) = if local { (bbox.w, bbox.h) } else { (1., 1.) };
        for &i in &e.children {
            if chain.len() >= 32 || !self.work.charge(1) {
                self.work.warn("SVG filter limit");
                break;
            }
            let p = self.get(i);
            // Only the exact input keywords are reserved. Exporters often
            // name a transparent flood "BackgroundImageFix" before blending
            // it with the source and applying further effects.
            let prev = previous(chain.len());
            let mut unsupported = None;
            let mut source = |name: &str| match token(name) {
                Some("SourceGraphic") => Source::Graphic,
                Some("SourceAlpha") => Source::Alpha,
                Some("BackgroundImage" | "BackgroundAlpha") => {
                    unsupported =
                        Some("Unsupported SVG filter input BackgroundImage or BackgroundAlpha");
                    Source::Clear
                }
                Some(key @ ("FillPaint" | "StrokePaint")) => solid_paint(st, key == "StrokePaint")
                    .unwrap_or_else(|| {
                        unsupported = Some(
                            "Unsupported SVG filter input: non-solid FillPaint or StrokePaint",
                        );
                        Source::Clear
                    }),
                None => {
                    unsupported = Some("SVG filter limit");
                    Source::Clear
                }
                // Unknown results use the implicit input, just like an
                // omitted 'in' (Filter Effects 1, common attributes).
                Some("") => prev,
                Some(key) => names.get(key).copied().unwrap_or(prev),
            };
            let input = match p.tag {
                "feFlood" | "feMerge" => Source::Clear,
                _ => source(p.get("in")),
            };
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
            // currentColor on a primitive resolves in the filter's own
            // hierarchy, not on the shape that references the filter.
            let pigment = |value: &str, fallback: Pixel| {
                if token(value).is_some_and(|s| s.eq_ignore_ascii_case("currentColor")) {
                    self.definition(i, st).current
                } else {
                    color(value, BLACK).unwrap_or(fallback)
                }
            };
            let flood = || {
                alpha(
                    pigment(p.get("flood-color"), BLACK),
                    opacity(p.get("flood-opacity")),
                )
            };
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
                        color: pigment(col, WHITE),
                    }
                }
                "feOffset" => Primitive::Offset(offset(0.)),
                "feDropShadow" => Primitive::Shadow(offset(2.), radius(2.), flood()),
                "feFlood" => Primitive::Flood(flood()),
                "feColorMatrix" => Primitive::Matrix(matrix(p.get("type"), p.get("values"))?),
                "feBlend" => Primitive::Blend(source(p.get("in2")), blend(p.get("mode"))),
                "feMerge" => Primitive::Merge(
                    p.children
                        .iter()
                        .take(64)
                        .map(|&j| self.get(j))
                        .filter(|child| child.tag == "feMergeNode")
                        .map(|child| source(child.get("in")))
                        .collect(),
                ),
                "feComposite" => Primitive::Composite(
                    source(p.get("in2")),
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
            if let Some(note) = unsupported {
                self.work.warn(note);
                return Some(vec![]);
            }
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
                let Some(key) = token(key) else {
                    self.work.warn("SVG filter limit");
                    return Some(vec![]);
                };
                names.insert(key, Source::Result(chain.len()));
            }
            chain.push(Filter {
                input,
                op,
                linear_rgb: linear_rgb(p).unwrap_or(linear),
                region: Some(extent.intersection(r)),
            })
        }
        Some(chain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "filterUnits='userSpaceOnUse' x='0' y='0' width='10' height='8'";
    const SHAPE: &str = "<rect x='3' y='2' width='4' height='4' fill='red' filter='url(#f)'/>";

    fn picture(units: &str, primitives: &str, content: &str) -> (Vec<String>, Vec<Pixel>) {
        draw(&format!(
            "<filter id='f' {units}>{primitives}</filter>{content}"
        ))
    }

    fn draw(body: &str) -> (Vec<String>, Vec<Pixel>) {
        let svg = format!("<svg width='10' height='8'>{body}</svg>");
        let scene = parse(svg.as_bytes()).unwrap();
        let raster = render(&scene, 10, 8, Matrix::ID, [0; 4], &|| false).unwrap();
        assert!(!raster.exhausted);
        assert_eq!(raster.skipped, 0);
        (scene.warnings, raster.image.pixels)
    }

    #[test]
    fn empty_object_box_ignores_the_effect_but_user_space_can_generate_ink() {
        let empty = "<g filter='url(#f)'/>";
        let blend = "<feBlend mode='darken' in2='BackgroundImage'/>";
        let (warnings, pixels) = picture("", blend, empty);
        assert!(warnings.is_empty());
        assert!(pixels.iter().all(|p| *p == [0; 4]));

        let line =
            "<line x1='1' y1='4' x2='9' y2='4' stroke='red' stroke-width='2' filter='url(#f)'/>";
        let (warnings, pixels) = picture("filterUnits='objectBoundingBox'", blend, line);
        assert!(warnings.is_empty());
        assert_eq!(pixels[44], [255, 0, 0, 255]);

        let (warnings, pixels) = picture(USER, "<feFlood flood-color='blue'/>", empty);
        assert!(warnings.is_empty());
        assert!(pixels.iter().all(|p| *p == [0, 0, 255, 255]));
    }

    #[test]
    fn a_named_transparent_flood_is_not_a_backdrop_request() {
        let (warnings, pixels) = picture(
            USER,
            "<feFlood flood-opacity='0' result='BackgroundImageFix'/>
             <feBlend in='SourceGraphic' in2='BackgroundImageFix' result='shape'/>
             <feGaussianBlur stdDeviation='1'/>",
            SHAPE,
        );
        assert!(warnings.is_empty());
        let (_, expected) = picture(USER, "<feGaussianBlur stdDeviation='1'/>", SHAPE);
        assert_eq!(pixels, expected);
        assert!(pixels[42][3] > 0 && pixels[43][3] < 255);
    }

    #[test]
    fn backdrop_requests_keep_the_unfiltered_source_and_report_the_limitation() {
        for ops in [
            "<feBlend in2='BackgroundImage'/>",
            "<feOffset in=' BackgroundAlpha ' dx='2'/>",
            "<feMerge><feMergeNode in='BackgroundImage'/></feMerge>",
        ] {
            let (warnings, pixels) = picture(USER, ops, SHAPE);
            assert!(warnings.iter().any(|w| w.contains("Background")), "{ops}");
            assert_eq!(pixels[43], [255, 0, 0, 255]);
            assert_eq!(pixels[47], [0; 4]);
        }
    }

    #[test]
    fn target_paints_fill_the_filter_region_and_can_mask_each_other() {
        let shape = "<rect x='3' y='2' width='4' height='4' color='red' fill='currentColor'
            fill-opacity='.5' stroke='#0000ff80' stroke-opacity='.5' filter='url(#f)'/>";
        for (src, expected) in [
            ("FillPaint", [255, 0, 0, 128]),
            ("StrokePaint", [0, 0, 255, 64]),
        ] {
            let (warnings, pixels) = picture(USER, &format!("<feOffset in='{src}'/>"), shape);
            assert!(warnings.is_empty());
            assert!(pixels.iter().all(|p| *p == expected), "{src}");
        }
        let (warnings, pixels) = picture(
            USER,
            "<feComposite in='FillPaint' in2='StrokePaint' operator='in'/>",
            shape,
        );
        assert!(warnings.is_empty());
        assert!(pixels.iter().all(|p| *p == [255, 0, 0, 32]));
        let (warnings, pixels) = picture(
            USER,
            "<feComposite in='StrokePaint' in2='SourceAlpha' operator='in'/>",
            SHAPE,
        );
        assert!(warnings.is_empty());
        assert!(pixels.iter().all(|p| *p == [0; 4]));
    }

    #[test]
    fn complex_target_paint_keeps_the_source_and_warns() {
        let (warnings, pixels) = picture(
            USER,
            "<feOffset in='FillPaint'/>",
            "<rect x='3' y='2' width='4' height='4' fill='url(#missing) red' filter='url(#f)'/>",
        );
        assert!(warnings.iter().any(|s| s.contains("FillPaint")));
        assert_eq!(pixels[44], [255, 0, 0, 255]);
        assert_eq!(pixels[0], [0; 4]);
    }

    #[test]
    fn missing_result_uses_previous_and_a_merge_only_reads_merge_nodes() {
        let (warnings, pixels) = picture(
            USER,
            "<feFlood result='first' flood-color='blue'/>
             <feOffset in='unknown' dx='2' result='second'/>
             <feMerge><feMergeNode in=' second '/><desc>shifted</desc></feMerge>",
            SHAPE,
        );
        assert!(warnings.is_empty());
        assert_eq!(pixels[41], [0; 4]);
        assert_eq!(pixels[42], [0, 0, 255, 255]);
    }

    #[test]
    fn oversized_filter_identifiers_do_not_run_a_partial_chain() {
        let name = "x".repeat(1025);
        for attr in ["in", "result"] {
            let (warnings, pixels) = picture(
                USER,
                &format!("<feFlood flood-color='blue'/><feOffset {attr}='{name}' dx='2'/>"),
                SHAPE,
            );
            assert!(warnings.iter().any(|w| w.contains("filter limit")));
            assert_eq!(pixels[43], [255, 0, 0, 255]);
        }
    }

    #[test]
    fn user_space_percentages_default_to_the_viewport_and_flood_keeps_srgb() {
        let (warnings, pixels) = picture(
            "filterUnits='userSpaceOnUse'",
            "<feFlood flood-color='#0b1621'/><feOffset dx='2'/>",
            SHAPE,
        );
        assert!(warnings.is_empty());
        assert_eq!(pixels[0], [0; 4]);
        assert_eq!(pixels[2], [11, 22, 33, 255]);
        assert_eq!(pixels[79], [11, 22, 33, 255]);
        let (_, pixels) = picture(
            USER,
            "<feFlood flood-color='red' flood-opacity='0'/>
             <feComponentTransfer><feFuncA type='linear' slope='0' intercept='1'/></feComponentTransfer>",
            SHAPE,
        );
        assert!(pixels.iter().all(|p| *p == BLACK));
    }

    #[test]
    fn current_color_for_a_flood_comes_from_the_filter_definition() {
        let shape = "<rect width='10' height='8' color='red' filter='url(#f)'/>";
        let blue = [0, 0, 255, 255];
        for (filter, flood, want) in [
            ("", "", BLACK),
            ("color='blue'", "", blue),
            ("color='red'", "color='blue'", blue),
        ] {
            let (_, pixels) = picture(
                filter,
                &format!("<feFlood {flood} flood-color='currentColor'/>"),
                shape,
            );
            assert!(pixels.iter().all(|p| *p == want));
        }
    }

    #[test]
    fn interpolation_inherits_from_filter_ancestors_and_allows_local_overrides() {
        for (space, level) in [("inherit", 54), ("linearRGB", 127), ("initial", 127)] {
            let (warnings, pixels) = draw(&format!(
                "<defs color-interpolation-filters='sRGB'>
                   <filter id='f'><feColorMatrix type='saturate' values='0'
                     color-interpolation-filters='{space}'/></filter>
                 </defs>{SHAPE}"
            ));
            assert!(warnings.is_empty());
            assert_eq!(pixels[43], [level, level, level, 255]);
        }
    }

    #[test]
    fn drop_shadow_preserves_functional_colours_and_following_functions() {
        for effect in [
            "drop-shadow(rgb(10 20 30 / 50%) 5px 0px 0px) opacity(50%)",
            "drop-shadow(5px 0 rgba(10, 20, 30, .5)) opacity(.5)",
        ] {
            let (warnings, pixels) = draw(&format!(
                "<rect width='3' height='3' fill='red' style='filter:{effect}'/>"
            ));
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(pixels[11], [255, 0, 0, 128]);
            assert_eq!(pixels[16], [10, 20, 30, 64]);
            assert_eq!(pixels[14], [0; 4]);
        }
    }

    #[test]
    fn a_grid_of_individual_effects_fits_the_normal_render_budget() {
        for effect in [
            "blur(2px)",
            "drop-shadow(2px 3px 1.5px #13489090)",
            "blur(1px) drop-shadow(2px 3px 1.5px #13489090)",
            "contrast(120%) drop-shadow(2px 3px 1.5px #13489090)",
            "drop-shadow(-1px 2px 1px red) drop-shadow(2px 2px 1px blue)",
            "url(#f)",
        ] {
            let mut svg = String::from(
                "<svg width='400' height='300'>
                   <filter id='f' filterUnits='userSpaceOnUse'>
                     <feGaussianBlur stdDeviation='2'/>
                   </filter>",
            );
            let cells = (0..64).map(|i| (i % 8 * 50 + 12, i / 8 * 37 + 8));
            for (x, y) in cells.clone() {
                svg.push_str(&format!(
                    "<rect x='{x}' y='{y}' width='20' height='16' fill='#186abf' filter='{effect}'/>"
                ));
            }
            svg.push_str("</svg>");
            let scene = parse(svg.as_bytes()).unwrap();
            assert!(scene.warnings.is_empty(), "{effect}");
            let out = render(&scene, 400, 300, Matrix::ID, [0; 4], &|| false).unwrap();
            assert!(out.warning().is_none(), "{effect}");
            for (x, y) in cells {
                let row = (y + 8) * 400;
                assert!(out.image.pixels[row + x + 10][3] > 128);
                // Check the halo, too. Dropping the effect must not pass.
                assert!(out.image.pixels[row + x + 20][3] > 0);
            }
        }
    }

    #[test]
    fn css_filter_amounts_use_their_own_ranges_and_srgb_coefficients() {
        let swatch = |css: &str| {
            let (warnings, pixels) = draw(&format!(
                "<rect width='10' height='8' fill='#ff000080' filter='{css}'/>"
            ));
            assert!(warnings.is_empty(), "{warnings:?}");
            pixels[0]
        };
        assert_eq!(swatch("sepia()"), [100, 89, 69, 128]);
        assert_eq!(swatch("sepia(0)"), [255, 0, 0, 128]);
        assert_eq!(swatch("grayscale(150%)"), [54, 54, 54, 128]);
        assert_eq!(swatch("opacity(2)"), [255, 0, 0, 128]);
        assert_eq!(swatch("brightness(.5) brightness(200%)"), [255, 0, 0, 128]);
        assert_eq!(swatch("brightness(.5) invert(200%)"), [127, 255, 255, 128]);
    }

    #[test]
    fn invalid_css_filters_do_not_hide_the_source_or_render_a_partial_chain() {
        for effect in [
            "blur(1px) drop-shadow(red)",
            "drop-shadow(rgb(1 2 3) 4px 0",
            "drop-shadow(4px 0px -3px)",
            "drop-shadow(0 3px red blue)",
            "invert(-1)",
        ] {
            let (warnings, pixels) = draw(&format!(
                "<rect width='3' height='3' fill='red' filter='{effect}'/>"
            ));
            assert!(!warnings.is_empty(), "{effect}");
            assert_eq!(pixels[0], [255, 0, 0, 255]);
            assert_eq!(pixels[3], [0; 4]);
        }
    }
}
