//! The power-of-two DCT family uses radix-two even/odd butterflies.
//! Rows are transformed first. Grouping columns avoids walking a large
//! power-of-two stride once per column.
use super::super::tables::{AFV, BH, BW, SCALE};
use std::f32::consts::SQRT_2;
use std::sync::LazyLock;

static SECANT: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        if i < 2 {
            return 0.;
        }
        let half = 1 << i.ilog2();
        let angle = ((2 * (i - half) + 1) as f64) * std::f64::consts::PI / (4 * half) as f64;
        (0.5 / angle.cos()) as f32
    })
});

#[inline]
fn four(a: &mut [f32]) {
    let u = a[0] + a[2];
    let v = a[0] - a[2];
    let p = a[1] * SQRT_2;
    let q = a[3] + a[1];
    let x = (p + q) * 0.5411961;
    let y = (p - q) * 1.306563;
    a[0] = u + x;
    a[1] = v + y;
    a[2] = v - y;
    a[3] = u - x;
}
fn inverse(a: &mut [f32], temp: &mut [f32], sec: &[f32; 256]) {
    let n = a.len();
    match n {
        0 | 1 => return,
        2 => {
            let (x, y) = (a[0], a[1]);
            a[0] = x + y;
            a[1] = x - y;
            return;
        }
        4 => return four(a),
        _ => {}
    }
    let h = n / 2;
    let (even, odd) = temp[..n].split_at_mut(h);
    even[0] = a[0];
    odd[0] = a[1] * SQRT_2;
    for i in 1..h {
        even[i] = a[2 * i];
        odd[i] = a[2 * i + 1] + a[2 * i - 1]
    }
    if h == 4 {
        four(even);
        four(odd)
    } else {
        inverse(even, a, sec);
        inverse(odd, a, sec);
    }
    for i in 0..h {
        let v = odd[i] * sec[h + i];
        a[i] = even[i] + v;
        a[n - 1 - i] = even[i] - v;
    }
}
fn forward(a: &mut [f32], temp: &mut [f32], sec: &[f32; 256]) {
    let n = a.len();
    if n < 2 {
        return;
    }
    if n == 2 {
        let (x, y) = (a[0], a[1]);
        a[0] = (x + y) * 0.5;
        a[1] = (x - y) * 0.5;
        return;
    }
    let h = n / 2;
    let (even, odd) = temp[..n].split_at_mut(h);
    for i in 0..h {
        let (x, y) = (a[i], a[n - 1 - i]);
        even[i] = (x + y) * 0.5;
        odd[i] = (x - y) * 0.5 * sec[h + i];
    }
    forward(even, a, sec);
    forward(odd, a, sec);
    odd[0] *= SQRT_2;
    for i in 0..h {
        a[2 * i] = even[i];
        a[2 * i + 1] = if i + 1 == h {
            odd[i]
        } else {
            odd[i] + odd[i + 1]
        }
    }
}

