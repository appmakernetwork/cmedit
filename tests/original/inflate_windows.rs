//! Spec.hs 1293–1508. Recreate the fixed and stored streams bit for bit.
//! The Rust decoder runs to completion and pushes to a consumer. Exercise
//! its delivery boundaries, including the buffer retained on early failure.
use super::super::{CANCEL_INTERVAL, Window, inflate_blocks};
use super::{Bits, Checks, Result, Segments, random};

fn lits(n: usize, mut seed: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            let v = (seed >> 7) as u8;
            seed = (seed * 1103515245 + 12345) & 0x7fff_ffff;
            v
        })
        .collect()
}
fn fixed(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut n = 0;
    let mut put = |width: usize, v: u16| {
        for j in (0..width).rev() {
            if n == 0 {
                out.push(0u8);
            }
            *out.last_mut().unwrap() |= (((v >> j) & 1) as u8) << n;
            n = (n + 1) % 8
        }
    };
    for (i, block) in blocks.iter().enumerate() {
        put(1, u16::from(i + 1 == blocks.len()));
        put(2, 2); // BTYPE 01, least significant bit first
        for &c in block {
            if c < 144 {
                put(8, 0x30 + c as u16)
            } else {
                put(9, 0x190 + c as u16 - 144)
            }
        }
        put(7, 0);
    }
    out
}
fn stored() -> Vec<u8> {
    let mut out = vec![];
    for i in 0..3 {
        out.push(u8::from(i == 2));
        out.extend(30000u16.to_le_bytes());
        out.extend((!30000u16).to_le_bytes());
        out.extend(lits(30000, 50 + i));
    }
    out
}
fn steps(mut seed: u64, count: usize) -> Vec<usize> {
    (0..count)
        .map(|_| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let n = ((seed >> 33) & 15) as usize;
            match n {
                0..=4 => n,
                5..=8 => 13 + n * 7,
                9..=12 => 270 + n * 11,
                _ => 1024 + n * 257,
            }
        })
        .collect()
}
fn windows<'a>(slices: &'a [&'a [u8]], w: usize) -> Bits<'a> {
    let parts = if w == 0 {
        Segments::Slices(slices)
    } else {
        // A boundary may split any of the original segments, even a
        // symbol, a stored block length or the two-byte zlib prefix.
        let (mut rest, mut pos) = (&[][..], 0);
        let mut iter = slices.iter().copied();
        Segments::Stream(Box::new(move |buf| {
            if rest.is_empty() {
                let Some(part) = iter.next() else {
                    return Ok(false);
                };
                rest = part;
            }
            let (block, tail) = rest.split_at(rest.len().min(w - pos));
            pos = (pos + block.len()) % w;
            rest = tail;
            buf.clear();
            buf.extend_from_slice(block);
            Ok(true)
        }))
    };
    Bits {
        parts,
        ..Bits::new(&[])
    }
}

enum Mode<'a> {
    Flat,
    Rolling,
    Stepped(&'a [usize]),
}
struct Case<'a> {
    parts: Vec<&'a [u8]>,
    start: usize,
    base: usize,
    size: usize,
}
type Outcome = (Result<()>, Vec<u8>);
impl<'a> Case<'a> {
    fn new(parts: Vec<&'a [u8]>, start: usize, base: usize, size: usize) -> Self {
        Self {
            parts,
            start,
            base,
            size,
        }
    }
    fn run(&self, mut bits: Bits<'_>, mode: Mode<'_>) -> Outcome {
        for _ in 0..self.start {
            bits.get(8).unwrap();
        }
        let mut dest = vec![0xa5; self.base + self.size + 16];
        let mut pos = self.base;
        let mut emit = |part: &[u8]| {
            dest[pos..pos + part.len()].copy_from_slice(part);
            pos += part.len();
            Ok(())
        };
        // A checkpoint returns control at a complete symbol or block.
        // Empty requests leave the position alone. After the final
        // request, drain to the end marker even at an exact size limit.
        let mut plan = match mode {
            Mode::Stepped(ds) => ds,
            _ => &[],
        };
        let mut target = 0;
        let mut step = |produced: usize| {
            assert!(produced >= target && produced <= self.size);
            while let Some((&d, tail)) = plan.split_first() {
                plan = tail;
                if d > 0 {
                    target = (produced + d).min(self.size);
                    if target > produced {
                        return target;
                    }
                }
            }
            usize::MAX
        };
        let mut window = Window {
            remaining: self.size,
            threshold: CANCEL_INTERVAL,
            emit: None,
            stop: &|| false,
            step: None,
        };
        match mode {
            Mode::Flat => (),
            Mode::Rolling => {
                window.emit = Some(&mut emit);
                window.threshold = 32768 + 4096;
            }
            Mode::Stepped(_) => {
                window.threshold = step(0);
                window.step = Some(&mut step);
            }
        }
        let mut tail = vec![];
        let end = inflate_blocks::<true, false>(&mut bits, &mut tail, window);
        emit(&tail).unwrap();
        assert!(pos <= self.base + self.size);
        (end, dest)
    }
    fn flat(&self) -> Outcome {
        self.run(Bits::new(&self.parts.concat()), Mode::Flat)
    }
}
// The public decoder discards partial bytes on error. Spec.hs compares
// those bytes too, including untouched space in and around the output.
pub(super) fn same_output(parts: Vec<&[u8]>, start: usize, base: usize, size: usize) -> bool {
    let c = Case::new(parts, start, base, size);
    c.run(windows(&c.parts, 0), Mode::Flat) == c.flat()
}

