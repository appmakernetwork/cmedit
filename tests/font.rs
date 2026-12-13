//! The small binary files here are the synthetic fonts built by FontSpec.hs.
use cmedit_rs::vector::{
    Point, Verb,
    font::{
        Face, face_count,
        names::{self, Encoding},
    },
};
fn face(b: &[u8]) -> Face {
    Face::parse(b.into(), 0).unwrap()
}
const TTF: &[u8] = include_bytes!("data/font/simple.ttf");
#[test]
fn true_type_tables_names_and_metrics() {
    let f = face(TTF);
    assert_eq!(f.count, 7);
    assert_eq!(f.family, "Test Sans");
    assert_eq!(f.full_name, "Test Sans Bold");
    assert!(f.bold && !f.italic);
    assert_eq!((f.metrics.ascent, f.metrics.descent), (0.8, -0.2));
    assert_eq!(
        [0, 1, 2, 3, 6, 99].map(|g| f.advance(g)),
        [0.5, 0.6, 0.7, 0.7, 0.7, 0.]
    );
    assert_eq!(
        "ABCabZ".chars().map(|c| f.glyph(c)).collect::<Vec<_>>(),
        [Some(1), Some(2), Some(3), Some(4), Some(5), None]
    );
    assert_eq!(f.code(1, 0, 0x42), Some(2));
    assert_eq!(
        [0, 1, 2, 3].map(|i| f.name(i)),
        [Some(".notdef"), Some("square"), Some("diamond"), Some("A")]
    );
    assert_eq!(f.named("diamond"), Some(2));
    assert_eq!(f.named("B"), Some(4));
    assert_eq!(f.kern(1, 2), -0.05);
    assert_eq!(f.kern(2, 1), 0.);
    let group = include_bytes!("data/font/collection.ttc").as_slice();
    assert_eq!(face_count(group), 2);
    assert_eq!(Face::parse(group.into(), 1).unwrap().count, 6);
    assert!(Face::parse(group.into(), 2).is_none());
}
fn origin(v: &Verb, x: f32, y: f32) {
    assert!(
        matches!(*v,Verb::Move(p) if (p-Point::new(x/1000.,-y/1000.)).length()<0.0001),
        "{v:?} at {x} {y}"
    )
}
#[test]
fn quadratic_composite_and_hostile_fonts() {
    let f = face(TTF);
    let path = f.path(1);
    assert_eq!(path.0.len(), 5);
    origin(&path.0[0], 0., 0.);
    origin(&f.path(2).0[0], 125., 175.);
    let p = f.path(3);
    origin(&p.0[0], 1000., -100.);
    origin(&p.0[5], -185., 145.);
    origin(&f.path(4).0[5], 500., 700.);
    assert!((1..100).contains(&f.path(5).0.len()));
    assert!(f.path(6).0.len() < 20_000);
    assert!(f.path(99).0.is_empty());
    let p = face(include_bytes!("data/font/components.ttf")).path(2);
    assert_eq!(p.0.len(), 5 * 1024);
    origin(&p.0[5 * 1023], 500. * 1023., 700. * 1023.);
}
#[test]
fn encodings() {
    assert_eq!(names::name(Encoding::CffStrings, 1), Some("space"));
    assert_eq!(names::name(Encoding::MacGlyphs, 36), Some("A"));
    assert_eq!(names::name(Encoding::WinAnsi, 128), Some("Euro"));
    assert_eq!(names::unicode("Euro"), Some('€'));
    assert_eq!(names::unicode("A.sc"), Some('A'));
    assert_eq!(names::unicode("u1F680"), Some('🚀'));
    assert_eq!(names::unicode("uniD800"), None);
}
#[test]
fn truncation_and_mutations_are_bounded() {
    let mut seed = 321u32;
    for i in 0..1200 {
        let mut bytes = TTF.to_vec();
        if i < bytes.len() {
            bytes.truncate(i)
        } else {
            for _ in 0..4 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                bytes[seed as usize % TTF.len()] ^= (seed >> 24) as u8;
            }
        }
        if let Some(f) = Face::parse(bytes.into(), 0) {
            for c in ['a', 'B', '🦀'] {
                let g = f.glyph(c).unwrap_or(2);
                let _ = f.name(g);
                let _ = f.path(g);
                let _ = f.advance(g);
            }
        }
    }
}
