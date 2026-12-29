//! DocxDrawSpec presets and custom shapes. Use the evaluated production
//! paths for geometry, then draw every preset into a 48 x 36 scene.
use super::super::{
    draw,
    model::{self, Graphic},
    node,
    original_word_art::{finite_path, input},
    style::Theme,
};
use super::*;
use crate::{
    original::Checks,
    vector::{Kind, Matrix, Node, Scene, Verb, render},
};

fn properties(name: &str, adjustments: &[(&str, i32)]) -> String {
    let av = adjustments
        .iter()
        .map(|(name, v)| format!("<a:gd name='{name}' fmla='val {v}'/>"))
        .collect::<String>();
    format!("<a:prstGeom prst='{name}'><a:avLst>{av}</a:avLst></a:prstGeom>")
}
fn evaluate(props: &str, w: f32, h: f32) -> Vec<Layer> {
    let s = format!("<wps:spPr>{props}</wps:spPr>");
    paths(&node::tree(&s).unwrap(), w, h).0
}
fn preset(name: &str, adjustments: &[(&str, i32)], w: f32, h: f32) -> Vec<Layer> {
    evaluate(&properties(name, adjustments), w, h)
}
fn regular(name: &str) -> Vec<Layer> {
    preset(name, &[], 100., 100.)
}

