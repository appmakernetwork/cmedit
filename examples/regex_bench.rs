//! Measure a compiled expression against a fixed workload. Each sample
//! reports its observed count as well as elapsed time.
use cmedit_rs::regex::Regex;
use std::{hint::black_box, time::Instant};

fn main() {
    let long = "az_c".repeat(249_996) + " needle 067";
    let negative = "a".repeat(500_000);
    for (name, line, pattern, n, want) in [
        (
            "identifiers",
            "fn main(s: &mut str) -> usize { let tokens = (21u32, 901, hello); }",
            r"\b([a-z_]\w*)\b",
            25000,
            9,
        ),
        (
            "absent",
            "    field: Vec<(String, Option<&Path>)>, // a regular line of source code",
            r"needle[0-9]+",
            50000,
            0,
        ),
        (
            "unicode",
            "  Jón Übung 12 汉字 בוחן 999 こんにちは café €44",
            "(\\w+)\\s+(\\d+)",
            25000,
            2,
        ),
        ("nested", &negative[..], "(a+)+b", 1, 0),
        ("long", &long[..], r"nee+dle\s+\d+", 2, 1),
    ] {
        let regex = Regex::compile(pattern, true).unwrap();
        let mut times = vec![];
        let mut total = 0;
        for _ in 0..5 {
            let start = Instant::now();
            total = 0;
            for _ in 0..n {
                total += regex.matches(black_box(line), 2001).len()
            }
            times.push(start.elapsed().as_secs_f64() * 1000.);
        }
        times.sort_by(f64::total_cmp);
        println!("{name}: {total} matches, median {:.3} ms", times[2]);
        assert_eq!(total, want * n);
    }
}
