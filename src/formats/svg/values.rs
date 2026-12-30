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
pub(super) fn fraction(mut s: &str) -> Option<f32> {
    let n = number(&mut s)?;
    Some(
        match s.trim() {
            "" => n,
            "%" => n / 100.,
            _ => return None,
        }
        .clamp(0., 1.),
    )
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
    if !s.is_ascii() {
        return None;
    }
    let mut rgba = [255; 4];
    let bytes = match s.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    for (i, p) in rgba.iter_mut().enumerate().take(s.len() / bytes) {
        let v = u8::from_str_radix(&s[i * bytes..][..bytes], 16).ok()?;
        *p = if bytes == 1 { v * 17 } else { v }
    }
    Some(rgba)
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
    let lower = s.to_ascii_lowercase();
    let s = lower.split("icc-color(").next()?.trim();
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
    let parts: Vec<_> = args
        .strip_suffix(')')?
        .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '/')
        .filter(|x| !x.is_empty())
        .take(5)
        .collect();
    if !matches!(parts.len(), 3 | 4) {
        return None;
    }
    let alpha = if parts.len() == 4 {
        fraction(parts[3])?
    } else {
        1.
    };
    let rgb = match name {
        "rgb" | "rgba" => {
            let chan = |mut s: &str| {
                let x = number(&mut s)?;
                Some(match s {
                    "" => x / 255.,
                    "%" => x / 100.,
                    _ => return None,
                })
            };
            [chan(parts[0])?, chan(parts[1])?, chan(parts[2])?]
        }
        "hsl" | "hsla" => {
            let h = angle(parts[0])?.to_degrees() / 30.;
            let sat = fraction(parts[1])?;
            let l = fraction(parts[2])?;
            let channel = |n: f32| {
                let k = (n + h).rem_euclid(12.);
                l - sat * l.min(1. - l) * (k - 3.).min(9. - k).clamp(-1., 1.)
            };
            [channel(0.), channel(8.), channel(4.)]
        }
        _ => return None,
    };
    let [r, g, b] = rgb.map(|v| (v * 255.).round() as u8);
    Some([r, g, b, (alpha * 255.).round() as u8])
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
}
