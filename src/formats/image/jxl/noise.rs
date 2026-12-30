//! Synthetic grain. Each group has eight independent xorshift128+ lanes.
//! Start the three fields one group apart and retain only five scanlines
//! of samples and their horizontal sums.
use super::{Bits, Frame, Result, Stop, Surface, check, filter::mirror};

#[derive(Clone, Copy)]
struct Random([(u64, u64); 8]);
impl Random {
    fn new(t: u64, origin: u64) -> Self {
        fn mix(mut x: u64) -> u64 {
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
            x ^ (x >> 31)
        }
        const STEP: u64 = 0x9e3779b97f4a7c15;
        let (mut a, mut b) = (t.wrapping_add(STEP), origin.wrapping_add(STEP));
        Self(std::array::from_fn(|_| {
            a = mix(a);
            b = mix(b);
            (a, b)
        }))
    }
    #[inline]
    fn batch(&mut self) -> [u64; 8] {
        std::array::from_fn(|i| {
            let (a, b) = self.0[i];
            let t = a ^ (a << 23);
            self.0[i] = (b, t ^ b ^ (t >> 18) ^ (b >> 5));
            a.wrapping_add(b)
        })
    }
    fn skip(mut self, n: usize) -> Self {
        for _ in 0..n {
            self.batch();
        }
        self
    }
    fn fill(&mut self, line: &mut [f32]) {
        for group in line.chunks_mut(16) {
            let random = self.batch();
            for (i, x) in group.iter_mut().enumerate() {
                let v = (random[i / 2] >> ((i & 1) * 32)) as u32;
                *x = f32::from_bits(0x3f800000 | (v >> 9));
            }
        }
    }
}

fn horizontal(line: &[f32], dest: &mut [f32]) {
    let w = line.len();
    for x in (0..w.min(2)).chain(w.saturating_sub(2).max(2)..w) {
        let at = |j: isize| line[mirror(x as isize + j, w)];
        dest[x] = at(-2) + at(-1) + at(0) + at(1) + at(2);
    }
    if w >= 5 {
        for (sum, p) in dest[2..].iter_mut().zip(line.array_windows::<5>()) {
            *sum = p[0] + p[1] + p[2] + p[3] + p[4];
        }
    }
}

pub(super) struct Noise([f32; 9]);
impl Noise {
    pub fn read(b: &mut Bits<'_>) -> Result<Self> {
        let mut curve = [0.; 9];
        for v in &mut curve[..8] {
            *v = b.get(10)? as f32 / 1024.
        }
        curve[8] = curve[7];
        Ok(Self(curve))
    }
    fn strength(&self, n: f32) -> f32 {
        let t = (n * 3.).max(0.);
        let i = usize::from((t as u8).min(7));
        (self.0[i + 1] - self.0[i]) * (t - i as f32) + self.0[i]
    }
    pub fn apply(
        &self,
        f: &Frame,
        img: &mut Surface,
        seed: u64,
        corr: [f32; 2],
        stop: Stop<'_>,
    ) -> Result<()> {
        let [px, py, pb] = img.colour.as_mut_slice() else {
            return Ok(());
        };
        let (w, h) = (f.w, f.h);
        let stride = img.stride;
        let rows = img.h.min(h);
        let band = if w * h >= 256 * 1024 && w <= 8192 {
            rows.div_ceil(4).next_multiple_of(f.group)
        } else {
            rows
        };
        let len = stride * rows;
        let part = band * stride;
        let jobs = px[..len]
            .chunks_mut(part)
            .zip(py[..len].chunks_mut(part))
            .zip(pb[..len].chunks_mut(part))
            .enumerate();
        super::parallel::run(jobs, band < rows, |(k, ((px, py), pb))| {
            let start = k * band;
            let end = start + px.len() / stride;
            // Regenerate the two neighbouring rows at each band edge from
            // their own group's seed, never from a neighbouring worker.
            let first_row = start.saturating_sub(2);
            let mut fields: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.; w * 5]);
            let mut sums: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.; w * 5]);
            let mut states = Vec::new();
            for row in first_row..end + 2 {
                check(stop)?;
                if row < h {
                    if row == first_row || row % f.group == 0 {
                        let top = row - row % f.group;
                        states.clear();
                        for x in (0..w).step_by(f.group) {
                            check(stop)?;
                            let batches = (w - x).min(f.group).div_ceil(16);
                            let n = batches * (h - top).min(f.group);
                            let first = Random::new(seed, ((x as u64) << 32) + top as u64)
                                .skip((row - top) * batches);
                            let second = first.skip(n);
                            states.push([first, second, second.skip(n)]);
                        }
                    }
                    let off = row % 5 * w;
                    for k in 0..3 {
                        let line = &mut fields[k][off..off + w];
                        for (state, part) in states.iter_mut().zip(line.chunks_mut(f.group)) {
                            state[k].fill(part);
                        }
                        horizontal(line, &mut sums[k][off..off + w]);
                    }
                }
                if row < start + 2 {
                    continue;
                }
                let y = row - 2;
                let [t, u, v, l, m] = [-2, -1, 0, 1, 2].map(|j| mirror(y as isize + j, h) % 5 * w);
                // Only the horizontal sums are needed by future rows.
                // Replace this row of random samples with its filtered field.
                for (field, sum) in fields.iter_mut().zip(&sums) {
                    let row = &mut field[v..v + w];
                    let a = &sum[t..t + w];
                    let b = &sum[u..u + w];
                    let c = &sum[v..v + w];
                    let d = &sum[l..l + w];
                    let e = &sum[m..m + w];
                    for x in 0..w {
                        row[x] = 0.16 * (a[x] + b[x] + c[x] + d[x] + e[x]) - row[x] * 4.;
                    }
                }
                let [a, b, c] = fields.each_ref().map(|p| &p[v..v + w]);
                for x in 0..img.w.min(w) {
                    let (a, b, c) = (a[x], b[x], c[x]);
                    let i = (y - start) * stride + x;
                    let sx = self.strength(px[i] + py[i]);
                    let sy = self.strength(py[i] - px[i]);
                    let nx = 0.22 * sx * (0.0078125 * a + 0.9921875 * c);
                    let ny = 0.22 * sy * (0.0078125 * b + 0.9921875 * c);
                    px[i] = px[i] + corr[0] * (nx + ny) + nx - ny;
                    py[i] = py[i] + nx + ny;
                    pb[i] += corr[1] * (nx + ny);
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn five_sample_sums_mirror_even_on_rows_shorter_than_the_kernel() {
        for width in 1..=33 {
            let line: Vec<_> = (0..width).map(|x| x as f32 / 13.).collect();
            let mut sums = vec![0.; width];
            horizontal(&line, &mut sums);
            for (x, &sum) in sums.iter().enumerate() {
                let expected = (-2..=2)
                    .map(|dx| line[mirror(x as isize + dx, width)])
                    .sum::<f32>();
                assert_eq!(sum.to_bits(), expected.to_bits());
            }
        }
    }
}
