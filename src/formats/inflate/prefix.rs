//! Decode common pairs of symbols from the same 12-bit prefix. A PNG
//! often has short residuals interspersed with short backward copies.
//! Both kinds of pairs share one 16 KiB table, built lazily per block.
use super::{DISTANCES, Huffman, PREFIX_BITS, PREFIX_SIZE};
use std::sync::OnceLock;

pub(super) type Table = [u32; PREFIX_SIZE];

pub(super) struct Cache {
    // A root code and its length. Keep only literals and the eight
    // length symbols that have no extra bits (lengths 3 through 10).
    codes: [u16; 265],
    table: OnceLock<Box<Table>>,
}

impl Cache {
    pub(super) fn new() -> Box<Self> {
        Box::new(Self {
            codes: [0; 265],
            table: OnceLock::new(),
        })
    }

    pub(super) fn add(&mut self, sym: usize, code: usize, bits: usize) {
        if let Some(slot) = self.codes.get_mut(sym) {
            *slot = ((bits << PREFIX_BITS) | code) as u16;
        }
    }

    // The distance tree belongs to the same block as the literal tree.
    // The only trees shared between blocks are the fixed pair.
    pub(super) fn entries(&self, lit: &Huffman, dist: &Huffman) -> &Table {
        self.table.get_or_init(|| {
            let mut table = Box::new([0; PREFIX_SIZE]);
            let root = &lit.table[..=lit.mask];
            let mask = root.len() - 1;
            // Each root symbol owns a disjoint set of slots. Fill those
            // slots together so the second code uses consecutive indices.
            for (sym, &key) in self.codes[..256].iter().enumerate() {
                if key == 0 {
                    continue;
                }
                let bits = key as usize >> PREFIX_BITS;
                let code = key as usize & (PREFIX_SIZE - 1);
                let single = bits as u32 | (1 << 6) | ((sym as u32) << 8);
                for suffix in 0..(PREFIX_SIZE >> bits) {
                    let second = root[suffix & mask] as usize;
                    let used = bits + (second & 15);
                    let pair = used | (2 << 6) | (sym << 8) | ((second >> 4) << 16);
                    table[code + (suffix << bits)] =
                        if (1..4096).contains(&second) && used <= PREFIX_BITS {
                            pair as u32
                        } else {
                            single
                        };
                }
            }
            for (i, &key) in self.codes[257..].iter().enumerate() {
                if key == 0 {
                    continue;
                }
                let bits = key as usize >> PREFIX_BITS;
                let code = key as usize & (PREFIX_SIZE - 1);
                for slot in (code..PREFIX_SIZE).step_by(1 << bits) {
                    let d = dist.table[(slot >> bits) & dist.mask] as usize;
                    let used = bits + (d & 15);
                    // Reject holes, links and reserved distance codes.
                    // Partial codes must always go through the full tree.
                    if (1..30 * 16).contains(&d) && used <= PREFIX_BITS {
                        let j = d >> 4;
                        let extra = (j / 2).saturating_sub(1);
                        let token = (used + extra) | (extra << 6) | (j << 10) | ((i + 3) << 15);
                        table[slot] = (token as u32) << 8;
                    }
                }
            }
            table
        })
    }
}

pub(super) enum Token {
    Literals,
    Copy(usize, usize),
    Single,
}

/// A literal entry contains a bit count in bits 0..6, byte count in
/// 6..8 and up to two bytes in 8..24. A copy has a zero low byte so it
/// always stops a literal batch. A zero word requests the full decoder.
#[inline(always)]
pub(super) fn batch(table: &Table, word: &mut u64, have: &mut usize, out: &mut Vec<u8>) -> Token {
    let first = table[*word as usize & (PREFIX_SIZE - 1)];
    if first & 255 != 0 {
        // The caller has at least 56 bits and room for 258 bytes.
        // Four lookups consume at most 48 bits and produce at most
        // eight bytes. After a nonliteral all subsequent lookups repeat
        // that entry without shifting, and unused bytes are discarded.
        let mut packed = 0u64;
        let mut shift = 0;
        for _ in 0..4 {
            let entry = table[*word as usize & (PREFIX_SIZE - 1)];
            *word = word.wrapping_shr(entry);
            *have -= (entry & 63) as usize;
            packed |= u64::from(entry >> 8) << shift;
            shift += 8 * ((entry >> 6) & 3);
        }
        out.extend_from_slice(&packed.to_le_bytes());
        out.truncate(out.len() - 8 + (shift / 8) as usize);
        Token::Literals
    } else if first != 0 {
        let token = first >> 8;
        let total = token & 63;
        let extra = (token >> 6) & 15;
        let symbol = (token as usize >> 10) & 31;
        let length = (token >> 15) as usize;
        // The two codes fit in 12 bits. The remaining 0..13 distance
        // bits also fit in the register. History is checked by the caller.
        let value = (*word >> (total - extra)) as usize & ((1 << extra) - 1);
        *word >>= total;
        *have -= total as usize;
        Token::Copy(DISTANCES[symbol] + value, length)
    } else {
        Token::Single
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::inflate::{Bits, LENGTHS};

    #[test]
    fn mixed_batches_agree_with_symbol_decoder_for_every_prefix() {
        let mut lengths = [0; 286];
        lengths[17] = 1;
        lengths[213] = 3;
        lengths[256..=264].fill(5);
        lengths[265] = 6;
        lengths[270] = 12;
        lengths[285] = 14;
        let mut long = [0; 32];
        for (i, n) in [2, 3, 4, 7, 8, 12, 13, 14, 15].into_iter().enumerate() {
            long[i * 3] = n;
        }
        for lens in [[5; 32], long] {
            let lit = Huffman::new(&lengths).unwrap();
            let dist = Huffman::new(&lens).unwrap();
            let table = lit.pairs.as_ref().unwrap().entries(&lit, &dist);
            let mut copies = 0;
            let mut literals = 0;
            let mut singles = 0;
            for prefix in 0..PREFIX_SIZE as u64 {
                for high in [0, u64::MAX, prefix.wrapping_mul(0x736e_896d)] {
                    let mut word = (high << PREFIX_BITS | prefix) & ((1 << 56) - 1);
                    let mut have = 56;
                    let mut out = vec![];
                    let mut bits = Bits::new(&[]);
                    bits.available = have;
                    bits.word = word;
                    match batch(table, &mut word, &mut have, &mut out) {
                        Token::Literals => {
                            literals += 1;
                            assert!((1..=8).contains(&out.len()));
                            for &byte in &out {
                                assert_eq!(lit.symbol(&mut bits).unwrap(), byte as usize);
                            }
                        }
                        Token::Copy(distance, length) => {
                            copies += 1;
                            let i = lit.symbol(&mut bits).unwrap() - 257;
                            assert!(i < 8);
                            assert_eq!(length, LENGTHS[i]);
                            let j = dist.symbol(&mut bits).unwrap();
                            assert!(j < 30 && bits.available >= 56 - PREFIX_BITS);
                            let extra = bits.get((j / 2).saturating_sub(1)).unwrap();
                            assert_eq!(distance, DISTANCES[j] + extra);
                            assert!(out.is_empty());
                        }
                        Token::Single => {
                            singles += 1;
                            assert!(out.is_empty());
                        }
                    }
                    assert_eq!((word, have), (bits.word, bits.available));
                }
            }
            assert!(copies > 0 && literals > 0 && singles > 0);
        }
    }
}
