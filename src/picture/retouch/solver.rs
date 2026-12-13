//! Cell-centred multigrid for the RGB correction in a healing stroke.
//! Fine boundary values are fixed. At an image edge there is no neighbour
//! across the edge (zero normal derivative). Coarse grids solve for error,
//! so their boundary values stay zero.
use super::{Stop, check};

const MAX_LEVELS: usize = 12;
const MAX_CYCLES: usize = 64;
const TOLERANCE: f64 = 1e-3;

struct Level {
    w: usize,
    h: usize,
    inside: Vec<u8>,
    // Active horizontal range per row. Thin diagonal strokes can have a
    // very large bounding rectangle with only a few pixels in each row.
    rows: Vec<(usize, usize)>,
    values: Vec<f64>,
    rhs: Vec<f64>,
}

impl Level {
    fn new(w: usize, h: usize, inside: Vec<u8>, coarse: bool) -> Self {
        let rows = inside
            .chunks_exact(w)
            .map(|row| match row.iter().position(|v| *v != 0) {
                None => (0, 0),
                Some(left) => (left, 1 + row.iter().rposition(|v| *v != 0).unwrap()),
            })
            .collect();
        Self {
            w,
            h,
            inside,
            rows,
            values: vec![0.; w * h],
            rhs: if coarse { vec![0.; w * h] } else { vec![] },
        }
    }
    fn coarser(&self) -> Option<Self> {
        if self.w <= 3 && self.h <= 3 {
            return None;
        }
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        let mut cells = vec![0; w * h];
        for y in 0..h {
            let top = y * 2 * self.w;
            let bottom = (y * 2 + 1).min(self.h - 1) * self.w;
            for x in 0..w {
                let left = x * 2;
                let right = (left + 1).min(self.w - 1);
                // A single fixed child must keep its coarse parent fixed.
                if self.inside[top + left] != 0
                    && self.inside[top + right] != 0
                    && self.inside[bottom + left] != 0
                    && self.inside[bottom + right] != 0
                {
                    cells[y * w + x] = 1;
                }
            }
        }
        cells.contains(&1).then(|| Self::new(w, h, cells, true))
    }

    #[inline]
    fn neighbours(&self, x: usize, y: usize, i: usize) -> (f64, f64) {
        let u = &self.values;
        let w = self.w;
        if x > 0 && x + 1 < w && y > 0 && y + 1 < self.h {
            return (u[i - 1] + u[i + 1] + u[i - w] + u[i + w], 4.);
        }
        let mut sum = 0.;
        let mut n = 0;
        if x > 0 {
            sum += u[i - 1];
            n += 1;
        }
        if x + 1 < w {
            sum += u[i + 1];
            n += 1;
        }
        if y > 0 {
            sum += u[i - w];
            n += 1;
        }
        if y + 1 < self.h {
            sum += u[i + w];
            n += 1;
        }
        (sum, n as f64)
    }

    #[inline]
    fn rhs(&self, i: usize) -> f64 {
        if self.rhs.is_empty() { 0. } else { self.rhs[i] }
    }

