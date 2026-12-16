//! DocxDrawSpec. Feed the original DrawingML and VML fragments to the
//! same parser and painter used by the Word viewer. Where Rust reduces
//! shape descriptions to paths early, compare the resulting geometry.
use super::{
    geometry::{self, original_word_presets::pts},
    layout,
    lines::Op,
    model::{Graphic, Model, Object, Wrap},
    node,
    original_word_art::{drawing, finite, unknown_notes, xml},
    original_word_model::{objects, resolve, text_ops},
    package::Package,
    paint,
};
use crate::{
    formats::zip::original_archive::package_bytes,
    original::{
        Checks,
        encode::{png, solid},
    },
    vector::{Brush, Cap, GradientKind, Join, Kind, Matrix, Node, Path, Point, Rect, Scene, Verb},
};
use std::{io::Cursor, sync::Arc};

pub(crate) fn run(t: &mut Checks) {
    styles(t);
    pictures(t);
    diagrams(t);
    text_boxes(t);
    vml(t);
    limits(t);
}

fn paths(o: &Object) -> &[Node] {
    match &o.graphic {
        Graphic::Shape(nodes) => nodes,
        _ => &[],
    }
}
fn close(x: f32, y: f32) -> bool {
    (x - y).abs() <= 1e-3
}
fn rect_eq(a: Rect, b: Rect) -> bool {
    close(a.x, b.x)
        && close(a.y, b.y)
        && close(a.right(), b.right())
        && close(a.bottom(), b.bottom())
}
fn fill_rect(o: &Object) -> Option<Rect> {
    let [n] = paths(o) else { return None };
    let Kind::Fill(path, ..) = &n.op else {
        return None;
    };
    path.map(n.m).bounds()
}

fn inline(raw: &str, w: usize, h: usize) -> String {
    let (x, y) = (w * 12700, h * 12700);
    format!(
        "<w:drawing><wp:inline><wp:extent cx='{x}' cy='{y}'/><a:graphic><a:graphicData>{raw}</a:graphicData></a:graphic></wp:inline></w:drawing>"
    )
}
fn package(content: &str, rels: &str, extras: &[(&str, &[u8])]) -> Package {
    let body = format!(
        "<w:document xmlns:w='w' xmlns:wp='http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing' xmlns:a='http://schemas.openxmlformats.org/drawingml/2006/main'><w:body><w:p><w:r>{content}</w:r></w:p></w:body></w:document>"
    );
    let links = format!("<Relationships>{rels}</Relationships>");
    let mut files = vec![
        ("word/document.xml", body.as_bytes()),
        ("word/_rels/document.xml.rels", links.as_bytes()),
    ];
    files.extend_from_slice(extras);
    Package::read(Cursor::new(package_bytes(&files)), &|| false).unwrap()
}
fn object(m: &Model) -> &Object {
    let list = objects(m);
    assert_eq!(list.len(), 1, "expected one object in run");
    list[0]
}

