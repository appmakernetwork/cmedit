//! Byte stuffing, canonical Huffman code lengths, spectral selection and
//! successive approximation for sequential and progressive JPEG scans.
use super::{Result, ZZ, take};

pub(super) struct Bits<'a> {
    pub data: &'a [u8],
    pub recover: bool,
    reservoir: u64,
    left: u8,
}
impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            recover: false,
            reservoir: 0,
            left: 0,
        }
    }
    /// Start at a position returned by mark for the same slice.
    pub fn at(data: &'a [u8], mark: usize) -> Result<Self> {
        let mut bits = Self::new(data.get(mark / 8..).ok_or("Truncated JPEG")?);
        bits.get((mark % 8) as u8)?;
        Ok(bits)
    }
    /// The next unread bit, as eight times the offset of its byte in data
    /// plus the bits already read from that byte. Step back over whole
    /// buffered bytes, counting an escaped 0xff and its zero as one.
    pub fn mark(&self, data: &[u8]) -> usize {
        let mut at = data.len() - self.data.len();
        for _ in 0..self.left.div_ceil(8) {
            let escaped = at >= 2 && data[at - 2..at] == [255, 0];
            at = at.saturating_sub(1 + usize::from(escaped));
        }
        at * 8 + usize::from(self.left.wrapping_neg() % 8)
    }
    pub fn finish(self) -> Result<&'a [u8]> {
        if self.recover {
            // The coefficient walk may finish before the end of damaged
            // entropy data. Ignore only a bounded tail inside this scan.
            // Require a real marker, never resynchronise past another one.
            let mut tail = self.data;
            for _ in 0..=65536 {
                tail = match tail {
                    [255, 0xda | 0xd9, ..] => return Ok(tail),
                    [255, 0, rest @ ..] => rest,
                    [255, ..] | [] => break,
                    [_, rest @ ..] => rest,
                };
            }
            return Err("Missing JPEG scan boundary");
        }
        if self.left >= 8 {
            return Err("Extra JPEG scan data");
        }
        Ok(self.data)
    }
    pub fn restart(&mut self, index: usize) -> Result<()> {
        if self.left >= 8 {
            return Err("Extra data before JPEG restart");
        }
        self.left = 0;
        self.reservoir = 0;
        if take(&mut self.data, 1)?[0] != 255 {
            return Err("Missing JPEG restart");
        }
        while self.data.first() == Some(&255) {
            self.data = &self.data[1..]
        }
        if take(&mut self.data, 1)?[0] != 0xd0 + (index % 8) as u8 {
            return Err("Wrong JPEG restart marker");
        }
        Ok(())
    }
    // Unconsumed bits are at the high end, so a prefix or a sign is
    // always at the same position. Only credit whole bytes. Up to seven
    // low bits can overlap the next refill, which ORs in identical data.
    #[inline(always)]
    fn fill(&mut self) {
        debug_assert!(self.left < 16);
        self.refill();
    }
    #[inline(always)]
    fn refill(&mut self) {
        if let Some(chunk) = self.data.first_chunk::<8>() {
            let word = u64::from_be_bytes(*chunk);
            // Detect any 0xff byte by testing !word for a zero byte.
            if (!word).wrapping_sub(0x0101_0101_0101_0101) & word & 0x8080_8080_8080_8080 == 0 {
                let n = (64 - self.left) / 8;
                self.reservoir |= word >> self.left;
                self.left += n * 8;
                self.data = &self.data[n as usize..];
                return;
            }
        }
        self.stuffed();
    }
    // Leave unescaped markers, including restarts, for the scan reader.
    #[inline(never)]
    fn stuffed(&mut self) {
        while self.left <= 56 {
            let Some((&byte, rest)) = self.data.split_first() else {
                break;
            };
            self.data = if byte == 255 {
                let Some(tail) = rest.strip_prefix(&[0]) else {
                    break;
                };
                tail
            } else {
                rest
            };
            self.left += 8;
            self.reservoir |= (byte as u64) << (64 - self.left);
        }
        if self.recover && self.left < 16 && matches!(self.data, [255, 0xda | 0xd9, ..]) {
            // The unused low bits are zero. Never read through the
            // following marker, including when refilling a final block.
            self.left = 64;
        }
    }
    #[inline(always)]
    fn discard(&mut self, n: u8) {
        self.left -= n;
        self.reservoir <<= n;
    }
    #[inline]
    fn bit(&mut self) -> Result<u32> {
        self.get(1)
    }
    #[inline(always)]
    fn get(&mut self, n: u8) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        if self.left < n {
            self.fill();
            if self.left < n {
                return Err("Unexpected JPEG marker in scan");
            }
        }
        let bits = self.reservoir >> (64 - n);
        self.discard(n);
        Ok(bits as u32)
    }
}
#[inline]
fn extend(bits: u32, n: u8) -> i16 {
    if bits < (1 << (n - 1)) {
        (bits as i32 + 1 - (1 << n)) as i16
    } else {
        bits as i16
    }
}
const LOOK: u8 = 11;
#[derive(Clone, Copy)]
struct Code {
    symbol: u8,
    value: i16,
}

