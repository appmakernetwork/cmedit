//! One RFC 1950 stream for a direct Kitty upload. Use a dynamic block even
//! for flat images. Some versions of Ghostty crash on large fixed-Huffman
//! streams with back references (reference plan 0041).
use super::{
    Bits,
    literals::{Code, codes},
};
use crate::formats::inflate::adler32;
use std::{collections::TryReserveError, sync::Arc};

/// The result belongs to a particular immutable raster. A negative result
/// is useful too. Reopening a menu must not retry a noisy page every time.
#[derive(Clone, Debug, Default)]
pub(crate) enum Packed {
    #[default]
    Untried,
    Raw,
    // Arc<[u8]> would allocate and copy the whole upload once more
    // to make room for its reference count. Share the Vec header.
    Zlib(Arc<Vec<u8>>),
}
impl Packed {
    pub fn prepare(pixels: &[u8], requested: bool, stop: &dyn Fn() -> bool) -> Self {
        if !requested {
            return Self::Untried;
        }
        if pixels.len() >= 16384
            && let Some(mut data) = limited(pixels, stop)
        {
            data.shrink_to_fit();
            Self::Zlib(Arc::new(data))
        } else {
            Self::Raw
        }
    }
    pub fn len(&self) -> usize {
        if let Self::Zlib(data) = self {
            data.capacity()
        } else {
            0
        }
    }
}

// A complete dynamic alphabet for RGBA. Literal 255 is common for
// opaque alpha. Short matches tend to span one or two whole pixels.
// Keep the table fixed across frames so only one pass is required.
const LENS: [u8; 286] = {
    let mut t = [9; 286];
    t[255] = 4;
    t[256] = 8;
    t[258] = 2;
    t[259] = 5;
    let mut i = 260;
    while i < 286 {
        t[i] = match i {
            261 | 262 | 265 | 285 => 6,
            260 => 7,
            _ => 8,
        };
        i += 1;
    }
    t
};
// Give shorter codes to runs (distance 1), adjacent pixels (4)
// and preceding scanlines between 2049 and 4096 bytes away.
const DISTS: [u8; 30] = [
    4, 6, 6, 3, 6, 6, 6, 6, 6, 6, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 4, 4, 5, 5, 5, 5, 5, 5,
];
pub(super) static LITERALS: [Code; 286] = codes(&LENS);
pub(super) static DISTANCES: [Code; 30] = codes(&DISTS);

fn header(bits: &mut Bits, last: bool) {
    bits.put(4 + usize::from(last), 3); // dynamic block
    bits.put(286 - 257, 5);
    bits.put(30 - 1, 5);
    bits.put(16 - 4, 4);
    // The code-length alphabet assigns 3 bits to lengths 2..=8
    // and 4 bits each to length 9 and repeat symbol 16.
    for n in [4, 0, 0, 0, 3, 3, 4, 3, 0, 3, 0, 3, 0, 3, 0, 3] {
        bits.put(n, 3);
    }
    for lengths in [&LENS[..], &DISTS[..]] {
        let mut i = 0;
        while i < lengths.len() {
            let n = lengths[i];
            if n == 9 {
                bits.code(14, 4)
            } else {
                bits.code(n as usize - 2, 3);
            }
            i += 1;
            while i + 3 <= lengths.len() && lengths[i..i + 3] == [n; 3] {
                let mut count = 3;
                while count < 6 && lengths.get(i + count) == Some(&n) {
                    count += 1;
                }
                bits.code(15, 4);
                bits.put(count - 3, 2);
                i += count;
            }
        }
    }
}

fn hash(bytes: &[u8]) -> usize {
    let word = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    (word.wrapping_mul(0x9e37_79b1) >> 19) as usize
}

