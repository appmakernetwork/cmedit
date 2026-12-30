//! RFC 1951 DEFLATE with a caller-supplied output limit. The lookup tables
//! store a symbol and its bit count. Incomplete trees leave explicit holes.
type Result<T> = std::result::Result<T, &'static str>;

use std::{borrow::Cow, sync::OnceLock};
#[cfg(test)]
mod boundaries;
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
mod checksum;
#[cfg(test)]
#[path = "../../tests/original/inflate.rs"]
pub(crate) mod original;
#[cfg(test)]
mod parity;
mod prefix;

/// Refill a single owned input buffer. False is EOF. An empty segment
/// (for example a zero-length IDAT chunk) need not end the stream.
type Source<'a> = dyn FnMut(&mut Vec<u8>) -> Result<bool> + Send + 'a;

/// A consumer borrows chunks of an in-memory file or receives one
/// bounded block at a time from the file driver.
pub(crate) enum Segments<'a> {
    Slices(&'a [&'a [u8]]),
    Stream(Box<Source<'a>>),
}

struct Bits<'a> {
    bytes: Cow<'a, [u8]>,
    offset: usize,
    parts: Segments<'a>,
    member: Option<(&'a mut dyn std::io::Read, usize)>,
    fault: Option<&'static str>,
    word: u64,
    available: usize,
    // Whole-buffer zlib only. Fold the bytes just produced at each
    // cancellation checkpoint rather than rereading a cold output.
    checksum: Option<(u32, usize)>,
}
impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes: Cow::Borrowed(bytes),
            offset: 0,
            parts: Segments::Slices(&[]),
            member: None,
            fault: None,
            word: 0,
            available: 0,
            checksum: None,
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
        if let Some((reader, left)) = &mut self.member {
            if *left == 0 {
                return false;
            }
            let block = self.bytes.to_mut();
            block.resize((*left).min(64 * 1024), 0);
            if reader.read_exact(block).is_err() {
                self.fault = Some("Truncated ZIP data");
                return false;
            }
            *left -= block.len();
            self.offset = 0;
            return true;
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
                Segments::Stream(reader) => {
                    let buf = self.bytes.to_mut();
                    self.offset = 0;
                    match reader(buf) {
                        Ok(true) if buf.is_empty() => continue,
                        Ok(true) => return true,
                        Ok(false) => (),
                        Err(e) => self.fault = Some(e),
                    }
                    buf.clear();
                    self.parts = Segments::Slices(&[]);
                    return false;
                }
            };
            if !block.is_empty() {
                self.bytes = block;
                self.offset = 0;
                return true;
            }
        }
    }
    // Stored data starts at a byte boundary, possibly with a few
    // bytes already buffered by a previous Huffman or header read.
    fn copy_stored(&mut self, out: &mut Vec<u8>, mut left: usize) -> Result<()> {
        while self.available >= 8 && left > 0 {
            out.push(self.get(8)? as u8);
            left -= 1;
        }
        while left > 0 {
            if self.tail().is_empty() && !self.next_segment() {
                return Err("Truncated stored block");
            }
            let n = left.min(self.tail().len());
            out.extend_from_slice(&self.tail()[..n]);
            self.offset += n;
            left -= n;
        }
        Ok(())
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

const PREFIX_BITS: usize = 12;
const PREFIX_SIZE: usize = 1 << PREFIX_BITS;
// LINK marks a root entry that needs up to three more bits. A zero
// entry at either level is an invalid code.
const LINK: u16 = 0x8000;
const SUB_SIZE: usize = 1 << (15 - PREFIX_BITS);

struct Huffman {
    pairs: Option<Box<prefix::Cache>>,
    byte_literals: bool,
    width: usize,
    mask: usize,
    table: Vec<u16>,
}
impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self> {
        if lengths.len() > 288 {
            return Err("Invalid alphabet size");
        }
        let mut counts = [0usize; 16];
        let mut width = 0;
        for &n in lengths {
            let n = n as usize;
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
        // Bucket symbols once, preserving canonical order within each
        // length. The largest alphabet is the 288-symbol fixed tree.
        let mut offsets = [0usize; 16];
        for n in 1..=width {
            offsets[n] = offsets[n - 1] + counts[n - 1];
        }
        let mut symbols = [0u16; 288];
        let mut short = false;
        let mut literal_prefixes = 0;
        for (sym, &n) in lengths.iter().enumerate() {
            let n = n as usize;
            if n != 0 {
                symbols[offsets[n]] = (sym as u16) << 4 | n as u16;
                offsets[n] += 1;
                if sym < 256 {
                    short |= n <= 5;
                    literal_prefixes += 128 >> n;
                }
            }
        }
        // A short root plus an eight-entry subtable per long prefix.
        // Canonical codes longer than the root occupy consecutive
        // prefixes, even in incomplete trees. Count their 15-bit slots.
        let root = width.min(PREFIX_BITS);
        let mask = (1 << root) - 1;
        let long: usize = (root + 1..=width).map(|n| counts[n] << (15 - n)).sum();
        let mut offset = 1 << root;
        // Cache literal pairs if at least 80/128 seven-bit prefixes
        // are literals and one needs at most five bits. Also cache
        // short copies when any common length takes four bits or less.
        let copies = lengths
            .get(257..)
            .is_some_and(|v| v.iter().take(8).any(|n| (1..=4).contains(n)));
        let mut pairs = (lengths.len() > 256 && (short && literal_prefixes >= 80 || copies))
            .then(prefix::Cache::new);
        let mut table = vec![0u16; offset + long.next_multiple_of(SUB_SIZE)];
        // Double the table one bit at a time. Each short code already
        // covers the correct slots in both halves.
        for n in 1..=root {
            let half = 1 << (n - 1);
            table.copy_within(..half, half);
            for &entry in &symbols[offsets[n - 1]..offsets[n]] {
                let code = next[n].reverse_bits() >> (usize::BITS - n as u32);
                next[n] += 1;
                table[code] = entry;
                if let Some(pairs) = &mut pairs {
                    pairs.add((entry >> 4) as usize, code, n);
                }
            }
        }
        for n in root + 1..=width {
            for &entry in &symbols[offsets[n - 1]..offsets[n]] {
                let code = next[n].reverse_bits() >> (usize::BITS - n as u32);
                next[n] += 1;
                let prefix = code & mask;
                if table[prefix] == 0 {
                    // At most 288 subtables, so the offset fits in 15 bits.
                    table[prefix] = LINK | offset as u16;
                    offset += SUB_SIZE;
                }
                let start = (table[prefix] & !LINK) as usize;
                for i in ((code >> root)..SUB_SIZE).step_by(1 << (n - root)) {
                    table[start + i] = entry;
                }
            }
        }
        debug_assert_eq!(offset, table.len());
        Ok(Self {
            width,
            mask,
            table,
            pairs,
            byte_literals: width == 9 && counts[8] >= 128,
        })
    }
    #[inline(always)]
    fn lookup(&self, word: usize) -> usize {
        let entry = self.table[word & self.mask];
        if entry < LINK {
            return entry as usize;
        }
        let suffix = (word >> PREFIX_BITS) & (SUB_SIZE - 1);
        self.table[(entry & !LINK) as usize + suffix] as usize
    }
    #[inline]
    fn symbol(&self, input: &mut Bits<'_>) -> Result<usize> {
        let entry = self.lookup(input.peek(self.width));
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

fn fixed() -> &'static (Huffman, Huffman) {
    static TABLES: OnceLock<(Huffman, Huffman)> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut ll = [8u8; 288];
        ll[144..256].fill(9);
        ll[256..280].fill(7);
        (Huffman::new(&ll).unwrap(), Huffman::new(&[5; 32]).unwrap())
    })
}

