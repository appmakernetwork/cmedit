//! DocModelSpec page starts. Use Position and Flow, including the very
//! progress guard used on a page yield. Rust keeps a line and a split-row
//! cursor. For phases it cannot represent independently (floating objects,
//! deferred breaks, footnotes) inspect actual pagination of those stories.
use super::super::{
    original_word_model::{model, resolve, text_ops},
    original_xml_ns::document,
    package::Package,
    paint,
};
use super::*;
use crate::{
    formats::zip::original_archive::package as archive,
    original::Checks,
    vector::{Brush, Kind, Node, font},
};
use std::io::Cursor;
const FUEL: usize = 48 << 20;
fn cursor(block: usize, row: usize, consumed: usize) -> Position {
    Position {
        block,
        row,
        consumed,
        ..Default::default()
    }
}
fn split(row: usize, cut: f32, cells: &[(usize, usize)]) -> Position {
    let mut v = cursor(7, row, 0);
    v.cut = cut;
    for &(i, pos) in cells {
        v.cells[i] = pos;
    }
    v
}
fn rising(items: &[Position]) -> bool {
    items.windows(2).all(|pair| {
        // A parity blank is consumed by an early return, before the
        // body progress guard. It must clear exactly one pending page.
        if pair[0].blank {
            !pair[1].blank && pair[1].number == pair[0].number + 1
        } else {
            pair[1].progressed_from(&pair[0])
        }
    })
}
pub(crate) fn run(t: &mut Checks) {
    basic(t);
    progress(t);
    sizes(t);
    parts(t);
    caps(t);
    painting(t);
}
fn basic(t: &mut Checks) {
    let start = Position::default();
    t.ok(
        8196,
        start.number == 1
            && start.section == 0
            && start.within == 0
            && !start.blank
            && start.block == 0
            && start.row == 0
            && start.cut == 0.
            && start.consumed == 0
            && start.cells == [0; 63],
    );
    let source = document(
        "<w:p><w:r><w:footnoteReference w:id='5'/></w:r></w:p><w:sectPr><w:pgNumType w:start='7' w:fmt='lowerRoman'/></w:sectPr>",
    );
    let zip = archive(&[
        ("word/document.xml", &source),
        (
            "word/settings.xml",
            "<w:settings><w:footnotePr><w:numStart w:val='3'/></w:footnotePr></w:settings>",
        ),
    ]);
    let doc = resolve(&Package::read(Cursor::new(zip), &|| false).unwrap()).0;
    let mut flow = Flow::new(&doc, start, FUEL, &|| false);
    let (p, _) = flow.page(0).unwrap();
    // Rust resolves note numbers before layout and applies a section's
    // number when laying out its first page. The cursor now names page 8.
    t.eq(
        8197,
        (flow.cursor.number - 1, text_ops(&p.items)),
        (7, "3".into()),
    );
    let a = cursor(4, 2, 17);
    let other = Position {
        consumed: 17,
        row: 2,
        block: 4,
        ..Default::default()
    };
    t.ok(8198, a == other);
    let mut cell = a.clone();
    cell.cells[0] = 1;
    t.ok(
        8199,
        [
            Position {
                section: 1,
                ..a.clone()
            },
            Position {
                number: 9,
                ..a.clone()
            },
            Position {
                within: 1,
                ..a.clone()
            },
            Position {
                blank: true,
                ..a.clone()
            },
            Position {
                block: 5,
                ..a.clone()
            },
            Position {
                row: 1,
                ..a.clone()
            },
            Position {
                consumed: 18,
                ..a.clone()
            },
            Position {
                cut: 1.,
                ..a.clone()
            },
            cell,
            Position {
                natural: true,
                ..a.clone()
            },
        ]
        .iter()
        .all(|q| *q != a),
    );
    let done = usize::MAX;
    t.ok(
        8200,
        split(3, 0., &[(0, done), (2, 1)]) == split(3, 0., &[(2, 1), (0, done)])
            && split(3, 0., &[(0, done)]) != split(3, 0., &[(0, 0)])
            && split(3, 0., &[]) != split(4, 0., &[]),
    );
}
fn checkpoints(m: &Model, max: usize) -> (Vec<Position>, Vec<Page>, bool) {
    let mut flow = Flow::new(m, Position::default(), FUEL, &|| false);
    let mut pos = vec![];
    let mut pages = vec![];
    for index in 0..max {
        pos.push(flow.cursor.clone());
        let Ok((page, done)) = flow.page(index) else {
            break;
        };
        pages.push(page);
        if done {
            return (pos, pages, true);
        }
    }
    (pos, pages, false)
}
fn progress(t: &mut Checks) {
    t.ok(
        8201,
        rising(&[
            cursor(0, 0, 0),
            cursor(0, 0, 40),
            cursor(0, 0, 95),
            cursor(0, 3, 0),
            cursor(1, 0, 0),
        ]),
    );
    let anchor = "<w:r><w:drawing><wp:anchor><wp:extent cx='500000' cy='914400'/><wp:wrapTopAndBottom/></wp:anchor></w:drawing></w:r>";
    let s = format!(
        "<w:p>{anchor}{anchor}<w:r><w:t>after</w:t></w:r></w:p><w:sectPr><w:pgSz w:w='3000' w:h='2000'/><w:pgMar w:top='0' w:bottom='0' w:header='0' w:footer='0'/></w:sectPr>"
    );
    let (positions, pages, done) = checkpoints(&model(&s), 8);
    let float_only = pages
        .iter()
        .filter(|p| {
            p.items
                .iter()
                .any(|x| matches!(&x.op,Op::Object(o) if o.float.is_some()))
                && text_ops(&p.items).is_empty()
        })
        .count();
    t.eq(
        8202,
        (done, float_only, rising(&positions)),
        (true, 2, true),
    );
    let m = model(
        "<w:p><w:r><w:br w:type='page'/><w:br w:type='page'/><w:br w:type='page'/><w:t>body</w:t></w:r></w:p>",
    );
    let (positions, pages, done) = checkpoints(&m, 8);
    t.eq(
        8203,
        (
            done,
            rising(&positions),
            pages.iter().map(|p| text_ops(&p.items)).collect::<Vec<_>>(),
        ),
        (true, true, ["", "", "", "body"].map(String::from).to_vec()),
    );
    let mut m = model(
        "<w:p><w:r><w:t>body</w:t><w:br w:type='page'/></w:r></w:p><w:p><w:r><w:t>note</w:t></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>",
    );
    m.endnotes = Some(1);
    m.sections = vec![
        Section {
            end: 2,
            ..Default::default()
        },
        Section {
            end: 3,
            start: Start::Even,
            ..Default::default()
        },
    ];
    let (positions, pages, done) = checkpoints(&m, 8);
    let texts: Vec<_> = pages.iter().map(|p| text_ops(&p.items)).collect();
    t.eq(
        8204,
        (done, rising(&positions), texts),
        (
            true,
            true,
            ["body", "note", "", "next"].map(String::from).to_vec(),
        ),
    );

    // Each completed slice increments cut, and each cell independently
    // remembers how many of its line cuts have been consumed.
    let done = usize::MAX;
    t.ok(
        8205,
        rising(&[
            split(1, 0., &[]),
            split(2, 0., &[]),
            split(2, 1., &[(0, 0), (1, 1), (3, 1)]),
            split(2, 2., &[(0, 0), (1, 2), (3, 1)]),
            split(2, 3., &[(0, 1), (1, done), (3, 1)]),
            split(2, 4., &[(0, done), (1, done), (3, done)]),
            split(3, 0., &[]),
            cursor(8, 0, 0),
        ]),
    );
    let mut m = model(&format!(
        "<w:tbl><w:tr><w:tc><w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl></w:tc></w:tr></w:tbl>",
        "<w:p><w:r><w:t>nested</w:t></w:r></w:p>".repeat(32)
    ));
    m.sections[0].h = 180.;
    let (positions, pages, done) = checkpoints(&m, 50);
    let nested = pages
        .iter()
        .map(|p| text_ops(&p.items).matches("nested").count())
        .sum::<usize>();
    t.eq(
        8206,
        (
            done,
            positions.iter().any(|p| p.cells[0] > 0),
            rising(&positions),
            nested,
        ),
        (true, true, true, 32),
    );
    // Supply the real note definitions at parse time. Dangling IDs
    // are removed from the model before layout can see them.
    let doc = document(
        "<w:p><w:r><w:t>end</w:t><w:footnoteReference w:id='10'/><w:footnoteReference w:id='11'/></w:r></w:p>",
    );
    let mut notes = String::from("<w:footnotes>");
    for id in [11, 12] {
        let body = format!("<w:p><w:r><w:t>note{id}</w:t></w:r></w:p>").repeat(13);
        notes.push_str(&format!(
            "<w:footnote w:id='{}'>{body}</w:footnote>",
            id - 1
        ));
    }
    notes.push_str("</w:footnotes>");
    let rels = "<Relationships><Relationship Id='fn' Target='footnotes.xml' Type='footnotes'/></Relationships>";
    let bytes = archive(&[
        ("word/document.xml", &doc),
        ("word/_rels/document.xml.rels", rels),
        ("word/footnotes.xml", &notes),
    ]);
    let mut m = resolve(&Package::read(std::io::Cursor::new(bytes), &|| false).unwrap()).0;
    m.sections[0].h = 200.;
    let (positions, pages, done) = checkpoints(&m, 50);
    let count = pages
        .iter()
        .map(|p| text_ops(&p.items).matches("note").count())
        .sum::<usize>();
    t.eq(
        8207,
        (done, positions.len() > 1, rising(&positions), count),
        (true, true, true, 26),
    );
    let mut a = cursor(3, 0, 0);
    a.within = 9;
    t.ok(8208, cursor(4, 0, 0).progressed_from(&a));
    let a = cursor(4, 2, 17);
    t.ok(
        8209,
        !a.progressed_from(&a)
            && !Position {
                number: a.number + 1,
                ..a.clone()
            }
            .progressed_from(&a),
    );
    let b = Position {
        number: a.number + 1,
        ..cursor(5, 0, 0)
    };
    t.eq(
        8210,
        [
            b.start(b.number).follows(a.start(a.number)),
            a.start(a.number).follows(b.start(b.number)),
            b.start(a.number + 2).follows(a.start(a.number)),
            b.start(a.number).follows(a.start(a.number)),
        ],
        [true, false, false, false],
    );
    let changed = Position {
        number: 99,
        within: 4,
        natural: true,
        ..a.clone()
    };
    t.ok(
        8211,
        !changed.progressed_from(&a) && !a.progressed_from(&changed),
    );
}

