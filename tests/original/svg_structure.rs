//! SvgSpec structure, clipping, marker and resource cases.
use super::*;
use crate::vector::{Cap, Join, Pen, Rule, Verb, render};
use std::{sync::Arc, time::Instant};

pub(super) fn body(s: &Scene) -> &[Node] {
    match s.nodes.first().map(|n| &n.op) {
        Some(Kind::Group(g)) if g.clip.is_some() => &g.children,
        _ => &s.nodes,
    }
}
fn clips(s: &Scene) -> Vec<&[Node]> {
    items(body(s))
        .into_iter()
        .filter_map(|i| {
            if let Kind::Group(g) = &i.node.op {
                g.clip.as_deref()
            } else {
                None
            }
        })
        .collect()
}
fn single_transform(s: &Scene, expected: Matrix) -> bool {
    matches!(fills(s).as_slice(),[i] if matrix_close(i.m,expected))
}

fn instances(t: &mut Checks) {
    let rect = "<defs><rect id='r' width='2' height='2'/></defs>";
    t.ok(
        4690,
        single_transform(
            &picture(&format!("{rect}<use href='#r' x='10' y='20'/>")),
            Matrix::translate(10., 20.),
        ),
    );
    t.ok(
        4691,
        single_transform(
            &picture(&format!(
                "{rect}<use href='#r' x='10' transform='scale(2)'/>"
            )),
            Matrix(2., 0., 0., 2., 20., 0.),
        ),
    );
    t.eq(
        4692,
        colors(&format!("{rect}<use href='#r' fill='blue'/>")),
        [BLUE],
    );
    let symbol = picture(
        "<symbol id='s' viewBox='0 0 10 10'><rect width='10' height='10'/></symbol><use href='#s' width='50' height='50'/>",
    );
    t.ok(4693, single_transform(&symbol, Matrix::scale(5., 5.)));
    t.ok(4694, !clips(&symbol).is_empty());
    t.eq(
        4695,
        fills(&picture(
            "<symbol id='s'><rect width='10' height='10'/></symbol>",
        ))
        .len(),
        0,
    );
    t.eq(
        4696,
        fills(&picture(
            "<g id='a'><rect width='1' height='1'/><use href='#a'/></g>",
        ))
        .len(),
        1,
    );
    t.ok(
        4697,
        parse(wrap("<g id='a'><use href='#b'/></g><g id='b'><use href='#a'/></g>").as_bytes())
            .is_ok(),
    );
    let started = Instant::now();
    let bomb = (1..=12)
        .map(|k| {
            format!(
                "<g id='g{k}'>{}</g>",
                format!("<use href='#g{}'/>", k - 1).repeat(10)
            )
        })
        .collect::<String>();
    let data = wrap(&format!(
        "<defs><rect id='g0' width='1' height='1'/>{bomb}</defs><use href='#g12'/>"
    ));
    let result = parse(data.as_bytes());
    let timely = started.elapsed().as_secs() < 60;
    let warnings = result.map(|s| {
        if s.warnings.iter().any(|n| n.contains("too complex")) {
            vec!["too complex".to_owned()]
        } else {
            s.warnings
        }
    });
    t.eq(
        4698,
        (timely, warnings),
        (true, Ok(vec!["too complex".to_owned()])),
    );
    let fan = picture(&format!(
        "<defs><path id='p' d='M0 0 L1 0 L1 1 Z'/><g id='a'>{}</g><g id='b'>{}</g></defs>{}",
        "<use href='#p'/>".repeat(10),
        "<use href='#a' x='1'/>".repeat(10),
        "<use href='#b' y='1'/>".repeat(10)
    ));
    let leaves = fills(&fan);
    t.eq(4699, leaves.len(), 1000);
    let outer = match body(&fan) {
        [n] => match &n.op {
            Kind::Group(g) => &g.children[..],
            _ => &[],
        },
        other => other,
    };
    t.ok(4700,outer.len()>=2 && matches!((&outer[0].op,&outer[1].op),(Kind::Group(a),Kind::Group(b)) if Arc::ptr_eq(&a.children,&b.children)));
    t.ok(
        4701,
        leaves.len() >= 2 && std::ptr::eq(leaves[0].path(), leaves[1].path()),
    );
    let nested = picture(
        "<svg x='10' y='10' width='20' height='20' viewBox='0 0 2 2'><rect width='1' height='1'/></svg>",
    );
    t.ok(
        4702,
        single_transform(&nested, Matrix(10., 0., 0., 10., 10., 10.)) && clips(&nested).len() == 1,
    );
    t.eq(
        4703,
        clips(&picture(
            "<svg width='20' height='20' overflow='visible'><rect width='1' height='1'/></svg>",
        ))
        .len(),
        0,
    );
    t.eq(4704,colors("<switch><rect requiredExtensions='http://x' width='1' height='1' fill='red'/><rect systemLanguage='de' width='1' height='1' fill='red'/><rect systemLanguage='en-GB, fr' width='1' height='1' fill='blue'/><rect width='1' height='1' fill='red'/></switch>"),[BLUE]);
    t.eq(4705,colors("<g display='none'><rect width='1' height='1'/></g><g visibility='hidden'><rect width='1' height='1'/><rect visibility='visible' width='1' height='1' fill='blue'/></g>"),[BLUE]);
}
fn pen(i: Item<'_>) -> &Pen {
    if let Kind::Stroke(_, _, p) = &i.node.op {
        p
    } else {
        unreachable!()
    }
}
pub(super) fn leaves(s: &Scene) -> Vec<Item<'_>> {
    items(&s.nodes)
        .into_iter()
        .filter(|i| !matches!(i.node.op, Kind::Group(..)))
        .collect()
}
fn shapes(t: &mut Checks) {
    let round = picture("<rect width='10' height='4' rx='100'/>");
    t.ok(4706,matches!(fills(&round).as_slice(),[i] if i.path().bounds()==Some(Rect::new(0.,0.,10.,4.))&&i.path().0.len()>6));
    t.eq(4707,fills(&picture("<rect width='-1' height='1'/><circle r='0'/><ellipse rx='1' ry='-1'/><rect width='0' height='5'/>")).len(),0);
    let oval = picture("<ellipse rx='5' ry='auto'/>");
    t.ok(4708,matches!(fills(&oval).as_slice(),[i] if i.path().bounds()==Some(Rect::new(-5.,-5.,10.,10.))));
    let poly = picture(
        "<polygon points='0,0 10,0 10,10'/><polyline points='0,0 10,0 10,10' fill='none' stroke='red'/>",
    );
    t.ok(4709,matches!((fills(&poly).as_slice(),strokes(&poly).as_slice()),([a],[b]) if a.path().0.last()==Some(&Verb::Close) && b.path().0.last()!=Some(&Verb::Close)));
    let line = "<line x2='10' stroke='red' stroke-width='3' stroke-linecap='round' stroke-linejoin='bevel' stroke-dasharray='1,2,3' stroke-dashoffset='1'/>";
    let odd = picture(line);
    // Odd dash arrays repeat at stroke time in Rust. Verify the repeat
    // against the explicitly doubled sequence in device space too.
    let pixels = |s: &Scene| {
        render(s, 120, 24, Matrix::scale(10., 10.), [0; 4], &|| false)
            .unwrap()
            .image
            .pixels
    };
    let expected = picture(&line.replace("'1,2,3'", "'1,2,3,1,2,3'"));
    t.ok(4710,matches!(strokes(&odd).as_slice(),[i] if {
        let s=pen(*i);
        s.width==3. && s.cap==Cap::Round && s.join==Join::Bevel && s.offset==1.&&s.miter==4.&&matches!(&*s.dash,[1.,2.,3.]|[1.,2.,3.,1.,2.,3.]) && pixels(&odd)==pixels(&expected)
    }));
    let dashes = picture(
        "<line x2='10' stroke='red' stroke-dasharray='10% 5'/><line x2='10' stroke='red' stroke-dasharray='1 -1'/><line x2='10' stroke='red' stroke-width='0'/>",
    );
    t.eq(
        4711,
        strokes(&dashes)
            .into_iter()
            .map(|i| pen(i).dash.to_vec())
            .collect::<Vec<_>>(),
        [vec![10., 5.], vec![]],
    );
    let order =
        picture("<rect width='1' height='1' fill='red' stroke='blue' paint-order='stroke'/>");
    t.ok(4712,matches!(leaves(&order).as_slice(),[a,b] if matches!(a.node.op,Kind::Stroke(..))&&matches!(b.node.op,Kind::Fill(..))));
    let fixed = picture(
        "<g transform='scale(4)'><line x2='10' stroke='red' stroke-width='2' vector-effect='non-scaling-stroke'/></g>",
    );
    t.ok(4713,matches!(strokes(&fixed).as_slice(),[i] if pen(*i).fixed && pen(*i).width==2. && i.path().map(i.m).0.last()==Some(&Verb::Line(Point::new(40.,0.)))));
}
pub(super) fn run(t: &mut Checks) {
    instances(t);
    shapes(t);
    constraints(t);
    markers(t);
    images(t);
}

