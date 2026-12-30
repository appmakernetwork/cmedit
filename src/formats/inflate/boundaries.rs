//! Hand-encoded streams keep boundary coverage independent of the encoder.
use super::{Bits, DISTANCES, Huffman, LENGTHS, inflate, raw, raw_fixed, raw_prefix};

#[derive(Default)]
struct Writer {
    bytes: Vec<u8>,
    bit: usize,
}

impl Writer {
    fn put(&mut self, n: usize, value: usize) {
        for i in 0..n {
            if self.bit == 0 {
                self.bytes.push(0);
            }
            *self.bytes.last_mut().unwrap() |= ((value >> i & 1) as u8) << self.bit;
            self.bit = (self.bit + 1) % 8;
        }
    }

    fn code(&mut self, n: usize, value: usize) {
        self.put(n, value.reverse_bits() >> (usize::BITS as usize - n));
    }

    fn stored(&mut self, last: bool, bytes: &[u8]) {
        assert_eq!(self.bit, 0);
        let n = u16::try_from(bytes.len()).unwrap();
        self.bytes.push(u8::from(last));
        self.bytes.extend(n.to_le_bytes());
        self.bytes.extend((!n).to_le_bytes());
        self.bytes.extend(bytes);
    }

    fn fixed_match(&mut self, length: usize, distance: usize) {
        let i = LENGTHS.partition_point(|&n| n <= length) - 1;
        if i < 23 {
            self.code(7, i + 1);
        } else {
            self.code(8, 0xc0 + i - 23);
        }
        if i != 28 {
            self.put((i / 4).saturating_sub(1), length - LENGTHS[i]);
        }
        let index = DISTANCES.partition_point(|&d| d <= distance) - 1;
        self.code(5, index);
        self.put((index / 2).saturating_sub(1), distance - DISTANCES[index]);
    }
}

#[test]
fn a_match_crossing_a_flush_keeps_the_full_back_reference_window() {
    let seed: Vec<u8> = (0..65535).map(|i| (i * 137 + i / 256) as u8).collect();
    let mut w = Writer::default();
    w.stored(false, &seed);
    w.put(3, 3);
    let mut expected = seed;
    for _ in 0..500 {
        w.fixed_match(258, 32768);
        let start = expected.len() - 32768;
        expected.extend_from_within(start..start + 258);
    }
    w.code(7, 0);
    let mut decoded = Vec::new();
    let tail = inflate::<true>(
        &mut Bits::new(&w.bytes),
        expected.len(),
        Some(&mut |part| {
            assert_eq!(part.len(), 32768);
            decoded.extend_from_slice(part);
            Ok(())
        }),
        &|| false,
    )
    .unwrap();
    assert!(tail.capacity() <= 65536 + 258);
    decoded.extend(tail);
    assert_eq!(decoded, expected);
    assert!(raw(&w.bytes, expected.len() - 1).is_err());
}

#[test]
fn longest_matches_and_window_edge() {
    for distance in (1..=17).chain([31, 32, 33, 128, 257, 258, 259, 32767, 32768]) {
        let seed: Vec<_> = (0..distance).map(|i| (i * 61) as u8).collect();
        let mut w = Writer::default();
        w.stored(false, &seed);
        w.put(3, 3); // final fixed block
        for _ in 0..260 {
            w.fixed_match(258, distance);
        }
        w.code(7, 0);
        let size = distance + 260 * 258;
        let want: Vec<_> = seed.iter().copied().cycle().take(size).collect();
        let full = raw(&w.bytes, size).unwrap();
        assert!(full.capacity() <= size);
        assert_eq!(full, want);
        assert_eq!(
            raw(&w.bytes, size - 1),
            Err("DEFLATE output limit exceeded")
        );
        for cap in [distance, distance + 1, size - 1] {
            assert_eq!(raw_prefix(&w.bytes, cap).unwrap(), &want[..cap]);
            assert_eq!(raw_fixed(&w.bytes, cap).unwrap(), &want[..cap]);
        }
        let mut bad = Writer::default();
        bad.stored(false, &seed[1..]);
        bad.put(3, 3);
        bad.fixed_match(258, distance);
        bad.bytes.extend([0; 16]); // enough input to enter the fast loop
        assert_eq!(raw(&bad.bytes, size), Err("Invalid DEFLATE back-reference"));
    }
}

