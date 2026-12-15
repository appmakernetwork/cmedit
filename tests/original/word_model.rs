//! DocModelSpec. Test the production Twip64 grid at the point where
//! OOXML attribute readers and point-valued layout coordinates meet it.
use super::{
    PAGES, chart, draw, layout,
    lines::{self, grid, pt},
    math,
    model::*,
    node,
    number::format as number,
    objects,
    original_xml_ns::{document, eighth, emu, half, read, twip},
    package::{self, Package},
    paint, parse,
    style::{self, Sheet, Theme},
    table, units,
};
use crate::{
    formats::zip::original_archive::package as archive,
    original::Checks,
    vector::{Point, font},
};
use std::io::Cursor;

const MAX: i64 = 1 << 40;
pub(crate) fn run(t: &mut Checks) {
    units(t);
    numbers(t);
    sections(t);
    limits(t);
    walk::run(t);
}

fn units(t: &mut Checks) {
    let convert = |n: i64| emu(&n.to_string()).unwrap();
    t.eq(
        8143,
        [
            twip("20"),
            half("2"),
            eighth("8"),
            Some(grid(1.)),
            emu("12700"),
        ],
        [Some(1280); 5],
    );
    t.eq(
        8144,
        [grid(72.), twip("1440").unwrap(), convert(914400)],
        [92160; 3],
    );
    t.eq(8145, [convert(635), convert(0)], [64, 0]);
    let emus = (0..=2000).chain([
        9525, 12699, 12700, 12701, 360000, 914399, 914401, 7560000, 10692000, 123456789,
    ]);
    let pairs = emus.map(|n| (n, convert(n))).collect::<Vec<_>>();
    t.eq(
        8146,
        pairs
            .iter()
            .find(|(n, v)| (v * 635 - n * 64).abs() > 317)
            .copied(),
        None,
    );
    t.ok(8147, pairs.iter().all(|&(n, v)| convert(-n) == -v));
    t.ok(8148, (0..=2000).all(|n| convert(n) <= convert(n + 1)));
    t.eq(8149, [5, 4, 15].map(convert), [1, 0, 2]);
    let hi = i64::MAX.to_string();
    let lo = i64::MIN.to_string();
    t.eq(
        8150,
        (
            [convert(i64::MAX), convert(i64::MIN)],
            [
                twip(&hi),
                twip(&lo),
                half(&hi),
                eighth(&hi),
                Some(grid(i64::MAX as f32)),
                Some(grid(i64::MAX as f32 * 72.)),
            ]
            .map(|n| n.is_some_and(|n| n.unsigned_abs() <= MAX as u64)),
        ),
        ([MAX, -MAX], [true; 6]),
    );
    t.eq(
        8151,
        [f64::NAN, f64::INFINITY, 1e300, -1e300, 0.5].map(units::grid),
        [0, 0, MAX, -MAX, 640],
    );
    t.eq(
        8152,
        [1280, twip("12240").unwrap(), 1].map(pt),
        [1., 612., 1. / 1280.],
    );
    let pct50 = |(n, v): (i64, i64)| {
        let xml = format!("<w:tblW w:type='pct' w:w='{n}'/>");
        grid(-parse::width(node::tree(&xml).as_ref()) * pt(v))
    };
    t.eq(
        8153,
        [
            (5000, 12345),
            (2500, 100),
            (0, 100),
            (-5, 100),
            (1, 5000),
            (i64::MAX, 10),
        ]
        .map(pct50),
        [12345, 50, 0, 0, 1, 100],
    );
    t.eq(
        8154,
        [(100000, 777), (50000, 100), (-50000, 100), (100000, -9)]
            .map(|(n, x)| grid(objects::fraction(n as f32) * pt(x))),
        [777, 50, -50, -9],
    );
    let line = |(n, v)| {
        let xml = format!("<w:pPr><w:spacing w:line='{n}'/></w:pPr>");
        let mut s = ParagraphStyle::default();
        Theme::default().paragraph(&mut s, &node::tree(&xml).unwrap());
        let Leading::Auto(k) = s.leading else {
            unreachable!()
        };
        grid(lines::auto_height(pt(v), k))
    };
    t.eq(
        8155,
        [
            (240, 15360),
            (480, 15360),
            (276, 15360),
            (0, 15360),
            (-7, 240),
        ]
        .map(line),
        [15360, 30720, 17664, 64, 1],
    );
    let angle = |n| {
        let pkg = Package::default();
        let mut sheet = Sheet::new(&pkg, None, &|_, _, _| None);
        let font = sheet.font(Format::default());
        let s = format!("<w:drawing><a:xfrm rot='{n}'/></w:drawing>");
        objects::parse(
            &node::tree(&s).unwrap(),
            "",
            &pkg,
            &mut Default::default(),
            &mut sheet,
            &font,
        )
        .rotate
    };
    t.eq(
        8156,
        [
            (angle(5400000) - std::f64::consts::FRAC_PI_2).abs() < 1e-12,
            angle(0) == 0.,
            angle(21600000).abs() < 1e-12,
        ],
        [true; 3],
    );
    let scale = |(value, num, den)| grid(table::proportional(pt(value), pt(num), pt(den)));
    t.eq(
        8193,
        [
            (10, 3, 4),
            (7, 1, 2),
            (-7, 1, 2),
            (5, 5, 0),
            (MAX, MAX, MAX),
            (MAX, MAX, 1),
            (MAX, -MAX, 1),
            (1000, 250, 1000),
        ]
        .map(scale),
        [8, 4, -3, 0, MAX, MAX, -MAX, 250],
    );
    let cases = [0, 1, 7, 1279, 1281, 92160, 762394, MAX - 1, -12345];
    t.eq(8194, cases.map(|v| units::grid(units::points(v))), cases);
}
fn numbers(t: &mut Checks) {
    // A page start enters the formatter as usize. Exercise the signed
    // negative case through the actual Word page-number parser.
    let m = read(&document(
        "<w:p/><w:sectPr><w:pgNumType w:start='-3'/></w:sectPr>",
    ))
    .unwrap();
    let minus = number(m.sections[0].number.unwrap(), "decimal");
    t.eq(
        8157,
        [
            number(12, "decimal"),
            number(7, "decimalZero"),
            number(10, "decimalZero"),
            minus,
        ],
        ["12", "07", "10", "-3"],
    );
    t.ok(
        8158,
        [1, 26, 27, 28, 53].map(|n| number(n, "lowerLetter")) == ["a", "z", "aa", "bb", "aaa"]
            && number(3, "upperLetter") == "C"
            && number(0, "lowerLetter") == "0",
    );
    t.ok(
        8159,
        [1, 4, 9, 14, 40, 1994, 2024].map(|n| number(n, "upperRoman"))
            == ["I", "IV", "IX", "XIV", "XL", "MCMXCIV", "MMXXIV"]
            && number(3, "lowerRoman") == "iii"
            && number(0, "upperRoman") == "0",
    );
    t.ok(
        8160,
        [1, 2, 5, 16, 17].map(|n| number(n, "chicago"))
            == ["*", "†", "**", "\u{a7}\u{a7}\u{a7}\u{a7}", "17"]
            && number(3, "none").is_empty()
            && number(3, "bullet").is_empty(),
    );
    t.ok(
        8161,
        [
            "decimal",
            "decimalZero",
            "lowerLetter",
            "upperLetter",
            "lowerRoman",
            "upperRoman",
            "chicago",
        ]
        .iter()
        .all(|k| {
            [usize::MAX, usize::MIN]
                .iter()
                .all(|&n| number(n, k).chars().count() < 64)
        }),
    );
}

