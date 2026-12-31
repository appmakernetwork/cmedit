//! Encode independent 32 KiB pieces as fixed Huffman or stored blocks.
//! PNG can also use one literal tree per filtered scanline band. Kitty
//! graphics use a separate dynamic-block encoder.
use super::inflate::{DISTANCES, LENGTHS, adler32};
mod graphics;
mod literals;
#[cfg(test)]
pub(crate) use graphics::compress as graphics;
pub(crate) use graphics::{Bands, Packed, stream as graphics_stream, try_compress as try_graphics};

const LENGTH_CODE: [u8; 259] = {
    let mut out = [0; 259];
    let mut i = 3;
    let mut code = 0;
    while i < out.len() {
        if code + 1 < LENGTHS.len() && i >= LENGTHS[code + 1] {
            code += 1;
        }
        out[i] = code as u8;
        i += 1;
    }
    out
};
// Beyond distance 4, each power-of-two range splits in half.
fn distance_code(distance: usize) -> usize {
    let n = distance - 1;
    if n < 4 {
        n
    } else {
        let high = n.ilog2() as usize;
        2 * high + ((n >> (high - 1)) & 1)
    }
}

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}
impl Bits {
    #[inline]
    fn put(&mut self, value: usize, n: usize) {
        self.acc |= (value as u32) << self.n;
        self.n += n as u32;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8
        }
    }
    fn code(&mut self, value: usize, n: usize) {
        self.put((value as u16).reverse_bits() as usize >> (16 - n), n)
    }
    // An empty stored block aligns the next block to a byte boundary.
    fn align(&mut self) {
        self.put(0, 3);
        if self.n != 0 {
            self.out.push(self.acc as u8);
            self.n = 0;
            self.acc = 0;
        }
        self.out.extend_from_slice(&[0, 0, 255, 255]);
    }
    #[inline]
    fn lit<const DYNAMIC: bool>(&mut self, n: usize) {
        if DYNAMIC {
            graphics::LITERALS[n].emit(self);
            return;
        }
        match n {
            0..144 => self.code(n + 48, 8),
            144..256 => self.code(n + 256, 9),
            256..280 => self.code(n - 256, 7),
            _ => self.code(n - 88, 8),
        }
    }
    #[inline(always)]
    fn byte(&mut self, byte: u8) {
        const FIXED: [(u16, u8); 256] = {
            let mut table = [(0, 0); 256];
            let mut b = 0;
            while b < 256 {
                let (code, bits) = if b < 144 {
                    (b as u16 + 48, 8)
                } else {
                    (b as u16 + 256, 9)
                };
                table[b] = (code.reverse_bits() >> (16 - bits), bits);
                b += 1;
            }
            table
        };
        let (bits, n) = FIXED[byte as usize];
        // Fixed literals always emit a whole byte, occasionally two.
        self.acc |= u32::from(bits) << self.n;
        self.out.push(self.acc as u8);
        self.acc >>= 8;
        self.n += u32::from(n - 8);
        if self.n == 8 {
            self.out.push(self.acc as u8);
            self.acc = 0;
            self.n = 0;
        }
    }
    // Each alphabet uses at most 13 bits for a length (including
    // extras) and 18 bits for a distance. Emit both in one operation.
    #[inline(always)]
    fn reference<const DYNAMIC: bool>(&mut self, length: usize, distance: usize) {
        const FIXED: [(u16, u8); 259] = length_codes(false);
        const RGBA: [(u16, u8); 259] = length_codes(true);
        let (code, bits) = if DYNAMIC { RGBA[length] } else { FIXED[length] };
        let d = distance_code(distance);
        let (base, width) = if DYNAMIC {
            graphics::DISTANCES[d].parts()
        } else {
            ((d as u16).reverse_bits() >> 11, 5)
        };
        let dist = u32::from(base) | (((distance - DISTANCES[d]) as u32) << width);
        let pair = u32::from(code) | (dist << bits);
        let word = u64::from(self.acc) | (u64::from(pair) << self.n);
        self.n += u32::from(bits + width) + (d as u32 / 2).saturating_sub(1);
        // At most 7 carried bits, so at most 4 whole bytes. Write the
        // low word and retain only the complete bytes in the stream.
        let count = self.n / 8;
        debug_assert!(count <= 4);
        let end = self.out.len() + count as usize;
        self.out.extend_from_slice(&(word as u32).to_le_bytes());
        self.out.truncate(end);
        self.n %= 8;
        self.acc = (word >> (8 * count)) as u32;
    }
}