fn styles(t: &mut Checks) {
    let src = xml(10140, 0);
    let (rounded, _) = drawing(src, 100., 50.);
    let transform =
        (Matrix::rotate(30f32.to_radians()) * Matrix::scale(-1., 1.)).around(Point::new(50., 25.));
    let closed = paths(&rounded);
    let ok = if let [fill, line] = closed
        && let Kind::Fill(path, Brush::Solid([255, 0, 0, a]), _) = &fill.op
        && let Kind::Stroke(outline, Brush::Solid([0, 0, 255, 255]), pen) = &line.op
    {
        // The roundRect adjustment sets a radius of 25% of the short side.
        let radius = path.0.iter().any(|op| match op {
            Verb::Line(p) | Verb::Move(p) => {
                close(p.x, 12.5) && close(p.y, 0.) || close(p.x, 0.) && close(p.y, 12.5)
            }
            _ => false,
        });
        radius
            && fill.m == transform
            && line.m == transform
            && path.0 == outline.0
            && (127..=128).contains(a)
            && pen.dash.as_ref() == [8., 6., 2., 6.]
            && pen.cap == Cap::Round
            && pen.join == Join::Bevel
    } else {
        false
    };
    // Reuse the exact line properties from the closed shape.
    let ln = &src[src.find("<a:ln ").unwrap()..src.find("</a:ln>").unwrap() + 7];
    let raw = format!("<wps:wsp><wps:spPr><a:prstGeom prst='line'/>{ln}</wps:spPr></wps:wsp>");
    let (line, _) = drawing(&raw, 100., 50.);
    let open = paths(&line);
    let heads = if let [head, tail, shaft] = open
        && let Kind::Fill(oval, ..) = &head.op
        && let Kind::Fill(triangle, ..) = &tail.op
    {
        oval.0.iter().any(|v| matches!(v, Verb::Cubic(..)))
            && oval
                .bounds()
                .is_some_and(|r| close(r.w, 4.) && close(r.h, 4.))
            && matches!(triangle.0.as_slice(),[Verb::Move(a),Verb::Line(b),Verb::Line(c),Verb::Close]
             if *a==Point::new(100.,50.) && close((*b-*c).length(),10.))
            && matches!(shaft.op, Kind::Stroke(..))
    } else {
        false
    };
    t.eq(
        10140,
        (
            (rounded.w, rounded.h, rounded.h - rounded.descent),
            ok,
            heads,
            finite(open) && finite(closed),
        ),
        ((100., 50., 50.), true, true, true),
    );
    let (horizontal, _) = drawing(xml(10141, 0), 100., 0.);
    let custom = paths(&horizontal);
    let dash = custom.first().and_then(|n| match &n.op {
        Kind::Stroke(_, _, p) => Some(p.dash.as_ref()),
        _ => None,
    });
    t.eq(
        10141,
        (dash, finite(custom)),
        (Some(&[4., 2., 1., 2.][..]), true),
    );
    let fills = [0, 1, 2].map(|i| drawing(xml(10142, i), 80., 40.));
    let [(lin, _), (rad, _), (pat, notes)] = &fills;
    let gradient = |o: &Object, radial: bool| {
        let [n] = paths(o) else { return false };
        let Kind::Fill(_, Brush::Gradient(g), _) = &n.op else {
            return false;
        };
        g.stops.len() == 2
            && match g.kind {
                GradientKind::Linear(a, b) => {
                    !radial && close((b.y - a.y).atan2(b.x - a.x).to_degrees(), 45.)
                }
                GradientKind::Radial { .. } => radial,
            }
    };
    let solid = matches!(
        paths(pat),
        [Node {
            op: Kind::Fill(_, Brush::Solid(_), _),
            ..
        }]
    );
    t.eq(
        10142,
        (
            gradient(lin, false),
            gradient(rad, true),
            solid,
            notes.iter().any(|s| s.contains("pattern")),
        ),
        (true, true, true, true),
    );
    theme(t);
    let [tint, shade, lum, sat] = [0, 1, 2, 3].map(|i| {
        let (obj, _) = drawing(xml(10144, i), 10., 10.);
        match paths(&obj) {
            [
                Node {
                    op: Kind::Fill(_, Brush::Solid(c), _),
                    ..
                },
            ] => Some(c.map(|x| x as f32 / 255.)),
            _ => None,
        }
    });
    t.eq(
        10144,
        (
            tint.is_some_and(|[r, ..]| r > 0.7 && r < 0.8),
            shade.is_some_and(|[r, ..]| r > 0.2 && r < 0.3),
            lum.is_some_and(|[r, g, b, _]| r > g && g > b && r < 0.75),
            sat.is_some_and(|[r, g, b, _]| (r - g).abs() < 0.02 && (g - b).abs() < 0.02),
        ),
        (true, true, true, true),
    );
    let (group, _) = drawing(xml(10145, 0), 200., 100.);
    t.ok(
        10145,
        fill_rect(&group).is_some_and(|actual| rect_eq(actual, Rect::new(0., 0., 100., 50.))),
    );
}

