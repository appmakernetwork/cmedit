//! VP8 key frames (RFC 6386). The control stream and token partitions advance
//! together in raster order. A sliding window of macroblock rows keeps
//! reconstruction, deblocking and chroma upsampling in the required order.
use super::{Image, Result, area, le24, tables};
mod filter;
mod predict;
use predict::Plane;

const BATCH: usize = 48;

// A VP8 interval has width 1..255 after a decision. Normalize it to
// 128..255 in one lookup and consume the same number of input bits.
const NORMALIZE: [(u8, u8); 256] = {
    let mut table = [(0, 0); 256];
    let mut i = 1;
    while i < 256 {
        let shift = (i as u8).leading_zeros();
        table[i] = ((i << shift) as u8, shift as u8);
        i += 1;
    }
    table
};

struct Decoder<'a> {
    bytes: &'a [u8],
    high: u64,
    valid: u32,
    range: u32,
    padded: usize,
}
impl<'a> Decoder<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            high: 0,
            valid: 0,
            range: 255,
            padded: 0,
        }
    }
    #[cold]
    #[inline(never)]
    fn refill(&mut self) {
        let extra = if let Some(chunk) = self.bytes.first_chunk::<8>() {
            self.bytes = &self.bytes[7..];
            u64::from_be_bytes(*chunk) >> 8
        } else {
            let mut word = [0u8; 8];
            let n = self.bytes.len();
            word[1..n + 1].copy_from_slice(self.bytes);
            self.bytes = &[];
            self.padded += 7 - n;
            u64::from_be_bytes(word)
        };
        self.high |= extra << (8 - self.valid);
        self.valid += 56;
    }
    fn check(&self) -> Result<()> {
        // The last few arithmetic decisions may use implicit zero padding.
        if self.padded * 8 > self.valid as usize + 16 {
            Err("Truncated VP8 partition")
        } else {
            Ok(())
        }
    }
    #[inline]
    fn bit(&mut self, p: u8) -> bool {
        if self.valid < 8 {
            self.refill()
        }
        let split = 1 + (((self.range - 1) * u32::from(p)) >> 8);
        let cut = (split as u64) << 56;
        let yes = self.high >= cut;
        let range = if yes { self.range - split } else { split };
        let (range, shift) = NORMALIZE[range as u8 as usize];
        let shift = u32::from(shift);
        self.high = (self.high - if yes { cut } else { 0 }) << shift;
        self.range = u32::from(range);
        self.valid -= shift;
        yes
    }
    #[inline(always)]
    fn flag(&mut self) -> bool {
        self.bit(128)
    }
    fn int(&mut self, n: usize) -> i32 {
        (0..n).fold(0, |v, _| v * 2 + self.flag() as i32)
    }
    fn signed(&mut self, n: usize) -> i32 {
        if !self.flag() {
            return 0;
        }
        let val = self.int(n);
        if self.flag() { -val } else { val }
    }
    fn bmode(&mut self, above: u8, left: u8) -> u8 {
        let p = &tables::BMODE[(above as usize * 10 + left as usize) * 9..];
        if !self.bit(p[0]) {
            0
        } else if !self.bit(p[1]) {
            1
        } else if !self.bit(p[2]) {
            2
        } else if !self.bit(p[3]) {
            if self.bit(p[4]) {
                5 + self.bit(p[5]) as u8
            } else {
                3
            }
        } else if !self.bit(p[6]) {
            4
        } else if !self.bit(p[7]) {
            7
        } else {
            8 + self.bit(p[8]) as u8
        }
    }
    fn large(&mut self, p: &[u8]) -> i32 {
        if !self.bit(p[3]) {
            if !self.bit(p[4]) {
                2
            } else {
                3 + self.bit(p[5]) as i32
            }
        } else if !self.bit(p[6]) {
            if !self.bit(p[7]) {
                5 + self.bit(159) as i32
            } else {
                7 + 2 * self.bit(165) as i32 + self.bit(145) as i32
            }
        } else {
            let high = self.bit(p[8]) as usize;
            let cat = 2 * high + self.bit(p[9 + high]) as usize;
            let probs: &[u8] = match cat {
                0 => &[173, 148, 140],
                1 => &[176, 155, 140, 135],
                2 => &[180, 157, 141, 134, 130],
                _ => &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129],
            };
            3 + (8 << cat) + probs.iter().fold(0, |acc, &p| 2 * acc + self.bit(p) as i32)
        }
    }
    fn coeffs(
        &mut self,
        probs: &[u8],
        ty: usize,
        mut context: usize,
        quant: [i32; 2],
        block: &mut Block,
    ) -> usize {
        const ZIG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
        const BAND: [usize; 16] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];
        let mut eob = true;
        for n in usize::from(ty == 0)..16 {
            let idx = ((ty * 8 + BAND[n]) * 3 + context) * 11;
            let p = &probs[idx..];
            if eob && !self.bit(p[0]) {
                return n;
            }
            eob = self.bit(p[1]);
            if !eob {
                context = 0;
                continue;
            }
            let large = self.bit(p[2]);
            let v = if large { self.large(p) } else { 1 };
            let sign = if self.flag() { -1 } else { 1 };
            block[ZIG[n]] = sign * v * quant[usize::from(n > 0)];
            context = 1 + large as usize;
        }
        16
    }
}

