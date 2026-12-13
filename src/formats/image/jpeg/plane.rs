//! Component sample geometry. Each component may use a larger IDCT than
//! the luma plane when that avoids upsampling a subsampled colour channel.
use super::{Component, Frame, Result, reduced, transform};

#[derive(Default, Clone, Copy)]
enum Filter {
    #[default]
    Direct,
    Horizontal,
    Both,
    Vertical,
    Box,
}

#[derive(Clone, Default)]
pub(super) struct Plane {
    values: Vec<u8>,
    side: usize,
    stride: usize,
    lines: usize,
    width: usize,
    height: usize,
    nx: usize,
    dx: usize,
    ny: usize,
    dy: usize,
    filter: Filter,
}

impl Frame {
    /// A sequential interleaved scan needs the previous, current and next
    /// MCU rows for the triangle filter. Multi-scan files use full planes.
    pub(super) fn prepare(&mut self, ring: bool) -> Result<()> {
        let small = 8 / self.den;
        let (dx, dy) = (self.h * small, self.v * small);
        let mut budget = if ring {
            24 * 1024 * 1024
        } else {
            96usize * 1024 * 1024
        };
        for c in &mut self.parts {
            let mut side = small;
            while side < 8 && dx.is_multiple_of(2 * c.h * side) && dy.is_multiple_of(2 * c.v * side)
            {
                side *= 2;
            }
            let (nx, ny) = (side * c.h, side * c.v);
            let stride = c.cols * side;
            let lines = if ring { c.rows.min(3 * c.v) } else { c.rows } * side;
            let width = (self.width * nx).div_ceil(8 * self.h);
            let height = (self.height * ny).div_ceil(8 * self.v);
            let filter = match (dx == nx, dy == ny) {
                (true, true) => Filter::Direct,
                (false, true) if small > 1 && dx == 2 * nx && width > 2 => Filter::Horizontal,
                (false, false) if small > 1 && dx == 2 * nx && dy == 2 * ny && width > 2 => {
                    Filter::Both
                }
                (true, false) if small > 1 && dy == 2 * ny => Filter::Vertical,
                _ => Filter::Box,
            };
            budget = budget
                .checked_sub(stride * lines)
                .ok_or("JPEG sample storage limit")?;
            c.plane = Plane {
                values: vec![0; stride * lines],
                side,
                stride,
                lines,
                width,
                height,
                nx,
                dx,
                ny,
                dy,
                filter,
            };
        }
        Ok(())
    }
}

impl Component {
    pub(super) fn store(&mut self, index: usize, c: &[i16; 64]) -> Result<()> {
        let q = self
            .quant
            .as_ref()
            .ok_or("Missing JPEG quantization table")?;
        let p = &mut self.plane;
        let line = index / self.cols * p.side % p.lines;
        let offset = line * p.stride + (index % self.cols) * p.side;
        let out = &mut p.values[offset..];
        if p.side == 8 {
            transform::block(c, q, out, p.stride)
        } else {
            reduced::block(c, q, out, p.stride, p.side)
        }
        Ok(())
    }

    pub(super) fn reconstruct(&mut self, progressive: bool, stop: &dyn Fn() -> bool) -> Result<()> {
        for (index, block) in std::mem::take(&mut self.blocks).iter().enumerate() {
            if index % 1024 == 0 && stop() {
                return Err("Image decoding cancelled");
            }
            if progressive {
                // Successive approximation kept blocks in spectral order.
                // Convert once to match the natural-order quantizer.
                let mut natural = [0; 64];
                for (&i, &v) in super::ZZ.iter().zip(block) {
                    natural[i] = v;
                }
                self.store(index, &natural)?;
            } else {
                self.store(index, block)?;
            }
        }
        Ok(())
    }
}
#[derive(Clone, Copy, Default)]
pub(super) struct Row<'a> {
    main: &'a [u8],
    next: &'a [u8],
    filter: Filter,
    nx: usize,
    dx: usize,
    round: i32,
}

#[inline]
fn neighbour(x: usize, i: usize, n: usize) -> usize {
    if x.is_multiple_of(2) {
        i.saturating_sub(1)
    } else {
        (i + 1).min(n - 1)
    }
}