fn theme(t: &mut Checks) {
    // Supply sampleTheme as the colour scheme alongside sampleThemeXml.
    let scheme = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("accent1", "4472C4"),
        ("accent2", "ED7D31"),
        ("accent3", "A5A5A5"),
        ("accent4", "FFC000"),
        ("accent5", "5B9BD5"),
        ("accent6", "70AD47"),
    ]
    .map(|(key, rgb)| format!("<a:{key}><a:srgbClr val='{rgb}'/></a:{key}>"))
    .concat();
    let theme = xml(10143, 1).replace(
        "<a:themeElements>",
        &format!("<a:themeElements><a:clrScheme>{scheme}</a:clrScheme>"),
    );
    let pkg = package(
        &inline(xml(10143, 0), 100, 50),
        "",
        &[("word/theme/theme1.xml", theme.as_bytes())],
    );
    assert!(pkg.tree("theme").unwrap().find("fmtScheme").is_some());
    let (model, _) = resolve(&pkg);
    let nodes = paths(object(&model));
    let fill = nodes
        .iter()
        .any(|n| matches!(&n.op,Kind::Fill(_,Brush::Gradient(g),_) if g.stops.len()==2));
    let line = nodes.iter().any(|n| {
        matches!(&n.op, Kind::Stroke(_, _, pen)
            if pen.cap == Cap::Round && pen.dash.as_ref() == [8., 6.])
    });
    let color = model.trace.box_marks.first().is_some_and(|c| {
        c[..3]
            .iter()
            .all(|&x| (x as f32 / 255. - 0.8).abs() <= 0.05)
    });
    t.eq(10143, (fill, line, color), (true, true, true));
}

