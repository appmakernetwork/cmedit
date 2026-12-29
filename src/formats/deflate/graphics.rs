//! One RFC 1950 stream for a direct Kitty upload. Use a dynamic block even
//! for flat images. Some versions of Ghostty crash on large fixed-Huffman
//! streams with back references (reference plan 0041).
use super::Bits;
use crate::formats::inflate::adler32;
use std::sync::Arc;

/// The result belongs to a particular immutable raster. A negative result
/// is useful too. Reopening a menu must not retry a noisy page every time.
#[derive(Clone, Debug, Default)]
pub(crate) enum Packed {
    #[default]
    Untried,
    Raw,
    Zlib(Arc<[u8]>),
}
impl Packed {
    pub fn prepare(pixels: &[u8], requested: bool) -> Self {
        if !requested {
            return Self::Untried;
        }
        if pixels.len() >= 16384
            && let Some(data) = compress(pixels)
        {
            Self::Zlib(data.into())
        } else {
            Self::Raw
        }
    }
    pub fn len(&self) -> usize {
        if let Self::Zlib(data) = self {
            data.len()
        } else {
            0
        }
    }
}

// A complete, constant pair of codes described by a dynamic header. Avoid
// a frequency pass. The code lengths are sent literally, without repeats.
fn header(bits: &mut Bits) {
    bits.out.extend_from_slice(&[0x78, 0x01]);
    bits.put(5, 3); // final, BTYPE = 10
    bits.put(286 - 257, 5);
    bits.put(30 - 1, 5);
    bits.put(12 - 4, 4);
    // Code length order 16,17,18,0,8,7,9,6,10,5,11,4.
    for n in [0, 0, 0, 0, 1, 3, 2, 0, 0, 4, 0, 4] {
        bits.put(n, 3);
    }
    for symbol in 0..286 {
        match symbol {
            0..148 | 280.. => bits.code(0, 1), // 8 bits
            148..256 => bits.code(2, 2),       // 9
            _ => bits.code(6, 3),              // 7
        }
    }
    for symbol in 0..30 {
        bits.code(if matches!(symbol, 0 | 3) { 14 } else { 15 }, 4);
    }
}

fn hash(bytes: &[u8]) -> usize {
    let word = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    (word.wrapping_mul(0x9e37_79b1) >> 19) as usize
}

/// Return only smaller payloads. A noisy region can follow a compressible
/// letterbox or border, so abandon the attempt on a bad 64 KiB window too.
pub(crate) fn compress(data: &[u8]) -> Option<Vec<u8>> {
    if !(96..=16 * 1024 * 1024).contains(&data.len()) {
        return None;
    }
    encode(data, true)
}

/// Explicit o=z streams, including the capability query, must use a
/// dynamic code even if the payload would be shorter uncompressed.
pub(crate) fn stream(data: &[u8]) -> Vec<u8> {
    encode(data, false).expect("unconditional graphics stream")
}

fn encode(data: &[u8], only_smaller: bool) -> Option<Vec<u8>> {
    let mut bits = Bits {
        out: Vec::with_capacity(data.len().min(64 * 1024)),
        acc: 0,
        n: 0,
    };
    header(&mut bits);
    let mut offsets = vec![u32::MAX; 8192];
    let mut i = 0;
    let (mut input_mark, mut output_mark) = (0, 0);
    while i + 4 <= data.len() {
        if only_smaller && i - input_mark >= 65536 {
            let written = bits.out.len();
            if (written - output_mark) * 100 >= (i - input_mark) * 95 {
                return None;
            }
            (input_mark, output_mark) = (i, written);
        }
        let key = hash(&data[i..]);
        let p = std::mem::replace(&mut offsets[key], i as u32) as usize;
        if p < i && i - p <= 32768 && data[p..p + 4] == data[i..i + 4] {
            let max_len = 258.min(data.len() - i);
            let mut len = 4;
            while len + 8 <= max_len && data[p + len..p + len + 8] == data[i + len..i + len + 8] {
                len += 8;
            }
            while len < max_len && data[p + len] == data[i + len] {
                len += 1;
            }
            bits.reference::<true>(len, i - p);
            i += len;
            // Re-seed the end of long matches so runs keep using the
            // short distance codes even when a match ends mid-pixel.
            if len >= 8 && i + 4 <= data.len() {
                for j in i - 4..i {
                    offsets[hash(&data[j..])] = j as u32;
                }
            }
        } else {
            bits.lit::<true>(data[i] as usize);
            i += 1;
        }
    }
    for &byte in &data[i..] {
        bits.lit::<true>(byte as usize);
    }
    bits.lit::<true>(256);
    if bits.n > 0 {
        bits.out.push(bits.acc as u8);
    }
    if only_smaller && bits.out.len() + 4 >= data.len() {
        return None;
    }
    bits.out.extend_from_slice(&adler32(1, data).to_be_bytes());
    Some(bits.out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::inflate::zlib;
    #[test]
    fn graphics_only_use_dynamic_codes_and_round_trip() {
        for raw in [
            vec![0; 192],
            vec![255; 1_200_000 * 4],
            [25, 80, 200, 255].repeat(8192),
            (0..=255).collect::<Vec<u8>>().repeat(16),
            (0..=255)
                .rev()
                .flat_map(|v| std::iter::repeat_n(v, 17))
                .collect(),
        ] {
            let encoded = compress(&raw).unwrap();
            assert_eq!(encoded[2] & 7, 5);
            assert!(encoded.len() < raw.len());
            assert_eq!(zlib(&encoded, raw.len()).unwrap(), raw);
        }
    }

    #[test]
    fn skip_tiny_and_noisy_payloads_even_with_flat_borders() {
        assert!(compress(&[0; 48]).is_none());
        let mut seed = 42u32;
        let noise = (0..220_000)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect::<Vec<_>>();
        assert!(compress(&noise).is_none());
        assert!(compress(&[&[0; 70000][..], &noise].concat()).is_none());
    }
}
