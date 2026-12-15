//! The exact TextShapeSpec generator. The checksum below comes from
//! running genCases in that module and joining all 125 strings as
//! NUL-terminated UTF-8. Keep every case active even after a mismatch.
use super::*;
fn cases() -> Vec<String> {
    let mut seed = 0x123456789abcdef0u64;
    let mut next = || {
        seed = seed.wrapping_add(0x9e3779b97f4a7c15);
        let a = (seed ^ (seed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        let b = (a ^ (a >> 27)).wrapping_mul(0x94d049bb133111eb);
        b ^ (b >> 31)
    };
    let chars: Vec<_> = concat!(
        "AaVvTtOo0123456789 -/\n\r()[]{}.,:;!?",
        "$%\"'ßé\u{301}\u{302}\u{ad}\u{a0}\u{200b}\u{200d}\u{2011}—\u{2028}\u{2060}",
        "中文。「」あっא\u{f0b7}\u{fffc}★"
    )
    .chars()
    .collect();
    let mut out = vec![
        "".to_owned(),
        "A".into(),
        "AV".into(),
        "a\u{301}\u{302}".into(),
        "aßb".into(),
    ];
    for _ in 0..120 {
        let len = next() % 46;
        let s = (0..len)
            .map(|_| chars[(next() % chars.len() as u64) as usize])
            .collect();
        out.push(s)
    }
    let bytes = out
        .iter()
        .flat_map(|s| s.bytes().chain([0]))
        .collect::<Vec<_>>();
    assert_eq!(
        (
            out.len(),
            bytes.len(),
            crate::formats::inflate::crc32(&bytes)
        ),
        (125, 5021, 0x7c252e29)
    );
    out
}
fn fonts() -> [Arc<Face>; 3] {
    [
        latin(),
        mock(
            "MockEA",
            &[
                ('中', 1, 1000),
                ('文', 2, 1000),
                ('。', 3, 1000),
                ('「', 4, 1000),
                ('」', 5, 1000),
                ('あ', 6, 1000),
                ('っ', 7, 1000),
                ('\u{302}', 8, 0),
            ],
        ),
        mock("MockCs", &[('א', 1, 600), ('★', 2, 800)]),
    ]
}
const FONTS: &str = "w:ascii='MockLatin' w:hAnsi='MockLatin' w:eastAsia='MockEA' w:cs='MockCs'";
const KERN: &str = "<w:kern w:val='2'/>";
const SMALL: &str = "<w:smallCaps/>";
const ALL: &str =
    "<w:caps/><w:vertAlign w:val='superscript'/><w:spacing w:val='20'/><w:w w:val='125'/>";
fn props(s: &str, faces: &[Arc<Face>]) -> Font {
    let find = |name: &str, _, _| faces.iter().find(|f| f.family == name).cloned();
    let xml = format!("<w:rPr><w:rFonts {FONTS}/><w:sz w:val='22'/>{s}</w:rPr>");
    let pkg = Package::default();
    let mut sheet = Sheet::new(&pkg, None, &find);
    let fmt = sheet.run(&Format::default(), node::tree(&xml).as_ref());
    Arc::into_inner(sheet.font(fmt)).unwrap()
}
fn delta(f: &Font, left: char, right: char) -> i64 {
    let (a, em) = f.display(left);
    let (b, em2) = f.display(right);
    if em != em2
        || ZW.contains(left)
        || matches!(left, '\u{301}' | '\u{302}')
        || !paint::visible(a)
        || !paint::visible(b)
    {
        return 0;
    }
    let (Some(l), Some(r)) = (f.face.glyph(a), f.face.glyph(b)) else {
        return 0;
    };
    let kern = grid(f.face.pair_adjustment(l, r) * em);
    let width = grid(f.face.advance(l) * em);
    let scale = (100. * f.fmt.scale).round() as i64;
    let spacing = grid(f.fmt.spacing).clamp(-1584 * 1280, 1584 * 1280);
    let apply = |v: i64| (((width + v) * scale + 50).div_euclid(100) + spacing).clamp(0, MAX);
    apply(kern) - apply(0)
}
fn split_mismatches(f: &Font, s: &str, cuts: &[usize], kern: bool) -> usize {
    let chars = s.chars().collect::<Vec<_>>();
    let full = measure(f, s);
    let mut failures = 0;
    for (k, (i, _)) in s.char_indices().enumerate().skip(1) {
        if !cuts.contains(&k) {
            continue;
        }
        let expected = if kern {
            delta(f, chars[k - 1], chars[k])
        } else {
            0
        };
        if full - measure(f, &s[..i]) - measure(f, &s[i..]) != expected {
            failures += 1
        }
    }
    failures
}
#[test]
fn boundary_kerning_control_uses_both_tables() {
    let f = props(KERN, &fonts());
    assert!(delta(&f, 'A', 'V') < 0 && delta(&f, 'T', 'o') < 0);
    assert_eq!(split_mismatches(&f, "AVATo", &[1, 2, 3, 4], true), 0);
}
pub(super) fn run(t: &mut Checks) {
    let faces = fonts();
    let resolve = |name: &str, _, _| faces.iter().find(|f| f.family == name).cloned();
    let cases = cases();
    let modes =
        ["", KERN, &format!("{KERN}{SMALL}"), &format!("{KERN}{ALL}")].map(|s| props(s, &faces));
    let no_kern = [
        "",
        SMALL,
        "<w:caps/><w:spacing w:val='20'/><w:w w:val='115'/>",
    ]
    .map(|s| props(s, &faces));
    let mut errors = [0; 6];
    for s in &cases {
        let runs = route(s, FONTS, &resolve);
        errors[0] += usize::from(
            !runs.iter().map(|r| r.1).eq(s.chars()) || runs.iter().any(|r| r.0.is_empty()),
        );
        let cuts = breaks::cuts(s);
        for (i, f) in modes.iter().enumerate() {
            let g = f.shape(s);
            let covered = g.iter().map(|g| g.ch).eq(s.chars())
                && g.iter().all(|g| (0..=MAX).contains(&g.units()))
                && g.iter().map(Glyph::units).sum::<i64>() == measure(f, s);
            errors[1] += usize::from(!covered);
            if i > 0 {
                errors[3] += split_mismatches(f, s, &cuts, true)
            }
            errors[4] += usize::from(!tail(f, s));
        }
        for f in &no_kern {
            errors[2] += split_mismatches(f, s, &cuts, false);
        }
        errors[5] += usize::from(!breaks::suffix(s));
        errors[5] += usize::from(!breaks::suffix_disabled(s));
    }
    for (i, n) in errors.into_iter().enumerate() {
        t.eq(8321 + i, n, 0);
    }
    let hostile = [
        String::new(),
        format!(
            "\0\u{1}\u{7f}{}{}\u{ffff}\u{10ffff}",
            String::from_utf16_lossy(&[0xd800]),
            String::from_utf16_lossy(&[0xdfff])
        ),
        format!("a{}", "\u{301}".repeat(250)),
        "\u{301}".repeat(250),
        "AV中\u{ad}\u{301} ".repeat(10000),
    ];
    let mut total = 0i128;
    let mut all_valid = true;
    for style in [
        "",
        "<w:sz w:val='0'/><w:kern w:val='-5'/><w:spacing w:val='-2305843009213693952'/><w:w w:val='-10'/><w:position w:val='2305843009213693951'/>",
        "<w:sz w:val='-20'/><w:kern w:val='1'/><w:spacing w:val='2305843009213693951'/><w:w w:val='99999'/><w:smallCaps/><w:vertAlign w:val='subscript'/>",
        &format!("{ALL}<w:sz w:val='100000'/>{KERN}"),
    ] {
        let f = props(style, &faces);
        for s in &hostile {
            let assignments = route(s, FONTS, &resolve);
            let glyphs = f.shape(s);
            let count = breaks::length(s);
            let w = measure(&f, s);
            total += assignments.len() as i128
                + glyphs.len() as i128
                + w as i128
                + count as i128
                + grid(f.metrics()[0]) as i128;
            all_valid &= glyphs.len() == count && assignments.len() == count;
        }
    }
    t.ok(8327, all_valid && total >= 0);
}
