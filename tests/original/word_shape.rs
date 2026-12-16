//! TextShapeSpec and DocModelSpec's shaping contract. Word stores its
//! source character in each glyph and resolves the glyph ID during paint.
//! Inspect both the selected face and the glyph that actually draws.
use super::{
    self as lines,
    super::{
        model::{self, *},
        node,
        original_word_model::resolve,
        original_xml_ns::document,
        package::Package,
        paint, parse,
        style::Sheet,
    },
    Glyph, grid, pt,
};
use crate::{
    formats::zip::original_archive::package as archive,
    original::Checks,
    vector::font::{self, Face},
};
use std::{io::Cursor, sync::Arc};
#[path = "word_breaks.rs"]
mod breaks;
#[path = "shape_cases.rs"]
mod cases;
#[path = "shape_font.rs"]
pub(in crate::formats::docx) mod shape_font;
use shape_font::{latin, mock};
const EM: i64 = 14080;
const MAX: i64 = 1 << 31;
const ZW: &str = "\u{ad}\u{200b}\u{200c}\u{200d}\u{2060}\u{feff}";

pub(crate) fn run(t: &mut Checks) {
    breaks::run(t);
    slots(t);
    items(t);
    symbols(t);
    model_shapes(t);
    measurement(t);
    metrics(t);
    real_fonts(t);
    cases::run(t);
    optional_math_font();
}
fn empty() -> Font {
    let pkg = Package::default();
    let mut sheet = Sheet::new(&pkg, None, &|_, _, _| None);
    let f = sheet.font(Format {
        size: 10.,
        ..Default::default()
    });
    Arc::into_inner(f).unwrap()
}
fn gid(f: &Font, c: char) -> i32 {
    let ch = f.display(c).0;
    if paint::visible(ch) {
        f.face.glyph(ch).unwrap_or(0) as i32
    } else {
        -1
    }
}
fn gids(f: &Font, s: &str) -> Vec<i32> {
    f.shape(s)
        .iter()
        .flat_map(|g| f.letters(g.ch))
        .map(|ch| {
            if paint::visible(ch) {
                f.face.glyph(ch).unwrap_or(0) as i32
            } else {
                -1
            }
        })
        .collect()
}
fn adv(f: &Font, s: &str) -> Vec<i64> {
    f.shape(s).iter().map(Glyph::units).collect()
}
fn sum(f: &Font, s: &str) -> i64 {
    f.shape(s).iter().map(Glyph::units).sum()
}
fn requested(name: &str, props: &str, resolve: &font::Resolver<'_>) -> Font {
    let xml = format!(
        "<w:rPr><w:rFonts w:ascii='{name}' w:hAnsi='{name}' w:eastAsia='{name}' w:cs='{name}'/>{props}</w:rPr>"
    );
    let pkg = Package::default();
    let mut sheet = Sheet::new(&pkg, None, resolve);
    // TextShapeSpec builds the measurement runs with rpSizeHp = 22.
    let fmt = sheet.run(
        &Format {
            size: 11.,
            ..Default::default()
        },
        node::tree(&xml).as_ref(),
    );
    Arc::into_inner(sheet.font(fmt)).unwrap()
}
type Output = Vec<(String, char, i32, i64)>;
fn route(s: &str, attrs: &str, resolve: &font::Resolver<'_>) -> Output {
    let xml = document(&format!(
        "<w:p><w:r><w:rPr><w:rFonts {attrs}/><w:sz w:val='20'/></w:rPr><w:t>{s}</w:t></w:r></w:p>"
    ));
    let zip = archive(&[("word/document.xml", &xml)]);
    let pkg = Package::read(Cursor::new(zip), &|| false).unwrap();
    let m = parse::document(&pkg, resolve, &|| false).unwrap();
    let Block::Para(p) = &m.blocks[0] else {
        unreachable!()
    };
    let mut out = vec![];
    for r in &p.runs {
        if let Inline::Text(text) = &r.content {
            let f = &r.font;
            for g in f.shape(text) {
                out.push((f.face.family.clone(), g.ch, gid(f, g.ch), g.units()));
            }
        }
    }
    out
}
const ATTRS: &str = "w:ascii='FAscii' w:hAnsi='FHAnsi' w:eastAsia='FEA' w:cs='FCs'";
fn slots(t: &mut Checks) {
    let resolve = |family: &str, _, _| Some(mock(family, &[]));
    let slots = |hint: &str, s: &str| {
        route(s, &format!("{ATTRS} w:hint='{hint}'"), &resolve)
            .into_iter()
            .map(|r| r.0)
            .collect::<Vec<_>>()
    };
    let check = |h, s: &str, want: &str| slots(h, s) == vec![want; s.chars().count()];
    let hints = ["default", "eastAsia", "cs"];
    for (id, group, want) in [
        (8251, "\0 Az0~\u{7f}", "FAscii"),
        (
            8252,
            "\u{5d0}\u{627}\u{710}\u{780}\u{915}\u{e01}\u{f40}\u{1000}\u{1780}\u{fb1d}\u{fe8d}",
            "FCs",
        ),
        (
            8253,
            "\u{1100}\u{2e80}。あア中가\u{f900}\u{fe30}！\u{20000}",
            "FEA",
        ),
        (8254, "ÀßéÿĀ😀", "FHAnsi"),
    ] {
        t.eq(id, hints.map(|h| check(h, group, want)), [true; 3]);
    }
    let ambiguous = "¡\u{a7}\u{ad}°×÷\u{301}αЖ—→✓\u{f0b7}\u{f0fc}ﬁ";
    for (id, h, want) in [
        (8255, "default", "FHAnsi"),
        (8256, "eastAsia", "FEA"),
        (8257, "cs", "FCs"),
    ] {
        t.ok(id, check(h, ambiguous, want));
    }
    // Like Text.pack, the UTF-16 boundary converts an unpaired surrogate
    // to the replacement character. Rust char itself excludes surrogates.
    t.ok(
        8258,
        check("default", &String::from_utf16_lossy(&[0xd800]), "FHAnsi")
            && check("eastAsia", &String::from_utf16_lossy(&[0xdfff]), "FHAnsi"),
    );
    t.ok(
        8236,
        slots("default", "aé中א—") == ["FAscii", "FHAnsi", "FEA", "FCs", "FHAnsi"]
            && check("eastAsia", "—", "FEA"),
    );
}
fn items(t: &mut Checks) {
    let faces = [
        mock("FAscii", &[('a', 1, 500), ('b', 2, 500), ('\u{301}', 3, 0)]),
        mock("FHAnsi", &[('é', 1, 500), ('\u{308}', 2, 0)]),
        mock("FEA", &[('中', 1, 1000)]),
        mock("FCs", &[('א', 1, 600)]),
        mock(
            "FFb",
            &[('z', 9, 500), ('\u{302}', 10, 0), ('\u{fe0f}', 11, 0)],
        ),
    ];
    let actual = |s| {
        route(s, ATTRS, &|name, _, _| {
            // The original installs FFb at the tail of each slot chain.
            let key = if name == "sans-serif" { "FFb" } else { name };
            faces.iter().find(|f| f.family == key).cloned()
        })
    };
    let keys = |s| {
        actual(s)
            .into_iter()
            .map(|r| {
                faces
                    .iter()
                    .position(|f| f.family == r.0)
                    .map_or(0, |id| id + 1)
            })
            .collect::<Vec<_>>()
    };
    t.ok(8259, keys("").is_empty());
    t.eq(8260, keys("aé中א"), [1, 2, 3, 4]);
    t.eq(8261, keys("azb"), [1, 5, 1]);
    t.ok(
        8262,
        keys("aqb") == [1, 1, 1] && actual("aqb").iter().map(|r| r.2).eq([1, 0, 2]),
    );
    let unresolved = route("ab", ATTRS, &|_, _, _| None);
    t.eq(
        8263,
        (
            unresolved.iter().all(|r| r.0.is_empty()),
            unresolved.iter().map(|r| r.3).collect::<Vec<_>>(),
        ),
        (true, vec![6400, 6400]),
    );
    t.eq(8264, keys("a\u{301}"), [1, 1]);
    t.eq(8265, keys("a\u{303}"), [1, 1]);
    t.eq(8266, keys("a\u{302}"), [1, 5]);
    t.eq(
        8267,
        [keys("a\u{fe0f}"), keys("z\u{fe0f}")],
        [vec![1, 5], vec![5, 5]],
    );
    t.eq(8268, keys("\u{302}"), [5]);
}
fn symbols(t: &mut Checks) {
    let real = mock("Symbol", &[('\u{f0b7}', 77, 460)]);
    let fallback = mock("Fallback", &[('•', 88, 350)]);
    let f = requested("Symbol", "", &|name, _, _| {
        Some(if name == "Symbol" {
            real.clone()
        } else {
            fallback.clone()
        })
    });
    t.ok(
        8269,
        Arc::ptr_eq(&real, &f.face) && gids(&f, "\u{f0b7}") == [77],
    );
    let sub = mock("SubSym", &[('a', 5, 500), ('α', 61, 631), ('•', 88, 350)]);
    let f = requested("Symbol", "", &|_, _, _| Some(sub.clone()));
    t.eq(8270, gids(&f, "\u{f061}\u{f0b7}"), [61, 88]);
    t.eq(8271, gids(&f, "a"), [61]);
    let first = mock("WdSub1", &[('✓', 13, 700)]);
    let second = mock("WdSub2", &[('✔', 14, 750)]);
    let lookup = |both: bool| {
        route("\u{f0fc}", "w:ascii='Wingdings'", &|name, _, _| {
            if name == "Wingdings" {
                Some(first.clone())
            } else {
                both.then(|| second.clone())
            }
        })
        .into_iter()
        .map(|r| (r.0, r.2))
        .collect::<Vec<_>>()
    };
    t.eq(8272, lookup(true), [("WdSub2".to_string(), 14)]);
    t.eq(8273, lookup(false), [("WdSub1".to_string(), 13)]);
}

