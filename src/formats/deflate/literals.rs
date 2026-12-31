//! A DEFLATE literal block for photographic scanline residuals.
//! Repeated textures and large flat regions prefer the LZ dictionary.
use super::Bits;
use std::{cmp::Reverse, collections::BinaryHeap};

#[derive(Clone, Copy, Default)]
pub(super) struct Code {
    bits: u16,
    len: u8,
}

// A leaf for each byte and the end marker, at most 256 internal
// nodes. Stable symbol IDs break ties. Give rare values a small floor
// and fall back to the regular LZ path if any code still exceeds 15 bits.
fn lengths(freq: &[u32; 257]) -> Option<[u8; 257]> {
    let mut queue = BinaryHeap::new();
    queue.try_reserve_exact(257).ok()?;
    for (i, &n) in freq.iter().enumerate() {
        if n > 0 {
            queue.push(Reverse((n.max(8), i)))
        }
    }
    let mut parent = [0usize; 513];
    let mut next = 257;
    while queue.len() > 1 {
        let Reverse((a, i)) = queue.pop()?;
        let Reverse((b, j)) = queue.pop()?;
        parent[i] = next;
        parent[j] = next;
        queue.push(Reverse((a + b, next)));
        next += 1;
    }
    let mut lens = [0u8; 513];
    for i in (0..next - 1).rev() {
        if parent[i] != 0 {
            let n = 1 + lens[parent[i]];
            if n > 15 {
                return None;
            }
            lens[i] = n;
        }
    }
    Some(*lens.first_chunk::<257>().unwrap())
}

// Assign canonical codes, reversing them for DEFLATE's bit order.
pub(super) const fn codes<const N: usize>(lens: &[u8; N]) -> [Code; N] {
    let mut next = [0u16; 16];
    let mut i = 0;
    while i < N {
        let n = lens[i] as usize;
        if n != 0 {
            next[n] += 1;
        }
        i += 1;
    }
    let mut first = 0;
    i = 0;
    while i < next.len() {
        let count = next[i];
        next[i] = first;
        first = (first + count) << 1;
        i += 1;
    }
    let mut result = [Code { bits: 0, len: 0 }; N];
    i = 0;
    while i < N {
        let len = lens[i];
        if len != 0 {
            let n = next[len as usize];
            let bits = n.reverse_bits() >> (16 - len);
            next[len as usize] += 1;
            result[i] = Code { bits, len };
        }
        i += 1;
    }
    result
}
impl Code {
    pub(super) const fn parts(self) -> (u16, u8) {
        (self.bits, self.len)
    }

    #[inline(always)]
    pub(super) fn emit(self, bits: &mut Bits) {
        bits.put(self.bits as usize, self.len as usize);
    }
}

// Probe signed differences across all RGB/RGBA channels. A stride of
// 31 avoids locking the sample to one channel. Skip noise, repeated
// channels and backgrounds with many identical eight-byte strings.
fn candidate(data: &[u8]) -> bool {
    if data.len() < 4096 {
        return false;
    }
    let (sample, _) = data.as_chunks::<31>();
    let mut near = 0;
    let mut pairs = 0;
    for group in sample {
        near += usize::from(group[0].wrapping_add(8) <= 16);
        pairs += usize::from(group[0] == group[1]);
    }
    if near * 8 < sample.len() || pairs * 2 > sample.len() {
        return false;
    }
    let mut seen = [0u64; 512];
    let mut hits = 0;
    for &word in data.as_chunks::<8>().0 {
        let x = u64::from_le_bytes(word);
        let key = (x.wrapping_mul(0x9e3779b97f4a7c15) >> 55) as usize;
        if std::mem::replace(&mut seen[key], x) == x {
            hits += 1;
            if hits >= data.len() / 64 {
                return false;
            }
        }
    }
    true
}
pub(super) fn encode(data: &[u8], bits: &mut Bits) -> bool {
    if !candidate(data) {
        return false;
    }
    block::<false>(data, bits, &|| false).unwrap_or(false)
}

