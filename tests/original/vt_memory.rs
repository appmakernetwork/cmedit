//! VtSpec memory and latency cases. Inputs borrowed from outside the
//! measured section do not count toward retained bytes. A whole Vt and
//! all of its reachable heap allocations stay alive at measurement time.
use super::{Checks, allocation::measure};
use crate::vt::Vt;
use std::{fmt::Write, hint::black_box, time::Instant};
const MIB: i64 = 1024 * 1024;

fn listing(i: usize, paint: bool) -> String {
    let names = [
        "src",
        "README.md",
        "Makefile",
        "build.log",
        "notes-2026.txt",
        "a.out",
        "vendor",
        "test_data.csv",
    ];
    let mut out = String::new();
    for j in 0..(4 + i % 7) {
        let name = names[(i % 3 + j) % names.len()];
        if paint && (i + j).is_multiple_of(3) {
            write!(out, "\x1b[01;34m{name}\x1b[0m ").unwrap();
        } else {
            write!(out, "{name} ").unwrap();
        }
    }
    write!(out, "{i}").unwrap();
    out
}
fn retained(w: usize, n: usize, bytes: &[u8]) -> i64 {
    let (v, mem) = measure(|| {
        let mut v = Vt::new(3, w, n);
        v.feed(bytes);
        v
    });
    black_box(&v);
    mem.net
}
fn rep(insert: bool) -> f64 {
    let mut wire = if insert {
        String::from("\x1b[4h")
    } else {
        String::new()
    };
    wire.push_str(&"a\x1b[65535b".repeat(20));
    let started = Instant::now();
    let mut v = Vt::new(1000, 1000, 0);
    v.feed(wire.as_bytes());
    black_box(v.cursor());
    started.elapsed().as_secs_f64()
}
pub(super) fn run(t: &mut Checks) {
    let mut input = String::new();
    for i in 1..=10000 {
        write!(input, "{}\r\n", listing(i, true)).unwrap();
    }
    let mut terminal = Vt::new(40, 120, 10000);
    let (_, mem) = measure(|| {
        terminal.feed(input.as_bytes());
    });
    // Capture correctness and footprint separately for a useful failure.
    t.eq(
        7345,
        (
            terminal.history_len(),
            terminal.line(5000),
            mem.net < 3 * MIB,
        ),
        (9961, Some((listing(5001, false), false)), true),
    );
    let plain = rep(false);
    let insert = rep(true);
    if std::env::var_os("CMEDIT_ORIGINAL").is_some() {
        eprintln!(
            "VT scrollback retained {} bytes, REP plain {plain:.4}s, insert {insert:.4}s",
            mem.net
        );
    }
    t.ok(7347, insert < 10. * plain + 0.15);

    let mut data = String::new();
    let id = "i".repeat(60000);
    for i in 1..=200 {
        write!(data, "\x1b]8;id={id};http://a/{i}\x07ab\x1b]8;;\x07\r\n").unwrap();
    }
    t.ok(7377, retained(10, 1000, data.as_bytes()) < MIB);
    data.clear();
    for j in 1..=40 {
        write!(data, "\x1b]8;;http://x/{j}\x07abc\x1b]8;;\x07").unwrap();
    }
    data.push_str("\r\n");
    t.ok(
        7378,
        retained(120, 1000, data.repeat(500).as_bytes()) < 7 * MIB / 2,
    );
    t.ok(7379, retained(10, 0, &b"\x1b[>1u".repeat(100000)) < MIB / 2);
    data.clear();
    let title = "t".repeat(1000);
    for i in 1..=2000 {
        write!(data, "\x1b]2;{title}{i}\x07\x1b[22;0t").unwrap();
    }
    t.ok(7380, retained(10, 0, data.as_bytes()) < MIB / 2);
    let (v, bytes) = measure(|| {
        let mut v = Vt::new(3, 5, 100);
        v.feed(b"ab\x1b7\x1b[?1049h\x1b7");
        for i in 1..=40000 {
            v.resize(2 + i % 2, 5);
        }
        v
    });
    black_box(v);
    t.ok(7381, bytes.net < MIB / 4);
    let (vs, bytes) = measure(|| {
        (1..=32)
            .map(|i| {
                let mut input = vec![b'a' + i % 26; 65530];
                input.extend(b"\x1b]0;a");
                let mut v = Vt::new(3, 10, 0);
                v.feed(&input);
                v
            })
            .collect::<Vec<_>>()
    });
    black_box(vs);
    t.ok(7382, bytes.net < MIB / 2);
    let (mut single, bytes) = measure(|| {
        let mut v = Vt::new(3, 10, 0);
        v.feed(b"\x1b]52;c;");
        for _ in 0..100000 {
            v.feed(b"A");
        }
        v
    });
    t.ok(7383, bytes.net < MIB);
    let event = single.feed(b"\x07");
    t.ok(
        7384,
        format!("{event:?}") == format!("[Clipboard({:?})]", "\0".repeat(75000)),
    );
    let body = "aGVsbG8gd29ybGQh".repeat(65000);
    let events = |code: &str| {
        let payload = format!("\x1b]{code};c;{body}\x07");
        measure(|| Vt::new(3, 10, 0).feed(payload.as_bytes()))
    };
    let (_, scan) = events("5");
    let (events, decoded) = events("52");
    let wanted = format!("[Clipboard({:?})]", "hello world!".repeat(65000));
    t.ok(
        7385,
        format!("{events:?}") == wanted && decoded.allocated < 16 * MIB as u64 + 8 * scan.allocated,
    );
}
