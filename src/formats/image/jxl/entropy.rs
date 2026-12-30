//! JPEG XL context clustering, prefix codes, rANS and hybrid integers.
//! Code tables may be shared between groups. Symbol state and the LZ77
//! history belong only to the current section.
use super::super::prefix::{Prefix, distance};
use super::{Bits, Result, bits::nbits};

const BAD: &str = "Invalid JPEG XL entropy data";
const WINDOW: usize = 1 << 20;
#[derive(Clone, Copy)]
struct Hybrid {
    split: usize,
    msb: usize,
    lsb: usize,
}
impl Hybrid {
    fn read(b: &mut Bits<'_>, log: usize) -> Result<Self> {
        let split = b.get(nbits(log))?;
        if split > log {
            return Err(BAD);
        }
        let (msb, lsb) = if split == log {
            (0, 0)
        } else {
            let m = b.get(nbits(split))?;
            if m > split {
                return Err(BAD);
            }
            let l = b.get(nbits(split - m))?;
            if m + l > split {
                return Err(BAD);
            }
            (m, l)
        };
        Ok(Self { split, msb, lsb })
    }
    #[inline]
    fn value(self, b: &mut Bits<'_>, t: usize) -> Result<usize> {
        let threshold = 1 << self.split;
        if t < threshold {
            return Ok(t);
        }
        let both = self.msb + self.lsb;
        let n = self.split - both + ((t - threshold) >> both);
        if n + both > 31 {
            return Err("JPEG XL integer too large");
        }
        let hi = ((t >> self.lsb) & ((1 << self.msb) - 1)) | (1 << self.msb);
        let low = t & ((1 << self.lsb) - 1);
        Ok((((hi << n) | b.get(n)?) << self.lsb) | low)
    }
}
struct Lz {
    min: usize,
    base: usize,
    length: Hybrid,
}
pub(super) struct Code {
    clusters: Vec<u8>,
    config: Vec<Hybrid>,
    codes: Alphabet,
    lz: Option<Lz>,
}
enum Alphabet {
    Prefix(Vec<Prefix>),
    Ans { log: usize, buckets: Vec<Bucket> },
}
#[derive(Clone, Copy, Default)]
struct Bucket {
    sym: u8,
    cut: u16,
    freq: u16,
    alt: u16,
    offset: u16,
}

pub(super) fn cluster_map(b: &mut Bits<'_>, n: usize) -> Result<(Vec<u8>, usize)> {
    if n == 1 {
        return Ok((vec![0], 1));
    }
    let mut map = Vec::with_capacity(n);
    if b.flag()? {
        let size = b.get(2)?;
        for _ in 0..n {
            map.push(b.get(size)? as u8)
        }
    } else {
        let mtf = b.flag()?;
        // A map for a one-context code can itself have two contexts only
        // when LZ77 is present. Forbid LZ77 at that second level.
        let code = Code::parse(b, 1, n > 2)?;
        let mut reader = code.start(b, n)?;
        let mut order: [u8; 256] = std::array::from_fn(|i| i as u8);
        for _ in 0..n {
            let v = reader.sym(0, 0)?;
            if v >= 256 {
                return Err(BAD);
            }
            map.push(if mtf {
                let c = order[v];
                order[..=v].rotate_right(1);
                c
            } else {
                v as u8
            });
        }
        reader.finish()?;
    }
    let mut used = [false; 256];
    for &i in &map {
        used[i as usize] = true
    }
    let count = used.iter().take_while(|&&x| x).count();
    if used[count..].contains(&true) {
        return Err("Sparse JPEG XL context map");
    }
    Ok((map, count))
}