fn scene(m: &Model) -> Scene {
    let mut flow = layout::Flow::new(m, Default::default(), 48 << 20, &|| false);
    let page = flow.page(0).unwrap().0;
    paint::scene(&page, None, &|_, _, _| None, &|| false, None).unwrap()
}
fn content(scene: &Scene) -> &[Node] {
    // Exclude the full-page clip and white paper from all ink tests.
    let [
        Node {
            op: Kind::Group(page),
            ..
        },
    ] = scene.nodes.as_ref()
    else {
        panic!("page group")
    };
    &page.children[1..]
}
fn any(nodes: &[Node], pred: &dyn Fn(&Node) -> bool) -> bool {
    nodes
        .iter()
        .any(|n| pred(n) || matches!(&n.op,Kind::Group(g) if any(&g.children,pred)))
}
fn clip(n: &Node) -> bool {
    matches!(&n.op,Kind::Group(g) if g.clip.is_some())
}
fn picture(raw: &str, w: usize, h: usize, svg: bool, pixel: [u8; 4]) -> Package {
    let rels="<Relationship Id='rImg' Target='media/photo.png' Type='image'/>
              <Relationship Id='rSvg' Target='media/vec.svg' Type='image'/>
              <Relationship Id='rEmf' Target='media/clip.emf' Type='image'/>
              <Relationship Id='rWmf' Target='media/clip.wmf' Type='image'/>
              <Relationship Id='rExt' Target='https://example.com/x.png' TargetMode='External' Type='image'/>";
    let red = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="red"/></svg>"#;
    let image = png(&solid(1, 1, pixel));
    let mut media = vec![
        ("word/media/photo.png", image.as_slice()),
        ("word/media/clip.emf", b"emf"),
        ("word/media/clip.wmf", b"wmf"),
    ];
    if svg {
        media.push(("word/media/vec.svg", red));
    }
    package(&inline(raw, w, h), rels, &media)
}
fn same_image(pkg: &Package, o: &Object, path: &str) -> bool {
    let Some(bytes) = pkg.bytes(path) else {
        return false;
    };
    match &o.graphic {
        Graphic::Image { data, .. } => Arc::ptr_eq(&bytes, data),
        Graphic::Composite(_, pics) => pics.iter().any(|p| Arc::ptr_eq(&bytes, &p.image.data)),
        _ => false,
    }
}
fn pictures(t: &mut Checks) {
    let blue = [0, 0, 255, 255];
    // Rust selects one resource during parsing. Check each relationship
    // by also loading the same document without the optional vector part.
    let plain = xml(10146, 0);
    let selected = [true, false].map(|vector| {
        let pkg = picture(plain, 100, 100, vector, blue);
        let model = resolve(&pkg).0;
        let o = object(&model);
        let path = if vector {
            "word/media/vec.svg"
        } else {
            "word/media/photo.png"
        };
        same_image(&pkg, o, path)
            && matches!(&o.graphic, Graphic::Image { svg, crop, opacity, .. }
                if *svg == vector && *crop == [0.1, 0.2, 0.1, 0.] && *opacity == 0.75)
    });
    t.eq(10146, selected, [true, true]);
    let simple = std::array::from_fn::<_, 10, _>(|i| {
        let pkg = picture(xml(10147, i), 100, 100, true, blue);
        let m = resolve(&pkg).0;
        matches!(object(&m).graphic, Graphic::Image { .. })
    });
    t.eq(10147, simple, [false; 10]);
    let [ell, emf, external] =
        [0, 1, 2].map(|i| resolve(&picture(xml(10148, i), 80, 60, true, [10, 20, 30, 255])).0);
    let output = scene(&ell);
    let placeholder =
        |m: &Model| matches!(object(m).graphic, Graphic::Placeholder) && !m.warnings.is_empty();
    t.eq(
        10148,
        (
            any(content(&output), &clip) && finite(&output.nodes),
            placeholder(&emf),
            placeholder(&external),
        ),
        (true, true, true),
    );

    let cropped = plain
        .replace("l='10000' t='20000' r='10000'", "l='25000' t='0' r='25000'")
        .replace("amt='75000'", "amt='50000'");
    let painted = [true, false].map(|svg| {
        let model = resolve(&picture(&cropped, 100, 50, svg, blue)).0;
        let s = scene(&model);
        let layer = content(&s);
        let fill = any(layer, &|n| {
            matches!(n.op, Kind::Fill(_, Brush::Solid([255, 0, 0, 255]), _))
        });
        let image = any(
            layer,
            &|n| matches!(&n.op,Kind::Image(img,_) if img.pixels.as_slice()==[blue]),
        );
        let opacity = any(layer, &|n| clip(n) && close(n.opacity, 0.5));
        let crop = matches!(
            object(&model).graphic,
            Graphic::Image {
                crop: [0.25, 0., 0.25, 0.],
                ..
            }
        );
        (fill, image, opacity, crop)
    });
    t.eq(
        10149,
        painted,
        [(true, false, true, true), (false, true, true, true)],
    );
}
fn diagrams(t: &mut Checks) {
    let (canvas, _) = drawing(xml(10150, 0), 100., 100.);
    t.ok(10150, !paths(&canvas).is_empty());
    let img = png(&solid(1, 1, [10, 20, 30, 255]));
    let draw_rel =
        "<Relationship Id='rDiagDraw' Target='diagrams/drawing1.xml' Type='diagramDrawing'/>";
    let refs = format!(
        "{draw_rel}<Relationship Id='rDm' Target='diagrams/data1.xml' Type='diagramData'/>"
    );
    let local = b"<Relationships><Relationship Id='rPicInDsp' Target='../media/smartart_img.png' Type='image'/></Relationships>";
    let art = "word/media/smartart_img.png";
    let first = "word/diagrams/drawing1.xml";
    let pkg = package(
        &inline(xml(10151, 0), 200, 100),
        &refs,
        &[
            ("word/diagrams/data1.xml", xml(10151, 1).as_bytes()),
            (first, xml(10151, 2).as_bytes()),
            ("word/diagrams/_rels/drawing1.xml.rels", local),
            (art, &img),
        ],
    );
    assert_eq!(pkg.link(first, "rPicInDsp"), Some(art));
    assert!(pkg.link(&pkg.main, "rPicInDsp").is_none());
    let m = resolve(&pkg).0;
    let shape = object(&m);
    let image = same_image(&pkg, shape, art)
        || any(
            paths(shape),
            &|n| matches!(&n.op,Kind::Image(i,_) if i.pixels.as_slice()==[[10,20,30,255]]),
        );
    t.eq(10151, (image, !shape.boxes.is_empty()), (true, true));
    let fb = inline(xml(10152, 0), 100, 50);
    let found = resolve(&package(
        &fb,
        draw_rel,
        &[(first, xml(10152, 1).as_bytes())],
    ))
    .0;
    let missing = resolve(&package(&fb, "", &[])).0;
    let rectangle = matches!(
        paths(object(&found)),
        [Node { op: Kind::Fill(p, Brush::Solid([0x12, 0x34, 0x56, 255]), _), .. }] if p.0.len() == 5
    );
    let smart_art = |m: &Model| {
        matches!(object(m).graphic, Graphic::Placeholder)
            && m.warnings.iter().any(|s| s.contains("SmartArt"))
    };
    t.eq(10152, (rectangle, smart_art(&missing)), (true, true));
    // With two candidates the Haskell probe must never request their
    // content. Supply both parts anyway so a first-match fallback is caught.
    let xml_part = b"<dsp:drawing><dsp:spTree><dsp:sp><dsp:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='1270000' cy='635000'/></a:xfrm><a:prstGeom prst='rect'/></dsp:spPr></dsp:sp></dsp:spTree></dsp:drawing>";
    let rels = format!(
        "{draw_rel}<Relationship Id='rOther' Target='diagrams/drawing2.xml' Type='diagramDrawing'/>"
    );
    let pkg = package(
        &inline(xml(10189, 0), 100, 50),
        &rels,
        &[(first, xml_part), ("word/diagrams/drawing2.xml", xml_part)],
    );
    let amb = resolve(&pkg).0;
    t.eq(
        10189,
        (
            smart_art(&amb),
            amb.warnings.iter().any(|s| s.contains("ambiguous")),
        ),
        (true, true),
    );
}

