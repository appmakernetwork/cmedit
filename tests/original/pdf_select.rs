//! PdfSelectSpec. Pens are taken from the Type 3 character procedures
//! in the display list, independently of the selectable character boxes.
use super::{Pdf, original_pdf::stream, original_pdf_objects::pdf_of};
use crate::{
    original::Checks,
    vector::{Brush, Kind, Matrix, Node, PageGlyph, Point, Rect, Scene, selection::text_in},
};
use std::time::{Duration, Instant};
const HELLO: &str = "BT /F1 12 Tf 72 700 Td (Hello world) Tj 0 -14 Td (Second line) Tj ET";
const TYPE3: &str = "BT /T 10 Tf 20 50 Td (ABAB) Tj 0 -20 Td [(AB) -400 (BA)] TJ ET";
fn document(page: &str, body: &str, extras: Vec<(usize, Vec<u8>)>) -> Vec<u8> {
    let mut objects=vec![
        (1,b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2,b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (3,format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R /T 6 0 R /L 7 0 R >> /XObject << /X 9 0 R >> >> /Contents 4 0 R {page} >>").into_bytes()),
        (4,stream("",body)),
        (5,b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec()),
        (6,b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /A 11 0 R /B 11 0 R >> /Encoding << /Type /Encoding /Differences [65 /A /B] >> /FirstChar 65 /LastChar 66 /Widths [600 600] >>".to_vec()),
        (11,stream("","600 0 0 0 600 700 d1 0 0 600 700 re f")),
        (7,b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 8 0 R >>".to_vec()),
        (8,stream("","/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n1 begincodespacerange <00> <FF> endcodespacerange\n1 beginbfchar\n<41> <FB03>\nendbfchar\nendcmap end end"))
    ];
    objects.extend(extras);
    pdf_of(objects)
}
fn render(data: Vec<u8>) -> Scene {
    Pdf::open(data)
        .unwrap()
        .render(0, &|_, _, _| None, &|| false)
        .unwrap()
}
fn page(body: &str) -> Scene {
    render(document("", body, vec![]))
}
fn whole(gs: &[PageGlyph]) -> (String, Vec<Rect>) {
    text_in(gs, Rect::new(-1e8, -1e8, 2e8, 2e8))
}
fn text(g: &[PageGlyph]) -> String {
    whole(g).0
}
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-6
}
fn basic(t: &mut Checks, s: &Scene) {
    let gs = &s.glyphs;
    t.eq(5141, gs.len(), 22);
    t.eq(
        5142,
        gs.iter().map(|g| &*g.text).collect::<String>(),
        "Hello worldSecond line",
    );
    // The index is the sequence number here. Independently recover the
    // expected order from the two lines' baselines and pen positions.
    let mut sequence: Vec<_> = (0..gs.len()).collect();
    sequence.sort_by(|&i, &j| {
        gs[i]
            .baseline
            .total_cmp(&gs[j].baseline)
            .then_with(|| gs[i].bounds.x.total_cmp(&gs[j].bounds.x))
    });
    t.eq(5143, sequence, (0..22).collect::<Vec<_>>());
    t.eq(5144, text(gs), "Hello world\nSecond line");
    t.ok(5145,matches!(&**gs,[h,e,..] if h.bounds.w>=0.&&h.bounds.h>0.&&(h.bounds.right()-e.bounds.x).abs()<=1e-9));
    t.ok(
        5146,
        gs.first().is_some_and(|h| {
            near(h.bounds.x, 72.)
                && near(h.bounds.right(), 80.664)
                && near(h.baseline, 92.)
                && near(h.axis.length(), 12.)
                && h.bounds.y < 92.
                && h.bounds.bottom() > 92.
        }),
    );
    t.eq(5147, whole(&[]), (String::new(), Vec::<Rect>::new()));
    t.ok(5148, page("0 0 m 10 10 l S").glyphs.is_empty());
    t.eq(
        5149,
        super::read(&document("", HELLO, vec![]))
            .unwrap()
            .export()
            .text(),
        "Hello world Second line\n\n",
    );
}
fn pens(p: &mut Vec<Point>, nodes: &[Node], parent: Matrix) {
    for n in nodes {
        let m = parent * n.m;
        match &n.op {
            Kind::Group(g) => pens(p, &g.children, m),
            Kind::Fill(_, Brush::Solid([0, 0, 0, 255]), _) => p.push(m.map(Point::default())),
            _ => (),
        }
    }
}
fn geometry(t: &mut Checks) {
    let source = |extra: &str| render(document(extra, TYPE3, vec![]));
    let rotate = [
        "",
        "/CropBox [10 30 500 700]",
        "/Rotate 90",
        "/Rotate 90 /CropBox [10 30 500 700]",
        "/Rotate 180",
        "/Rotate 270 /CropBox [10 30 500 700]",
    ];
    for (k, extra) in rotate.into_iter().enumerate() {
        let sc = source(extra);
        let g = &sc.glyphs;
        let mut positions = vec![];
        pens(&mut positions, &sc.nodes, Matrix::ID);
        let id = 5150 + k * 3;
        t.eq(id, (g.len(), positions.len()), (8, 8));
        t.ok(
            id + 1,
            g.len() == positions.len()
                && g.iter().zip(&positions).all(|(g, p)| {
                    let b = g.bounds;
                    p.x >= b.x - 0.5
                        && p.x <= b.right() + 0.5
                        && p.y >= b.y - 0.5
                        && p.y <= b.bottom() + 0.5
                }),
        );
        // For rotated text the original omits the exact origin comparison.
        // Check the pen at the leading edge in its own writing direction.
        let aligned = g.len() == positions.len()
            && g.iter().zip(&positions).all(|(g, p)| {
                let b = g.bounds;
                let (x, y) = match g.direction() {
                    0 => (b.x, g.baseline),
                    1 => (g.baseline, b.y),
                    2 => (b.right(), g.baseline),
                    _ => (g.baseline, b.bottom()),
                };
                near(x, p.x) && near(y, p.y)
            });
        t.ok(id + 2, aligned);
    }
    t.ok(
        5168,
        source(rotate[1]).glyphs.first().is_some_and(|g| {
            near(g.bounds.x, 10.) && near(g.baseline, 650.) && near(g.bounds.right(), 16.)
        }),
    );
    let cw = source("/Rotate 90");
    t.ok(5169,matches!(&*cw.glyphs,[a,b,..] if b.bounds.y>a.bounds.y&&near(a.bounds.x,b.bounds.x)&&near(a.bounds.w,10.)));
    t.eq(
        5170,
        [0, 2, 4, 5].map(|k| text(&source(rotate[k]).glyphs)),
        ["ABAB\nAB BA"; 4],
    );
    t.eq(
        5171,
        [cw, source("/Rotate 270")].map(|s| s.glyphs.first().map(PageGlyph::direction)),
        [Some(1), Some(3)],
    );
    let side = page(
        "BT /F1 12 Tf 72 700 Td (Body text) Tj ET BT /F1 12 Tf 0 1 -1 0 40 400 Tm (Label) Tj ET",
    );
    t.eq(5172, text(&side.glyphs), "Body text\n\nLabel");
    let labels = side
        .glyphs
        .iter()
        .filter(|g| g.direction() == 3)
        .cloned()
        .collect::<Vec<_>>();
    t.ok(
        5173,
        matches!(whole(&labels).1.as_slice(),[r] if r.h>20.&&r.w<13.&&near(r.bottom(),392.)),
    );
    let rise = page("BT /F1 10 Tf 72 700 Td (a) Tj 4 Ts (b) Tj ET");
    t.ok(5174,matches!(&*rise.glyphs,[a,b] if near(a.baseline,b.baseline)&&near(a.bounds.y-b.bounds.y,4.)));
}
pub(crate) fn run(t: &mut Checks) {
    let hello = page(HELLO);
    basic(t, &hello);
    geometry(t);
    rectangles(t, &hello.glyphs);
    layout(t);
    hostile(t, &hello);
}
fn from_corners(x: f32, y: f32, right: f32, bottom: f32) -> Rect {
    Rect::points([Point::new(x, y), Point::new(right, bottom)]).unwrap()
}
fn rectangles(t: &mut Checks, gs: &[PageGlyph]) {
    let select = |x, y, r, b| text_in(gs, from_corners(x, y, r, b));
    for (id, x, y, r, b, want) in [
        (5175, 103., 80., 135., 95., "world"),
        (5176, 135., 95., 103., 80., "world"),
        (5177, 72., 80., 86., 95., "He"),
        (5178, 60., 80., 200., 110., "Hello world\nSecond line"),
        (5179, 103., 80., 200., 110., "world\nd line"),
        (5181, 300., 300., 400., 400., ""),
    ] {
        t.eq(id, select(x, y, r, b).0, want);
    }
    t.eq(
        5180,
        select(100., 90., 100., 90.),
        (String::new(), Vec::<Rect>::new()),
    );
    let bounds = select(60., 80., 200., 110.).1;
    t.eq(5182, bounds.len(), 2);
    t.ok(5183,matches!(bounds.as_slice(),[a,b,..] if near(a.x,72.)&&(a.right()-131.34).abs()<=1e-3&&a.y<92.&&a.bottom()>92.&&b.y>a.y));
    t.ok(
        5184,
        matches!(select(98.,80.,135.,95.).1.as_slice(),[r] if (r.x-102.672).abs()<=1e-3),
    );
}
fn layout(t: &mut Checks) {
    for (i, (body, want)) in [
        (
            "BT /F1 12 Tf 72 700 Td (Hello) Tj 33 0 Td (world) Tj ET",
            "Hello world",
        ),
        ("BT /F1 12 Tf 72 700 Td [(Hel) -20 (lo)] TJ ET", "Hello"),
        (
            "BT /F1 12 Tf 72 700 Td [(Hello) -300 (world)] TJ ET",
            "Hello world",
        ),
        (
            "BT /F1 12 Tf 72 700 Td (Hello) Tj ( ) Tj (world) Tj ET",
            "Hello world",
        ),
        (
            "BT /F1 12 Tf 72 700 Td (x) Tj 3 3 Td /F1 7 Tf (2) Tj ET",
            "x2",
        ),
        (
            "BT /F1 12 Tf 72 700 Td (Bold) Tj ET BT /F1 12 Tf 72.3 700 Td (Bold) Tj ET",
            "Bold",
        ),
        (
            "BT /F1 12 Tf 72 600 Td (lower) Tj ET BT /F1 12 Tf 72 700 Td (upper) Tj ET",
            "upper\nlower",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(5185 + i, text(&page(body).glyphs), want);
    }
    let rows=(1..=8).map(|i|{
        let y=700-14*i;
        format!("BT /F1 10 Tf 72 {y} Td (Left line {i}) Tj ET\nBT /F1 10 Tf 330 {y} Td (Right line {i}) Tj ET\n")
    }).collect::<String>();
    let lines = |name: &str| {
        (1..=8)
            .map(|i| format!("{name} line {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let columns = page(&rows);
    let (words, boxes) = whole(&columns.glyphs);
    t.eq(
        5192,
        words,
        format!("{}\n\n{}", lines("Left"), lines("Right")),
    );
    t.eq(5193, boxes.len(), 16);
    t.eq(
        5194,
        text_in(&columns.glyphs, from_corners(60., 0., 200., 792.)).0,
        lines("Left"),
    );

    let sc = page("BT /L 12 Tf 72 700 Td (A) Tj ET");
    let labels = |s: &Scene| {
        s.glyphs
            .iter()
            .map(|g| g.text.to_string())
            .collect::<Vec<_>>()
    };
    t.eq(5195, labels(&sc), ["f", "f", "i"]);
    t.ok(5196,matches!(&*sc.glyphs,[a,b,c] if near(a.bounds.x,72.)&&near(c.bounds.right(),80.004)&&near(a.bounds.right(),b.bounds.x)&&near(a.bounds.w,b.bounds.w)));
    t.eq(
        5197,
        text_in(&sc.glyphs, from_corners(70., 80., 75., 95.)).0,
        "f",
    );
    t.eq(
        5198,
        labels(&page(r"BT /F1 12 Tf 72 700 Td (A\001B) Tj ET")),
        ["A", "B"],
    );
}
fn hostile(t: &mut Checks, hello: &Scene) {
    let force = |body: &str, extra| {
        let bytes = document("", body, extra);
        let start = Instant::now();
        let s = render(bytes);
        let (text, rects) = whole(&s.glyphs);
        let count = s.glyphs.len() + text.len() + rects.len();
        (
            start.elapsed() < Duration::from_secs(20),
            count,
            s.glyphs.len(),
        )
    };
    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> /XObject << /X 9 0 R >> >>",
        "BT /F1 12 Tf 72 700 Td (AAAA) Tj ET /X Do /X Do /X Do /X Do /X Do /X Do /X Do /X Do",
    );
    let (quick, count, n) = force("/X Do", vec![(9, form)]);
    t.ok(5199, quick && count > 0);
    t.ok(5200, n <= 200000);
    t.ok(
        5201,
        force(
            "BT /F1 12 Tf [(((( ] TJ <<<< >> ] ) Tj Q Q Q q q 1 2 3 cm Tj Td Tm ET ET",
            vec![],
        )
        .0,
    );
    t.ok(5202,force("BT /F1 12 Tf 0 0 0 0 0 0 Tm (AB) Tj 99999999999999999999 0 0 99999999999999999999 1 1 Tm (CD) Tj ET",vec![]).0);
    let big = page("BT /F1 12 Tf 99999999999999999999 0 0 99999999999999999999 1 1 Tm (CD) Tj ET");
    t.ok(
        5203,
        big.glyphs.iter().all(|g| {
            let b = g.bounds;
            [b.x, b.right(), b.y, b.bottom(), g.baseline]
                .into_iter()
                .all(f32::is_finite)
        }),
    );
    t.ok(
        5204,
        force(
            &format!("BT /F1 1 Tf 0 400 Td ({}) Tj ET", "x".repeat(60000)),
            vec![],
        )
        .0,
    );
    let mut glyphs = hello.glyphs.to_vec();
    let expected = text(&glyphs);
    glyphs.reverse();
    let reverse = text(&glyphs);
    glyphs.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
    t.eq(5205, (reverse, text(&glyphs)), (expected.clone(), expected));
}
