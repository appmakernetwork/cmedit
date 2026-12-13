//! Colour-domain conversion, ordered dither and EXIF-style orientation.
use super::{Domain, Header, Image, Result, Stop, Surface, check};
use std::sync::LazyLock;
static SRGB: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..=4096)
        .map(|i| {
            let v = i as f64 / 4096.;
            (255.
                * if v <= 0.0031308 {
                    12.92 * v
                } else {
                    1.055 * v.powf(1. / 2.4) - 0.055
                }) as f32
        })
        .collect()
});
fn srgb(tab: &[f32], v: f32) -> f32 {
    let x = v.clamp(0., 1.) * 4096.;
    let i = (x as usize).min(4095);
    tab[i] + (x - i as f32) * (tab[i + 1] - tab[i])
}

struct Convert<'a> {
    matrix: &'a [f32; 16],
    bias: [f32; 3],
    intensity: f32,
    grey: bool,
    table: &'a [f32],
}
impl<'a> Convert<'a> {
    fn new(ih: &'a Header) -> Self {
        let bias = std::array::from_fn(|i| {
            let v = ih.opsin[9 + i];
            v.signum() * v.abs().powf(1. / 3.)
        });
        Self {
            matrix: &ih.opsin,
            bias,
            intensity: 255. / ih.intensity,
            grey: ih.grey,
            table: &SRGB,
        }
    }
    fn pixel(&self, src: &Surface, i: usize) -> [f32; 3] {
        if src.colour.len() == 1 {
            return [255. * src.colour[0][i]; 3];
        }
        let [x, y, z] = [0, 1, 2].map(|p: usize| src.colour[p][i]);
        match src.domain {
            Domain::Encoded => [255. * x, 255. * y, 255. * z],
            Domain::Xyb => {
                let mut lms = [y + x, y - x, z];
                for (i, k) in lms.iter_mut().enumerate() {
                    let v = *k - self.bias[i];
                    *k = (v * v * v + self.matrix[9 + i]) * self.intensity;
                }
                let [l, m, s] = lms;
                let channel = |k: usize| {
                    let c = &self.matrix[3 * k..];
                    srgb(self.table, c[0] * l + c[1] * m + c[2] * s)
                };
                if self.grey {
                    [channel(1); 3]
                } else {
                    [0, 1, 2].map(channel)
                }
            }
            Domain::Ycbcr => {
                let v = y + 128. / 255.;
                if self.grey {
                    [255. * v; 3]
                } else {
                    [
                        v + 1.402 * z,
                        v - (0.114 * 1.772 / 0.587) * x - (0.299 * 1.402 / 0.587) * z,
                        v + 1.772 * x,
                    ]
                    .map(|v| 255. * v)
                }
            }
        }
    }
}

pub(super) fn image(ih: &Header, img: &Surface, stop: Stop<'_>) -> Result<Image> {
    // The eight-row dither in the reference repeats the first four columns.
    const BAYER: [u8; 32] = [
        0, 32, 8, 40, 48, 16, 56, 24, 12, 44, 4, 36, 60, 28, 52, 20, 3, 35, 11, 43, 51, 19, 59, 27,
        15, 47, 7, 39, 63, 31, 55, 23,
    ];
    let (w, h) = (img.w, img.h);
    let (ow, oh) = if ih.orientation >= 5 { (h, w) } else { (w, h) };
    let cv = Convert::new(ih);
    let alpha = ih
        .extra
        .iter()
        .position(|e| e.kind == 0)
        .map(|k| &img.extra[k]);
    let spots: Vec<_> = ih
        .extra
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == 2)
        .collect();
    let mut out = Image::new(ow, oh, "JPEG XL")?;
    for y in 0..h {
        check(stop)?;
        for x in 0..w {
            let i = y * img.stride + x;
            let mut rgb = cv.pixel(img, i);
            for &(index, ec) in &spots {
                let mix = img.extra[index][i] * ec.spot[3];
                for (c, &spot) in rgb.iter_mut().zip(&ec.spot) {
                    *c = mix * spot * 255. + (1. - mix) * *c
                }
            }
            let d = (BAYER[(y & 7) * 4 + (x & 3)] as f32 + 0.5) / 64. - 0.5;
            let [r, g, b] = rgb.map(|v| (v + d + 0.5) as u8);
            let a = alpha.map_or(255, |p| (p[i] * 255. + 0.5) as u8);
            let (xx, yy) = match ih.orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                8 => (y, w - 1 - x),
                _ => (x, y),
            };
            out.pixels[yy * ow + xx] = [r, g, b, a];
        }
    }
    Ok(out)
}

/// Reference frames are composited before dithering. In particular XYB
/// conversion must retain out-of-range values until the final display.
pub(super) fn encode(ih: &Header, img: &mut Surface, stop: Stop<'_>) -> Result<()> {
    if img.domain == Domain::Encoded {
        return Ok(());
    }
    let cv = Convert::new(ih);
    for y in 0..img.h {
        check(stop)?;
        for x in 0..img.w {
            let i = y * img.stride + x;
            let vals = if img.domain == Domain::Xyb {
                let a = img.colour[0][i];
                let b = img.colour[1][i];
                let c = img.colour[2][i];
                let mut lms = [b + a, b - a, c];
                for (j, k) in lms.iter_mut().enumerate() {
                    let v = *k - cv.bias[j];
                    *k = (v * v * v + cv.matrix[9 + j]) * cv.intensity;
                }
                [0, 1, 2].map(|j: usize| {
                    let m = &cv.matrix[3 * j..];
                    let v = m[0] * lms[0] + m[1] * lms[1] + m[2] * lms[2];
                    let z = v.abs();
                    v.signum()
                        * if z <= 0.0031308 {
                            12.92 * z
                        } else {
                            1.055 * z.powf(1. / 2.4) - 0.055
                        }
                })
            } else {
                cv.pixel(img, i).map(|v| v / 255.)
            };
            for (plane, val) in img.colour.iter_mut().zip(vals) {
                plane[i] = val
            }
        }
    }
    if ih.grey {
        img.colour.swap(0, 1);
        img.colour.truncate(1);
    }
    img.domain = Domain::Encoded;
    Ok(())
}
