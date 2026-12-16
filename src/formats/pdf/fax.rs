//! CCITT Group 3 (one or mixed dimensions) and Group 4. Each row stores
//! monotonically increasing transitions. Decoding and output are limited
//! by the validated image dimensions, even for zero-length runs.
use super::object::Value;
use std::sync::OnceLock;
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl Bits<'_> {
    fn peek(&self, n: usize) -> usize {
        let mut x = 0;
        for i in 0..3 {
            x = x * 256 + self.bytes.get(self.at / 8 + i).copied().unwrap_or(0) as usize
        }
        (x >> (24 - self.at % 8 - n)) & ((1 << n) - 1)
    }
    fn take(&mut self, n: usize) -> Option<usize> {
        if self.at + n > self.bytes.len() * 8 {
            return None;
        }
        let v = self.peek(n);
        self.at += n;
        Some(v)
    }
    fn eol(&mut self) -> bool {
        let mark = self.at;
        while self.peek(12) == 0 && self.at + 12 <= self.bytes.len() * 8 {
            self.at += 1
        }
        if self.peek(12) == 1 && self.at + 12 <= self.bytes.len() * 8 {
            self.at += 12;
            true
        } else {
            self.at = mark;
            false
        }
    }
    fn run(&mut self, black: bool) -> Option<usize> {
        let table = &tables()[usize::from(black)];
        let mut total = 0usize;
        for _ in 0..1024 {
            let (n, len) = table[self.peek(13)];
            if len == 0 {
                return None;
            }
            self.take(len as usize)?;
            total += n as usize;
            if n < 64 {
                return Some(total);
            }
        }
        None
    }
    fn mode(&mut self) -> Option<isize> {
        let mut code = 0;
        for len in 1..=7 {
            code = 2 * code + self.take(1)?;
            match (len, code) {
                (1, 1) => return Some(0),
                (3, 1) => return Some(9),
                (4, 1) => return Some(8),
                (3, 2 | 3) | (6, 2 | 3) | (7, 2 | 3) => {
                    let amount = if len == 3 { 1 } else { len - 4 };
                    return Some(if code == 2 { -amount } else { amount });
                }
                _ => (),
            }
        }
        None
    }
}
type Table = Vec<(u16, u8)>;
fn tables() -> &'static [Table; 2] {
    static TABLES: OnceLock<[Table; 2]> = OnceLock::new();
    TABLES.get_or_init(|| {
        [WHITE, BLACK].map(|codes| {
            let mut t = vec![(0, 0); 8192];
            for (i, code) in codes
                .split_ascii_whitespace()
                .chain(EXTRA.split_ascii_whitespace())
                .enumerate()
            {
                let n = if i < 64 { i } else { 64 * (i - 63) };
                let k = 13 - code.len();
                let base = usize::from_str_radix(code, 2).unwrap() << k;
                t[base..base + (1 << k)].fill((n as u16, code.len() as u8));
            }
            t
        })
    })
}
pub(super) fn decode(data: &[u8], params: &Value, width: usize, height: usize) -> Option<Vec<u8>> {
    let mut bits = Bits { bytes: data, at: 0 };
    let k = params.get("K").num().unwrap_or(0.) as i32;
    let black = params.get("BlackIs1").flag();
    let align = params.get("EncodedByteAlign").flag();
    let height = params
        .get("Rows")
        .int()
        .filter(|&n| n > 0)
        .map_or(height, |n| height.min(n));
    let columns = params.get("Columns").int().unwrap_or(width);
    if columns != width
        || width == 0
        || width > 65536
        || height > 65536
        || width * height > 16 * 1024 * 1024
    {
        return None;
    }
    let stride = width.div_ceil(8);
    let mut out = vec![if black { 0 } else { 255 }; height * stride];
    let mut previous = vec![];
    let mut row = vec![];
    for y in 0..height {
        if align {
            bits.at = bits.at.next_multiple_of(8)
        }
        if k >= 0 {
            bits.eol();
        }
        let two_d = k < 0 || (k > 0 && bits.take(1)? == 0);
        row.clear();
        let mut x = 0;
        let mut first = true;
        let mut fuel = width * 3 + 64;
        while x < width {
            fuel = fuel.checked_sub(1)?;
            let ink = row.len() % 2 == 1;
            let mut add = |pos: usize| {
                row.push(pos.min(width));
                pos.min(width)
            };
            if !two_d {
                x = add(x + bits.run(ink)?)
            } else {
                let mode = bits.mode()?;
                if mode == 9 {
                    x = add(x + bits.run(ink)?);
                    x = add(x + bits.run(!ink)?)
                } else {
                    let mut i = previous.partition_point(|&v| if first { v < x } else { v <= x });
                    if (i % 2 == 1) != ink {
                        i += 1
                    }
                    if mode == 8 {
                        let end = previous.get(i + 1).copied().unwrap_or(width);
                        if end <= x {
                            return None;
                        }
                        x = end;
                    } else {
                        let b = previous.get(i).copied().unwrap_or(width);
                        let end = b.checked_add_signed(mode)?;
                        if end < x {
                            return None;
                        }
                        x = add(end)
                    }
                }
            }
            first = false
        }
        if row.last() != Some(&width) {
            row.push(width)
        }
        for &[a, b] in row.as_chunks::<2>().0 {
            for i in a..b {
                out[y * stride + i / 8] ^= 128 >> (i % 8)
            }
        }
        std::mem::swap(&mut previous, &mut row)
    }
    Some(out)
}
// ITU-T T.4 white, black and extended make-up codes from Cmedit.Ccitt.