type Block = [i32; 16];
struct Header {
    segments: Option<[u8; 3]>,
    skip: Option<u8>,
    quant: [[[i32; 2]; 3]; 4],
    levels: [[u8; 2]; 4],
    probs: [u8; 1056],
    partitions: usize,
    filter: bool,
    simple: bool,
    sharp: i32,
}
impl Header {
    fn parse(d: &mut Decoder<'_>) -> Self {
        d.int(2);
        let mut absolute = false;
        let mut quant_delta = [0; 4];
        let mut filter_delta = [0; 4];
        let mut segments = None;
        if d.flag() {
            let update = d.flag();
            if d.flag() {
                absolute = d.flag();
                quant_delta = std::array::from_fn(|_| d.signed(7));
                filter_delta = std::array::from_fn(|_| d.signed(6));
            }
            if update {
                segments = Some(std::array::from_fn(|_| {
                    if d.flag() { d.int(8) as u8 } else { 255 }
                }));
            }
        }
        let simple = d.flag();
        let level = d.int(6);
        let sharp = d.int(3);
        let mut deltas = [0; 8];
        if d.flag() && d.flag() {
            deltas = std::array::from_fn(|_| d.signed(6));
        }
        let levels = std::array::from_fn(|s| {
            let base = (if absolute { 0 } else { level } + filter_delta[s]).clamp(0, 63);
            std::array::from_fn(|m| {
                (base + deltas[0] + if m == 1 { deltas[4] } else { 0 }).clamp(0, 63) as u8
            })
        });
        let partitions = 1 << d.int(2);
        let base = d.int(7);
        let [y, ydc, yac, c, ac] = std::array::from_fn(|_| d.signed(4));
        let quant = std::array::from_fn(|s| {
            let q = (if absolute { 0 } else { base } + quant_delta[s]).clamp(0, 127);
            let dcq = |delta: i32| tables::DC[(q + delta).clamp(0, 127) as usize];
            let acq = |delta: i32| tables::AC[(q + delta).clamp(0, 127) as usize];
            [
                [dcq(y), acq(0)],
                [2 * dcq(ydc), (acq(yac) * 155 / 100).max(8)],
                [dcq(c).min(132), acq(ac)],
            ]
        });
        d.flag();
        let mut probs = tables::COEFF;
        for (v, p) in probs.iter_mut().zip(tables::UPDATE) {
            if d.bit(p) {
                *v = d.int(8) as u8
            }
        }
        let skip = d.flag().then(|| d.int(8) as u8);
        Self {
            segments,
            skip,
            quant,
            levels,
            probs,
            partitions,
            filter: level != 0,
            simple,
            sharp,
        }
    }
}
#[derive(Clone, Default)]
struct Context {
    modes: [u8; 4],
    nz: [u8; 9],
}
struct Modes {
    seg: usize,
    skip: bool,
    y: u8,
    uv: u8,
    sub: [u8; 16],
}
impl Modes {
    fn parse(h: &Header, d: &mut Decoder<'_>, up: &mut Context, left: &mut Context) -> Self {
        let seg = h.segments.map_or(0, |p| {
            let hi = d.bit(p[0]) as usize;
            2 * hi + d.bit(p[1 + hi]) as usize
        });
        let skip = h.skip.is_some_and(|prob| d.bit(prob));
        let y = if !d.bit(145) {
            4
        } else if !d.bit(156) {
            d.bit(163) as u8
        } else {
            2 + d.flag() as u8
        };
        let mut sub = [0; 16];
        if y == 4 {
            for (i, v) in sub.iter_mut().enumerate() {
                *v = d.bmode(up.modes[i % 4], left.modes[i / 4]);
                up.modes[i % 4] = *v;
                left.modes[i / 4] = *v;
            }
        } else {
            let implied = [0, 2, 3, 1][y as usize];
            up.modes.fill(implied);
            left.modes.fill(implied);
        }
        let uv = if !d.bit(142) {
            0
        } else if !d.bit(114) {
            1
        } else {
            2 + d.bit(183) as u8
        };
        Self {
            seg,
            skip,
            y,
            uv,
            sub,
        }
    }
}
#[derive(Default)]
struct Residual {
    coeffs: [Block; 24],
    full: [bool; 24],
    nz: bool,
}
impl Residual {
    fn read(
        h: &Header,
        m: &Modes,
        d: &mut Decoder<'_>,
        up: &mut Context,
        left: &mut Context,
    ) -> Self {
        let mut result = Self::default();
        let y2 = m.y != 4;
        if m.skip {
            let n = 8 + y2 as usize;
            up.nz[..n].fill(0);
            left.nz[..n].fill(0);
            return result;
        }
        let [yq, y2q, uvq] = h.quant[m.seg];
        let mut read = |x: usize, y: usize, ty, q, block: &mut Block| {
            let n = d.coeffs(&h.probs, ty, (up.nz[x] + left.nz[y]) as usize, q, block);
            let nz = n > usize::from(ty == 0);
            up.nz[x] = nz as u8;
            left.nz[y] = nz as u8;
            (n, nz)
        };
        if y2 {
            let mut dc = [0; 16];
            read(8, 8, 1, y2q, &mut dc);
            for (block, val) in result.coeffs.iter_mut().zip(predict::wht(dc)) {
                block[0] = val;
                result.nz |= val != 0;
            }
        }
        for (j, block) in result.coeffs.iter_mut().enumerate() {
            let (n, nz) = if j < 16 {
                read(j % 4, j / 4, if y2 { 0 } else { 3 }, yq, block)
            } else {
                let off = 4 + (j - 16) / 4 * 2;
                read(off + j % 2, off + j / 2 % 2, 2, uvq, block)
            };
            result.nz |= nz;
            result.full[j] = n > 1;
        }
        result
    }
}

