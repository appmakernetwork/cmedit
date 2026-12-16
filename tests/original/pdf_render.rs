//! PdfRenderSpec. Complex samples (including the fuzz seeds and the
//! synthetic TrueType program) are the exact bytes built by the Haskell
//! tests. These are inputs only. All results come from the Rust engine.
use super::{BLACK, Engine, Pdf, WHITE, original_pdf_codes};
use crate::{
    formats::pdf::{original_pdf::stream, original_pdf_objects::pdf_of, read},
    original::{Checks, allocation},
    vector::{
        Brush, Group, Kind, Matrix, Node, Pixel, Point, Rect, Scene, font::Face,
        original_raster::glyph_identity,
    },
};
use std::{
    cell::RefCell,
    sync::Arc,
    time::{Duration, Instant},
};

const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!("../data/pdf_render/", $name, ".pdf")).as_slice()
    };
}

type Objects = Vec<(usize, Vec<u8>)>;
fn page(extra: &str, res: &str, content: impl AsRef<[u8]>, more: Objects) -> Vec<u8> {
    let mut objects=vec![
        (1,b"<< /Type /Catalog /Pages 2 0 R  >>".to_vec()),
        (2,b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (3,format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Resources << {res} >> /Contents 4 0 R {extra} >>").into()),
        (4,stream("",content))
    ];
    objects.extend(more);
    pdf_of(objects)
}
fn doc(res: &str, content: impl AsRef<[u8]>, more: Objects) -> Vec<u8> {
    page("", res, content, more)
}
fn render(b: impl AsRef<[u8]>) -> Scene {
    Pdf::open(b.as_ref().to_vec())
        .unwrap()
        .render(0, &|_, _, _| None, &|| false)
        .unwrap()
}
fn metered(b: Vec<u8>, tokens: Option<usize>) -> (Scene, usize) {
    let pdf = Pdf::open(b).unwrap();
    let mut e = Engine::new(&pdf, &|_, _, _| None, &|| false);
    let before = tokens.unwrap_or(e.tokens);
    e.tokens = before;
    let scene = pdf.paint_page(0, &mut e, &|| false, false).unwrap();
    (scene, before - e.tokens)
}
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-6
}
fn close(p: Point, x: f32, y: f32) -> bool {
    (p.x - x).abs() < 1e-4 && (p.y - y).abs() < 1e-4
}
fn origin(m: Matrix) -> Point {
    m.map(Point::default())
}
fn note(s: &Scene, text: &str) -> bool {
    s.warnings.iter().any(|w| w.contains(text))
}
fn solid(n: &Node) -> Option<Pixel> {
    if let Kind::Fill(_, Brush::Solid(c), _) = n.op {
        Some(c)
    } else {
        None
    }
}
fn group(n: &Node) -> Option<&Group> {
    if let Kind::Group(g) = &n.op {
        Some(g)
    } else {
        None
    }
}
// The outer clip contains a group carrying the PDF-to-page transform.
// Neither of these is a form invocation.
fn contents(s: &Scene) -> &[Node] {
    &group(&group(&s.nodes[1]).unwrap().children[0])
        .unwrap()
        .children
}
fn all(nodes: &[Node]) -> Vec<(Matrix, &Node)> {
    fn add<'a>(nodes: &'a [Node], base: Matrix, items: &mut Vec<(Matrix, &'a Node)>) {
        for n in nodes {
            let m = base * n.m;
            items.push((m, n));
            if let Some(g) = group(n) {
                add(&g.children, m, items);
            }
        }
    }
    let mut v = vec![];
    add(nodes, Matrix::ID, &mut v);
    v
}
fn groups(s: &Scene) -> Vec<(Matrix, &Group)> {
    all(&s.nodes)
        .into_iter()
        .skip(3)
        .filter_map(|(m, n)| Some((m, group(n)?)))
        .collect()
}
fn colors(nodes: &[Node]) -> Vec<Pixel> {
    all(nodes).iter().filter_map(|(_, n)| solid(n)).collect()
}
fn geometry(t: &mut Checks) {
    let rotated = |extra: &str| {
        render(page(
            &format!("/CropBox [10 10 190 90] {extra}"),
            "",
            "1 0 0 rg 20 20 10 5 re f",
            vec![],
        ))
    };
    let red = |s: &Scene| {
        all(&s.nodes)
            .into_iter()
            .filter_map(|(m, n)| match &n.op {
                Kind::Fill(p, Brush::Solid(RED), _) => Some(p.bounds()?.map(m)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let s = rotated("");
    let normal = Rect::new(0., 0., 180., 80.);
    let swapped = Rect::new(0., 0., 80., 180.);
    t.eq(5318, s.view_box(), normal);
    t.eq(5319, s.nodes.first().and_then(solid), Some(WHITE));
    let clip = group(&s.nodes[1]).and_then(|g| g.clip.as_deref());
    t.ok(
        5320,
        s.nodes.len() == 2 && matches!(clip,Some([n])if n.bounds()==Some(normal)),
    );
    t.eq(5321, red(&s), [Rect::new(10., 65., 10., 5.)]);
    let s = rotated("/Rotate 90");
    t.eq(5322, s.view_box(), swapped);
    t.eq(5323, red(&s), [Rect::new(10., 10., 5., 10.)]);
    let s = rotated("/Rotate 180");
    t.eq(
        5324,
        (s.view_box(), red(&s)),
        (normal, vec![Rect::new(160., 10., 10., 5.)]),
    );
    let s = rotated("/Rotate 270");
    t.eq(
        5325,
        (s.view_box(), red(&s)),
        (swapped, vec![Rect::new(65., 160., 5., 10.)]),
    );
    t.eq(5326, rotated("/Rotate 45").view_box(), normal);
}
fn type3(body: &str) -> Vec<u8> {
    doc("/Font << /T 10 0 R >>",body,vec![
        (10,format!("<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs << /a 11 0 R /sp 12 0 R >> /Encoding << /Differences [32 /sp 65 /a] >> /FirstChar 32 /LastChar 65 /Widths [250 {}1000] >>","0 ".repeat(32)).into()),
        (11,stream("","1000 0 0 0 1000 1000 d1 0 1 0 rg 0 0 1000 1000 re f")),
        (12,stream("","250 0 d0 1 0 0 rg 0 0 10 10 re f"))
    ])
}
fn procedures(t: &mut Checks) {
    let pens = |s: &str| {
        groups(&render(type3(s)))
            .iter()
            .map(|(m, _)| origin(*m).x)
            .collect::<Vec<_>>()
    };
    t.eq(5327, pens("BT /T 10 Tf 20 50 Td (AA) Tj ET"), [20., 30.]);
    t.eq(
        5328,
        pens("BT /T 10 Tf 2 Tc 20 50 Td (AAA) Tj ET"),
        [20., 32., 44.],
    );
    t.eq(
        5329,
        pens("BT /T 10 Tf 5 Tw 20 50 Td (A A) Tj ET"),
        [20., 30., 37.5],
    );
    t.eq(
        5330,
        pens("BT /T 10 Tf 50 Tz 20 50 Td (AAA) Tj ET"),
        [20., 25., 30.],
    );
    t.eq(
        5331,
        pens("BT /T 10 Tf 20 50 Td [(A) -500 (A) 1000 (A)] TJ ET"),
        [20., 35., 35.],
    );
    t.eq(
        5332,
        pens("BT /T 10 Tf 50 Tz 20 50 Td [(A) -1000 (A)] TJ ET"),
        [20., 30.],
    );
    let sc = render(type3(
        "BT /T 10 Tf 12 TL 20 50 Td (A) Tj T* (A) Tj 3 Ts (A) Tj ET",
    ));
    t.eq(
        5333,
        groups(&sc)
            .iter()
            .map(|(m, _)| origin(*m).y)
            .collect::<Vec<_>>(),
        [50., 62., 59.],
    );
    t.eq(
        5334,
        pens("BT /T 10 Tf 1 0 0 1 100 20 Tm (A) Tj ET"),
        [100.],
    );
    t.eq(
        5335,
        pens("BT /T 10 Tf 10 TL 20 50 Td (A) ' 1 2 (A) \" ET").len(),
        2,
    );
    let sc = render(type3("BT /T 20 Tf 20 50 Td (A) Tj ET"));
    t.ok(5336,matches!(groups(&sc).as_slice(),[(m,_)] if near(m.0,0.02)&&near(m.1,0.)&&near(m.2,0.)&&near(m.3,-0.02)));
    let sc = render(type3("BT /T 10 Tf 0 0 1 rg 20 50 Td (A ) Tj ET"));
    t.eq(5337, colors(contents(&sc)), [BLUE, RED]);
    let spent = |s| metered(type3(s), None).1;
    t.eq(
        5338,
        spent("BT /T 10 Tf (AAAAAAAAAA) Tj ET"),
        spent("BT /T 10 Tf (A) Tj ET"),
    );
    let sc = render(type3("BT /T 10 Tf (AAA) Tj ET"));
    t.ok(5339,matches!(groups(&sc).as_slice(),[(_,a),(_,b),(_,c)]if Arc::ptr_eq(&a.children,&b.children)&&Arc::ptr_eq(&b.children,&c.children)));
    let sc = render(type3(
        "BT /T 10 Tf 7 Tr 20 50 Td (AAA) Tj ET 1 0 0 rg 0 0 200 100 re f",
    ));
    t.eq(5340, groups(&sc).len(), 0);
}
fn face() -> Arc<Face> {
    Arc::new(
        Face::parse(
            include_bytes!("../data/font/pdf-render.ttf")
                .as_slice()
                .into(),
            0,
        )
        .unwrap(),
    )
}
// Rust stores normalised (one em), y-down outlines. Undo that conversion
// at the test boundary to compare PDF transforms in the original font units.
fn glyphs(sc: &Scene) -> Vec<(Matrix, (*const Face, usize))> {
    all(&sc.nodes)
        .into_iter()
        .filter_map(|(m, n)| {
            let (face, gid) = glyph_identity(n)?;
            Some((
                m * Matrix::scale(1. / face.units, -1. / face.units),
                (Arc::as_ptr(face), gid),
            ))
        })
        .collect()
}
fn programs(t: &mut Checks) {
    let requests = |bytes: &[u8]| {
        let log = RefCell::new(vec![]);
        let supply = face();
        let fonts = |name: &str, bold, italic| {
            log.borrow_mut().push((name.to_string(), bold, italic));
            Some(supply.clone())
        };
        let f = Pdf::open(bytes.to_vec()).unwrap();
        let mut e = Engine::new(&f, &fonts, &|| false);
        let sc = f.paint_page(0, &mut e, &|| false, false).unwrap();
        let symbolic = e
            .font_cache
            .values()
            .any(|f| original_pdf_codes::symbolic(f));
        (sc, log.into_inner(), symbolic)
    };
    let embedded = render(fixture!("embedded"));
    let gs = glyphs(&embedded);
    t.eq(5341, gs.len(), 4);
    t.eq(
        5342,
        gs.iter().map(|(m, _)| origin(*m).x).collect::<Vec<_>>(),
        [20., 25., 31., 38.],
    );
    t.ok(
        5343,
        matches!(gs.as_slice(),[(_,a),(_,b),(_,c),(_,d)]if a==d&&a!=b&&a!=c&&b!=c),
    );
    t.ok(
        5344,
        gs.first()
            .is_some_and(|(m, _)| near(m.0, 0.01) && near(m.3, -0.01)),
    );
    t.eq(5345, glyphs(&render(fixture!("symbolic"))).len(), 2);
    let (subst, log, symbolic) = requests(fixture!("subst"));
    t.eq(
        5346,
        log.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        ["Arial,Bold"],
    );
    t.ok(
        5347,
        matches!(log.as_slice(), [(_, true, false)]) && !symbolic,
    );
    let gs = glyphs(&subst);
    t.eq(5348, gs.len(), 2);
    t.ok(5349,matches!(gs.as_slice(),[(a,_),(b,_)] if near(a.0,0.01*1000./600.)&&near(b.0,0.01*600./700.)&&origin(*b)==Point::new(30.,50.)));
    t.eq(5350, requests(fixture!("embedded")).1.len(), 0);
    // renderD supplies no substitute face. The ordinary viewer also
    // has a built-in provider, so disable it for this environment.
    let missing = Pdf::open(fixture!("subst").to_vec())
        .unwrap()
        .render_with(
            0,
            &|_, _, _| None,
            &|| false,
            crate::formats::pdf::RenderOptions {
                bundled_fonts: false,
                ..Default::default()
            },
        )
        .unwrap();
    t.eq(
        5351,
        (glyphs(&missing).len(), note(&missing, "Arial,Bold")),
        (0, true),
    );
    let (broken, log, _) = requests(fixture!("broken"));
    t.eq(5352, log.len(), 1);
    t.eq(5353, glyphs(&broken).len(), 1);
    let cid = render(fixture!("cid"));
    let gs = glyphs(&cid);
    t.eq(5354, gs.len(), 2);
    t.eq(
        5355,
        gs.iter().map(|(m, _)| origin(*m)).collect::<Vec<_>>(),
        [Point::new(20., 50.), Point::new(24., 50.)],
    );
    let vert = render(fixture!("vert"));
    t.ok(5356,matches!(glyphs(&vert).as_slice(),[(a,_),(b,_)]if close(origin(*a),15.,58.8)&&close(origin(*b),15.,68.8)));
}

pub(crate) fn run(t: &mut Checks) {
    geometry(t);
    procedures(t);
    programs(t);
    graphics::run(t);
    structure(t);
    bounds::run(t);
}

#[path = "pdf_graphics.rs"]
mod graphics;

// PdfRenderSpec uses init on the descriptor's closing ">>", leaving a
// stray '>' before /FontFile2. The numbered assertions intentionally run
// those exact bytes. Test the valid descriptors as a separate control so
// a failure to read a valid embedded program cannot hide behind fallback.
#[test]
fn valid_font_descriptors_use_the_embedded_glyphs() {
    for (data, expected) in [
        (
            fixture!("embedded"),
            vec![(1, 20., 50.), (2, 25., 50.), (3, 31., 50.), (1, 38., 50.)],
        ),
        (fixture!("symbolic"), vec![(1, 20., 50.), (2, 25., 50.)]),
        (fixture!("cid"), vec![(3, 20., 50.), (2, 24., 50.)]),
        (fixture!("vert"), vec![(1, 15., 58.8), (1, 15., 68.8)]),
    ] {
        let mut corrected = data.to_vec();
        let k = corrected
            .windows(12)
            .position(|x| x == b"> /FontFile2")
            .unwrap();
        corrected[k] = b' ';
        let pdf = Pdf::open(corrected).unwrap();
        let s = pdf
            .render(0, &|_, _, _| panic!("unexpected substitute"), &|| false)
            .unwrap();
        let gs = glyphs(&s);
        assert_eq!(gs.len(), expected.len());
        for ((m, (_, id)), (gid, x, y)) in gs.into_iter().zip(expected) {
            assert_eq!(id, gid);
            assert!(close(origin(m), x, y) && near(m.0, 0.01) && near(m.3, -0.01));
        }
    }
}

fn structure(t: &mut Checks) {
    let s = render(fixture!("form"));
    let forms = groups(&s);
    t.eq(
        5381,
        forms.iter().map(|(m, _)| origin(*m)).collect::<Vec<_>>(),
        [Point::new(15., 90.), Point::new(55., 90.)],
    );
    t.ok(5382,matches!(forms.first().and_then(|(_,g)|g.clip.as_deref()),Some([clip])if clip.bounds()==Some(Rect::new(0.,0.,20.,20.))));
    t.ok(
        5383,
        matches!(forms.as_slice(),[(_,a),(_,b)]if Arc::ptr_eq(&a.children,&b.children)),
    );
    let spent = |body: &str| {
        metered(
            doc(
                "/XObject << /F 10 0 R >>",
                body,
                vec![(
                    10,
                    stream(
                        "/Type /XObject /Subtype /Form /BBox [0 0 20 20]",
                        "0 0 1 rg 0 0 30 30 re f 1 0 0 rg 1 1 2 2 re f",
                    ),
                )],
            ),
            None,
        )
        .1
    };
    t.eq(
        5384,
        spent("/F Do /F Do /F Do") as i64 - spent("/F Do") as i64,
        4,
    );
    let recursive = render(doc(
        "/XObject << /F 10 0 R >>",
        "/F Do",
        vec![(
            10,
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 20 20] /Resources << /XObject << /F 10 0 R >> >>",
                "0 0 1 1 re f /F Do",
            ),
        )],
    ));
    t.eq(5385, groups(&recursive).len(), 1);
    let group_doc = render(doc(
        "/XObject << /G 10 0 R >> /ExtGState << /A << /ca 0.5 >> >>",
        "/A gs /G Do",
        vec![(
            10,
            stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 20 20] /Group << /S /Transparency /K true /I true >>",
                "0 0 1 rg 0 0 10 10 re f",
            ),
        )],
    ));
    // Knockout and alpha both force an isolated layer in the compositor.
    t.ok(5386,matches!(contents(&group_doc),[n]if group(n).is_some_and(|g|g.knockout)&&near(n.opacity,0.5)));
    t.ok(
        5387,
        all(contents(&group_doc))
            .iter()
            .any(|(_, n)| solid(n) == Some(BLUE) && near(n.opacity, 1.)),
    );
    t.eq(5388, colors(&render(fixture!("oc")).nodes), [WHITE, GREEN]);
    let annot = render(fixture!("annot"));
    let boxes = groups(&annot);
    t.ok(5389,matches!(boxes.as_slice(),[(m,_)]if close(origin(*m),140.,80.)&&close(m.map(Point::new(10.,20.)),100.,60.)));
    t.eq(5390, boxes.len(), 1);
    let base = Pdf::open(fixture!("annot").to_vec())
        .unwrap()
        .render_with(
            0,
            &|_, _, _| None,
            &|| false,
            crate::formats::pdf::RenderOptions {
                annotations: false,
                ..Default::default()
            },
        )
        .unwrap();
    t.eq(5391, groups(&base).len(), 0);
    let links = render(page(
        "/Annots [10 0 R 11 0 R]",
        "",
        "",
        vec![
            (
                10,
                b"<< /Type /Annot /Subtype /Link /Rect [10 10 50 30] /Border [0 0 2] /C [1 0 0] >>"
                    .to_vec(),
            ),
            (
                11,
                b"<< /Type /Annot /Subtype /Link /Rect [60 10 90 30] /Border [0 0 0] /C [0 1 0] >>"
                    .to_vec(),
            ),
        ],
    ));
    let strokes = all(&links.nodes)
        .into_iter()
        .filter_map(|(_, n)| match &n.op {
            Kind::Stroke(_, Brush::Solid(c), p) => Some((p.width, *c)),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(5392, strokes, [(2., RED)]);
    let ph = render(doc(
        "/XObject << /J 10 0 R >>",
        "q 50 0 0 30 10 10 cm /J Do Q q 50 0 0 30 100 10 cm /J Do Q",
        vec![(
            10,
            stream(
                "/Type /XObject /Subtype /Image /Width 4 /Height 4 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /JPXDecode",
                "junk",
            ),
        )],
    ));
    t.eq(
        5393,
        colors(&ph.nodes)
            .iter()
            .filter(|c| c[0] > 204 && c[0] < 230)
            .count(),
        2,
    );
    t.ok(5394, note(&ph, "2 JPEG 2000 images not shown"));
}

#[path = "pdf_bounds.rs"]
mod bounds;
