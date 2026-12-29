//! Long-session growth test modelled on CMeDit's soak/Soak.hs. Count live
//! requested bytes, including retained capacities. The instrumented allocator
//! is linked only into this example, never the editor or timing benchmarks.
use cmedit_rs::{
    buffer::Buffer,
    config::Config,
    document::Document,
    editor::Editor,
    input::{Key, Mods, Nav},
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

struct Meter;
#[global_allocator]
static ALLOCATOR: Meter = Meter;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);
fn add(n: usize) {
    LIVE.fetch_add(n, Relaxed);
    TOTAL.fetch_add(n, Relaxed);
}
fn remove(n: usize) {
    LIVE.fetch_sub(n, Relaxed);
}
// SAFETY: this allocator is a transparent wrapper over System. It performs
// only non-allocating counter operations and never touches application memory.
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            add(layout.size())
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            add(layout.size())
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        remove(layout.size());
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, n: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, n) };
        if !p.is_null() {
            remove(layout.size());
            add(n)
        }
        p
    }
}

fn editor() -> Editor {
    let mut e = Editor::new(40, 120, Config::default());
    let body: String = (1..=400)
        .map(|n| format!("line {n} some text here\n"))
        .collect();
    for (name, s) in [
        ("main.py", body.as_str()),
        ("other.txt", "second file\n"),
        ("third.md", "# third\n"),
    ] {
        let mut d = Document::new(Buffer::new(s), Default::default());
        d.path = Some(format!("/soak/{name}").into());
        e.loaded(d);
    }
    e
}
fn step(e: &mut Editor, r: usize) {
    use Key::*;
    let ctrl = Mods {
        ctrl: true,
        ..Default::default()
    };
    let key = match r % 20 {
        0 => Char('a'),
        1 => Char('b'),
        2 => Char(' '),
        3 => Backspace,
        4 => Enter,
        5 => Ctrl('z'),
        6 => Ctrl('y'),
        7 => Nav(self::Nav::Down, Default::default()),
        8 => Nav(self::Nav::Up, Default::default()),
        9 => Ctrl('a'),
        10 => Ctrl('c'),
        11 => Nav(self::Nav::End, ctrl),
        12 => Nav(self::Nav::Home, ctrl),
        13 => Alt('.'),
        14 => Ctrl('v'),
        15 => {
            e.resize(24 + r % 20, 80 + r % 60);
            return;
        }
        16 => Ctrl('d'),
        17 => Nav(self::Nav::Right, ctrl),
        18 => {
            e.update(CtrlTab);
            Enter
        }
        _ => Char('x'),
    };
    // Like the reference, measure the pure update only. IO effects are not
    // interpreted and the real system clipboard is never contacted.
    black_box(e.update(key));
}
fn table_step(e: &mut Editor, r: usize) {
    // Drive the same operations through the actual table dispatcher.
    // Edits own their history checkpoints, including error and cancel paths.
    let key = match r % 8 {
        0 => Key::Paste("x".repeat(1 + r % 20)),
        1 => {
            let d = e.doc();
            let t = d.table.as_ref().unwrap();
            let mut s = t.value(&d.buffer, t.current);
            s.push('q');
            Key::Paste(s)
        }
        2 => Key::Nav(
            Nav::Down,
            Mods {
                alt: true,
                ..Default::default()
            },
        ),
        3 => Key::Nav(
            Nav::Delete,
            Mods {
                ctrl: true,
                ..Default::default()
            },
        ),
        4 => Key::Ctrl('z'),
        5 => Key::Ctrl('y'),
        6 => Key::Nav(Nav::Down, Default::default()),
        _ => Key::Nav(Nav::Right, Default::default()),
    };
    assert!(e.update(key).is_empty());
    let d = e.doc();
    let t = d.table.as_ref().unwrap();
    assert_eq!(d.cursor, t.text_position(&d.buffer));
}
struct Sample {
    iter: usize,
    live: f64,
    allocated: f64,
    secs: f64,
}
fn main() {
    let iters: usize = std::env::args()
        .nth(1)
        .map(|arg| arg.parse().unwrap())
        .unwrap_or(60_000);
    let every = (iters / 40).max(1000);
    assert!(iters >= 4 * every);
    println!("soak: {iters} operations, sampling every {every}");
    let mut samples = Vec::with_capacity(40);
    let mut e = editor();
    let mut csv = Document::new(Buffer::new("a,b,c\n1,2,3\n4,5,6"), Default::default());
    csv.path = Some("/soak/sample.csv".into());
    let mut table = Editor::new(24, 100, Config::default());
    table.loaded(csv);
    let mut seed = 12345u64;
    let mut prev = TOTAL.load(Relaxed);
    let mut then = Instant::now();
    const MIB: f64 = 1048576.;
    for i in 1..=iters {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        step(&mut e, seed as usize);
        if seed.is_multiple_of(5) {
            table_step(&mut table, seed as usize)
        }
        if i % every == 0 {
            let csv = table.doc();
            for d in e.docs.iter().chain([csv]) {
                let (a, b) = d.history_depths();
                assert!(a <= 1000 && b <= 1000);
            }
            black_box((e.doc().buffer.lines(), csv.table.as_ref().unwrap().rows()));
            if std::env::var_os("SOAK_DETAIL").is_some() {
                eprintln!(
                    "{} {:?} csv_rows={} csv_bytes={} clipboard={}",
                    i,
                    e.docs
                        .iter()
                        .map(|d| (d.buffer.bytes(), d.history_depths()))
                        .collect::<Vec<_>>(),
                    csv.table.as_ref().unwrap().rows(),
                    csv.buffer.bytes(),
                    e.clipboard.len()
                );
            }
            let now = TOTAL.load(Relaxed);
            samples.push(Sample {
                iter: i,
                live: LIVE.load(Relaxed) as f64 / MIB,
                allocated: (now - prev) as f64 / MIB,
                secs: then.elapsed().as_secs_f64(),
            });
            prev = now;
            then = Instant::now()
        }
    }
    println!("    iter   live MiB   alloc MiB/1k     ms/1k");
    for s in &samples {
        println!(
            "{:8} {:10.3} {:14.3} {:9.3}",
            s.iter,
            s.live,
            s.allocated * 1000. / every as f64,
            s.secs * 1e6 / every as f64
        )
    }
    let q = samples.len() / 4;
    let mut failed = false;
    let mut check = |label: &str, field: fn(&Sample) -> f64, ratio: f64, slack: f64| {
        let mean = |a: &[Sample]| a.iter().map(field).sum::<f64>() / a.len() as f64;
        let first = mean(&samples[..q]);
        let last = mean(&samples[samples.len() - q..]);
        let ok = last <= first * ratio + slack;
        failed |= !ok;
        println!(
            "{} {label} ({first:.4} → {last:.4})",
            if ok { "PASS" } else { "FAIL" }
        );
    };
    check("live requested MiB", |s| s.live, 2., 1.5);
    check("allocated MiB/sample", |s| s.allocated, 1.5, 1.);
    check("seconds/sample", |s| s.secs, 2., 0.05);
    assert!(
        !failed,
        "long-session growth exceeded the reference thresholds"
    );
}