// Sample at most 1024 neighbours. Flat backgrounds, repeated patterns
// and alpha surfaces prefer the dictionary. Opaque photos with mostly
// unique pixels benefit from counting their actual channel frequencies.
fn photographic(data: &[u8]) -> bool {
    if data.len() < 65536 || !data.len().is_multiple_of(4) {
        return false;
    }
    let pixels = data.as_chunks::<4>().0;
    let mut seen = [0u32; 256];
    // At 32 hits the sample has at least one repeated or nonopaque
    // pixel per 32 neighbours. Try real matches in that case.
    let mut hits = 0;
    for j in 0..1024 {
        let i = (pixels.len() - 1) * j / 1024;
        let pixel = pixels[i];
        let v = u32::from_le_bytes(pixel);
        let key = (v.wrapping_mul(0x9e3779b1) >> 24) as usize;
        let repeated = std::mem::replace(&mut seen[key], v) == v;
        if pixel[3] != 255 || pixel == pixels[i + 1] || repeated {
            hits += 1;
            if hits >= 32 {
                return false;
            }
        }
    }
    true
}

type Attempt = Result<Option<Vec<u8>>, TryReserveError>;

fn photo(data: &[u8], stop: &dyn Fn() -> bool) -> Attempt {
    let mut bits = Bits {
        out: vec![0x78, 0x01],
        acc: 0,
        n: 0,
    };
    if !super::literals::block::<true>(data, &mut bits, stop)? {
        return Ok(None);
    }
    if bits.n != 0 {
        bits.out.push(bits.acc as u8);
    }
    bits.out.extend_from_slice(&adler32(1, data).to_be_bytes());
    Ok(Some(bits.out))
}

#[cfg(test)]
pub(crate) fn compress(data: &[u8]) -> Option<Vec<u8>> {
    limited(data, &|| false)
}
fn limited(data: &[u8], stop: &dyn Fn() -> bool) -> Option<Vec<u8>> {
    try_compress(data, stop).ok().flatten()
}

/// Distinguish an unprofitable stream from a shortage of scratch space.
/// Only the latter can benefit from retrying with short independent bands.
pub(crate) fn try_compress(data: &[u8], stop: &dyn Fn() -> bool) -> Attempt {
    if !(96..=16 * 1024 * 1024).contains(&data.len()) || stop() {
        return Ok(None);
    }
    if photographic(data) {
        return photo(data, stop);
    }
    encode(data, true, stop)
}

/// Explicit o=z streams, including the capability query, must use a
/// dynamic code even if the payload would be shorter uncompressed.
pub(crate) fn stream(data: &[u8]) -> Vec<u8> {
    encode(data, false, &|| false)
        .unwrap()
        .expect("unconditional graphics stream")
}

fn encode(data: &[u8], only_smaller: bool, stop: &dyn Fn() -> bool) -> Attempt {
    let mut out = Vec::new();
    out.try_reserve_exact(data.len().clamp(256, 64 * 1024))?;
    out.extend_from_slice(&[0x78, 0x01]);
    let mut bits = Bits { out, acc: 0, n: 0 };
    header(&mut bits, true);
    if !block(data, &mut bits, only_smaller, stop)? {
        return Ok(None);
    }
    if bits.n > 0 {
        bits.out.push(bits.acc as u8);
    }
    if only_smaller && bits.out.len() + 4 >= data.len() {
        return Ok(None);
    }
    bits.out.extend_from_slice(&adler32(1, data).to_be_bytes());
    Ok(Some(bits.out))
}

