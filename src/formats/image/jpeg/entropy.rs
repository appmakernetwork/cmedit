//! Byte stuffing, canonical Huffman code lengths, spectral selection and
//! successive approximation for sequential and progressive JPEG scans.
use super::{Result, ZZ, take};

pub(super) struct Bits<'a> {
    pub data: &'a [u8],
    reservoir: u64,
    left: u8,
}
impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            reservoir: 0,
            left: 0,
        }
    }
    pub fn finish(self) -> Result<&'a [u8]> {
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
const LOOK: u8 = 10;
#[derive(Clone, Copy, Default)]
struct Code {
    bits: u8,
    symbol: u8,
    value: i16,
}
#[derive(Default)]
pub(super) struct Huff {
    start: [u32; 16],
    offset: [usize; 16],
    counts: [u8; 16],
    symbols: Vec<u8>,
    prefix: Option<Box<[Code; 1 << LOOK]>>,
}
impl Huff {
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
            let mut prefix = Box::new([Code::default(); 1 << LOOK]);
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
                            *e = Code {
                                bits,
                                symbol,
                                value: extend((i >> (LOOK - bits)) as u32, n),
                            };
                        }
                    } else {
                        entries.fill(Code {
                            bits: length as u8,
                            symbol,
                            value: if n == 0 { 0 } else { i16::MIN },
                        });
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
            if e.bits != 0 {
                b.discard(e.bits);
                if e.value != i16::MIN {
                    return Ok(e);
                }
                return Self::magnitude(b, e.symbol);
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
        Ok(Code {
            bits: 0,
            symbol,
            value,
        })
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
        Err("Invalid JPEG Huffman code")
    }
}
#[derive(Clone, Copy)]
pub(super) struct Band {
    pub first: usize,
    pub last: usize,
    pub high: u8,
    pub low: u8,
}
#[inline(always)]
fn refine(b: &mut Bits, c: &mut i16, bit: i16) -> Result<()> {
    if b.bit()? != 0 && *c & bit == 0 {
        *c = c
            .checked_add(if *c < 0 { -bit } else { bit })
            .ok_or("JPEG coefficient overflow")?;
    }
    Ok(())
}
impl Band {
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
                let e = dc.read(b)?;
                if e.symbol > 11 {
                    return Err("Oversize JPEG coefficient");
                }
                *pred = pred.checked_add(e.value as i32).ok_or("JPEG DC overflow")?;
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
            return self.initial(b, c, eob, ac);
        }
        self.refinement(b, c, eob, ac, bit)
    }

    #[inline]
    fn initial(self, b: &mut Bits, c: &mut [i16; 64], eob: &mut usize, ac: &Huff) -> Result<()> {
        let Some(table) = ac.prefix.as_deref() else {
            return Err("Missing JPEG AC table");
        };
        let mut k = self.first.max(1);
        let mut left = b.left;
        let mut word = b.reservoir;
        loop {
            let e = table[(word >> (64 - LOOK)) as usize];
            let code = if left >= LOOK && e.bits != 0 && e.value != i16::MIN {
                word <<= e.bits;
                left -= e.bits;
                e
            } else {
                b.reservoir = word;
                b.left = left;
                let code = ac.read(b)?;
                left = b.left;
                word = b.reservoir;
                code
            };
            let skip = code.symbol >> 4;
            if code.value == 0 && skip != 15 {
                b.reservoir = word;
                b.left = left;
                *eob = (1usize << skip) - 1 + b.get(skip)? as usize;
                return Ok(());
            }
            k += skip as usize;
            if k > self.last {
                return Err("JPEG AC run exceeds block");
            }
            c[ZZ[k]] = i16::try_from((code.value as i32) << self.low)
                .map_err(|_| "Excessive JPEG AC value")?;
            k += 1;
            if k > self.last {
                b.reservoir = word;
                b.left = left;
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
        let mut k = self.first.max(1);
        while *eob == 0 && k <= self.last {
            let Code {
                symbol: sym, value, ..
            } = ac.read(b)?;
            let (mut skip, size) = (sym >> 4, sym & 15);
            if size == 0 && skip != 15 {
                *eob = (1usize << skip) + b.get(skip)? as usize;
                break;
            }
            let new = match size {
                0 => 0,
                1 => value * bit,
                _ => return Err("Bad JPEG refinement"),
            };
            loop {
                if k > self.last {
                    return Err("Invalid JPEG refinement run");
                }
                let p = &mut c[ZZ[k]];
                k += 1;
                if *p != 0 {
                    refine(b, p, bit)?
                } else if skip > 0 {
                    skip -= 1
                } else {
                    *p = new;
                    break;
                }
            }
        }
        if *eob > 0 {
            *eob -= 1;
            {
                for &index in &ZZ[k..=self.last] {
                    if c[index] != 0 {
                        refine(b, &mut c[index], bit)?
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
