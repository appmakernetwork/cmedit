//! Sparse TrueType tables for the functions in TextShapeSpec.mkMockFont.
//! The original passes lookup functions. Here the production cmap, GPOS,
//! kern and horizontal metric readers all participate. No system font,
//! outline data or external font generator is required for these cases.
use crate::vector::font::Face;
use std::sync::Arc;

fn words(numbers: &[u16]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_be_bytes()).collect()
}
fn layout() -> Vec<u8> {
    words(&[
        1,
        0,
        10,
        30,
        44, // GPOS header
        1,
        0x6c61,
        0x746e,
        8,
        4,
        0,
        0,
        0xffff,
        1,
        0, // latn default language
        1,
        0x6b65,
        0x726e,
        8,
        0,
        1,
        0, // kern feature
        1,
        4,
        2,
        0,
        1,
        8, // pair-positioning lookup
        1,
        26,
        4,
        0,
        2,
        14,
        20, // pair sets
        1,
        86,
        (-120i16) as u16,
        1,
        65,
        (-100i16) as u16,
        1,
        2,
        65,
        86, // coverage, A then V
    ])
}
fn build(name: &str, entries: &[(char, u16, u16)], pairs: bool) -> Face {
    build_with_bounds(name, entries, pairs, &[])
}
fn build_with_bounds(
    name: &str,
    entries: &[(char, u16, u16)],
    pairs: bool,
    rects: &[[i16; 4]],
) -> Face {
    let mut map = entries.to_vec();
    map.sort_by_key(|e| e.0);
    let count = map.iter().map(|e| e.1).max().unwrap_or(0) + 1;
    let mut widths = vec![500u16; count as usize];
    let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
    cmap.extend((16 + 12 * map.len() as u32).to_be_bytes());
    cmap.extend(0u32.to_be_bytes());
    cmap.extend((map.len() as u32).to_be_bytes());
    for (c, g, w) in map {
        cmap.extend((c as u32).to_be_bytes().repeat(2));
        cmap.extend((g as u32).to_be_bytes());
        widths[g as usize] = w;
    }
    let mut hhea = vec![0; 34];
    hhea.extend(count.to_be_bytes());
    let mut head = vec![0; 18];
    head.extend(1000u16.to_be_bytes());
    let hmtx = widths.into_iter().flat_map(|w| words(&[w, 0])).collect();
    let mut glyf = vec![];
    let mut loca = vec![];
    if !rects.is_empty() {
        assert_eq!(rects.len(), count as usize);
        for &[left, low, right, high] in rects {
            loca.push(u16::try_from(glyf.len() / 2).unwrap());
            if left == right {
                continue;
            }
            // A single contour with four on-curve points. Both coordinate
            // arrays contain signed deltas and use the short loca format.
            glyf.extend(words(&[
                1,
                left as u16,
                low as u16,
                right as u16,
                high as u16,
                3,
                0,
                0x0101,
                0x0101,
                left as u16,
                (right - left) as u16,
                0,
                (left - right) as u16,
                low as u16,
                0,
                (high - low) as u16,
                0,
            ]));
        }
        loca.push(u16::try_from(glyf.len() / 2).unwrap());
    }
    let mut tables = vec![
        (b"head", head),
        (b"maxp", words(&[1, 0, count])),
        (b"hhea", hhea),
        (b"cmap", cmap),
        (b"hmtx", hmtx),
        (b"loca", words(&loca)),
        (b"glyf", glyf),
    ];
    if pairs {
        tables.push((b"GPOS", layout()));
        // Deliberately disagree on AV. Only the old table supplies To.
        tables.push((
            b"kern",
            words(&[
                0,
                1,
                0,
                26,
                1,
                2,
                0,
                0,
                0,
                65,
                86,
                (-50i16) as u16,
                84,
                111,
                (-80i16) as u16,
            ]),
        ));
    }
    let mut bytes = words(&[1, 0, tables.len() as u16, 0, 0, 0]);
    let mut off = 12 + 16 * tables.len();
    for (tag, body) in &tables {
        bytes.extend(*tag);
        bytes.extend(0u32.to_be_bytes());
        bytes.extend((off as u32).to_be_bytes());
        bytes.extend((body.len() as u32).to_be_bytes());
        off += body.len();
    }
    for (_, body) in tables {
        bytes.extend(body)
    }
    let mut face = Face::parse(bytes.into(), 0).unwrap();
    face.family = name.into();
    face
}
pub(in crate::formats::docx) fn mock(name: &str, entries: &[(char, u16, u16)]) -> Arc<Face> {
    Arc::new(build(name, entries, false))
}
pub(super) fn latin() -> Arc<Face> {
    let mut glyphs: Vec<_> = (' '..='~')
        .map(|c| {
            let w = match c {
                'i' => 278,
                'W' => 944,
                'A' | 'V' => 722,
                'T' => 611,
                ' ' => 250,
                _ => 500,
            };
            (c, c as u16, w)
        })
        .collect();
    glyphs.extend([
        ('é', 200, 444),
        ('ß', 201, 500),
        ('\u{301}', 202, 0),
        ('\u{ad}', 203, 333),
    ]);
    Arc::new(build("MockLatin", &glyphs, true))
}
#[test]
fn mock_provides_both_kinds_of_pair_adjustment() {
    let f = latin();
    assert_eq!(f.units, 1000.);
    assert_eq!(f.glyph('é'), Some(200));
    assert_eq!(f.glyph('\u{ad}'), Some(203));
    assert_eq!(f.advance(65), 0.722);
    assert_eq!(f.kern(65, 86), -0.05);
    assert_eq!(f.pair_adjustment(65, 86), -0.12);
    assert_eq!(f.pair_adjustment(86, 65), -0.10);
    assert_eq!(f.pair_adjustment(84, 111), -0.08);
}