fn pkg(files: &[(&str, &str)]) -> Package {
    Package::read(Cursor::new(archive(files)), &|| false).unwrap()
}
fn sections(t: &mut Checks) {
    let mut normal = Section::default();
    parse::geometry(&mut normal, true, None);
    t.ok(8162, normal == Section::default());
    let mut s = Section {
        w: pt(5),
        h: pt(MAX),
        margins: [-72., -30. * 72., 400. * 72., 30. * 72.],
        head: pt(-9),
        foot: pt(MAX),
        pitch: pt(-4),
        cols: vec![],
        ..Default::default()
    };
    parse::geometry(&mut s, true, None);
    t.eq(8163, [grid(s.w), grid(s.h)], [9216, 22 * 92160]);
    let width = s.w - s.margins[1] - s.margins[3];
    t.ok(
        8164,
        s.margins.iter().all(|x| *x >= 0.)
            && width >= 0.
            && s.h - s.margins[0] - s.margins[2] >= 36.,
    );
    t.eq(8165, &s.cols[..], [(width, 0.)]);
    t.eq(8166, [s.head, s.foot, s.pitch], [0., s.h, 0.]);
    let prev = s.clone();
    parse::geometry(&mut s, true, None);
    t.ok(8167, s == prev);
    let cols = |cols: Vec<(i32, i32)>| {
        let body: String = cols
            .iter()
            .map(|(w, g)| format!("<w:col w:w='{w}' w:space='{g}'/>"))
            .collect();
        let xml = format!("<w:cols w:num='{}'>{body}</w:cols>", cols.len());
        let mut s = Section::default();
        parse::geometry(&mut s, false, node::tree(&xml).as_ref());
        s.cols
    };
    t.eq(
        8168,
        cols(vec![(4320, 720), (4320, 99)]),
        [(216., 36.), (216., 0.)],
    );
    t.eq(8169, cols(vec![(9000, 720), (9000, 0)]), [(468., 0.)]);
    t.eq(8170, cols(vec![(1, 0); 60]).len(), 45);
    let none = Border::default();
    let thin = Border {
        width: 0.5,
        color: BLACK,
        ..none
    };
    let thick = Border { width: 1.5, ..thin };
    let dbl = Border {
        style: BorderStyle::Double,
        ..thin
    };
    let grey = Border {
        color: [128, 128, 128, 255],
        ..thin
    };
    let stronger = |a: Border, b: Border| a.stronger(b) == a && b.stronger(a) == a;
    t.ok(8171, stronger(thin, none) && none.stronger(none) == none);
    t.ok(
        8172,
        stronger(thick, thin) && stronger(dbl, thin) && stronger(thin, grey),
    );
    t.ok(
        8173,
        thin.stronger(thin) == thin && dbl.stronger(dbl) == dbl,
    );
    let visible = |b| {
        let mut ops = vec![];
        lines::rule(&mut ops, Point::new(0., 0.), Point::new(1., 1.), b);
        !ops.is_empty()
    };
    t.eq(
        8174,
        [Border { width: 0., ..thin }, none, thin].map(visible),
        [false, false, true],
    );
    let m = Model::default();
    t.eq(
        8175,
        (
            m.sections.len(),
            m.blocks.len(),
            m.sections.first().map(|s| s.end),
        ),
        (1, 0, Some(0)),
    );
    let source = document(
        "<w:p/><w:sectPr><w:headerReference w:type='first' r:id='h'/><w:footerReference w:type='even' r:id='f'/></w:sectPr>",
    );
    let parts = pkg(&[
        ("word/document.xml", &source),
        (
            "word/_rels/document.xml.rels",
            "<Relationships><Relationship Id='h' Target='3.xml' Type='header'/><Relationship Id='f' Target='4.xml' Type='footer'/></Relationships>",
        ),
        ("word/3.xml", "<w:hdr/>"),
        ("word/4.xml", "<w:ftr/>"),
    ]);
    let m = parse::document(&parts, &|_, _, _| None, &|| false).unwrap();
    let s = &m.sections[0];
    t.ok(
        8176,
        s.header[1] == "word/3.xml"
            && s.header[0].is_empty()
            && s.footer[2] == "word/4.xml"
            && s.footer[1].is_empty(),
    );
}
fn limits(t: &mut Checks) {
    t.eq(
        8177,
        [
            parse::BLOCKS,
            PAGES,
            layout::LINES,
            layout::OBSTACLES,
            layout::NEW_NOTES,
            style::STYLE_DEPTH,
            parse::TABLE_DEPTH as usize,
            draw::SHAPE_DEPTH as usize,
            math::MATH_DEPTH,
            parse::FIELD_DEPTH,
            chart::TICKS,
            chart::MAX_POINTS,
            style::EMBEDDED,
            package::PARTS,
            font::MAX_FACES,
        ],
        [
            200000, 5000, 2000, 64, 64, 32, 8, 16, 32, 16, 200, 10000, 16, 256, 24,
        ],
    );
    let m=read(&document(&format!("<w:p><w:pPr><w:ind w:left='100000000'/></w:pPr><w:r><w:rPr><w:spacing w:val='100000000'/></w:rPr><w:t>{}</w:t></w:r></w:p>","a".repeat(2049)))).unwrap();
    let Block::Para(p) = &m.blocks[0] else {
        unreachable!()
    };
    let longest = p
        .runs
        .iter()
        .filter_map(|r| match &r.content {
            Inline::Text(s) => Some(s.len()),
            _ => None,
        })
        .max();
    t.eq(
        8195,
        (
            longest,
            paint::IMAGE_PIXELS,
            paint::PAGE_PIXELS,
            p.runs[0].font.fmt.spacing,
            p.style.indent[0],
        ),
        (Some(2048), 8000000, 32000000, 1584., 1584.),
    );
}

