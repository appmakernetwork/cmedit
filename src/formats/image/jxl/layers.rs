//! Reference slots, patch dictionaries, frame clipping and blend modes.
use super::{
    Bits, Code, Frame, Header, Result, Stop, Surface, bits::signed, check, header::Blend, render,
};
const BAD: &str = "Invalid JPEG XL patch";
const LIMIT: &str = "JPEG XL patch budget exceeded";
#[derive(Default)]
pub(super) struct References {
    pub frames: [Option<Surface>; 4],
    pub low: [Option<Surface>; 4],
    pub invisible: usize,
}
impl References {
    pub fn storage(&self) -> usize {
        self.frames
            .iter()
            .chain(&self.low)
            .flatten()
            .map(|img| {
                img.colour
                    .iter()
                    .chain(&img.extra)
                    .map(Vec::len)
                    .sum::<usize>()
            })
            .sum()
    }
}
pub(super) struct Patch {
    reference: usize,
    origin: (usize, usize),
    w: usize,
    h: usize,
    targets: Vec<(i64, i64, Vec<Blend>)>,
}
pub(super) fn patches(b: &mut Bits<'_>, ih: &Header, f: &Frame) -> Result<Vec<Patch>> {
    let mut patches = vec![];
    if f.flags & 2 == 0 {
        return Ok(patches);
    }
    let code = Code::read(b, 10)?;
    let mut s = code.start(b, 65536)?;
    let alpha: Vec<_> = ih
        .extra
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == 0)
        .map(|(i, _)| i)
        .collect();
    let bound = (f.w * f.h / 16).min(131072);
    let n = s.sym(0, 0)?;
    if n > bound {
        return Err(LIMIT);
    }
    let mut targets_left = (bound * 4).min(524288 / (1 + ih.extra.len()));
    let mut work = (f.w * f.h * 32 + 65536).min(256 * 1024 * 1024);
    for _ in 0..n {
        let reference = s.sym(1, 0)?;
        if reference >= 4 {
            return Err(BAD);
        }
        let origin = (s.sym(3, 0)?, s.sym(3, 0)?);
        let w = 1 + s.sym(2, 0)?;
        let h = 1 + s.sym(2, 0)?;
        if w > 65536 || h > 65536 {
            return Err(BAD);
        }
        let count = s.sym(7, 0)? + 1;
        targets_left = targets_left.checked_sub(count).ok_or(LIMIT)?;
        let mut targets = Vec::with_capacity(count);
        let (mut x, mut y) = (0, 0);
        for j in 0..count {
            work = work
                .checked_sub(w.saturating_mul(h).saturating_mul(3 + ih.extra.len()))
                .ok_or(LIMIT)?;
            if j == 0 {
                (x, y) = (s.sym(4, 0)? as i64, s.sym(4, 0)? as i64)
            } else {
                x += signed(s.sym(6, 0)?) as i64;
                y += signed(s.sym(6, 0)?) as i64;
            }
            let mut ops = Vec::with_capacity(1 + ih.extra.len());
            for _ in 0..=ih.extra.len() {
                let mode = s.sym(5, 0)?;
                if mode > 7 {
                    return Err(BAD);
                }
                let a = if mode >= 4 && alpha.len() >= 2 {
                    s.sym(8, 0)?
                } else {
                    alpha.first().copied().unwrap_or(0)
                };
                let clamp = mode >= 3 && s.sym(9, 0)? != 0;
                ops.push(Blend {
                    mode,
                    alpha: a,
                    clamp,
                    source: 0,
                });
            }
            targets.push((x, y, ops));
        }
        patches.push(Patch {
            reference,
            origin,
            w,
            h,
            targets,
        });
    }
    s.finish()?;
    Ok(patches)
}

