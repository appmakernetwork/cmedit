//! RFC 1951 DEFLATE with a caller-supplied output limit. The lookup tables
//! store a symbol and its bit count. Incomplete trees leave explicit holes.
type Result<T> = std::result::Result<T, &'static str>;

use std::borrow::Cow;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod checksum;

/// A consumer borrows chunks of an in-memory file or receives one
/// bounded block at a time from the file driver.
pub(crate) enum Segments<'a> {
    Slices(&'a [&'a [u8]]),
    Stream(Box<dyn Iterator<Item = Result<Vec<u8>>> + Send + 'a>),
}

struct Bits<'a> {
    bytes: Cow<'a, [u8]>,
    offset: usize,
    parts: Segments<'a>,
    fault: Option<&'static str>,
    word: u64,
    available: usize,
}
impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes: Cow::Borrowed(bytes),
            offset: 0,
            parts: Segments::Slices(&[]),
            fault: None,
            word: 0,
            available: 0,
        }
    }
    #[inline]
    fn tail(&self) -> &[u8] {
        &self.bytes[self.offset..]
    }
    #[cold]
    fn next_segment(&mut self) -> bool {
        if self.fault.is_some() {
            return false;
        }
        loop {
            let block = match &mut self.parts {
                Segments::Slices(parts) => {
                    let Some((&b, rest)) = parts.split_first() else {
                        return false;
                    };
                    *parts = rest;
                    Cow::Borrowed(b)
                }
                Segments::Stream(reader) => match reader.next() {
                    Some(Ok(part)) => Cow::Owned(part),
                    Some(Err(e)) => {
                        self.fault = Some(e);
                        return false;
                    }
                    None => return false,
                },
            };
            if !block.is_empty() {
                self.bytes = block;
                self.offset = 0;
                return true;
            }
        }
    }
    #[inline]
    fn peek(&mut self, n: usize) -> usize {
        while self.available < n {
            if let Some(v) = self.tail().first_chunk::<4>() {
                self.word |= (u32::from_le_bytes(*v) as u64) << self.available;
                self.offset += 4;
                self.available += 32;
            } else if let Some(&b) = self.tail().first() {
                self.word |= (b as u64) << self.available;
                self.offset += 1;
                self.available += 8;
            } else if !self.next_segment() {
                break;
            }
        }
        self.word as usize & ((1 << n) - 1)
    }
    #[inline]
    fn get(&mut self, n: usize) -> Result<usize> {
        let x = self.peek(n);
        if self.available < n {
            return Err(self.fault.unwrap_or("Truncated DEFLATE stream"));
        }
        self.word >>= n;
        self.available -= n;
        Ok(x)
    }
}

struct Huffman {
    width: usize,
    table: Vec<u16>,
}
impl Huffman {
    fn new(lengths: &[usize]) -> Result<Self> {
        let mut counts = [0usize; 16];
        let mut width = 0;
        for &n in lengths {
            if n > 15 {
                return Err("Invalid Huffman length");
            }
            if n != 0 {
                counts[n] += 1;
                width = width.max(n)
            }
        }
        let mut next = [0usize; 16];
        for i in 1..=width {
            next[i] = (next[i - 1] + counts[i - 1]) * 2;
            if next[i] + counts[i] > 1 << i {
                return Err("Oversubscribed Huffman tree");
            }
        }
        let mut table = vec![0u16; 1 << width];
        // Double the table one bit at a time. Each short code
        // already covers the correct slots in both halves, with no
        // scattered writes through a potentially 64 KiB table.
        for n in 1..=width {
            let half = 1 << (n - 1);
            table.copy_within(..half, half);
            if counts[n] == 0 {
                continue;
            }
            for (sym, &len) in lengths.iter().enumerate() {
                if len == n {
                    let code = next[n].reverse_bits() >> (usize::BITS - n as u32);
                    next[n] += 1;
                    table[code] = ((sym as u16) << 4) | n as u16;
                }
            }
        }
        Ok(Self { width, table })
    }
    #[inline]
    fn symbol(&self, input: &mut Bits<'_>) -> Result<usize> {
        let entry = self.table[input.peek(self.width)] as usize;
        let bits = entry & 15;
        if bits == 0 {
            return Err("Invalid Huffman code");
        }
        if input.available < bits {
            return Err("Truncated DEFLATE stream");
        }
        input.word >>= bits;
        input.available -= bits;
        Ok(entry >> 4)
    }
}