pub(super) struct Scratch {
    temp: [f32; 256],
    columns: Vec<f32>,
    low: Vec<f32>,
    sec: &'static [f32; 256],
}
impl Scratch {
    pub fn new() -> Self {
        Self {
            temp: [0.; 256],
            columns: vec![0.; 4096],
            low: vec![0.; 1024],
            sec: &SECANT,
        }
    }
    fn transform<const INV: bool>(&mut self, block: &mut [f32], stride: usize, w: usize, h: usize) {
        let mut live = 0;
        for y in 0..h {
            let row = &mut block[y * stride..][..w];
            if INV {
                if row[1..].iter().all(|&v| v == 0.) {
                    if row[0] == 0. {
                        continue;
                    }
                    row.fill(row[0]);
                } else {
                    inverse(row, &mut self.temp, self.sec)
                }
            } else {
                forward(row, &mut self.temp, self.sec)
            }
            live = y + 1;
        }
        if h <= 1 || live == 0 {
            return;
        }
        if INV && live == 1 {
            for y in 1..h {
                block.copy_within(..w, y * stride);
            }
            return;
        }
        for x0 in (0..w).step_by(16) {
            let cols = (w - x0).min(16);
            let tile = &mut self.columns[..h * cols];
            for y in 0..h {
                for x in 0..cols {
                    tile[x * h + y] = block[y * stride + x0 + x]
                }
            }
            for col in tile.chunks_exact_mut(h) {
                if INV {
                    inverse(col, &mut self.temp, self.sec)
                } else {
                    forward(col, &mut self.temp, self.sec)
                }
            }
            for y in 0..h {
                for x in 0..cols {
                    block[y * stride + x0 + x] = tile[x * h + y]
                }
            }
        }
    }
    pub fn restore(&mut self, kind: usize, out: &mut [f32], stride: usize, lf: &[f32]) {
        let (bw, bh) = (BW[kind], BH[kind]);
        if bw == 1 && bh == 1 {
            out[0] = lf[0]
        } else {
            let mut low = std::mem::take(&mut self.low);
            for y in 0..bh {
                let off = y * (stride / 8);
                low[y * bw..][..bw].copy_from_slice(&lf[off..off + bw]);
            }
            self.transform::<false>(&mut low, bw, bw, bh);
            for y in 0..bh {
                for x in 0..bw {
                    out[y * stride + x] =
                        low[y * bw + x] / (SCALE[32 * y / bh] * SCALE[32 * x / bw]);
                }
            }
            self.low = low;
        }
        if !matches!(kind,1..=3|12..=17) {
            self.transform::<true>(out, stride, 8 * bw, 8 * bh);
            return;
        }
        let mut b = [0.; 64];
        for y in 0..8 {
            b[y * 8..y * 8 + 8].copy_from_slice(&out[y * stride..y * stride + 8])
        }
        match kind {
            1 | 3 => {
                aux(&mut b, 2);
                for row in 0..2 {
                    for col in 0..2 {
                        let mut small = [0.; 16];
                        for y in 0..4 {
                            for x in 0..4 {
                                let i = if kind == 3 { x * 4 + y } else { y * 4 + x };
                                small[i] = b[(row + 2 * y) * 8 + col + 2 * x];
                            }
                        }
                        if kind == 3 {
                            self.transform::<true>(&mut small, 4, 4, 4)
                        } else {
                            let mean = small[0] - small[1..].iter().sum::<f32>() / 16.;
                            small[0] = small[5];
                            small[5] = 0.;
                            for v in &mut small {
                                *v += mean
                            }
                        }
                        for y in 0..4 {
                            let start = (4 * row + y) * stride + col * 4;
                            out[start..start + 4].copy_from_slice(&small[y * 4..y * 4 + 4]);
                        }
                    }
                }
            }
            2 => {
                for n in [2, 4, 8] {
                    aux(&mut b, n)
                }
                for y in 0..8 {
                    out[y * stride..y * stride + 8].copy_from_slice(&b[y * 8..y * 8 + 8])
                }
            }
            12 | 13 => {
                let d = b[0] - b[8];
                b[0] += b[8];
                b[8] = d;
                for half in 0..2 {
                    let mut small = [0.; 32];
                    for y in 0..4 {
                        small[y * 8..y * 8 + 8].copy_from_slice(&b[(2 * y + half) * 8..][..8])
                    }
                    self.transform::<true>(&mut small, 8, 8, 4);
                    for y in 0..4 {
                        for x in 0..8 {
                            let j = y + half * 4;
                            out[if kind == 13 {
                                x * stride + j
                            } else {
                                j * stride + x
                            }] = small[y * 8 + x];
                        }
                    }
                }
            }
            _ => self.afv(kind - 14, &b, out, stride),
        }
    }
    fn afv(&mut self, n: usize, b: &[f32; 64], out: &mut [f32], stride: usize) {
        let (fx, fy) = (n & 1, n >> 1);
        let mut coeffs = [0.; 16];
        let mut small = [0.; 16];
        let mut rect = [0.; 32];
        coeffs[0] = (b[0] + b[1] + b[8]) * 4.;
        small[0] = b[0] - b[1] + b[8];
        rect[0] = b[0] - b[8];
        for (i, v) in coeffs.iter_mut().enumerate().skip(1) {
            let (x, y) = (i % 4, i / 4);
            *v = b[16 * y + 2 * x];
            small[x * 4 + y] = b[16 * y + 2 * x + 1];
        }
        for i in 1..32 {
            rect[i] = b[(2 * (i / 8) + 1) * 8 + i % 8]
        }
        self.transform::<true>(&mut small, 4, 4, 4);
        self.transform::<true>(&mut rect, 8, 8, 4);
        for y in 0..4 {
            for x in 0..4 {
                let ax = if fx == 0 { x } else { 3 - x };
                let ay = if fy == 0 { y } else { 3 - y };
                let v = (0..16).map(|i| coeffs[i] * AFV[16 * i + ay * 4 + ax]).sum();
                out[(4 * fy + y) * stride + fx * 4 + x] = v;
                out[(4 * fy + y) * stride + (1 - fx) * 4 + x] = small[y * 4 + x];
            }
            let dst = (4 * (1 - fy) + y) * stride;
            out[dst..dst + 8].copy_from_slice(&rect[8 * y..8 * y + 8]);
        }
    }
}
fn aux(block: &mut [f32; 64], n: usize) {
    let src = *block;
    let half = n / 2;
    for y in 0..half {
        for x in 0..half {
            let i = y * 8 + x;
            let (a, b, c, d) = (src[i], src[i + half], src[i + half * 8], src[i + half * 9]);
            block[i * 2] = a + b + c + d;
            block[i * 2 + 1] = a + b - c - d;
            block[i * 2 + 8] = a - b + c - d;
            block[i * 2 + 9] = a - b - c + d;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inverse_matches_cosine_definition_and_roundtrips() {
        let mut temp = [0.; 256];
        for n in [2, 4, 8, 16, 32, 64, 128, 256] {
            let mut input: Vec<f32> = (0..n).map(|i| ((i * 19) % 21) as f32 / 50.).collect();
            let source = input.clone();
            inverse(&mut input, &mut temp, &SECANT);
            for (i, &v) in input.iter().enumerate() {
                let mut want = f64::from(source[0]);
                for (k, &coef) in source.iter().enumerate().skip(1) {
                    let a = (2 * i + 1) as f64 * k as f64 * std::f64::consts::PI / (2 * n) as f64;
                    want += f64::from(coef) * std::f64::consts::SQRT_2 * a.cos();
                }
                assert!((v as f64 - want).abs() < 0.0005, "{n} {i} {v} {want}");
            }
            forward(&mut input, &mut temp, &SECANT);
            for (got, expected) in input.iter().zip(source) {
                assert!((got - expected).abs() < 0.0001)
            }
        }
    }
}
