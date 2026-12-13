//! Coefficient orders, context selection and progressive high frequencies.
use super::super::{
    bits::{nbits, signed},
    entropy::cluster_map,
    tables::*,
};
use super::{Bits, Code, Grid, Result, Stop, check, transposed};
use std::sync::OnceLock;

const BAD: &str = "Invalid JPEG XL coefficient context";
pub(super) struct Contexts {
    pub map: Vec<u8>,
    pub count: usize,
    pub low: [Vec<i32>; 3],
    quant: Vec<usize>,
    pub product: usize,
}
impl Contexts {
    pub fn read(b: &mut Bits<'_>) -> Result<Self> {
        if b.flag()? {
            return Ok(Self {
                map: vec![
                    0, 1, 2, 2, 3, 3, 4, 5, 6, 6, 6, 6, 6, 7, 8, 9, 9, 10, 11, 12, 13, 14, 14, 14,
                    14, 14, 7, 8, 9, 9, 10, 11, 12, 13, 14, 14, 14, 14, 14,
                ],
                count: 15,
                low: Default::default(),
                quant: vec![],
                product: 1,
            });
        }
        let mut low: [Vec<i32>; 3] = Default::default();
        let mut product = 1;
        for row in &mut low {
            let n = b.get(4)?;
            product *= n + 1;
            for _ in 0..n {
                let threshold = b.num([(0, 4), (16, 8), (272, 16), (65808, 32)])?;
                if threshold > u32::MAX as usize {
                    return Err(BAD);
                }
                row.push(signed(threshold));
            }
        }
        let n = b.get(4)?;
        let size = product * (n + 1);
        if size > 64 {
            return Err(BAD);
        }
        let mut quant = Vec::with_capacity(n);
        for _ in 0..n {
            quant.push(1 + b.num([(0, 2), (4, 3), (12, 5), (44, 8)])?)
        }
        let (map, count) = cluster_map(b, 39 * size)?;
        if count > 16 {
            return Err(BAD);
        }
        Ok(Self {
            map,
            count,
            low,
            quant,
            product,
        })
    }
}

type Coord = (u8, u8);
fn natural(id: usize) -> &'static [Coord] {
    static ORDERS: [OnceLock<Vec<Coord>>; 13] = [const { OnceLock::new() }; 13];
    ORDERS[id].get_or_init(|| {
        let (w, h) = (ORDER_W[id], ORDER_H[id]);
        let ratio = w / h;
        let mut points = Vec::with_capacity(w * h);
        for y in 0..h / 8 {
            for x in 0..w / 8 {
                points.push((x as u8, y as u8));
            }
        }
        for d in 1..2 * w {
            let margin = d.saturating_sub(w);
            for i in margin..d - margin {
                let (x, y) = if d % 2 == 1 {
                    (i, d - 1 - i)
                } else {
                    (d - 1 - i, i)
                };
                if x < w / 8 && y < w / 8 || y % ratio != 0 {
                    continue;
                }
                points.push((x as u8, (y / ratio) as u8));
            }
        }
        points
    })
}