// Paragraph measurement is a separate path from Font::shape. Compare
// both with the exact expected advance, also for empty and mixed runs.
fn measure(f: &Font, text: &str) -> i64 {
    let font = Arc::new(Font {
        face: f.face.clone(),
        fmt: f.fmt.clone(),
    });
    let p = Paragraph {
        style: Default::default(),
        mark: font.clone(),
        line: 0,
        runs: vec![Run {
            font,
            content: Inline::Text(text.into()),
        }],
    };
    let atoms = lines::units(
        &p,
        lines::PageNumber {
            value: 1,
            format: "decimal",
        },
        &mut (1 << 20),
    )
    .unwrap();
    atoms.iter().map(|a| a.width).sum()
}
fn q(v: f64) -> i64 {
    (v * EM as f64).round_ties_even() as i64
}
fn standard(props: &str) -> Font {
    let face = latin();
    requested("MockLatin", props, &|_, _, _| Some(face.clone()))
}
fn tail(f: &Font, s: &str) -> bool {
    let glyphs = f.shape(s);
    s.char_indices()
        .enumerate()
        .all(|(k, (i, _))| f.shape(&s[i..]) == glyphs[k..])
        && f.shape("").is_empty()
}
fn model_shapes(t: &mut Checks) {
    let no_face = empty();
    let f = &no_face;
    let em = |size: &str| {
        grid(
            requested(
                "Times New Roman",
                &format!("<w:sz w:val='{size}'/>"),
                &|_, _, _| None,
            )
            .size(),
        )
    };
    t.eq(
        8225,
        [
            grid(Format::default().size),
            em("0"),
            em(&i64::MAX.to_string()),
        ],
        [12800, 1280, 3276 * 640],
    );
    t.eq(
        8226,
        [0.5, 0.00004, 0.00003, f32::NAN, f32::INFINITY, -0.5].map(|v| grid(v * 10.)),
        [6400, 1, 0, 0, 0, -6400],
    );
    let kern = |n| standard(&format!("<w:sz w:val='20'/><w:kern w:val='{n}'/>"));
    let plain = measure(&kern(0), "AV");
    t.eq(
        8227,
        [0, 20, 2, 28].map(|k| measure(&kern(k), "AV") < plain),
        [false, true, true, false],
    );
    let s = "hello, world";
    t.eq(
        8228,
        (measure(f, s), measure(f, ""), f.shape("").len()),
        (12 * 6400, 0, 0),
    );
    let gs = f.shape(s);
    t.ok(
        8229,
        gs.iter().map(|g| g.ch).eq(s.chars())
            && gs.iter().all(|g| g.units() >= 0)
            && sum(f, s) == measure(f, s),
    );
    t.eq(
        8230,
        (
            measure(f, "a\u{200b}b\u{ad}c\u{2060}\u{feff}"),
            adv(f, ZW),
            sum(f, " ") > 0,
        ),
        (3 * 6400, vec![0; 6], true),
    );
    t.ok(8231, tail(f, "ab\u{200b} cd中文 e-f"));
    let max = requested(
        "Times New Roman",
        "<w:sz w:val='9223372036854775807'/>",
        &|_, _, _| None,
    );
    t.ok(
        8232,
        adv(&max, &"W".repeat(50))
            .into_iter()
            .all(|w| (0..=MAX).contains(&w)),
    );
    t.eq(
        8233,
        measure(f, "hello, ") + measure(f, "world"),
        measure(f, s),
    );
    let items = route("ab中文 cd", "w:ascii='Times New Roman'", &|_, _, _| None);
    t.eq(
        8234,
        (
            items.iter().map(|i| i.1).collect::<String>(),
            items.iter().all(|i| i.0.is_empty()),
        ),
        ("ab中文 cd".to_string(), true),
    );
    let [a, d, _] = f.metrics().map(grid);
    let m = f.face.metrics;
    t.eq(
        8235,
        (
            a + d,
            a > d,
            paint::decoration_metric(f, m.underline).1 > 0.,
            paint::decoration_metric(f, m.strike).1 > 0.,
        ),
        (12800, true, true, true),
    );
    let resolve = |n: &str, _, _| Some(mock(n, &[]));
    let mut book = font::Book::new(&resolve);
    let id = book.select("  Arial ", true, false);
    let mut sheet = Sheet::new(&Package::default(), None, &resolve);
    let mut fmt = Format::default();
    fmt.style.bold = true;
    let chosen = sheet.font(fmt);
    t.ok(
        8237,
        id == book.select("arial", true, false)
            && id != book.select("Arial", false, false)
            && chosen.face.family.to_lowercase() == "times new roman"
            && chosen.fmt.style.bold,
    );
    let mut book = font::Book::word(&|_, _, _| None);
    let id = book.select("Nope", false, false);
    t.ok(8238, book.get(id).count == 0);

    let shape = |x: i32, y: i32, kind: &str| {
        let xml = document(&format!(
            "<w:p><w:r><w:drawing><wp:inline><wp:extent cx='{x}' cy='{y}'/>{kind}</wp:inline></w:drawing></w:r></w:p>"
        ));
        let pkg = Package::read(
            Cursor::new(archive(&[("word/document.xml", &xml)])),
            &|| false,
        )
        .unwrap();
        let (m, _) = super::super::original_word_model::resolve(&pkg);
        let o = super::super::original_word_model::objects(&m)[0];
        let mut flow = super::super::layout::Flow::new(&m, Default::default(), 48 << 20, &|| false);
        let p = flow.page(0).unwrap().0;
        let scene = paint::scene(&p, None, &|_, _, _| None, &|| false, None).unwrap();
        let cmds = match &scene.nodes[0].op {
            crate::vector::Kind::Group(g) => g.children.len().saturating_sub(1),
            _ => scene.nodes.len(),
        };
        ([grid(o.w), grid(o.h), grid(o.h - o.descent)], cmds)
    };
    let empty_box = shape(2977, -50, "");
    let labelled = shape(1270000, 508000, "<pic:pic descr='EMF picture'/>");
    let zero = shape(0, 508000, "<pic:pic descr='x'/>");
    t.eq(
        8248,
        (empty_box, labelled, zero.1),
        (([300, 0, 0], 0), ([128000, 51200, 51200], 2), 0),
    );
    t.eq(
        8249,
        (measure(f, "abcd"), a + d, measure(f, "")),
        (25600, 12800, 0),
    );
    t.eq(
        8250,
        shape(50 * 12700, 60 * 12700, "<wpg:wgp/>").0,
        [64000, 76800, 76800],
    );
}
fn measurement(t: &mut Checks) {
    let off = standard("");
    let on = standard("<w:kern w:val='22'/>");
    let a = q(0.722);
    let av = q(-0.120);
    t.ok(
        8274,
        gids(&off, "AV") == [65, 86]
            && adv(&off, "AV") == [a, a]
            && sum(&off, "AV") == 2 * a
            && measure(&off, "AV") == 2 * a,
    );
    t.eq(8275, adv(&standard("<w:kern w:val='24'/>"), "AV"), [a, a]);
    t.eq(8276, adv(&on, "AV"), [a + av, a]);
    t.eq(8277, adv(&on, "To"), [q(0.611) + q(-0.080), q(0.500)]);
    let spaced = standard("<w:spacing w:val='40'/>");
    let gs = spaced.shape("a\u{301}b");
    t.eq(
        8278,
        (
            gs.iter().map(Glyph::units).collect::<Vec<_>>(),
            Glyph::source_spans(&gs).collect::<Vec<_>>(),
        ),
        (
            vec![q(0.5) + 2560, 0, q(0.5) + 2560],
            vec![(0, 2), (0, 0), (2, 1)],
        ),
    );
    t.eq(
        8279,
        adv(&standard("<w:spacing w:val='-1000'/>"), "abc"),
        [0; 3],
    );
    t.eq(
        8280,
        adv(&standard("<w:spacing w:val='316800'/>"), "a"),
        [q(0.5) + 1584 * 1280],
    );
    let scaled = standard("<w:kern w:val='22'/><w:w w:val='150'/><w:spacing w:val='20'/>");
    t.ok(
        8281,
        scaled.fmt.scale == 1.5
            && adv(&scaled, "AV") == [(a + av) * 3 / 2 + 1280, a * 3 / 2 + 1280],
    );
    t.eq(
        8282,
        [0, 999].map(|v| standard(&format!("<w:w w:val='{v}'/>")).fmt.scale),
        [0.01, 6.],
    );
    let caps = standard("<w:caps/>");
    let input = "aßb";
    let shaped = caps.shape(input);
    t.eq(
        8283,
        (
            gids(&caps, input),
            shaped.iter().map(|g| g.ch).collect::<String>(),
        ),
        (vec![65, 83, 83, 66], input.to_owned()),
    );
    let small = standard("<w:smallCaps/>");
    t.ok(
        8284,
        ['A', 'b'].map(|c| grid(small.display(c).1)) == [EM, q(0.8)]
            && gids(&small, "Ab") == [65, 66]
            && small.metrics() == off.metrics(),
    );
    let sup = standard("<w:vertAlign w:val='superscript'/><w:position w:val='2'/>");
    let sub = standard("<w:vertAlign w:val='subscript'/><w:position w:val='-2'/>");
    t.eq(
        8285,
        [&sup, &sub].map(|f| {
            (
                grid(f.display('2').1),
                grid(f.shift()),
                f.metrics() == off.metrics(),
            )
        }),
        [
            (q(0.58), q(0.35) + 1280, true),
            (q(0.58), -q(0.14) - 1280, true),
        ],
    );
    let zw = standard("<w:spacing w:val='100'/><w:w w:val='200'/>");
    t.eq(
        8286,
        (gids(&zw, ZW), adv(&zw, ZW)),
        (vec![-1; 6], vec![0; 6]),
    );
    t.eq(8287, adv(&on, "A\u{ad}V"), [a, 0, a]);
    let plain = latin();
    let synth = latin();
    let f = requested("MockLatin", "<w:b/><w:i/>", &|_, b, i| {
        Some(if b && i { synth.clone() } else { plain.clone() })
    });
    t.ok(
        8288,
        measure(&off, "AVATAR") == measure(&f, "AVATAR") && Arc::ptr_eq(&synth, &f.face),
    );
    // The mock uses 5e8 units at 1000 upem. Encode the same ratio
    // directly, as a single advance in an hmtx table is only u16.
    let mut huge = mock("Huge", &[('X', 1, 50000)]);
    Arc::get_mut(&mut huge).unwrap().units = 0.1;
    let huge = Font {
        face: huge,
        fmt: Format::default(),
    };
    t.eq(8289, measure(&huge, "X"), MAX);
}

