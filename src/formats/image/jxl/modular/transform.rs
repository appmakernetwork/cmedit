//! Reversible colour transforms, delta palettes and lifting transforms.
//! Validate and simulate each transformation before allocating samples.
//! Decoding walks the schedule backwards, consuming the planes in place.
use super::super::tables::DELTA;
use super::{
    Bits, Channel, Info, Result, Stop, check,
    predict::{Neighbours, Params, Weighted},
};

const BAD: &str = "Invalid JPEG XL channel transform";
#[derive(Clone, Copy)]
struct Squeeze {
    horizontal: bool,
    in_place: bool,
    at: usize,
    n: usize,
}
enum Transform {
    Rct(usize, usize),
    Palette {
        at: usize,
        n: usize,
        colours: usize,
        deltas: usize,
        pred: usize,
    },
    Squeeze(Squeeze),
}
pub(super) struct Plan {
    pub global: bool,
    pub bounded: bool,
    pub params: Params,
    pub meta: usize,
    pub layout: Vec<Info>,
    ops: Vec<Transform>,
}

fn default_squeeze(ch: &[Info], first: usize) -> Vec<Squeeze> {
    if first >= ch.len() {
        return vec![];
    }
    let mut w = ch[first].w;
    let mut h = ch[first].h;
    let mut ops = Vec::new();
    let n = ch.len() - first;
    if n >= 3 && ch[first].matches(ch[first + 1]) {
        for horizontal in [true, false] {
            ops.push(Squeeze {
                horizontal,
                in_place: false,
                at: first + 1,
                n: 2,
            })
        }
    }
    let base = |horizontal| Squeeze {
        horizontal,
        in_place: true,
        at: first,
        n,
    };
    if h >= w && h > 8 {
        ops.push(base(false));
        h = h.div_ceil(2)
    }
    while w > 8 || h > 8 {
        if w > 8 {
            ops.push(base(true));
            w = w.div_ceil(2)
        }
        if h > 8 {
            ops.push(base(false));
            h = h.div_ceil(2)
        }
    }
    ops
}
impl Plan {
    pub fn pointwise(&self) -> bool {
        self.ops.iter().all(|op| matches!(op, Transform::Rct(..)))
    }
    pub fn colours(&self, tile: &mut [Channel], stop: Stop<'_>) -> Result<()> {
        for op in self.ops.iter().rev() {
            let &Transform::Rct(start, ty) = op else {
                return Err(BAD);
            };
            rct(&mut tile[start..start + 3], ty, stop)?;
        }
        Ok(())
    }
    pub fn read(b: &mut Bits<'_>, orig: &[Info]) -> Result<Self> {
        let global = b.flag()?;
        let mut params = [16, 10, 7, 7, 7, 0, 0, 13, 12, 12, 12];
        if !b.flag()? {
            for (idx, v) in params.iter_mut().enumerate() {
                *v = b.get(if idx < 7 { 5 } else { 4 })? as i64;
            }
        }
        let mut plan = Self {
            global,
            bounded: true,
            params,
            meta: 0,
            layout: orig.to_vec(),
            ops: vec![],
        };
        let n = b.num([(0, 0), (1, 0), (2, 4), (18, 8)])?;
        let begin = [(0, 3), (8, 6), (72, 10), (1096, 13)];
        let mut work = 512usize * 1024 * 1024;
        for _ in 0..n {
            let layout = &mut plan.layout;
            match b.get(2)? {
                0 => {
                    let at = b.num(begin)?;
                    let ty = b.num([(6, 0), (0, 2), (2, 4), (10, 6)])?;
                    let group = layout.get(at..at + 3).ok_or(BAD)?;
                    if ty >= 42 || !group.iter().all(|c| c.matches(group[0])) {
                        return Err(BAD);
                    }
                    work = work.checked_sub(3 * group[0].len()).ok_or(BAD)?;
                    plan.ops.push(Transform::Rct(at, ty));
                }
                1 => {
                    let at = b.num(begin)?;
                    let count = b.num([(1, 0), (3, 0), (4, 0), (1, 13)])?;
                    let colours = b.num([(0, 8), (256, 10), (1280, 12), (5376, 16)])?;
                    let deltas = b.num([(0, 0), (1, 8), (257, 10), (1281, 16)])?;
                    let pred = b.get(4)?;
                    let end = at + count;
                    let group = layout.get(at..end).ok_or(BAD)?;
                    if pred >= 14
                        || at < plan.meta && end > plan.meta
                        || !group.iter().all(|c| c.matches(group[0]))
                    {
                        return Err(BAD);
                    }
                    work = work
                        .checked_sub(group[0].len().checked_mul(count).ok_or(BAD)?)
                        .ok_or(BAD)?;
                    if at < plan.meta {
                        plan.meta = plan.meta + 2 - count
                    } else {
                        plan.meta += 1
                    }
                    layout.drain(at + 1..end);
                    layout.insert(
                        0,
                        Info {
                            w: colours,
                            h: count,
                            sx: -1,
                            sy: -1,
                        },
                    );
                    plan.ops.push(Transform::Palette {
                        at,
                        n: count,
                        colours,
                        deltas,
                        pred,
                    });
                }
                2 => {
                    let ns = b.num([(0, 0), (1, 4), (9, 6), (41, 8)])?;
                    let mut ops = if ns == 0 {
                        default_squeeze(layout, plan.meta)
                    } else {
                        vec![]
                    };
                    for _ in 0..ns {
                        ops.push(Squeeze {
                            horizontal: b.flag()?,
                            in_place: b.flag()?,
                            at: b.num(begin)?,
                            n: b.num([(1, 0), (2, 0), (3, 0), (4, 4)])?,
                        });
                    }
                    for op in ops {
                        let end = op.at + op.n;
                        if end > layout.len() || layout.len() + op.n > 4096 {
                            return Err(BAD);
                        }
                        if op.at < plan.meta {
                            if !op.in_place || end > plan.meta {
                                return Err(BAD);
                            }
                            plan.meta += op.n;
                        }
                        let mut residual = Vec::with_capacity(op.n);
                        for info in &mut layout[op.at..end] {
                            if info.len() == 0 || info.sx >= 30 || info.sy >= 30 {
                                return Err(BAD);
                            }
                            work = work.checked_sub(info.len()).ok_or(BAD)?;
                            let shift = if op.horizontal {
                                &mut info.sx
                            } else {
                                &mut info.sy
                            };
                            if *shift >= 0 {
                                *shift += 1
                            }
                            let mut r = *info;
                            if op.horizontal {
                                r.w /= 2;
                                info.w = info.w.div_ceil(2)
                            } else {
                                r.h /= 2;
                                info.h = info.h.div_ceil(2)
                            }
                            residual.push(r);
                        }
                        if op.in_place {
                            layout.splice(end..end, residual);
                        } else {
                            layout.extend(residual)
                        }
                        plan.ops.push(Transform::Squeeze(op));
                    }
                }
                _ => return Err(BAD),
            }
            if layout.len() > 4096 || plan.ops.len() > 4096 {
                return Err(BAD);
            }
            plan.bounded &=
                super::sample_count(layout)? <= 1 << 20 && layout.iter().all(|c| c.w <= 4096);
        }
        Ok(plan)
    }
    pub fn inverse(
        self,
        mut data: Vec<Channel>,
        depth: usize,
        stop: Stop<'_>,
    ) -> Result<Vec<Channel>> {
        for op in self.ops.into_iter().rev() {
            check(stop)?;
            match op {
                Transform::Rct(start, ty) => rct(&mut data[start..start + 3], ty, stop)?,
                Transform::Palette {
                    at,
                    n,
                    colours,
                    deltas,
                    pred,
                } => {
                    let pal = data.remove(0);
                    let mut idx = data.remove(at);
                    if pal.info.w != colours || pal.info.h != n {
                        return Err(BAD);
                    }
                    let mut channels = Vec::with_capacity(n);
                    for c in 0..n {
                        // The last colour plane can overwrite each index as
                        // it is consumed. Prediction only reads earlier pixels.
                        let last = c + 1 == n;
                        let mut ch = if last {
                            Channel {
                                info: idx.info,
                                pixels: std::mem::take(&mut idx.pixels),
                            }
                        } else {
                            Channel::new(idx.info)
                        };
                        let mut state = (pred == 6 && deltas > 0)
                            .then(|| Weighted::new(idx.info.w, self.params));
                        let max = (1i64 << depth) - 1;
                        let step = 5i64.pow(c.min(15) as u32);
                        for i in 0..ch.pixels.len() {
                            let k = if last { ch.pixels[i] } else { idx.pixels[i] };
                            if i & 16383 == 0 {
                                check(stop)?
                            }
                            let ix = i64::from(k);
                            let mut v = if ix < 0 {
                                if c >= 3 {
                                    0
                                } else {
                                    let index = (-(ix + 1) % 143) as usize;
                                    let d = i64::from(
                                        DELTA[index.div_ceil(2)].get(c).copied().unwrap_or(0),
                                    );
                                    (if index & 1 == 0 { -d } else { d })
                                        << depth.min(24).saturating_sub(8)
                                }
                            } else if (ix as usize) < colours {
                                pal.pixels[c * colours + ix as usize] as i64
                            } else {
                                let j = ix - colours as i64;
                                if j < 64 {
                                    ((j >> (2 * c.min(4))) & 3) * max / 4
                                        + (1 << depth.saturating_sub(3))
                                } else {
                                    ((j - 64) / step % 5) * max / 4
                                }
                            };
                            if deltas > 0 {
                                let w = ch.info.w;
                                let (x, y) = (i % w, i / w);
                                let nb = Neighbours::get(&ch.pixels, w, x, y);
                                if let Some(s) = &mut state {
                                    s.predict(&nb, x, y);
                                }
                                if ix < deltas as i64 {
                                    v += state
                                        .as_ref()
                                        .map_or_else(|| nb.predict(pred), Weighted::value);
                                }
                                if let Some(s) = &mut state {
                                    s.update(x, y, v as i32 as i64)
                                }
                            }
                            ch.pixels[i] = v as i32;
                        }
                        channels.push(ch)
                    }
                    data.splice(at..at, channels);
                }
                Transform::Squeeze(op) => {
                    let j = if op.in_place {
                        op.at + op.n
                    } else {
                        data.len() - op.n
                    };
                    let residual: Vec<_> = data.drain(j..j + op.n).collect();
                    for (low, high) in data[op.at..op.at + op.n].iter_mut().zip(residual) {
                        *low = unsqueeze(low, &high, op.horizontal, stop)?;
                    }
                }
            }
        }
        Ok(data)
    }
}