pub(super) struct Pass {
    code: Code,
    orders: [Vec<Coord>; 39],
    presets: usize,
}
impl Pass {
    pub fn read(b: &mut Bits<'_>, count: usize, presets: usize) -> Result<Self> {
        let used = b.num([(0x5f, 0), (0x13, 0), (0, 0), (0, 13)])?;
        let mut orders: [Vec<Coord>; 39] = std::array::from_fn(|_| Vec::new());
        if used != 0 {
            let code = Code::read(b, 8)?;
            let mut reader = code.start(b, 65536)?;
            for oid in 0..13 {
                if used & (1 << oid) == 0 {
                    continue;
                }
                let map = natural(oid);
                for row in &mut orders[oid * 3..oid * 3 + 3] {
                    let perm = reader.permutation(map.len(), map.len() / 64)?;
                    *row = perm.into_iter().map(|i| map[i]).collect();
                }
            }
            reader.finish()?;
        }
        let code = Code::read(b, 495 * count * presets)?;
        Ok(Self {
            code,
            orders,
            presets,
        })
    }
    pub fn group(
        &self,
        b: &mut Bits<'_>,
        grid: &mut Grid,
        ctx: &Contexts,
        group: usize,
        shift: usize,
        stop: Stop<'_>,
    ) -> Result<()> {
        let preset = b.get(nbits(self.presets - 1))?;
        if preset >= self.presets {
            return Err(BAD);
        }
        let base = 495 * ctx.count * preset;
        let cols = grid.bw.div_ceil(32);
        let (x0, y0) = (group % cols * 32, group / cols * 32);
        let (w, h) = ((grid.bw - x0).min(32), (grid.bh - y0).min(32));
        let mut rd = self.code.start(b, w * h * 64 * 3)?;
        let mut previous = [[0usize; 32]; 3];
        for y in 0..h {
            check(stop)?;
            for x in 0..w {
                let block = grid.blocks[(y0 + y) * grid.bw + x0 + x];
                if !block.start() {
                    continue;
                }
                let kind = block.kind as usize;
                let n = BW[kind] * BH[kind];
                let log = n.trailing_zeros();
                let order = ORDER[kind];
                let hi = ctx
                    .quant
                    .iter()
                    .filter(|&&v| block.quant as usize > v)
                    .count();
                for (cy, c) in [1, 0, 2].into_iter().enumerate() {
                    let (hs, vs) = grid.shifts[c];
                    let (sx, sy) = (x >> hs, y >> vs);
                    if sx << hs != x
                        || sy << vs != y
                        || !grid.blocks[(y0 + sy) * grid.bw + x0 + sx].start()
                    {
                        continue;
                    }
                    let id = (((cy * 13 + order) * (ctx.quant.len() + 1) + hi) * ctx.product)
                        + block.low as usize;
                    let context = *ctx.map.get(id).ok_or(BAD)? as usize;
                    let row = &mut previous[c];
                    let pred = match (sx, sy) {
                        (0, 0) => 32,
                        (0, _) => row[sx],
                        (_, 0) => row[sx - 1],
                        _ => (row[sx - 1] + row[sx]).div_ceil(2),
                    };
                    let nzctx = context + if pred < 8 { pred } else { 4 + pred / 2 } * ctx.count;
                    let mut nz = rd.sym(base + nzctx, 0)?;
                    if nz > 63 * n {
                        return Err("Excess JPEG XL coefficients");
                    }
                    row[sx..(sx + BW[kind]).min(w)].fill(nz.div_ceil(n));
                    if nz == 0 {
                        continue;
                    }
                    let mut prev = usize::from(nz <= 4 * n);
                    let coeff_base = base + context * 458 + 37 * ctx.count;
                    let mut seq = self.orders[order * 3 + c].as_slice();
                    if seq.is_empty() {
                        seq = natural(order)
                    }
                    let plane = &mut grid.planes[c];
                    let stride = grid.strides[c];
                    let left = ((x0 + x) >> hs) * 8;
                    let top = ((y0 + y) >> vs) * 8;
                    if left + BW[kind] * 8 > stride || (top + BH[kind] * 8) * stride > plane.len() {
                        return Err("JPEG XL block exceeds plane");
                    }
                    let transpose = transposed(kind);
                    for (i, &(cx, cy)) in seq[n..].iter().enumerate() {
                        let sub = (NNZ[(nz - 1) >> log] + FREQ[i >> log]) * 2 + prev;
                        if sub >= 458 {
                            return Err(BAD);
                        }
                        let v = rd.sym(coeff_base + sub, 0)?;
                        prev = usize::from(v != 0);
                        if v == 0 {
                            continue;
                        }
                        let (dx, dy) = if transpose { (cy, cx) } else { (cx, cy) };
                        let index = (top + dy as usize) * stride + left + dx as usize;
                        let val = &mut plane[index];
                        *val = val.wrapping_add(signed(v).wrapping_shl(shift as u32));
                        nz -= 1;
                        if nz == 0 {
                            break;
                        }
                    }
                    if nz != 0 {
                        return Err("JPEG XL missing coefficients");
                    }
                }
            }
        }
        rd.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_orders_are_permutations() {
        for i in 0..13 {
            let seq = natural(i);
            let mut seen = vec![false; ORDER_W[i] * ORDER_H[i]];
            assert_eq!(seq.len(), seen.len());
            for &(x, y) in seq {
                assert!((x as usize) < ORDER_W[i] && (y as usize) < ORDER_H[i]);
                assert!(!std::mem::replace(
                    &mut seen[y as usize * ORDER_W[i] + x as usize],
                    true
                ));
            }
        }
    }
}
