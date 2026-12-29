//! SvgSpec low-level number, grammar, geometry and colour tests.
use super::{
    color,
    path::{data, list, number, points, transform},
};
use crate::{
    original::Checks,
    vector::{
        Matrix, Point,
        Verb::{Close, Cubic, Line, Move},
    },
};

fn approx(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6
}
fn paths(t: &mut Checks) {
    let p = Point::new;
    let m = |x, y| Move(p(x, y));
    let l = |x, y| Line(p(x, y));
    let origin = m(0., 0.);
    t.eq(
        4556,
        data("M10 10h5v5H0z").0,
        [m(10., 10.), l(15., 10.), l(15., 15.), l(0., 15.), Close],
    );
    t.eq(4557, data("M0 0 1 1 2 2").0, [origin, l(1., 1.), l(2., 2.)]);
    t.eq(4558, data("m1 1 1 1").0, [m(1., 1.), l(2., 2.)]);
    t.eq(4559, data("M0 0C1 1 2 2 3 3 4 4 5 5 6 6").0.len(), 3);
    t.eq(
        4560,
        data("M0 0C0 10 10 10 10 0S20 -10 20 0").0,
        [
            origin,
            Cubic(p(0., 10.), p(10., 10.), p(10., 0.)),
            Cubic(p(10., -10.), p(20., -10.), p(20., 0.)),
        ],
    );
    t.eq(
        4561,
        data("M0 0S5 5 10 0").0,
        [origin, Cubic(p(0., 0.), p(5., 5.), p(10., 0.))],
    );
    // Quadratics become cubics in Rust. The two inner controls must
    // sit two thirds of the way from each endpoint to the original Q.
    let quad =
        |a: Point, b: Point, c: Point| Cubic(a + (b - a) * (2. / 3.), c + (b - c) * (2. / 3.), c);
    t.eq(
        4562,
        data("M0 0Q5 5 10 0T20 0").0,
        [
            origin,
            quad(p(0., 0.), p(5., 5.), p(10., 0.)),
            quad(p(10., 0.), p(15., -5.), p(20., 0.)),
        ],
    );
    t.eq(4563, data("M0 0 L10 10 L 5").0, [origin, l(10., 10.)]);
    t.ok(4564, data("L10 10").0.is_empty());
    let closed = data("M10 10 l5 0 z l1 1").0;
    t.eq(4565, closed.last(), Some(&l(11., 11.)));
    t.eq(
        4566,
        closed,
        [m(10., 10.), l(15., 10.), Close, m(10., 10.), l(11., 11.)],
    );
    let arcs = |s: &str| {
        data(s)
            .0
            .into_iter()
            .filter_map(|v| {
                if let Cubic(_, _, e) = v {
                    Some(e)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
    };
    t.eq(4567, arcs("M0 0a5 5 0 1010 0").last(), Some(&p(10., 0.)));
    t.ok(
        4568,
        arcs("M0 0a1 1 0 00.5.5")
            .last()
            .is_some_and(|q| approx(*q, p(0.5, 0.5))),
    );
    t.eq(
        4569,
        arcs("M3 4 A7 3 30 1 1 -2 9").last(),
        Some(&p(-2., 9.)),
    );
    let semi = arcs("M0 0 A1 1 0 0 1 10 0");
    t.ok(4570, semi.len() == 2 && approx(semi[0], p(5., -5.)));
    t.ok(
        4571,
        arcs("M0 0 A5 5 0 0 0 10 0")
            .first()
            .is_some_and(|q| approx(*q, p(5., 5.))),
    );
    t.eq(4572, data("M0 0 A0 5 0 0 1 10 0").0, [origin, l(10., 0.)]);
    t.eq(4573, data("M1 1 A5 5 0 0 1 1 1").0, [m(1., 1.)]);
    t.ok(4574, arcs("M0 0 A5 5 0 1 1 5 5").len() >= 3);
    let radius = 10.0f32.hypot(10. * 0.5523);
    t.ok(4575,matches!(data("M10 0 A10 10 0 0 1 0 10").0.as_slice(),[Move(_),Cubic(a,b,e)] if approx(*e,p(0.,10.)) && (a.length()-radius).abs()<0.01 && (b.length()-radius).abs()<0.01));
}
fn transforms(t: &mut Checks) {
    t.eq(
        4576,
        transform("translate(10) scale(2,3)"),
        Some(Matrix(2., 0., 0., 3., 10., 0.)),
    );
    t.eq(
        4577,
        transform("translate(2,3),translate(3 3)"),
        Some(Matrix::translate(5., 6.)),
    );
    let p = Point::new;
    t.ok(
        4578,
        transform("rotate(90 10 10)").is_some_and(|m| approx(m.map(p(20., 10.)), p(10., 20.))),
    );
    t.ok(
        4579,
        transform("skewX(45)").is_some_and(|m| approx(m.map(p(0., 1.)), p(1., 1.))),
    );
    t.eq(
        4580,
        transform("matrix(1 2 3 4 5 6)"),
        Some(Matrix(1., 2., 3., 4., 5., 6.)),
    );
    t.eq(
        4581,
        ["translate(1,2", "scale()", "frob(1)", "scale(1 x)"].map(transform),
        [None; 4],
    );
    t.eq(4582, transform("  "), Some(Matrix::ID));
}
fn colors(t: &mut Checks) {
    let red = [255, 0, 0, 255];
    let blue = [0, 0, 255, 255];
    let parse = |s| color(s, [21, 34, 55, 89]);
    for (i, (s, want)) in [
        ("#f00", red),
        ("#f008", [255, 0, 0, 136]),
        ("#0000FF", blue),
        ("#ff000080", [255, 0, 0, 128]),
        ("rgb(255, 0, 0)", red),
        ("rgb(100%, 0%, 0%)", red),
        ("rgb(255 0 0 / 50%)", [255, 0, 0, 128]),
        ("rgba(0,0,255,.5)", [0, 0, 255, 128]),
        ("rgba(0,0,255,25%)", [0, 0, 255, 64]),
        ("hsl(120, 100%, 50%)", [0, 255, 0, 255]),
        ("hsla(240 100% 50% / 0.25)", [0, 0, 255, 64]),
        ("hsl(0.5turn 100% 50%)", [0, 255, 255, 255]),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(4583 + i, parse(s), Some(want));
    }
    t.eq(
        4595,
        ["RED", "LightGoldenRodYellow"].map(parse),
        [Some(red), Some([250, 250, 210, 255])],
    );
    t.eq(
        4596,
        ["darkslategrey", "gray"].map(parse),
        [Some([47, 79, 79, 255]), Some([128, 128, 128, 255])],
    );
    t.eq(4597, parse("transparent"), Some([0; 4]));
    t.eq(4598, parse("rebeccapurple"), Some([102, 51, 153, 255]));
    t.eq(
        4599,
        [red, blue].map(|c| color("currentColor", c)),
        [Some(red), Some(blue)],
    );
    t.eq(4600, parse("#00f icc-color(foo, 0.1, 0.2)"), Some(blue));
    t.eq(
        4601,
        ["#ff", "foo", "rgb(1,2)", "#ggg", "rgb(1,2,3"].map(parse),
        [None; 5],
    );
    let mut all = include_str!("svg_colors.txt").split_ascii_whitespace();
    t.ok(
        4602,
        all.clone().count() == 147 && all.all(|s| parse(s).is_some()),
    );
}
pub(crate) fn run(t: &mut Checks) {
    t.eq(4549, list("1.5.5-3e2", 8), [1.5, 0.5, -300.]);
    t.eq(4550, list(" 1, -2 +3,.5e1 ", 8), [1., -2., 3., 5.]);
    let mut em = "3em";
    t.eq(4551, (number(&mut em), em), (Some(3.), "em"));
    t.eq(4552, list("1 2 x 3", 8), [1., 2.]);
    t.eq(4553, number(&mut "1e999"), None);
    t.eq(
        4554,
        ["0.1", "123.456"].map(|mut s| number(&mut s)),
        [Some(0.1), Some(123.456)],
    );
    t.eq(
        4555,
        points("0,0 10,0 10"),
        [Point::new(0., 0.), Point::new(10., 0.)],
    );
    super::css::original_svg_css::run(t);
    paths(t);
    transforms(t);
    colors(t);
}