const fn length_codes(dynamic: bool) -> [(u16, u8); 259] {
    let mut codes = [(0, 0); 259];
    let mut len = 3;
    while len <= 258 {
        let l = LENGTH_CODE[len] as usize;
        let extra = if l == 28 {
            0
        } else {
            (l / 4).saturating_sub(1)
        };
        let (code, bits) = if dynamic {
            graphics::LITERALS[l + 257].parts()
        } else if l < 23 {
            (((1 + l) as u16).reverse_bits() >> 9, 7)
        } else {
            (((169 + l) as u16).reverse_bits() >> 8, 8)
        };
        codes[len] = (
            code | (((len - LENGTHS[l]) as u16) << bits),
            bits + extra as u8,
        );
        len += 1;
    }
    codes
}

// Byte offset of the first mismatch, with the first N bytes already
// compared by the caller. Overlapping matches are legal in DEFLATE.
#[inline(always)]
fn match_length<const N: usize>(data: &[u8], p: usize, i: usize) -> usize {
    let limit = (data.len() - i).min(258);
    let a = &data[p..p + limit];
    let b = &data[i..i + limit];
    let mut n = N;
    while n + 8 <= limit {
        let x = u64::from_le_bytes(a[n..n + 8].try_into().unwrap());
        let y = u64::from_le_bytes(b[n..n + 8].try_into().unwrap());
        if x != y {
            return n + ((x ^ y).trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    while n < limit && a[n] == b[n] {
        n += 1;
    }
    n
}

pub const PIECE: usize = 32768;
/// Each piece has its own dictionary and ends at a byte boundary.
/// Recycle both the dictionary and output storage across calls.
#[derive(Default)]
pub(super) struct Blocks {
    offsets: Vec<u16>,
}
impl Blocks {
    fn fixed(&mut self, data: &[u8], bits: &mut Bits) {
        let start = bits.out.len();
        self.offsets.resize(16384, 0);
        bits.put(2, 3);
        // Offset zero is always visited first. An unused bucket
        // cannot match there unless it is the first triple's bucket.
        self.offsets.fill(0);
        let mut i = 0;
        while i < data.len() && bits.out.len() <= start + data.len() {
            if let Some(bytes) = data.get(i..i + 3) {
                let key =
                    (bytes[0] as usize * 529 + bytes[1] as usize * 23 + bytes[2] as usize) & 16383;
                let p = std::mem::replace(&mut self.offsets[key], i as u16) as usize;
                if i != 0 && data[p..p + 3] == *bytes {
                    let n = match_length::<3>(data, p, i);
                    bits.reference::<false>(n, i - p);
                    i += n;
                    continue;
                }
            }
            bits.byte(data[i]);
            i += 1
        }
        bits.lit::<false>(256);
    }

    pub(super) fn encode<const PNG: bool>(
        &mut self,
        raw: &[u8],
        first: bool,
        buffer: &mut Vec<u8>,
    ) {
        let mut out = std::mem::take(buffer);
        out.clear();
        out.reserve(raw.len() + raw.len().div_ceil(PIECE) * 5 + 16);
        if first {
            out.extend_from_slice(&[0x78, 0x01]);
        }
        let mut bits = Bits { out, acc: 0, n: 0 };
        // A literal block has no backward distances, so it can span
        // several 32 KiB windows. Build its tree once per normal band.
        if PNG && raw.len() <= 4 * PIECE && literals::encode(raw, &mut bits) {
            bits.align();
        } else {
            for data in raw.chunks(PIECE) {
                let start = bits.out.len();
                self.fixed(data, &mut bits);
                bits.align();
                // Prefer a stored block when it is at least as small.
                if bits.out.len() - start >= data.len() + 5 {
                    bits.out.truncate(start);
                    let n = data.len() as u16;
                    bits.out.push(0);
                    bits.out.extend_from_slice(&n.to_le_bytes());
                    bits.out.extend_from_slice(&(!n).to_le_bytes());
                    bits.out.extend_from_slice(data)
                }
            }
        }
        *buffer = bits.out;
    }
}

pub(super) fn footer(adler: u32) -> [u8; 9] {
    let mut bytes = [1, 0, 0, 255, 255, 0, 0, 0, 0];
    bytes[5..].copy_from_slice(&adler.to_be_bytes());
    bytes
}

pub struct Zlib {
    adler: u32,
    first: bool,
    blocks: Blocks,
}
impl Default for Zlib {
    fn default() -> Self {
        Self {
            adler: 1,
            first: true,
            blocks: Blocks::default(),
        }
    }
}
impl Zlib {
    pub fn feed(&mut self, raw: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        self.blocks.encode::<false>(raw, self.first, &mut out);
        self.first = false;
        self.adler = adler32(self.adler, raw);
        out
    }
    pub fn finish(mut self) -> Vec<u8> {
        let mut out = self.feed(&[]);
        out.extend_from_slice(&footer(self.adler));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn length_and_distance_pairs_keep_every_partial_byte() {
        fn compare<const DYNAMIC: bool>() {
            let stream = || Bits {
                out: Vec::with_capacity(8),
                acc: 0,
                n: 0,
            };
            let (mut packed, mut parts) = (stream(), stream());
            for n in 0..8 {
                for distance in 1..=PIECE {
                    let len = 3 + (distance - 1) % 256;
                    for writer in [&mut packed, &mut parts] {
                        writer.out.clear();
                        writer.acc = (1 << n) - 1;
                        writer.n = n;
                    }
                    packed.reference::<DYNAMIC>(len, distance);
                    let l = LENGTH_CODE[len] as usize;
                    let d = distance_code(distance);
                    parts.lit::<DYNAMIC>(l + 257);
                    if l != 28 {
                        parts.put(len - LENGTHS[l], (l / 4).saturating_sub(1));
                    }
                    if DYNAMIC {
                        graphics::DISTANCES[d].emit(&mut parts);
                    } else {
                        parts.code(d, 5);
                    }
                    parts.put(distance - DISTANCES[d], (d / 2).saturating_sub(1));
                    assert_eq!(packed.out, parts.out);
                    assert_eq!((packed.acc, packed.n), (parts.acc, parts.n));
                }
            }
        }
        compare::<false>();
        compare::<true>();
    }
    #[test]
    fn overlapping_matches_end_at_the_first_different_byte() {
        for end in 4..=275 {
            let mut data = [47u8; 280];
            data[1 + end] = 48;
            for len in [end - 1, end, end + 1] {
                let expected = 258.min(len.min(end));
                assert_eq!(match_length::<3>(&data[..=len], 0, 1), expected);
                if len >= 4 {
                    assert_eq!(match_length::<4>(&data[..=len], 0, 1), expected);
                }
            }
        }
    }
    #[test]
    fn direct_codes_match_the_canonical_tables_at_every_boundary() {
        for (len, &code) in LENGTH_CODE.iter().enumerate().skip(3) {
            assert_eq!(code as usize, LENGTHS.partition_point(|&x| x <= len) - 1);
        }
        for distance in 1..=PIECE {
            assert_eq!(
                distance_code(distance),
                DISTANCES.partition_point(|&x| x <= distance) - 1
            );
        }
        for n in 0..8 {
            let writer = || Bits {
                out: vec![],
                acc: (1 << n) - 1,
                n,
            };
            let (mut direct, mut reference) = (writer(), writer());
            for byte in 0..=255u8 {
                direct.byte(byte);
                reference.lit::<false>(byte as usize);
                assert_eq!((direct.acc, direct.n), (reference.acc, reference.n));
            }
            assert_eq!(direct.out, reference.out);
        }
    }

    #[test]
    fn split_zlib_round_trip() {
        let mut noise = 1u32;
        let random = (0..100000)
            .map(|_| {
                noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                (noise >> 23) as u8
            })
            .collect();
        for data in [
            vec![],
            vec![0; 4096],
            b"repeat me".repeat(9000),
            random,
            (0..=255).cycle().take(68000).collect(),
        ] {
            let mut z = Zlib::default();
            let mut bytes = Vec::new();
            for part in data.chunks(25111) {
                bytes.extend(z.feed(part))
            }
            bytes.extend(z.finish());
            assert_eq!(
                super::super::inflate::zlib(&bytes, data.len()).unwrap(),
                data
            );
            if data.len() == 4096 {
                assert!(bytes.len() < 100)
            }
        }
    }
}
