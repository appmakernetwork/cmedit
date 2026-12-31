mod spaces;
use super::path::{list, number};
use crate::vector::{Blend, Pixel, Rect};
pub(super) fn length(mut s: &str, base: f32, em: f32) -> Option<f32> {
    if s.is_empty() {
        return None;
    }
    // Up to seven unsigned decimal digits are exact in f32. Other
    // spellings still use the shared SVG number and unit grammar.
    if s.len() <= 7 && s.as_bytes().iter().all(u8::is_ascii_digit) {
        let n = s.bytes().fold(0u32, |v, b| v * 10 + u32::from(b - b'0'));
        return Some(n as f32);
    }
    let n = number(&mut s)?;
    let factor = match s.trim() {
        "" | "px" => 1.,
        "%" => base / 100.,
        "em" => em,
        "ex" | "ch" => em / 2.,
        "rem" => 16.,
        "mm" => 96. / 25.4,
        "cm" => 96. / 2.54,
        "in" => 96.,
        "pt" => 96. / 72.,
        "pc" => 16.,
        "Q" | "q" => 96. / 101.6,
        _ => return None,
    };
    let v = n * factor;
    v.is_finite().then_some(v)
}
pub(super) fn bounds(s: &str) -> Option<Rect> {
    match list(s, 5).as_slice() {
        &[x, y, w, h] if w > 0. && h > 0. => Some(Rect::new(x, y, w, h)),
        _ => None,
    }
}
pub(super) fn fraction(s: &str) -> Option<f32> {
    Some(component(s.trim(), 1.)?.clamp(0., 1.) as f32)
}
pub(super) fn opacity(s: &str) -> f32 {
    if s.is_empty() {
        1.
    } else {
        fraction(s).unwrap_or(1.)
    }
}
pub(super) fn alpha(mut c: Pixel, a: f32) -> Pixel {
    c[3] = (c[3] as f32 * a).round() as u8;
    c
}
pub(super) fn angle(mut s: &str) -> Option<f32> {
    let n = number(&mut s)?;
    Some(match s.trim() {
        "deg" | "" => n.to_radians(),
        "rad" => n,
        "turn" => n * std::f32::consts::TAU,
        "grad" => n * std::f32::consts::PI / 200.,
        _ => return None,
    })
}
pub(crate) fn blend(s: &str) -> Blend {
    match s {
        "multiply" | "Multiply" => Blend::Multiply,
        "screen" | "Screen" => Blend::Screen,
        "darken" | "Darken" => Blend::Darken,
        "lighten" | "Lighten" => Blend::Lighten,
        "overlay" | "Overlay" => Blend::Overlay,
        "color-dodge" | "ColorDodge" => Blend::Dodge,
        "color-burn" | "ColorBurn" => Blend::Burn,
        "hard-light" | "HardLight" => Blend::HardLight,
        "soft-light" | "SoftLight" => Blend::SoftLight,
        "difference" | "Difference" => Blend::Difference,
        "exclusion" | "Exclusion" => Blend::Exclusion,
        "hue" | "Hue" => Blend::Hue,
        "saturation" | "Saturation" => Blend::Saturation,
        "color" | "Color" => Blend::Color,
        "luminosity" | "Luminosity" => Blend::Luminosity,
        _ => Blend::Normal,
    }
}