fn draw_shape(name: &str, w: f32, h: f32, attrs: &str, paint: &str) -> Vec<Node> {
    let src = format!(
        "<wps:wsp><wps:spPr><a:xfrm {attrs}/>{}{paint}</wps:spPr></wps:wsp>",
        properties(name, &[])
    );
    let mut o = model::Object {
        w,
        h,
        descent: 0.,
        float: None,
        rotate: 0.,
        graphic: Graphic::Placeholder,
        boxes: vec![],
    };
    draw::drawing(
        &node::tree(&src).unwrap(),
        &mut o,
        &Theme::default(),
        &mut |_| {},
    );
    if let Graphic::Shape(shapes) = o.graphic {
        shapes.to_vec()
    } else {
        vec![]
    }
}
pub(in crate::formats::docx) fn pts(path: &Path) -> Vec<Point> {
    let mut all = vec![];
    for v in &path.0 {
        match *v {
            Verb::Move(p) | Verb::Line(p) => all.push(p),
            Verb::Cubic(a, b, c) => all.extend([a, b, c]),
            Verb::Close => (),
        }
    }
    all
}
fn points(layers: &[Layer]) -> Vec<Point> {
    layers.iter().flat_map(|l| pts(&l.path)).collect()
}
fn samples(path: &Path) -> Vec<Point> {
    let mut out = vec![];
    let mut start = Point::default();
    let mut at = start;
    for v in &path.0 {
        match *v {
            Verb::Move(p) => {
                start = p;
                at = p;
            }
            Verb::Line(p) => at = p,
            Verb::Cubic(a, b, end) => {
                out.push((at + end) * 0.125 + (a + b) * 0.375);
                at = end;
            }
            Verb::Close => {
                at = start;
                continue;
            }
        }
        out.push(at)
    }
    out
}
fn hit(pts: &[Point], x: f32, y: f32, eps: f32) -> bool {
    pts.iter()
        .any(|p| (p.x - x).abs() <= eps && (p.y - y).abs() <= eps)
}
fn finite_layers(layers: &[Layer]) -> bool {
    layers.iter().all(|l| finite_path(&l.path))
}
fn custom(gds: &str, paths: &str) -> String {
    format!("<a:custGeom>{gds}<a:pathLst>{paths}</a:pathLst></a:custGeom>")
}
fn all() -> impl Iterator<Item = &'static str> {
    input("presets.txt").split_whitespace()
}
pub(crate) fn run(t: &mut Checks) {
    t.ok(
        10129,
        input("required.txt")
            .split_whitespace()
            .all(|n| table().contains_key(n))
            && table().len() >= 60,
    );
    assert_eq!(all().count(), 130);
    let missing = all()
        .filter(|n| {
            let v = preset(n, &[], 120., 80.);
            !table().contains_key(n)
                || v.is_empty()
                || v.iter()
                    .any(|p| p.path.0.is_empty() || !finite_path(&p.path))
        })
        .collect::<Vec<_>>();
    t.eq(10130, missing, Vec::<&str>::new());
    let mut bad = vec![];
    for name in all() {
        for v in [-10000000, -1, 0, 50000, 100000, 10000000] {
            let args = ["adj", "adj1", "adj2", "adj3", "adj4"].map(|k| (k, v));
            if !finite_layers(&preset(name, &args, 120., 80.)) {
                bad.push((name, v))
            }
        }
    }
    t.eq(10131, bad, Vec::<(&str, i32)>::new());
    let name = "definitelyNotAPreset";
    let fallback = preset(name, &[], 100., 50.);
    let notes = super::super::original_word_art::unknown_notes(name);
    t.eq(
        10132,
        (
            !table().contains_key(name),
            !notes.is_empty(),
            fallback.len(),
            fallback[0].path.bounds(),
        ),
        (true, true, 1, Some(Rect::new(0., 0., 100., 50.))),
    );
    guides(t);
    transforms(t);
    hostile(t);
    raster(t);
    audit(t);
}
fn guides(t: &mut Checks) {
    let mut env = Guides::new(100., 50., 0., 0.);
    for (k, x) in [
        ("a", 100),
        ("b", 50),
        ("c", 25),
        ("neg", -40),
        ("zero", 0),
        ("ang90", 5400000),
        ("ang45", 2700000),
    ] {
        env.add(k, &format!("val {x}"))
    }
    let tests = [
        ("*/ a b c", 200.),
        ("+- a b c", 125.),
        ("+/ a b c", 6.),
        ("?: a b c", 50.),
        ("?: neg b c", 25.),
        ("?: zero b c", 25.),
        ("abs neg", 40.),
        ("at2 0 100", 5400000.),
        ("cat2 100 0 100", 0.),
        ("sat2 100 0 100", 100.),
        ("cos 100 ang90", 0.),
        ("sin 100 ang90", 100.),
        ("tan 100 ang45", 100.),
        ("max a b", 100.),
        ("min a b", 50.),
        ("mod 3 4 0", 5.),
        ("pin 10 25 20", 20.),
        ("pin 10 5 20", 10.),
        ("sqrt 144", 12.),
        ("val a", 100.),
    ];
    t.ok(
        10133,
        tests.into_iter().all(|(formula, want)| {
            let eps = if formula.starts_with("at2") {
                1e-2
            } else if formula.starts_with("tan") {
                1e-4
            } else {
                1e-6
            };
            (env.eval(formula) - want).abs() <= eps
        }),
    );
    let guides = "<a:avLst><a:gd name='adj' fmla='val 50000'/></a:avLst><a:gdLst><a:gd name='mx' fmla='*/ w adj 100000'/></a:gdLst>";
    let cmds = r#"<a:path>
        <a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="mx" y="0"/></a:lnTo>
        <a:quadBezTo><a:pt x="w" y="0"/><a:pt x="w" y="h"/></a:quadBezTo>
        <a:cubicBezTo><a:pt x="mx" y="h"/><a:pt x="0" y="h"/><a:pt x="0" y="0"/></a:cubicBezTo><a:close/></a:path>
        <a:path w="100" h="100" fill="none"><a:moveTo><a:pt x="0" y="50"/></a:moveTo>
        <a:arcTo wR="50" hR="50" stAng="10800000" swAng="10800000"/></a:path>"#;
    let shapes = evaluate(&custom(guides, cmds), 200., 100.);
    t.ok(
        10134,
        matches!(&shapes[..],[a,b] if a.fill==Some(0.)&&b.fill.is_none()&&b.stroke)
            && finite_layers(&shapes),
    );
}

