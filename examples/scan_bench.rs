//! Compare line access paths with identical matchers in one release process.
//! The snapshot is built before timing. No file IO or terminal drawing.
use cmedit_rs::{buffer::Buffer, definition::Language, search::Pattern};
use std::{hint::black_box, time::Instant};

fn run(buf: &Buffer, scan: impl Fn(&str) -> Option<usize>, indexed: bool) -> (f64, (usize, usize)) {
    let start = Instant::now();
    let mut found = 0;
    let mut sum = 0;
    let mut record = |i, line: &str| {
        if let Some(col) = scan(line) {
            found += 1;
            sum += i + col;
        }
    };
    if indexed {
        for i in 0..buf.lines() {
            record(i, &buf.line(i));
        }
    } else {
        assert!(buf.visit_lines(
            65536,
            || false,
            |i, line| {
                record(i, line.unwrap());
                true
            }
        ));
    }
    let answer = black_box((found, sum));
    (start.elapsed().as_secs_f64() * 1e3, answer)
}

fn benchmark(buf: &Buffer, kind: &str, scan: impl Fn(&str) -> Option<usize>) {
    let expected = run(buf, &scan, true).1;
    assert_eq!(expected, run(buf, &scan, false).1);
    let mut times = [vec![], vec![]];
    for i in 0..7 {
        for j in [i % 2, 1 - i % 2] {
            let (time, found) = run(black_box(buf), &scan, j == 0);
            assert_eq!(expected, found);
            times[j].push(time);
        }
    }
    for samples in &mut times {
        samples.sort_by(f64::total_cmp);
    }
    println!(
        "{kind}: {} lines, {} bytes, {} hits, checksum {}, indexed {:.3} ms, streaming {:.3} ms",
        buf.lines(),
        buf.bytes(),
        expected.0,
        expected.1,
        times[0][3],
        times[1][3]
    );
}

fn main() {
    let mut code = String::new();
    for i in 0..300_000 {
        code.push_str(match i % 211 {
            0 => "def lookup(value):\n",
            1 => "    return lookup('雪')\n",
            _ => "    return value * 2\n",
        });
    }
    let buf = Buffer::new(&code);
    let pattern = Pattern::new("lookup", true, true);
    benchmark(&buf, "F12", |s| Language::Python.find("lookup", s));
    benchmark(&buf, "literal", |s| {
        pattern.indices(s.chars(), false).next()
    });
}
