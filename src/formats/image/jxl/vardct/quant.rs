//! JPEG XL dequantisation matrices. Parse parameters for every shape, but
//! build weight arrays only for the transforms present in this frame.
use super::super::{Bits, Global, Info, Result, Stop, modular, tables::*};

type Bands = [Vec<f32>; 3];
const BAD: &str = "Invalid JPEG XL dequantisation matrix";

fn rows(b: &mut Bits<'_>, n: usize) -> Result<Bands> {
    let mut data: Bands = Default::default();
    for band in &mut data {
        for _ in 0..n {
            band.push(b.half()?)
        }
    }
    Ok(data)
}
fn dct(b: &mut Bits<'_>) -> Result<Bands> {
    let n = 1 + b.get(4)?;
    let mut bands = rows(b, n)?;
    for band in &mut bands {
        band[0] *= 64.
    }
    Ok(bands)
}

struct Parameters {
    kind: usize,
    main: Bands,
    rect: Bands,
    small: Bands,
}
impl Parameters {
    fn defaults(id: usize) -> Self {
        Self {
            kind: match id {
                1 => 1,
                2 => 2,
                3 => 3,
                9 => 4,
                10 => 5,
                _ => 6,
            },
            main: DEFAULTS[id].map(|c| c.to_vec()),
            rect: if id == 3 {
                SMALL.map(Vec::from)
            } else {
                RECT.map(Vec::from)
            },
            small: SMALL.map(Vec::from),
        }
    }
    fn read(
        b: &mut Bits<'_>,
        id: usize,
        mode: usize,
        gm: &Global,
        depth: usize,
        nlf: usize,
        stop: Stop<'_>,
    ) -> Result<Self> {
        if mode == 0 {
            return Ok(Self::defaults(id));
        }
        if mode < 6 && !matches!(id, 0..=3 | 9 | 10) {
            return Err(BAD);
        }
        let mut q = Self {
            kind: mode,
            main: Default::default(),
            rect: Default::default(),
            small: Default::default(),
        };
        match mode {
            1..=5 => {
                q.main = rows(b, [0, 3, 6, 2, 1, 9][mode])?;
                if mode == 5 {
                    for c in &mut q.main {
                        for v in &mut c[..6] {
                            *v *= 64.
                        }
                    }
                }
                if mode >= 3 {
                    q.rect = dct(b)?
                }
                if mode == 5 {
                    q.small = dct(b)?
                }
            }
            6 => q.main = dct(b)?,
            _ => {
                let denom = b.half()?;
                let shape = Info::new(MW[id], MH[id]);
                let chans = modular::stream(
                    b,
                    gm.tree.as_ref(),
                    depth,
                    1 + 3 * nlf + id,
                    &[shape; 3],
                    stop,
                )?;
                for (target, ch) in q.main.iter_mut().zip(chans) {
                    *target = ch.pixels.into_iter().map(|v| v as f32 * denom).collect();
                }
            }
        }
        Ok(q)
    }
    fn build(self, id: usize) -> Result<Bands> {
        let (w, h) = (MW[id], MH[id]);
        let mut bands: Bands = Default::default();
        for (k, values) in bands.iter_mut().enumerate() {
            let p = &self.main[k];
            *values = match self.kind {
                6 => weights(p, w, h)?,
                7 => p.clone(),
                _ => {
                    let mut v = vec![1.; 64];
                    let small = if self.kind == 3 {
                        weights(&self.rect[k], 4, 4)?
                    } else if self.kind == 5 {
                        weights(&self.small[k], 4, 4)?
                    } else {
                        vec![]
                    };
                    let rect = if self.kind >= 4 {
                        weights(&self.rect[k], 8, 4)?
                    } else {
                        vec![]
                    };
                    let afv = if self.kind == 5 {
                        levels(&p[5..])?
                    } else {
                        vec![]
                    };
                    for (i, entry) in v.iter_mut().enumerate() {
                        let (x, y) = (i % 8, i / 8);
                        *entry = match self.kind {
                            1 => match i {
                                0 => 1.,
                                1 | 8 => p[1],
                                9 => p[2],
                                _ => p[0],
                            },
                            2 if i == 0 => 1.,
                            2 => {
                                let shift = x.max(y).ilog2() as usize;
                                p[2 * shift + usize::from(x.min(y) >= 1 << shift)]
                            }
                            3 => {
                                small[(y / 2) * 4 + x / 2]
                                    / match i {
                                        1 | 8 => p[0],
                                        9 => p[1],
                                        _ => 1.,
                                    }
                            }
                            4 => rect[(y / 2) * 8 + x] / if i == 8 { p[0] } else { 1. },
                            _ if y & 1 == 1 => {
                                if i == 8 {
                                    p[0]
                                } else {
                                    rect[y / 2 * 8 + x]
                                }
                            }
                            _ if x & 1 == 1 => {
                                if i == 1 {
                                    p[1]
                                } else {
                                    small[y / 2 * 4 + x / 2]
                                }
                            }
                            _ => {
                                const F: [f32; 16] = [
                                    0., 0., 0.8517779, 5.3777843, 0., 0., 4.734748, 5.4492455,
                                    1.659827, 4., 7.275749, 10.423227, 2.6629324, 7.6306577,
                                    8.962389, 12.971662,
                                ];
                                match y / 2 * 4 + x / 2 {
                                    0 => 1.,
                                    4 => p[2],
                                    1 => p[3],
                                    5 => p[4],
                                    idx => interpolate(F[idx] - F[2], F[15] - F[2] + 1e-6, &afv),
                                }
                            }
                        }
                    }
                    v
                }
            };
            for v in values {
                if self.kind != 7 {
                    *v = 1. / *v
                }
                if *v <= 0. || *v >= 1e8 || !v.is_finite() {
                    return Err(BAD);
                }
            }
        }
        Ok(bands)
    }
}
fn levels(p: &[f32]) -> Result<Vec<f32>> {
    let mut bands = p.to_vec();
    for i in 1..bands.len() {
        let n = bands[i];
        bands[i] = bands[i - 1] * if n > 0. { 1. + n } else { 1. / (1. - n) };
    }
    if bands.iter().any(|&v| v <= 0. || !v.is_finite()) {
        return Err(BAD);
    }
    Ok(bands)
}
fn interpolate(pos: f32, max: f32, bands: &[f32]) -> f32 {
    if bands.len() == 1 {
        return bands[0];
    }
    let s = pos * (bands.len() - 1) as f32 / max;
    let i = (s as usize).min(bands.len() - 2);
    let a = bands[i];
    a * (bands[i + 1] / a).powf(s - i as f32)
}
fn weights(p: &[f32], w: usize, h: usize) -> Result<Vec<f32>> {
    let levels = levels(p)?;
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 / (w - 1) as f32;
            let dy = y as f32 / (h - 1) as f32;
            out.push(interpolate(
                (dx * dx + dy * dy).sqrt(),
                std::f32::consts::SQRT_2 + 1e-6,
                &levels,
            ));
        }
    }
    Ok(out)
}

pub(super) fn matrices(
    b: &mut Bits<'_>,
    used: [bool; 17],
    gm: &Global,
    depth: usize,
    nlf: usize,
    stop: Stop<'_>,
) -> Result<[Bands; 17]> {
    let default = b.flag()?;
    let mut out: [Bands; 17] = std::array::from_fn(|_| Default::default());
    for (i, row) in out.iter_mut().enumerate() {
        let mode = if default { 0 } else { b.get(3)? };
        if !used[i] && mode == 0 {
            continue;
        }
        let params = Parameters::read(b, i, mode, gm, depth, nlf, stop)?;
        if used[i] {
            *row = params.build(i)?
        }
    }
    Ok(out)
}