fn control_bounds(path: &Path) -> Option<Rect> {
    Rect::points(pts(path))
}
const BLACK: &str = "<a:solidFill><a:srgbClr val='000000'/></a:solidFill>";
fn transforms(t: &mut Checks) {
    let r = preset("rect", &[], 137.5, 82.25);
    t.ok(
        10135,
        matches!(&r[..],[r] if control_bounds(&r.path)==Some(Rect::new(0.,0.,137.5,82.25))),
    );
    let e = preset("ellipse", &[], 160., 90.);
    let q = samples(&e[0].path);
    t.ok(
        10136,
        e.len() == 1
            && q.len() >= 8
            && q.iter().all(|p| {
                (((p.x - 80.) / 80.).powi(2) + ((p.y - 45.) / 45.).powi(2) - 1.).abs() < 0.01
            }),
    );
    let rect = draw_shape("rect", 100., 100., "rot='5400000'", BLACK);
    let got = match &rect[..] {
        [n] => match &n.op {
            Kind::Fill(path, ..) => pts(path).into_iter().take(4).map(|p| n.m.map(p)).collect(),
            _ => vec![],
        },
        _ => vec![],
    };
    t.ok(
        10137,
        got.len() == 4
            && got
                .iter()
                .zip([(100., 0.), (100., 100.), (0., 100.), (0., 0.)])
                .all(|(p, (x, y))| hit(&[*p], x, y, 1e-4)),
    );
    for (id, attr, horizontal) in [(10138, "flipH='1'", true), (10139, "flipV='1'", false)] {
        let v = draw_shape("rtTriangle", 120., 60., attr, BLACK);
        t.ok(id,matches!(&v[..],[n] if matches!(&n.op,Kind::Fill(path,..) if !path.0.is_empty()&&pts(path).iter().all(|p|{
            let (x,y)=if horizontal{(120.-p.x,p.y)}else{(p.x,60.-p.y)};
            hit(&[n.m.map(*p)],x,y,1e-4)
        }))));
    }
}
fn hostile(t: &mut Checks) {
    let gs = [
        "*/ 1 1 0",
        "+/ 1 1 0",
        "sqrt -100",
        "tan 1000000 5400000",
        "mod 1e308 1e308 1e308",
        "*/ g6 g6 g6",
        "unknownOp a b c",
    ]
    .iter()
    .enumerate()
    .map(|(i, formula)| format!("<a:gd name='g{}' fmla='{formula}'/>", i + 1))
    .collect::<String>();
    let p = custom(
        &format!("<a:gdLst>{gs}</a:gdLst>"),
        "<a:path><a:moveTo><a:pt x='g1' y='g2'/></a:moveTo><a:lnTo><a:pt x='g3' y='g4'/></a:lnTo><a:arcTo wR='g5' hR='g6' stAng='g1' swAng='g2'/><a:close/></a:path>",
    );
    let layers = evaluate(&p, 100., 100.);
    t.ok(10160, !layers.is_empty() && finite_layers(&layers));
}
fn raster(t: &mut Checks) {
    let styling = "<a:solidFill><a:srgbClr val='3373cc'/></a:solidFill><a:ln w='19050' cap='rnd'><a:solidFill><a:srgbClr val='1a1a26'/></a:solidFill><a:round/></a:ln>";
    let mut missing = vec![];
    for name in all() {
        let nodes = draw_shape(name, 48., 36., "", styling);
        let scene = Scene::new(48., 36., nodes);
        let out = render(&scene, 48, 36, Matrix::ID, [255; 4], &|| false).unwrap();
        if !out
            .image
            .pixels
            .iter()
            .any(|p| p[..3].iter().any(|&c| c < 250))
        {
            missing.push(name)
        }
    }
    t.eq(10164, missing, Vec::<&str>::new());
}

