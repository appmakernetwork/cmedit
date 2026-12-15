//! FontSpec's allocator and glyph-key cases. The raster cache uses the
//! address of a live Arc<Face> instead of assigning a global counter. Keep
//! every node live, as a scene does for the lifetime of its mask cache.
use super::{Budget, Cache, Key, Matrix, Node, Path, Rect, Scan, blank};
use crate::{
    original::{Checks, Scratch},
    vector::font::{Book, Face},
};
use std::{collections::HashSet, sync::Arc};

const TT: &[u8] = include_bytes!("../data/font/simple.ttf");
fn face(bytes: &[u8]) -> Arc<Face> {
    Arc::new(Face::parse(bytes.into(), 0).unwrap())
}

pub(in crate::vector::raster) fn run(t: &mut Checks) {
    let dir = Scratch::new();
    let files: Vec<_> = (0..20).map(|i| dir.file(&format!("f{i}"), TT)).collect();
    let mut nodes = vec![];
    let mut insert = |f| {
        nodes.push(Node::fill(Path::rect(Rect::new(0., 0., 2., 2.)), [0, 0, 0, 255]).glyph(f, 1))
    };
    for i in 0..=300 {
        if i % 3 == 0 {
            insert(face(&std::fs::read(&files[i % 20]).unwrap()));
        } else {
            for _ in 0..i % 5 {
                insert(face(TT))
            }
        }
    }
    let mut cache = Cache::default();
    let mut img = blank(4, 4, [0; 4]);
    let mut fuel = 10_000_000;
    let mut budget = Budget {
        fuel: &mut fuel,
        stop: &|| false,
    };
    let mut scan = Scan::default();
    let mut drawn = 0;
    for n in &nodes {
        drawn +=
            usize::from(cache.draw(n, Matrix::ID, &mut img, &mut scan, &mut budget) == Some(true));
    }
    let keys: HashSet<_> = cache.masks.keys().map(|k| k.face).collect();
    t.eq(
        4323,
        (drawn, keys.len(), keys.contains(&0)),
        (nodes.len(), nodes.len(), false),
    );

    // Rust reserves per-document slots when selecting a new face. Measure
    // its limit, then request five faces with one and zero slots remaining.
    let reserve = |start: i32, request: i32| {
        let mut book = Book::new(&|_, _, _| Some(face(TT)));
        let mut seen = HashSet::new();
        for i in 0..start + request {
            if !seen.insert(book.select(&format!("f{i}"), false, false)) {
                break;
            }
        }
        seen.len().saturating_sub(start as usize)
    };
    let cap = reserve(0, 100000) as i32;
    t.eq(
        4324,
        (
            reserve(0, 0),
            reserve(0, -3),
            cap,
            reserve(cap - 1, 5),
            reserve(cap, 5),
        ),
        (0, 0, 4096, 1, 0),
    );

    // The production key is a struct. Use distinct face identities with
    // identical transforms and phases so no other field can mask aliasing.
    let max = usize::try_from((1u64 << 35) - 2).unwrap_or(usize::MAX);
    let key = |face, id| Key {
        face,
        id,
        linear: [65536, 0, 0, 65536],
        x: 0,
        y: 0,
    };
    let mut keys = HashSet::new();
    let mut distinct = true;
    for f in [1, 2, 3, max - 1, max] {
        for gid in [0, 1, 0x1ffff] {
            distinct &= keys.insert(key(f, gid));
        }
        distinct &= key(f, 5) != key(0, 5);
    }
    t.ok(4325, distinct && keys.iter().all(|k| k.face > 0));
}
