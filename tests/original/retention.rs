//! Long-session allocation and complexity guards in Spec.hs. Measure
//! allocations on this thread while ownership of the result is retained.
use super::{
    Checks,
    allocation::measure,
    editor::{editor, load},
};
use crate::{
    buffer::Pos,
    editor::Editor,
    input::Key,
    syntax::{Lang, State, lex},
};
use std::{
    collections::VecDeque,
    hint::black_box,
    time::{Duration, Instant},
};
const MAX_UNDO: usize = 1000;
fn edits(e: &mut Editor, n: usize, ch: char) {
    for i in 1..=n {
        e.update(if i % 2 == 0 {
            Key::Char(ch)
        } else {
            Key::Backspace
        });
    }
}
fn retained(n: usize) -> (usize, i64) {
    let (e, bytes) = measure(|| {
        let mut e = editor("");
        e.resize(40, 120);
        load(&mut e, "big.txt", &"some line of text\n".repeat(200));
        edits(&mut e, n, 'x');
        e
    });
    (black_box(e.doc()).history_depths().0, bytes.net)
}
fn lexer(lang: Lang, n: usize) -> Duration {
    let s: String = "var alpha = beta + 12; foo(bar, baz); "
        .chars()
        .cycle()
        .take(n)
        .collect();
    let mut runs = vec![];
    // Use matched batches to keep timer granularity out of the ratio.
    // The original takes the minimum of three measurements.
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        for _ in 0..16 {
            black_box(lex(lang, State::Normal, black_box(&s), &mut runs));
            black_box(runs.as_slice());
        }
        best = best.min(start.elapsed());
    }
    best
}
pub(super) fn run(t: &mut Checks) {
    let mut e = editor("");
    edits(&mut e, MAX_UNDO + 500, 'q');
    t.eq(2468, e.doc().history_depths().0, MAX_UNDO);
    let mut q = VecDeque::new();
    for i in 1..=10 {
        crate::document::push_with_limit(&mut q, i, 3);
    }
    t.eq(2469, q.len(), 3);
    t.eq(
        2470,
        q.into_iter().rev().collect::<Vec<_>>(),
        vec![10, 9, 8],
    );
    let (small_depth, small) = retained(4_000);
    let (big_depth, big) = retained(40_000);
    t.eq(2472, small_depth, MAX_UNDO);
    t.eq(2473, big_depth, MAX_UNDO);
    t.ok(
        2474,
        small > 0 && big > 0 && big < 2 * small + 2 * 1_048_576,
    );
    let (clip, bytes) = measure(|| {
        let mut e = editor("");
        e.resize(40, 120);
        load(
            &mut e,
            "big.txt",
            &format!("{}\n", "x".repeat(200)).repeat(20_000),
        );
        e.doc_mut().anchor = Some(Pos::ZERO);
        e.doc_mut().cursor = Pos { line: 0, col: 100 };
        e.update(Key::Ctrl('c'));
        e.clipboard
    });
    t.ok(
        2475,
        clip == "x".repeat(100) && bytes.net >= 100 && bytes.net < 20_000 * 201 / 2,
    );
    for (i, lang) in [Lang::Js, Lang::Python, Lang::Sql].into_iter().enumerate() {
        let short = lexer(lang, 2000);
        let long = lexer(lang, 8000);
        t.ok(2476 + i, long < short * 10);
    }
}
