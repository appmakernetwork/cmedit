//! SvgSpec assertions on the display list, independent of raster output.
#[path = "svg_filters.rs"]
mod filters;
#[path = "svg_structure.rs"]
mod structure;
#[path = "svg_text.rs"]
mod text;
use super::{BLACK, Tree, length, parse, sniff};
use crate::{
    formats::xml::{self, Event},
    original::Checks,
    vector::{Brush, Group, Kind, Matrix, Node, Path, Pixel, Rect, Scene},
};
const RED: Pixel = [255, 0, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];
const GREEN: Pixel = [0, 128, 0, 255];
const NS: &str = "http://www.w3.org/2000/svg";
fn wrap(inner: &str) -> String {
    format!(
        "<svg xmlns='{NS}' xmlns:xlink='http://www.w3.org/1999/xlink' width='100' height='100'>{inner}</svg>"
    )
}
fn picture(s: &str) -> Scene {
    parse(wrap(s).as_bytes()).unwrap()
}
#[derive(Clone, Copy)]
struct Item<'a> {
    node: &'a Node,
    m: Matrix,
    alpha: f32,
}
impl<'a> Item<'a> {
    fn path(self) -> &'a Path {
        match &self.node.op {
            Kind::Fill(p, ..) | Kind::Stroke(p, ..) => p,
            _ => panic!("not a path"),
        }
    }
    fn brush(self) -> &'a Brush {
        match &self.node.op {
            Kind::Fill(_, b, _) | Kind::Stroke(_, b, _) => b,
            _ => panic!("not painted"),
        }
    }
    fn solid(self) -> Option<Pixel> {
        if let Brush::Solid(mut c) = *self.brush() {
            c[3] = (c[3] as f32 * self.alpha).round() as u8;
            Some(c)
        } else {
            None
        }
    }
}
fn items(nodes: &[Node]) -> Vec<Item<'_>> {
    fn visit<'a>(nodes: &'a [Node], parent: Matrix, opacity: f32, out: &mut Vec<Item<'a>>) {
        for node in nodes {
            let m = parent * node.m;
            let alpha = opacity * node.opacity;
            out.push(Item { m, alpha, node });
            if let Kind::Group(g) = &node.op {
                visit(&g.children, m, alpha, out);
            }
        }
    }
    let mut out = vec![];
    visit(nodes, Matrix::ID, 1., &mut out);
    out
}
fn fills(scene: &Scene) -> Vec<Item<'_>> {
    items(&scene.nodes)
        .into_iter()
        .filter(|i| matches!(i.node.op, Kind::Fill(..)))
        .collect()
}
fn strokes(scene: &Scene) -> Vec<Item<'_>> {
    items(&scene.nodes)
        .into_iter()
        .filter(|i| matches!(i.node.op, Kind::Stroke(..)))
        .collect()
}
fn groups(scene: &Scene) -> Vec<&Group> {
    items(&scene.nodes)
        .into_iter()
        .filter_map(|i| match &i.node.op {
            Kind::Group(g) => Some(g),
            _ => None,
        })
        .collect()
}
fn colors(src: &str) -> Vec<Pixel> {
    fills(&picture(src))
        .into_iter()
        .filter_map(Item::solid)
        .collect()
}
fn cascade(t: &mut Checks) {
    let sheet = "<style>rect { fill: blue } .c { fill: green } #i { fill: red } g > rect.k { fill: yellow }</style>";
    let styled = |body: &str| colors(&format!("{sheet}{body}"));
    t.eq(4611,styled("<rect width='1' height='1'/><rect class='c' width='1' height='1'/><rect id='i' class='c' width='1' height='1'/>"),[BLUE,GREEN,RED]);
    t.eq(
        4612,
        styled("<rect fill='red' width='1' height='1'/>"),
        [BLUE],
    );
    t.eq(
        4613,
        styled("<rect id='i' style='fill:blue' width='1' height='1'/>"),
        [BLUE],
    );
    t.eq(4614,colors("<style>rect { fill: green !important }</style><rect style='fill:red' width='1' height='1'/>"),[GREEN]);
    t.eq(4615,styled("<g><rect class='k' width='1' height='1'/></g><g><a><rect class='k' width='1' height='1'/></a></g>"),[[255,255,0,255],BLUE]);
    t.eq(4616,colors("<style>.a { fill: red } .b { fill: blue }</style><rect class='b a' width='1' height='1'/>"),[BLUE]);
    t.eq(
        4617,
        colors("<rect fill='blue' style='fill: notacolour' width='1' height='1'/>"),
        [BLUE],
    );
    t.eq(
        4618,
        colors("<g fill='green'><g><rect width='1' height='1'/></g></g>"),
        [GREEN],
    );
    t.eq(
        4619,
        colors("<g opacity='0.5'><rect opacity='inherit' fill='red' width='1' height='1'/></g>"),
        [[255, 0, 0, 64]],
    );
    t.eq(4620,colors("<style>rect:first-child { fill: red } [data-x=\"1\"] { fill: blue }</style><g><rect width='1' height='1'/><rect data-x='1' width='1' height='1'/></g>"),[RED,BLUE]);
    t.eq(
        4621,
        colors("<style>rect:hover { fill: red }</style><rect width='1' height='1'/>"),
        [BLACK],
    );
    t.eq(4622,colors("<style><![CDATA[ rect > x, rect { fill: green } ]]></style><rect width='1' height='1'/>"),[GREEN]);
    t.eq(
        4623,
        colors("<g fill='currentColor' color='red'><rect color='blue' width='1' height='1'/></g>"),
        [BLUE],
    );
    t.eq(4624,fills(&picture("<style>path { marker: url(#m) }</style><marker id='m'><rect width='1' height='1' fill='red'/></marker><path d='M0 0 L10 0 L20 0' stroke='none' fill='none'/>")).len(),3);
}
pub(crate) fn run(t: &mut Checks) {
    structure::run(t);
    text::run(t);
    filters::run(t);
    cascade(t);
    viewports(t);
    xml_tests(t);
    paint(t);
}