#[derive(Clone, Copy)]
struct Region {
    target: (i64, i64),
    source: (usize, usize),
    w: usize,
    h: usize,
}
impl Surface {
    fn plane(&self, index: usize) -> &[f32] {
        if index < self.colour.len() {
            &self.colour[index]
        } else {
            &self.extra[index - self.colour.len()]
        }
    }
    fn plane_mut(&mut self, index: usize) -> &mut [f32] {
        if index < self.colour.len() {
            &mut self.colour[index]
        } else {
            &mut self.extra[index - self.colour.len()]
        }
    }
    fn composite(
        &mut self,
        src: &Surface,
        ih: &Header,
        region: Region,
        ops: &[Blend],
        stop: Stop<'_>,
    ) -> Result<()> {
        if self.colour.len() != src.colour.len() || self.extra.len() != src.extra.len() {
            return Err("JPEG XL reference channel mismatch");
        }
        let (x, y) = region.target;
        let (sx, sy) = region.source;
        let dx = x.max(0) as usize;
        let dy = y.max(0) as usize;
        let ox = x.min(0).unsigned_abs() as usize;
        let oy = y.min(0).unsigned_abs() as usize;
        let width = self
            .w
            .saturating_sub(dx)
            .min(region.w.min(src.w.saturating_sub(sx)).saturating_sub(ox));
        let height = self
            .h
            .saturating_sub(dy)
            .min(region.h.min(src.h.saturating_sub(sy)).saturating_sub(oy));
        if width == 0 || height == 0 {
            return Ok(());
        }
        let channels = self.colour.len();
        for idx in 0..channels + self.extra.len() {
            let blend = ops[(idx + 1).saturating_sub(channels)];
            if blend.mode == 0 {
                continue;
            }
            let alpha = blend.alpha;
            let is_alpha = idx == channels + alpha;
            let premul = ih.extra.get(alpha).is_some_and(|e| e.associated);
            let clamp = |v: f32| if blend.clamp { v.clamp(0., 1.) } else { v };
            let plane = src.plane(idx);
            for row in 0..height {
                check(stop)?;
                let to = (dy + row) * self.stride + dx;
                let from = (sy + oy + row) * src.stride + sx + ox;
                if blend.mode == 1 {
                    self.plane_mut(idx)[to..to + width].copy_from_slice(&plane[from..from + width]);
                    continue;
                }
                for i in 0..width {
                    let b = self.plane(idx)[to + i];
                    let n = plane[from + i];
                    let ba = self.extra.get(alpha).map_or(0., |p| p[to + i]);
                    let na = src.extra.get(alpha).map_or(0., |p| p[from + i]);
                    let swap = matches!(blend.mode, 5 | 7);
                    let (base, new, ab, an) = if swap { (n, b, na, ba) } else { (b, n, ba, na) };
                    let v = match blend.mode {
                        2 => b + n,
                        3 => b * clamp(n),
                        4 | 5 if is_alpha => base + clamp(new) * (1. - base),
                        4 | 5 if premul => new + base * (1. - clamp(an)),
                        4 | 5 => {
                            let a = clamp(an);
                            let mix = 1. - (1. - a) * (1. - ab);
                            if mix > 0. {
                                (a * new + ab * base * (1. - a)) / mix
                            } else {
                                0.
                            }
                        }
                        _ if is_alpha => base,
                        _ => base + clamp(an) * new,
                    };
                    self.plane_mut(idx)[to + i] = v;
                }
            }
        }
        Ok(())
    }
    pub fn apply_patches(
        &mut self,
        ih: &Header,
        refs: &References,
        patches: Vec<Patch>,
        stop: Stop<'_>,
    ) -> Result<()> {
        for patch in patches {
            let src = refs.frames[patch.reference]
                .as_ref()
                .ok_or("Empty JPEG XL reference slot")?;
            for (x, y, ops) in patch.targets {
                let region = Region {
                    target: (x, y),
                    source: patch.origin,
                    w: patch.w,
                    h: patch.h,
                };
                self.composite(src, ih, region, &ops, stop)?;
            }
        }
        Ok(())
    }
    pub fn blend(
        mut self,
        ih: &Header,
        f: &Frame,
        refs: &References,
        save: bool,
        stop: Stop<'_>,
    ) -> Result<Self> {
        let full = f.x == 0
            && f.y == 0
            && self.w == ih.w
            && self.h == ih.h
            && f.blend.iter().all(|b| b.mode == 0);
        let mixed = f.blend.iter().any(|b| {
            refs.frames[b.source]
                .as_ref()
                .is_some_and(|r| r.domain != self.domain)
        });
        if !f.before && (!full || save) || !full && mixed {
            render::encode(ih, &mut self, stop)?
        }
        if full {
            return Ok(self);
        }
        let c = self.colour.len();
        let mut canvas = Surface {
            w: ih.w,
            h: ih.h,
            stride: ih.w,
            domain: self.domain,
            colour: Vec::new(),
            extra: Vec::new(),
        };
        let mut converted: [Option<Surface>; 4] = Default::default();
        for k in 0..c + ih.extra.len() {
            let mut plane = vec![0.; ih.w * ih.h];
            let slot = f.blend[(k + 1).saturating_sub(c)].source;
            if let Some(mut src) = refs.frames[slot]
                .as_ref()
                .filter(|r| r.w == ih.w && r.h == ih.h)
            {
                if k < c && src.domain != self.domain {
                    if converted[slot].is_none() {
                        let mut rgb = Surface {
                            w: src.w,
                            h: src.h,
                            stride: src.stride,
                            domain: src.domain,
                            colour: src.colour.clone(),
                            extra: vec![],
                        };
                        render::encode(ih, &mut rgb, stop)?;
                        converted[slot] = Some(rgb);
                    }
                    src = converted[slot].as_ref().unwrap();
                }
                if k < c && src.colour.len() != c {
                    return Err("JPEG XL channel mismatch");
                }
                let data = if k < c {
                    &src.colour[k]
                } else {
                    src.extra.get(k - c).ok_or(BAD)?
                };
                for y in 0..ih.h {
                    plane[y * ih.w..(y + 1) * ih.w]
                        .copy_from_slice(&data[y * src.stride..][..ih.w]);
                }
            }
            if k < c {
                canvas.colour.push(plane)
            } else {
                canvas.extra.push(plane)
            }
        }
        let ops: Vec<_> = f
            .blend
            .iter()
            .copied()
            .map(|mut a| {
                a.mode = [1, 2, 4, 6, 3][a.mode];
                a
            })
            .collect();
        let region = Region {
            target: (f.x as i64, f.y as i64),
            source: (0, 0),
            w: self.w,
            h: self.h,
        };
        canvas.composite(&self, ih, region, &ops, stop)?;
        Ok(canvas)
    }
}
