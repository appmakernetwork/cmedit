//! Convert the child's pixel crop and stretch into grid bounds. The same
//! placement describes the half-block fallback and the outer terminal.
use super::{Picture, Place};
use crate::dialog::Rect;
type Size = (usize, usize);

#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub src: Rect,
    pub offset: Size,
    pub cell: Size,
    pub cols: usize,
    pub rows: usize,
    pub scaled: bool,
}
impl Region {
    pub(super) fn new(
        image: &Picture,
        mut src: Rect,
        offset: Size,
        (cols, rows): Size,
        cell: Size,
    ) -> Option<Self> {
        if src.x >= image.width || src.y >= image.height {
            return None;
        }
        let limit = |n: usize, max| if n == 0 { max } else { n.min(max) };
        src.w = limit(src.w, image.width - src.x);
        src.h = limit(src.h, image.height - src.y);
        let (cw, ch) = cell;
        let scaled = cols > 0 || rows > 0;
        let (ox, oy) = if scaled {
            (0, 0)
        } else {
            (offset.0.min(cw - 1), offset.1.min(ch - 1))
        };
        // Use u64 even on a 32-bit host. Requested dimensions are u32,
        // the source is bounded at 65536 and a cell is at most 128×256.
        let aspect = |n: usize, d: usize, s: usize, a: usize, b: usize| {
            (n as u64 * d as u64 * s as u64)
                .div_ceil(a as u64 * b as u64)
                .min(1000) as usize
        };
        let (cols, rows) = match (cols, rows) {
            (0, 0) => ((ox + src.w).div_ceil(cw), (oy + src.h).div_ceil(ch)),
            (c, 0) => (c, aspect(c, cw, src.h, src.w, ch)),
            (0, r) => (aspect(r, ch, src.w, src.h, cw), r),
            both => both,
        };
        Some(Self {
            src,
            offset: (ox, oy),
            cell,
            cols: cols.clamp(1, 1000),
            rows: rows.clamp(1, 1000),
            scaled,
        })
    }
    fn piece(self, box_: Rect, grid_origin: (usize, isize), cell: Size) -> Option<Piece> {
        let Rect { x, y, w, h } = box_;
        let (cw, ch) = cell;
        let (ow, oh) = self.cell;
        let (ox, oy) = self.offset;
        let Rect {
            x: sx,
            y: sy,
            w: sw,
            h: sh,
        } = self.src;
        let (xa, xb, ya, yb, offset, dest) = if self.scaled {
            // A heavily stretched, clipped cell can still expose one pixel.
            let xa = x * sw / self.cols;
            let ya = y * sh / self.rows;
            (
                xa,
                ((x + w) * sw / self.cols).max(xa + 1),
                ya,
                ((y + h) * sh / self.rows).max(ya + 1),
                (0, 0),
                (w * cw, h * ch),
            )
        } else {
            let ex = |i: usize| (i * ow).saturating_sub(ox).min(sw);
            let ey = |j: usize| (j * oh).saturating_sub(oy).min(sh);
            let (xa, xb, ya, yb) = (ex(x), ex(x + w), ey(y), ey(y + h));
            let left = if x == 0 { ox * cw / ow } else { 0 };
            let top = if y == 0 { oy * ch / oh } else { 0 };
            (
                xa,
                xb,
                ya,
                yb,
                (left, top),
                (((xb - xa) * cw / ow).max(1), ((yb - ya) * ch / oh).max(1)),
            )
        };
        if xb <= xa || yb <= ya {
            return None;
        }
        Some(Piece {
            cells: Rect {
                x: grid_origin.0 + x,
                y: (grid_origin.1 + y as isize) as usize,
                w,
                h,
            },
            src: Rect {
                x: sx + xa,
                y: sy + ya,
                w: xb - xa,
                h: yb - ya,
            },
            offset,
            dest,
            native: !self.scaled && cell == self.cell,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Piece {
    pub cells: Rect,
    pub src: Rect,
    pub offset: Size,
    pub dest: Size,
    pub native: bool,
}
impl Piece {
    pub fn sample(self, image: &Picture, x: usize, y: usize) -> [u8; 4] {
        let (Some(x), Some(y)) = (x.checked_sub(self.offset.0), y.checked_sub(self.offset.1))
        else {
            return [0; 4];
        };
        if x >= self.dest.0 || y >= self.dest.1 {
            return [0; 4];
        }
        let scale =
            |v: usize, src: usize, dst: usize| ((v as u64 * src as u64) / (dst as u64)) as usize;
        image.pixel(
            self.src.x + scale(x, self.src.w, self.dest.0),
            self.src.y + scale(y, self.src.h, self.dest.1),
        )
    }
}

#[non_exhaustive]
pub struct Visible<'a> {
    pub top: isize,
    pub place: &'a Place,
    pub picture: &'a Picture,
}
impl Picture {
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        self.rgba.as_chunks::<4>().0[y * self.width + x]
    }
}

impl Visible<'_> {
    /// Visible portion of the box, in placement-relative cells.
    pub fn bounds(&self, (cols, rows): Size) -> Rect {
        let x = 0;
        let y = self.top.min(0).unsigned_abs();
        let w = self
            .place
            .region
            .cols
            .min(cols.saturating_sub(self.place.col));
        let h = self
            .place
            .region
            .rows
            .min(rows.saturating_add_signed(-self.top))
            .saturating_sub(y);
        Rect { x, y, w, h }
    }
    /// Join adjacent rows with identical sixel damage into a single run
    /// of rectangles. The caller can stop if its frame budget runs out.
    pub(crate) fn pieces(
        &self,
        cell: Size,
        grid: Size,
        mut emit: impl FnMut(Piece) -> bool,
    ) -> bool {
        let pl = self.place;
        let Rect { y, w, h, .. } = self.bounds(grid);
        if w == 0 || h == 0 {
            return true;
        }
        let mut add = |r| {
            pl.region
                .piece(r, (pl.col, self.top), cell)
                .is_none_or(&mut emit)
        };
        if pl.removed == 0 {
            return add(Rect { x: 0, y, w, h });
        }
        let mut prev = Vec::new();
        let mut runs = Vec::new();
        let mut start = y;
        for j in y..=y + h {
            runs.clear();
            if j < y + h {
                let mut i = 0;
                while i < w {
                    if pl.erased(i, j) {
                        i += 1;
                        continue;
                    }
                    let x = i;
                    while i < w && !pl.erased(i, j) {
                        i += 1;
                    }
                    runs.push((x, i - x));
                }
            }
            if runs != prev {
                for &(x, n) in &prev {
                    if !add(Rect {
                        x,
                        y: start,
                        w: n,
                        h: j - start,
                    }) {
                        return false;
                    }
                }
                std::mem::swap(&mut prev, &mut runs);
                start = j;
            }
        }
        true
    }
    /// Average at most nine samples per half. A transparent majority
    /// leaves the underlying terminal cell colour alone.
    pub fn half(&self, x: usize, y: usize, lower: bool) -> Option<u32> {
        let r = self.place.region;
        if x >= r.cols || y >= r.rows {
            return None;
        }
        let Rect {
            x: sx,
            y: sy,
            w: sw,
            h: sh,
        } = r.src;
        let (cw, ch) = r.cell;
        let (ox, oy) = r.offset;
        let k = 2 * y + usize::from(lower);
        let (xa, xb, ya, yb) = if r.scaled {
            let a = x * sw / r.cols;
            let b = k * sh / (2 * r.rows);
            (
                a,
                ((x + 1) * sw / r.cols).max(a + 1),
                b,
                ((k + 1) * sh / (2 * r.rows)).max(b + 1),
            )
        } else {
            (
                (x * cw).saturating_sub(ox),
                ((x + 1) * cw).saturating_sub(ox).min(sw),
                (k * ch / 2).saturating_sub(oy),
                ((k + 1) * ch / 2).saturating_sub(oy).min(sh),
            )
        };
        if xa >= xb || ya >= yb {
            return None;
        }
        let samples = |a: usize, b: usize| {
            let count = (b - a).min(3);
            (0..count).map(move |i| a + (b - a) * (2 * i + 1) / (2 * count))
        };
        let mut sum = [0u32; 3];
        let (mut n, mut total) = (0u32, 0u32);
        for j in samples(ya, yb) {
            for i in samples(xa, xb) {
                let [red, green, blue, alpha] = self.picture.pixel(sx + i, sy + j);
                total += 1;
                if alpha >= 128 {
                    n += 1;
                    sum[0] += red as u32;
                    sum[1] += green as u32;
                    sum[2] += blue as u32;
                }
            }
        }
        if n * 2 < total {
            return None;
        }
        let [r, g, b] = sum.map(|v| v / n);
        Some((r << 16) | (g << 8) | b)
    }
}