const WHITE: &str = "00110101 000111 0111 1000 1011 1100 1110 1111
10011 10100 00111 01000 001000 000011 110100 110101
101010 101011 0100111 0001100 0001000 0010111 0000011 0000100
0101000 0101011 0010011 0100100 0011000 00000010 00000011 00011010
00011011 00010010 00010011 00010100 00010101 00010110 00010111 00101000
00101001 00101010 00101011 00101100 00101101 00000100 00000101 00001010
00001011 01010010 01010011 01010100 01010101 00100100 00100101 01011000
01011001 01011010 01011011 01001010 01001011 00110010 00110011 00110100
11011 10010 010111 0110111 00110110 00110111 01100100 01100101
01101000 01100111 011001100 011001101 011010010 011010011 011010100 011010101
011010110 011010111 011011000 011011001 011011010 011011011 010011000 010011001
010011010 011000 010011011";
const BLACK:&str="0000110111 010 11 10 011 0011 0010 00011
000101 000100 0000100 0000101 0000111 00000100 00000111 000011000
0000010111 0000011000 0000001000 00001100111 00001101000 00001101100 00000110111 00000101000
00000010111 00000011000 000011001010 000011001011 000011001100 000011001101 000001101000 000001101001
000001101010 000001101011 000011010010 000011010011 000011010100 000011010101 000011010110 000011010111
000001101100 000001101101 000011011010 000011011011 000001010100 000001010101 000001010110 000001010111
000001100100 000001100101 000001010010 000001010011 000000100100 000000110111 000000111000 000000100111
000000101000 000001011000 000001011001 000000101011 000000101100 000001011010 000001100110 000001100111
0000001111 000011001000 000011001001 000001011011 000000110011 000000110100 000000110101 0000001101100
0000001101101 0000001001010 0000001001011 0000001001100 0000001001101 0000001110010 0000001110011 0000001110100
0000001110101 0000001110110 0000001110111 0000001010010 0000001010011 0000001010100 0000001010101 0000001011010
0000001011011 0000001100100 0000001100101";
const EXTRA:&str="00000001000 00000001100 00000001101 000000010010 000000010011 000000010100 000000010101 000000010110
000000010111 000000011100 000000011101 000000011110 000000011111";

#[cfg(test)]
#[path = "../../../tests/original/pdf_fax.rs"]
pub(crate) mod original_pdf_fax;