fn fixed() -> (Huffman, Huffman) {
    let mut ll = [8usize; 288];
    ll[144..256].fill(9);
    ll[256..280].fill(7);
    (Huffman::new(&ll).unwrap(), Huffman::new(&[5; 32]).unwrap())
}

fn dynamic(input: &mut Bits<'_>) -> Result<(Huffman, Huffman)> {
    let nlit = input.get(5)? + 257;
    let ndist = input.get(5)? + 1;
    let nc = input.get(4)? + 4;
    if nlit > 286 {
        return Err("Invalid alphabet size");
    }
    let mut lens = [0usize; 19];
    for &i in &[
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ][..nc]
    {
        lens[i] = input.get(3)?
    }
    let cl = Huffman::new(&lens)?;
    let mut result = Vec::with_capacity(nlit + ndist);
    while result.len() < nlit + ndist {
        let (n, length) = match cl.symbol(input)? {
            16 => (
                input.get(2)? + 3,
                *result.last().ok_or("Missing code to repeat")?,
            ),
            17 => (input.get(3)? + 3, 0),
            18 => (input.get(7)? + 11, 0),
            x => (1, x),
        };
        if result.len() + n > nlit + ndist {
            return Err("Overlong Huffman alphabet");
        }
        result.resize(result.len() + n, length);
    }
    if result[256] == 0 {
        return Err("Missing DEFLATE block end");
    }
    Ok((
        Huffman::new(&result[..nlit])?,
        Huffman::new(&result[nlit..])?,
    ))
}

pub(super) const LENGTHS: [usize; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
pub(super) const DISTANCES: [usize; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];

type Consumer<'a> = dyn FnMut(&[u8]) -> Result<()> + 'a;
/// A PNG consumer processes the prefix immediately. Keep exactly the
/// maximum possible backward distance as history for the next symbol.
/// Whole-buffer callers have no callback and never shift their output.
struct Window<'a> {
    remaining: usize,
    threshold: usize,
    emit: Option<&'a mut Consumer<'a>>,
}
impl Window<'_> {
    fn deliver(&mut self, out: &mut Vec<u8>) -> Result<()> {
        let Some(emit) = self.emit.as_mut() else {
            return Ok(());
        };
        let n = out.len() - 32768;
        emit(&out[..n])?;
        self.remaining -= n;
        out.copy_within(n.., 0);
        out.truncate(32768);
        Ok(())
    }
}

#[inline]
fn repeat(out: &mut Vec<u8>, distance: usize, length: usize) -> Result<()> {
    if distance > out.len() {
        return Err("Invalid DEFLATE back-reference");
    }
    let offset = out.len() - distance;
    if length <= distance {
        out.extend_from_within(offset..offset + length)
    } else if distance == 1 {
        out.resize(out.len() + length, out[offset])
    } else {
        let mut remaining = length;
        while remaining > 0 {
            let n = remaining.min(out.len() - offset);
            out.extend_from_within(offset..offset + n);
            remaining -= n;
        }
    }

    Ok(())
}

/// A complete length/distance pair needs at most 15+5+15+13 bits and
/// emits at most 258 bytes. With both margins secured we can service each
/// pair from one register, without refilling between the two codes.
fn fast(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    end: usize,
) -> Result<bool> {
    let (lit, dist) = (&trees.0.table, &trees.1.table);
    let (lm, dm) = (lit.len() - 1, dist.len() - 1);
    // A short code has the same entry for every high-bit suffix.
    // Keep the common lookups inside a 2 KiB prefix of the table.
    let small_mask = lm.min(1023);
    let mut word = input.word;
    let mut have = input.available;
    let mut bytes = input.tail();
    let initial = bytes.len();
    let mut done = false;
    while out.len() <= end && bytes.len() >= 8 {
        // Load up to the last whole byte that fits. Lookahead in the
        // high bits overlaps the start of the next refill and is masked
        // off on exit. There are now 56..=63 usable bits.
        let n = (63 - have) >> 3;
        word |= u64::from_le_bytes(bytes[..8].try_into().unwrap()) << have;
        bytes = &bytes[n..];
        have |= 56;
        let root = lit[word as usize & small_mask] as usize;
        let e = if root == 0 || (root & 15) > 10 {
            lit[word as usize & lm] as usize
        } else {
            root
        };
        if e == 0 {
            return Err("Invalid Huffman code");
        }
        word >>= e & 15;
        have -= e & 15;
        let v = e >> 4;
        if v < 256 {
            out.push(v as u8);
            for _ in 0..2 {
                let pair = lit[word as usize & small_mask] as usize;
                if !(1..4096).contains(&pair) || (pair & 15) > 10 {
                    break;
                }
                out.push((pair >> 4) as u8);
                word >>= pair & 15;
                have -= pair & 15;
            }
            continue;
        }
        if v == 256 {
            done = true;
            break;
        }
        let i = v - 257;
        let extra = if i == 28 {
            0
        } else {
            (i / 4).saturating_sub(1)
        };
        let len =
            *LENGTHS.get(i).ok_or("Invalid DEFLATE symbol")? + (word as usize & ((1 << extra) - 1));
        word >>= extra;
        have -= extra;
        let d = dist[word as usize & dm] as usize;
        if d == 0 {
            return Err("Invalid Huffman code");
        }
        let j = d >> 4;
        word >>= d & 15;
        have -= d & 15;
        let extra = (j / 2).saturating_sub(1);
        let distance = *DISTANCES.get(j).ok_or("Invalid distance code")?
            + (word as usize & ((1 << extra) - 1));
        word >>= extra;
        have -= extra;
        repeat(out, distance, len)?;
    }
    let used = initial - bytes.len();
    input.available = have;
    input.word = word & ((1u64 << have) - 1);
    input.offset += used;
    Ok(done)
}