fn closed(l: &Layer) -> usize {
    l.path.0.iter().filter(|v| matches!(v, Verb::Close)).count()
}
fn shaded(p: &[Layer]) -> bool {
    matches!(p,[a,b,c] if a.fill==Some(0.)&&!a.stroke&&b.fill==Some(-0.2)&&!b.stroke&&c.fill.is_none()&&c.stroke)
}
fn cubic(l: &Layer) -> bool {
    l.path.0.iter().any(|v| matches!(v, Verb::Cubic(..)))
}
fn adjusted(name: &str, values: &[i32]) -> Vec<Point> {
    let input = ["adj1", "adj2", "adj3"]
        .into_iter()
        .zip(values.iter().copied())
        .collect::<Vec<_>>();
    points(&preset(name, &input, 100., 100.))
}
// The vector layer represents quadratic segments as cubics. A converted
// quadratic has the same control point when recovered from either end.
fn quadratic(layers: &[Layer]) -> bool {
    layers.iter().any(|l| {
        let mut at = Point::default();
        let mut home = at;
        for v in &l.path.0 {
            match *v {
                Verb::Move(p) => {
                    at = p;
                    home = p
                }
                Verb::Line(p) => at = p,
                Verb::Close => at = home,
                Verb::Cubic(a, b, c) => {
                    let left = at + (a - at) * 1.5;
                    let right = c + (b - c) * 1.5;
                    if (left - right).length() < 1e-4 {
                        return true;
                    }
                    at = c;
                }
            }
        }
        false
    })
}
fn audit(t: &mut Checks) {
    let wedge = regular("pieWedge");
    let p = samples(&wedge[0].path);
    t.ok(
        10165,
        wedge.len() == 1
            && matches!(wedge[0].path.0.first(),Some(Verb::Move(q)) if hit(&[*q],0.,100.,1e-3))
            && hit(&p, 100., 0., 0.5)
            && hit(&p, 100., 100., 1e-3)
            && !hit(&p, 0., 0., 5.),
    );
    t.eq(10166,["leftBracket","rightBracket","bracketPair","leftBrace","rightBrace","bracePair"].map(|name|matches!(&regular(name)[..],[a,b] if a.fill==Some(0.)&&!a.stroke&&b.fill.is_none()&&b.stroke)),[true;6]);
    let c = regular("curvedConnector2");
    let control = [(0., 0.), (50., 0.), (100., 50.), (100., 100.)];
    t.ok(
        10167,
        c.len() == 1
            && matches!(&c[0].path.0[..], [Verb::Move(_), Verb::Cubic(..)])
            && points(&c)
                .iter()
                .zip(control)
                .all(|(p, (x, y))| hit(&[*p], x, y, 0.001))
            && [3, 4, 5]
                .into_iter()
                .all(|n| regular(&format!("curvedConnector{n}")).iter().all(cubic)),
    );
    let boxes=["star5","star6","star7","star10","heptagon","decagon","dodecagon"].map(|name|{
        matches!(&regular(name)[..],[a] if control_bounds(&a.path).is_some_and(|r|r.x.abs()<=0.1&&r.y.abs()<=0.1&&(r.right()-100.).abs()<=0.1&&(r.bottom()-100.).abs()<=0.1))
    });
    t.eq(10168, boxes, [true; 7]);
    t.eq(10169,["mathPlus","mathMinus","mathEqual"].map(|name|matches!(&regular(name)[..],[a] if control_bounds(&a.path).is_some_and(|r|(r.x-13.255).abs()<0.05&&(r.right()-86.745).abs()<0.05))),[true;3]);
    t.ok(
        10170,
        matches!(&regular("noSmoking")[..],[a] if closed(a)==3),
    );
    let sun = regular("sun");
    let max = preset("sun", &[("adj", 46875)], 100., 100.);
    t.ok(
        10171,
        sun.len() == 1
            && max.len() == 1
            && closed(&sun[0]) == 9
            && hit(&points(&sun), 25., 50., 0.01)
            && hit(&points(&max), 46.875, 50., 0.01),
    );
    t.ok(
        10172,
        [
            "curvedRightArrow",
            "curvedLeftArrow",
            "curvedUpArrow",
            "curvedDownArrow",
        ]
        .into_iter()
        .all(|n| {
            let v = regular(n);
            shaded(&v) && cubic(&v[0])
        }) && hit(&points(&regular("curvedRightArrow")), 100., 75., 0.01),
    );
    let b = points(&regular("bentUpArrow"));
    t.ok(
        10173,
        hit(&points(&regular("bentArrow")), 100., 25., 0.01)
            && hit(&b, 75., 0., 0.01)
            && hit(&b, 50., 25., 0.01)
            && hit(&points(&regular("uturnArrow")), 75., 75., 0.01),
    );
    let quad = adjusted("quadArrow", &[15000, 30000, 30000]);
    let half = adjusted("halfFrame", &[20000, 45000]);
    let notch = adjusted("notchedRightArrow", &[30000, 35000]);
    t.ok(
        10174,
        hit(&quad, 20., 20., 0.01)
            && hit(&half, 80., 20., 0.01)
            && hit(&half, 45., 55., 0.01)
            && hit(&notch, 10.5, 50., 0.01),
    );
    let moon = regular("moon");
    let pts = samples(&moon[0].path);
    let checks = [
        (100., 0., 0.2),
        (100., 100., 0.2),
        (0., 50., 0.2),
        (50., 50., 0.5),
        (63.20, 22.05, 0.5),
        (63.20, 77.95, 0.5),
    ];
    t.eq(
        10175,
        (moon.len(), checks.map(|(x, y, e)| hit(&pts, x, y, e))),
        (1, [true; 6]),
    );
    t.ok(
        10176,
        matches!(&regular("cloud")[..],[_,p] if p.fill.is_none()&&p.stroke)
            && regular("cloudCallout").len() == 5,
    );
    let heart = points(&regular("heart"));
    t.ok(
        10177,
        hit(&heart, 50., 25., 0.01)
            && hit(&heart, 50., 100., 0.01)
            && hit(&points(&regular("lightningBolt")), 8472. / 216., 0., 0.01)
            && hit(
                &points(&regular("flowChartDocument")),
                100.,
                17322. / 216.,
                0.01,
            )
            && regular("flowChartMultidocument").len() == 2,
    );
    let wave = adjusted("wave", &[18000, 10000]);
    let double = adjusted("doubleWave", &[10000, 10000]);
    t.ok(
        10178,
        hit(&wave, 80., 18., 0.01)
            && hit(&wave, 20., 82., 0.01)
            && hit(&double, 80., 10., 0.01)
            && hit(&double, 20., 90., 0.01),
    );
    t.ok(
        10179,
        shaded(&regular("ribbon")) && shaded(&regular("ribbon2")),
    );
    let wedge = adjusted("wedgeRectCallout", &[20000, 70000]);
    let rounded = adjusted("wedgeRoundRectCallout", &[20000, 70000, 30000]);
    t.ok(
        10180,
        hit(&wedge, 700. / 12., 100., 0.01)
            && hit(&wedge, 1000. / 12., 100., 0.01)
            && hit(&wedge, 70., 120., 0.01)
            && hit(&rounded, 70., 120., 0.01)
            && quadratic(&preset("teardrop", &[("adj", 40000)], 100., 100.)),
    );
    let p = custom(
        "",
        "<a:path w='100' h='100' fill='none'><a:moveTo><a:pt x='100' y='50'/></a:moveTo><a:arcTo wR='50' hR='50' stAng='21599999' swAng='5400000'/></a:path>",
    );
    let ls = evaluate(&p, 100., 100.);
    let arc = samples(&ls[0].path);
    t.ok(
        10181,
        ls.len() == 1
            && finite_layers(&ls)
            && hit(&arc, 100., 50., 0.2)
            && hit(&arc, 50., 100., 0.2)
            && arc.iter().all(|p| p.x >= 49. && p.y >= 49.),
    );
}