fn prefix(b: &mut Bits<'_>, alphabet: usize) -> Result<Prefix> {
    if alphabet == 1 {
        return Ok(Prefix::single(0));
    }
    let skip = b.get(2)?;
    let mut lens = vec![0u8; alphabet];
    if skip == 1 {
        let n = b.get(2)? + 1;
        let mut symbols = [0usize; 4];
        for symbol in &mut symbols[..n] {
            *symbol = b.get(nbits(alphabet - 1))?;
            if *symbol >= alphabet {
                return Err(BAD);
            }
        }
        let lengths = match n {
            1 => return Ok(Prefix::single(symbols[0])),
            2 => [1, 1, 0, 0],
            3 => [1, 2, 2, 0],
            _ if b.flag()? => [1, 2, 3, 3],
            _ => [2; 4],
        };
        for i in 0..n {
            if lens[symbols[i]] != 0 {
                return Err(BAD);
            }
            lens[symbols[i]] = lengths[i];
        }
    } else {
        let mut cl = [0; 18];
        let mut sum = 0;
        for &idx in &[1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15][skip..] {
            let n = match b.get(2)? {
                0 => 0,
                1 => 4,
                2 => 3,
                _ if !b.flag()? => 2,
                _ if b.flag()? => 5,
                _ => 1,
            };
            cl[idx] = n;
            if n != 0 {
                sum += 32 >> n;
                if sum >= 32 {
                    break;
                }
            }
        }
        let table = Prefix::build(&cl)?;
        let mut prev = 8;
        let mut prev_len = 8;
        let mut repeat = 0;
        let mut used = 0;
        let mut i = 0;
        while i < alphabet && used < 32768 {
            let sym = table.symbol(b)?;
            let (val, n) = if sym < 16 {
                if sym != 0 {
                    prev_len = sym;
                }
                (sym, 1)
            } else {
                let bits = if sym == 16 { 2 } else { 3 };
                let base = 3 + b.get(bits)?;
                let mut n = base;
                if prev == sym {
                    n += repeat * ((1 << bits) - 1) - (2 << bits);
                    repeat += n;
                } else {
                    repeat = n
                }
                (if sym == 16 { prev_len } else { 0 }, n)
            };
            if n > alphabet - i {
                return Err(BAD);
            }
            lens[i..i + n].fill(val as u8);
            if val != 0 {
                used += n * (32768 >> val);
            }
            i += n;
            prev = sym;
        }
        if used != 32768 {
            return Err(BAD);
        }
    }
    Prefix::build(&lens)
}

fn compact(b: &mut Bits<'_>) -> Result<usize> {
    if !b.flag()? {
        return Ok(0);
    }
    let n = b.get(3)?;
    Ok((1 << n) + b.get(n)?)
}
fn log_count(b: &mut Bits<'_>) -> Result<usize> {
    Ok(match b.get(3)? {
        0 => 10,
        1 => {
            for x in [4, 0, 11, 13] {
                if b.flag()? {
                    return Ok(x);
                }
            }
            12
        }
        2 => 7,
        3 => {
            if b.flag()? {
                1
            } else {
                3
            }
        }
        4 => 6,
        5 => 8,
        6 => 9,
        _ => {
            if b.flag()? {
                2
            } else {
                5
            }
        }
    })
}
fn distribution(b: &mut Bits<'_>, size: usize) -> Result<Vec<usize>> {
    let mut counts = vec![0; size];
    if b.flag()? {
        let two = b.flag()?;
        let a = compact(b)?;
        if a >= size {
            return Err(BAD);
        }
        if two {
            let v = compact(b)?;
            if v == a || v >= size {
                return Err(BAD);
            }
            counts[a] = b.get(12)?;
            counts[v] = 4096 - counts[a];
        } else {
            counts[a] = 4096
        }
    } else if b.flag()? {
        let n = 1 + compact(b)?;
        if n > size {
            return Err(BAD);
        }
        for (i, v) in counts[..n].iter_mut().enumerate() {
            *v = 4096 / n + usize::from(i < 4096 % n)
        }
    } else {
        let mut len = 0;
        while len < 3 && b.flag()? {
            len += 1;
        }
        let shift = b.get(len)? + (1 << len) - 1;
        let n = compact(b)? + 3;
        if shift > 13 || n > size {
            return Err(BAD);
        }
        let mut logs = Vec::with_capacity(n);
        let mut omit = None;
        while logs.len() < n {
            let value = log_count(b)?;
            if value == 13 {
                let k = compact(b)? + 4;
                if k > n - logs.len() {
                    return Err(BAD);
                }
                logs.resize(logs.len() + k, 13);
            } else {
                if omit.is_none_or(|idx| logs[idx] < value) {
                    omit = Some(logs.len());
                }
                logs.push(value)
            }
        }
        let omit = omit.ok_or(BAD)?;
        if logs.get(omit + 1) == Some(&13) {
            return Err(BAD);
        }
        let mut remaining = 4096usize;
        let mut prev = 0;
        for (i, &log) in logs.iter().enumerate() {
            prev = if i == omit || log == 0 {
                0
            } else if log == 13 {
                prev
            } else {
                let zeros = log - 1;
                let bits = zeros.min(shift.saturating_sub((12 - zeros) / 2));
                (1 << zeros) + (b.get(bits)? << (zeros - bits))
            };
            counts[i] = prev;
            remaining = remaining.checked_sub(prev).ok_or(BAD)?;
        }
        if remaining == 0 {
            return Err(BAD);
        }
        counts[omit] = remaining;
    }
    Ok(counts)
}

