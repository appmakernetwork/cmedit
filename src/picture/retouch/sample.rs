use super::{Image, Mask, Patch, Pixel, Point, Stop, check};

#[derive(Clone, Copy, Debug)]
pub(super) enum Offset {
    Integer(isize, isize),
    Fractional(f64, f64),
}

impl Offset {
    pub(super) fn new(p: Point) -> Self {
        let (x, y) = (p.x as f64, p.y as f64);
        if x.abs() < 1e9
            && y.abs() < 1e9
            && (x - x.round()).abs() < 1e-9
            && (y - y.round()).abs() < 1e-9
        {
            Self::Integer(x.round() as isize, y.round() as isize)
        } else {
            Self::Fractional(x, y)
        }
    }

    /// Integer alignment retains hidden colour under transparent pixels.
    /// Fractional taps are interpolated in premultiplied space instead.
    #[inline]
    pub(super) fn sample(self, img: &Image, x: usize, y: usize) -> [f64; 4] {
        match self {
            Self::Integer(dx, dy) => {
                let sx = x.saturating_add_signed(dx).min(img.width - 1);
                let sy = y.saturating_add_signed(dy).min(img.height - 1);
                img.pixels[sy * img.width + sx].map(f64::from)
            }
            Self::Fractional(dx, dy) => {
                let axis = |v: f64, n: usize| {
                    let f = v.floor().clamp(-1., n as f64);
                    (
                        (f as usize).min(n - 1),
                        ((f + 1.) as usize).min(n - 1),
                        (v - f).clamp(0., 1.),
                    )
                };
                let (x0, x1, ax) = axis(x as f64 + dx, img.width);
                let (y0, y1, ay) = axis(y as f64 + dy, img.height);
                let mut sum = [0.; 4];
                for (y, wy) in [(y0, 1. - ay), (y1, ay)] {
                    for (x, wx) in [(x0, 1. - ax), (x1, ax)] {
                        let pixel = img.pixels[y * img.width + x];
                        let alpha = wx * wy * pixel[3] as f64;
                        for c in 0..3 {
                            sum[c] += alpha * pixel[c] as f64;
                        }
                        sum[3] += alpha;
                    }
                }
                if sum[3] > 0. {
                    for c in 0..3 {
                        sum[c] /= sum[3];
                    }
                }
                sum
            }
        }
    }
}

#[inline]
pub(super) fn blend(dst: Pixel, src: [f64; 4], cov: u8) -> Pixel {
    if cov == 255 {
        return src.map(|v| (v + 0.5) as u8);
    }
    let t = cov as f64 / 255.;
    let wd = (1. - t) * dst[3] as f64;
    let ws = t * src[3];
    let a = wd + ws;
    if a <= 1e-12 {
        return [0; 4];
    }
    let inv = 1. / a;
    let mut out = [0, 0, 0, (a + 0.5) as u8];
    for c in 0..3 {
        out[c] = ((wd * dst[c] as f64 + ws * src[c]) * inv + 0.5) as u8;
    }
    out
}

impl Mask {
    pub(super) fn clone_patch(
        &self,
        dest: &Image,
        source: &Image,
        offset: Offset,
        stop: Stop<'_>,
    ) -> Result<Patch, &'static str> {
        let r = self.rect;
        let mut data = Vec::with_capacity(r.w * r.h);
        for (j, row) in self.coverage.chunks_exact(r.w).enumerate() {
            check(stop)?;
            let y = r.y + j;
            for (i, &cov) in row.iter().enumerate() {
                let x = r.x + i;
                let dst = dest.pixels[y * dest.width + x];
                data.push(if cov == 0 {
                    dst
                } else {
                    blend(dst, offset.sample(source, x, y), cov)
                });
            }
        }
        Ok(Patch {
            x: r.x,
            y: r.y,
            width: r.w,
            data,
        })
    }
}