fn viewports(t: &mut Checks) {
    let square = wrap("");
    let root = |attrs: &str| format!("<svg xmlns='{NS}'{attrs}/>");
    let bounds = |s: &str| parse(s.as_bytes()).map(|sc| sc.view_box());
    t.eq(4625, bounds(&square), Ok(Rect::new(0., 0., 100., 100.)));
    for (i, (attrs, w, h)) in [
        (" width='1in' height='72pt'", 96., 96.),
        (" viewBox='0 0 48 24'", 48., 24.),
        (" width='96' viewBox='0 0 48 24'", 96., 48.),
        ("", 100., 100.),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(4626 + i, bounds(&root(attrs)), Ok(Rect::new(0., 0., w, h)));
    }
    t.ok(4630, bounds(&root(" width='0' height='10'")).is_err());
    t.ok(4631, bounds("<html><body/></html>").is_err());
    // Observe declared lengths before the viewport fallback in dimensions().
    let intrinsic = |s: &str| {
        let tree = Tree::read(s, &|| false).ok()?;
        let el = tree.get(0);
        length(el.get("width"), 100., 16.).zip(length(el.get("height"), 100., 16.))
    };
    t.eq(
        4632,
        [
            intrinsic(&root(" width='48' height='32'")),
            intrinsic(&root("")),
        ],
        [Some((48., 32.)), None],
    );
    t.eq(
        4633,
        ["<?xml version='1.0'?><!-- c --><svg/>", "<html/>"].map(sniff),
        [true, false],
    );
    let first = |attrs: &str| {
        let sc = parse(
            format!("<svg xmlns='{NS}' {attrs}><rect width='1' height='1'/></svg>").as_bytes(),
        )
        .ok()?;
        fills(&sc).first().map(|i| i.m)
    };
    for (i, (par, w, h, x, y)) in [
        ("xMidYMid meet", 5., 5., 25., 0.),
        ("xMinYMin", 5., 5., 0., 0.),
        ("xMaxYMax", 5., 5., 50., 0.),
        ("xMidYMid slice", 10., 10., 0., -25.),
        ("xMinYMax slice", 10., 10., 0., -50.),
        ("none", 10., 5., 0., 0.),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(
            4634 + i,
            first(&format!(
                "width='100' height='50' viewBox='0 0 10 10' preserveAspectRatio='{par}'"
            )),
            Some(Matrix(w, 0., 0., h, x, y)),
        );
    }
    t.eq(
        4640,
        first("width='10' height='10' viewBox='5 5 10 10'"),
        Some(Matrix::translate(-5., -5.)),
    );
    let rect = |s: &str| fills(&parse(s.as_bytes()).ok()?).first()?.path().bounds();
    t.eq(4641,rect("<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'><rect x='10%' y='10%' width='50%' height='50%'/></svg>"),Some(Rect::new(20.,10.,100.,50.)));
    t.eq(4642,rect("<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100' viewBox='0 0 20 10'><rect width='50%' height='50%'/></svg>"),Some(Rect::new(0.,0.,10.,5.)));
    let mm = rect(&wrap(
        "<rect x='25.4mm' y='2.54cm' width='1pc' height='12pt'/>",
    ));
    t.eq(
        4643,
        mm.map(|r| [r.x, r.y, r.right(), r.bottom()].map(|x| x.round() as i32)),
        Some([96, 96, 112, 112]),
    );
    t.eq(
        4644,
        rect(&wrap(
            "<g font-size='10'><rect width='2em' height='2ex' font-size='20'/></g>",
        )),
        Some(Rect::new(0., 0., 40., 20.)),
    );
    let vb = |inner: &str| format!("<svg xmlns='{NS}' width='300' height='400'>{inner}</svg>");
    let diag = (125000f64).sqrt();
    let radius = rect(&vb("<circle r='10%'/>")).map(|r| f64::from(r.w) / 2.);
    let expected = 0.1 * diag;
    t.eq(
        4645,
        radius.map(|r| {
            if (r - expected).abs() < 1e-6 {
                expected
            } else {
                r
            }
        }),
        Some(expected),
    );
    let sc = parse(vb("<line x2='10' stroke='red' stroke-width='1%'/>").as_bytes()).unwrap();
    t.ok(4646,matches!(strokes(&sc).as_slice(),[i] if matches!(&i.node.op,Kind::Stroke(_,_,pen) if (f64::from(pen.width)-0.01*diag).abs()<1e-6)));
}
pub(crate) fn gzip(data: &[u8], name: bool) -> Vec<u8> {
    let mut out = vec![31, 139, 8, if name { 8 } else { 0 }, 0, 0, 0, 0, 0, 3];
    if name {
        out.extend(b"icon.svg\0");
    }
    let n = u16::try_from(data.len()).unwrap();
    out.push(1);
    out.extend(n.to_le_bytes());
    out.extend((!n).to_le_bytes());
    out.extend(data);
    out.extend([0; 8]);
    out
}
fn xml_tests(t: &mut Checks) {
    let illustrator = "<!DOCTYPE svg [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]><svg xmlns='&ns_svg;' width='10' height='10'><rect width='1' height='1'/></svg>";
    t.ok(
        4647,
        parse(illustrator.as_bytes()).is_ok_and(|sc| !fills(&sc).is_empty()),
    );
    // Illustrator literals are local to the SVG reader. Run the same
    // nonrecursive expander and limits as Tree::read, including the
    // document-wide counter shared by text and attribute values.
    use super::dom::Literals;
    let input = "<!DOCTYPE a [<!ENTITY x \"why\">]><a b='&x;'>&x;!</a>";
    let mut literals = Literals::new(input);
    let events = xml::qualified(input).collect::<Vec<_>>();
    t.ok(4648,matches!(events.as_slice(),[Event::Start(a),Event::Text(s),Event::End("a")] if a.name=="a" && a.attr("b").map(|v|literals.expand(v)).as_deref()==Some("why") && literals.expand(s.clone())=="why!"));
    let text_size = |s: &str| {
        let mut literals = Literals::new(s);
        xml::qualified(s)
            .filter_map(|e| {
                if let Event::Text(v) = e {
                    Some(literals.expand(v).chars().count())
                } else {
                    None
                }
            })
            .sum::<usize>()
    };
    let big = format!(
        "<!DOCTYPE a [<!ENTITY x \"{}\">]><a>{}</a>",
        "x".repeat(1000),
        "&x;".repeat(5000)
    );
    t.ok(4649, text_size(&big) <= 1024 * 1024 + 1000);
    let refs = "&e;".repeat(17);
    let many = |node: &str| {
        format!(
            "<!DOCTYPE a [<!ENTITY e \"{}\">]><a>{}</a>",
            "x".repeat(64 * 1024),
            node.repeat(300)
        )
    };
    let attrs = many(&format!("<g id=\"{refs}\"/>"));
    let values = |input: &str, n| {
        let mut literals = Literals::new(input);
        xml::qualified(input)
            .take(n)
            .filter_map(|e| {
                if let Event::Start(a) = e {
                    Some(
                        a.attributes()
                            .map(|(_, s)| literals.expand(s))
                            .collect::<Vec<_>>(),
                    )
                } else {
                    None
                }
            })
            .flatten()
            .collect::<Vec<_>>()
    };
    let head = values(&attrs, 20);
    t.ok(
        4650,
        !head.is_empty() && head.iter().all(|v| v.len() <= 17 * 3 + 64 * 1024),
    );
    let all = values(&attrs, usize::MAX);
    t.ok(
        4651,
        all.iter().map(String::len).sum::<usize>() <= 8 * 1024 * 1024 + 300 * 17 * 3,
    );
    t.ok(4652, all.last().is_some_and(|v| v.contains("&e;")));
    t.ok(
        4653,
        text_size(&many(&format!("<b>{refs}</b>"))) <= 8 * 1024 * 1024 + 300 * 17 * 3,
    );
    let data = "l1 1 ".repeat(30000);
    t.eq(
        4654,
        values(&format!("<p d='{data}'/>"), usize::MAX)
            .iter()
            .map(String::len)
            .collect::<Vec<_>>(),
        [data.len()],
    );
    let names = xml::qualified("<a:b xlink:href='x'/>").collect::<Vec<_>>();
    t.ok(4655,matches!(names.as_slice(),[Event::Start(a),Event::End("a:b")] if a.qualified=="a:b" && a.attributes().eq([("xlink:href","x".into())])));
    let foreign = picture(
        "<circle xmlns:sodipodi='http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd' sodipodi:cx='50' cx='10' r='1'/>",
    );
    t.eq(
        4656,
        fills(&foreign)
            .first()
            .and_then(|i| i.path().bounds())
            .map(|r| r.x + r.w / 2.),
        Some(10.),
    );
    t.eq(
        4657,
        fills(&picture(
            "<x:rect xmlns:x='urn:other' width='5' height='5'/><rect width='1' height='1'/>",
        ))
        .len(),
        1,
    );
    t.eq(4658,colors("<defs><rect id='a' width='1' height='1' fill='red'/><rect id='b' width='1' height='1' fill='blue'/></defs><use xlink:href='#a' href='#b'/>"),[BLUE]);
    let src = wrap("<rect width='1' height='1'/>");
    let wide: Vec<u8> = src.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let count = |b: &[u8]| parse(b).map(|s| fills(&s).len());
    t.eq(4659, count(&[&[255, 254][..], &wide].concat()), Ok(1));
    t.eq(4660, count(&wide), Ok(1));
    t.eq(
        4661,
        count(&[&[239, 187, 191][..], src.as_bytes()].concat()),
        Ok(1),
    );
    t.eq(4662, count(&gzip(src.as_bytes(), false)), Ok(1));
    t.eq(4663, count(&gzip(src.as_bytes(), true)), Ok(1));
    t.ok(
        4664,
        parse(&gzip(wrap("").as_bytes(), false)[..12]).is_err(),
    );
}