fn dynamic(input: &mut Bits<'_>) -> Result<(Huffman, Huffman)> {
    let nlit = input.get(5)? + 257;
    let ndist = input.get(5)? + 1;
    let nc = input.get(4)? + 4;
    if nlit > 286 {
        return Err("Invalid alphabet size");
    }
    let mut lens = [0u8; 19];
    for &i in &[
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ][..nc]
    {
        lens[i] = input.get(3)? as u8
    }
    let cl = Huffman::new(&lens)?;
    let mut result = [0; 286 + 32];
    let mut used = 0;
    while used < nlit + ndist {
        let (n, length) = match cl.symbol(input)? {
            16 => (
                input.get(2)? + 3,
                *result[..used].last().ok_or("Missing code to repeat")?,
            ),
            17 => (input.get(3)? + 3, 0),
            18 => (input.get(7)? + 11, 0),
            x => (1, x as u8),
        };
        if used + n > nlit + ndist {
            return Err("Overlong Huffman alphabet");
        }
        result[used..used + n].fill(length);
        used += n;
    }
    if result[256] == 0 {
        return Err("Missing DEFLATE block end");
    }
    Ok((
        Huffman::new(&result[..nlit])?,
        Huffman::new(&result[nlit..used])?,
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
/// A PNG consumer processes the prefix immediately. Keep the maximum
/// backward distance plus any part of a match crossing the boundary.
/// Whole-buffer callers have no callback and never shift their output.
struct Window<'a> {
    remaining: usize,
    threshold: usize,
    emit: Option<&'a mut Consumer<'a>>,
    stop: &'a dyn Fn() -> bool,
    #[cfg(test)]
    // Drive the same block loop through arbitrary output checkpoints.
    step: Option<&'a mut dyn FnMut(usize) -> usize>,
}
const CANCEL_INTERVAL: usize = 256 * 1024;
impl Window<'_> {
    fn deliver(&mut self, input: &mut Bits<'_>, out: &mut Vec<u8>) -> Result<()> {
        #[cfg(test)]
        if let Some(step) = &mut self.step {
            self.threshold = step(out.len());
            return Ok(());
        }
        let Some(emit) = self.emit.as_mut() else {
            // A single Huffman block can expand to an entire scanned
            // page. Poll between bounded batches without shifting history.
            if (self.stop)() {
                return Err("Image decoding cancelled");
            }
            if let Some((sum, seen)) = &mut input.checksum {
                *sum = adler32(*sum, &out[*seen..]);
                *seen = out.len();
            }
            self.threshold = out.len().saturating_add(CANCEL_INTERVAL);
            return Ok(());
        };
        let n = self.threshold - 32768;
        emit(&out[..n])?;
        self.remaining -= n;
        out.copy_within(n.., 0);
        out.truncate(out.len() - n);
        Ok(())
    }
}

// Vec's automatic doubling can reserve well past the caller's cap. Grow
// explicitly at symbol / stored-block boundaries and keep the fast loop
// inside both the checked logical limit and the current allocation.
#[inline]
fn reserve(out: &mut Vec<u8>, additional: usize, limit: usize) -> Result<()> {
    if additional > limit - out.len() {
        return Err("DEFLATE output limit exceeded");
    }
    if additional > out.capacity() - out.len() {
        let target = out
            .capacity()
            .saturating_mul(2)
            .max(out.len() + additional)
            .min(limit);
        out.try_reserve_exact(target - out.len())
            .map_err(|_| "DEFLATE allocation failed")?;
    }
    Ok(())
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
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("bmi2") {
        // SAFETY: the processor supports variable, independent shifts.
        return unsafe { bmi2(input, out, trees, end) };
    }
    dispatch(input, out, trees, end)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "bmi2")]
