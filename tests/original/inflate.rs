//! Original DEFLATE limits. Rust supplies one bounded decoder for both
//! uses. Never pad or clip its answer in order to match the reference.
use super::{Bits, Result, Segments, inflate, raw};
use crate::original::Checks;

const LONG: &[u8] = include_bytes!("../fixtures/images/long.deflate");
const FIXED: &[u8] = include_bytes!("../fixtures/images/fixed.deflate");
const DYNAMIC: &[u8] = include_bytes!("../fixtures/images/dynamic.deflate");

fn segmented(parts: &[&[u8]], start: usize, limit: usize) -> Result<Vec<u8>> {
    let mut bits = Bits {
        parts: Segments::Slices(parts),
        ..Bits::new(&[])
    };
    for _ in 0..start {
        bits.get(8)?;
    }
    inflate::<true>(&mut bits, limit, None, &|| false)
}
fn random(mut seed: u64, mut b: &[u8]) -> Vec<&[u8]> {
    let mut out = vec![];
    while !b.is_empty() {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let r = ((seed >> 33) & 31) as usize;
        let n = match r {
            0 => 0,
            1..=6 => 1,
            7..=12 => r - 5,
            13..=16 => 8 + r - 13,
            _ => 12 + (r - 17) * 19,
        };
        let (head, tail) = b.split_at(n.min(b.len()));
        out.push(head);
        b = tail
    }
    out
}
fn split_cases(b: &[u8], n: usize) -> bool {
    let equal = |parts: Vec<&[u8]>, start: usize, max: usize| {
        let flat = parts.concat();
        segmented(&parts, start, max) == raw(&flat[start..], max)
    };
    let prefix = [&[0x78, 0x9c][..], b].concat();
    let mut empty = vec![&[][..]];
    for part in prefix.chunks(5) {
        empty.push(part);
        empty.push(&[])
    }
    let mut pass = [1, 7, 8]
        .into_iter()
        .all(|k| equal(b.chunks(k).collect(), 0, n));
    pass &= equal(empty, 2, n)
        && equal(random(1, b), 0, n)
        && equal(random(42, &prefix), 2, n)
        && equal(random(99, b), 0, n + 33)
        && equal(random(123, b), 0, (n / 2).max(1));
    for i in [0, 1, 2, 7, 8, 9, b.len() / 3, b.len() - 1] {
        if i <= b.len() {
            pass &= equal(random(1000 + i as u64, &b[..i]), 0, n)
        }
    }
    for i in [0, 1, 3, 7, 8, b.len() / 4, b.len() / 2, b.len() - 2] {
        if i < b.len() {
            let mut corrupt = b.to_vec();
            corrupt[i] ^= 0x55;
            pass &= equal(random(2000 + i as u64, &corrupt), 0, n)
        }
    }
    pass
}
// Compare every byte but keep diagnostics small for long mismatches.
fn check(t: &mut Checks, id: usize, got: Result<Vec<u8>>, expected: &[u8]) {
    let result = got.map(|bytes| {
        let different = bytes.iter().zip(expected).position(|(a, b)| a != b);
        (bytes.len(), different)
    });
    t.eq(id, result, Ok((expected.len(), None)))
}
pub(crate) fn run(t: &mut Checks) {
    let truncated = [0x78, 0x01, 0, 0, 0, 0xff, 0xff];
    let start = std::time::Instant::now();
    let dyn_result = raw(&truncated[2..], 1000);
    t.eq(
        378,
        (dyn_result.map(|v| v.len()), start.elapsed().as_secs() < 5),
        (Ok(0), true),
    );
    let start = std::time::Instant::now();
    let fixed_result = raw(&truncated[2..], 1000);
    t.eq(
        379,
        (fixed_result.map(|_| ()), start.elapsed().as_secs() < 5),
        (Ok(()), true),
    );
    let stored = (0..64).collect::<Vec<u8>>();
    let stream = [&[1, 64, 0, 191, 255][..], &stored].concat();
    let long = (65..=79).collect::<Vec<u8>>();
    let payload = [b"abracadabra: ".as_slice(), &(0..32).collect::<Vec<u8>>()]
        .concat()
        .repeat(300);
    let streams = [
        (stream.as_slice(), stored.as_slice()),
        (LONG, &long),
        (FIXED, &payload),
        (DYNAMIC, &payload),
    ];
    for (i, (bytes, expected)) in streams.into_iter().enumerate() {
        let n = expected.len();
        let id = 413 + 16 * i;
        for (j, max) in [1, 31, 4095, 4097, n - 1, n, n + 7].into_iter().enumerate() {
            let dynamic = &expected[..n.min(max)];
            let mut fixed = dynamic.to_vec();
            fixed.resize(max, 0);
            check(t, id + 2 * j, raw(bytes, max), &fixed);
            check(t, id + 2 * j + 1, raw(bytes, max), dynamic);
        }
        check(t, id + 14, raw(bytes, 0), &[]);
        let prefixed = [&[99, 88][..], bytes].concat();
        check(t, id + 15, segmented(&[&prefixed], 2, n), expected)
    }
    t.ok(477, raw(&[7], 32).is_err());
    t.ok(478, raw(&[7], 32).is_err());
    let mut expected = vec![0; 64];
    expected[..5].copy_from_slice(&[0, 1, 2, 3, 4]);
    check(t, 479, raw(&stream[..10], 64), &expected);
    let multi = [
        &[0, 10, 0, 245, 255][..],
        &(1..=10).collect::<Vec<u8>>(),
        &[1, 12, 0, 243, 255],
        &(20..=31).collect::<Vec<u8>>(),
    ]
    .concat();
    let mixed = [
        &[2, 4, 12, 0, 243, 255][..],
        &(40..=51).collect::<Vec<u8>>(),
    ]
    .concat();
    t.ok(
        480,
        streams.into_iter().all(|(b, e)| split_cases(b, e.len()))
            && split_cases(&multi, 22)
            && split_cases(&mixed, 12),
    );
    check(
        t,
        481,
        segmented(&mixed.chunks(1).collect::<Vec<_>>(), 0, 12),
        &(40..=51).collect::<Vec<_>>(),
    );
}
