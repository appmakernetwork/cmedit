//! The streaming file writer uses fixed Huffman or stored blocks per
//! 32 KiB piece. Kitty graphics use a separate dynamic-block encoder and
//! abandon compression when it would expand a raster.
use super::inflate::{DISTANCES, LENGTHS};
mod graphics;
pub(crate) use graphics::{Packed, compress as graphics, stream as graphics_stream};

struct Bits {
    out: Vec<u8>,
    acc: u32,
    n: u32,
}
impl Bits {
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
    fn lit<const DYNAMIC: bool>(&mut self, n: usize) {
        // The dynamic alphabet shortens 144..147 to fill the code space
        // left by removing the two reserved fixed symbols, 286 and 287.
        match n {
            0..144 => self.code(n + 48, 8),
            144..148 if DYNAMIC => self.code(n + 48, 8),
            144..256 => self.code(n + 256, 9),
            256..280 => self.code(n - 256, 7),
            _ => self.code(n - if DYNAMIC { 84 } else { 88 }, 8),
        }
    }
    fn reference<const DYNAMIC: bool>(&mut self, length: usize, distance: usize) {
        let l = LENGTHS.partition_point(|&n| n <= length) - 1;
        let d = DISTANCES.partition_point(|&n| n <= distance) - 1;
        self.lit::<DYNAMIC>(l + 257);
        if l != 28 {
            self.put(length - LENGTHS[l], (l / 4).saturating_sub(1))
        }
        if DYNAMIC {
            // Distances 1 and 4 are particularly common in RGBA.
            match d {
                0 => self.code(0, 4),
                3 => self.code(1, 4),
                1 | 2 => self.code(d + 3, 5),
                _ => self.code(d + 2, 5),
            }
        } else {
            self.code(d, 5);
        }
        self.put(distance - DISTANCES[d], (d / 2).saturating_sub(1));
    }
}
pub const PIECE: usize = 32768;
pub struct Zlib {
    a: u32,
    b: u32,
    first: bool,
    offsets: Vec<u16>,
}
impl Default for Zlib {
    fn default() -> Self {
        Self {
            a: 1,
            b: 0,
            first: true,
            offsets: vec![0; 16384],
        }
    }
}
impl Zlib {
    pub fn feed(&mut self, raw: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(raw.len() + 32);
        if self.first {
            out.extend_from_slice(&[0x78, 0x01]);
            self.first = false
        }
        for data in raw.chunks(PIECE) {
            for group in data.chunks(5552) {
                for &c in group {
                    self.a += u32::from(c);
                    self.b += self.a
                }
                self.a %= 65521;
                self.b %= 65521
            }
            let mut bits = Bits {
                out: Vec::with_capacity(data.len() + 16),
                acc: 0,
                n: 0,
            };
            bits.put(2, 3);
            self.offsets.fill(u16::MAX);
            let mut i = 0;
            while i < data.len() {
                if let Some(bytes) = data.get(i..i + 3) {
                    let key =
                        (bytes[0] as usize * 529 + bytes[1] as usize * 23 + bytes[2] as usize)
                            & 16383;
                    let p = std::mem::replace(&mut self.offsets[key], i as u16) as usize;
                    if p < i && data[p..p + 3] == *bytes {
                        let mut n = 3;
                        while n < 258 && i + n < data.len() && data[p + n] == data[i + n] {
                            n += 1
                        }
                        bits.reference::<false>(n, i - p);
                        i += n;
                        continue;
                    }
                }
                bits.lit::<false>(data[i] as usize);
                i += 1
            }
            bits.lit::<false>(256);
            bits.put(0, 3);
            if bits.n != 0 {
                bits.out.push(bits.acc as u8)
            }
            if bits.out.len() < data.len() + 1 {
                out.extend_from_slice(&bits.out);
                out.extend_from_slice(&[0, 0, 255, 255])
            } else {
                let n = data.len() as u16;
                out.push(0);
                out.extend_from_slice(&n.to_le_bytes());
                out.extend_from_slice(&(!n).to_le_bytes());
                out.extend_from_slice(data)
            }
        }
        out
    }
    pub fn finish(mut self) -> Vec<u8> {
        let mut out = self.feed(&[]);
        out.extend_from_slice(&[1, 0, 0, 255, 255]);
        out.extend_from_slice(&(self.b << 16 | self.a).to_be_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
