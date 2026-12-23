//! Read a trusted fixture bundle from inflate_bench.py. One Linux process
//! per sample so peaks include allocator behaviour across a batch.
use cmedit_rs::formats::inflate::{crc32, raw, zlib};
use std::{env, fs, hint::black_box, time::Instant};

fn kib(path: &str, field: &str) -> usize {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .find_map(|line| line.strip_prefix(field))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn main() {
    let mut args = env::args().skip(1);
    let bundle = fs::read(args.next().unwrap()).unwrap();
    let kind = args.next().unwrap();
    let ms: u128 = args.next().unwrap().parse().unwrap();
    let mut rest = bundle.as_slice();
    let mut cases = Vec::new();
    let mut bytes = 0usize;
    while !rest.is_empty() {
        let (header, data) = rest.split_first_chunk::<16>().unwrap();
        let [packed, size, limit, crc] = std::array::from_fn(|i| {
            u32::from_le_bytes(header[4 * i..4 * i + 4].try_into().unwrap())
        });
        let (data, tail) = data.split_at(packed as usize);
        rest = tail;
        assert!(size <= limit && limit <= 128 << 20);
        bytes += size as usize;
        cases.push((data, size as usize, limit as usize, crc));
    }
    assert!(bytes > 0);
    let batch = |verify: bool| {
        let mut out = Vec::with_capacity(cases.len());
        let mut capacity = 0;
        for &(data, size, limit, crc) in &cases {
            let data = black_box(data);
            let result = match kind.as_str() {
                "docx" | "docx-large" | "fonts" => raw(data, limit),
                _ => zlib(data, limit),
            }
            .unwrap();
            if verify || kind.starts_with("docx") {
                assert_eq!(result.len(), size);
                assert_eq!(crc32(&result), crc);
            }
            capacity += result.capacity();
            out.push(result);
        }
        // VmHWM uses batched counters. Cross-check it with a page walk
        // while every output is still live, outside the timed loop.
        let resident = if verify {
            kib("/proc/self/smaps_rollup", "Rss:")
        } else {
            0
        };
        black_box(out);
        (capacity, resident)
    };
    let (capacity, resident) = batch(true);
    let start = Instant::now();
    let mut rounds = 0u64;
    loop {
        batch(false);
        rounds += 1;
        if start.elapsed().as_millis() >= ms {
            break;
        }
    }
    let rate = rounds as f64 * bytes as f64 * 1e-6 / start.elapsed().as_secs_f64();
    let peak = resident.max(kib("/proc/self/status", "VmHWM:"));
    println!("{rate:.3} {peak} {capacity}");
}