// One prefix table load supplies the signed value, zero run, magnitude
// length and bit count. Bits 0-3 hold the length consumed. Bit 4 marks an
// entry whose magnitude or code must still be read. Bits 5-8 hold the
// magnitude length and bits 9-15 the run. Block ends, end-of-band runs and
// incomplete entries add 64 to the run, so that one comparison against
// the block size finds them.
#[derive(Clone, Copy)]
struct Prefix(u32);
impl Default for Prefix {
    fn default() -> Self {
        Self(64 << 9 | 16)
    }
}
impl Prefix {
    fn complete(bits: u8, symbol: u8, value: i16) -> Self {
        let special = symbol & 15 == 0 && symbol != 0xf0;
        Self((u32::from(value as u16) << 16) | Self::fields(symbol, special) | u32::from(bits))
    }
    fn partial(bits: u8, symbol: u8) -> Self {
        Self(Self::fields(symbol, true) | 16 | u32::from(bits))
    }
    fn fields(symbol: u8, special: bool) -> u32 {
        (u32::from(special) << 15) | (u32::from(symbol >> 4) << 9) | (u32::from(symbol & 15) << 5)
    }
    #[inline(always)]
    fn bits(self) -> u8 {
        self.0 as u8 & 15
    }
    #[inline(always)]
    fn whole(self) -> bool {
        self.0 & 16 == 0
    }
    #[inline(always)]
    fn run(self) -> usize {
        (self.0 >> 9) as usize & 127
    }
    #[inline(always)]
    fn value(self) -> i16 {
        (self.0 >> 16) as i16
    }
    #[inline(always)]
    fn code(self) -> Code {
        Code {
            symbol: (self.0 >> 5) as u8,
            value: self.value(),
        }
    }
}
#[derive(Default)]
pub(super) struct Huff {
    start: [u32; 16],
    offset: [usize; 16],
    counts: [u8; 16],
    symbols: Vec<u8>,
    prefix: Option<Box<[Prefix; 1 << LOOK]>>,
}
impl Huff {
    pub fn single(&self) -> bool {
        self.symbols.len() == 1
    }
    pub fn zero_only(&self) -> bool {
        self.symbols == [0]
    }
    pub fn parse(data: &mut &[u8]) -> Result<Self> {
        let counts: [u8; 16] = take(data, 16)?.try_into().unwrap();
        let mut h = Self {
            counts,
            ..Default::default()
        };
        let (mut code, mut count) = (0, 0usize);
        for (i, &n) in counts.iter().enumerate() {
            h.start[i] = code;
            h.offset[i] = count;
            count += n as usize;
            code += n as u32;
            if code > (1 << (i + 1)) || count > 256 {
                return Err("Oversubscribed JPEG Huffman table");
            }
            code *= 2;
        }
        h.symbols = take(data, count)?.to_vec();
        if count != 0 {
            let mut prefix = Box::new([Prefix::default(); 1 << LOOK]);
            for (index, &n) in counts[..LOOK as usize].iter().enumerate() {
                let length = index + 1;
                let copies = 1 << (LOOK as usize - length);
                for j in 0..n as usize {
                    let start = (h.start[index] as usize + j) * copies;
                    let symbol = h.symbols[h.offset[index] + j];
                    let n = symbol & 15;
                    let entries = &mut prefix[start..start + copies];
                    // Both DC differences and AC coefficients use the low
                    // nibble as the magnitude length. Bake in the signed
                    // value whenever the whole item fits the lookahead.
                    if n != 0 && n + length as u8 <= LOOK {
                        let bits = length as u8 + n;
                        for (i, e) in entries.iter_mut().enumerate() {
                            *e = Prefix::complete(
                                bits,
                                symbol,
                                extend((i >> (LOOK - bits)) as u32, n),
                            );
                        }
                    } else if n == 0 {
                        entries.fill(Prefix::complete(length as u8, symbol, 0));
                    } else {
                        entries.fill(Prefix::partial(length as u8, symbol));
                    }
                }
            }
            h.prefix = Some(prefix);
        }
        Ok(h)
    }
    #[inline(always)]
    fn read(&self, b: &mut Bits) -> Result<Code> {
        if b.left < LOOK {
            b.fill();
        }
        if b.left >= LOOK
            && let Some(prefix) = &self.prefix
        {
            let e = prefix[(b.reservoir >> (64 - LOOK)) as usize];
            b.discard(e.bits());
            if e.whole() {
                return Ok(e.code());
            }
            if e.bits() != 0 {
                return Self::magnitude(b, e.code().symbol);
            }
        }
        self.long_code(b)
    }
    #[inline]
    fn magnitude(b: &mut Bits, symbol: u8) -> Result<Code> {
        let n = symbol & 15;
        if n > 11 {
            return Err("Oversize JPEG coefficient");
        }
        let value = if n == 0 { 0 } else { extend(b.get(n)?, n) };
        Ok(Code { symbol, value })
    }
    #[inline(never)]
    fn long_code(&self, b: &mut Bits) -> Result<Code> {
        // Near a marker a valid short code may have fewer than LOOK bits
        // available. Never account for bits beyond the end of a segment.
        if b.left < 16 {
            b.fill();
        }
        let start = if b.left >= LOOK { LOOK as usize } else { 0 };
        let top = (b.reservoir >> 48) as u32;
        for i in start..usize::from(b.left.min(16)) {
            let code = top >> (15 - i);
            let index = code.wrapping_sub(self.start[i]);
            if index < self.counts[i] as u32 {
                b.discard(i as u8 + 1);
                return Self::magnitude(b, self.symbols[self.offset[i] + index as usize]);
            }
        }
        if b.recover && b.left >= 16 && self.single() {
            // Match the reference canonical walk: an unmatched code
            // consumes sixteen bits and contributes no coefficient.
            b.discard(16);
            return Ok(Code {
                symbol: 0,
                value: 0,
            });
        }
        Err("Invalid JPEG Huffman code")
    }
}
/// Lengths only, for walking a scan without its coefficients. One load
/// covers every whole symbol whose code starts within the window. Bits
/// 0-4 hold the total length, bits 5-11 the coefficients passed and bit
/// 12 an end of block. A zero entry needs the checked reader.
const WINDOW: u8 = 12;
pub(super) struct Lengths(Box<[u16; 1 << WINDOW]>);
impl Lengths {
    pub fn new(ac: &Huff) -> Self {
        let mut table = Box::new([0; 1 << WINDOW]);
        let Some(prefix) = &ac.prefix else {
            return Self(table);
        };
        for (window, slot) in table.iter_mut().enumerate() {
            let (mut used, mut passed, mut end) = (0u8, 0, 0);
            while used < WINDOW && end == 0 {
                let rest = window << used & ((1 << WINDOW) - 1);
                let e = prefix[rest >> (WINDOW - LOOK)];
                let symbol = e.code().symbol;
                let n = symbol & 15;
                let code = if e.whole() { e.bits() - n } else { e.bits() };
                // The padding below a short window is not part of a code.
                if code == 0 || code > WINDOW - used || n > 11 {
                    break;
                }
                if n == 0 && symbol != 0xf0 {
                    if symbol != 0 {
                        break;
                    }
                    end = 1;
                } else {
                    passed += u16::from(symbol >> 4) + 1;
                    if passed > 63 {
                        break;
                    }
                }
                used += code + n;
                *slot = u16::from(used) | passed << 5 | end << 12;
            }
        }
        Self(table)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Band {
    pub first: usize,
    pub last: usize,
    pub high: u8,
    pub low: u8,
}

// Mark the coefficients that must consume a correction bit. Keep the
// mask local: no image-sized metadata is retained between scans.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline]
fn occupied(c: &[i16; 64]) -> u64 {
    use std::arch::x86_64::*;
    let mut mask = 0;
    for (i, samples) in c.as_chunks::<16>().0.iter().enumerate() {
        // SAFETY: SSE2 is enabled on this target. Each chunk holds
        // exactly two vectors, reinterpreted by value, with no padding.
        // Signed saturation preserves whether each coefficient is zero.
        let zeros = unsafe {
            let [a, b] = std::mem::transmute::<[i16; 16], [__m128i; 2]>(*samples);
            _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_packs_epi16(a, b), _mm_setzero_si128()))
        };
        mask |= (zeros as u64) << (i * 16);
    }
    !mask
}