#[path = "word_walk.rs"]
mod walk;

/// Package an XML body along with the supplied parts. This path goes
/// through ZIP, the relationship allowlist and Word's normal font book.
/// The resolver records genuine lookups and uses only the bundled faces.
pub(super) type Request = (String, bool, bool);
pub(super) fn resolve(pkg: &Package) -> (Model, Vec<Request>) {
    let tried = std::cell::RefCell::new(Vec::new());
    let m = parse::document(
        pkg,
        &|family, b, i| {
            tried.borrow_mut().push((family.to_lowercase(), b, i));
            None
        },
        &|| false,
    )
    .unwrap();
    (m, tried.into_inner())
}
pub(super) fn model(s: &str) -> Model {
    read(&document(s)).expect("expected a Word paragraph")
}
pub(super) fn paragraphs(blocks: &[Block]) -> Vec<&Paragraph> {
    let mut out = vec![];
    for b in blocks {
        match b {
            Block::Para(p) => out.push(p.as_ref()),
            Block::Table(tbl) => {
                for row in &tbl.rows {
                    for c in &row.cells {
                        out.extend(paragraphs(&c.content))
                    }
                }
            }
        }
    }
    out
}
pub(super) fn objects(m: &Model) -> Vec<&Object> {
    paragraphs(&m.blocks)
        .into_iter()
        .flat_map(|p| &p.runs)
        .filter_map(|r| {
            if let Inline::Object(obj) = &r.content {
                Some(obj.as_ref())
            } else {
                None
            }
        })
        .collect()
}
pub(super) fn text_ops(ops: &[lines::Item]) -> String {
    let mut s = String::new();
    for item in ops {
        match &item.op {
            lines::Op::Text(_, g, _) => s.extend(g.iter().map(|g| g.ch)),
            lines::Op::Object(o) => s.push_str(&text_ops(&o.boxes)),
            _ => (),
        }
    }
    s
}
