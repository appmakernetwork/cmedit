//! The square and narrow sfnt fixtures use FontSpec.ttFontWithT with
//! SvgSpec.squareFace's metrics, 500 x 700 outlines and AV kern pair.
//! The second cmap only covers 'a'. Rust stores paths in em units, y down.
use super::super::parse_with_fonts;
use super::*;
use crate::vector::{font::Face, original_raster::glyph_identity};
use std::{cell::Cell, sync::Arc};
pub(super) fn square() -> Arc<Face> {
    Arc::new(
        Face::parse(
            include_bytes!("../data/font/square.ttf").as_slice().into(),
            0,
        )
        .unwrap(),
    )
}
fn near(p: Point, q: Point) -> bool {
    (p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6
}
pub(super) fn run(t: &mut Checks) {
    let face = square();
    let narrow = Arc::new(
        Face::parse(
            include_bytes!("../data/font/narrow.ttf").as_slice().into(),
            0,
        )
        .unwrap(),
    );
    let parse = |s: &str| {
        parse_with_fonts(&wrap(s), &|_| None, &|_, _, _| Some(face.clone()), &|| {
            false
        })
        .unwrap()
    };
    let p = Point::new;
    let origins = |s: &str| {
        fills(&parse(s))
            .iter()
            .map(|i| i.m.map(p(0., 0.)))
            .collect::<Vec<_>>()
    };
    t.eq(
        4736,
        origins("<text x='10' y='20' font-size='20'>ab</text>"),
        [p(10., 20.), p(20., 20.)],
    );
    let up = parse("<text x='0' y='20' font-size='10'>a</text>");
    t.ok(4737,matches!(fills(&up).as_slice(),[i] if i.path().bounds().is_some_and(|b|near(i.m.map(p(b.x,b.y)),p(0.,13.)))));
    t.eq(
        4738,
        ["middle", "end"].map(|a| {
            origins(&format!(
                "<text x='100' font-size='20' text-anchor='{a}'>ab</text>"
            ))
        }),
        [vec![p(90., 0.), p(100., 0.)], vec![p(80., 0.), p(90., 0.)]],
    );
    t.eq(
        4739,
        origins("<text x='0 50' y='10' dx='1 2 3' dy='0 0 5' font-size='10'>abc</text>"),
        [p(1., 10.), p(52., 10.), p(60., 15.)],
    );
    t.eq(
        4740,
        origins(
            "<text x='0' font-size='10' text-anchor='middle'>ab<tspan x='100'>cd</tspan></text>",
        ),
        [p(-5., 0.), p(0., 0.), p(95., 0.), p(100., 0.)],
    );
    t.eq(
        4741,
        origins("<text font-size='10'>\n   a  \n <tspan> b </tspan>   </text>"),
        [p(0., 0.), p(10., 0.)],
    );
    t.eq(
        4742,
        origins("<text font-size='10' xml:space='preserve'> a  b</text>"),
        [p(5., 0.), p(20., 0.)],
    );
    t.eq(
        4743,
        origins("<text font-size='10' letter-spacing='2' word-spacing='10'>a b</text>"),
        [p(0., 0.), p(24., 0.)],
    );
    t.eq(
        4744,
        origins("<text font-size='10'>AV</text>"),
        [p(0., 0.), p(4., 0.)],
    );
    let rot = parse("<text font-size='10' rotate='90'>ab</text>");
    let rotated = fills(&rot);
    t.ok(
        4745,
        rotated.len() == 2
            && rotated
                .iter()
                .all(|i| near(p(i.m.0 / 1000., i.m.1 / 1000.), p(0., 0.01))),
    );
    let same = parse("<text>aa</text>");
    let keys = fills(&same)
        .into_iter()
        .filter_map(|i| glyph_identity(i.node))
        .collect::<Vec<_>>();
    t.ok(
        4746,
        matches!(keys.as_slice(),[(a,k),(b,l)] if Arc::ptr_eq(a,b) && k==l),
    );
    let span = parse("<text fill='red'>ab<tspan fill='blue'>c</tspan></text>");
    let color = fills(&span)
        .into_iter()
        .map(Item::solid)
        .collect::<Vec<_>>();
    let runs = color
        .chunk_by(|a, b| a == b)
        .map(|r| (r[0], r.len()))
        .collect::<Vec<_>>();
    t.eq(4747, runs, [(Some(RED), 2), (Some(BLUE), 1)]);
    let outlined = parse("<text stroke='red' fill='none'>ab</text>");
    t.eq(
        4748,
        strokes(&outlined)
            .iter()
            .map(|i| i.path().0.len())
            .collect::<Vec<_>>(),
        [10],
    );
    t.eq(
        4749,
        origins("<text y='100' font-size='10' dominant-baseline='central'>a</text>"),
        [p(0., 103.)],
    );
    // The default SvgSpec environment has an empty provider. Rust's
    // convenience parse() installs bundled faces, so supply that empty
    // environment explicitly here.
    let missing = parse_with_fonts(
        &wrap("<text>hello</text>"),
        &|_| None,
        &|_, _, _| None,
        &|| false,
    )
    .unwrap();
    t.eq(
        4750,
        (
            structure::leaves(&missing).len(),
            missing.warnings.iter().any(|w| w.contains("font")),
        ),
        (0, true),
    );
    let choose = |family: &str, _: bool, _: bool| match family {
        "B" => Some(face.clone()),
        "A" | "A, B" => Some(narrow.clone()),
        _ => None,
    };
    let fallback = parse_with_fonts(
        &wrap("<text font-family='A, B'>ab</text>"),
        &|_| None,
        &choose,
        &|| false,
    )
    .unwrap();
    let fonts = fills(&fallback)
        .into_iter()
        .filter_map(|i| glyph_identity(i.node))
        .map(|(f, _)| (Arc::ptr_eq(f, &narrow), Arc::ptr_eq(f, &face)))
        .collect::<Vec<_>>();
    t.eq(4751, fonts, [(true, false), (false, true)]);
    let seen = Cell::new(false);
    let request = |families: &str, bold: bool, italic: bool| {
        let names = families
            .split(',')
            .map(|s| s.trim().trim_matches(['\'', '"']))
            .collect::<Vec<_>>();
        if names == ["Foo Bar", "serif"] && bold && italic {
            seen.set(true);
            Some(face.clone())
        } else {
            None
        }
    };
    let style = parse_with_fonts(
        &wrap("<text style=\"font: italic bold 12px 'Foo Bar', serif\">a</text>"),
        &|_| None,
        &request,
        &|| false,
    )
    .unwrap();
    t.ok(
        4752,
        seen.get()
            && fills(&style)
                .iter()
                .any(|i| glyph_identity(i.node).is_some_and(|(f, _)| Arc::ptr_eq(f, &face))),
    );
    let on_path = parse(
        "<defs><path id='p' d='M50 0 L50 100'/></defs><text font-size='10'><textPath href='#p' startOffset='10'>ab</textPath></text>",
    );
    t.ok(4753,matches!(fills(&on_path).as_slice(),[a,b] if near(a.m.map(p(0.25,0.)),p(50.,12.5)) &&near(b.m.map(p(0.25,0.)),p(50.,17.5)) &&near(p(a.m.0/10.,a.m.1/10.),p(0.,1.))));
    let short = origins(
        "<defs><path id='p' d='M0 0 L12 0'/></defs><text font-size='10'><textPath href='#p'>abcd</textPath></text>",
    );
    let centered = origins(
        "<defs><path id='p' d='M0 0 L100 0'/></defs><text font-size='10' text-anchor='middle'><textPath href='#p' startOffset='50%'>ab</textPath></text>",
    );
    t.eq(
        4754,
        (short.len(), centered),
        (2, vec![p(45., 0.), p(50., 0.)]),
    );
    let clip = parse(
        "<clipPath id='c'><text font-size='10'>ab</text></clipPath><rect width='10' height='10' clip-path='url(#c)'/>",
    );
    t.eq(
        4755,
        structure::clip_shapes(&clip)
            .iter()
            .map(Vec::len)
            .collect::<Vec<_>>(),
        [2],
    );
}