fn compressed(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    window: &mut Window<'_>,
) -> Result<()> {
    loop {
        if out.len() >= window.threshold {
            window.deliver(out)?;
        }
        let max = window.remaining;
        let limit = max.min(window.threshold);
        if limit - out.len() >= 258
            && input.tail().len() >= 8
            && fast(input, out, trees, limit - 258)?
        {
            return Ok(());
        }
        let symbol = trees.0.symbol(input)?;
        match symbol {
            0..=255 => {
                if out.len() >= max {
                    return Err("DEFLATE output limit exceeded");
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let i = symbol - 257;
                let length = LENGTHS[i]
                    + input.get(if i == 28 {
                        0
                    } else {
                        (i / 4).saturating_sub(1)
                    })?;
                let j = trees.1.symbol(input)?;
                let distance = *DISTANCES.get(j).ok_or("Invalid distance code")?
                    + input.get((j / 2).saturating_sub(1))?;
                if length > max - out.len() {
                    return Err("DEFLATE output limit exceeded");
                }
                repeat(out, distance, length)?;
            }
            _ => return Err("Invalid DEFLATE symbol"),
        }
    }
}

pub fn raw(bytes: &[u8], max: usize) -> Result<Vec<u8>> {
    inflate(&mut Bits::new(bytes), max, None, &|| false)
}
fn inflate<'a>(
    input: &mut Bits<'_>,
    max: usize,
    emit: Option<&'a mut Consumer<'a>>,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    let streaming = emit.is_some();
    let mut window = Window {
        remaining: max,
        threshold: if streaming { 65536 } else { usize::MAX },
        emit,
    };
    let mut out = Vec::with_capacity(max.min(if streaming { 65536 + 258 } else { 65536 }));
    let mut fixed_table = None;
    for block in 0..65536 {
        if block % 32 == 0 && stop() {
            return Err("Image decoding cancelled");
        }
        if out.len() >= window.threshold {
            window.deliver(&mut out)?;
        }
        let last = input.get(1)? != 0;
        match input.get(2)? {
            0 => {
                input.get(input.available % 8)?;
                let n = input.get(16)?;
                if input.get(16)? != n ^ 65535 {
                    return Err("Bad stored block length");
                }
                if n > window.remaining - out.len() {
                    return Err("DEFLATE output limit exceeded");
                }
                let mut left = n;
                while input.available >= 8 && left > 0 {
                    out.push(input.get(8)? as u8);
                    left -= 1;
                }
                while left > 0 {
                    if input.tail().is_empty() && !input.next_segment() {
                        return Err("Truncated stored block");
                    }
                    let n = left.min(input.tail().len());
                    out.extend_from_slice(&input.tail()[..n]);
                    input.offset += n;
                    left -= n;
                }
            }
            1 => compressed(
                input,
                &mut out,
                fixed_table.get_or_insert_with(fixed),
                &mut window,
            )?,
            2 => {
                let trees = dynamic(input)?;
                compressed(input, &mut out, &trees, &mut window)?
            }
            _ => return Err("Reserved DEFLATE block type"),
        }
        if last {
            return Ok(out);
        }
    }
    Err("Too many DEFLATE blocks")
}