fn bmi2(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    end: usize,
) -> Result<bool> {
    dispatch(input, out, trees, end)
}
#[inline(always)]
fn dispatch(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    end: usize,
) -> Result<bool> {
    if trees.0.pairs.is_some() && input.tail().len() >= 1024 {
        decode::<true>(input, out, trees, end)
    } else {
        decode::<false>(input, out, trees, end)
    }
}
#[inline(always)]
fn decode<const PACK: bool>(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    end: usize,
) -> Result<bool> {
    let lit = &trees.0.table;
    let lm = trees.0.mask;
    let pairs = if PACK {
        Some(trees.0.pairs.as_ref().unwrap().entries(&trees.0, &trees.1))
    } else {
        None
    };
    let mut word = input.word;
    let mut have = input.available;
    let mut bytes = input.tail();
    let initial = bytes.len();
    let mut done = false;
    'decode: while out.len() <= end && bytes.len() >= 8 {
        // Load up to the last whole byte that fits. Lookahead in the
        // high bits overlaps the start of the next refill and is masked
        // off on exit. There are now 56..=63 usable bits.
        let n = 7 - ((have >> 3) & 7);
        word |= u64::from_le_bytes(bytes[..8].try_into().unwrap()) << have;
        bytes = &bytes[n..];
        have |= 56;
        let pair = if let Some(table) = pairs {
            match prefix::batch(table, &mut word, &mut have, out) {
                prefix::Token::Literals => continue,
                prefix::Token::Copy(distance, len) => Some((distance, len)),
                prefix::Token::Single => None,
            }
        } else {
            // Nearly incompressible blocks often use eight bits per
            // literal. Commit only complete, literal eight-bit codes.
            if trees.0.byte_literals {
                let lit = lit.first_chunk::<256>().unwrap();
                let b = word.to_le_bytes();
                let codes = [
                    lit[b[0] as usize],
                    lit[b[1] as usize],
                    lit[b[2] as usize],
                    lit[b[3] as usize],
                    lit[b[4] as usize],
                    lit[b[5] as usize],
                ];
                if codes.iter().all(|v| *v & 0xf00f == 8) {
                    out.extend_from_slice(&codes.map(|v| (v >> 4) as u8));
                    word >>= 48;
                    have -= 48;
                    continue;
                }
            }
            for i in 0..4 {
                let e = lit[word as usize & lm] as usize;
                if !(1..4096).contains(&e) {
                    if i > 0 {
                        continue 'decode;
                    }
                    break;
                }
                out.push((e >> 4) as u8);
                word >>= e & 15;
                have -= e & 15;
                if i == 3 {
                    continue 'decode;
                }
            }
            None
        };
        let (distance, len) = if let Some(pair) = pair {
            pair
        } else {
            let e = trees.0.lookup(word as usize);
            if e == 0 {
                return Err("Invalid Huffman code");
            }
            word >>= e & 15;
            have -= e & 15;
            let v = e >> 4;
            if v < 256 {
                out.push(v as u8);
                continue;
            }
            if v == 256 {
                done = true;
                break;
            }
            let i = v - 257;
            let len = if i < 8 {
                i + 3
            } else {
                let extra = if i == 28 {
                    0
                } else {
                    (i / 4).saturating_sub(1)
                };
                let len = *LENGTHS.get(i).ok_or("Invalid DEFLATE symbol")?
                    + (word as usize & ((1 << extra) - 1));
                word >>= extra;
                have -= extra;
                len
            };
            let d = trees.1.lookup(word as usize);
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
            (distance, len)
        };
        let pos = out.len();
        if (len <= 16) & (distance >= 16) & (distance <= pos) {
            // The source holds 16 initialized bytes and the
            // loop reserved at least 258 bytes of logical output space.
            let src = pos - distance;
            let bytes: [u8; 16] = out[src..src + 16].try_into().unwrap();
            out.extend_from_slice(&bytes);
            out.truncate(pos + len);
        } else {
            repeat(out, distance, len)?;
        }
    }
    let used = initial - bytes.len();
    input.available = have;
    input.word = word & ((1u64 << have) - 1);
    input.offset += used;
    Ok(done)
}

