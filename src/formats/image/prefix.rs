//! LSB-first input and canonical prefix codes shared by the image codecs.
//! Lookahead may cross the last byte. Only the bits actually consumed must
//! be present. Singleton alphabets take no bits, even at the end of a stream.
use super::Result;

#[derive(Clone)]
pub(super) struct Bits<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
}
impl<'a> Bits<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }
    #[inline]
    pub fn peek(&self) -> u64 {
        let tail = &self.bytes[self.pos >> 3..];
        let word = if let Some(chunk) = tail.first_chunk::<8>() {
            u64::from_le_bytes(*chunk)
        } else {
            let mut chunk = [0; 8];
            chunk[..tail.len()].copy_from_slice(tail);
            u64::from_le_bytes(chunk)
        };
        word >> (self.pos & 7)
    }
    #[inline]
    pub fn skip(&mut self, n: usize) -> Result<()> {
        if n > self.bytes.len() * 8 - self.pos {
            return Err("Truncated image bitstream");
        }
        self.pos += n;
        Ok(())
    }
    #[inline]
    pub fn get(&mut self, n: usize) -> Result<usize> {
        if n > 32 {
            return Err("Invalid image bit count");
        }
        let word = self.peek();
        self.skip(n)?;
        Ok((word & ((1u64 << n) - 1)) as usize)
    }
    #[inline]
    pub fn flag(&mut self) -> Result<bool> {
        Ok(self.get(1)? != 0)
    }
}

const QUICK: usize = 9;
pub(super) struct Prefix {
    // (symbol << 4 | bit count) for codes that fit. A zero entry points
    // to the longer codes in canonical order.
    mask: usize,
    quick: Box<[u32]>,
    long: Option<Box<Long>>,
}
struct Long {
    first: [usize; 16],
    offset: [usize; 16],
    count: [usize; 16],
    symbols: Vec<u16>,
}
impl Prefix {
    pub fn single(symbol: usize) -> Self {
        Self {
            mask: 0,
            quick: Box::new([(symbol as u32) << 4]),
            long: None,
        }
    }
    pub fn build(lens: &[u8]) -> Result<Self> {
        if lens.len() > 65536 {
            return Err("Image alphabet exceeds limit");
        }
        let mut count = [0usize; 16];
        let mut width = 0;
        let mut used = 0;
        let mut last = 0;
        for (s, &len) in lens.iter().enumerate() {
            if len > 15 {
                return Err("Bad prefix length");
            }
            if len > 0 {
                count[len as usize] += 1;
                width = width.max(len as usize);
                used += 1;
                last = s;
            }
        }
        if used == 1 {
            return Ok(Self::single(last));
        }
        if used == 0 {
            return Err("Empty prefix code");
        }
        let mut first = [0; 16];
        let mut offset = [0; 16];
        for i in 1..=width {
            first[i] = (first[i - 1] + count[i - 1]) << 1;
            offset[i] = offset[i - 1] + count[i - 1];
            if first[i] + count[i] > 1 << i {
                return Err("Oversubscribed prefix code");
            }
        }
        if first[width] + count[width] != 1 << width {
            return Err("Incomplete prefix code");
        }
        let cap = 1usize << width.min(QUICK);
        let mut quick = vec![0; cap].into_boxed_slice();
        let mut next = first;
        let mut long = (width > QUICK).then(|| {
            Box::new(Long {
                first,
                offset,
                count,
                symbols: vec![0; used],
            })
        });
        for (s, &len) in lens.iter().enumerate() {
            let n = len as usize;
            if n == 0 {
                continue;
            }
            let code = next[n];
            next[n] += 1;
            if n <= QUICK {
                let r = code.reverse_bits() >> (usize::BITS as usize - n);
                let slot = ((s as u32) << 4) | n as u32;
                for value in quick[r..].iter_mut().step_by(1 << n) {
                    *value = slot;
                }
            } else if let Some(map) = &mut long {
                map.symbols[offset[n] + code - first[n]] = s as u16;
            }
        }
        Ok(Self {
            mask: cap - 1,
            quick,
            long,
        })
    }
    #[inline(always)]
    pub fn symbol(&self, bits: &mut Bits<'_>) -> Result<usize> {
        if self.mask == 0 {
            return Ok((self.quick[0] >> 4) as usize);
        }
        let (symbol, n) = self.lookup(bits.peek())?;
        bits.skip(n)?;
        Ok(symbol)
    }
    /// Decode from at least 15 bits of lookahead. A singleton zero
    /// symbol is also a valid entry with no bits to consume.
    #[inline(always)]
    pub fn lookup(&self, window: u64) -> Result<(usize, usize)> {
        let e = self.quick[window as usize & self.mask] as usize;
        if e == 0 && self.mask != 0 {
            return self.slow(window as usize);
        }
        Ok((e >> 4, e & 15))
    }
    #[inline(never)]
    fn slow(&self, window: usize) -> Result<(usize, usize)> {
        let map = self.long.as_ref().ok_or("Invalid prefix code")?;
        let rev = window.reverse_bits();
        for n in QUICK + 1..=15 {
            let i = (rev >> (usize::BITS as usize - n)).wrapping_sub(map.first[n]);
            if i < map.count[n] {
                return Ok((map.symbols[map.offset[n] + i] as usize, n));
            }
        }
        Err("Invalid prefix code")
    }
}
// VP8L and JPEG XL use the same 120 short distances. Each entry packs
// the row offset above the pixel and 8 minus the column offset.
#[rustfmt::skip]
const DIST: [u8; 120] = [
     24,   7,  23,  25,  40,   6,  39,  41,  22,  26,  38,  42,  56,   5,  55,  57,
     21,  27,  54,  58,  37,  43,  72,   4,  71,  73,  20,  28,  53,  59,  70,  74,
     36,  44,  88,  69,  75,  52,  60,   3,  87,  89,  19,  29,  86,  90,  35,  45,
     68,  76,  85,  91,  51,  61, 104,   2, 103, 105,  18,  30, 102, 106,  34,  46,
     84,  92,  67,  77, 101, 107,  50,  62, 120,   1, 119, 121,  83,  93,  17,  31,
    100, 108,  66,  78, 118, 122,  33,  47, 117, 123,  49,  63,  99, 109,  82,  94,
      0, 116, 124,  65,  79,  16,  32,  98, 110,  48, 115, 125,  81,  95,  64, 114,
    126,  97, 111,  80, 113, 127,  96, 112,
];