fn corrupt(stream: &[u8]) -> Vec<u8> {
    let mut b = stream.to_vec();
    b[stream.len() / 2] ^= 0x55;
    b
}
pub(super) fn run(t: &mut Checks, small: &[(&[u8], usize)]) {
    let mut bad_windows = Vec::new();
    let mut bad_steps = Vec::new();
    for (i, &(b, n)) in small.iter().enumerate() {
        let prefixed = [&[0x78, 0x9c][..], b].concat();
        let flipped = corrupt(b);
        let variants = [
            Case::new(vec![b], 0, 0, n),
            Case::new(b.chunks(1).collect(), 0, 17, n),
            Case::new(random(42, &prefixed), 2, 31, n),
            Case::new(random(99, b), 0, 7, n + 33),
            Case::new(random(123, b), 0, 5, (n / 2).max(1)),
            Case::new(random(555, &b[..b.len() / 2]), 0, 9, n),
            Case::new(vec![], 0, 3, n),
            Case::new(random(777, &flipped), 0, 3, n),
        ];
        let plans = [
            [vec![0], vec![1; 64.min(n + 4)]].concat(),
            vec![274; n / 274 + 4],
            steps(314159, 48),
            vec![n + 100],
        ];
        for (j, c) in variants.into_iter().enumerate() {
            let expected = c.flat();
            for w in [0, 4096] {
                for (k, plan) in plans.iter().enumerate() {
                    if c.run(windows(&c.parts, w), Mode::Stepped(plan)) != expected {
                        bad_steps.push((i, j, w, k));
                    }
                }
            }
        }
    }
    let raw = lits(60000, 7);
    let one = fixed(std::slice::from_ref(&raw));
    let many = fixed(
        &(0..4)
            .map(|i| lits(9000 + 4000 * i, i as u64))
            .collect::<Vec<_>>(),
    );
    let stored = stored();
    for (i, (b, n)) in [(&one, 60000), (&many, 60000), (&stored, 90000)]
        .into_iter()
        .enumerate()
    {
        let flipped = corrupt(b);
        let variants = [
            Case::new(b.chunks(1000).collect(), 0, 5, n),
            Case::new(random(5, b), 0, 5, n),
            Case::new(b.chunks(777).collect(), 0, 5, n / 3),
            Case::new(b[..b.len() * 2 / 3].chunks(999).collect(), 0, 5, n),
            Case::new(flipped.chunks(1500).collect(), 0, 5, n),
            Case::new(vec![b], 0, 5, n),
        ];
        let steps4k = [vec![0], vec![4096; n / 4096 + 4]].concat();
        let plans = [
            (4096, vec![137; n / 137 + 4]),
            (5000, steps(271828, 96)),
            (4096, steps4k.clone()),
            (4096, steps(271828, 96)),
            (5000, steps4k),
        ];
        for (j, c) in variants.into_iter().enumerate() {
            let expected = c.flat();
            for w in [4096, 5000, 12345] {
                if c.run(windows(&c.parts, w), Mode::Rolling) != expected {
                    bad_windows.push((i, j, w));
                }
            }
            if let Some((w, plan)) = plans.get(j)
                && c.run(windows(&c.parts, *w), Mode::Stepped(plan)) != expected
            {
                bad_steps.push((small.len() + i, j, *w, j));
            }
        }
    }
    t.eq(482, bad_windows, vec![]);
    t.eq(483, bad_steps, vec![]);
    let c = Case::new(one.chunks(3000).collect(), 0, 0, 60000);
    let (result, out) = c.run(windows(&c.parts, 4096), Mode::Rolling);
    t.eq(484, (result, out[..60000] == raw), (Ok(()), true));
}