fn in_doc(src: &str, w: usize, h: usize) -> Model {
    resolve(&package(&inline(src, w, h), "", &[])).0
}
fn box_src(value: &str, attrs: &str, wrap: &str) -> String {
    format!(
        "<wps:wsp><wps:spPr><a:xfrm {attrs}/><a:prstGeom prst='rect'/><a:noFill/></wps:spPr>
    <wps:txbx><w:txbxContent><w:p><w:r><w:t>{value}</w:t></w:r></w:p></w:txbxContent></wps:txbx>
    <wps:bodyPr lIns='0' rIns='0' tIns='0' bIns='0' anchor='t' wrap='{wrap}'/></wps:wsp>"
    )
}
fn no_wrap(raw: &str, word: &str, h: usize) -> bool {
    // Rust's layout API has no BoxSpec callback. Make wrap observable
    // by exceeding the width while keeping the insets and actual layout.
    let long = format!("{}end", format!("{word} ").repeat(8));
    let m = in_doc(
        &raw.replace(&format!(">{word}<"), &format!(">{long}<")),
        100,
        h,
    );
    let o = object(&m);
    let lines: std::collections::HashSet<_> = o
        .boxes
        .iter()
        .filter(|it| matches!(it.op, Op::Text(..)))
        .map(|it| (it.m.4.to_bits(), it.m.5.to_bits()))
        .collect();
    lines.len() == 1 && text_ops(&o.boxes) == long
}
fn text_boxes(t: &mut Checks) {
    let vertical = xml(10153, 0);
    let m = in_doc(vertical, 100, 50);
    let o = object(&m);
    let note = m.warnings.iter().any(|n| n.contains("vertical"));
    let background = paths(o)
        .iter()
        .any(|n| matches!(&n.op, Kind::Fill(_, Brush::Solid([16, 32, 48, 255]), _)));
    let s = scene(&m);
    t.eq(
        10153,
        (
            note,
            m.trace.box_widths.as_slice(),
            no_wrap(vertical, "Hello", 50),
            background,
            any(content(&s), &clip),
            (o.w, o.h),
        ),
        (true, &[40.][..], true, true, true, (100., 50.)),
    );

    let raw = box_src("hello", "", "none");
    let m = in_doc(&raw, 100, 40);
    let o = object(&m);
    t.eq(
        10186,
        (
            m.trace.box_widths.as_slice(),
            no_wrap(&raw, "hello", 40),
            text_ops(&o.boxes),
            m.warnings.is_empty(),
        ),
        (&[100.][..], true, "hello".to_owned(), true),
    );

    let transforms = ["", "flipH='1'", "flipV='1'", "flipH='1' flipV='1'"].map(|attrs| {
        let m = in_doc(&box_src("Hi", attrs, "square"), 100, 50);
        let o = object(&m);
        let linear = o.boxes.iter().find(|it| matches!(it.op, Op::Text(..)))?.m;
        Some([linear.0, linear.1, linear.2, linear.3])
    });
    let matched = std::array::from_fn::<_, 4, _>(|i| {
        let s = if i < 2 { 1. } else { -1. };
        transforms[i].is_some_and(|m| {
            m.into_iter()
                .zip([s, 0., 0., s])
                .all(|(a, b)| (a - b).abs() <= 1e-6)
        })
    });
    t.eq(10190, matched, [true; 4]);
}