fn compressed<const FAST: bool, const PREFIX: bool>(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    window: &mut Window<'_>,
) -> Result<()> {
    let block_start = window.remaining - out.len();
    loop {
        if out.len() >= window.threshold {
            window.deliver(input, out)?;
        }
        let max = window.remaining;
        if PREFIX && out.len() == max {
            return Ok(());
        }
        // A match may start on the final byte before a flush. Streaming
        // windows reserve 258 bytes of slack for this case. Keep the same
        // logical size cap and flush before decoding another symbol.
        let limit = max.min(if window.emit.is_some() {
            window.threshold.saturating_add(257)
        } else {
            window.threshold
        });
        // Avoid building a prefix table for tiny or empty blocks.
        if FAST
            && limit - out.len() >= 258
            && (trees.0.pairs.is_none()
                || block_start - (max - out.len()) >= if trees.0.width < 6 { 2048 } else { 128 })
            && input.tail().len() >= 8
        {
            reserve(out, 258, max)?;
            let end = limit.min(out.capacity()) - 258;
            if fast(input, out, trees, end)? {
                return Ok(());
            }
            if out.len() >= window.threshold || (PREFIX && out.len() == max) {
                continue;
            }
        }
        let symbol = trees.0.symbol(input)?;
        match symbol {
            0..=255 => {
                reserve(out, 1, max)?;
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
                let length = if PREFIX {
                    length.min(max - out.len())
                } else {
                    length
                };
                reserve(out, length, max)?;
                repeat(out, distance, length)?;
            }
            _ => return Err("Invalid DEFLATE symbol"),
        }
    }
}

