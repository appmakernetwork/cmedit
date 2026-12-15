//! Original DEFLATE limits. Rust supplies one bounded decoder for both
//! uses. Never pad or clip its answer in order to match the reference.
use super::{Bits, Result, Segments, inflate, raw};
use crate::original::Checks;

#[path = "inflate_windows.rs"]
mod windows;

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
    let equal = |parts: Vec<&[u8]>, start: usize, base: usize, max: usize| {
        let flat = parts.concat();
        segmented(&parts, start, max) == raw(&flat[start..], max)
            && windows::same_output(parts, start, base, max)
    };
    let prefix = [&[0x78, 0x9c][..], b].concat();
    let mut empty = vec![&[][..]];
    for part in prefix.chunks(5) {
        empty.push(part);
        empty.push(&[])
    }
    let mut pass = [(1, 0), (7, 17), (8, 0)]
        .into_iter()
        .all(|(k, base)| equal(b.chunks(k).collect(), 0, base, n));
    pass &= equal(empty, 2, 13, n)
        && equal(random(1, b), 0, 0, n)
        && equal(random(42, &prefix), 2, 31, n)
        && equal(random(99, b), 0, 7, n + 33)
        && equal(random(123, b), 0, 5, (n / 2).max(1));
    for i in [0, 1, 2, 7, 8, 9, b.len() / 3, b.len() - 1] {
        if i <= b.len() {
            pass &= equal(random(1000 + i as u64, &b[..i]), 0, 9, n)
        }
    }
    for i in [0, 1, 3, 7, 8, b.len() / 4, b.len() / 2, b.len() - 2] {
        if i < b.len() {
            let mut corrupt = b.to_vec();
            corrupt[i] ^= 0x55;
            pass &= equal(random(2000 + i as u64, &corrupt), 0, 3, n)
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
    t.ok(478, segmented(&[&[7]], 0, 32).is_err());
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
    windows::run(
        t,
        &[
            (&stream, 64),
            (&multi, 22),
            (&mixed, 12),
            (LONG, 15),
            (FIXED, payload.len()),
            (DYNAMIC, payload.len()),
        ],
    );
    graphics(t);
}

// GfxTransportSpec. The graphics encoder can decline expansion. For the
// unconditional interface exercise the production streaming writer in
// that case. Only the graphics encoder is used for Fast assertions.
pub(crate) fn compress(data: &[u8]) -> Vec<u8> {
    crate::formats::deflate::graphics(data).unwrap_or_else(|| {
        let mut stream = crate::formats::deflate::Zlib::default();
        let mut out = stream.feed(data);
        out.extend(stream.finish());
        out
    })
}
fn adler(b: &[u8]) -> u32 {
    let (lo, hi) = b.iter().fold((1, 0), |(lo, hi), &c| {
        let lo = (lo + u32::from(c)) % 65521;
        (lo, (hi + lo) % 65521)
    });
    hi << 16 | lo
}
fn verify(data: &[u8], z: &[u8]) -> bool {
    z.len() >= 6
        && z[0] == 0x78
        && u16::from_be_bytes([z[0], z[1]]).is_multiple_of(31)
        && z[1] & 32 == 0
        && z.ends_with(&adler(data).to_be_bytes())
        && super::adler32(1, data) == adler(data)
        && super::zlib(z, data.len() + 1024).as_deref() == Ok(data)
}
#[derive(Default)]
struct Symbols {
    lengths: Vec<usize>,
    distances: Vec<usize>,
    max: usize,
}
fn inspect(z: &[u8]) -> Result<Symbols> {
    let mut bits = Bits::new(&z[2..]);
    if bits.get(3)? != 5 {
        return Err("Expected final dynamic block");
    }
    let (lit, dist) = super::dynamic(&mut bits)?;
    let mut symbols = Symbols::default();
    loop {
        match lit.symbol(&mut bits)? {
            0..=255 => {}
            256 => return Ok(symbols),
            n @ 257..=285 => {
                symbols.lengths.push(n);
                if n != 285 {
                    bits.get(((n - 257) / 4).saturating_sub(1))?;
                }
                let d = dist.symbol(&mut bits)?;
                symbols.distances.push(d);
                let value = super::DISTANCES[d] + bits.get((d / 2).saturating_sub(1))?;
                symbols.max = symbols.max.max(value)
            }
            _ => return Err("Bad literal"),
        }
    }
}
fn dist_case(d: usize) -> Vec<u8> {
    if d < 8 {
        return (0..d)
            .map(|i| (i * 37 + d) as u8)
            .collect::<Vec<_>>()
            .repeat(20);
    }
    let pat = [0xde, 0xad, 0xbe, 0xef, 0xca, 0xfe, 0xba, 0xbe];
    let mut bytes = pat.to_vec();
    bytes.resize(d, 0x55);
    bytes.extend(pat);
    bytes
}
pub(crate) fn noise(n: usize, mut seed: u32) -> Vec<u8> {
    (0..n)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        })
        .collect()
}
fn graphics(t: &mut Checks) {
    use super::adler32;
    use crate::formats::deflate::graphics as fast;
    t.eq(5398, adler32(1, b""), 1);
    t.eq(5399, adler32(1, b"Wikipedia"), 0x11e60398);
    t.eq(5400, adler32(1, b"a"), 0x00620062);
    let big = vec![255; 12000];
    t.eq(5401, adler32(1, &big), adler(&big));
    for (i, b) in [
        vec![],
        vec![0x42],
        vec![1, 254],
        vec![170, 187, 204],
        b"hello world".to_vec(),
        (0..=255).collect(),
        vec![127; 63],
        vec![127; 64],
        vec![0; 4096],
        vec![0; 102400],
        [10, 20, 30].repeat(4000),
        vec![255; 65536],
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(5402 + i, verify(&b, &compress(&b)));
    }
    let mut lengths = vec![];
    for l in 3..=258 {
        let p = (0..l)
            .map(|j| (l * 13 + j * 7 + 1) as u8)
            .collect::<Vec<_>>();
        lengths.extend(&p);
        lengths.extend([0xf1, l as u8, 0xe2, 0xd3]);
        lengths.extend(p);
        lengths.extend([0xc4, 0xb5]);
    }
    t.ok(5414, verify(&lengths, &compress(&lengths)));
    t.ok(
        5415,
        inspect(&compress(&[0; 8192]))
            .is_ok_and(|s| s.lengths.contains(&285) && !s.lengths.contains(&284) && s.max == 1),
    );
    t.ok(
        5416,
        inspect(&compress(&[0x11, 0x22, 0x33, 0xff].repeat(2048)))
            .is_ok_and(|s| s.lengths.contains(&285) && s.max <= 4),
    );
    let dists = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 13, 16, 17, 24, 25, 32, 33, 48, 49, 64, 65, 96, 97, 128,
        129, 192, 193, 256, 257, 384, 385, 512, 513, 768, 769, 1024, 1025, 1536, 1537, 2048, 2049,
        3072, 3073, 4096, 4097, 6144, 6145, 8192, 8193, 12288, 12289, 16384, 16385, 24576, 24577,
        32767, 32768, 32769,
    ];
    t.ok(
        5417,
        dists.into_iter().all(|n| {
            let b = dist_case(n);
            verify(&b, &compress(&b))
        }),
    );
    for (id, d, code) in [(5418, 16385, 28), (5419, 32768, 29), (5420, 32769, 0)] {
        let b = dist_case(d);
        let z = compress(&b);
        t.ok(
            id,
            verify(&b, &z)
                && inspect(&z).is_ok_and(|s| {
                    if code == 0 {
                        s.max <= 32768
                    } else {
                        s.max == d && s.distances.contains(&code)
                    }
                }),
        );
    }
    let white = [255; 3200];
    let mut band = white;
    for pixel in band[400..2800].as_chunks_mut::<16>().0 {
        pixel[..8].copy_from_slice(&[32, 32, 32, 255, 32, 32, 32, 255])
    }
    let page = (0..600)
        .flat_map(|y| if y % 16 < 3 { band } else { white })
        .collect::<Vec<_>>();
    let z = fast(&page);
    t.ok(5421, z.as_ref().is_some_and(|z| verify(&page, z)));
    t.ok(5422, z.is_some_and(|z| z.len() * 10 <= page.len()));
    let random = noise(128 * 1024, 0x12345678);
    t.ok(5423, verify(&random, &compress(&random)));
    t.ok(5424, fast(&random).is_none());
    t.ok(5425, fast(&[0; 63]).is_none());
    t.ok(
        5426,
        fast(&[0; 1024]).is_some_and(|z| z.len() < 1024 && verify(&[0; 1024], &z)),
    );
    t.eq(
        5427,
        [&[][..], &[0; 64], &page, &random].map(|data| compress(data)[2] & 7),
        [5; 4],
    );
    let border = [vec![255; 80 * 1024], noise(256 * 1024, 0xabcd1234)].concat();
    t.ok(5428, fast(&border).is_none());
    let slide = [
        vec![255; 180 * 1024],
        noise(64 * 1024, 0xdeadbeef),
        vec![255; 16 * 1024],
    ]
    .concat();
    t.ok(
        5429,
        fast(&slide).is_some_and(|z| z.len() < slide.len() / 2 && verify(&slide, &z)),
    );
}

// Kitty acknowledges uncompressed bytes before the zlib trailer arrives.
// Only the test peer needs the partial prefix, never a document decoder.
#[cfg(unix)]
pub(crate) fn prefix_length(zlib: &[u8], limit: usize) -> usize {
    let Some(body) = zlib.get(2..) else {
        return 0;
    };
    let mut out = Vec::new();
    let win = super::Window {
        remaining: limit,
        threshold: super::CANCEL_INTERVAL,
        emit: None,
        stop: &|| false,
        step: None,
    };
    let _ = super::inflate_blocks::<true>(&mut Bits::new(body), &mut out, win);
    out.len()
}