fn legacy(raw: &str) -> Model {
    resolve(&package(raw, "", &[])).0
}
fn vml(t: &mut Checks) {
    let [box_model, path_model] = [0, 1].map(|i| legacy(xml(10154, i)));
    let o = object(&box_model);
    let cross_ref = o.float.is_none()
        && (o.w, o.h) == (100., 50.)
        && !box_model.trace.box_lines.is_empty()
        && paths(o)
            .iter()
            .any(|n| matches!(&n.op,Kind::Fill(p,..) if p.0.len()==5));
    let p = object(&path_model);
    let path = p.float.is_none() && (p.w, p.h) == (80., 80.) && !paths(p).is_empty();
    t.eq(10154, (cross_ref, path), (true, true));

    let shapes = [0, 1, 2, 3, 4].map(|i| {
        let m = legacy(xml(10155, i));
        let o = object(&m);
        o.float.is_none() && !paths(o).is_empty()
    });
    let preview = png(&solid(1, 1, [0, 0, 255, 255]));
    let pkg = package(
        xml(10155, 5),
        "<Relationship Id='rOle' Type='image' Target='media/ole.png'/>",
        &[("word/media/ole.png", &preview)],
    );
    let m = resolve(&pkg).0;
    let ole = object(&m);
    t.eq(
        10155,
        (
            shapes,
            ole.float.is_none(),
            (ole.w, ole.h),
            same_image(&pkg, ole, "word/media/ole.png"),
        ),
        ([true; 5], true, (90., 30.), true),
    );

    let mark = legacy(xml(10156, 0));
    let wm = object(&mark);
    let behind = wm
        .float
        .is_some_and(|f| f.behind && matches!(f.wrap, Wrap::None));
    let s = scene(&mark);
    let rot = close(wm.rotate.to_degrees().rem_euclid(360.) as f32, 315.);
    t.eq(
        10156,
        (
            behind,
            rot,
            text_ops(&wm.boxes),
            !content(&s).is_empty() && finite(content(&s)),
        ),
        (true, true, "CONFIDENTIAL".to_owned(), true),
    );

    let multiple = legacy(xml(10157, 0));
    let shape = matches!(object(&multiple).graphic, Graphic::Shape(_));
    t.eq(
        10157,
        (
            shape,
            multiple.warnings.iter().any(|n| n.contains("multiple")),
        ),
        (true, true),
    );

    let rects = [0, 1, 2, 3].map(|i| {
        let m = legacy(xml(10182, i));
        // DocxDrawSpec checks a single evaluated path before painting.
        // VML's default outline and fill must share that same geometry.
        let [fill, outline] = paths(object(&m)) else {
            return None;
        };
        let (Kind::Fill(a, ..), Kind::Stroke(b, ..)) = (&fill.op, &outline.op) else {
            return None;
        };
        if !Arc::ptr_eq(a, b) || fill.m != outline.m {
            return None;
        }
        a.map(fill.m).bounds()
    });
    t.eq(10182, rects, [Some(Rect::new(0., 0., 80., 40.)); 4]);

    let huge = legacy(xml(10185, 0));
    let txt = text_ops(&object(&huge).boxes);
    let paints = scene(&huge);
    let truncated = |messages: &[String]| messages.iter().any(|s| s.contains("truncated"));
    // VML is lowered together with other objects. Inspect the stored
    // glyph count, then paint the resulting object independently.
    t.eq(
        10185,
        (
            txt.chars().count(),
            truncated(&huge.warnings),
            (1..=1024).contains(&paints.glyphs.len()) && !content(&paints).is_empty(),
            truncated(&paints.warnings),
        ),
        (1024, true, true, true),
    );
    vml_curves(t);
}