impl Plane {
    #[inline]
    fn row(&self, y: usize) -> Row<'_> {
        let at = |j| {
            let start = (j % self.lines) * self.stride;
            &self.values[start..start + self.width]
        };
        let i = y * self.ny / self.dy;
        let main = at(i);
        let next = if matches!(self.filter, Filter::Both | Filter::Vertical) {
            at(neighbour(y, i, self.height))
        } else {
            main
        };
        Row {
            main,
            next,
            filter: self.filter,
            nx: self.nx,
            dx: self.dx,
            round: 1 + (y & 1) as i32,
        }
    }
}
impl Frame {
    // A single component sets both maximum sampling factors, so
    // the grayscale plane is always at output resolution.
    pub(super) fn gray(&self, y: usize) -> &[u8] {
        debug_assert_eq!(self.parts.len(), 1);
        self.parts[0].plane.row(y).main
    }
    pub(super) fn rows(&self, y: usize) -> [Row<'_>; 4] {
        let mut rows = [Row::default(); 4];
        for (row, c) in rows.iter_mut().zip(&self.parts) {
            *row = c.plane.row(y);
        }
        rows
    }
}
impl Row<'_> {
    #[inline]
    pub fn sample(self, x: usize) -> i32 {
        let cur = self.main;
        match self.filter {
            Filter::Direct => cur[x] as i32,
            Filter::Horizontal => {
                let i = x / 2;
                let j = neighbour(x, i, cur.len());
                (3 * cur[i] as i32 + cur[j] as i32 + 1 + (x & 1) as i32) >> 2
            }
            Filter::Both => {
                let i = x / 2;
                let j = neighbour(x, i, cur.len());
                (9 * cur[i] as i32
                    + 3 * self.next[i] as i32
                    + 3 * cur[j] as i32
                    + self.next[j] as i32
                    + 8
                    - (x & 1) as i32)
                    >> 4
            }
            Filter::Vertical => (3 * cur[x] as i32 + self.next[x] as i32 + self.round) >> 2,
            Filter::Box => cur[x * self.nx / self.dx] as i32,
        }
    }
}

impl Row<'_> {
    /// Resolve the filter just once per scanline. The two output samples
    /// between adjacent source texels use the same two vertical sums with
    /// reversed weights and alternating rounding offsets.
    #[inline(always)]
    pub(super) fn expanded<'a>(&'a self, dst: &'a mut [u8]) -> &'a [u8] {
        match self.filter {
            Filter::Direct => return &self.main[..dst.len()],
            Filter::Horizontal => self.double::<false>(dst),
            Filter::Both => self.double::<true>(dst),
            Filter::Vertical => {
                for ((v, &a), &b) in dst.iter_mut().zip(self.main).zip(self.next) {
                    *v = ((3 * a as i32 + b as i32 + self.round) >> 2) as u8;
                }
            }
            Filter::Box => {
                for (i, v) in dst.iter_mut().enumerate() {
                    *v = self.main[i * self.nx / self.dx];
                }
            }
        }
        dst
    }
    #[inline(always)]
    fn double<const VERTICAL: bool>(&self, dst: &mut [u8]) {
        let n = dst.len().div_ceil(2);
        let main = &self.main[..n];
        let next = &self.next[..n];
        let sum = |i: usize| {
            if VERTICAL {
                3 * main[i] as u16 + next[i] as u16
            } else {
                main[i] as u16
            }
        };
        let shift = if VERTICAL { 4 } else { 2 };
        let (odd, even) = if VERTICAL { (7, 8) } else { (2, 1) };
        dst[0] = ((4 * sum(0) + even) >> shift) as u8;
        let pairs = dst[1..].as_chunks_mut::<2>().0;
        for (i, p) in pairs.iter_mut().enumerate() {
            let a = sum(i);
            let b = sum(i + 1);
            *p = [
                ((3 * a + b + odd) >> shift) as u8,
                ((3 * b + a + even) >> shift) as u8,
            ];
        }
        if dst.len().is_multiple_of(2) {
            dst[2 * n - 1] = ((4 * sum(n - 1) + odd) >> shift) as u8;
        }
    }
    pub(super) fn vertical(&self) -> bool {
        matches!(self.filter, Filter::Both | Filter::Vertical)
    }
}