    fn smooth(&mut self, sweeps: usize, stop: Stop<'_>) -> Result<(), &'static str> {
        for _ in 0..sweeps {
            for red_black in 0..2 {
                for (y, &(lo, hi)) in self.rows.iter().enumerate() {
                    if y % 64 == 0 {
                        check(stop)?
                    }
                    let first = lo + ((lo + y + red_black) & 1);
                    for x in (first..hi).step_by(2) {
                        let i = y * self.w + x;
                        if self.inside[i] != 0 {
                            let (sum, n) = self.neighbours(x, y, i);
                            if n > 0. {
                                self.values[i] = (sum + self.rhs(i)) / n;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[inline]
    fn residual(&self, x: usize, y: usize) -> f64 {
        let i = y * self.w + x;
        let (sum, n) = self.neighbours(x, y, i);
        self.rhs(i) - (n * self.values[i] - sum)
    }

    fn converged(&self) -> bool {
        for (y, &(lo, hi)) in self.rows.iter().enumerate() {
            for x in lo..hi {
                if self.inside[y * self.w + x] != 0 && self.residual(x, y).abs() > TOLERANCE {
                    return false;
                }
            }
        }
        true
    }

    /// Sum the residual of a 2x2 group. Duplicate the final row or column
    /// on odd-sized grids to preserve the factor of four.
    fn restrict(&self, coarse: &mut Self) {
        coarse.values.fill(0.);
        for (y, &(lo, hi)) in coarse.rows.iter().enumerate() {
            for x in lo..hi {
                let i = y * coarse.w + x;
                if coarse.inside[i] == 0 {
                    continue;
                }
                let (x, y) = (x * 2, y * 2);
                let a = self.residual(x, y);
                coarse.rhs[i] = match (x + 1 < self.w, y + 1 < self.h) {
                    (true, true) => {
                        a + self.residual(x + 1, y)
                            + self.residual(x, y + 1)
                            + self.residual(x + 1, y + 1)
                    }
                    (true, false) => 2. * (a + self.residual(x + 1, y)),
                    (false, true) => 2. * (a + self.residual(x, y + 1)),
                    (false, false) => 4. * a,
                }
            }
        }
    }

    fn prolong(&mut self, coarse: &Self) {
        let far = |i: usize, n: usize| {
            if i.is_multiple_of(2) {
                (i / 2).saturating_sub(1)
            } else {
                (i / 2 + 1).min(n - 1)
            }
        };
        let u = &coarse.values;
        for (y, &(lo, hi)) in self.rows.iter().enumerate() {
            let row = y / 2 * coarse.w;
            let other = far(y, coarse.h) * coarse.w;
            for x in lo..hi {
                let i = y * self.w + x;
                if self.inside[i] == 0 {
                    continue;
                }
                let a = x / 2;
                let b = far(x, coarse.w);
                self.values[i] +=
                    (9. * u[row + a] + 3. * u[row + b] + 3. * u[other + a] + u[other + b]) / 16.;
            }
        }
    }
}

fn cycle(levels: &mut [Level], stop: Stop<'_>) -> Result<(), &'static str> {
    let (fine, tail) = levels.split_first_mut().unwrap();
    if tail.is_empty() {
        return fine.smooth(if fine.rhs.is_empty() { 4 } else { 24 }, stop);
    }
    fine.smooth(2, stop)?;
    fine.restrict(&mut tail[0]);
    cycle(tail, stop)?;
    fine.prolong(&tail[0]);
    fine.smooth(2, stop)
}

/// Share the pyramid and scratch arrays across channels. Source values
/// are sampled at the boundary and output, without retaining three extra
/// floating-point image buffers or a zero right-hand side on the fine grid.
pub(super) struct Solver(Vec<Level>);

impl Solver {
    pub(super) fn new(w: usize, h: usize, inside: Vec<u8>) -> Self {
        let mut levels = vec![Level::new(w, h, inside, false)];
        while levels.len() < MAX_LEVELS {
            let Some(next) = levels.last().unwrap().coarser() else {
                break;
            };
            levels.push(next);
        }
        Self(levels)
    }

    pub(super) fn channel(
        &mut self,
        boundary: impl Fn(usize, usize) -> f64,
        stop: Stop<'_>,
    ) -> Result<&[f64], &'static str> {
        let fine = &mut self.0[0];
        let mut sum = 0.;
        let mut count = 0;
        for (y, row) in fine.values.chunks_exact_mut(fine.w).enumerate() {
            if y % 64 == 0 {
                check(stop)?
            }
            for (x, v) in row.iter_mut().enumerate() {
                if fine.inside[y * fine.w + x] == 0 {
                    *v = boundary(x, y);
                    sum += *v;
                    count += 1;
                }
            }
        }
        let mean = if count == 0 {
            0.
        } else {
            sum * (1. / count as f64)
        };
        for (v, &inside) in fine.values.iter_mut().zip(&fine.inside) {
            if inside != 0 {
                *v = mean
            }
        }
        for _ in 0..MAX_CYCLES {
            check(stop)?;
            if self.0[0].converged() {
                break;
            }
            cycle(&mut self.0, stop)?;
        }
        Ok(&self.0[0].values)
    }
}
