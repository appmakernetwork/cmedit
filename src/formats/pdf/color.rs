//! PDF device and calibrated colour spaces. ICC profiles use their declared
//! alternate space. Indexed tables expand once, never once per pixel.
use super::{Pdf, function::Function, object::Value};
use crate::vector::Pixel;
pub(super) enum Space {
    Gray,
    Rgb,
    Cmyk,
    CalGray(f32),
    CalRgb([f32; 3], [f32; 9], [f32; 3]),
    Lab([f32; 3], [f32; 4]),
    Indexed(Vec<Pixel>),
    Tint(usize, Box<Self>, Box<Function>),
    Invisible(usize),
    Pattern(Box<Self>),
}
fn srgb(x: f32) -> f32 {
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}
fn xyz(wp: [f32; 3], p: [f32; 3]) -> [f32; 3] {
    let brad = |[a, b, c]: [f32; 3]| {
        [
            0.8951 * a + 0.2664 * b - 0.1614 * c,
            -0.7502 * a + 1.7135 * b + 0.0367 * c,
            0.0389 * a - 0.0685 * b + 1.0296 * c,
        ]
    };
    let white = brad(wp);
    let d65 = brad([0.95047, 1., 1.08883]);
    let v = brad(p);
    let [a, b, c] = std::array::from_fn(|i| {
        v[i] * if white[i] == 0. {
            1.
        } else {
            d65[i] / white[i]
        }
    });
    let x = 0.9869929 * a - 0.1470543 * b + 0.1599627 * c;
    let y = 0.4323053 * a + 0.5183603 * b + 0.0492912 * c;
    let z = -0.0085287 * a + 0.0400428 * b + 0.9684867 * c;
    [
        3.2404542 * x - 1.5371385 * y - 0.4985314 * z,
        -0.969266 * x + 1.8760108 * y + 0.041556 * z,
        0.0556434 * x - 0.2040259 * y + 1.0572252 * z,
    ]
    .map(srgb)
}
fn byte(v: f32) -> u8 {
    (v * 255.).round() as u8
}
fn rgba([r, g, b]: [f32; 3]) -> Pixel {
    [byte(r), byte(g), byte(b), 255]
}
pub(super) fn cmyk(c: f32, m: f32, y: f32, k: f32) -> Pixel {
    // Measured corner colours from Cmedit.PdfImage. Interpolate each
    // dimension, starting with black so it stays independent of chroma.
    let mut v = [
        [1., 1., 1.],
        [0.1373, 0.1216, 0.1255],
        [1., 0.949, 0.],
        [0.1098, 0.102, 0.],
        [0.9255, 0., 0.549],
        [0.1412, 0., 0.],
        [0.9294, 0.1098, 0.1412],
        [0.1333, 0., 0.],
        [0., 0.6784, 0.9373],
        [0., 0.0588, 0.1412],
        [0., 0.651, 0.3137],
        [0., 0.0745, 0.],
        [0.1804, 0.1922, 0.5725],
        [0., 0., 0.0078],
        [0.2118, 0.2119, 0.2235],
        [0., 0., 0.],
    ];
    let mut size = 8;
    for a in [k, y, m, c] {
        for i in 0..size {
            v[i] = std::array::from_fn(|j| v[2 * i][j] * (1. - a) + v[2 * i + 1][j] * a)
        }
        size /= 2
    }
    rgba(v[0])
}
impl Space {
    pub fn read(pdf: &Pdf, resources: &Value, v: &Value, budget: &mut usize) -> Self {
        Self::parse(pdf, resources, v, budget, 0).unwrap_or(Self::Gray)
    }
    fn parse(
        file: &Pdf,
        res: &Value,
        val: &Value,
        budget: &mut usize,
        depth: usize,
    ) -> Option<Self> {
        if depth >= 12 {
            return None;
        }
        let v = file.resolve(val);
        let name = if v.array().is_empty() {
            v.name()
        } else {
            v.at(0).name()
        };
        let child = |s: &Value, b: &mut usize| Self::parse(file, res, s, b, depth + 1);
        let device = |key: &str, default: Self, budget: &mut usize| {
            let alias = file.field(file.field(res, "ColorSpace"), key);
            if matches!(alias, Value::Null) {
                return default;
            }
            // A device alternate inside its own default must not reapply
            // the override. The default must retain the component count.
            Self::parse(file, &Value::Null, alias, budget, depth + 1)
                .filter(|s| s.channels() == default.channels())
                .unwrap_or(default)
        };
        let d = file.resolve(v.at(1));
        let white = || {
            file.field(d, "WhitePoint")
                .nums()
                .unwrap_or([0.9505, 1., 1.089])
        };
        Some(match name {
            "DeviceGray" | "G" => device("DefaultGray", Self::Gray, budget),
            "DeviceRGB" | "RGB" => device("DefaultRGB", Self::Rgb, budget),
            "DeviceCMYK" | "CMYK" => device("DefaultCMYK", Self::Cmyk, budget),
            "Pattern" => Self::Pattern(Box::new(child(d, budget).unwrap_or(Self::Gray))),
            "CalGray" => Self::CalGray(file.field(d, "Gamma").num().unwrap_or(1.)),
            "Lab" => Self::Lab(
                white(),
                file.field(d, "Range")
                    .nums()
                    .unwrap_or([-100., 100., -100., 100.]),
            ),
            "CalRGB" => Self::CalRgb(
                white(),
                file.field(d, "Matrix")
                    .nums()
                    .unwrap_or([1., 0., 0., 0., 1., 0., 0., 0., 1.]),
                file.field(d, "Gamma").nums().unwrap_or([1.; 3]),
            ),
            "ICCBased" => child(d.get("Alternate"), budget)
                .filter(|s| file.field(d, "N").int().is_none_or(|n| s.channels() == n))
                .unwrap_or_else(|| match file.field(d, "N").int() {
                    Some(1) => Self::Gray,
                    Some(4) => Self::Cmyk,
                    _ => Self::Rgb,
                }),
            "Indexed" | "I" => {
                let base = child(d, budget)?;
                let high = file.resolve(v.at(2)).int()?.min(255);
                let table = file.resolve(v.at(3));
                let stream;
                let bytes = if let Some(id) = v.at(3).id().filter(|&i| file.raw(i).is_some()) {
                    stream = file.stream(id, budget).ok()?;
                    &*stream
                } else {
                    table.bytes()
                };
                let mut palette = vec![];
                for i in 0..=high {
                    let mut items = [0.; 16];
                    for (j, x) in items.iter_mut().enumerate().take(base.channels()) {
                        let b = bytes
                            .get(i * base.channels() + j)
                            .copied()
                            .unwrap_or_default();
                        let (a, z) = base.range(j, 8);
                        *x = a + (z - a) * b as f32 / 255.
                    }
                    palette.push(base.pixel(&items))
                }
                Self::Indexed(palette)
            }
            "Separation" | "DeviceN" => {
                let n = d.array().len().clamp(1, 16);
                if d.name() == "None"
                    || (!d.array().is_empty() && d.array().iter().all(|v| v.name() == "None"))
                {
                    Self::Invisible(n)
                } else {
                    Self::Tint(
                        n,
                        Box::new(child(v.at(2), budget)?),
                        Box::new(Function::read(file, v.at(3), budget)?),
                    )
                }
            }
            "" => return None,
            k => child(file.field(res, "ColorSpace").get(k), budget)?,
        })
    }
    pub fn channels(&self) -> usize {
        match self {
            Self::Gray | Self::CalGray(_) | Self::Indexed(_) => 1,
            Self::Cmyk => 4,
            Self::Invisible(n) | Self::Tint(n, ..) => *n,
            Self::Pattern(p) => p.channels(),
            _ => 3,
        }
    }
    pub fn range(&self, i: usize, bits: usize) -> (f32, f32) {
        match self {
            Self::Indexed(_) => (0., ((1u32 << bits) - 1) as f32),
            Self::Lab(_, r) => {
                if i == 0 {
                    (0., 100.)
                } else if i == 1 {
                    (r[0], r[1])
                } else {
                    (r[2], r[3])
                }
            }
            _ => (0., 1.),
        }
    }
    pub fn cost(&self) -> usize {
        match self {
            Self::Tint(_, base, f) => f.cost() + base.cost(),
            Self::Lab(..) | Self::CalRgb(..) => 8,
            _ => 1,
        }
    }
    pub fn device(v: &[f32]) -> Pixel {
        match v.len() {
            3 => Self::Rgb.pixel(v),
            4 => Self::Cmyk.pixel(v),
            _ => Self::Gray.pixel(v),
        }
    }
    pub fn pixel(&self, v: &[f32]) -> Pixel {
        let val = |i: usize| v.get(i).copied().unwrap_or(0.);
        let c = |i| val(i).clamp(0., 1.);
        match self {
            Self::Gray => rgba([c(0); 3]),
            Self::Rgb => rgba([c(0), c(1), c(2)]),
            Self::Cmyk => cmyk(c(0), c(1), c(2), c(3)),
            Self::CalGray(g) => rgba([srgb(c(0).powf(*g)); 3]),
            Self::Lab(w, r) => {
                let limit = |x: f32, a: f32, b: f32| x.clamp(a.min(b), a.max(b));
                let fy = (val(0).clamp(0., 100.) + 16.) / 116.;
                let l = [
                    fy + limit(val(1), r[0], r[1]) / 500.,
                    fy,
                    fy - limit(val(2), r[2], r[3]) / 200.,
                ];
                rgba(xyz(
                    *w,
                    std::array::from_fn(|i| {
                        let t = l[i];
                        w[i] * if t > 6. / 29. {
                            t * t * t
                        } else {
                            108. / 841. * (t - 4. / 29.)
                        }
                    }),
                ))
            }
            Self::CalRgb(w, m, g) => {
                let (a, b, d) = (c(0).powf(g[0]), c(1).powf(g[1]), c(2).powf(g[2]));
                rgba(xyz(
                    *w,
                    std::array::from_fn(|i| a * m[i] + b * m[i + 3] + d * m[i + 6]),
                ))
            }
            Self::Indexed(pal) => pal[(val(0).round() as usize).min(pal.len() - 1)],
            Self::Invisible(_) => [0; 4],
            Self::Tint(n, base, f) => base.pixel(&f.eval(&v[..v.len().min(*n)])),
            Self::Pattern(p) => p.pixel(v),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/original/pdf_color.rs"]
pub(crate) mod original_pdf_color;