#[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
#[inline]
fn occupied(c: &[i16; 64]) -> u64 {
    let mut mask = 0;
    for (i, &v) in c.iter().enumerate() {
        mask |= u64::from(v != 0) << i;
    }
    mask
}

#[inline(always)]
fn refine(b: &mut Bits, c: &mut i16, bit: i16) -> Result<()> {
    let sign = *c >> 15;
    let change = (bit ^ sign) - sign;
    let apply = ((b.bit()? as i16) & i16::from(*c & bit == 0)).wrapping_neg();
    *c = c
        .checked_add(change & apply)
        .ok_or("JPEG coefficient overflow")?;
    Ok(())
}
impl Band {
    pub const SEQUENTIAL: Self = Self {
        first: 0,
        last: 63,
        high: 0,
        low: 0,
    };
    #[inline]
    pub fn block(
        self,
        b: &mut Bits,
        c: &mut [i16; 64],
        pred: &mut i32,
        eob: &mut usize,
        dc: &Huff,
        ac: &Huff,
    ) -> Result<()> {
        let bit = 1i16 << self.low;
        if self.first == 0 {
            if self.high == 0 {
                Self::dc(b, pred, dc)?;
                c[0] = i16::try_from((*pred as i64) << self.low)
                    .map_err(|_| "Excessive JPEG DC value")?;
            } else if b.bit()? != 0 {
                c[0] |= bit
            }
            if self.last == 0 {
                return Ok(());
            }
        }
        if self.high == 0 {
            if *eob != 0 {
                *eob -= 1;
                return Ok(());
            }
            return if self.first == 0 {
                Self::sequential(b, c, eob, ac)
            } else {
                self.initial(b, c, eob, ac)
            };
        }
        self.refinement(b, c, eob, ac, bit)
    }