#[test]
fn exact_limit_and_every_byte_truncation() {
    let mut w = Writer::default();
    w.stored(true, b"xyz");
    let payload = [b"abracadabra: ".as_slice(), &(0..32).collect::<Vec<_>>()]
        .concat()
        .repeat(300);
    for (packed, plain) in [
        (w.bytes.as_slice(), b"xyz".as_slice()),
        (
            include_bytes!("../../../tests/fixtures/images/fixed.deflate"),
            &payload,
        ),
        (
            include_bytes!("../../../tests/fixtures/images/dynamic.deflate"),
            &payload,
        ),
    ] {
        let size = plain.len();
        assert_eq!(raw(packed, size).unwrap(), plain);
        assert_eq!(raw(packed, size - 1), Err("DEFLATE output limit exceeded"));
        for i in 0..packed.len() {
            let cut = &packed[..i];
            let slow = inflate::<false>(&mut Bits::new(cut), size, None, &|| false);
            assert!(slow.is_err());
            assert_eq!(raw(cut, size), slow, "cut at {i}");
        }
    }
}

#[test]
fn malformed_alphabets_and_reserved_codes() {
    assert!(matches!(
        Huffman::new(&[u8::MAX]),
        Err("Invalid Huffman length")
    ));
    assert!(matches!(
        Huffman::new(&[0; 289]),
        Err("Invalid alphabet size")
    ));
    for (lengths, expected) in [
        ([1, 1, 1, 0], "Oversubscribed Huffman tree"),
        ([0; 4], "Invalid Huffman code"),
        ([1, 0, 0, 0], "Missing code to repeat"),
        ([0, 0, 0, 1], "Missing DEFLATE block end"),
    ] {
        let mut w = Writer::default();
        w.put(3, 5);
        w.put(14, 0); // 257 literals, one distance and four code lengths
        for n in lengths {
            w.put(3, n);
        }
        w.bytes.extend([0; 40]);
        assert_eq!(raw(&w.bytes, 1024), Err(expected));
    }
    for distance in [false, true] {
        let mut w = Writer::default();
        w.put(3, 3);
        let expected = if distance {
            w.code(7, 1);
            w.code(5, 30);
            "Invalid distance code"
        } else {
            w.code(8, 0xc6);
            "Invalid DEFLATE symbol"
        };
        w.bytes.extend([0; 16]);
        for max in [32, 1024] {
            assert_eq!(raw(&w.bytes, max), Err(expected));
        }
    }
}

#[test]
fn growth_respects_the_cap_even_between_blocks() {
    let mut w = Writer::default();
    w.stored(false, &[42; 65535]);
    w.stored(true, &[43; 127]);
    let n = 65535 + 127;
    let data = raw(&w.bytes, n).unwrap();
    assert_eq!(data.len(), n);
    assert!(data.capacity() <= n);
    assert_eq!(raw(&w.bytes, n - 1), Err("DEFLATE output limit exceeded"));
    assert!(raw(&[3, 0], usize::MAX).unwrap().capacity() <= 1024);
    assert_eq!(raw(&[3, 0], 0).unwrap().capacity(), 0);
}

#[test]
fn long_codes_match_flat_canonical_tables_including_holes() {
    for lengths in [
        vec![13; 288],
        vec![15; 288],
        (1..=15).chain([15]).collect(),
        vec![0, 1, 2, 7, 12, 13, 13, 13, 14, 15, 15, 15],
    ] {
        let h = Huffman::new(&lengths).unwrap();
        assert!(h.table.len() <= 4096 + 8 * 288);
        let mut flat = vec![0usize; 1 << 15];
        let mut code = 0u16;
        for n in 1..=15 {
            code <<= 1;
            for (sym, &bits) in lengths.iter().enumerate() {
                if bits == n {
                    let first = (code.reverse_bits() >> (16 - n)) as usize;
                    for i in (first..flat.len()).step_by(1 << n) {
                        flat[i] = (sym << 4) | n as usize;
                    }
                    code += 1;
                }
            }
        }
        for (word, entry) in flat.into_iter().enumerate() {
            assert_eq!(h.lookup(word), entry);
        }
    }
}

