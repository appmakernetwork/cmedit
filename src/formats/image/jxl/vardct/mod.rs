//! VarDCT frame reconstruction. Decode the low-frequency groups first.
//! Each pass adds integer coefficients to the same three planes. Convert
//! them to floats only after the final pass has consumed every group.
use super::{
    Bits, Channel, Code, Domain, Frame, Global, Group, Header, Info, Result, Stop, Surface, Toc,
    area, bits::nbits, check, extras, lf_scale, modular, sample_layout, tables::*,
};
mod hf;
mod quant;
mod transform;
use hf::{Contexts, Pass};

const BAD: &str = "Invalid JPEG XL transform block";
fn transposed(t: usize) -> bool {
    !matches!(t,1..=3|12..=17) && BH[t] >= BW[t]
}

struct Params {
    low: [f32; 3],
    factor: f32,
    global: f32,
    lfq: f32,
    contexts: Contexts,
    base: [f32; 2],
    correlation: [f32; 2],
}
impl Params {
    fn read(b: &mut Bits<'_>) -> Result<Self> {
        let low = lf_scale(b)?;
        let global = b.num([(1, 11), (2049, 11), (4097, 12), (8193, 16)])? as f32;
        let lfq = b.num([(16, 0), (1, 5), (1, 8), (1, 16)])? as f32;
        let contexts = Contexts::read(b)?;
        let (factor, base, delta) = if b.flag()? {
            (84., [0., 1.], [0., 0.])
        } else {
            let factor = b.num([(84, 0), (256, 0), (2, 8), (258, 16)])? as f32;
            (
                factor,
                [b.half()?, b.half()?],
                [b.get(8)? as f32 - 128., b.get(8)? as f32 - 128.],
            )
        };
        let correlation = std::array::from_fn(|k| base[k] + delta[k] / factor);
        Ok(Self {
            low,
            global,
            lfq,
            contexts,
            factor,
            base,
            correlation,
        })
    }
}
#[derive(Clone, Copy)]
struct Block {
    kind: u8,
    low: u8,
    quant: u32,
}
impl Block {
    const EMPTY: u8 = 255;
    const CONTINUATION: u8 = 254;
    fn start(self) -> bool {
        self.kind < Self::CONTINUATION
    }
}
struct Grid {
    bw: usize,
    bh: usize,
    cols64: usize,
    hsub: bool,
    vsub: bool,
    shifts: [(usize, usize); 3],
    strides: [usize; 3],
    planes: [Vec<i32>; 3],
    low: [Vec<f32>; 3],
    blocks: Vec<Block>,
    sigma: Vec<f32>,
    mix: Vec<[i32; 2]>,
    used: [bool; 17],
}
impl Grid {
    fn new(f: &Frame) -> Result<Self> {
        let (w, h) = f.dims();
        let hsub = f.jpeg.iter().any(|&v| v == 1 || v == 2);
        let vsub = f.jpeg.iter().any(|&v| v == 1 || v == 3);
        let shifts = f.jpeg.map(|v| match v {
            0 => (hsub as usize, vsub as usize),
            1 => (0, 0),
            2 => (0, vsub as usize),
            _ => (hsub as usize, 0),
        });
        let bw = w.div_ceil(8).next_multiple_of(1 << hsub as usize);
        let bh = h.div_ceil(8).next_multiple_of(1 << vsub as usize);
        if bw * bh > 320 * 1024 {
            return Err("JPEG XL padded image exceeds limit");
        }
        let cols64 = w.div_ceil(64);
        let strides = shifts.map(|(x, _)| (bw >> x) * 8);
        let planes = shifts.map(|(x, y)| vec![0; (bw >> x) * (bh >> y) * 64]);
        let low = shifts.map(|(x, y)| vec![0.; (bw >> x) * (bh >> y)]);
        Ok(Self {
            bw,
            bh,
            cols64,
            hsub,
            vsub,
            shifts,
            strides,
            planes,
            low,
            blocks: vec![
                Block {
                    kind: Block::EMPTY,
                    quant: 0,
                    low: 0
                };
                bw * bh
            ],
            sigma: vec![0.; bw * bh],
            mix: vec![[0; 2]; cols64 * h.div_ceil(64)],
            used: [false; 17],
        })
    }
    fn subsampled(&self) -> bool {
        self.hsub || self.vsub
    }
    fn place(
        &mut self,
        r: Rect,
        info: &Channel,
        sharp: &Channel,
        params: &Params,
        f: &Frame,
    ) -> Result<()> {
        let count = info.info.w;
        let mut k = 0;
        let base = f.sigma[0] * 65536. / params.global;
        for y in 0..r.h {
            for x in 0..r.w {
                let index = (r.y + y) * self.bw + r.x + x;
                if self.blocks[index].kind != Block::EMPTY {
                    continue;
                }
                if k >= count {
                    return Err(BAD);
                }
                let kind = info.pixels[k] as usize;
                let q = info.pixels[count + k];
                if kind >= 27 || !(0..(1 << 23) - 1).contains(&q) {
                    return Err(BAD);
                }
                let quant = (q + 1) as u32;
                let (dw, dh) = (BW[kind], BH[kind]);
                if x % 32 + dw > 32 || y % 32 + dh > 32 || x + dw > r.w || y + dh > r.h {
                    return Err("JPEG XL block crosses group");
                }
                if self.subsampled() && (dw != 1 || dh != 1) {
                    return Err("JPEG XL subsampled variable block");
                }
                for dy in 0..dh {
                    for dx in 0..dw {
                        let i = index + dy * self.bw + dx;
                        if self.blocks[i].kind != Block::EMPTY {
                            return Err("Overlapping JPEG XL blocks");
                        }
                        let is_origin = dx == 0 && dy == 0;
                        self.blocks[i].kind = if is_origin {
                            kind as u8
                        } else {
                            Block::CONTINUATION
                        };
                        self.blocks[i].quant = quant;
                        if f.iters > 0 {
                            let value = sharp.pixels[(y + dy) * r.w + x + dx];
                            self.sigma[i] = base / quant as f32
                                * *f.sharp
                                    .get(value as usize)
                                    .ok_or("Invalid JPEG XL sharpness")?;
                        }
                    }
                }
                self.used[PARAM[kind]] = true;
                k += 1;
            }
        }
        Ok(())
    }
    fn low_group(&mut self, params: &Params, r: Rect, quant: &[Channel], ep: usize) {
        let channels = [&quant[1], &quant[0], &quant[2]];
        for (k, &plane) in channels.iter().enumerate() {
            let (hs, vs) = self.shifts[k];
            let stride = self.bw >> hs;
            let off = (r.y >> vs) * stride + (r.x >> hs);
            let scale = params.low[k] * (1usize << (9 - ep)) as f32 / (params.global * params.lfq);
            for (y, row) in plane.pixels.chunks_exact(plane.info.w).enumerate() {
                let start = off + y * stride;
                for (v, &q) in self.low[k][start..].iter_mut().zip(row) {
                    *v = q as f32 * scale
                }
            }
        }
        if params.contexts.product > 1 {
            for y in 0..r.h {
                for x in 0..r.w {
                    let mut idx = 0;
                    for k in [0, 2, 1] {
                        let c = channels[k];
                        let (hs, vs) = self.shifts[k];
                        let v = c.pixels[(y >> vs) * c.info.w + (x >> hs)];
                        let thr = &params.contexts.low[k];
                        idx = idx * (thr.len() + 1) + thr.iter().filter(|&&t| v > t).count();
                    }
                    self.blocks[(r.y + y) * self.bw + r.x + x].low = idx as u8;
                }
            }
        }
    }
    fn prepare_low(&mut self, p: &Params, f: &Frame, earlier: Option<&Surface>) -> Result<()> {
        if let Some(img) = earlier {
            if img.colour.len() != 3 {
                return Err("JPEG XL mismatched LF reference");
            }
            for k in 0..3 {
                let width = self.strides[k] / 8;
                for (y, row) in self.low[k].chunks_exact_mut(width).enumerate() {
                    let src = &img.colour[k][y.min(img.h - 1) * img.stride..];
                    for (x, val) in row.iter_mut().enumerate() {
                        *val = src[x.min(img.w - 1)]
                    }
                }
            }
        } else if !self.subsampled() {
            let [x, y, b] = &mut self.low;
            for ((x, &y), b) in x.iter_mut().zip(y.iter()).zip(b) {
                *x += p.correlation[0] * y;
                *b += p.correlation[1] * y;
            }
            if f.flags & 128 == 0 {
                self.smooth(p.low.map(|v| 512. * v / (p.global * p.lfq)));
            }
        } else if f.flags & 128 == 0 {
            return Err("Unsupported JPEG XL subsampled smoothing");
        }
        Ok(())
    }
    fn smooth(&mut self, scale: [f32; 3]) {
        let (w, h) = (self.bw, self.bh);
        if w < 3 || h < 3 {
            return;
        }
        let src = self.low.clone();
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let mut gap = 0.5_f32;
                let mut delta = [0.; 3];
                for (k, a) in src.iter().enumerate() {
                    let blurred = a[i] * 0.052262735
                        + (a[i - 1] + a[i + 1] + a[i - w] + a[i + w]) * 0.2034514
                        + (a[i - w - 1] + a[i - w + 1] + a[i + w - 1] + a[i + w + 1]) * 0.03348292;
                    delta[k] = blurred - a[i];
                    gap = gap.max(delta[k].abs() / scale[k]);
                }
                let strength = (3. - 4. * gap).max(0.);
                for (c, d) in self.low.iter_mut().zip(delta) {
                    c[i] += d * strength;
                }
            }
        }
    }

    fn each_block(
        &self,
        c: usize,
        stop: Stop<'_>,
        mut visit: impl FnMut(usize, u32, usize, usize),
    ) -> Result<()> {
        let (hs, vs) = self.shifts[c];
        for by in 0..self.bh {
            check(stop)?;
            let sy = by >> vs;
            if sy << vs != by {
                continue;
            }
            for bx in 0..self.bw {
                let block = self.blocks[by * self.bw + bx];
                if !block.start() {
                    continue;
                }
                let sx = bx >> hs;
                if sx << hs != bx || !self.blocks[sy * self.bw + sx].start() {
                    continue;
                }
                visit(block.kind as usize, block.quant, sx, sy);
            }
        }
        Ok(())
    }
    fn reconstruct(
        &mut self,
        ih: &Header,
        f: &Frame,
        p: &Params,
        matrices: &[[Vec<f32>; 3]; 17],
        stop: Stop<'_>,
    ) -> Result<Vec<Vec<f32>>> {
        let mut planes: Vec<Vec<f32>> = std::mem::take(&mut self.planes)
            .into_iter()
            .map(|p| p.into_iter().map(|v| v as f32).collect())
            .collect();
        let large = self.bw * self.bh >= 4096;
        let mul = [
            0.8_f32.powi(f.xqm as i32 - 2),
            1.,
            0.8_f32.powi(f.bqm as i32 - 2),
        ];
        super::parallel::run(planes.iter_mut().enumerate(), large, |(c, plane)| {
            let stride = self.strides[c];
            self.each_block(c, stop, |kind, q, x, y| {
                let m = PARAM[kind];
                let mat = &matrices[m][c];
                let scale = 65536. / (p.global * q as f32) * mul[c];
                let tr = transposed(kind);
                for dy in 0..BH[kind] * 8 {
                    let start = (y * 8 + dy) * stride + x * 8;
                    for (dx, value) in plane[start..start + BW[kind] * 8].iter_mut().enumerate() {
                        if *value == 0. {
                            continue;
                        }
                        let idx = if tr { dx * MW[m] + dy } else { dy * MW[m] + dx };
                        let adjusted = if value.abs() <= 1. {
                            *value * ih.opsin[12 + c]
                        } else {
                            *value - ih.opsin[15] / *value
                        };
                        *value = adjusted * mat[idx] * scale;
                    }
                }
            })
        })?;
        if !self.subsampled() {
            let stride = self.strides[0];
            let [x, y, b] = planes.as_mut_slice() else {
                return Err(BAD);
            };
            let rows = self.mix.len() / self.cols64;
            for row in 0..8 * self.bh {
                let offset = (row / 64).min(rows - 1) * self.cols64;
                let start = row * stride;
                for col in 0..stride {
                    let i = start + col;
                    if y[i] != 0. {
                        let [xf, bf] = self.mix[offset + (col / 64).min(self.cols64 - 1)];
                        x[i] += (p.base[0] + xf as f32 / p.factor) * y[i];
                        b[i] += (p.base[1] + bf as f32 / p.factor) * y[i];
                    }
                }
            }
        }
        super::parallel::run(planes.iter_mut().enumerate(), large, |(c, plane)| {
            let mut scratch = transform::Scratch::new();
            let stride = self.strides[c];
            self.each_block(c, stop, |kind, _, x, y| {
                let offset = y * 8 * stride + x * 8;
                scratch.restore(
                    kind,
                    &mut plane[offset..],
                    stride,
                    &self.low[c][y * (stride / 8) + x..],
                );
            })?;
            if self.subsampled() {
                let (w, h) = f.dims();
                let (sx, sy) = self.shifts[c];
                *plane = chroma(plane, stride, w, h, sx, sy);
            }
            Ok(())
        })?;
        Ok(planes)
    }
}
#[derive(Clone, Copy)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

