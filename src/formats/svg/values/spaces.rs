//! Convert absolute CSS colours at parse time. The matrices combine the
//! CSS Color 4 primaries with the inverse sRGB matrix. D50 spaces include
//! Bradford adaptation to D65. Keep extended-range values until the final
//! conversion to an eight-bit sRGB pixel.
//! https://www.w3.org/TR/css-color-4/#color-conversion-code
use super::{component, turns};

type Triple = [f64; 3];
const XYZ_D65: [Triple; 3] = [
    [3.240969941905, -1.537383177570, -0.498610760293],
    [-0.969243636281, 1.875967501508, 0.041555057407],
    [0.055630079697, -0.203976958889, 1.056971514243],
];
const XYZ_D50: [Triple; 3] = [
    [3.134135852900, -1.617385998018, -0.490662217911],
    [-0.978795476556, 1.916254377396, 0.033442873390],
    [0.071955392558, -0.228976759815, 1.405386035113],
];
const P3: [Triple; 3] = [
    [1.224940176281, -0.224940176281, 0.],
    [-0.042056954710, 1.042056954710, 0.],
    [-0.019637554590, -0.078636045551, 1.098273600141],
];
const A98: [Triple; 3] = [
    [1.398355743961, -0.398355743961, 0.],
    [0., 1., 0.],
    [0., -0.042928989294, 1.042928989294],
];
const PROPHOTO: [Triple; 3] = [
    [2.034380849517, -0.727635789934, -0.306745059583],
    [-0.228825731633, 1.231742541190, -0.002916809557],
    [-0.008558828784, -0.153266702138, 1.161825530922],
];
const REC2020: [Triple; 3] = [
    [1.660491002108, -0.587641138789, -0.072849863320],
    [-0.124550474522, 1.132899897126, -0.008349422604],
    [-0.018150763355, -0.100578898008, 1.118729661363],
];

fn apply(matrix: [Triple; 3], [x, y, z]: Triple) -> Triple {
    matrix.map(|[a, b, c]| a * x + b * y + c * z)
}

fn linear(v: f64) -> f64 {
    if v.abs() <= 0.04045 {
        v / 12.92
    } else {
        ((v.abs() + 0.055) / 1.055).powf(2.4).copysign(v)
    }
}

fn encode(v: f64) -> f64 {
    if v <= 0.0031308 {
        12.92 * v
    } else {
        1.055 * v.powf(1. / 2.4) - 0.055
    }
}

pub(super) fn convert(space: &str, v: Triple) -> Option<Triple> {
    let rgb = match space {
        "srgb" => return Some(v),
        "srgb-linear" => v,
        "display-p3" => apply(P3, v.map(linear)),
        "display-p3-linear" => apply(P3, v),
        "a98-rgb" => apply(A98, v.map(|c| c.abs().powf(563. / 256.).copysign(c))),
        "prophoto-rgb" => apply(
            PROPHOTO,
            v.map(|c| {
                if c.abs() <= 1. / 32. {
                    c / 16.
                } else {
                    c.abs().powf(1.8).copysign(c)
                }
            }),
        ),
        "rec2020" => apply(REC2020, v.map(|c| c.abs().powf(2.4).copysign(c))),
        "xyz" | "xyz-d65" => apply(XYZ_D65, v),
        "xyz-d50" => apply(XYZ_D50, v),
        _ => return None,
    };
    Some(rgb.map(encode))
}

fn oklab(l: f64, a: f64, b: f64) -> Triple {
    let lms = [
        l + 0.396337777376 * a + 0.215803757310 * b,
        l - 0.105561345816 * a - 0.063854172826 * b,
        l - 0.089484177530 * a - 1.291485548019 * b,
    ];
    apply(
        [
            [4.076741636076, -3.307711539258, 0.230969903182],
            [-1.268437973285, 2.609757349288, -0.341319376003],
            [-0.004196076139, -0.703418617936, 1.707614694075],
        ],
        lms.map(|c| c * c * c),
    )
}