pub(super) fn distance(w: usize, d: usize) -> usize {
    if d > 120 {
        return d - 120;
    }
    let p = DIST[d - 1] as usize;
    ((p >> 4) * w + 8).saturating_sub(p & 15).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unaligned_lookahead_covers_three_long_codes_and_checks_the_tail() {
        let tree = Prefix::build(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 15]).unwrap();
        assert_eq!(Prefix::single(0).lookup(0), Ok((0, 0)));
        for length in [6, 7, 8] {
            let mut bits = Bits::new(&[255; 8][..length]);
            bits.skip(7).unwrap();
            let word = bits.peek();
            let mut used = 0;
            for _ in 0..3 {
                let (symbol, n) = tree.lookup(word >> used).unwrap();
                used += n;
                if length >= 7 {
                    assert_eq!((symbol, n), (15, 15));
                }
            }
            assert_eq!(bits.skip(used).is_ok(), length >= 7);
        }
    }

    #[test]
    fn prefix_single_short_and_long() {
        let mut empty = Bits::new(&[]);
        assert_eq!(Prefix::single(535).symbol(&mut empty), Ok(535));
        assert!(Prefix::build(&[0; 4]).is_err());
        assert!(Prefix::build(&[1; 3]).is_err());
        assert!(Prefix::build(&[3, 2]).is_err());
        let code = Prefix::build(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10]).unwrap();
        let mut bits = Bits::new(&[0xfe, 0x07]);
        assert_eq!(code.symbol(&mut bits), Ok(0));
        assert_eq!(code.symbol(&mut bits), Ok(10));
        assert_eq!(bits.pos, 11);
        assert!(code.symbol(&mut Bits::new(&[255])).is_err());
    }
}