fn metric(f: &Font) -> [i64; 7] {
    let [a, d, g] = f.metrics().map(grid);
    let (ul, ut) = paint::decoration_metric(f, f.face.metrics.underline);
    let (st, th) = paint::decoration_metric(f, f.face.metrics.strike);
    [a, d, g, grid(ul), grid(ut), grid(-st), grid(th)]
}
fn metrics(t: &mut Checks) {
    let typo = font::Metrics {
        use_typo: true,
        typo: [0.85, -0.25, 0.1],
        ascent: 1.1,
        descent: -0.4,
        line_gap: 0.2,
        win: [1.2, -0.45],
        underline: (-0.12, 0.06),
        strike: (0.28, 0.05),
    };
    let face = |metrics| {
        let mut f = mock("Typo", &[]);
        Arc::get_mut(&mut f).unwrap().metrics = metrics;
        f
    };
    let sample = |m, size| {
        metric(&Font {
            fmt: Format {
                size,
                ..Default::default()
            },
            face: face(m),
        })
    };
    let m = sample(typo, 11.);
    t.eq(8290, m, [0.85, 0.25, 0.1, 0.12, 0.06, 0.28, 0.05].map(q));
    let bad = font::Metrics {
        typo: [0.; 3],
        ascent: 0.8,
        descent: -0.2,
        line_gap: 0.05,
        win: [0.8, -0.2],
        ..typo
    };
    t.eq(8291, &sample(bad, 11.)[..3], [0.8, 0.2, 0.05].map(q));
    let win = font::Metrics {
        use_typo: false,
        line_gap: 0.15,
        win: [0.88, -0.22],
        ..bad
    };
    t.eq(8292, &sample(win, 11.)[..3], [0.88, 0.22, 0.05].map(q));
    let zero = font::Metrics {
        ascent: 0.,
        descent: 0.,
        line_gap: 0.,
        win: [0.; 2],
        underline: (0., 0.),
        strike: (0., 0.),
        ..win
    };
    let z = sample(zero, 11.);
    t.eq(
        8293,
        ([z[0], z[1], z[2]], z[4] > 0, z[6] > 0),
        ([q(0.8), q(0.2), 0], true, true),
    );
    t.eq(
        8294,
        [sample(typo, pt(-100)), sample(typo, 0.)],
        [[0, 0, 0, 0, 1, 0, 1]; 2],
    );
    let got = requested("Typo", "", &|_, _, _| Some(face(typo)));
    let absent = requested("Typo", "", &|_, _, _| None);
    t.eq(
        8295,
        (metric(&got) == m, absent.metrics().map(grid)[..2].to_vec()),
        (true, vec![q(0.8), q(0.2)]),
    );
}