pub(super) fn clip_shapes<'a>(scene: &'a Scene) -> Vec<Vec<Item<'a>>> {
    fn collect<'a>(nodes: &'a [Node], all: &mut Vec<Vec<Item<'a>>>) {
        for item in items(nodes) {
            if let Kind::Group(g) = &item.node.op
                && let Some(clip) = &g.clip
            {
                all.push(
                    items(clip)
                        .into_iter()
                        .filter(|n| matches!(n.node.op, Kind::Fill(..)))
                        .collect(),
                );
                collect(clip, all);
            }
        }
    }
    let mut all = vec![];
    collect(body(scene), &mut all);
    all
}
fn constraints(t: &mut Checks) {
    let rect = "<rect width='10' height='10' clip-path='url(#c)'/>";
    let clip = |defs: &str| picture(&format!("{defs}{rect}"));
    let union = clip(
        "<clipPath id='c'><rect width='5' height='5' clip-rule='evenodd'/><circle r='2'/></clipPath>",
    );
    let rules = clip_shapes(&union)
        .into_iter()
        .map(|c| {
            c.iter()
                .filter_map(|i| match i.node.op {
                    Kind::Fill(_, _, r) => Some(r),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    t.eq(4714, rules, [vec![Rule::EvenOdd, Rule::Nonzero]]);
    let local = picture(
        "<clipPath id='c' clipPathUnits='objectBoundingBox'><rect width='0.5' height='1'/></clipPath><rect x='10' y='10' width='20' height='20' clip-path='url(#c)'/>",
    );
    let transform = |s: &Scene| match clip_shapes(s).as_slice() {
        [v] if v.len() == 1 => Some(v[0].m),
        _ => None,
    };
    t.eq(
        4715,
        transform(&local),
        Some(Matrix(20., 0., 0., 20., 10., 10.)),
    );
    let nested = clip(
        "<clipPath id='a'><rect width='5' height='5'/></clipPath><clipPath id='c' clip-path='url(#a)'><rect width='8' height='8'/></clipPath>",
    );
    t.eq(4716, clip_shapes(&nested).len(), 2);
    let child = clip(
        "<clipPath id='a'><rect width='5' height='5'/></clipPath><clipPath id='c'><rect width='8' height='8' clip-path='url(#a)'/></clipPath>",
    );
    t.ok(
        4717,
        groups(&child)
            .iter()
            .any(|g| matches!(g.mask, Some((_, false)))),
    );
    let used = clip(
        "<defs><rect id='r' width='3' height='3'/></defs><clipPath id='c'><use href='#r' x='2'/></clipPath>",
    );
    t.eq(4718, transform(&used), Some(Matrix::translate(2., 0.)));
    let empty = clip("<clipPath id='c'/>");
    t.eq(
        4719,
        clip_shapes(&empty).iter().map(Vec::len).collect::<Vec<_>>(),
        [0],
    );
    let missing = picture("<rect width='10' height='10' clip-path='url(#nope)'/>");
    t.eq(4720, (fills(&missing).len(), clips(&missing).len()), (1, 0));

    let mask = "<mask id='m'><rect width='10' height='10' fill='white'/></mask>";
    let s = picture(&format!(
        "{mask}<rect x='0' y='0' width='10' height='20' mask='url(#m)'/>"
    ));
    let regions = groups(&s)
        .into_iter()
        .filter_map(|g| g.mask.as_ref())
        .map(|(mask, luma)| {
            let clip = items(mask).into_iter().find_map(|i| match &i.node.op {
                Kind::Group(g) => g.clip.as_ref(),
                _ => None,
            });
            (
                *luma,
                clip.and_then(|v| if v.len() == 1 { v[0].bounds() } else { None }),
            )
        })
        .collect::<Vec<_>>();
    t.eq(4721, regions, [(true, Some(Rect::new(-1., -2., 12., 24.)))]);
    let a = picture(
        "<mask id='m' style='mask-type:alpha'><rect width='10' height='10'/></mask><rect width='10' height='20' mask='url(#m)'/>",
    );
    t.eq(
        4722,
        groups(&a)
            .into_iter()
            .filter_map(|g| g.mask.as_ref().map(|(_, lum)| *lum))
            .collect::<Vec<_>>(),
        [false],
    );
    let opacity = picture(&format!(
        "{mask}<rect width='10' height='20' mask='url(#m)' opacity='0.5'/>"
    ));
    t.eq(
        4723,
        items(body(&opacity))
            .iter()
            .filter(|i| matches!(&i.node.op,Kind::Group(g) if g.mask.is_some()))
            .map(|i| i.node.opacity)
            .collect::<Vec<_>>(),
        [0.5],
    );
}
fn markers(t: &mut Checks) {
    let mk = "<marker id='m' markerWidth='10' markerHeight='10' refX='1' refY='1' orient='auto' markerUnits='strokeWidth'><rect width='2' height='2' fill='red'/></marker>";
    let s = picture(&format!(
        "{mk}<polyline points='0,0 10,0 10,10 20,10' fill='none' stroke='black' stroke-width='2' marker-start='url(#m)' marker-mid='url(#m)' marker-end='url(#m)'/>"
    ));
    t.eq(4724, fills(&s).len(), 4);
    let p = Point::new;
    let near = |a: Point, b: Point| (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6;
    let x = |m: Matrix| p(m.0, m.1);
    let end = picture(&format!(
        "{mk}<line x1='5' y1='5' x2='5' y2='15' stroke='black' stroke-width='2' marker-end='url(#m)'/>"
    ));
    let end_marks = fills(&end);
    t.eq(
        4725,
        (
            end_marks.len(),
            end_marks
                .iter()
                .any(|i| near(i.m.map(p(1., 1.)), p(5., 15.)) && near(x(i.m), p(0., 2.))),
        ),
        (1, true),
    );
    let start = picture(
        "<marker id='m' orient='auto-start-reverse'><rect width='1' height='1'/></marker><line x2='10' stroke='black' marker-start='url(#m)'/>",
    );
    let start_marks = fills(&start);
    t.eq(
        4726,
        (
            start_marks.len(),
            start_marks.iter().any(|i| near(x(i.m), p(-1., 0.))),
        ),
        (1, true),
    );
    let corner = picture(
        "<marker id='m' orient='auto' markerUnits='userSpaceOnUse'><rect width='1' height='1'/></marker><polyline points='0,0 10,0 10,10' fill='none' stroke='black' marker-mid='url(#m)'/>",
    );
    let d = 0.5f32.sqrt();
    t.ok(
        4727,
        matches!(fills(&corner).as_slice(),[i] if near(x(i.m),p(d,d))),
    );
    let marker =
        "<marker id='m' markerUnits='userSpaceOnUse'><rect width='1' height='1'/></marker>";
    let arc = picture(&format!(
        "{marker}<path d='M0 0 A10 10 0 1 1 0 20' fill='none' marker-mid='url(#m)' marker-start='url(#m)' marker-end='url(#m)'/>"
    ));
    t.eq(4728, fills(&arc).len(), 2);
    let closed = picture(&format!(
        "{marker}<path d='M0 0 L10 0 L10 10 Z' fill='none' marker-mid='url(#m)'/>"
    ));
    t.eq(4729, fills(&closed).len(), 2);
}
fn bitmaps(s: &Scene) -> Vec<(Matrix, bool, f32)> {
    leaves(s)
        .into_iter()
        .filter_map(|i| match i.node.op {
            Kind::Image(_, smooth) => Some((i.m, smooth, i.node.opacity)),
            _ => None,
        })
        .collect()
}
fn images(t: &mut Checks) {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=";
    let png = |attrs: &str| {
        picture(&format!(
            "<image {attrs} href='data:image/png;base64,{PNG}'/>"
        ))
    };
    t.ok(4730,matches!(bitmaps(&png("x='10' y='0' width='40' height='20'")).as_slice(),[(m,_,_)] if matrix_close(*m,Matrix(40.,0.,0.,20.,10.,0.))));
    t.ok(4731,matches!(bitmaps(&png("style='image-rendering:pixelated'")).as_slice(),[(m,false,_)] if matrix_close(*m,Matrix::scale(2.,1.))));
    let nested = picture(
        r#"<image width='20' height='20' href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='10'%3E%3Crect width='5' height='5' fill='red'/%3E%3C/svg%3E"/>"#,
    );
    t.ok(4732,matches!(fills(&nested).as_slice(),[item] if matrix_close(item.m,Matrix::scale(2.,2.))&&item.solid()==Some(RED)));
    let external = wrap(
        "<image width='2' height='1' href='pic.png'/><image width='2' height='1' href='missing.png'/>",
    );
    let s = super::super::parse_with(
        &external,
        &|name| {
            if name == "pic.png" {
                crate::encoding::decode64(PNG)
            } else {
                None
            }
        },
        &|| false,
    )
    .unwrap();
    t.eq(
        4733,
        (
            bitmaps(&s).len(),
            s.warnings.iter().any(|n| n.contains("external")),
        ),
        (1, true),
    );
    t.eq(
        4734,
        bitmaps(&png("width='2' height='1' opacity='0.5'"))
            .into_iter()
            .map(|x| x.2)
            .collect::<Vec<_>>(),
        [0.5],
    );
    let foreign = picture(
        "<foreignObject width='10' height='10'><div xmlns='http://www.w3.org/1999/xhtml'>hi</div></foreignObject>",
    );
    t.ok(
        4735,
        foreign.warnings.iter().any(|n| n.contains("foreignObject")),
    );
}