fn block(
    data: &[u8],
    bits: &mut Bits,
    only_smaller: bool,
    stop: &dyn Fn() -> bool,
) -> Result<bool, TryReserveError> {
    // Keep only the low 16 bits of each candidate offset. A distance
    // in the 32 KiB window is unambiguous. A stale or colliding entry
    // still has to pass both the range and the actual byte comparison.
    let mut offsets = [0u16; 8192];
    let mut last_far = 0usize;
    let mut i = 0;
    let (mut input_mark, mut output_mark) = (0, 0);
    while i + 4 <= data.len() {
        // Even the longest length-distance pair fits in eight bytes.
        // Compression is optional, so a failed growth can fall back to
        // the original pixels before writing a compressed header.
        bits.out.try_reserve(8)?;
        // A small photographic inset can occupy part of a flat
        // slide. Judge the whole 64 KiB region, including its borders.
        if only_smaller && i - input_mark >= 65536 {
            let written = bits.out.len();
            if stop() || (written - output_mark) * 100 >= (i - input_mark) * 95 {
                return Ok(false);
            }
            (input_mark, output_mark) = (i, written);
        }
        let key = hash(&data[i..]);
        let slot = std::mem::replace(&mut offsets[key], i as u16);
        let mut distance = (i as u16).wrapping_sub(slot) as usize;
        // An earlier scanline often continues at the same displacement
        // beyond a colour transition. Prefer cheap local flat runs.
        if last_far > 0
            && i + 8 <= data.len()
            && (distance > 4 || data[i..i + 4] != data[i + 4..i + 8])
            && data[i - last_far..i - last_far + 8] == data[i..i + 8]
        {
            distance = last_far;
        }
        if (1..=32768).contains(&distance)
            && let Some(p) = i.checked_sub(distance)
            && data[p..p + 4] == data[i..i + 4]
        {
            let len = super::match_length::<4>(data, p, i);
            if len >= 16 && distance > 8 {
                last_far = distance;
            }
            bits.reference::<true>(len, distance);
            i += len;
            // Re-seed the end of long matches so runs keep using the
            // short distance codes even when a match ends mid-pixel.
            if len >= 8 && i + 4 <= data.len() {
                let j = i - if distance == 1 { 1 } else { 4 };
                offsets[hash(&data[j..])] = j as u16;
            }
        } else {
            bits.lit::<true>(data[i] as usize);
            i += 1;
        }
    }
    bits.out.try_reserve(12)?;
    for &byte in &data[i..] {
        bits.lit::<true>(byte as usize);
    }
    bits.lit::<true>(256);
    Ok(true)
}

/// One zlib stream made of independent dynamic blocks. Once a compressed
/// header is on the wire we must finish, even for a noisy later band.
pub(crate) struct Bands {
    raw: Vec<[u8; 4]>,
    bits: Bits,
}
impl Bands {
    const PIXELS: usize = 16 * 1024;

    pub fn new() -> Result<Self, TryReserveError> {
        // The longest literal uses nine bits. Matches start at four
        // bytes and take at most 32 bits. Leave room for the tree,
        // alignment and the lookahead of both encoders.
        let mut raw = Vec::new();
        let mut out = Vec::new();
        raw.try_reserve_exact(Self::PIXELS)?;
        out.try_reserve_exact(Self::PIXELS * 4 * 9 / 8 + 512)?;
        Ok(Self {
            raw,
            bits: Bits { out, acc: 0, n: 0 },
        })
    }

    pub fn encode(
        self,
        mut pixels: impl Iterator<Item = [u8; 4]>,
        mut emit: impl FnMut(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let Self { mut raw, mut bits } = self;
        let mut adler = 1;
        emit(&[0x78, 0x01])?;
        loop {
            raw.clear();
            raw.extend(pixels.by_ref().take(Self::PIXELS));
            if raw.is_empty() {
                break;
            }
            let data = raw.as_flattened();
            if !photographic(data)
                || !super::literals::block::<false>(data, &mut bits, &|| false)
                    .map_err(std::io::Error::other)?
            {
                header(&mut bits, false);
                block(data, &mut bits, false, &|| false).map_err(std::io::Error::other)?;
            }
            bits.align();
            adler = adler32(adler, data);
            emit(&bits.out)?;
            bits.out.clear();
        }
        emit(&super::footer(adler))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::inflate::zlib;

    #[test]
    fn short_graphics_blocks_share_one_checksum_across_different_encoders() {
        let n = Bands::PIXELS;
        let mut seed = 7u32;
        let mut pixels = vec![[54, 34, 0, 255]; n];
        pixels.extend((0..n).map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let [a, b, c, _] = seed.to_le_bytes();
            [a, b, c, 255]
        }));
        pixels.extend((0..n + 1).map(|i| (i as u32).to_le_bytes()));
        assert!(photographic(pixels[n..2 * n].as_flattened()));
        for len in [0, 1, n - 1, n, n + 1, 2 * n, 2 * n + 3, 3 * n + 1] {
            let mut encoded = vec![];
            Bands::new()
                .unwrap()
                .encode(pixels[..len].iter().copied(), |block| {
                    encoded.extend_from_slice(block);
                    Ok(())
                })
                .unwrap();
            if len > 0 {
                assert_eq!(encoded[2] & 7, 4);
            }
            assert!(zlib(&encoded, len * 4).unwrap() == pixels[..len].as_flattened());
        }
    }