    /// The AC part of a sequential block. Keep the reservoir in locals and
    /// refill only when the lookahead runs short. Leave codes near a marker
    /// and all rare symbols to the checked reader.
    #[inline]
    fn sequential(b: &mut Bits, c: &mut [i16; 64], eob: &mut usize, ac: &Huff) -> Result<()> {
        let Some(table) = ac.prefix.as_deref() else {
            return Err("Missing JPEG AC table");
        };
        let mut k = 1;
        let mut left = b.left;
        let mut word = b.reservoir;
        loop {
            if left < LOOK {
                (b.reservoir, b.left) = (word, left);
                b.refill();
                (word, left) = (b.reservoir, b.left);
            }
            let e = table[(word >> (64 - LOOK)) as usize];
            let next = k + e.run();
            if next < 64 && e.bits() <= left {
                // A run of sixteen zeros stores another zero.
                c[ZZ[next] & 63] = e.value();
                word <<= e.bits();
                left -= e.bits();
                k = next + 1;
                continue;
            }
            if k > 63 {
                (b.reservoir, b.left) = (word, left);
                return Ok(());
            }
            // A code within the lookahead and its magnitude are at most
            // 22 bits.
            if left >= 2 * LOOK {
                let run = e.run() & 15;
                let n = (e.0 >> 5) as u8 & 15;
                if n != 0 && n < 12 && e.bits() != 0 {
                    // Only the magnitude bits lie beyond the prefix.
                    word <<= e.bits();
                    k += run;
                    if k > 63 {
                        return Err("JPEG AC run exceeds block");
                    }
                    c[ZZ[k] & 63] = extend((word >> (64 - n)) as u32, n);
                    word <<= n;
                    left -= e.bits() + n;
                    k += 1;
                    continue;
                }
                if e.whole() && run == 0 {
                    b.reservoir = word << e.bits();
                    b.left = left - e.bits();
                    return Ok(());
                }
            }
            (b.reservoir, b.left) = (word, left);
            let code = ac.read(b)?;
            (word, left) = (b.reservoir, b.left);
            let skip = code.symbol >> 4;
            if code.value == 0 && skip != 15 {
                *eob = (1usize << skip) - 1 + b.get(skip)? as usize;
                return Ok(());
            }
            k += skip as usize;
            if k > 63 {
                return Err("JPEG AC run exceeds block");
            }
            c[ZZ[k]] = code.value;
            k += 1;
        }
    }