/// DocxMathSpec.probeKit. Keep both the advance and the ink box for each
/// character, including the non-BMP italic forms selected by the composer.
pub(in crate::formats::docx) fn math() -> Arc<Face> {
    static FACE: std::sync::OnceLock<Arc<Face>> = std::sync::OnceLock::new();
    FACE.get_or_init(|| {
        let mut glyphs = vec![];
        let mut rects = vec![[0; 4]];
        for c in (' '..='~')
            .chain('\u{a0}'..='\u{ff}')
            .chain('\u{300}'..='\u{3ff}')
            .chain('\u{2000}'..='\u{23ff}')
            .chain('\u{27c0}'..='\u{27ff}')
            .chain('\u{1d400}'..='\u{1d7ff}')
        {
            let advance = match c {
                'w' | 'm' | 'W' | 'M' => 750,
                'i' | 'l' | '1' | '\u{1d456}' => 350,
                '∑' | '∫' | '∏' => 720,
                _ => 550,
            };
            let bounds = match c {
                '−' | '-' => [80, 220, advance - 80, 300],
                'g' | 'p' | 'q' | 'y' | '\u{1d454}' | '\u{1d45d}' | '\u{1d466}' => {
                    [0, -200, advance, 450]
                }
                'x' | 'a' | 'c' | 'e' | 'n' | '\u{1d465}' | '\u{1d44e}' | '\u{1d450}'
                | '\u{1d452}' | '\u{1d45b}' => [0, 0, advance, 450],
                '∑' | '∫' | '∏' => [0, -250, advance, 750],
                _ => [0, 0, advance, 700],
            };
            glyphs.push((c, rects.len() as u16, advance as u16));
            rects.push(bounds);
        }
        Arc::new(build_with_bounds("Cambria Math", &glyphs, false, &rects))
    })
    .clone()
}
#[test]
fn math_probe_has_the_reference_axis_and_ink() {
    let f = math();
    let minus = f.glyph('−').unwrap();
    assert_eq!(f.vertical_bounds(minus), Some((-0.30, -0.22)));
    assert_eq!(f.advance(f.glyph('𝑖').unwrap()), 0.35);
    assert_eq!(
        f.vertical_bounds(f.glyph('𝑔').unwrap()),
        Some((-0.45, 0.20))
    );
    assert!(!f.path(minus).0.is_empty());
}