fn chroma(input: &[f32], stride: usize, w: usize, h: usize, hs: usize, vs: usize) -> Vec<f32> {
    let sw = w.div_ceil(1 << hs);
    let sh = h.div_ceil(1 << vs);
    let neighbor = |i: usize, dim: usize| {
        if i.is_multiple_of(2) {
            (i / 2).saturating_sub(1)
        } else {
            (i / 2 + 1).min(dim - 1)
        }
    };
    let mut a = vec![0.; w * sh];
    for (y, line) in a.chunks_exact_mut(w).enumerate() {
        let row = &input[y * stride..];
        if hs == 0 {
            line.copy_from_slice(&row[..w])
        } else {
            for (x, p) in line.iter_mut().enumerate() {
                *p = 0.75 * row[x / 2] + 0.25 * row[neighbor(x, sw)]
            }
        }
    }
    if vs == 0 {
        return a;
    }
    let mut out = vec![0.; w * h];
    for (y, row) in out.chunks_exact_mut(w).enumerate() {
        let j = neighbor(y, sh);
        for (x, p) in row.iter_mut().enumerate() {
            *p = 0.75 * a[y / 2 * w + x] + 0.25 * a[j * w + x]
        }
    }
    out
}

pub(super) fn decode(
    ih: &Header,
    f: &Frame,
    toc: &mut Toc<'_>,
    lf: Option<&Surface>,
    stop: Stop<'_>,
) -> Result<(Surface, [f32; 2])> {
    let (w, h) = f.dims();
    area(w, h)?;
    let b = toc.at(0)?;
    let params = Params::read(b)?;
    let mut gm = Global::read(b, f, &sample_layout(ih, f), stop)?;
    let (nlf, groups) = (toc.lf, toc.groups);
    let mut grid = Grid::new(f)?;
    for g in 0..nlf {
        let input = toc.at(g + 1)?;
        let lfgroup = Group::lf(f, nlf, g);
        let (x0, y0) = (g % lfgroup.cols * 2048, g / lfgroup.cols * 2048);
        let (width, height) = ((w - x0).min(2048), (h - y0).min(2048));
        let rect = Rect {
            x: x0 / 8,
            y: y0 / 8,
            w: width.div_ceil(8).next_multiple_of(1 << grid.hsub as usize),
            h: height.div_ceil(8).next_multiple_of(1 << grid.vsub as usize),
        };
        if lf.is_none() {
            let ep = input.get(2)?;
            let [x, y, b] = grid
                .shifts
                .map(|(sx, sy)| Info::new(rect.w >> sx, rect.h >> sy));
            let quant =
                modular::stream(input, gm.tree.as_ref(), ih.depth, 1 + g, &[y, x, b], stop)?;
            grid.low_group(&params, rect, &quant, ep);
        }
        gm.group(input, ih.depth, lfgroup, stop)?;
        let length = 1 + input.get(nbits(rect.w * rect.h - 1))?;
        if length > rect.w * rect.h {
            return Err(BAD);
        }
        let c = Info::new(width.div_ceil(64), height.div_ceil(64));
        let meta = modular::stream(
            input,
            gm.tree.as_ref(),
            ih.depth,
            1 + 2 * nlf + g,
            &[c, c, Info::new(length, 2), Info::new(rect.w, rect.h)],
            stop,
        )?;
        for y in 0..c.h {
            for x in 0..c.w {
                let dest = (y0 / 64 + y) * grid.cols64 + x0 / 64 + x;
                grid.mix[dest] = [meta[0].pixels[y * c.w + x], meta[1].pixels[y * c.w + x]];
            }
        }
        grid.place(rect, &meta[2], &meta[3], &params, f)?;
    }
    grid.prepare_low(&params, f, lf)?;
    let hf = toc.at(1 + nlf)?;
    let matrices = quant::matrices(hf, grid.used, &gm, ih.depth, nlf, stop)?;
    let presets = 1 + hf.get(nbits(groups - 1))?;
    if presets > groups {
        return Err("Excess JPEG XL coefficient presets");
    }
    let mut passes = Vec::new();
    for _ in &f.passes {
        passes.push(Pass::read(hf, params.contexts.count, presets)?)
    }
    for (p, pass) in passes.iter().enumerate() {
        for g in 0..groups {
            let input = toc.at(2 + nlf + p * groups + g)?;
            pass.group(input, &mut grid, &params.contexts, g, f.passes[p], stop)?;
            if let Some(&(_, lo, hi)) = f.shifts.iter().find(|&&(k, _, _)| k == p) {
                gm.group(
                    input,
                    ih.depth,
                    Group::pass(f, nlf, p * groups, g, (lo, hi)),
                    stop,
                )?;
            }
        }
    }
    drop(passes);
    let colour = grid.reconstruct(ih, f, &params, &matrices, stop)?;
    let stride = if grid.subsampled() {
        w
    } else {
        grid.strides[0]
    };
    let domain = if f.ycbcr {
        Domain::Ycbcr
    } else if ih.xyb {
        Domain::Xyb
    } else {
        Domain::Encoded
    };
    let extra = extras(ih, gm.finish(ih.depth, stop)?, stop, w, h, stride)?;
    let mut image = Surface {
        w,
        h,
        stride,
        colour,
        extra,
        domain,
    };
    super::filter::restore(
        &mut image,
        f,
        super::filter::Strength::Blocks(&grid.sigma, grid.bw),
        stop,
    )?;
    Ok((image, params.base))
}