// A macroblock's coefficients depend on its neighbours' entropy contexts,
// but not on their reconstructed pixels. Overlap these two serial walks on
// large images. Three recycled batches bound the read-ahead even on stalls.
fn pipeline(
    count: usize,
    large: bool,
    mut read: impl FnMut(usize) -> Result<(Modes, Residual)> + Send,
    mut paint: impl FnMut(usize, &Modes, &Residual) -> Result<()>,
) -> Result<()> {
    use std::{sync::mpsc, thread};
    if large && super::super::parallel::cores() > 1 {
        let result = thread::scope(|scope| -> Option<Result<()>> {
            let (send, ready) = mpsc::sync_channel(1);
            let (recycle, free) = mpsc::sync_channel(3);
            for _ in 0..3 {
                recycle.send(Vec::with_capacity(BATCH)).ok()?;
            }
            let read = &mut read;
            let worker = super::super::parallel::row_worker()
                .spawn_scoped(scope, move || -> Result<()> {
                    for start in (0..count).step_by(BATCH) {
                        let mut batch = free.recv().map_err(|_| "Image decoding cancelled")?;
                        for i in start..(start + BATCH).min(count) {
                            batch.push(read(i)?);
                        }
                        send.send(batch).map_err(|_| "Image decoding cancelled")?;
                    }
                    Ok(())
                })
                .ok()?;
            let mut i = 0;
            for mut batch in ready {
                for (m, r) in &batch {
                    if let Err(err) = paint(i, m, r) {
                        return Some(Err(err));
                    }
                    i += 1;
                }
                batch.clear();
                let _ = recycle.send(batch);
            }
            Some(worker.join().unwrap_or(Err("VP8 decoder stopped")))
        });
        if let Some(result) = result {
            return result;
        }
    }
    for i in 0..count {
        let (mode, residual) = read(i)?;
        paint(i, &mode, &residual)?;
    }
    Ok(())
}

