//! RasterSpec. Areas are measured in covered pixels, including all
//! fractional edge pixels. Do not impose an 8-bit alpha error on every
//! sample when the original predicate allows it only on the total.
#[path = "raster_fuzz.rs"]
mod fuzz;
use super::*;
use crate::original::Checks;
use std::f64::consts::PI;
const BLACK: Pixel = [0, 0, 0, 255];
const CLEAR: Pixel = [0; 4];
fn scene(w: usize, h: usize, items: Vec<Node>) -> Scene {
    Scene::new(w as f32, h as f32, items)
}
fn output(w: usize, h: usize, items: Vec<Node>) -> Output {
    render(&scene(w, h, items), w, h, Matrix::ID, CLEAR, &|| false).unwrap()
}
fn img(w: usize, h: usize, items: Vec<Node>) -> Image {
    output(w, h, items).image
}
fn single(w: usize, h: usize, item: Node) -> Image {
    img(w, h, vec![item])
}
fn px(image: &Image, x: usize, y: usize) -> Pixel {
    image.pixels[y * image.width + x]
}
fn a(image: &Image, x: usize, y: usize) -> u8 {
    px(image, x, y)[3]
}
fn ink(image: &Image) -> f64 {
    image.pixels.iter().map(|p| u64::from(p[3])).sum::<u64>() as f64 / 255.
}
fn near(e: f64, x: f64, y: f64) -> bool {
    (x - y).abs() <= e
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Path {
    Path::rect(Rect::new(x, y, w, h))
}
fn circle(x: f32, y: f32, r: f32) -> Path {
    Path::ellipse(Point::new(x, y), r, r)
}
fn poly(points: &[(f32, f32)], closed: bool) -> Path {
    Path::polygon(
        &points
            .iter()
            .map(|&(x, y)| Point::new(x, y))
            .collect::<Vec<_>>(),
        closed,
    )
}
fn line(x: f32, y: f32, u: f32, v: f32) -> Path {
    poly(&[(x, y), (u, v)], false)
}
fn star() -> Path {
    Path::polygon(
        &[0, 2, 4, 1, 3].map(|k| {
            let (s, c) = (k as f64 * 2. * PI / 5.).sin_cos();
            Point::new((32. + 28. * s) as f32, (33. - 28. * c) as f32)
        }),
        true,
    )
}
fn compound(mut p: Path, q: Path) -> Path {
    p.0.extend(q.0);
    p
}
fn fill(p: Path) -> Node {
    Node::fill(p, BLACK)
}
fn even(p: Path) -> Node {
    Node::new(Kind::Fill(p.into(), BLACK.into(), Rule::EvenOdd))
}
fn pen(width: f32) -> Pen {
    Pen {
        width,
        ..Default::default()
    }
}
fn stroke(p: Path, s: Pen) -> Node {
    Node::new(Kind::Stroke(p.into(), BLACK.into(), s.into()))
}
fn area(p: Path, s: Pen) -> f64 {
    ink(&single(64, 64, stroke(p, s)))
}
fn fills(t: &mut Checks) {
    let r = single(64, 64, fill(rect(10.25, 10.5, 20.5, 30.25)));
    t.ok(4136, near(0.3, ink(&r), 20.5 * 30.25));
    t.eq(
        4137,
        [
            (10, 20),
            (10, 10),
            (20, 20),
            (30, 20),
            (9, 20),
            (31, 20),
            (20, 40),
        ]
        .map(|(x, y)| a(&r, x, y)),
        [191, 96, 255, 191, 0, 0, 191],
    );
    let r = single(32, 32, fill(rect(4., 4., 8., 8.)));
    t.eq(
        4138,
        (ink(&r), a(&r, 4, 4), a(&r, 11, 11), a(&r, 12, 11)),
        (64., 255, 255, 0),
    );
    for (id, n, r, tol) in [(4139, 64, 20., 0.005), (4140, 16, 3., 0.01)] {
        let c = n as f32 / 2.;
        let v = ink(&single(n, n, fill(circle(c, c, r))));
        t.ok(id, (v / (PI * f64::from(r * r)) - 1.).abs() < tol);
    }
    t.eq(
        4141,
        ink(&single(20, 20, fill(rect(-100., -50., 300., 400.)))),
        400.,
    );
    let r = single(20, 20, fill(rect(-30., 2., 40., 10.)));
    t.eq(4142, (ink(&r), a(&r, 0, 5), a(&r, 10, 5)), (100., 255, 0));
    let nz = single(64, 64, fill(star()));
    let eo = single(64, 64, even(star()));
    t.eq(4143, a(&nz, 32, 33), 255);
    t.eq(4144, a(&eo, 32, 33), 0);
    t.eq(4145, (a(&nz, 32, 8), a(&eo, 32, 8)), (255, 255));
    let ri = 28. * (2. * PI / 5.).cos() / (PI / 5.).cos();
    let area = 2.5 * ri * ri * (2. * PI / 5.).sin();
    t.ok(4146, ((ink(&nz) - ink(&eo)) / area - 1.).abs() < 0.01);
    let r = single(
        40,
        40,
        fill(compound(rect(5., 5., 20., 20.), rect(15., 15., 20., 20.))),
    );
    t.eq(4147, (ink(&r), a(&r, 20, 20)), (700., 255));
    let hole = poly(&[(10., 10.), (10., 20.), (20., 20.), (20., 10.)], true);
    let r = single(30, 30, fill(compound(rect(0., 0., 30., 30.), hole)));
    t.eq(4148, (ink(&r), a(&r, 15, 15)), (800., 0));
    let r = single(
        40,
        40,
        even(compound(rect(0., 0., 20., 20.), rect(10., 0., 20., 20.))),
    );
    t.eq(4149, [15, 5, 25].map(|x| a(&r, x, 5)), [0, 255, 255]);
    let r = single(
        40,
        40,
        Node::group([fill(rect(0., 0., 5., 5.))]).at(Matrix(2., 0., 0., 3., 10., 5.)),
    );
    t.eq(
        4150,
        (ink(&r), a(&r, 10, 5), a(&r, 19, 19), a(&r, 20, 19)),
        (150., 255, 255, 0),
    );
    let output = render(
        &scene(10, 10, vec![fill(rect(1., 1., 2., 2.))]),
        40,
        40,
        Matrix::scale(4., 4.),
        CLEAR,
        &|| false,
    )
    .unwrap();
    t.eq(4151, ink(&output.image), 64.);
}

// The stroker streams closed polygons. A reversed polygon arrives with
// its edges in reverse order too. Reassemble a non-zero path from them.
fn outline(p: &Path, style: &Pen) -> Path {
    let mut out = Path::default();
    let mut pts = std::collections::VecDeque::new();
    stroke::expand(&p.contours(0.05).unwrap(), Matrix::ID, style, |a, b| {
        if pts.is_empty() {
            pts.push_back(a);
            pts.push_back(b);
        } else if pts.back() == Some(&a) {
            pts.push_back(b);
        } else {
            assert_eq!(pts.front(), Some(&b));
            pts.push_front(a);
        }
        if pts.front() == pts.back() {
            pts.pop_back();
            out.0.extend(Path::polygon(pts.make_contiguous(), true).0);
            pts.clear();
        }
    })
    .unwrap();
    assert!(pts.is_empty());
    out
}
fn strokes(t: &mut Checks) {
    let horiz = |cap| area(line(10., 30., 50., 30.), Pen { cap, ..pen(4.) });
    t.ok(4152, near(0.5, horiz(Cap::Butt), 160.));
    t.ok(4153, near(0.5, horiz(Cap::Square), 176.));
    t.ok(4154, near(0.6, horiz(Cap::Round), 160. + 4. * PI));
    let ell = |join| {
        area(
            poly(&[(10., 30.), (30., 30.), (30., 50.)], false),
            Pen { join, ..pen(4.) },
        )
    };
    t.ok(4155, near(0.5, ell(Join::Miter), 160.));
    t.ok(4156, near(0.5, ell(Join::Bevel), 158.));
    t.ok(4157, near(0.6, ell(Join::Round), 156. + PI));
    let sharp = |join, miter| {
        area(
            poly(&[(10., 50.), (32., 10.), (54., 50.)], false),
            Pen {
                join,
                miter,
                ..pen(4.)
            },
        )
    };
    let bevel = sharp(Join::Bevel, 4.);
    t.ok(
        4158,
        sharp(Join::Miter, 1.5) == bevel && sharp(Join::Miter, 10.) > bevel + 5.,
    );
    t.ok(
        4159,
        near(0.5, area(rect(10., 10., 30., 30.), pen(4.)), 480.),
    );
    let cross = compound(line(10., 10., 50., 50.), line(50., 10., 10., 50.));
    let r = single(64, 64, stroke(cross, pen(4.)).alpha(0.5));
    t.ok(4160, a(&r, 30, 30).abs_diff(128) <= 1);
    let scaled = |path, width, x, y| {
        ink(&single(
            64,
            64,
            Node::group([stroke(path, pen(width))]).at(Matrix::scale(x, y)),
        ))
    };
    t.ok(
        4161,
        near(0.5, scaled(line(2., 30., 12., 30.), 2., 4., 1.), 80.),
    );
    t.ok(
        4162,
        near(0.5, scaled(line(10., 5., 50., 5.), 2., 1., 4.), 320.),
    );
    let path = || line(5., 10.5, 55., 10.5);
    let r = single(64, 64, stroke(path(), pen(0.)));
    t.ok(4163, near(0.5, ink(&r), 50.) && a(&r, 20, 10) == 255);
    t.ok(
        4164,
        near(0.5, scaled(line(0.5, 1.05, 5.5, 1.05), 0., 10., 10.), 50.),
    );
    t.eq(
        4165,
        [
            near(
                0.5,
                area(
                    path(),
                    Pen {
                        adjust: true,
                        ..pen(0.1)
                    },
                ),
                50.,
            ),
            near(0.3, area(path(), pen(0.1)), 5.),
        ],
        [true, true],
    );
    let dash = |d: &[f32], offset| Pen {
        dash: d.into(),
        offset,
        ..pen(2.)
    };
    let dashed = |s| single(100, 20, stroke(line(0., 10., 100., 10.), s));
    let r = dashed(dash(&[10., 10.], 0.));
    t.ok(
        4166,
        near(0.5, ink(&r), 100.) && [5, 15, 25].map(|x| a(&r, x, 10)) == [255, 0, 255],
    );
    let r = dashed(dash(&[10., 10.], 5.));
    t.ok(
        4167,
        near(0.5, ink(&r), 100.) && [2, 7, 16].map(|x| a(&r, x, 10)) == [255, 0, 255],
    );
    let r = dashed(dash(&[10.], 0.));
    t.ok(4168, near(0.5, ink(&r), 100.) && a(&r, 15, 10) == 0);
    t.ok(
        4169,
        [[0., 0.], [5., -1.]]
            .iter()
            .all(|d| area(line(0., 10., 50., 10.), dash(d, 0.)) == 100.),
    );
    let r = single(
        64,
        64,
        stroke(
            rect(20., 20., 40., 40.),
            Pen {
                width: 4.,
                ..dash(&[50., 10.], 40.)
            },
        ),
    );
    t.eq(4170, [18, 19].map(|i| a(&r, i, i)), [255, 255]);
    let dotstyle = Pen {
        cap: Cap::Round,
        width: 6.,
        ..dash(&[0., 20.], 0.)
    };
    let dots = ink(&single(100, 20, stroke(line(10., 10., 90., 10.), dotstyle)));
    t.ok(4171, (dots / (36. * PI) - 1.).abs() < 0.03);
    let dot = |cap| {
        ink(&single(
            40,
            40,
            stroke(line(20., 20., 20., 20.), Pen { cap, ..pen(10.) }),
        ))
    };
    t.ok(
        4172,
        (dot(Cap::Round) / (25. * PI) - 1.).abs() < 0.02
            && near(0.5, dot(Cap::Square), 100.)
            && dot(Cap::Butt) == 0.,
    );
    let point = |closed| {
        ink(&single(
            40,
            40,
            stroke(
                poly(&[(20., 20.)], closed),
                Pen {
                    cap: Cap::Round,
                    ..pen(10.)
                },
            ),
        ))
    };
    t.ok(4173, point(false) == 0. && point(true) > 70.);
    let ss = Pen {
        cap: Cap::Square,
        join: Join::Round,
        width: 5.,
        ..dash(&[7., 3.], 0.)
    };
    let mut p = Path::default();
    p.mov(Point::new(5., 40.));
    p.cubic(
        Point::new(20., 0.),
        Point::new(40., 70.),
        Point::new(58., 20.),
    );
    let expanded = ink(&single(64, 64, fill(outline(&p, &ss))));
    let actual = area(p, ss);
    t.ok(4174, near(1., actual, expanded) && actual > 100.);
    let r = single(
        64,
        64,
        stroke(
            poly(&[(10., 30.), (50., 30.), (10., 31.)], false),
            Pen {
                join: Join::Round,
                ..pen(6.)
            },
        ),
    );
    t.ok(
        4175,
        a(&r, 30, 30) == 255 && a(&r, 51, 30) == 255 && a(&r, 52, 30) > 230,
    );
}
pub(crate) fn run(t: &mut Checks) {
    fills(t);
    strokes(t);
    clips(t);
    gradients(t);
    patterns(t);
    pictures(t);
    meshes(t);
    groups(t);
    filters(t);
    raster::original_limits::run(t);
    edges(t);
    glyphs(t);
    limits(t);
    fuzz::run(t);
}

const RED: Pixel = [255, 0, 0, 255];
const GREEN: Pixel = [0, 255, 0, 255];
const BLUE: Pixel = [0, 0, 255, 255];
const WHITE: Pixel = [255; 4];
fn full(size: f32) -> Path {
    rect(0., 0., size, size)
}
fn clip(paths: Vec<Node>, item: Node) -> Node {
    Node::new(Kind::Group(Group {
        clip: Some(paths.into()),
        children: [item].into(),
        ..Default::default()
    }))
}
fn clips(t: &mut Checks) {
    let r = single(
        40,
        40,
        clip(vec![fill(rect(5.5, 5., 10., 10.))], fill(full(40.))),
    );
    t.ok(
        4176,
        near(0.2, ink(&r), 100.) && [5, 15, 10].map(|x| a(&r, x, 8)) == [128, 128, 255],
    );
    let r = single(
        40,
        40,
        clip(
            vec![fill(full(20.))],
            clip(vec![fill(rect(10., 10., 20., 20.))], fill(full(40.))),
        ),
    );
    t.eq(
        4177,
        (ink(&r), [15, 5, 25].map(|p| a(&r, p, p))),
        (100., [255, 0, 0]),
    );
    let r = single(
        40,
        40,
        clip(
            vec![fill(full(10.)), fill(rect(20., 20., 10., 10.))],
            fill(full(40.)),
        ),
    );
    t.eq(4178, ink(&r), 200.);
    let r = single(
        64,
        64,
        clip(
            vec![fill(rect(0., 0., 32., 64.))],
            clip(vec![fill(circle(32., 32., 20.))], fill(full(64.))),
        ),
    );
    t.ok(4179, (ink(&r) / (200. * PI) - 1.).abs() < 0.01);
    let m = Matrix::translate(32., 32.) * Matrix::rotate(std::f32::consts::FRAC_PI_4);
    let r = single(
        64,
        64,
        clip(
            vec![fill(rect(-10., -10., 20., 20.)).at(m)],
            fill(full(64.)),
        ),
    );
    t.ok(4180, near(2., ink(&r), 400.));
    t.eq(
        4181,
        ink(&single(20, 20, clip(vec![], fill(full(20.))))),
        0.,
    );
    let r = single(
        40,
        40,
        clip(
            vec![even(compound(full(30.), rect(10., 10., 10., 10.)))],
            fill(full(40.)),
        ),
    );
    t.eq(4182, (a(&r, 15, 15), a(&r, 5, 5), ink(&r)), (0, 255, 800.));
}
fn to8(v: f64) -> u8 {
    (v.clamp(0., 1.) * 255.).round_ties_even() as u8
}
fn ramp(kind: GradientKind, spread: Spread, start: Pixel, end: Pixel) -> Brush {
    Brush::Gradient(Arc::new(Gradient {
        transform: Matrix::ID,
        kind,
        spread,
        stops: [(0., start), (1., end)].into(),
    }))
}
// Scan the cone backwards in time. This is deliberately independent of
// the quadratic solved by Gradient::sample.
fn radial_root(x0: f64, r0: f64, x1: f64, r1: f64, x: usize, y: usize) -> Option<f64> {
    let radius = |t: f64| r0 + t * (r1 - r0);
    let distance = |t: f64| {
        let dx = x as f64 + 0.5 - x0 - t * (x1 - x0);
        let dy = y as f64 + 0.5 - 50.;
        (dx * dx + dy * dy).sqrt() - radius(t)
    };
    let mut prev = distance(4.);
    for k in 1..=80000 {
        let b = 4. - k as f64 * 1e-4;
        let val = distance(b);
        if radius(b) >= 0. && prev.total_cmp(&0.) != val.total_cmp(&0.) {
            return Some(b + 0.00005);
        }
        prev = val;
    }
    None
}
fn gradients(t: &mut Checks) {
    let linear = |w, x, spread, c, d| {
        let k = GradientKind::Linear(Point::new(x, 0.), Point::new(x + 100., 0.));
        single(
            w,
            4,
            Node::fill(rect(0., 0., w as f32, 4.), ramp(k, spread, c, d)),
        )
    };
    let grey = |r: &Image, x| {
        let [v, _, _, alpha] = px(r, x, 1);
        (v, alpha)
    };
    let line = |x, s| linear(200, x, s, BLACK, WHITE);
    let r = line(0., Spread::Pad);
    t.eq(
        4183,
        [25, 50, 150, 0].map(|x| grey(&r, x)),
        [(to8(0.255), 255), (to8(0.505), 255), (255, 255), (1, 255)],
    );
    let no = line(0., Spread::None);
    t.eq(
        4184,
        (
            grey(&line(0., Spread::Reflect), 130),
            grey(&line(0., Spread::Repeat), 130),
            a(&no, 130, 1),
            grey(&no, 30),
        ),
        ((to8(0.695), 255), (to8(0.305), 255), 0, (to8(0.305), 255)),
    );
    let s = line(50., Spread::PadStart);
    let e = line(50., Spread::PadEnd);
    t.eq(
        4185,
        (grey(&s, 10), a(&s, 180, 1), a(&e, 10, 1), grey(&e, 180)),
        ((0, 255), 0, 0, (255, 255)),
    );
    let [r, _, b, alpha] = px(&linear(100, 0., Spread::Pad, RED, [0, 0, 255, 0]), 50, 1);
    t.ok(
        4186,
        alpha.abs_diff(to8(0.495)) <= 1
            && r.abs_diff(to8(0.495)) <= 1
            && b.abs_diff(to8(0.505)) <= 1,
    );
    let radial = |x0, inner, x1, radius, spread| {
        let k = GradientKind::Radial {
            focal: Point::new(x0, 50.),
            inner,
            center: Point::new(x1, 50.),
            radius,
        };
        single(
            100,
            100,
            Node::fill(full(100.), ramp(k, spread, BLACK, WHITE)),
        )
    };
    let r = radial(50., 0., 50., 40., Spread::Pad);
    t.ok(
        4187,
        px(&r, 70, 50)[0].abs_diff(to8((20.5f64 * 20.5 + 0.25).sqrt() / 40.)) <= 1,
    );
    let r = radial(40., 0., 50., 40., Spread::Pad);
    t.ok(
        4188,
        [(60, 50), (30, 50), (45, 20), (80, 70)]
            .iter()
            .all(|&(x, y)| {
                radial_root(40., 0., 50., 40., x, y)
                    .is_some_and(|v| px(&r, x, y)[0].abs_diff(to8(v)) <= 1)
            }),
    );
    t.ok(
        4189,
        [Spread::None, Spread::Pad].into_iter().all(|s| {
            let r = radial(20., 5., 80., 10., s);
            [(50, 50), (60, 52), (35, 49)].iter().all(|&(x, y)| {
                let v = radial_root(20., 5., 80., 10., x, y).unwrap();
                a(&r, x, y) == 255 && px(&r, x, y)[0].abs_diff(to8(v)) <= 1
            }) && (s != Spread::None || a(&r, 50, 10) == 0)
        }),
    );
    let r = radial(50., 10., 50., 30., Spread::None);
    t.ok(
        4190,
        a(&r, 50, 52) == 0
            && a(&r, 50, 90) == 0
            && a(&r, 70, 50) == 255
            && px(&r, 70, 50)[0].abs_diff(to8(10.5 / 20.)) <= 1,
    );
}
fn pattern(tile: Rect, transform: Matrix, item: Node) -> Brush {
    Brush::Pattern {
        tile,
        transform,
        items: [item].into(),
    }
}
fn patterns(t: &mut Checks) {
    let p = pattern(
        Rect::new(0., 0., 10., 10.),
        Matrix::ID,
        Node::fill(rect(0., 0., 5., 10.), RED),
    );
    let r = single(60, 60, Node::fill(full(60.), p));
    t.ok(
        4191,
        px(&r, 2, 30) == RED
            && a(&r, 7, 30) == 0
            && px(&r, 52, 41) == RED
            && near(1., ink(&r), 1800.),
    );
    let p = Brush::tiling(
        Rect::new(0., 0., 10., 10.),
        (5., 10.),
        Matrix::ID,
        Node::fill(rect(0., 0., 7., 10.), BLUE).alpha(0.5),
    )
    .unwrap();
    let r = single(30, 10, Node::fill(rect(0., 0., 30., 10.), p));
    t.ok(
        4192,
        [191, 191, 128, 128, 128, 191, 191, 128, 128, 128]
            .iter()
            .enumerate()
            .all(|(x, &v)| a(&r, x, 5).abs_diff(v) <= 1),
    );
    t.ok(
        4193,
        [
            (1.3, 0.8, Matrix::ID),
            (0.5, 0.5, Matrix::scale(1.5, 1.5)),
            (1., 1., Matrix(1., 0., 0.3, 1., 2., 5.)),
        ]
        .into_iter()
        .all(|(s1, s2, view)| {
            let m = Matrix::translate(4., 2.)
                * Matrix::rotate(20f32.to_radians())
                * Matrix::scale(s1, s2);
            let inv = (view * m).inverse().unwrap();
            let tile = pattern(
                Rect::new(3., 7., 17., 13.),
                m,
                fill(rect(3., 7., 8., 13.)).at(Matrix::translate(3., 7.)),
            );
            let scene = scene(
                48,
                48,
                vec![Node::fill(rect(-100., -100., 300., 300.), tile)],
            );
            let r = render(&scene, 48, 48, view, CLEAR, &|| false)
                .unwrap()
                .image;
            (0..48).step_by(3).all(|x| {
                (0..48).step_by(3).all(|y| {
                    let p = inv.map(Point::new(x as f32 + 0.5, y as f32 + 0.5));
                    let u = 3. + (p.x - 3.).rem_euclid(17.);
                    let v = 7. + (p.y - 7.).rem_euclid(13.);
                    let margin = [u - 6., u - 14., v - 14., v - 20.]
                        .into_iter()
                        .map(f32::abs)
                        .fold(f32::INFINITY, f32::min);
                    margin * s1.min(s2) <= 1.2
                        || ((6. ..14.).contains(&u) && (14. ..20.).contains(&v))
                            == (a(&r, x, y) > 127)
                })
            })
        }),
    );
}
fn bitmap(w: usize, h: usize, f: impl Fn(usize, usize) -> Pixel) -> Arc<Image> {
    let mut img = raster::blank(w, h, CLEAR);
    for (i, p) in img.pixels.iter_mut().enumerate() {
        *p = f(i % w, i / w);
    }
    Arc::new(img)
}
fn picture(src: Arc<Image>, w: f32, h: f32, smooth: bool) -> Node {
    Node::new(Kind::Image(src, smooth)).at(Matrix::scale(w, h))
}
fn mask(item: Node, cover: Node, luma: bool) -> Node {
    Node::new(Kind::Group(Group {
        children: [item].into(),
        mask: Some(([cover].into(), luma)),
        ..Default::default()
    }))
}
fn pictures(t: &mut Checks) {
    let pair = bitmap(2, 1, |x, _| [RED, BLUE][x]);
    let r = single(
        20,
        10,
        Node::fill(
            rect(0., 0., 20., 10.),
            Brush::Sampled(pair, Matrix::scale(20., 10.)),
        ),
    );
    t.eq(4194, (px(&r, 2, 5), px(&r, 17, 5)), (RED, BLUE));
    let checker = bitmap(4, 4, |x, y| [BLACK, WHITE][(x + y) % 2]);
    let r = single(2, 2, picture(checker.clone(), 2., 2., true));
    t.ok(
        4195,
        r.pixels
            .iter()
            .all(|p| p[0].abs_diff(128) <= 1 && p[3] == 255),
    );
    let stripes = bitmap(9, 9, |x, _| if x % 3 == 0 { WHITE } else { BLACK });
    let r = single(3, 3, picture(stripes, 3., 3., true));
    t.ok(4196, px(&r, 1, 1)[0].abs_diff(85) <= 2);
    let quad = bitmap(2, 2, |x, y| [RED, GREEN, BLUE, WHITE][x + 2 * y]);
    let r = single(20, 20, picture(quad, 20., 20., false));
    t.eq(
        4197,
        [(9, 9), (10, 9), (9, 10), (19, 19)].map(|(x, y)| px(&r, x, y)),
        [RED, GREEN, BLUE, WHITE],
    );
    let r = single(
        20,
        1,
        picture(bitmap(2, 1, |x, _| [BLACK, WHITE][x]), 20., 1., true),
    );
    t.ok(
        4198,
        px(&r, 10, 0)[0].abs_diff(to8(0.55)) <= 1 && px(&r, 0, 0) == BLACK,
    );
    let r = single(4, 4, picture(checker.clone(), 4., 4., true).alpha(0.5));
    t.ok(4199, [0, 3].iter().all(|&i| a(&r, i, i).abs_diff(128) <= 1));
    let m = Matrix::translate(32., 32.) * Matrix::rotate(0.5) * Matrix(20., 0., 0., 10., -10., -5.);
    t.ok(
        4200,
        near(
            1.5,
            ink(&single(64, 64, Node::new(Kind::Image(checker, true)).at(m))),
            200.,
        ),
    );
    let stencil = |n, w: f32, smooth| {
        picture(
            bitmap(n, n, |x, y| [BLACK, CLEAR][(x + y) % 2]),
            w,
            w,
            smooth,
        )
    };
    let r = single(
        20,
        20,
        mask(Node::fill(full(20.), BLUE), stencil(2, 20., false), false),
    );
    t.eq(
        4201,
        (px(&r, 5, 5), a(&r, 15, 5), a(&r, 5, 15), px(&r, 15, 15)),
        (BLUE, 0, 0, BLUE),
    );
    let r = single(2, 2, mask(fill(full(2.)), stencil(4, 2., true), false));
    t.ok(4202, [0, 1].iter().all(|&i| a(&r, i, i).abs_diff(128) <= 1));
}
fn mesh(ts: impl Into<Arc<[Triangle]>>) -> Node {
    Node::new(Kind::Mesh(ts.into()))
}
fn tri(w: f32) -> [Point; 3] {
    [Point::new(0., 0.), Point::new(w, 0.), Point::new(0., w)]
}
fn other(w: f32) -> [Point; 3] {
    [Point::new(w, 0.), Point::new(w, w), Point::new(0., w)]
}
fn meshes(t: &mut Checks) {
    let r = single(
        60,
        60,
        mesh([Triangle {
            points: tri(60.),
            colors: [RED, GREEN, BLUE],
        }]),
    );
    let [red, g, b, alpha] = px(&r, 19, 19);
    t.ok(
        4203,
        alpha == 255
            && red.abs_diff(to8(1. - 39. / 60.)) <= 2
            && [g, b].iter().all(|c| c.abs_diff(to8(19.5 / 60.)) <= 2),
    );
    let r = single(
        40,
        40,
        mesh([tri(40.), other(40.)].map(|points| Triangle {
            points,
            colors: [[51, 153, 102, 255]; 3],
        })),
    );
    t.ok(
        4204,
        (0..40).all(|x| a(&r, x, 39 - x) == 255) && ink(&r) == 1600.,
    );
    let ramp = std::array::from_fn(|i| {
        let t = i as f64 / 255.;
        [to8(2. * t), to8(2. * t - 1.), to8(2. * t - 1.), 255]
    });
    let ts = [
        Triangle {
            points: tri(40.),
            colors: [0., 1., 0.],
        },
        Triangle {
            points: other(40.),
            colors: [1., 1., 0.],
        },
    ];
    let r = single(40, 40, Node::new(Kind::RampMesh(ts.into(), Arc::new(ramp))));
    let [red, g, _, _] = px(&r, 30, 10);
    t.ok(
        4205,
        red.abs_diff(255) <= 2 && g.abs_diff(to8((30.5 / 40. - 0.5) * 2.)) <= 3,
    );
}

fn blended(mut n: Node, b: Blend) -> Node {
    n.blend = b;
    n
}
fn backdrop(w: usize, h: usize, bg: Pixel, child: Node) -> Image {
    render(&scene(w, h, vec![child]), w, h, Matrix::ID, bg, &|| false)
        .unwrap()
        .image
}
// RasterSpec.refBlend evaluated at the original two pairs of colours.
// Columns are the opaque output and the output with source alpha 0.6.
#[rustfmt::skip]
const BLENDS:[(Blend,[u8;3],[u8;3]);16]=[
    (Blend::Normal,[51,128,230],[163,133,82]),
    (Blend::Multiply,[41,38,23],[60,114,66]),
    (Blend::Screen,[214,166,232],[167,197,143]),
    (Blend::Overlay,[173,76,46],[94,169,82]),
    (Blend::Darken,[51,76,26],[64,133,82]),
    (Blend::Lighten,[204,128,230],[163,178,128]),
    (Blend::Dodge,[255,153,255],[178,224,147]),
    (Blend::Burn,[0,0,0],[51,110,51]),
    (Blend::HardLight,[82,76,209],[156,157,82]),
    (Blend::SoftLight,[180,76,65],[94,172,105]),
    (Blend::Difference,[153,51,204],[125,117,97]),
    (Blend::Exclusion,[173,128,209],[133,154,127]),
    (Blend::Hue,[44,121,223],[145,142,102]),
    (Blend::Saturation,[204,76,26],[39,192,124]),
    (Blend::Color,[44,121,223],[165,135,84]),
    (Blend::Luminosity,[211,83,32],[61,176,125]),

];
fn compare_blends(bg: Pixel, source: Pixel, translucent: bool) -> Vec<Blend> {
    let mut fail = vec![];
    for (blend, opaque, partial) in BLENDS {
        let pair = if translucent { partial } else { opaque };
        let item = blended(Node::group([Node::fill(full(4.), source)]), blend);
        let r = backdrop(4, 4, bg, item);
        // The reference colours have fractional byte values (0.1,
        // for example, is 25.5). Test the formula before quantization
        // and separately check that the scene uses it at byte precision.
        let (d, s) = if translucent {
            ([0.25, 0.7, 0.5, 1.], [0.9, 0.4, 0.2, 0.6])
        } else {
            ([0.8, 0.3, 0.1, 1.], [0.2, 0.5, 0.9, 1.])
        };
        let p = blend.composite(d, s);
        let byte = blend.composite(bg.map(|x| x as f32 / 255.), source.map(|x| x as f32 / 255.));
        let actual = if translucent {
            px(&r, 2, 2)
        } else {
            px(&r, 1, 1)
        };
        if actual != byte || p[3] != 255 || pair.iter().zip(p).any(|(u, v)| u.abs_diff(v) > 1) {
            fail.push(blend)
        }
    }
    fail
}
// Exercise isolation through a PDF form with an explicit /I flag.
fn isolation(isolated: bool) -> Pixel {
    use crate::formats::pdf::{
        Pdf,
        original_pdf::{pdf, stream},
    };
    let data=pdf(vec![
        (1,b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2,b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (3,b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Resources << /ExtGState << /opacity << /ca 0.5 >> >> /XObject << /G 5 0 R >> >> /Contents 4 0 R >>".to_vec()),
        (4,stream("","0 0 1 rg 0 0 10 10 re f /opacity gs /G Do")),
        (5,stream(&format!("/Type /XObject /Subtype /Form /BBox [0 0 10 10] /Group << /S /Transparency /I {isolated} >> /Resources << /ExtGState << /mul << /BM /Multiply /ca 1 >> >> >>"),
        "/mul gs 1 1 0 rg 0 0 10 10 re f"))
    ]);
    let page = Pdf::open(data)
        .unwrap()
        .render(0, &|_, _, _| None, &|| false)
        .unwrap();
    px(
        &render(&page, 10, 10, Matrix::ID, CLEAR, &|| false)
            .unwrap()
            .image,
        5,
        5,
    )
}
fn glyph(path: Path, id: usize) -> Node {
    fill(path).glyph(font::bundled("CMeDit Fine"), id)
}
fn groups(t: &mut Checks) {
    let r = single(
        40,
        40,
        Node::group([fill(full(30.)), fill(rect(10., 10., 30., 30.))]).alpha(0.5),
    );
    t.ok(
        4206,
        [5, 20].iter().all(|&i| a(&r, i, i).abs_diff(128) <= 1),
    );
    let kids = [
        Node::fill(full(30.), RED).alpha(0.5),
        Node::fill(rect(10., 10., 30., 30.), BLUE).alpha(0.5),
    ];
    t.ok(
        4207,
        single(40, 40, Node::group(kids.clone())).pixels == img(40, 40, kids.into()).pixels,
    );
    let c = Node::fill(circle(20., 20., 15.), GREEN);
    t.ok(
        4208,
        single(40, 40, Node::group([c.clone()]).alpha(0.4)).pixels
            == single(40, 40, c.alpha(0.4)).pixels,
    );
    t.eq(
        4209,
        compare_blends([204, 76, 26, 255], [51, 128, 230, 255], false),
        vec![],
    );
    t.eq(
        4210,
        compare_blends([64, 178, 128, 255], [230, 102, 51, 153], true),
        vec![],
    );
    let src = [51, 102, 153, 255];
    let r = single(
        4,
        4,
        blended(Node::group([Node::fill(full(4.), src)]), Blend::Multiply),
    );
    t.eq(4211, px(&r, 1, 1), src);
    let kids = [
        Node::fill(full(20.), RED),
        Node::fill(rect(10., 0., 20., 20.), BLUE).alpha(0.5),
    ];
    let r = backdrop(
        40,
        20,
        WHITE,
        blended(Node::group(kids.clone()), Blend::Multiply),
    );
    let [red, g, b, _] = px(&r, 15, 5);
    t.ok(
        4212,
        red.abs_diff(128) <= 1 && g == 0 && b.abs_diff(128) <= 1,
    );
    let [c, d] = kids;
    let kids = [c.alpha(0.5), d];
    let ko = single(
        40,
        20,
        Node::new(Kind::Group(Group {
            knockout: true,
            children: kids.clone().into(),
            ..Default::default()
        })),
    );
    let plain = single(40, 20, Node::group(kids).alpha(0.999999));
    let [red, _, b, alpha] = px(&ko, 15, 5);
    t.ok(
        4213,
        alpha.abs_diff(128) <= 1 && red == 0 && b == 255 && a(&plain, 15, 5).abs_diff(191) <= 1,
    );
    let [r, g, b, _] = isolation(false);
    let [i, j, k, _] = isolation(true);
    t.eq(
        4214,
        [
            (r, g) == (0, 0) && b.abs_diff(128) <= 1,
            [i, j, k].iter().all(|v| v.abs_diff(128) <= 1),
        ],
        [true, true],
    );
    let cover = Node::group([
        Node::fill(rect(0., 0., 10., 20.), WHITE),
        Node::fill(rect(10., 0., 10., 20.), [128, 128, 128, 255]),
    ]);
    let r = single(30, 20, mask(fill(rect(0., 0., 30., 20.)), cover, true));
    t.ok(
        4215,
        a(&r, 5, 5) == 255 && a(&r, 15, 5).abs_diff(128) <= 1 && a(&r, 25, 5) == 0,
    );
    let cover = Node::group([Node::fill(full(20.), WHITE), fill(rect(0., 0., 10., 20.))]);
    let r = single(20, 20, mask(fill(full(20.)), cover, true));
    t.eq(4216, (a(&r, 5, 5), a(&r, 15, 5)), (0, 255));
    let cover = Node::fill(full(20.), RED).alpha(0.25);
    let v = single(20, 20, mask(fill(full(20.)), cover.clone(), false));
    let invert = std::array::from_fn(|k| {
        std::array::from_fn(|n| if k == 3 { 255 - n as u8 } else { n as u8 })
    });
    let changed = filtered(
        vec![cover],
        vec![primitive(Primitive::Transfer(Box::new(invert)))],
    );
    let w = single(20, 20, mask(fill(full(20.)), changed, false));
    t.ok(
        4217,
        a(&v, 5, 5).abs_diff(64) <= 1 && a(&w, 5, 5).abs_diff(191) <= 1,
    );
    let first = glyph(rect(0., 0., 12., 10.), 1);
    let r = single(
        30,
        10,
        Node::group([first.clone(), first.at(Matrix::translate(8., 0.))]).alpha(0.5),
    );
    t.ok(
        4218,
        [10, 2].iter().all(|&x| a(&r, x, 5).abs_diff(128) <= 1),
    );
    let ccw = poly(&[(5., 0.), (5., 10.), (15., 10.), (15., 0.)], true);
    let r = img(20, 10, vec![glyph(full(10.), 1), glyph(ccw, 2)]);
    t.eq(4219, (a(&r, 7, 5), ink(&r)), (255, 150.));
}

fn filtered(children: Vec<Node>, filters: Vec<Filter>) -> Node {
    Node::new(Kind::Group(Group {
        children: children.into(),
        filters: filters.into(),
        ..Group::default()
    }))
}
fn primitive(op: Primitive) -> Filter {
    Filter {
        input: Source::Graphic,
        op,
        linear_rgb: false,
        region: None,
    }
}
fn filters(t: &mut Checks) {
    use Primitive::{Blur, Composite, Flood, Merge, Offset, Shadow};
    let one = |item, filter| single(60, 60, filtered(vec![item], vec![filter]));
    let blur = |s| {
        one(
            fill(rect(20., 20., 20., 20.)),
            primitive(Blur(Point::new(s, s))),
        )
    };
    let r = blur(3.);
    t.ok(
        4220,
        near(6., ink(&r), 400.) && a(&r, 18, 30) > 30 && a(&r, 30, 30) > 240,
    );
    t.ok(4221, near(3., ink(&blur(1.)), 400.));
    let sq = || rect(10., 10., 10., 10.);
    let r = one(fill(sq()), primitive(Offset(Point::new(5., 7.))));
    t.eq(
        4222,
        (a(&r, 16, 18), a(&r, 12, 12), ink(&r)),
        (255, 0, 100.),
    );
    // Haskell Rect stores two opposite corners. Rust stores origin and extent.
    let flood = |color| Filter {
        region: Some(Rect::new(10., 10., 20., 10.)),
        ..primitive(Flood(color))
    };
    let r = one(fill(full(1.)), flood(GREEN));
    t.eq(4223, (ink(&r), px(&r, 15, 15)), (200., GREEN));
    let r = single(
        60,
        60,
        filtered(
            vec![fill(sq())],
            vec![
                primitive(Flood(RED)),
                Filter {
                    input: Source::Result(0),
                    ..primitive(Composite(Source::Graphic, Op::In))
                },
            ],
        ),
    );
    t.eq(4224, (px(&r, 15, 15), ink(&r)), (RED, 100.));
    let matrix = |map: [usize; 4]| {
        Primitive::Matrix(std::array::from_fn(|i| {
            if i % 5 == map[i / 5] { 1. } else { 0. }
        }))
    };
    let r = one(Node::fill(sq(), RED), primitive(matrix([2, 1, 0, 3])));
    t.eq(4225, px(&r, 15, 15), BLUE);
    let r = single(
        60,
        60,
        filtered(
            vec![Node::fill(sq(), BLUE)],
            vec![
                primitive(Offset(Point::new(5., 0.))),
                primitive(Merge(vec![Source::Result(0), Source::Graphic])),
            ],
        ),
    );
    t.eq(4226, ink(&r), 150.);
    let r = one(
        Node::fill(sq(), BLUE),
        primitive(Shadow(Point::new(10., 10.), Point::new(0.5, 0.5), RED)),
    );
    t.ok(
        4227,
        px(&r, 15, 15) == BLUE && px(&r, 25, 25)[0] == 255 && a(&r, 25, 25) > 240,
    );
    let r = one(
        Node::fill(sq(), [128, 128, 128, 255]),
        Filter {
            linear_rgb: true,
            ..primitive(matrix([0, 1, 2, 3]))
        },
    );
    t.ok(4228, px(&r, 15, 15)[0].abs_diff(128) <= 1);
    let r = one(
        fill(rect(5., 5., 10., 10.)),
        Filter {
            region: Some(Rect::new(0., 0., 30., 60.)),
            ..primitive(Offset(Point::new(20., 0.)))
        },
    );
    t.eq(4229, (a(&r, 27, 10), a(&r, 31, 10), ink(&r)), (255, 0, 50.));
    let r = single(60, 60, filtered(vec![], vec![flood(BLUE)]));
    t.eq(4230, (ink(&r), px(&r, 15, 15)), (200., BLUE));
    let region = Some(Rect::new(0., 0., 40., 40.));
    let r = single(
        60,
        60,
        filtered(
            vec![Node::fill(full(10.), CLEAR)],
            vec![
                Filter {
                    region,
                    ..primitive(Flood(RED))
                },
                Filter {
                    region,
                    input: Source::Result(0),
                    ..primitive(Offset(Point::new(20., 20.)))
                },
            ],
        ),
    );
    t.eq(
        4231,
        (ink(&r), a(&r, 25, 25), a(&r, 15, 15)),
        (400., 255, 0),
    );
}

fn polygon_area(points: &[(f32, f32)], n: usize) -> bool {
    // All the reference polygons fit y and the right edge. Clip the
    // left edge in double precision and integrate by the shoelace rule.
    let mut ps = Vec::new();
    let mut last = *points.last().unwrap();
    for &(x, y) in points {
        let (u, v) = last;
        if (x < 0.) != (u < 0.) {
            let t = -f64::from(u) / (f64::from(x) - f64::from(u));
            ps.push((0., f64::from(v) + t * (f64::from(y) - f64::from(v))));
        }
        if x >= 0. {
            ps.push((f64::from(x), f64::from(y)))
        }
        last = (x, y);
    }
    let sum = ps
        .iter()
        .zip(ps.iter().cycle().skip(1))
        .map(|(&(x, y), &(u, v))| x * v - y * u)
        .sum::<f64>();
    near(
        0.05,
        ink(&single(n, n, fill(poly(points, true)))),
        sum.abs() / 2.,
    )
}
fn edges(t: &mut Checks) {
    t.ok(
        4232,
        (0..24).all(|k| {
            let dx = k as f32 * 0.0417;
            let dy = (k % 7) as f32 * 0.137;
            polygon_area(
                &[
                    (-3. - dx, 0.1 + dy),
                    (7. + dx, 0.1 + dy),
                    (-3. * dx, 9.7 - dy),
                ],
                12,
            )
        }),
    );
    t.ok(
        4233,
        (0..16).all(|k| {
            let d = k as f32 / 16.;
            polygon_area(
                &[(7., 0.1 + d), (-2., 0.7 + d), (-2., 5. + d), (7., 4. + d)],
                10,
            )
        }),
    );
    let r = rect(1.5, 1., 4., 6.);
    let row = |node| {
        let r = single(8, 8, node);
        std::array::from_fn::<_, 8, _>(|i| a(&r, i, 3))
    };
    t.eq(4234, row(even(compound(r.clone(), r))), [0; 8]);
    let right = poly(&[(3.5, 1.), (3.5, 7.), (6.5, 7.), (6.5, 1.)], true);
    t.eq(
        4235,
        row(fill(compound(rect(0.5, 1., 3., 6.), right))),
        [128, 255, 255, 255, 255, 255, 128, 0],
    );
    let r = single(8, 8, stroke(poly(&[(1., 4.3), (7., 4.3)], true), pen(2.)));
    t.ok(
        4236,
        a(&r, 4, 3).abs_diff(179) <= 6 && a(&r, 4, 5).abs_diff(77) <= 6 && a(&r, 4, 4) == 255,
    );
    let r = single(
        12,
        8,
        fill(compound(rect(1., 3.3, 8., 4.), rect(3., 3.6, 8., 4.))),
    );
    t.ok(
        4237,
        [(5, 179), (2, 179), (10, 102)]
            .iter()
            .all(|&(x, v)| a(&r, x, 3).abs_diff(v) <= 6),
    );
    let delta = ink(&single(64, 64, fill(star()))) - ink(&single(64, 64, even(star())));
    let ri = 28. * (2. * PI / 5.).cos() / (PI / 5.).cos();
    t.ok(
        4238,
        (delta / (2.5 * ri * ri * (2. * PI / 5.).sin()) - 1.).abs() < 0.01,
    );
    let child = Node::group([
        Node::fill(rect(0., 0., 10.5, 20.), BLUE),
        Node::fill(rect(0., 18., 2., 2.), BLUE),
    ]);
    let ko = Node::new(Kind::Group(Group {
        knockout: true,
        children: [Node::fill(full(20.), RED), child].into(),
        ..Default::default()
    }));
    let r = single(20, 20, ko);
    let [red, g, b, alpha] = px(&r, 10, 5);
    t.ok(
        4239,
        red.abs_diff(128) <= 2
            && g == 0
            && b.abs_diff(128) <= 2
            && alpha == 255
            && px(&r, 5, 5) == BLUE
            && px(&r, 15, 5) == RED,
    );
    let reversal = |miter| {
        single(
            64,
            40,
            stroke(
                poly(&[(5., 20.), (40., 20.), (5., 20.)], false),
                Pen { miter, ..pen(6.) },
            ),
        )
    };
    // 1e300 is finite in the reference. Use the largest finite miter
    // limit supported by this display list so the test still sees a turn.
    let huge = reversal(f32::MAX);
    t.ok(
        4240,
        huge.pixels == reversal(10.).pixels && ink(&huge) > 200. && ink(&huge) < 260.,
    );
    let r = output(
        20,
        20,
        vec![stroke(line(5., 5., 6., 6.), pen(1e308f64 as f32))],
    );
    t.ok(4241, ink(&r.image) == 0. || r.skipped > 0);
    let r = single(
        30,
        10,
        stroke(
            line(10.5, 5.5, 16.5, 5.5),
            Pen {
                cap: Cap::Round,
                dash: [0., 3.].into(),
                ..pen(2.)
            },
        ),
    );
    t.ok(
        4242,
        a(&r, 10, 5) > 200 && a(&r, 13, 5) > 200 && a(&r, 16, 5) == 0,
    );
}
fn glyphs(t: &mut Checks) {
    let cached = |on: bool, path: Path, id, color: Pixel, m: Matrix| {
        let n = Node::fill(path, color).at(m);
        if on {
            n.glyph(font::bundled("CMeDit Fine"), id)
        } else {
            n
        }
    };
    let line = |on, exact| {
        let mut p = circle(3., 3., 2.6);
        let (x, y) = if exact {
            p = compound(p, rect(1., 6., 4., 1.));
            (2.25, 3.5)
        } else {
            (2.31, 3.43)
        };
        img(
            48,
            12,
            (0..6)
                .map(|i| {
                    cached(
                        on,
                        p.clone(),
                        1,
                        BLACK,
                        Matrix::translate(i as f32 * 7. + x, y),
                    )
                })
                .collect(),
        )
    };
    t.ok(4243, line(true, true).pixels == line(false, true).pixels);
    let c = line(true, false);
    let u = line(false, false);
    t.ok(
        4244,
        near(0.6, ink(&c), ink(&u))
            && c.pixels
                .iter()
                .zip(&u.pixels)
                .all(|(x, y)| x[3].abs_diff(y[3]) < 80),
    );
    let gradient = || {
        Arc::<[Node]>::from([Node::fill(
            full(40.),
            ramp(
                GradientKind::Linear(Point::default(), Point::new(40., 0.)),
                Spread::Pad,
                WHITE,
                BLACK,
            ),
        )])
    };
    let shared = gradient();
    let many = |reuse: bool| {
        img(
            40,
            40,
            (0..64)
                .map(|i| {
                    let p = rect((i % 8 * 5) as f32, (i / 8 * 5) as f32, 4., 4.);
                    Node::new(Kind::Group(Group {
                        children: [Node::fill(p, [0, 128, 255, 255])].into(),
                        mask: Some((if reuse { shared.clone() } else { gradient() }, true)),
                        ..Default::default()
                    }))
                })
                .collect(),
        )
    };
    t.ok(4245, many(true).pixels == many(false).pixels);
    t.ok(
        4255,
        (0..16).all(|i| {
            [0, 5, 11].iter().all(|&j| {
                let m = Matrix::translate(4. + i as f32 / 16., 3. + j as f32 / 16.);
                let area = |on| {
                    ink(&single(
                        10,
                        9,
                        cached(on, rect(0.95, 0.97, 2.06, 2.03), 7, [0, 0, 0, 128], m),
                    ))
                };
                let c = area(true);
                near(0.02, c, area(false)) && near(0.05, c, 0.5 * 2.06 * 2.03)
            })
        }),
    );
    let run = |on| {
        ink(&img(
            44,
            8,
            (0..12)
                .map(|i| {
                    let m = Matrix::translate(i as f32 * 3.13 + 0.96, 1.97 + (i % 3) as f32 * 0.37);
                    cached(on, circle(1.2, 1.2, 1.15), 3, [51, 26, 153, 102], m)
                })
                .collect(),
        ))
    };
    t.ok(4256, near(0.3, run(true), run(false)));
}

fn limits(t: &mut Checks) {
    let p = Point::new;
    let delta = p(12., 4.);
    let transform = |m, op, colour| {
        let filter = Filter {
            region: Some(Rect::new(-30., -30., 60., 60.)),
            ..primitive(op)
        };
        single(
            60,
            60,
            filtered(
                vec![Node::fill(rect(-5., -5., 10., 10.), colour)],
                vec![filter],
            )
            .at(Matrix::translate(30., 30.) * m),
        )
    };
    let turned = transform(
        Matrix::rotate(std::f32::consts::FRAC_PI_2),
        Primitive::Offset(delta),
        BLACK,
    );
    t.eq(
        4250,
        (
            [(22, 38), (30, 46), (32, 40), (26, 36)].map(|(x, y)| a(&turned, x, y)),
            ink(&turned),
        ),
        ([255, 255, 0, 0], 100.),
    );
    let flip = Matrix::scale(-1., 1.);
    let moved = transform(flip, Primitive::Offset(delta), BLACK);
    let sh = transform(flip, Primitive::Shadow(delta, p(0.3, 0.3), RED), BLUE);
    t.eq(
        4251,
        (
            a(&moved, 14, 30),
            a(&moved, 26, 30),
            ink(&moved),
            px(&sh, 15, 37),
            px(&sh, 30, 30),
            a(&sh, 37, 33),
        ),
        (255, 0, 100., RED, BLUE, 0),
    );
    let r = single(
        1,
        2,
        picture(bitmap(1, 3, |_, y| [WHITE, BLACK, WHITE][y]), 1., 2., true),
    );
    t.ok(4254, px(&r, 0, 0)[0].abs_diff(to8(1. / 1.5)) <= 1);
    let ts = (0..6000)
        .map(|k| Triangle {
            points: [
                p(-5., -5.),
                p(120., (k % 7) as f32),
                p((k % 11) as f32, 130.),
            ],
            colors: [0., 0.5, 1.],
        })
        .collect::<Vec<_>>();
    let ramp = Arc::new(std::array::from_fn(|i| [i as u8, i as u8, i as u8, 255]));
    let heavy = scene(100, 100, vec![Node::new(Kind::RampMesh(ts.into(), ramp))]);
    let result = render_limited(&heavy, 100, 100, Matrix::ID, CLEAR, &|| false, 300000).unwrap();
    t.eq(
        4257,
        (
            result.exhausted,
            ink(&result.image) >= 0.,
            result.warning().is_some_and(|s| s.contains("incomplete")),
        ),
        (true, true, true),
    );
    let mut ts = vec![];
    for i in 0..20 {
        for j in 0..20 {
            let pos = p((i * 2) as f32 + 0.3, (j * 2) as f32 + 0.7);
            for ps in [tri(2.), other(2.)] {
                ts.push(Triangle {
                    points: ps.map(|q| q + pos),
                    colors: [[76, 153, 51, 255]; 3],
                });
            }
        }
    }
    let r = single(44, 44, mesh(ts));
    t.ok(4258, near(0.5, ink(&r), 1600.) && a(&r, 20, 20) == 255);
    let mut path = Path::default();
    for k in 0..800 {
        path.0
            .extend(rect((k % 40) as f32 * 0.5, (k % 13) as f32, 20., 10.).0);
    }
    let s = scene(40, 30, vec![even(path)]);
    let all = render(&s, 40, 30, Matrix::ID, CLEAR, &|| false).unwrap();
    let part = render_limited(&s, 40, 30, Matrix::ID, CLEAR, &|| false, 20000).unwrap();
    t.ok(4259, !all.exhausted && part.exhausted);
    let fit = |r: Rect, n| r.fit(Rect::new(0., 0., n, n), "xMidYMid meet");
    t.eq(
        4260,
        [
            fit(Rect::new(0., 0., 200., 100.), 100.),
            fit(Rect::new(10., 10., 0., 0.), 50.),
        ],
        [
            Matrix(0.5, 0., 0., 0.5, 0., 25.),
            Matrix::translate(-10., -10.),
        ],
    );
    // Each open dash in Rust expands to a separate butt-capped polygon.
    let dashed = outline(
        &line(0., 0., 100., 0.),
        &Pen {
            dash: [10., 10.].into(),
            ..pen(1.)
        },
    );
    t.eq(
        4261,
        dashed
            .0
            .iter()
            .filter(|c| matches!(c, Verb::Move(_)))
            .count(),
        5,
    );
    let c = circle(0., 0., 50.).contours(0.05).unwrap();
    t.ok(4262,matches!(c.as_slice(),[c] if c.closed&&c.points.len()>16&&c.points.iter().all(|p|(49.9..=50.05).contains(&p.length()))));
    let empty = scene(1, 1, vec![]);
    let refused = |w, h| render(&empty, w, h, Matrix::ID, CLEAR, &|| false).err();
    t.eq(
        4263,
        refused(100000, 100000),
        Some("Invalid vector image dimensions"),
    );
    t.eq(
        4264,
        refused(0, 10),
        Some("Invalid vector image dimensions"),
    );
    let deep = (0..200).fold(fill(full(4.)), |child, _| {
        Node::group([child, fill(full(1.))]).alpha(0.99)
    });
    let r = output(8, 8, vec![deep]);
    t.ok(4266, r.skipped > 0 && ink(&r.image) > 0.);
    let r = output(
        10,
        10,
        vec![
            fill(poly(&[(f32::NAN, 1.), (5., 5.), (1., 9.)], false)),
            fill(poly(&[(1., 1.), (f32::INFINITY, 5.), (1., 9.)], false)),
            fill(poly(&[(f32::MAX, 1.), (5., 5.), (1., 9.)], false)),
        ],
    );
    t.eq(4267, (ink(&r.image), r.skipped), (0., 3));
    let checker = bitmap(4, 4, |x, y| [BLACK, WHITE][(x + y) % 2]);
    let linear = Brush::Gradient(Arc::new(Gradient {
        transform: Matrix::scale(0., 0.),
        kind: GradientKind::Linear(p(0., 0.), p(1., 0.)),
        spread: Spread::Pad,
        stops: [(0., BLACK), (1., WHITE)].into(),
    }));
    let r = img(
        10,
        10,
        vec![
            fill(full(5.)).at(Matrix(0., 0., 0., 0., 5., 5.)),
            Node::new(Kind::Image(checker, true)).at(Matrix(1., 2., 2., 4., 0., 0.)),
            Node::fill(full(5.), linear),
        ],
    );
    t.eq(4268, ink(&r), 0.);
    let huge = poly(
        &[(-1e11, -1e11), (1e11, -1e11), (1e11, 10.), (-1e11, 10.)],
        true,
    );
    t.eq(4269, ink(&single(20, 20, fill(huge))), 200.);
}

// SVG and document tests need the identities the raster cache actually
// uses. Keep access to the private glyph hint in this test-only module.
pub(crate) fn glyph_identity(node: &Node) -> Option<(&std::sync::Arc<font::Face>, usize)> {
    node.glyph.as_ref().map(|g| (&g.face, g.id))
}

// Count the actual edges emitted by the bounded stroke expander. This
// catches dashed paths whose source contains only a single line segment.
pub(crate) fn stroke_edges(node: &Node) -> Option<usize> {
    let Kind::Stroke(path, _, pen) = &node.op else {
        return None;
    };
    let mut count = 0;
    stroke::expand(&path.contours(0.1)?, node.m, pen, |_, _| count += 1)?;
    Some(count)
}