// A band uses a non-final block, a whole terminal photo a single final
// block. Check cancellation between bounded pieces of either pass.
pub(super) fn block<const PHOTO: bool>(
    data: &[u8],
    bits: &mut Bits,
    stop: &dyn Fn() -> bool,
) -> Result<bool, std::collections::TryReserveError> {
    let mut freq = [0u32; 257];
    for piece in data.chunks(65536) {
        if PHOTO && stop() {
            return Ok(false);
        }
        for &c in piece {
            freq[c as usize] += 1;
        }
    }
    freq[256] = 1;
    // A complete photo can be much larger than a PNG band. Scale the
    // frequency floor to avoid excessively deep codes for rare bytes,
    // retaining the real counts to calculate the exact output size.
    let weights = if PHOTO {
        freq.map(|n| {
            if n > 0 {
                n.max((data.len() >> 14) as u32)
            } else {
                0
            }
        })
    } else {
        freq
    };
    let Some(lens) = lengths(&weights) else {
        return Ok(false);
    };
    const HEADER: usize = 3 + 5 + 5 + 4 + 19 * 3 + 258 * 4;
    let size = HEADER
        + freq
            .iter()
            .zip(lens)
            .map(|(&count, n)| count as usize * n as usize)
            .sum::<usize>();
    // Uniform random RGB with constant alpha is slightly compressible
    // as RGBA. Reject marginal savings before allocating a frame buffer.
    if size + 3 > data.len() * 8 || PHOTO && (size.div_ceil(8) + 6) * 100 > data.len() * 85 {
        return Ok(false);
    }
    let end = bits.out.len() + size.div_ceil(8);
    // Reserve before changing the stream. If this fails, the caller can
    // retry with a series of short blocks or send the original pixels.
    bits.out.try_reserve_exact(end + 8 - bits.out.len())?;
    let codes = codes(&lens);
    bits.put(4 + usize::from(PHOTO), 3);
    bits.put(0, 10); // 256 bytes, an end marker and one distance
    bits.put(15, 4);
    // All code lengths 0..15 use four bits. No repeats.
    for i in 0..19 {
        bits.put(if i < 3 { 0 } else { 4 }, 3);
    }
    for len in lens {
        bits.code(len as usize, 4);
    }
    bits.code(1, 4); // unused distance tree
    // Three codes plus up to seven carried bits fit in a word. Write
    // overlapping words into the existing bounded block buffer. The
    // next word replaces any bytes that were not yet complete.
    let mut pos = bits.out.len();
    bits.out.resize(end + 8, 0);
    let mut acc = u64::from(bits.acc);
    let mut n = bits.n;
    let (groups, tail) = data.as_chunks::<3>();
    for part in groups.chunks(65536 / 3) {
        if PHOTO && stop() {
            return Ok(false);
        }
        for &[a, b, c] in part {
            for ch in [a, b, c] {
                let code = codes[ch as usize];
                acc |= u64::from(code.bits) << n;
                n += u32::from(code.len);
            }
            bits.out[pos..pos + 8].copy_from_slice(&acc.to_le_bytes());
            let bytes = n / 8;
            pos += bytes as usize;
            acc >>= bytes * 8;
            n &= 7;
        }
    }
    bits.out.truncate(pos);
    bits.acc = acc as u32;
    bits.n = n;
    for i in tail.iter().map(|&v| v as usize).chain([256]) {
        bits.put(codes[i].bits as usize, codes[i].len as usize);
    }
    debug_assert_eq!(bits.out.len() + usize::from(bits.n != 0), end);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::{Blocks, PIECE, adler32, footer};
    use crate::formats::inflate;

    #[test]
    fn mixed_blocks_preserve_high_bytes_and_every_literal_tail() {
        let mut seed = 17u32;
        let mut raw: Vec<u8> = (0..4 * PIECE)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let x = (seed >> 24) as u8;
                if i % 12 == 0 {
                    x
                } else {
                    (x % 31).wrapping_sub(15)
                }
            })
            .collect();
        let mut blocks = Blocks::default();
        let mut bytes = Vec::new();
        for len in [
            4096,
            4097,
            4098,
            PIECE - 2,
            PIECE - 1,
            PIECE,
            PIECE + 1,
            65535,
            65536,
            65537,
            4 * PIECE - 1,
            4 * PIECE,
        ] {
            blocks.encode::<true>(&raw[..len], true, &mut bytes);
            assert_eq!(bytes[2] & 7, 4);
            assert!(bytes.len() < len);
            bytes.extend(footer(adler32(1, &raw[..len])));
            assert_eq!(inflate::zlib(&bytes, len).unwrap(), raw[..len]);
        }
        // A single very wide row still takes the bounded dictionary path.
        raw.extend_from_slice(&[0; PIECE]);
        raw.extend(0..=255);
        blocks.encode::<true>(&raw, true, &mut bytes);
        bytes.extend(footer(adler32(1, &raw)));
        assert_eq!(inflate::zlib(&bytes, raw.len()).unwrap(), raw);
    }
}