use crate::vector::{
    Gradient,
    GradientKind::{Linear, Radial},
    Point, Spread,
};

fn matrix_close(a: Matrix, b: Matrix) -> bool {
    let values = |m: Matrix| [m.0, m.1, m.2, m.3, m.4, m.5];
    values(a)
        .into_iter()
        .zip(values(b))
        .all(|(x, y)| (x - y).abs() < 1e-6)
}
fn first_brush(src: &str) -> Option<Brush> {
    fills(&picture(src)).first().map(|i| i.brush().clone())
}
fn gradient(src: &str) -> Option<std::sync::Arc<Gradient>> {
    match first_brush(src)? {
        Brush::Gradient(g) => Some(g),
        _ => None,
    }
}
fn paint(t: &mut Checks) {
    t.ok(
        4665,
        first_brush("<rect fill='none' width='1' height='1'/>").is_none(),
    );
    t.eq(
        4666,
        colors("<rect fill='url(#nope) red' width='1' height='1'/>"),
        [RED],
    );
    t.ok(
        4667,
        first_brush("<rect fill='url(#nope)' width='1' height='1'/>").is_none(),
    );
    t.eq(
        4668,
        colors("<rect fill='red' fill-opacity='0.25' width='1' height='1'/>"),
        [[255, 0, 0, 64]],
    );
    let one = picture("<rect fill='red' opacity='0.5' width='1' height='1'/>");
    t.ok(
        4669,
        groups(&one).iter().all(|g| g.clip.is_some())
            && matches!(fills(&one).as_slice(),[i] if i.solid()==Some([255,0,0,128])),
    );
    let pair = picture("<rect fill='red' stroke='blue' opacity='0.5' width='1' height='1'/>");
    let opacity = items(&pair.nodes)
        .into_iter()
        .filter_map(|i| match &i.node.op {
            Kind::Group(g) if g.clip.is_none() => Some(i.node.opacity),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(4670, opacity, [0.5]);
    let lg = "<linearGradient id='g' x1='0' y1='0' x2='1' y2='0'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient>";
    let p = Point::new;
    let g = gradient(&format!(
        "{lg}<rect x='10' y='20' width='30' height='40' fill='url(#g)'/>"
    ));
    t.ok(
        4671,
        g.is_some_and(|g| {
            matrix_close(g.transform, Matrix(30., 0., 0., 40., 10., 20.))
                && matches!(g.kind,Linear(a,b) if a==p(0.,0.)&&b==p(1.,0.))
                && *g.stops == [(0., RED), (1., BLUE)]
                && g.spread == Spread::Pad
        }),
    );
    let g = gradient(
        "<linearGradient id='g' gradientUnits='userSpaceOnUse' x1='10%' x2='50' gradientTransform='rotate(90)' spreadMethod='reflect'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient><rect width='10' height='10' fill='url(#g)'/>",
    );
    t.ok(
        4672,
        g.is_some_and(|g| {
            matrix_close(g.transform, Matrix(0., 1., -1., 0., 0., 0.))
                && matches!(g.kind,Linear(a,b) if a==p(10.,0.)&&b==p(50.,0.))
                && g.spread == Spread::Reflect
        }),
    );
    let g = gradient(&format!(
        "{lg}<linearGradient id='h' href='#g' spreadMethod='repeat' x2='0.5'/><rect width='10' height='10' fill='url(#h)'/>"
    ));
    t.ok(
        4673,
        g.is_some_and(|g| {
            matches!(g.kind,Linear(_,b) if b==p(0.5,0.))
                && g.stops.len() == 2
                && g.spread == Spread::Repeat
        }),
    );
    t.ok(4674,first_brush("<linearGradient id='g' href='#g'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue'/></linearGradient><rect width='1' height='1' fill='url(#g)'/>").is_some());
    let g = gradient(
        "<linearGradient id='g'><stop offset='50%' stop-color='red'/><stop offset='0.2' stop-color='blue'/><stop offset='2' stop-color='lime'/></linearGradient><rect width='1' height='1' fill='url(#g)'/>",
    );
    t.eq(
        4675,
        g.map(|g| g.stops.iter().map(|s| s.0).collect::<Vec<_>>()),
        Some(vec![0.5, 0.5, 1.]),
    );
    t.eq(4676,colors("<linearGradient id='g'><stop stop-color='blue'/></linearGradient><rect width='1' height='1' fill='url(#g)'/>"),[BLUE]);
    t.ok(
        4677,
        first_brush("<linearGradient id='g'/><rect width='1' height='1' fill='url(#g)'/>")
            .is_none(),
    );
    t.eq(
        4678,
        colors("<linearGradient id='g'/><rect width='1' height='1' fill='url(#g) red'/>"),
        [RED],
    );
    let horizontal = |fallback: &str| {
        strokes(&picture(&format!("{lg}<line x1='10' y1='10' x2='90' y2='10' stroke='url(#g){fallback}' stroke-width='6'/>"))).into_iter().map(Item::solid).collect::<Vec<_>>()
    };
    t.eq(4679, horizontal(" blue"), [Some(BLUE)]);
    t.ok(4680, horizontal("").is_empty());
    t.eq(4681,colors("<pattern id='p' width='0' height='1'><rect width='1' height='1'/></pattern><rect width='1' height='1' fill='url(#p) red'/>"),[RED]);
    let s = picture(
        "<linearGradient id='g'><stop offset='0' stop-color='red' stop-opacity='0.5'/><stop offset='1' stop-color='blue'/></linearGradient><rect width='1' height='1' fill='url(#g)' fill-opacity='0.5'/>",
    );
    let stops = fills(&s).first().and_then(|i| {
        if let Brush::Gradient(g) = i.brush() {
            Some(
                g.stops
                    .iter()
                    .map(|(_, c)| (c[3] as f32 * i.alpha).round() as u8)
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        }
    });
    t.eq(4682, stops, Some(vec![64, 128]));
    t.ok(4683,first_brush(&format!("{lg}<rect width='10' height='0.0' fill='url(#g)'/><path d='M0 0 L10 0' fill='url(#g)'/>")).is_none());
    let g = gradient(
        "<radialGradient id='r' cx='0.5' cy='0.5' r='0.5' fx='0.25' fr='0.1'><stop offset='0' stop-color='red'/><stop offset='1' stop-color='blue'/></radialGradient><rect width='10' height='10' fill='url(#r)'/>",
    );
    t.ok(4684,g.is_some_and(|g|matrix_close(g.transform,Matrix::scale(10.,10.)) && matches!(g.kind,Radial{focal,inner,center,radius} if focal==p(0.25,0.5) && (inner-0.1).abs()<1e-6 && center==p(0.5,0.5) && (radius-0.5).abs()<1e-6)));
    let g = gradient(
        "<linearGradient id='g' color='lime'><stop offset='0' stop-color='currentColor'/><stop offset='1' stop-color='blue'/></linearGradient><rect width='1' height='1' fill='url(#g)'/>",
    );
    t.eq(
        4685,
        g.and_then(|g| g.stops.first().map(|x| x.1)),
        Some([0, 255, 0, 255]),
    );
    // Object-bounding-box tiles keep the box transform on the brush and
    // the reciprocal on the contents. Compare the composed user-space cell.
    let pat = first_brush(
        "<pattern id='p' width='0.5' height='0.25'><rect width='2' height='2' fill='red'/></pattern><rect x='0' y='0' width='20' height='40' fill='url(#p)'/>",
    );
    t.ok(4686,matches!(pat,Some(Brush::Pattern{transform,tile,items}) if tile.map(transform)==Rect::new(0.,0.,10.,10.) && items.len()==1 && matrix_close(transform*items[0].m,Matrix::ID)));
    let pat = first_brush(
        "<pattern id='p' patternUnits='userSpaceOnUse' x='5' width='10' height='10' viewBox='0 0 1 1' patternTransform='scale(2)'><rect width='1' height='1' fill='red'/></pattern><rect width='20' height='40' fill='url(#p)'/>",
    );
    t.ok(4687,matches!(pat,Some(Brush::Pattern{transform,tile,items}) if transform==Matrix::scale(2.,2.)&&tile==Rect::new(5.,0.,10.,10.)&&items.len()==1&&matrix_close(items[0].m,Matrix(10.,0.,0.,10.,5.,0.))));
    let nested = wrap(
        "<pattern id='p' width='1' height='1'><rect width='1' height='1' fill='url(#p)'/></pattern><rect width='10' height='10' fill='url(#p)'/>",
    );
    t.ok(
        4688,
        std::panic::catch_unwind(|| format!("{:?}", parse(nested.as_bytes()))).is_ok(),
    );
    let s = picture(
        "<pattern id='p' width='1' height='1'><rect width='1' height='1' fill='red'/></pattern><rect width='10' height='10' fill='url(#p)' fill-opacity='0.5'/>",
    );
    t.ok(
        4689,
        items(&s.nodes)
            .iter()
            .any(|i| matches!(i.node.op, Kind::Group(..)) && i.node.opacity == 0.5),
    );
}