fn cielab(l: f64, a: f64, b: f64) -> Triple {
    let inverse = |f: f64| {
        if f > 6. / 29. {
            f * f * f
        } else {
            (116. * f - 16.) * (27. / 24389.)
        }
    };
    let y = (l * 100. + 16.) / 116.;
    apply(
        XYZ_D50,
        [
            inverse(y + a / 500.) * (0.3457 / 0.3585),
            inverse(y),
            inverse(y - b / 200.) * (0.2958 / 0.3585),
        ],
    )
}

pub(super) fn lab(name: &str, x: &str, y: &str, z: &str) -> Option<Triple> {
    let ok = name.starts_with("ok");
    let l = component(x, if ok { 1. } else { 100. })?.clamp(0., 1.);
    let (a, b) = if name.ends_with("lch") {
        let scale = if ok { 0.4 } else { 150. };
        let chroma = component(y, scale)?.max(0.) * scale;
        let (sin, cos) = (turns(z)? * std::f64::consts::TAU).sin_cos();
        (chroma * cos, chroma * sin)
    } else {
        let scale = if ok { 0.4 } else { 125. };
        (component(y, scale)? * scale, component(z, scale)? * scale)
    };
    if l == 0. || l == 1. {
        return Some([l; 3]);
    }
    let rgb = if ok { oklab(l, a, b) } else { cielab(l, a, b) };
    Some(rgb.map(encode))
}

#[cfg(test)]
mod tests {
    use super::super::color;

    // Start with #639 in sRGB, then encode it in each source space.
    // Off-axis channels and mixed units catch swapped matrices, wrong
    // transfer curves, missing white-point adaptation and hue wrapping.
    #[test]
    fn equivalent_absolute_colours_match_the_same_srgb_pixel() {
        for css in [
            "color(xyz 0.124122993 7.49251094% 0.309303323)",
            "color(xyz-d65 0.124122993 7.49251094% 0.309303323)",
            "color(xyz-d50 0.116266844 7.26049173% 0.232537952)",
            "color(display-p3 0.373669559 21.0333797% 0.579113155)",
            "color(display-p3-linear 0.115156496 3.64163379% 0.294709631)",
            "color(prophoto-rgb 0.316421607 19.1328861% 0.494807209)",
            "color(a98-rgb 0.358003724 21.231661% 0.5843431)",
            "color(rec2020 0.395695125 27.0162497% 0.59736045)",
            "oklab(0.440271796 0.08817676119 -0.1338643575)",
            "oklab(44.0271796% 22.0441903% -33.46608937%)",
            "OKLCH(44.0271796% 0.1602959994 -0.9883277964rad)",
            "oklch(0.440271796 40.07399985% -56.62701151)",
            "lab(32.39271642 38.42299376 -47.69112551)",
            "lab(32.39271642% 30.73839501% -38.15290041%)",
            "lch(32.39271642% 61.24352947 -0.8926116266rad)",
            "lch(32.39271642 40.82901965% -51.14287895)",
        ] {
            assert_eq!(color(css, [1; 4]), Some([102, 51, 153, 255]), "{css}");
        }
    }

    #[test]
    fn lightness_limits_and_bad_tokens_preserve_css_semantics() {
        let parse = |s| color(s, [0; 4]);
        assert_eq!(parse("lab(-10 60 10 / 30%)"), Some([0, 0, 0, 77]));
        assert_eq!(parse("oklch(1.5 1 20deg)"), Some([255; 4]));
        assert_eq!(parse("oklch(50% -1 0.3turn / .5)"), Some([99, 99, 99, 128]));
        assert_eq!(parse("lch(50% none none)"), Some([119, 119, 119, 255]));
        assert_eq!(
            parse("color(display-p3 0 1 0 / 20%)"),
            Some([0, 255, 0, 51])
        );
        for bad in [
            "lab(20%,3,4)",
            "oklab(20 0 0deg)",
            "oklch(0 0 90%)",
            "lch(1 2 foo)",
            "oklab(0.3 1e300 1e300)",
            "color(xyz 0,1,0)",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