// Split the 4096 possible low states into equal buckets. Underfilled
// symbols borrow the last portion of an overfilled symbol's range.
fn histogram(b: &mut Bits<'_>, log: usize) -> Result<Vec<Bucket>> {
    let size = 1 << log;
    let width = 4096 / size;
    let dist = distribution(b, size)?;
    let mut entries = vec![Bucket::default(); size];
    if let Some(sym) = dist.iter().position(|&d| d == 4096) {
        for (i, e) in entries.iter_mut().enumerate() {
            *e = Bucket {
                sym: sym as u8,
                cut: 0,
                freq: 0,
                alt: 4096,
                offset: (i * width) as u16,
            };
        }
        return Ok(entries);
    }
    let mut under = Vec::new();
    let mut over = Vec::new();
    let mut cut = dist.clone();
    for (i, &v) in dist.iter().enumerate() {
        entries[i].freq = v as u16;
        entries[i].cut = width as u16;
        if v < width {
            under.push(i)
        } else if v > width {
            over.push(i)
        }
    }
    while let Some(u) = under.pop() {
        let o = over.pop().ok_or(BAD)?;
        cut[o] -= width - cut[u];
        entries[u].cut = cut[u] as u16;
        entries[u].sym = o as u8;
        entries[u].alt = dist[o] as u16;
        entries[u].offset = cut[o] as u16;
        if cut[o] < width {
            under.push(o)
        } else if cut[o] > width {
            over.push(o)
        }
    }
    Ok(entries)
}
impl Code {
    // A private ANS table has at most 256 x 256 buckets. A single
    // prefix table may contain 65,536 symbols, so admit only a few.
    pub(super) fn small_tables(&self) -> bool {
        match &self.codes {
            Alphabet::Ans { .. } => true,
            Alphabet::Prefix(codes) => codes.len() <= 4,
        }
    }
    pub fn read(b: &mut Bits<'_>, count: usize) -> Result<Self> {
        Self::parse(b, count, true)
    }
    fn parse(b: &mut Bits<'_>, count: usize, allow: bool) -> Result<Self> {
        if count == 0 || count > 1 << 22 {
            return Err("JPEG XL context count exceeds limit");
        }
        let lz = if b.flag()? {
            if !allow {
                return Err("Recursive JPEG XL cluster map");
            }
            Some(Lz {
                min: b.num([(224, 0), (512, 0), (4096, 0), (8, 15)])?,
                base: b.num([(3, 0), (4, 0), (5, 2), (9, 8)])?,
                length: Hybrid::read(b, 8)?,
            })
        } else {
            None
        };
        let (clusters, n) = cluster_map(b, count + usize::from(lz.is_some()))?;
        let use_prefix = b.flag()?;
        let log = if use_prefix { 15 } else { 5 + b.get(2)? };
        let config = (0..n)
            .map(|_| Hybrid::read(b, log))
            .collect::<Result<Vec<_>>>()?;
        let codes = if use_prefix {
            let mut sizes = vec![1; n];
            let mut remaining = 1usize << 20;
            for size in &mut sizes {
                if b.flag()? {
                    let k = b.get(4)?;
                    *size = 1 + (1 << k) + b.get(k)?;
                    remaining = remaining
                        .checked_sub(*size)
                        .ok_or("JPEG XL prefix table limit")?;
                }
            }
            Alphabet::Prefix(
                sizes
                    .into_iter()
                    .map(|s| prefix(b, s))
                    .collect::<Result<_>>()?,
            )
        } else {
            let mut buckets = Vec::with_capacity(n << log);
            for _ in 0..n {
                buckets.extend(histogram(b, log)?)
            }
            Alphabet::Ans { log, buckets }
        };
        Ok(Self {
            clusters,
            config,
            codes,
            lz,
        })
    }
    pub fn start<'c, 's, 'b>(
        &'c self,
        b: &'s mut Bits<'b>,
        hint: usize,
    ) -> Result<Symbols<'c, 's, 'b>> {
        let state = if matches!(self.codes, Alphabet::Ans { .. }) {
            b.get(32)?
        } else {
            0
        };
        let size = if self.lz.is_some() {
            hint.clamp(16, WINDOW).next_power_of_two()
        } else {
            0
        };
        Ok(Symbols {
            code: self,
            b,
            state,
            history: vec![0; size],
            pos: 0,
            back: 0,
            left: 0,
        })
    }
    pub fn cluster(&self, context: usize) -> Result<usize> {
        self.clusters
            .get(context)
            .copied()
            .map(usize::from)
            .ok_or("JPEG XL bad context")
    }
}