fn header(first: u8, second: u8) -> Result<()> {
    if first & 15 != 8
        || first >> 4 > 7
        || second & 32 != 0
        || !u16::from_be_bytes([first, second]).is_multiple_of(31)
    {
        Err("Bad zlib header")
    } else {
        Ok(())
    }
}

pub(super) fn adler32(seed: u32, data: &[u8]) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if data.len() >= 128 && std::is_x86_feature_detected!("avx2") {
        // SAFETY: the CPU supports the instructions in this path.
        return unsafe { checksum::adler(seed, data) };
    }
    adler_portable(seed, data)
}
fn adler_portable(seed: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = (seed & 65535, seed >> 16);
    for block in data.chunks(5552) {
        let (groups, tail) = block.as_chunks::<16>();
        for chunk in groups {
            let mut total = 0;
            let mut weighted = 0;
            for (i, &v) in chunk.iter().enumerate() {
                total += v as u32;
                weighted += (16 - i as u32) * v as u32;
            }
            b += 16 * a + weighted;
            a += total;
        }
        for &byte in tail {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}
pub fn zlib(bytes: &[u8], max: usize) -> Result<Vec<u8>> {
    if bytes.len() < 6 {
        return Err("Bad zlib header");
    }
    header(bytes[0], bytes[1])?;
    let end = bytes.len() - 4;
    let result = raw(&bytes[2..end], max)?;
    let checksum = u32::from_be_bytes(bytes[end..].try_into().unwrap());
    if adler32(1, &result) != checksum {
        return Err("Bad zlib checksum");
    }
    Ok(result)
}

/// Inflate a single zlib stream distributed over discontiguous PNG
/// chunks. A segment boundary can be inside the header, code or checksum.
pub(super) fn zlib_segments(
    parts: Segments<'_>,
    size: usize,
    stop: &dyn Fn() -> bool,
    mut emit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let mut input = Bits {
        parts,
        ..Bits::new(&[])
    };
    header(input.get(8)? as u8, input.get(8)? as u8)?;
    let mut checksum = 1;
    let mut seen = 0;
    let mut accept = |bytes: &[u8]| {
        if stop() {
            return Err("Image decoding cancelled");
        }
        checksum = adler32(checksum, bytes);
        seen += bytes.len();
        emit(bytes)
    };
    // A chunk CRC error stops the byte source. Report the original
    // failure instead of the secondary error from running out of bits.
    let tail =
        inflate(&mut input, size, Some(&mut accept), stop).map_err(|e| input.fault.unwrap_or(e))?;
    accept(&tail)?;
    if seen != size {
        return Err("Incomplete PNG raster");
    }
    input.get(input.available % 8)?;
    let mut expected = 0u32;
    for _ in 0..4 {
        expected = (expected << 8) | input.get(8)? as u32;
    }
    if checksum != expected
        || input.available > 0
        || !input.tail().is_empty()
        || input.next_segment()
    {
        return Err("Bad zlib checksum");
    }
    if let Some(e) = input.fault {
        return Err(e);
    }
    Ok(())
}

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut n = 0;
        while n < 8 {
            c = if c & 1 != 0 {
                0xedb88320 ^ (c >> 1)
            } else {
                c >> 1
            };
            n += 1
        }
        table[i] = c;
        i += 1;
    }
    table
}
pub fn crc32(data: &[u8]) -> u32 {
    !crc_update(!0, data)
}
// Slicing by eight keeps the dependency chain short on large IDATs.
const fn crc_tables() -> [[u32; 256]; 8] {
    let mut t = [crc_table(); 8];
    let mut n = 1;
    while n < 8 {
        let mut i = 0;
        while i < 256 {
            let prev = t[n - 1][i];
            t[n][i] = (prev >> 8) ^ t[0][prev as u8 as usize];
            i += 1;
        }
        n += 1;
    }
    t
}
pub(crate) fn crc_update(crc: u32, data: &[u8]) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if data.len() >= 128 && std::is_x86_feature_detected!("pclmulqdq") {
        // SAFETY: PCLMULQDQ and its SSE2 prerequisite are available.
        return unsafe { checksum::crc(crc, data) };
    }
    crc_portable(crc, data)
}
fn crc_portable(mut crc: u32, data: &[u8]) -> u32 {
    static T: [[u32; 256]; 8] = crc_tables();
    let (chunks, tail) = data.as_chunks::<8>();
    for &chunk in chunks {
        let p = (u64::from_le_bytes(chunk) ^ crc as u64).to_le_bytes();
        crc = T[7][p[0] as usize]
            ^ T[6][p[1] as usize]
            ^ T[5][p[2] as usize]
            ^ T[4][p[3] as usize]
            ^ T[3][p[4] as usize]
            ^ T[2][p[5] as usize]
            ^ T[1][p[6] as usize]
            ^ T[0][p[7] as usize];
    }
    tail.iter()
        .fold(crc, |crc, &b| T[0][((crc as u8) ^ b) as usize] ^ (crc >> 8))
}
pub(super) fn crc32_checked(data: &[u8], stop: &dyn Fn() -> bool) -> Result<u32> {
    let mut value = !0;
    for block in data.chunks(65536) {
        if stop() {
            return Err("Image decoding cancelled");
        }
        value = crc_update(value, block);
    }
    Ok(!value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checksums_and_caps() {
        let hello = [120, 156, 203, 72, 205, 201, 201, 7, 0, 6, 44, 2, 21];
        assert_eq!(zlib(&hello, 5).unwrap(), b"hello");
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
        assert!(zlib(&hello, 4).is_err());
        for i in 0..hello.len() {
            assert!(zlib(&hello[..i], 32).is_err())
        }
        assert_eq!(raw(&[1, 3, 0, 252, 255, 97, 98, 99], 3).unwrap(), b"abc");
        assert!(raw(&[7], 10).is_err());
    }
    #[test]
    fn wide_table_keeps_short_code_aliases_and_holes() {
        let lengths = [1, 3, 4, 9, 10, 11, 15];
        let codes = Huffman::new(&lengths).unwrap();
        for (i, &n) in lengths.iter().enumerate() {
            let entry = ((i as u16) << 4) | n as u16;
            assert_eq!(
                codes.table.iter().filter(|&&v| v == entry).count(),
                1 << (15 - n)
            );
        }
        for (word, &e) in codes.table.iter().enumerate() {
            if (1..=10).contains(&(e & 15)) {
                assert_eq!(codes.table[word & 1023], e);
            }
        }
        assert_eq!(codes.table[32767], 0);
        assert!(Huffman::new(&[1, 1, 2]).is_err());
    }
    #[test]
    fn hostile_bytes_never_escape_bounds() {
        let mut state = 504381u64;
        for i in 0..2000 {
            let mut bytes = vec![0u8; 1 + i % 160];
            for b in &mut bytes {
                state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
                *b = (state >> 40) as u8;
            }
            if let Ok(out) = raw(&bytes, 1000) {
                assert!(out.len() <= 1000)
            }
        }
    }
}

#[cfg(test)]
mod segment_tests {
    use super::*;
    use crate::formats::deflate::Zlib;

    #[test]
    fn segmented_inflate_flushes_bounded_history_and_checks_the_trailer() {
        let mut seed = 1729u32;
        let bytes: Vec<u8> = (0..400_019)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if i % 100_000 < 35000 {
                    (i % 13) as u8
                } else {
                    (seed >> 24) as u8
                }
            })
            .collect();
        let mut writer = Zlib::default();
        let mut z = writer.feed(&bytes);
        z.extend(writer.finish());
        assert_eq!(zlib(&z, bytes.len()).unwrap(), bytes);
        for part in [1, 3, 11, 2049, 81920] {
            let slices: Vec<_> = z.chunks(part).collect();
            let mut n = 0;
            zlib_segments(Segments::Slices(&slices), bytes.len(), &|| false, |b| {
                assert!(b.len() <= 131072);
                assert_eq!(b, &bytes[n..n + b.len()]);
                n += b.len();
                Ok(())
            })
            .unwrap();
            assert_eq!(n, bytes.len());
        }
        for limit in [bytes.len() - 1, bytes.len() + 1] {
            assert!(zlib_segments(Segments::Slices(&[&z]), limit, &|| false, |_| Ok(())).is_err());
        }
        let stop = std::cell::Cell::new(false);
        assert_eq!(
            zlib_segments(Segments::Slices(&[&z]), bytes.len(), &|| stop.get(), |_| {
                stop.set(true);
                Ok(())
            }),
            Err("Image decoding cancelled")
        );
        *z.last_mut().unwrap() ^= 1;
        assert_eq!(
            zlib_segments(Segments::Slices(&[&z]), bytes.len(), &|| false, |_| Ok(())),
            Err("Bad zlib checksum")
        );
    }
}