// Predict from the unfiltered row above. Filtering that row may still
// change the bottom edge two rows back. Only then can we emit it, using
// one more preceding row for chroma interpolation.
const WINDOW: usize = 4;
struct Window<'a> {
    header: &'a Header,
    stop: &'a dyn Fn() -> bool,
    out: Image,
    alpha: bool,
    first: usize,
    planes: [Plane; 3],
    filters: [Vec<(u8, bool)>; 2],
}
impl Window<'_> {
    fn paint(&mut self, i: usize, mode: &Modes, residual: &Residual) -> Result<()> {
        let cols = self.filters[0].len();
        let (x, y) = (i % cols, i / cols);
        if x == 0 {
            if (self.stop)() {
                return Err("Image decoding cancelled");
            }
            if y - self.first == WINDOW {
                for plane in &mut self.planes {
                    plane.data.copy_within(plane.size * plane.stride.., 0);
                }
                self.first += 1;
            }
        }
        for (idx, plane) in self.planes.iter_mut().enumerate() {
            plane.reconstruct(idx, x, y - self.first, mode, residual);
        }
        self.filters[y % 2][x] = (
            self.header.levels[mode.seg][usize::from(mode.y == 4)],
            mode.y == 4 || residual.nz,
        );
        if x + 1 == cols {
            self.emit(y)?;
        }
        Ok(())
    }
    fn emit(&mut self, y: usize) -> Result<()> {
        if self.header.filter && y > 0 && y <= self.out.height.div_ceil(16) {
            filter::apply(
                &mut self.planes,
                &self.filters[(y - 1) % 2],
                y - 1 - self.first,
                self.header.simple,
                self.header.sharp,
                self.stop,
            )?;
        }
        if y >= 2 {
            filter::rgba(
                &mut self.out,
                y - 2,
                self.first,
                &self.planes,
                self.alpha,
                self.stop,
            )?;
        }
        Ok(())
    }
}

