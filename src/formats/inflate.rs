//! RFC 1951 DEFLATE with a caller-supplied output limit. The lookup tables
//! store a symbol and its bit count. Incomplete trees leave explicit holes.
type Result<T> = std::result::Result<T, &'static str>;

struct Bits<'a> {
    bytes: &'a [u8],
    word: u64,
    available: usize,
}
impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            word: 0,
            available: 0,
        }
    }
    fn peek(&mut self, n: usize) -> usize {
        while self.available < n {
            let Some((&b, rest)) = self.bytes.split_first() else {
                break;
            };
            self.word |= (b as u64) << self.available;
            self.bytes = rest;
            self.available += 8;
        }
        self.word as usize & ((1 << n) - 1)
    }
    fn get(&mut self, n: usize) -> Result<usize> {
        let x = self.peek(n);
        if self.available < n {
            return Err("Truncated DEFLATE stream");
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
        for (sym, &n) in lengths.iter().enumerate() {
            if n == 0 {
                continue;
            }
            let code = next[n].reverse_bits() >> (usize::BITS - n as u32);
            next[n] += 1;
            for slot in table[code..].iter_mut().step_by(1 << n) {
                *slot = ((sym as u16) << 4) | n as u16
            }
        }
        Ok(Self { width, table })
    }
    fn symbol(&self, input: &mut Bits<'_>) -> Result<usize> {
        let entry = self.table[input.peek(self.width)] as usize;
        let bits = entry & 15;
        if bits == 0 {
            return Err("Invalid Huffman code");
        }
        input.get(bits)?;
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

fn compressed(
    input: &mut Bits<'_>,
    out: &mut Vec<u8>,
    trees: &(Huffman, Huffman),
    max: usize,
) -> Result<()> {
    const LENGTHS: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const DISTANCES: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    loop {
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
                if distance > out.len() {
                    return Err("Invalid DEFLATE back-reference");
                }
                if length > max - out.len() {
                    return Err("DEFLATE output limit exceeded");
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
            }
            _ => return Err("Invalid DEFLATE symbol"),
        }
    }
}

pub fn raw(bytes: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut input = Bits::new(bytes);
    let mut out = Vec::with_capacity(max.min(65536));
    let mut fixed_table = None;
    for _ in 0..65536 {
        let last = input.get(1)? != 0;
        match input.get(2)? {
            0 => {
                input.get(input.available % 8)?;
                let n = input.get(16)?;
                if input.get(16)? != n ^ 65535 {
                    return Err("Bad stored block length");
                }
                if n > max - out.len() {
                    return Err("DEFLATE output limit exceeded");
                }
                for _ in 0..n {
                    out.push(input.get(8)? as u8)
                }
            }
            1 => compressed(
                &mut input,
                &mut out,
                fixed_table.get_or_insert_with(fixed),
                max,
            )?,
            2 => {
                let trees = dynamic(&mut input)?;
                compressed(&mut input, &mut out, &trees, max)?
            }
            _ => return Err("Reserved DEFLATE block type"),
        }
        if last {
            return Ok(out);
        }
    }
    Err("Too many DEFLATE blocks")
}

pub fn zlib(bytes: &[u8], max: usize) -> Result<Vec<u8>> {
    if bytes.len() < 6
        || bytes[0] & 15 != 8
        || bytes[0] >> 4 > 7
        || bytes[1] & 32 != 0
        || !u16::from_be_bytes([bytes[0], bytes[1]]).is_multiple_of(31)
    {
        return Err("Bad zlib header");
    }
    let end = bytes.len() - 4;
    let result = raw(&bytes[2..end], max)?;
    let checksum = u32::from_be_bytes(bytes[end..].try_into().unwrap());
    let (mut a, mut b) = (1u32, 0u32);
    for block in result.chunks(5552) {
        for &byte in block {
            a += byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    if (b << 16 | a) != checksum {
        return Err("Bad zlib checksum");
    }
    Ok(result)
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
    const TABLE: [u32; 256] = crc_table();
    !data.iter().fold(!0u32, |crc, &b| {
        TABLE[((crc as u8) ^ b) as usize] ^ (crc >> 8)
    })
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