const TT: [&str; 5] = [
    "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
];
pub(crate) fn absent(id: usize) -> bool {
    let missing = |i: usize| matches!(std::path::Path::new(TT[i]).try_exists(), Ok(false));
    match id {
        8313..=8316 => missing(0),
        8317 | 10125..=10126 => missing(1),
        8318 => missing(2),
        8319 => missing(0) || missing(3),
        8320 => missing(0) || missing(4),
        _ => false,
    }
}
fn real_fonts(t: &mut Checks) {
    let load = |i: usize| {
        let data = std::fs::read(TT[i]).unwrap();
        Arc::new(Face::parse(data.into(), 0).unwrap())
    };
    let at = |face: Arc<Face>, size, kern| Font {
        face,
        fmt: Format {
            size,
            kern,
            ..Default::default()
        },
    };
    let tighten = |f: &Arc<Face>| {
        let measure_at = |kern| measure(&at(f.clone(), 18., kern), "AVATAR");
        measure_at(0.) - measure_at(1.)
    };
    if !absent(8313) {
        let face = load(0);
        let f = at(face.clone(), 18., 0.);
        t.ok(8313, (pt(measure(&f, "WAVE")) - 53.98242).abs() < 0.005);
        t.ok(8314, pt(tighten(&face)) > 5.);
        let m = metric(&at(face.clone(), 11., 0.));
        t.ok(
            8315,
            (pt(m[0] + m[1] + m[2]) - 12.65).abs() < 0.02 && m[4] > 0 && m[6] > 0,
        );
        let shy = "a\u{ad}b";
        t.ok(
            8316,
            face.glyph('\u{ad}').is_some()
                && matches!(&gids(&f, shy)[..], [_, -1, _])
                && adv(&f, shy)[1] == 0,
        );
        if !absent(8319) {
            let other = load(3);
            let out = route(
                "A★B",
                "w:ascii='Liberation Serif' w:hAnsi='DejaVu Sans'",
                &|name, _, _| {
                    Some(if name == "Liberation Serif" {
                        face.clone()
                    } else {
                        other.clone()
                    })
                },
            );
            t.ok(
                8319,
                face.glyph('★').is_none()
                    && other.glyph('★').is_some()
                    && out
                        .iter()
                        .map(|r| &r.0)
                        .eq([&face.family, &other.family, &face.family]),
            );
        }
        if !absent(8320) {
            let sym = load(4);
            let f = requested("Wingdings", "", &|name, _, _| {
                Some(if name == "Wingdings" {
                    face.clone()
                } else {
                    sym.clone()
                })
            });
            t.ok(8320, matches!(&gids(&f,"\u{f0d8}")[..],[g] if *g>0));
        }
    }
    if !absent(8317) {
        t.ok(8317, tighten(&load(1)) > 0);
    }
    if !absent(8318) {
        let widths = adv(&at(load(2), 11., 0.), "iWm01.");
        t.ok(
            8318,
            widths.len() == 6 && widths[0] > 0 && widths.iter().all(|v| *v == widths[0]),
        );
    }
}