    /// Walk over the AC part of a sequential block. This consumes the same
    /// bits and rejects the same codes as reading its coefficients.
    #[inline]
    pub fn pass(b: &mut Bits, eob: &mut usize, ac: &Huff, lengths: &Lengths) -> Result<()> {
        if *eob != 0 {
            *eob -= 1;
            return Ok(());
        }
        if ac.prefix.is_none() {
            return Err("Missing JPEG AC table");
        }
        let mut k = 1;
        loop {
            if b.left < WINDOW + 11 {
                b.refill();
            }
            let e = lengths.0[(b.reservoir >> (64 - WINDOW)) as usize];
            let next = k + usize::from(e >> 5 & 127);
            let n = e as u8 & 31;
            // Symbols after a completed block belong to the next one, so
            // an entry must stop short of coefficient 64.
            if next < 64 && n != 0 && n <= b.left {
                b.discard(n);
                if e >> 12 != 0 {
                    return Ok(());
                }
                k = next;
                continue;
            }
            let code = ac.read(b)?;
            let skip = code.symbol >> 4;
            if code.value == 0 && skip != 15 {
                *eob = (1usize << skip) - 1 + b.get(skip)? as usize;
                return Ok(());
            }
            k += skip as usize + 1;
            if k > 64 {
                return Err("JPEG AC run exceeds block");
            }
            if k == 64 {
                return Ok(());
            }
        }
    }

    /// The DC difference at the start of a sequential block.
    #[inline]
    pub fn dc(b: &mut Bits, pred: &mut i32, dc: &Huff) -> Result<()> {
        let e = dc.read(b)?;
        if e.symbol > 11 {
            return Err("Oversize JPEG coefficient");
        }
        *pred = pred.checked_add(e.value as i32).ok_or("JPEG DC overflow")?;
        Ok(())
    }