pub(super) struct Symbols<'c, 's, 'b> {
    code: &'c Code,
    pub b: &'s mut Bits<'b>,
    state: usize,
    history: Vec<u32>,
    pos: usize,
    back: usize,
    left: usize,
}
impl Symbols<'_, '_, '_> {
    #[inline]
    fn token(&mut self, cl: usize) -> Result<usize> {
        match &self.code.codes {
            Alphabet::Prefix(codes) => codes[cl].symbol(self.b),
            Alphabet::Ans { log, buckets } => {
                let bits = 12 - log;
                let lo = self.state & 4095;
                let i = lo >> bits;
                let j = lo & ((1 << bits) - 1);
                let row = buckets[(cl << log) + i];
                let (v, freq, off) = if j < row.cut as usize {
                    (i, row.freq, j)
                } else {
                    (
                        row.sym as usize,
                        row.alt,
                        row.offset as usize + j - row.cut as usize,
                    )
                };
                let s = (self.state >> 12) * freq as usize + off;
                self.state = if s < 65536 {
                    (s << 16) | self.b.get(16)?
                } else {
                    s
                };
                Ok(v)
            }
        }
    }
    #[inline]
    pub fn sym(&mut self, ctx: usize, dm: usize) -> Result<usize> {
        let cl = self.code.cluster(ctx)?;
        self.by_cluster(cl, dm)
    }
    #[inline]
    pub fn by_cluster(&mut self, cl: usize, dm: usize) -> Result<usize> {
        if self.code.lz.is_none() {
            let token = self.token(cl)?;
            self.code.config[cl].value(self.b, token)
        } else {
            self.lz(cl, dm)
        }
    }
    fn lz(&mut self, cl: usize, dm: usize) -> Result<usize> {
        let lz = self.code.lz.as_ref().ok_or(BAD)?;
        let mask = self.history.len() - 1;
        let mut value = None;
        if self.left == 0 {
            let token = self.token(cl)?;
            if token < lz.min {
                value = Some(self.code.config[cl].value(self.b, token)?)
            } else {
                if self.pos == 0 {
                    return Err("JPEG XL empty LZ77 history");
                }
                self.left = lz.base + lz.length.value(self.b, token - lz.min)?;
                let dc = *self.code.clusters.last().ok_or(BAD)? as usize;
                let ds = self.token(dc)?;
                let d = self.code.config[dc].value(self.b, ds)?;
                let dist = if dm == 0 { d + 1 } else { distance(dm, d + 1) };
                self.back = dist.min(self.pos).min(WINDOW);
                if self.back > self.history.len() {
                    return Err("JPEG XL distance exceeds history");
                }
            }
        }
        let x = value.unwrap_or_else(|| {
            self.left -= 1;
            self.history[(self.pos - self.back) & mask] as usize
        });
        self.history[self.pos & mask] = x as u32;
        self.pos += 1;
        Ok(x)
    }
    pub fn finish(self) -> Result<()> {
        if matches!(self.code.codes, Alphabet::Ans { .. }) && self.state != 0x130000 {
            return Err("JPEG XL corrupt ANS final state");
        }
        Ok(())
    }
    /// Decode the Lehmer sequence using a Fenwick tree of unclaimed entries.
    pub fn permutation(&mut self, size: usize, skip: usize) -> Result<Vec<usize>> {
        let n = size.checked_sub(skip).ok_or(BAD)?;
        if size > 1 << 20 {
            return Err("JPEG XL permutation exceeds limit");
        }
        let end = self.sym(nbits(size).min(7), 0)?;
        if end > n {
            return Err("Invalid JPEG XL permutation length");
        }
        let mut out: Vec<usize> = (0..skip).collect();
        let mut sums: Vec<_> = (0..=n).map(usize::isolate_lowest_one).collect();
        let mut used = vec![false; n];
        let mut prev = 0;
        for i in 0..end {
            prev = self.sym(nbits(prev).min(7), 0)?;
            if prev >= n - i {
                return Err("Invalid JPEG XL permutation index");
            }
            let (mut j, mut k) = (0, prev);
            for shift in (0..nbits(n)).rev() {
                let next = j + (1 << shift);
                if next <= n && sums[next] <= k {
                    j = next;
                    k -= sums[next]
                }
            }
            used[j] = true;
            out.push(skip + j);
            j += 1;
            while j <= n {
                sums[j] -= 1;
                j += j.isolate_lowest_one()
            }
        }
        out.extend((0..n).filter(|&i| !used[i]).map(|i| i + skip));
        Ok(out)
    }
}