fn path_in_vml(src: &str) -> Path {
    let m = legacy(src);
    paths(object(&m))
        .iter()
        .find_map(|n| {
            if let Kind::Fill(p, ..) | Kind::Stroke(p, ..) = &n.op {
                Some(p.map(n.m))
            } else {
                None
            }
        })
        .unwrap_or_default()
}
fn vml_curves(t: &mut Checks) {
    let eval = |cmd: &str| {
        path_in_vml(&format!(
            "<w:pict><v:shape coordsize='1000,1000' style='width:100pt;height:100pt' path='{cmd}' fillcolor='red'/></w:pict>"
        ))
    };
    let arcs = ["ae", "al"].map(|op| {
        let p = eval(&format!("m 0,0 {op} 500,500,200,200,0,5898240 e"));
        let [Verb::Move(start), next, Verb::Cubic(..), ..] = &p.0[..] else {
            return false;
        };
        let to = match (op, next) {
            ("ae", Verb::Line(p)) | ("al", Verb::Move(p)) => p,
            _ => return false,
        };
        *start == Point::default() && (to.x - 70.).abs() <= 0.5 && (to.y - 50.).abs() <= 0.5
    });
    t.eq(10187, arcs, [true, true]);
    // Recover each quadratic control point from *both* ends of the
    // equivalent cubic to distinguish a curve from the chord or polyline.
    let start = Point::default();
    let end = Point::new(100., 0.);
    let high = Point::new(50., 100.);
    let chain = [(Point::new(0., 100.), high), (Point::new(100., 100.), end)];
    let check = |cmd: &str, first: Point, quads: &[(Point, Point)], closed: bool| {
        let p = eval(cmd);
        let [Verb::Move(from), rest @ ..] = p.0.as_slice() else {
            return false;
        };
        if *from != first
            || rest.len() != quads.len() + usize::from(closed)
            || closed && rest.last() != Some(&Verb::Close)
        {
            return false;
        }
        let mut at = first;
        for (v, &(q, target)) in rest.iter().zip(quads) {
            let Verb::Cubic(a, b, c) = *v else {
                return false;
            };
            if (at + (a - at) * 1.5 - q).length() > 0.001
                || (c + (b - c) * 1.5 - q).length() > 0.001
                || c != target
            {
                return false;
            }
            at = c;
        }
        true
    };
    t.eq(
        10188,
        [
            check("m 0,0 qb 0,1000 1000,1000 1000,0 e", start, &chain, false),
            check("m 0,0 qb 500,1000 1000,0 e", start, &[(high, end)], false),
            check("qb 0,1000 1000,1000 1000,0 e", end, &chain, true),
        ],
        [true; 3],
    );
}