#[test]
fn zlib_checks_early_and_final_bytes_across_multiple_checkpoints() {
    use super::{CANCEL_INTERVAL, adler_portable, zlib, zlib_checked};

    let mut w = Writer::default();
    let data: Vec<_> = (0..2 * CANCEL_INTERVAL + 83)
        .map(|i| (i * 37) as u8)
        .collect();
    let mut chunks = data.chunks(60_000).peekable();
    while let Some(part) = chunks.next() {
        w.stored(chunks.peek().is_none(), part);
    }
    let mut z = vec![0x78, 0x01];
    z.extend(w.bytes);
    let trailer = z.len();
    z.extend(adler_portable(1, &data).to_be_bytes());
    assert_eq!(zlib(&z, data.len()).unwrap(), data);
    for i in [7, CANCEL_INTERVAL + 1234, trailer - 1, trailer] {
        z[i] ^= 0x80;
        assert_eq!(zlib(&z, data.len()), Err("Bad zlib checksum"));
        z[i] ^= 0x80;
    }
    z[trailer..].copy_from_slice(&1u32.to_be_bytes());
    let mut flag = false;
    assert_eq!(zlib(&z, data.len()), Err("Bad zlib checksum"));
    assert_eq!(
        zlib_checked(&z, data.len(), &|| false, Some(&mut flag)).unwrap(),
        data
    );
    assert!(flag);
}

#[test]
fn short_match_copy_stays_within_initialized_history() {
    for distance in [1, 2, 7, 8, 15, 16, 17, 258] {
        let mut w = Writer::default();
        let mut expected: Vec<_> = (0..distance).map(|n| (n * 17) as u8).collect();
        w.stored(false, &expected);
        w.put(3, 3);
        for length in 3..=258 {
            w.fixed_match(length, distance);
            for _ in 0..length {
                expected.push(expected[expected.len() - distance]);
            }
        }
        w.code(7, 0);
        let result = raw(&w.bytes, expected.len()).unwrap();
        assert_eq!(result, expected);
        assert!(result.capacity() <= expected.len());
    }
}

#[test]
fn streaming_stored_blocks_keep_one_window_and_full_match_history() {
    use super::Segments;

    let mut w = Writer::default();
    let mut expected = (0..180_000)
        .map(|i| (i * 37 + i / 512) as u8)
        .collect::<Vec<_>>();
    for block in expected.chunks(60_000) {
        w.stored(false, block);
    }
    w.put(3, 3);
    w.fixed_match(258, 32768);
    w.code(7, 0);
    let from = expected.len() - 32768;
    expected.extend_from_within(from..from + 258);
    // ZIP refills can split a stored block. Later distance codes must
    // still see the complete 32 KiB history.
    let mut input = w.bytes.as_slice();
    let whole = super::member(&mut input, w.bytes.len(), expected.len()).unwrap();
    assert!(input.is_empty());
    assert_eq!(whole, expected);
    assert!(super::member(&mut &w.bytes[..], w.bytes.len(), expected.len() - 1).is_err());
    let parts = w.bytes.chunks(4091).collect::<Vec<_>>();
    let mut bits = Bits {
        parts: Segments::Slices(&parts),
        ..Bits::new(&[])
    };
    let mut seen = Vec::new();
    let tail = inflate::<true>(
        &mut bits,
        expected.len(),
        Some(&mut |part| {
            assert!(part.len() <= 32768);
            seen.extend_from_slice(part);
            Ok(())
        }),
        &|| false,
    )
    .unwrap();
    assert!(tail.capacity() <= 65536 + 258);
    seen.extend(tail);
    assert_eq!(seen, expected);
}
