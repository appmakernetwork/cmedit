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
fn ink_bounds_convert_both_sides_of_the_baseline_to_page_coordinates() {
    // The square is the first outline in the synthetic font. Move its
    // lower edge above and below the baseline, like a minus and a descender.
    let record = TTF[12..]
        .as_chunks::<16>()
        .0
        .iter()
        .find(|r| &r[..4] == b"glyf")
        .unwrap();
    let start = u32::from_be_bytes(record[8..12].try_into().unwrap()) as usize;
    for (y_min, expected) in [(-250_i16, 0.25), (0, 0.), (120, -0.12)] {
        let mut bytes = TTF.to_vec();
        bytes[start + 4..start + 6].copy_from_slice(&y_min.to_be_bytes());
        assert_eq!(face(&bytes).vertical_bounds(1), Some((-0.7, expected)));
    }
}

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

#[test]
fn cff_widths_names_and_charstring_programs() {
    let f = face(include_bytes!("data/font/example.cff"));
    assert_eq!(
        (f.ps_name.as_str(), f.family.as_str(), f.style.as_str()),
        ("TestCFF", "custom", "Bold")
    );
    assert_eq!(f.count, 5);
    assert!(f.bold);
    for (i, n) in [".notdef", "A", "acute", "Aacute", "custom"]
        .iter()
        .enumerate()
    {
        assert_eq!(f.name(i), Some(*n));
        assert_eq!(f.named(n), Some(i))
    }
    assert_eq!(f.glyph('A'), Some(1));
    assert_eq!(f.glyph('Á'), Some(3));
    assert_eq!(f.builtin(65), Some(1));
    assert_eq!(f.builtin(194), Some(2));
    assert_eq!(f.builtin(97), None);
    assert!((f.advance(1) - 0.65).abs() < 1e-5);
    assert_eq!(f.advance(2), 0.5);
    let a = f.path(1);
    assert_eq!(a.0.len(), 7);
    origin(&a.0[0], 10., 20.);
    assert!(matches!(a.0[5],Verb::Cubic(_,_,p) if (p-Point::new(0.03,-0.09)).length()<1e-6));
    let c = f.path(3);
    assert_eq!(c.0.len(), 10);
    origin(&c.0[7], 300., 500.);
    let d = f.path(4);
    assert_eq!(d.0.len(), 4);
    origin(&d.0[0], 10., 0.);
    let hostile = face(include_bytes!("data/font/bad.cff"));
    for gid in 0..5 {
        assert!(hostile.path(gid).0.len() < 25)
    }
    assert!(hostile.path(1).0.len() > 3);
    assert_eq!(hostile.path(4).0.len(), 3)
}
#[test]
fn cid_keyed_cff_scales_each_dictionary() {
    let f = face(include_bytes!("data/font/cid.cff"));
    assert!(f.is_cid());
    assert_eq!(
        [0, 100, 101, 102, 103].map(|n| f.cid(n)),
        [Some(0), Some(1), Some(2), Some(3), None]
    );
    assert_eq!(f.name(1), None);
    for i in [1, 2] {
        assert!((f.advance(i) - i as f32).abs() < 1e-5);
        let rect = f.path(i).bounds().unwrap();
        assert!((rect.w - i as f32 * 0.1).abs() < 1e-6)
    }
}

#[test]
fn pfa_binary_hex_and_pfb_charstrings() {
    for bytes in [
        include_bytes!("data/font/example.pfa").as_slice(),
        include_bytes!("data/font/hex.pfa").as_slice(),
        include_bytes!("data/font/example.pfb").as_slice(),
    ] {
        let f = face(bytes);
        assert!(f.is_type1() && f.bold && f.italic && f.fixed);
        assert_eq!(f.count, 7);
        assert_eq!(f.family, "Test (Serif)");
        assert_eq!(f.ps_name, "TestT1");
        assert_eq!(f.name(0), Some(".notdef"));
        assert_eq!(f.named("B"), Some(2));
        assert_eq!(f.advance(1), 0.5);
        let a = f.path(1);
        origin(&a.0[0], 20., 0.);
        assert_eq!(a.0.len(), 5);
        let b = f.path(2);
        origin(&b.0[0], 0., 100.);
        assert_eq!(b.0.len(), 5);
        assert!(matches!(b.0[1],Verb::Cubic(_,_,p) if (p-Point::new(0.1,-0.12)).length()<1e-5));
        let c = f.path(4);
        origin(&c.0[5], 40., 200.);
        assert_eq!(c.0.len(), 9);
        origin(&f.path(5).0[0], 3.5, 0.);
        assert!((3..20).contains(&f.path(6).0.len()));
        assert_eq!(
            [65, 66, 193].map(|n| f.builtin(n)),
            [Some(1), Some(2), Some(4)]
        );
        assert_eq!(f.glyph('Á'), Some(4));
    }
}
#[test]
fn malformed_programs_and_missing_table_data() {
    for bytes in [
        include_bytes!("data/font/example.pfa").as_slice(),
        include_bytes!("data/font/example.pfb").as_slice(),
        include_bytes!("data/font/cid.cff").as_slice(),
        include_bytes!("data/font/example.cff").as_slice(),
    ] {
        for i in 0..bytes.len() {
            if let Some(f) = Face::parse(bytes[..i].into(), 0) {
                let _ = f.path(1);
            }
            let mut variant = bytes.to_vec();
            variant[i] ^= 255;
            if let Some(f) = Face::parse(variant.into(), 0) {
                for g in 0..f.count.min(5) {
                    let _ = f.path(g);
                    let _ = f.advance(g);
                }
            }
        }
    }
}