fn sizes(t: &mut Checks) {
    let mut m = Model {
        sections: vec![
            Section::default(),
            Section {
                w: 792.,
                h: 612.,
                first: true,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let size = |doc: &Model, i: isize| {
        let p = Position {
            section: i.try_into().unwrap_or(0),
            ..Default::default()
        };
        Flow::new(doc, p, FUEL, &|| false)
            .page(0)
            .ok()
            .map(|(p, _)| (p.width, p.height))
    };
    let portrait = Some((612., 792.));
    let landscape = Some((792., 612.));
    t.eq(8212, [size(&m, 0), size(&m, 1)], [portrait, landscape]);
    t.eq(
        8213,
        [size(&m, 77), size(&m, -5), size(&Model::default(), 0)],
        [landscape, portrait, portrait],
    );
    let kind = |m: &Model, section: usize, within: usize, index: usize| {
        header_kind(
            m,
            &m.sections[section],
            &Position {
                section,
                within,
                ..Default::default()
            },
            index,
        )
    };
    let plain = [
        kind(&m, 0, 0, 0),
        kind(&m, 1, 0, 0),
        kind(&m, 1, 1, 0),
        kind(&m, 0, 1, 1),
    ];
    m.even = true;
    t.eq(
        8214,
        (
            plain,
            [kind(&m, 0, 1, 1), kind(&m, 0, 2, 2), kind(&m, 1, 0, 1)],
        ),
        ([0, 1, 0, 0], [2, 0, 1]),
    );

    let height = |which| {
        let mut fuel = FUEL;
        let sect = &m.sections[0];
        let mut h = |ids| {
            story(
                &m,
                ids,
                which,
                Area {
                    width: 468.,
                    rules: m.rules,
                    pitch: 0.,
                    page: lines::PageNumber {
                        value: 1,
                        format: "decimal",
                    },
                    x: 0.,
                    y: 0.,
                    obstacles: &[],
                },
                &mut fuel,
            )
            .unwrap()
            .height
        };
        [h(&sect.header), h(&sect.footer)]
    };
    t.eq(8222, [height(0), height(2)], [[0., 0.]; 2]);
    let stale = Position {
        block: 9999,
        section: 12,
        number: 400,
        ..split(3, 0., &[(0, usize::MAX)])
    };
    let empty = Model {
        sections: vec![Section::default()],
        ..Default::default()
    };
    let mut flow = Flow::new(&empty, stale, FUEL, &|| false);
    t.ok(
        8220,
        flow.page(399)
            .is_ok_and(|(p, last)| last && p.width > 0. && flow.cursor.number == 401),
    );
}

// DocModelSpec checks docxPartsToRead, the capped order of names.
// Only reachable entries in that order need to be decompressed.
pub(crate) fn trace_parts(bytes: Vec<u8>) -> (Result<Package>, Vec<String>) {
    let zip = crate::formats::zip::Archive::open(Cursor::new(&bytes)).unwrap();
    let pkg = Package::read(Cursor::new(&bytes), &|| false);
    let body = pkg
        .as_ref()
        .ok()
        .map(|p| p.main.as_str())
        .filter(|p| !p.is_empty());
    let order = super::super::package::part_order(&zip.entries, body)
        .into_iter()
        .map(str::to_owned)
        .collect();
    (pkg, order)
}
fn parts(t: &mut Checks) {
    let names = |paths: Vec<&str>| {
        let bytes = archive(&paths.into_iter().map(|p| (p, "<r/>")).collect::<Vec<_>>());
        trace_parts(bytes).1
    };
    t.eq(
        8217,
        names(vec![
            "word/media/image1.png",
            "word/charts/chart1.xml",
            "word/header1.xml",
            "word/styles.xml",
            "word/document.xml",
            "customXml/item1.xml",
            "_rels/.rels",
            "word/_rels/document.xml.rels",
            "[Content_Types].xml",
            "word/fonts/font1.odttf",
            "word/footnotes.xml",
            "word/theme/theme1.xml",
        ]),
        [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/theme/theme1.xml",
            "word/footnotes.xml",
            "word/header1.xml",
            "word/charts/chart1.xml",
        ],
    );
    let many: Vec<_> = (1..=1000).map(|i| format!("word/x{i}.xml")).collect();
    t.eq(
        8218,
        names(many.iter().map(String::as_str).collect()).len(),
        256,
    );
    let absent = parse::document(&Package::default(), &|_, _, _| None, &|| false);
    t.eq(
        8219,
        absent.map(|m| {
            (
                m.sections.len(),
                !m.warnings.is_empty(),
                m.blocks.is_empty(),
            )
        }),
        Ok((1, true, true)),
    );
}

fn caps(t: &mut Checks) {
    let m = Arc::new(model(
        "<w:p><w:r><w:t>one</w:t><w:br w:type='page'/></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p>",
    ));
    let from = |cursor, cap| {
        let mut b = Book::waiting("");
        b.resume = Some(Resume {
            model: m.clone(),
            cursor,
            fuel: FUEL,
            remaining: 96 << 20,
        });
        let mut pages = vec![];
        let result = b.paginate_with(Cursor::new(&[]), &|_, _, _| None, &|| false, cap, |book| {
            pages = book.pages.iter().map(|p| text_ops(&p.items)).collect();
            true
        });
        (result, pages)
    };
    let mid = Position {
        number: 40,
        block: 1,
        ..Default::default()
    };
    let first = from(Position::default(), PAGES);
    t.ok(
        8215,
        from(mid.clone(), PAGES) == (Ok(()), vec!["two".into()])
            && from(mid, 10) == (Ok(()), vec!["two".into()])
            && first.0.is_ok()
            && first.1 == ["one", "two"]
            && first == from(cursor(0, 0, 0), PAGES),
    );
    t.eq(
        8221,
        [0, 1].map(|cap| from(Position::default(), cap).1.len()),
        [1, 1],
    );
}

fn blank_page() -> Page {
    Page {
        start: Default::default(),
        paper: [255; 4],
        warnings: vec![],
        width: 10.,
        height: 10.,
        section: 0,
        line: 0,
        items: vec![],
        retained: 0,
    }
}
fn draw_page(p: &Page) -> Scene {
    paint::scene(p, None, &|_, _, _| None, &|| false, None).unwrap()
}
fn frame(items: Vec<Item>) -> Object {
    Object {
        w: 5.,
        h: 7.,
        graphic: Graphic::Shape(Arc::new([])),
        boxes: items,
        float: None,
        descent: 0.,
        rotate: 0.,
    }
}
fn item(o: Object) -> Item {
    Item::new(0., 0., Op::Object(Arc::new(o)))
}
fn marker(n: u8) -> Item {
    Item::fill(Rect::new(n as f32, 0., 1., 1.), [n, 0, 0, 255])
}
fn marked(items: Vec<Object>, note: bool) -> Block {
    let mut p = model("<w:p/>").blocks.pop().unwrap();
    let Block::Para(ref mut para) = p else {
        unreachable!()
    };
    for o in items {
        para.runs.push(Run {
            content: Inline::Object(Arc::new(o)),
            font: para.mark.clone(),
        })
    }
    if note {
        para.runs.push(Run {
            content: Inline::Note(1),
            font: para.mark.clone(),
        })
    }
    p
}
fn painting(t: &mut Checks) {
    // A cache hit shares the Arc of the decoded path. A different glyph
    // or a second face must never hit it. Also probe a missing face.
    let mut page = blank_page();
    let add = |page: &mut Page, face: &str, text: &str| {
        let f = Arc::new(Font {
            face: font::bundled(face),
            fmt: Format::default(),
        });
        let glyphs = f.shape(text);
        page.items.push(Item::new(
            0.,
            0.,
            Op::Text(f, glyphs.into(), lines::TextRole::Drawing),
        ));
    };
    add(&mut page, "sans", "ABA");
    add(&mut page, "mono", "A");
    let scene = draw_page(&page);
    let Kind::Group(g) = &scene.nodes[0].op else {
        unreachable!()
    };
    let paths = g
        .children
        .iter()
        .filter_map(|n| match &n.op {
            Kind::Fill(p, ..) if n.glyph.is_some() => Some(p),
            _ => None,
        })
        .collect::<Vec<_>>();
    let correct =
        matches!(&paths[..],[a,b,c,d] if Arc::ptr_eq(a,c)&&!Arc::ptr_eq(a,d)&&!Arc::ptr_eq(a,b));
    let mut absent = font::Book::word(&|_, _, _| None);
    let fallback = absent.select("Absent", false, false);
    t.eq(
        8216,
        (correct, absent.get(fallback).glyph('A').is_none()),
        (true, true),
    );

    // Colour tags identify the original eight rectangles through the
    // section, header/footer, text frame, footnote and overlay code paths.
    let floating = |n, behind| Object {
        float: Some(Float {
            behind,
            ..Default::default()
        }),
        ..frame(vec![marker(n)])
    };
    let mut m = model("<w:p/>");
    m.sections[0].header[0] = "H".into();
    m.sections[0].footer[0] = "F".into();
    m.stories.insert(
        "H".into(),
        vec![marked(vec![frame(vec![marker(2)])], false)],
    );
    m.stories.insert(
        "F".into(),
        vec![marked(vec![frame(vec![marker(3)])], false)],
    );
    m.notes
        .insert(1, vec![marked(vec![frame(vec![marker(7)])], false)]);
    m.blocks[0] = marked(
        vec![
            floating(1, true),
            frame(vec![marker(4), item(frame(vec![marker(5)]))]),
            frame(vec![marker(6)]),
            floating(8, false),
        ],
        true,
    );
    let (p, _) = Flow::new(&m, Default::default(), FUEL, &|| false)
        .page(0)
        .unwrap();
    let mut order = vec![];
    let mut bounds = vec![];
    fn visit(nodes: &[Node], m: Matrix, order: &mut Vec<u8>, images: &mut Vec<(i64, i64)>) {
        for n in nodes {
            let map = m * n.m;
            match &n.op {
                Kind::Group(g) => visit(&g.children, map, order, images),
                Kind::Fill(_, Brush::Solid([tag @ 1..=8, 0, 0, 255]), _) => order.push(*tag),
                Kind::Image(..) => {
                    let r = Rect::new(0., 0., 1., 1.).map(map);
                    images.push((lines::grid(r.w), lines::grid(r.h)))
                }
                _ => (),
            }
        }
    }
    visit(&draw_page(&p).nodes, Matrix::ID, &mut order, &mut bounds);
    t.eq(8223, order, [1, 2, 3, 4, 5, 6, 7, 8]);
    let data = include_bytes!("../fixtures/images/ct2-bd8-adam1.png");
    let image = Object {
        graphic: Graphic::Image {
            data: Arc::from(&data[..]),
            crop: [0.; 4],
            opacity: 1.,
            svg: false,
        },
        ..frame(vec![])
    };
    let mut p = blank_page();
    p.items.push(item(frame(vec![item(image)])));
    visit(&draw_page(&p).nodes, Matrix::ID, &mut vec![], &mut bounds);
    t.eq(8224, bounds, [(5 * 1280, 7 * 1280)]);
}