fn hex(s: &str) -> Option<Pixel> {
    fn digit(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let mut rgba = [255; 4];
    let width = match s.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    for (out, pair) in rgba.iter_mut().zip(s.as_bytes().chunks_exact(width)) {
        let hi = digit(pair[0])?;
        let lo = if width == 2 { digit(pair[1])? } else { hi };
        *out = (hi << 4) | lo;
    }
    Some(rgba)
}

// Colour components are complete CSS tokens. The path parser permits
// leading commas and a trailing decimal point, which would let bad
// declarations mask an earlier valid paint.
fn css_number(token: &str) -> Option<f64> {
    if token.len() > 128
        || token
            .split_once('.')
            .is_some_and(|(_, tail)| !tail.as_bytes().first().is_some_and(u8::is_ascii_digit))
    {
        return None;
    }
    let n = token.parse::<f64>().ok()?;
    n.is_finite().then_some(n)
}

fn component(token: &str, scale: f64) -> Option<f64> {
    Some(match token.strip_suffix('%') {
        Some(percent) => css_number(percent)? / 100.,
        None => css_number(token)? / scale,
    })
}

// CSS Color 4 has two distinct syntaxes. Commas delimit every legacy
// argument, while modern forms reserve '/' for the optional alpha.
fn channels(args: &str, legacy: bool) -> Option<[&str; 4]> {
    if legacy {
        let mut fields = args.split(',').map(str::trim_ascii);
        let values = [
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next().unwrap_or("1"),
        ];
        return (fields.next().is_none() && !values.contains(&"none")).then_some(values);
    }
    let (rgb, alpha) = args.split_once('/').unwrap_or((args, "1"));
    let mut fields = rgb.split_ascii_whitespace();
    let values = [
        fields.next()?,
        fields.next()?,
        fields.next()?,
        alpha.trim_ascii(),
    ];
    // For a resolved colour a missing component behaves as zero.
    fields
        .next()
        .is_none()
        .then(|| values.map(|s| if s == "none" { "0" } else { s }))
}

fn turns(hue: &str) -> Option<f64> {
    let (value, circle) = if let Some(v) = hue.strip_suffix("grad") {
        (v, 400.)
    } else if let Some(v) = hue.strip_suffix("rad") {
        (v, std::f64::consts::TAU)
    } else if let Some(v) = hue.strip_suffix("turn") {
        (v, 1.)
    } else {
        (hue.strip_suffix("deg").unwrap_or(hue), 360.)
    };
    Some(css_number(value)?.rem_euclid(circle) / circle)
}

fn hsl(hue: &str, sat: f64, light: f64) -> Option<[f64; 3]> {
    let h = turns(hue)? * 12.;
    let a = sat * light.min(1. - light);
    Some([0., 8., 4.].map(|n| {
        let k = (n + h).rem_euclid(12.);
        light - a * (k - 3.).min(9. - k).clamp(-1., 1.)
    }))
}

fn functional(name: &str, args: &str) -> Option<Pixel> {
    let legacy = args.contains(',');
    let (space, args) = if name == "color" {
        args.trim_ascii_start()
            .split_once(|c: char| c.is_ascii_whitespace())?
    } else {
        ("", args)
    };
    let [x, y, z, a] = channels(args, legacy)?;
    let rgb = match name {
        "rgb" | "rgba" => {
            if legacy
                && (x.ends_with('%') != y.ends_with('%') || x.ends_with('%') != z.ends_with('%'))
            {
                return None;
            }
            [
                component(x, 255.)?,
                component(y, 255.)?,
                component(z, 255.)?,
            ]
        }
        "hsl" | "hsla" => {
            if legacy && !(y.ends_with('%') && z.ends_with('%')) {
                return None;
            }
            hsl(
                x,
                component(y, 100.)?.max(0.),
                component(z, 100.)?.clamp(0., 1.),
            )?
        }
        "hwb" if !legacy => {
            let base = hsl(x, 1., 0.5)?;
            // Preserve the ratio of white and black when their sum
            // exceeds 100%, even if one component already does.
            let (w, b) = (component(y, 100.)?, component(z, 100.)?);
            if w + b >= 1. {
                [w / (w + b); 3]
            } else {
                base.map(|c| c * (1. - w - b) + w)
            }
        }
        "lab" | "lch" | "oklab" | "oklch" if !legacy => spaces::lab(name, x, y, z)?,
        "color" if !legacy => spaces::convert(
            space,
            [component(x, 1.)?, component(y, 1.)?, component(z, 1.)?],
        )?,
        _ => return None,
    };
    if !rgb.iter().all(|v| v.is_finite()) {
        return None;
    }
    let [r, g, b] = rgb;
    // Keep the conversion in f64 until the channel is in byte units.
    // Rounding to the rasteriser's f32 precision here keeps accumulated
    // conversion noise from pushing an exact half-step just below a tie.
    Some([r, g, b, component(a, 1.)?].map(|v| ((v.clamp(0., 1.) * 255.) as f32).round() as u8))
}

pub(super) fn current_color(s: &str, parent: Pixel) -> Pixel {
    if s.is_empty() || s.len() > 1024 {
        return parent;
    }
    if s.trim().eq_ignore_ascii_case("initial") {
        super::BLACK
    } else {
        color(s, parent).unwrap_or(parent)
    }
}

pub fn color(s: &str, current: Pixel) -> Option<Pixel> {
    if s.len() > 1024 {
        return None;
    }
    let s = s.trim();
    if matches!(s, "" | "none") {
        return None;
    }
    if let Some(v) = s.strip_prefix('#')
        && matches!(v.len(), 3 | 4 | 6 | 8)
    {
        return hex(v);
    }
    let lower;
    let s = if s.bytes().any(|b| b.is_ascii_uppercase()) {
        lower = s.to_ascii_lowercase();
        lower.as_str()
    } else {
        s
    };
    // SVG 1.1 retains the sRGB paint when the ICC profile is unavailable.
    let s = if let Some((base, tail)) = s.split_once("icc-color(") {
        if !base.ends_with(|c: char| c.is_ascii_whitespace())
            || tail.strip_suffix(')')?.contains(['(', ')'])
        {
            return None;
        }
        base.trim_end()
    } else {
        s
    };
    if s == "currentcolor" {
        return Some(current);
    }
    if s == "transparent" {
        return Some([0; 4]);
    }
    if let Some(s) = s.strip_prefix('#') {
        return hex(s);
    }
    let Some((name, args)) = s.split_once('(') else {
        return hex(named(s)?);
    };
    functional(name, args.strip_suffix(')')?)
}
// SVG named colours from Cmedit.SvgCss, including the grey aliases.
fn named(s: &str) -> Option<&'static str> {
    Some(match s {
        "aliceblue" => "f0f8ff",
        "antiquewhite" => "faebd7",
        "aqua" => "00ffff",
        "aquamarine" => "7fffd4",
        "azure" => "f0ffff",
        "beige" => "f5f5dc",
        "bisque" => "ffe4c4",
        "black" => "000000",
        "blanchedalmond" => "ffebcd",
        "blue" => "0000ff",
        "blueviolet" => "8a2be2",
        "brown" => "a52a2a",
        "burlywood" => "deb887",
        "cadetblue" => "5f9ea0",
        "chartreuse" => "7fff00",
        "chocolate" => "d2691e",
        "coral" => "ff7f50",
        "cornflowerblue" => "6495ed",
        "cornsilk" => "fff8dc",
        "crimson" => "dc143c",
        "cyan" => "00ffff",
        "darkblue" => "00008b",
        "darkcyan" => "008b8b",
        "darkgoldenrod" => "b8860b",
        "darkgray" => "a9a9a9",
        "darkgreen" => "006400",
        "darkgrey" => "a9a9a9",
        "darkkhaki" => "bdb76b",
        "darkmagenta" => "8b008b",
        "darkolivegreen" => "556b2f",
        "darkorange" => "ff8c00",
        "darkorchid" => "9932cc",
        "darkred" => "8b0000",
        "darksalmon" => "e9967a",
        "darkseagreen" => "8fbc8f",
        "darkslateblue" => "483d8b",
        "darkslategray" => "2f4f4f",
        "darkslategrey" => "2f4f4f",
        "darkturquoise" => "00ced1",
        "darkviolet" => "9400d3",
        "deeppink" => "ff1493",
        "deepskyblue" => "00bfff",
        "dimgray" => "696969",
        "dimgrey" => "696969",
        "dodgerblue" => "1e90ff",
        "firebrick" => "b22222",
        "floralwhite" => "fffaf0",
        "forestgreen" => "228b22",
        "fuchsia" => "ff00ff",
        "gainsboro" => "dcdcdc",
        "ghostwhite" => "f8f8ff",
        "gold" => "ffd700",
        "goldenrod" => "daa520",
        "gray" => "808080",
        "grey" => "808080",
        "green" => "008000",
        "greenyellow" => "adff2f",
        "honeydew" => "f0fff0",
        "hotpink" => "ff69b4",
        "indianred" => "cd5c5c",
        "indigo" => "4b0082",
        "ivory" => "fffff0",
        "khaki" => "f0e68c",
        "lavender" => "e6e6fa",
        "lavenderblush" => "fff0f5",
        "lawngreen" => "7cfc00",
        "lemonchiffon" => "fffacd",
        "lightblue" => "add8e6",
        "lightcoral" => "f08080",
        "lightcyan" => "e0ffff",
        "lightgoldenrodyellow" => "fafad2",
        "lightgray" => "d3d3d3",
        "lightgreen" => "90ee90",
        "lightgrey" => "d3d3d3",
        "lightpink" => "ffb6c1",
        "lightsalmon" => "ffa07a",
        "lightseagreen" => "20b2aa",
        "lightskyblue" => "87cefa",
        "lightslategray" => "778899",
        "lightslategrey" => "778899",
        "lightsteelblue" => "b0c4de",
        "lightyellow" => "ffffe0",
        "lime" => "00ff00",
        "limegreen" => "32cd32",
        "linen" => "faf0e6",
        "magenta" => "ff00ff",
        "maroon" => "800000",
        "mediumaquamarine" => "66cdaa",
        "mediumblue" => "0000cd",
        "mediumorchid" => "ba55d3",
        "mediumpurple" => "9370db",
        "mediumseagreen" => "3cb371",
        "mediumslateblue" => "7b68ee",
        "mediumspringgreen" => "00fa9a",
        "mediumturquoise" => "48d1cc",
        "mediumvioletred" => "c71585",
        "midnightblue" => "191970",
        "mintcream" => "f5fffa",
        "mistyrose" => "ffe4e1",
        "moccasin" => "ffe4b5",
        "navajowhite" => "ffdead",
        "navy" => "000080",
        "oldlace" => "fdf5e6",
        "olive" => "808000",
        "olivedrab" => "6b8e23",
        "orange" => "ffa500",
        "orangered" => "ff4500",
        "orchid" => "da70d6",
        "palegoldenrod" => "eee8aa",
        "palegreen" => "98fb98",
        "paleturquoise" => "afeeee",
        "palevioletred" => "db7093",
        "papayawhip" => "ffefd5",
        "peachpuff" => "ffdab9",
        "peru" => "cd853f",
        "pink" => "ffc0cb",
        "plum" => "dda0dd",
        "powderblue" => "b0e0e6",
        "purple" => "800080",
        "rebeccapurple" => "663399",
        "red" => "ff0000",
        "rosybrown" => "bc8f8f",
        "royalblue" => "4169e1",
        "saddlebrown" => "8b4513",
        "salmon" => "fa8072",
        "sandybrown" => "f4a460",
        "seagreen" => "2e8b57",
        "seashell" => "fff5ee",
        "sienna" => "a0522d",
        "silver" => "c0c0c0",
        "skyblue" => "87ceeb",
        "slateblue" => "6a5acd",
        "slategray" => "708090",
        "slategrey" => "708090",
        "snow" => "fffafa",
        "springgreen" => "00ff7f",
        "steelblue" => "4682b4",
        "tan" => "d2b48c",
        "teal" => "008080",
        "thistle" => "d8bfd8",
        "tomato" => "ff6347",
        "turquoise" => "40e0d0",
        "violet" => "ee82ee",
        "wheat" => "f5deb3",
        "white" => "ffffff",
        "whitesmoke" => "f5f5f5",
        "yellow" => "ffff00",
        "yellowgreen" => "9acd32",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_colours() {
        for s in [
            "25.4mm", "2.54cm", "1in", "72pt", "6pc", "4em", "8ex", "50%",
        ] {
            assert!((length(s, 192., 24.).unwrap() - 96.).abs() < 0.001)
        }
        let parse = |v| color(v, [1; 4]);
        for s in [
            "#F008",
            "#ff000088",
            "rgba(255,0,0,0.533)",
            "hsl(0 100% 50% / 53.3%)",
        ] {
            assert_eq!(parse(s), Some([255, 0, 0, 136]));
        }
        assert_eq!(parse("rgb(100% 0 0 / 50%)"), Some([255, 0, 0, 128]));
        assert_eq!(parse("hsl(.5turn 100% 50%)"), Some([0, 255, 255, 255]));
        assert_eq!(parse("LightGoldenRodYellow"), Some([250, 250, 210, 255]));
        assert_eq!(parse("#00f icc-color(foo,0.1)"), parse("blue"));
        for s in ["#ff", "foo", "rgb(1,2)", "#ggg", "rgb(1,2,3"] {
            assert!(parse(s).is_none())
        }
    }

    #[test]
    fn modern_colour_components_use_their_own_scales() {
        for (s, expected) in [
            ("hsl(120 100 50)", [0, 255, 0, 255]),
            ("hsl(74 100 50)", [196, 255, 0, 255]),
            ("hsl(-.5turn 60% 50 / 20%)", [51, 204, 204, 51]),
            ("HSLA(300 70% 50% / 0.6)", [217, 38, 217, 153]),
            ("hsl(600grad 100% 50%)", [0, 255, 255, 255]),
            ("hsl(2e38turn 100% 50%)", [255, 0, 0, 255]),
            ("hsl(120 -40 25)", [64, 64, 64, 255]),
            ("rgb(none 50% 20 / 40%)", [0, 128, 20, 102]),
            ("rgb(10 200 100/50%)", [10, 200, 100, 128]),
            ("rgb(999 -1 5e1% / 3)", [255, 0, 128, 255]),
            ("rgba(100%, 50%, 0%, 25%)", [255, 128, 0, 64]),
            ("hsl(none 100% 50% / none)", [255, 0, 0, 0]),
            ("hwb(150 20% 10%)", [51, 230, 140, 255]),
            ("hwb(45 40 80 / .5)", [85, 85, 85, 128]),
            ("hwb(45 150% 50%)", [191, 191, 191, 255]),
            ("hwb(3 95% 7%)", [238, 238, 238, 255]),
            ("color(srgb 0 .5 20% / 80%)", [0, 128, 51, 204]),
            ("color(srgb-linear 0 .5 1)", [0, 188, 255, 255]),
            ("rebeccapurple", [102, 51, 153, 255]),
            (
                "#0f0 icc-color(acmecmyk, 0.11, 0.48, 0.83, 0.00)",
                [0, 255, 0, 255],
            ),
        ] {
            assert_eq!(color(s, [1; 4]), Some(expected), "{s}");
        }
    }

    #[test]
    fn invalid_colour_tokens_keep_the_previous_declaration_available() {
        for s in [
            "#+1+2+3",
            "#f☃",
            "rgb(0,100%,30)",
            "rgb(0,185,,0)",
            "rgb(0,185,0/0.5)",
            "rgb(0 185 0 0.5)",
            "rgb(0,0,0,)",
            "rgb(1, 2 3)",
            "rgb(none,0,0)",
            "rgb(0 0 0 /)",
            "rgb(0 / 0 0)",
            "rgba(0 0 0/20 %)",
            "rgb(1. 0 0)",
            "hsl(0,20% 30%)",
            "hsl(30,100,50)",
            "hsl(20foo 100% 50%)",
            "hsl(1e9999turn 100% 50%)",
            "hwb(0,0%,0%)",
            "color(srgb 0 1)",
            "color(srgb 1,0,0)",
            "color(foo 1 1 1)",
            "redicc-color(foo,1)",
            "red icc-color(foo,0) extra",
        ] {
            assert_eq!(color(s, [1; 4]), None, "{s}");
        }
    }
}