    #[test]
    fn interrupted_graphics_transfer_stops_sampling() {
        let mut count = 0;
        let source = std::iter::repeat_with(|| {
            count += 1;
            [0; 4]
        });
        let result = Bands::new().unwrap().encode(source, |part| {
            if part.len() == 2 {
                Ok(())
            } else {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        });
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(count, Bands::PIXELS);
    }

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
    fn graphics_codes_are_complete_and_the_probe_stays_small() {
        for lens in [&LENS[..], &DISTS[..]] {
            assert!(lens.iter().all(|n| (2..=9).contains(n)));
            assert_eq!(lens.iter().map(|&n| 1usize << (9 - n)).sum::<usize>(), 512);
        }
        let probe = stream(&[0; 192]);
        assert!(probe.len() < 128);
        assert_eq!(probe[2] & 7, 5);
        assert_eq!(zlib(&probe, 192).unwrap(), vec![0; 192]);
    }
    #[test]
    fn repeated_scanlines_cross_wrapped_offsets_and_obey_cancellation() {
        let mut raw = vec![];
        for y in 0..117 {
            for x in 0..777 {
                let n = ((x + y / 4) % 241) as u8;
                raw.extend_from_slice(&[n, n ^ 62, n.wrapping_add(3), 255]);
            }
        }
        let encoded = compress(&raw).unwrap();
        assert!(zlib(&encoded, raw.len()).unwrap() == raw);
        let polls = std::cell::Cell::new(0);
        let stopped = || {
            polls.set(polls.get() + 1);
            polls.get() == 3
        };
        assert!(matches!(Packed::prepare(&raw, true, &stopped), Packed::Raw));
        assert_eq!(polls.get(), 3);
        let packed = Packed::prepare(&raw, true, &|| false);
        assert!(packed.len() >= encoded.len() && packed.len() < raw.len());
        let (Packed::Zlib(a), Packed::Zlib(b)) = (&packed, packed.clone()) else {
            panic!()
        };
        assert!(Arc::ptr_eq(a, &b));
    }
    #[test]
    fn photos_use_a_single_bounded_block_but_resized_noise_stays_raw() {
        let mut seed = 17u32;
        let mut rgb = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        let mut photo = Vec::new();
        for _ in 0..85000 {
            photo.extend([rgb() / 4, rgb() / 2, rgb() / 3, 255]);
        }
        assert!(photographic(&photo));
        for n in [65536, 65540, 65544, photo.len()] {
            let encoded = compress(&photo[..n]).unwrap();
            assert_eq!(encoded[2] & 7, 5);
            assert!(encoded.len() * 100 <= n * 85);
            assert_eq!(zlib(&encoded, n).unwrap(), photo[..n]);
        }
        for cancel_at in [2, 5, 9] {
            let polls = std::cell::Cell::new(0);
            assert!(
                limited(&photo, &|| {
                    polls.set(polls.get() + 1);
                    polls.get() == cancel_at
                })
                .is_none()
            );
            assert_eq!(polls.get(), cancel_at);
        }
        // Reproduce 200 rows fitted to 13 cells of 16 pixels. Repeated
        // scanlines alone must not make an opaque noise frame worth sending.
        let mut noise = Vec::new();
        for y in 0..200 {
            for _ in 0..200 {
                noise.extend([rgb(), rgb(), rgb(), 255]);
            }
            if y % 25 == 0 {
                noise.extend_from_within(noise.len() - 800..);
            }
        }
        assert_eq!(noise.len(), 200 * 208 * 4);
        assert!(photographic(&noise));
        assert!(compress(&noise).is_none());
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
        let slide = [&[255; 180 * 1024][..], &noise[..65536], &[255; 16 * 1024]].concat();
        let zip = compress(&slide).unwrap();
        assert!(zip.len() < slide.len() / 2);
        assert_eq!(zlib(&zip, slide.len()).unwrap(), slide);
        assert!(compress(&[&[0; 70000][..], &noise].concat()).is_none());
    }
}