/// Decode a complete raw stream. Reject overflows and truncated streams.
/// ZIP and gzip members require this strict interface.
pub fn raw(bytes: &[u8], max: usize) -> Result<Vec<u8>> {
    raw_checked(bytes, max, &|| false)
}
pub(super) fn raw_checked(bytes: &[u8], max: usize, stop: &dyn Fn() -> bool) -> Result<Vec<u8>> {
    inflate::<true>(&mut Bits::new(bytes), max, None, stop)
}

/// A large ZIP member needs only one refill buffer beside its decoded
/// payload. Keep the borrowed archive reader on the requesting thread.
pub(super) fn member(
    reader: &mut impl std::io::Read,
    compressed: usize,
    max: usize,
) -> Result<Vec<u8>> {
    let mut input = Bits {
        member: Some((reader, compressed)),
        ..Bits::new(&[])
    };
    let out =
        inflate::<true>(&mut input, max, None, &|| false).map_err(|e| input.fault.unwrap_or(e))?;
    // raw() permits padding after the end marker, but the full compressed
    // extent must still exist, including when the file shrinks mid-read.
    while input.next_segment() {}
    if let Some(err) = input.fault {
        return Err(err);
    }
    Ok(out)
}

/// Best-effort raw DEFLATE, equivalent to inflateDyn. Return up to
/// `limit` bytes, stopping even inside a match or stored block. If the
/// stream is damaged after a usable prefix, return what was recovered.
/// Never use this as evidence that a complete file is valid.
/// Only the ported reference assertions use the recovery interfaces.
#[cfg(test)]
pub fn raw_prefix(bytes: &[u8], limit: usize) -> Result<Vec<u8>> {
    recover(bytes, limit, false)
}

/// Known-size raw DEFLATE, equivalent to inflate. Zero-fill missing
/// bytes at the end of a short stream but still reject malformed codes.
/// As with an image buffer, the caller must first validate `size`.
#[cfg(test)]
pub fn raw_fixed(bytes: &[u8], size: usize) -> Result<Vec<u8>> {
    recover(bytes, size, true)
}

#[cfg(test)]
fn recover(bytes: &[u8], limit: usize, pad: bool) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(limit.min(65536));
    let window = Window {
        remaining: limit,
        threshold: CANCEL_INTERVAL,
        emit: None,
        stop: &|| false,
        #[cfg(test)]
        step: None,
    };
    let result = inflate_blocks::<true, true>(&mut Bits::new(bytes), &mut out, window);
    if pad {
        result?;
        out.try_reserve_exact(limit - out.len())
            .map_err(|_| "DEFLATE allocation failed")?;
        out.resize(limit, 0);
    } else if out.is_empty() {
        result?;
    }
    Ok(out)
}