pub(super) fn read(
    data: &[u8],
    alpha: Option<&[u8]>,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Image> {
    if data.len() < 10 || data[0] & 1 != 0 || data[3..6] != [0x9d, 1, 0x2a] {
        return Err("Invalid VP8 key frame");
    }
    let w = u16::from_le_bytes([data[6], data[7]]) as usize & 0x3fff;
    let h = u16::from_le_bytes([data[8], data[9]]) as usize & 0x3fff;
    area(w, h)?;
    let size = le24(data) >> 5;
    let (control, tail) = data[10..]
        .split_at_checked(size)
        .ok_or("Short VP8 control partition")?;
    let mut d = Decoder::new(control);
    let header = Header::parse(&mut d);
    d.check()?;
    let (sizes, mut bytes) = tail
        .split_at_checked((header.partitions - 1) * 3)
        .ok_or("Truncated VP8 partition table")?;
    let mut parts = Vec::with_capacity(header.partitions);
    for s in sizes.as_chunks::<3>().0 {
        let (data, rest) = bytes
            .split_at_checked(le24(s))
            .ok_or("Truncated VP8 data partition")?;
        parts.push(Decoder::new(data));
        bytes = rest;
    }
    parts.push(Decoder::new(bytes));
    let (cols, rows) = (w.div_ceil(16), h.div_ceil(16));
    let mut up = vec![Context::default(); cols];
    let out = if let Some(chunk) = alpha {
        super::alpha_plane(w, h, chunk, stop)?
    } else {
        Image::new(w, h, "WebP")?
    };
    let mut left = Context::default();
    let decode = |i: usize| {
        if i.is_multiple_of(BATCH) && stop() {
            return Err("Image decoding cancelled");
        }
        let x = i % cols;
        if x == 0 {
            left = Context::default();
        }
        let ctx = &mut up[x];
        let t = &mut parts[(i / cols) % header.partitions];
        let mode = Modes::parse(&header, &mut d, ctx, &mut left);
        let residual = Residual::read(&header, &mode, t, ctx, &mut left);
        d.check()?;
        t.check()?;
        Ok((mode, residual))
    };
    let mut window = Window {
        header: &header,
        stop,
        out,
        alpha: alpha.is_some(),
        first: 0,
        planes: [
            Plane::new(cols, rows.min(WINDOW), 16),
            Plane::new(cols, rows.min(WINDOW), 8),
            Plane::new(cols, rows.min(WINDOW), 8),
        ],
        filters: std::array::from_fn(|_| vec![(0, false); cols]),
    };
    pipeline(cols * rows, w * h >= 256 * 1024, decode, |i, m, r| {
        window.paint(i, m, r)
    })?;
    // Drain the delayed filter and conversion stages, even for one row.
    window.emit(rows)?;
    window.emit(rows + 1)?;
    Ok(window.out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::image::parallel::OVERRIDE;

    #[test]
    fn batches_keep_order_and_stop_when_either_side_fails() {
        let block = |i| {
            Ok((
                Modes {
                    seg: i,
                    skip: false,
                    y: 0,
                    uv: 0,
                    sub: [0; 16],
                },
                Residual::default(),
            ))
        };
        for cores in [1, 2] {
            OVERRIDE.set(Some(cores));
            let mut next = 0;
            let count = BATCH * 8 + 3;
            pipeline(count, true, block, |i, m, _| {
                assert_eq!((i, m.seg), (next, next));
                next += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(next, count);
            assert_eq!(
                pipeline(count, true, block, |_, _, _| Err("consumer stopped")),
                Err("consumer stopped")
            );
            assert_eq!(
                pipeline(
                    count,
                    true,
                    |i| if i == BATCH + 1 {
                        Err("bad token")
                    } else {
                        block(i)
                    },
                    |_, _, _| Ok(())
                ),
                Err("bad token")
            );
            OVERRIDE.set(None);
        }
    }
    #[test]
    fn normalization_matches_every_interval_and_probability() {
        for range in 128..=255u32 {
            for probability in 0..=255u8 {
                let split = 1 + (((range - 1) * u32::from(probability)) >> 8);
                for (hi, yes, r) in [(split - 1, false, split), (split, true, range - split)] {
                    let mut d = Decoder {
                        valid: 56,
                        range,
                        high: u64::from(hi) << 56,
                        ..Decoder::new(&[])
                    };
                    assert_eq!(d.bit(probability), yes);
                    let shift = r.leading_zeros() - 24;
                    assert_eq!((d.range, d.valid), (r << shift, 56 - shift));
                    assert_eq!(
                        d.high,
                        if yes {
                            0
                        } else {
                            (u64::from(hi) << 56) << shift
                        }
                    );
                }
            }
        }
    }
}