// The original in-memory Drawing is already reduced to paths by this
// stage in Rust. Construct each hand-built case at the XML boundary.
fn rect(name: &str, side: i32) -> String {
    let e = side * 12700;
    format!(
        "<wps:wsp><wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='{e}' cy='{e}'/></a:xfrm><a:prstGeom prst='{name}'/><a:solidFill><a:srgbClr val='000000'/></a:solidFill></wps:spPr></wps:wsp>"
    )
}
fn group(body: &str) -> String {
    format!("<wpg:wgp><wpg:grpSpPr/>{body}</wpg:wgp>")
}
fn custom(spec: &str, cmds: &str, w: f32, h: f32) -> Path {
    let raw = format!(
        "<wps:spPr><a:custGeom><a:pathLst><a:path {spec}>{cmds}</a:path></a:pathLst></a:custGeom></wps:spPr>"
    );
    let root = node::tree(&raw).unwrap();
    let (mut layers, _) = geometry::paths(&root, w, h);
    assert_eq!(layers.len(), 1);
    layers.pop().unwrap().path
}
fn limits(t: &mut Checks) {
    let (zero, _) = drawing(xml(10158, 0), 100., 100.);
    t.ok(
        10158,
        matches!(zero.graphic, Graphic::Shape(ref n) if n.is_empty()&&finite(n)),
    );
    let (parsed, notes) = drawing(xml(10159, 0), 50., 50.);
    let deep = (0..50).fold(rect("rect", 50), |s, _| group(&s));
    let (rendered, limit) = drawing(&deep, 50., 50.);
    t.eq(
        10159,
        (
            matches!(parsed.graphic, Graphic::Shape(_)),
            !notes.is_empty(),
            finite(paths(&rendered)),
            limit.iter().any(|s| s.contains("depth")),
        ),
        (true, true, true, true),
    );
    const MAX_PATH: usize = 4096;
    let lines = "<a:moveTo><a:pt x='0' y='0'/></a:moveTo>".to_owned()
        + &"<a:lnTo><a:pt x='100' y='100'/></a:lnTo>".repeat(20_000);
    let n = custom("w='100' h='100'", &lines, 100., 100.).0.len();
    let (many, capped) = drawing(&group(&rect("rect", 10).repeat(5000)), 100., 100.);
    t.eq(
        10161,
        (
            (1..=MAX_PATH + 16).contains(&n),
            capped.iter().any(|s| s.contains("capped")),
            !paths(&many).is_empty() && finite(paths(&many)),
        ),
        (true, true, true),
    );
    let neg = rect("rect", -50);
    let negative = [(-100., -200.), (-30., -40.), (0., 0.)].map(|(w, h)| {
        let (o, _) = drawing(&neg, w, h);
        (o.w, o.h, o.h - o.descent, paths(&o).len())
    });
    t.eq(10162, negative, [(0., 0., 0., 0); 3]);
    let star="<wps:wsp><wps:spPr><a:xfrm><a:off x='0' y='0'/><a:ext cx='1270000' cy='1016000'/></a:xfrm>
     <a:prstGeom prst='star5'/><a:solidFill><a:srgbClr val='000000'/></a:solidFill>
     <a:ln w='12700' cap='flat'><a:solidFill><a:srgbClr val='000000'/></a:solidFill><a:prstDash val='solid'/><a:miter/></a:ln></wps:spPr></wps:wsp>";
    // Force both independent models through layout and painting and
    // compare the paths as values as well as their Debug representations.
    let inspect = || {
        let m = in_doc(star, 100, 80);
        let s = scene(&m);
        let o = object(&m);
        let shapes = paths(o);
        let verbs = shapes
            .iter()
            .filter_map(|n| match &n.op {
                Kind::Fill(p, ..) | Kind::Stroke(p, ..) => Some(p.map(n.m).0),
                _ => None,
            })
            .collect::<Vec<_>>();
        (
            (o.w, o.h),
            verbs,
            format!("{shapes:?}"),
            !content(&s).is_empty() && finite(&s.nodes),
        )
    };
    let a = inspect();
    let b = inspect();
    t.ok(
        10163,
        a == b && a.0 == (100., 80.) && a.1.len() == 2 && !a.2.is_empty() && a.3,
    );

    let bounded = |p: &Path, w: f32, h: f32| {
        let v = pts(p);
        !v.is_empty()
            && v.iter()
                .all(|p| p.x.abs() <= 64. * w + 1e-6 && p.y.abs() <= 64. * h + 1e-6)
    };
    let vml = path_in_vml(xml(10183, 0));
    let big = custom(
        "w='1' h='1'",
        "<a:moveTo><a:pt x='-500000' y='500000'/></a:moveTo><a:lnTo><a:pt x='500000' y='-500000'/></a:lnTo>",
        2.,
        1.,
    );
    t.eq(
        10183,
        (bounded(&vml, 10., 5.), bounded(&big, 2., 1.)),
        (true, true),
    );
    let note = ["unknown preset shape drawn as a rectangle"];
    let bogus = (1..=500)
        .map(|i| rect(&format!("bogus_{i}"), 20))
        .collect::<String>();
    let (obj, messages) = drawing(&group(&bogus), 100., 100.);
    let one = unknown_notes("attackerBogus1") == note && unknown_notes("attackerBogus2") == note;
    let unsupported = drawing(xml(10184, 0), 50., 50.).1 == ["unsupported drawing element"];
    // Rust collects drawing and layout diagnostics in Model::warn.
    let mut cap = in_doc(&box_src("", "", "square"), 50, 50);
    for i in 1..=100 {
        cap.warn(&format!("distinct note #{i}"));
    }
    t.eq(
        10184,
        (
            one,
            unsupported,
            paths(&obj).len(),
            messages == note,
            cap.warnings.len(),
        ),
        (true, true, 500, true, 32),
    );

    let width = |o: &Object| {
        paths(o)
            .iter()
            .any(|n| matches!(&n.op, Kind::Stroke(_,_,pen) if pen.width<=1584.))
    };
    let wide = legacy(xml(10191, 0));
    let (dml, _) = drawing(xml(10191, 1), 50., 50.);
    let arcs = "<a:moveTo><a:pt x='50' y='0'/></a:moveTo>".to_owned()
        + &"<a:arcTo wR='50' hR='50' stAng='0' swAng='21600000'/>".repeat(MAX_PATH);
    let bomb = custom("w='100' h='100'", &arcs, 100., 100.);
    t.eq(
        10191,
        (
            width(object(&wide)),
            width(&dml),
            (2..=MAX_PATH).contains(&bomb.0.len()),
        ),
        (true, true, true),
    );
}