    /// The first scan of a progressive AC band. Those bands always have
    /// first > 0. Keep the blocks in scan order until every bit plane is
    /// decoded.
    #[inline]
    fn initial(self, b: &mut Bits, c: &mut [i16; 64], eob: &mut usize, ac: &Huff) -> Result<()> {
        if ac.prefix.is_none() {
            return Err("Missing JPEG AC table");
        }
        let mut k = self.first;
        loop {
            let code = ac.read(b)?;
            let skip = code.symbol >> 4;
            if code.value == 0 && skip != 15 {
                *eob = (1usize << skip) - 1 + b.get(skip)? as usize;
                return Ok(());
            }
            k += skip as usize;
            if k > self.last {
                return Err("JPEG AC run exceeds block");
            }
            c[k] = i16::try_from((code.value as i32) << self.low)
                .map_err(|_| "Excessive JPEG AC value")?;
            k += 1;
            if k > self.last {
                return Ok(());
            }
        }
    }
    fn refinement(
        self,
        b: &mut Bits,
        c: &mut [i16; 64],
        eob: &mut usize,
        ac: &Huff,
        bit: i16,
    ) -> Result<()> {
        let mut k = self.first;
        let mut nz = occupied(c) & (!0u64 << k) & (!0u64 >> (63 - self.last));
        while *eob == 0 && k <= self.last {
            let Code { symbol, value } = ac.read(b)?;
            let skip = symbol >> 4;
            if value == 0 && skip != 15 {
                *eob = (1usize << skip) + b.get(skip)? as usize;
                break;
            }
            if symbol & 15 > 1 {
                return Err("Bad JPEG refinement");
            }
            // A run counts only zeros. Each occupied position up to the
            // candidate consumes a bit and pushes that position one further.
            k += skip as usize;
            while nz != 0 && nz.trailing_zeros() as usize <= k {
                let i = nz.trailing_zeros() as usize;
                refine(b, &mut c[i], bit)?;
                nz &= nz - 1;
                k += 1;
            }
            if k > self.last {
                return Err("Invalid JPEG refinement run");
            }
            c[k] = value * bit;
            k += 1;
        }
        if *eob > 0 {
            *eob -= 1;
            while nz != 0 {
                let i = nz.trailing_zeros() as usize;
                refine(b, &mut c[i], bit)?;
                nz &= nz - 1;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progressive_mask_tracks_the_scan_order_and_extreme_values() {
        for index in 0..64 {
            for v in [i16::MIN, -256, -1, 1, 256, i16::MAX] {
                let mut c = [0; 64];
                c[index] = v;
                assert_eq!(occupied(&c), 1u64 << index);
            }
        }
        let mut c = [2; 64];
        c[0] = 0;
        c[63] = 0;
        assert_eq!(occupied(&c), u64::MAX >> 1 & !1);
    }

    #[test]
    fn refinement_skips_only_zeros_and_corrects_the_remaining_nonzeros() {
        // Code 0: skip one zero, insert a coefficient. Code 1: EOB.
        let mut table = [0; 18];
        table[0] = 2;
        table[16] = 0x11;
        let h = Huff::parse(&mut &table[..]).unwrap();
        let band = Band {
            first: 1,
            last: 5,
            high: 1,
            low: 0,
        };
        let mut c = [0i16; 64];
        c[..7].copy_from_slice(&[4, 2, 0, -4, 0, 6, 2]);
        let mut bits = Bits::new(&[0b01101100, 255, 217]);
        let mut eob = 0;
        band.refinement(&mut bits, &mut c, &mut eob, &h, 1).unwrap();
        assert_eq!(c[..7], [4, 3, 0, -4, 1, 7, 2]);
        assert_eq!(eob, 0);
        assert_eq!(bits.left, 2);
        // During an EOB run only the existing coefficients get bits.
        let mut bits = Bits::new(&[0b11110000, 255, 217]);
        eob = 2;
        c[..7].copy_from_slice(&[4, 2, 0, -4, 0, 6, 2]);
        band.refinement(&mut bits, &mut c, &mut eob, &h, 1).unwrap();
        assert_eq!(c[..7], [4, 3, 0, -5, 0, 7, 2]);
        assert_eq!((bits.left, eob), (5, 1));
        c[1] = i16::MIN;
        assert_eq!(
            band.refinement(&mut bits, &mut c, &mut eob, &h, 1),
            Err("JPEG coefficient overflow")
        );
    }

    #[test]
    fn refill_matches_bit_stream_across_stuffing_and_restart_boundaries() {
        let mut seed = 0x1f3ab73u32;
        for pos in 0..96 {
            let mut raw = [0u8; 111];
            let mut bytes = vec![];
            for (i, v) in raw.iter_mut().enumerate() {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = if i == pos || i == pos + 1 {
                    255
                } else {
                    (seed >> 24) as u8
                };
                bytes.push(*v);
                if *v == 255 {
                    bytes.push(0);
                }
            }
            bytes.extend([255, 255, 0xd0, 0b01011000, 255, 0xd9]);
            let mut bits = Bits::new(&bytes);
            let mut index = 0;
            let end = raw.len() * 8 - pos % 8;
            while index < end {
                let size = (1 + (pos + index * 11) % 15).min(end - index);
                let value = (index..index + size).fold(0u32, |a, i| {
                    (a << 1) | ((raw[i / 8] >> (7 - i % 8)) & 1) as u32
                });
                assert_eq!(bits.get(size as u8).unwrap(), value);
                index += size;
            }
            bits.restart(0).unwrap();
            assert_eq!(bits.get(8), Ok(0b01011000));
            assert!(bits.bit().is_err());
            assert_eq!(bits.finish().unwrap(), [255, 0xd9]);
        }
    }

    #[test]
    fn every_code_length_and_magnitude_decodes_exactly_at_markers() {
        for len in 1..=16 {
            for magnitude in 0..=11 {
                let mut table = [0u8; 17];
                table[len - 1] = 1;
                table[16] = magnitude as u8;
                let h = Huff::parse(&mut &table[..]).unwrap();
                for sign in [0u32, 1] {
                    let hi = if magnitude == 0 {
                        0
                    } else {
                        1 << (magnitude - 1)
                    };
                    let v = hi * sign;
                    let want = if sign == 0 {
                        1 - (1i32 << magnitude)
                    } else {
                        v as i32
                    };
                    for extra in [0, 8] {
                        let used = len + magnitude;
                        let size = used.div_ceil(8);
                        let mut bytes = (v << (size * 8 - used)).to_be_bytes()[4 - size..].to_vec();
                        bytes.resize(size + extra, 0);
                        bytes.extend([255, 0xd9]);
                        let mut bits = Bits::new(&bytes);
                        let code = h.read(&mut bits).unwrap();
                        assert_eq!(code.symbol, magnitude as u8);
                        assert_eq!(i32::from(code.value), want);
                        if extra == 0 {
                            assert_eq!(bits.finish().unwrap(), [255, 0xd9]);
                        } else {
                            assert!(bits.finish().is_err());
                        }
                    }
                }
            }
        }
    }
}