fn inflate<'a, const FAST: bool>(
    input: &mut Bits<'_>,
    max: usize,
    emit: Option<&'a mut Consumer<'a>>,
    stop: &'a dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    let streaming = emit.is_some();
    let window = Window {
        remaining: max,
        threshold: if streaming { 65536 } else { CANCEL_INTERVAL },
        emit,
        stop,
        #[cfg(test)]
        step: None,
    };
    // A PDF stream's limit can be 64 MiB even for a tiny content object.
    // Use a bounded hint from actual input, never the declared size alone.
    let hint = if streaming {
        65536 + 258
    } else if let Some((_, compressed)) = &input.member {
        // ZIP validated both sizes and the data extent before entry.
        *compressed
    } else {
        input.tail().len().saturating_mul(3).clamp(1024, 48 * 1024)
    };
    let mut out = Vec::with_capacity(max.min(hint));
    inflate_blocks::<FAST, false>(input, &mut out, window)?;
    Ok(out)
}

// Keep the destination available on error. Only the explicit recovery
// interfaces stop at a prefix. Strict decoders require the end marker.
fn inflate_blocks<const FAST: bool, const PREFIX: bool>(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    mut window: Window<'_>,
) -> Result<()> {
    for block in 0..65536 {
        if block % 32 == 0 && (window.stop)() {
            return Err("Image decoding cancelled");
        }
        if out.len() >= window.threshold {
            window.deliver(input, out)?;
        }
        if PREFIX
            && (out.len() == window.remaining
                || input.available == 0 && input.tail().is_empty() && !input.next_segment())
        {
            return Ok(());
        }
        let last = input.get(1)? != 0;
        match input.get(2)? {
            0 => {
                input.get(input.available % 8)?;
                let n = input.get(16)?;
                if input.get(16)? != n ^ 65535 {
                    return Err("Bad stored block length");
                }
                let room = window.remaining - out.len();
                if !PREFIX && n > room {
                    return Err("DEFLATE output limit exceeded");
                }
                // Check the whole block first. Split only for streaming
                // consumers so a stored block cannot double the window.
                let mut left = n.min(room);
                while left > 0 {
                    let batch = if window.emit.is_some() {
                        left.min(window.threshold - out.len())
                    } else {
                        left
                    };
                    reserve(out, batch, window.remaining)?;
                    if let Err(e) = input.copy_stored(out, batch) {
                        return if PREFIX { Ok(()) } else { Err(e) };
                    }
                    left -= batch;
                    if left > 0 {
                        window.deliver(input, out)?;
                    }
                }
            }
            1 => compressed::<FAST, PREFIX>(input, out, fixed(), &mut window)?,
            2 => {
                let trees = dynamic(input)?;
                compressed::<FAST, PREFIX>(input, out, &trees, &mut window)?
            }
            _ => return Err("Reserved DEFLATE block type"),
        }
        if last {
            return Ok(());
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
    zlib_with_cancel(bytes, max, &|| false)
}
pub(super) fn zlib_with_cancel(
    bytes: &[u8],
    max: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<u8>> {
    zlib_checked(bytes, max, stop, None)
}

/// A few document producers finish a stream with the untouched Adler
/// seed. Content streams may opt into read-only recovery with a warning.
/// No other consumer, including object, font and image streams, opts in.
pub(super) fn zlib_checked(
    bytes: &[u8],
    max: usize,
    stop: &dyn Fn() -> bool,
    unverified: Option<&mut bool>,
) -> Result<Vec<u8>> {
    if bytes.len() < 6 {
        return Err("Bad zlib header");
    }
    header(bytes[0], bytes[1])?;
    let end = bytes.len() - 4;
    let mut bits = Bits::new(&bytes[2..end]);
    bits.checksum = Some((1, 0));
    let result = inflate::<true>(&mut bits, max, None, stop)?;
    let checksum = u32::from_be_bytes(bytes[end..].try_into().unwrap());
    let (sum, seen) = bits.checksum.unwrap();
    if adler32(sum, &result[seen..]) != checksum {
        if let Some(flag) = unverified
            && checksum == 1
            && bits.available < 8
            && bits.tail().is_empty()
        {
            *flag = true;
        } else {
            return Err("Bad zlib checksum");
        }
    }
    Ok(result)
}

/// Inflate a single zlib stream distributed over discontiguous PNG
/// chunks. A segment boundary can be inside the header, code or checksum.
pub(super) fn zlib_segments(
    parts: Segments<'_>,
    size: usize,
    stop: &dyn Fn() -> bool,
    missing_crcs: bool,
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
    let tail = inflate::<true>(&mut input, size, Some(&mut accept), stop)
        .map_err(|e| input.fault.unwrap_or(e))?;
    accept(&tail)?;
    if seen != size {
        return Err("Incomplete PNG raster");
    }
    input.get(input.available % 8)?;
    let mut expected = 0u32;
    for _ in 0..4 {
        expected = (expected << 8) | input.get(8)? as u32;
    }
    if checksum != expected && !(missing_crcs && expected == 0)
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
pub(super) fn fast_crc() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::is_x86_feature_detected!("pclmulqdq")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
    }
}
pub(crate) fn crc_update(crc: u32, data: &[u8]) -> u32 {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if data.len() >= 128 && fast_crc() {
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
    fn packed_literals_accept_only_complete_codes_in_the_prefix() {
        let mut lengths = [0; 286];
        for (i, n) in [1, 2, 3, 5, 7, 9, 12, 13, 14, 15].into_iter().enumerate() {
            lengths[i] = n;
        }
        lengths[256] = 10;
        lengths[285] = 11;
        let h = Huffman::new(&lengths).unwrap();
        let no_distance = Huffman::new(&[]).unwrap();
        let entries = h.pairs.as_ref().unwrap().entries(&h, &no_distance);
        for (prefix, &entry) in entries.iter().enumerate() {
            let mut bits = Bits::new(&[]);
            bits.word = prefix as u64;
            bits.available = PREFIX_BITS;
            let mut want = Vec::new();
            let mut used = 0;
            for _ in 0..2 {
                let Ok(v) = h.symbol(&mut bits) else {
                    break;
                };
                if v >= 256 {
                    break;
                }
                used = PREFIX_BITS - bits.available;
                want.push(v as u8);
            }
            assert_eq!((entry & 15) as usize, used);
            if want.is_empty() {
                assert_eq!(entry, 0);
            } else {
                let got = ((entry >> 8) as u16).to_le_bytes();
                if want.len() == 1 {
                    // The batch combines slots with OR. A spare byte
                    // must leave the next slot's first byte untouched.
                    assert_eq!(got[1], 0);
                }
                assert_eq!(&got[..((entry >> 6) & 3) as usize], want);
            }
        }
    }
    #[test]
    fn paired_and_single_symbol_paths_agree_on_boundaries_and_damage() {
        // zlib, level 6, raw DEFLATE and Z_HUFFMAN_ONLY, "ABAABB"
        // repeated 1,024 times. The two literal lengths are one and
        // two bits. Exercise the literal path without LZ77 references.
        let mut short = vec![5, 193, 1, 1, 0, 0, 0, 128, 144, 109, 249, 63, 42];
        short.extend([82, 164, 72, 145, 34, 69, 138, 20, 41].repeat(128));
        short.push(6);
        let text = b"ABAABB".repeat(1024);
        let pattern = b"abcdefghijklm01234567890".repeat(256);
        let data = crate::formats::deflate::graphics(&pattern).unwrap();
        let mut encoder = crate::formats::deflate::Zlib::default();
        let mut fixed = encoder.feed(&pattern);
        fixed.extend(encoder.finish());
        for (bytes, expected) in [
            (&short[..], &text),
            (&data[2..data.len() - 4], &pattern),
            (&fixed[2..fixed.len() - 4], &pattern),
        ] {
            let n = expected.len();
            assert_eq!(raw(bytes, n).unwrap(), *expected);
            assert!(raw(bytes, n - 1).is_err());
            let compare = |src: &[u8], cap| {
                let slow = inflate::<false>(&mut Bits::new(src), cap, None, &|| false);
                assert_eq!(raw(src, cap).ok(), slow.ok(), "len {} cap {cap}", src.len());
            };
            for cap in [0, 1, 257, 258, 259, 385, 386, 400, n - 1, n, n + 1] {
                compare(bytes, cap);
                let prefix = &expected[..cap.min(n)];
                assert_eq!(raw_prefix(bytes, cap).unwrap(), prefix);
                let fixed = raw_fixed(bytes, cap).unwrap();
                assert_eq!(&fixed[..prefix.len()], prefix);
                assert!(fixed[prefix.len()..].iter().all(|&b| b == 0));
            }
            let mut work = bytes.to_vec();
            for i in (0..bytes.len()).step_by((bytes.len() / 128).max(1)) {
                compare(&bytes[..i], n);
                work[i] ^= 1 << (i % 8);
                compare(&work, n);
                work[i] = bytes[i];
            }
        }
    }
    #[test]
    fn strict_streams_and_partial_recovery_are_distinct() {
        let stored = [1, 4, 0, 251, 255, 1, 2, 3, 4];
        assert!(raw(&stored, 3).is_err());
        assert_eq!(raw_prefix(&stored, 3).unwrap(), [1, 2, 3]);
        assert_eq!(raw_fixed(&stored, 6).unwrap(), [1, 2, 3, 4, 0, 0]);
        assert_eq!(raw_fixed(&stored[..7], 4).unwrap(), [1, 2, 0, 0]);
        assert!(raw(&stored[..7], 4).is_err());
        let bad_tail = [0, 1, 0, 254, 255, 42, 7];
        assert!(raw(&bad_tail, 2).is_err());
        assert!(raw_fixed(&bad_tail, 2).is_err());
        assert_eq!(raw_prefix(&bad_tail, 2).unwrap(), [42]);
        assert!(raw_prefix(&[7], 2).is_err());
        assert!(raw_fixed(&[7], 2).is_err());
        assert_eq!(raw_prefix(&[7], 0).unwrap(), []);
    }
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
            let entry = (i << 4) | n as usize;
            assert_eq!(
                (0..32768)
                    .filter(|&word| codes.lookup(word) == entry)
                    .count(),
                1 << (15 - n)
            );
        }
        for word in 0..32768 {
            let e = codes.lookup(word);
            if (1..=10).contains(&(e & 15)) {
                assert_eq!(codes.lookup(word & 1023), e);
            }
        }
        assert_eq!(codes.lookup(32767), 0);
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
    fn document_decode_can_stop_before_the_next_block_poll() {
        let bytes = vec![b'A'; CANCEL_INTERVAL + 65536];
        let mut writer = Zlib::default();
        let mut z = writer.feed(&bytes);
        z.extend(writer.finish());
        let started = std::cell::Cell::new(false);
        assert_eq!(
            zlib_with_cancel(&z, bytes.len(), &|| started.replace(true)),
            Err("Image decoding cancelled")
        );
        assert_eq!(zlib(&z, bytes.len()).unwrap(), bytes);
    }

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
            zlib_segments(
                Segments::Slices(&slices),
                bytes.len(),
                &|| false,
                false,
                |b| {
                    assert!(b.len() <= 131072);
                    assert_eq!(b, &bytes[n..n + b.len()]);
                    n += b.len();
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(n, bytes.len());
        }
        for limit in [bytes.len() - 1, bytes.len() + 1] {
            assert!(
                zlib_segments(Segments::Slices(&[&z]), limit, &|| false, false, |_| Ok(()))
                    .is_err()
            );
        }
        let stop = std::cell::Cell::new(false);
        assert_eq!(
            zlib_segments(
                Segments::Slices(&[&z]),
                bytes.len(),
                &|| stop.get(),
                false,
                |_| {
                    stop.set(true);
                    Ok(())
                }
            ),
            Err("Image decoding cancelled")
        );
        *z.last_mut().unwrap() ^= 1;
        assert_eq!(
            zlib_segments(
                Segments::Slices(&[&z]),
                bytes.len(),
                &|| false,
                false,
                |_| Ok(())
            ),
            Err("Bad zlib checksum")
        );
    }
}