fn rct(ch: &mut [Channel], ty: usize, stop: Stop<'_>) -> Result<()> {
    let [a, b, c] = ch else { return Err(BAD) };
    if !ty.is_multiple_of(7) {
        for (i, ((x, y), z)) in a
            .pixels
            .iter_mut()
            .zip(&mut b.pixels)
            .zip(&mut c.pixels)
            .enumerate()
        {
            if i & 65535 == 0 {
                check(stop)?
            }
            let (l, m, r) = (*x as i64, *y as i64, *z as i64);
            match ty % 7 {
                1 => *z = (l + r) as i32,
                // The second residual belongs to channel one. CMeDit 0.17.0
                // writes this sum to channel two, losing its original value.
                2 => *y = (l + m) as i32,
                3 => {
                    *y = (l + m) as i32;
                    *z = (l + r) as i32;
                }
                4 => *y = (m + ((l + r) >> 1)) as i32,
                5 => {
                    *y = (m + l + (r >> 1)) as i32;
                    *z = (l + r) as i32;
                }
                _ => {
                    let tmp = l - (r >> 1);
                    let blue = tmp - (m >> 1);
                    *x = (blue + m) as i32;
                    *y = (r + tmp) as i32;
                    *z = blue as i32;
                }
            }
        }
    }
    match ty / 7 {
        1 => ch.rotate_right(1),
        2 => ch.rotate_left(1),
        3 => ch.swap(1, 2),
        4 => ch.swap(0, 1),
        5 => ch.swap(0, 2),
        _ => {}
    }
    Ok(())
}
fn tendency(a: i64, b: i64, c: i64) -> i64 {
    let descending = |a: i64, b: i64, c: i64| {
        let x = (4 * a - 3 * c - b + 6) / 12;
        let x = if x - (x & 1) > 2 * (a - b) {
            2 * (a - b) + 1
        } else {
            x
        };
        if x + (x & 1) > 2 * (b - c) {
            2 * (b - c)
        } else {
            x
        }
    };
    if a >= b && b >= c {
        descending(a, b, c)
    } else if a <= b && b <= c {
        -descending(-a, -b, -c)
    } else {
        0
    }
}
fn unsqueeze(a: &Channel, r: &Channel, horizontal: bool, stop: Stop<'_>) -> Result<Channel> {
    let mut info = a.info;
    if horizontal {
        if info.h != r.info.h || !matches!(info.w.checked_sub(r.info.w), Some(0 | 1)) {
            return Err(BAD);
        }
        info.w += r.info.w;
        if info.sx > 0 {
            info.sx -= 1
        }
    } else {
        if info.w != r.info.w || !matches!(info.h.checked_sub(r.info.h), Some(0 | 1)) {
            return Err(BAD);
        }
        info.h += r.info.h;
        if info.sy > 0 {
            info.sy -= 1
        }
    }
    let mut out = Channel::new(info);
    if horizontal {
        for y in 0..info.h {
            check(stop)?;
            let row = &a.pixels[y * a.info.w..][..a.info.w];
            let dst = &mut out.pixels[y * info.w..][..info.w];
            let mut left = row[0] as i64;
            for x in 0..r.info.w {
                let avg = row[x] as i64;
                let next = row.get(x + 1).map_or(avg, |&v| v as i64);
                let diff = r.pixels[y * r.info.w + x] as i64 + tendency(left, avg, next);
                let first = avg + diff / 2;
                left = first - diff;
                dst[x * 2] = first as i32;
                dst[x * 2 + 1] = left as i32;
            }
            if info.w % 2 == 1 {
                dst[info.w - 1] = row[a.info.w - 1];
            }
        }
    } else {
        let mut above = vec![0; info.w];
        for y in 0..r.info.h {
            check(stop)?;
            for (x, prev) in above.iter_mut().enumerate() {
                let avg = a.pixels[y * info.w + x] as i64;
                let next = a.pixels[(y + 1).min(a.info.h - 1) * info.w + x] as i64;
                let diff = r.pixels[y * info.w + x] as i64
                    + tendency(if y == 0 { avg } else { *prev }, avg, next);
                let first = avg + diff / 2;
                *prev = first - diff;
                out.pixels[2 * y * info.w + x] = first as i32;
                out.pixels[(2 * y + 1) * info.w + x] = *prev as i32;
            }
        }
        if info.h % 2 == 1 {
            out.pixels[(info.h - 1) * info.w..]
                .copy_from_slice(&a.pixels[(a.info.h - 1) * info.w..]);
        }
    }
    Ok(out)
}