// TextShapeSpec.hs:745 is conditional. No STIX was installed for the
// numbered Linux run, so this assertion has no ID. Keep it outside the
// published totals, even when a machine has the additional face.
fn optional_math_font() {
    const SYSTEM: &str = "/usr/share/fonts/opentype/stix/STIXTwoMath-Regular.otf";
    let path = match std::env::var_os("CMEDIT_TEST_STIX_MATH") {
        Some(path) => std::path::PathBuf::from(path),
        None if std::path::Path::new(SYSTEM).is_file() => SYSTEM.into(),
        None => return,
    };
    let bytes = std::fs::read(&path).expect("read the optional STIX Two Math font");
    let face = Face::parse(bytes.into(), 0).expect("parse STIX Two Math");
    let f = Font {
        face: Arc::new(face),
        fmt: Format {
            size: 11.,
            ..Default::default()
        },
    };
    let [ascent, descent, ..] = metric(&f);
    assert!(
        f.face.metrics.use_typo && ascent > 0 && descent > 0,
        "TextShapeSpec.hs:745 {:?} USE_TYPO_METRICS={}, ascent={ascent}, descent={descent}",
        path,
        f.face.metrics.use_typo
    );
    eprintln!(
        "Additional TextShapeSpec.hs:745 passed with {}",
        path.display()
    );
}
