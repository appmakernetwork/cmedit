//! Spatial prediction and integer inverse transforms. The luma DC block
//! supplies one coefficient to each of the sixteen 4×4 luma blocks.
use super::{Block, Modes, Residual};

pub(super) struct Plane {
    pub stride: usize,
    pub data: Vec<u8>,
    pub size: usize,
}

fn transform(mut block: Block, pass: impl Fn(i32, i32, i32, i32) -> [i32; 4]) -> Block {
    for c in 0..4 {
        let col = pass(block[c], block[c + 4], block[c + 8], block[c + 12]);
        for r in 0..4 {
            block[4 * r + c] = col[r]
        }
    }
    for row in block.as_chunks_mut::<4>().0 {
        *row = pass(row[0], row[1], row[2], row[3])
    }
    block
}
pub(super) fn wht(block: Block) -> Block {
    transform(block, |x, y, z, w| {
        let (a, b, c, d) = (x + w, y + z, y - z, x - w);
        [a + b, c + d, a - b, d - c]
    })
    .map(|v| (v + 3) >> 3)
}
fn idct(block: Block) -> Block {
    // Malformed high-frequency coefficients can exceed i32 when multiplied
    // by the fractional factors, even though every final result fits.
    let mul = |x: i32, k: i64| ((x as i64 * k) >> 16) as i32;
    transform(block, |x, y, z, w| {
        let a = x + z;
        let b = x - z;
        let c = mul(y, 35468) - mul(w, 85627);
        let d = mul(y, 85627) + mul(w, 35468);
        [a + d, b + c, b - c, a - d]
    })
    .map(|v| (v + 4) >> 3)
}
fn clip(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

impl Plane {
    pub fn new(cols: usize, rows: usize, size: usize) -> Self {
        Self {
            stride: cols * size,
            size,
            data: vec![0; cols * rows * size * size],
        }
    }
    fn get(&self, x: usize, y: usize) -> i32 {
        if y == usize::MAX {
            127
        } else if x == usize::MAX {
            129
        } else {
            self.data[y * self.stride + x.min(self.stride - 1)] as i32
        }
    }
    pub fn reconstruct(&mut self, id: usize, mx: usize, my: usize, m: &Modes, r: &Residual) {
        let x = mx * self.size;
        let y = my * self.size;
        let mode = if id == 0 { m.y } else { m.uv };
        if mode != 4 {
            self.whole(x, y, mode);
        }
        let per = self.size / 4;
        for j in 0..per * per {
            let bx = x + 4 * (j % per);
            let by = y + 4 * (j / per);
            if mode == 4 {
                // The rightmost sub-block always uses samples from the
                // row above the entire macroblock for its upper right.
                let ty = if j % 4 == 3 { y } else { by };
                self.sub(bx, by, ty, m.sub[j]);
            }
            let index = [0, 16, 20][id] + j;
            let coeffs = r.coeffs[index];
            let delta = if r.full[index] {
                idct(coeffs)
            } else if coeffs[0] != 0 {
                [(coeffs[0] + 4) >> 3; 16]
            } else {
                continue;
            };
            for (dy, values) in delta.as_chunks::<4>().0.iter().enumerate() {
                let start = (by + dy) * self.stride + bx;
                for (p, &v) in self.data[start..start + 4].iter_mut().zip(values) {
                    *p = clip(i32::from(*p) + v);
                }
            }
        }
    }

    fn whole(&mut self, x: usize, y: usize, mode: u8) {
        let mut left = [0; 16];
        let mut above = [0; 16];
        let l = x.wrapping_sub(1);
        let t = y.wrapping_sub(1);
        for i in 0..self.size {
            above[i] = self.get(x + i, t);
            left[i] = self.get(l, y + i);
        }
        let corner = self.get(l, t);
        let sum = if mode == 0 {
            let mut total = 0;
            let count = (usize::from(x > 0) + usize::from(y > 0)) * self.size;
            if x > 0 {
                total += left.iter().sum::<i32>();
            }
            if y > 0 {
                total += above.iter().sum::<i32>();
            }
            if count == 0 {
                128
            } else {
                ((total + count as i32 / 2) / count as i32) as u8
            }
        } else {
            0
        };
        for (i, &lv) in left[..self.size].iter().enumerate() {
            let start = (y + i) * self.stride + x;
            let row = &mut self.data[start..start + self.size];
            match mode {
                0 => row.fill(sum),
                1 => {
                    for (p, &v) in row.iter_mut().zip(&above) {
                        *p = v as u8
                    }
                }
                2 => row.fill(lv as u8),
                _ => {
                    for (p, &v) in row.iter_mut().zip(&above) {
                        *p = clip(lv + v - corner)
                    }
                }
            }
        }
    }

    fn sub(&mut self, x: usize, y: usize, ty: usize, mode: u8) {
        let mut e = [0i32; 13];
        let l = x.wrapping_sub(1);
        let t = y.wrapping_sub(1);
        e[4] = self.get(l, t);
        for k in 0..4 {
            e[3 - k] = self.get(l, y + k);
            e[5 + k] = self.get(x + k, t);
            e[9 + k] = self.get(x + k + 4, ty.wrapping_sub(1));
        }
        let dc = (e[..4].iter().sum::<i32>() + e[5..9].iter().sum::<i32>() + 4) >> 3;
        let a = |i: usize| (e[i] + e[i + 1] + 1) >> 1;
        let b = |i: usize| (e[i] + 2 * e[i + 1] + e[i + 2] + 2) >> 2;
        let end = (e[1] + 3 * e[0] + 2) >> 2;
        for r in 0..4 {
            let start = (y + r) * self.stride + x;
            for c in 0..4 {
                let v = match mode {
                    0 => dc,
                    1 => e[3 - r] + e[5 + c] - e[4],
                    2 => b(4 + c),
                    3 => {
                        if r == 3 {
                            end
                        } else {
                            b(2 - r)
                        }
                    }
                    4 => {
                        if r + c == 6 {
                            (e[11] + 3 * e[12] + 2) >> 2
                        } else {
                            b(5 + c + r)
                        }
                    }
                    5 => b(c + 3 - r),
                    6 => match (r, c) {
                        (0, _) => a(4 + c),
                        (1, _) => b(3 + c),
                        (2, 0) => b(2),
                        (2, _) => a(3 + c),
                        (_, 0) => b(1),
                        _ => b(2 + c),
                    },
                    7 => match (r, c) {
                        (0, _) => a(5 + c),
                        (1, _) => b(5 + c),
                        (2, 3) => b(9),
                        (2, _) => a(6 + c),
                        (_, 3) => b(10),
                        _ => b(6 + c),
                    },
                    8 => {
                        let (i, j) = if c >= 2 && r > 0 {
                            (r - 1, c - 2)
                        } else {
                            (r, c)
                        };
                        if j == 0 {
                            a(3 - i)
                        } else if i == 0 {
                            b(2 + j)
                        } else {
                            b(3 - i)
                        }
                    }
                    _ => {
                        let (i, j) = if c >= 2 && r < 3 {
                            (r + 1, c - 2)
                        } else {
                            (r, c)
                        };
                        if i == 3 {
                            e[0]
                        } else if j == 0 {
                            a(2 - i)
                        } else if i == 2 {
                            end
                        } else {
                            b(1 - i)
                        }
                    }
                };
                self.data[start + c] = clip(v);
            }
        }
    }
}
