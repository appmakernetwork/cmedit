//! Numerical examples adapted from CMeDit RasterSpec and Geom.
use cmedit_rs::{formats::image::Image, vector::*};
const BLACK: Pixel = [0, 0, 0, 255];
fn paint(w: usize, h: usize, items: Vec<Node>) -> Image {
    let output = render(
        &Scene::new(w as f32, h as f32, items),
        w,
        h,
        Matrix::ID,
        [0; 4],
        &|| false,
    )
    .unwrap();
    assert!(!output.exhausted);
    assert_eq!(output.skipped, 0);
    output.image
}
fn area(i: &Image) -> f32 {
    i.pixels.iter().map(|p| p[3] as u64).sum::<u64>() as f32 / 255.
}
fn alpha(i: &Image, x: usize, y: usize) -> u8 {
    i.pixels[y * i.width + x][3]
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Path {
    Path::rect(Rect::new(x, y, w, h))
}
#[test]
fn matrix_composition_inverse_and_viewbox() {
    let m = Matrix::translate(50., -5.) * Matrix::scale(4., 2.);
    let p = Point::new(1., 3.);
    assert_eq!(m.map(p), Point::new(54., 1.));
    assert_eq!(m.inverse().unwrap().map(m.map(p)), p);
    assert!(Matrix::scale(1., 0.).inverse().is_none());
    let view = Rect::new(10., 20., 100., 50.);
    let fit = view.fit(Rect::new(0., 0., 200., 200.), "xMidYMid meet");
    assert_eq!(view.map(fit), Rect::new(0., 50., 200., 100.));
    let mut path = Path::default();
    path.mov(Point::default());
    path.cubic(Point::new(0., 8.), Point::new(5., 8.), Point::new(5., 0.));
    assert_eq!(path.bounds(), Some(Rect::new(0., 0., 5., 6.)));
}
#[test]
fn subpixel_coverage_and_offscreen_winding() {
    let im = paint(
        64,
        64,
        vec![Node::fill(rect(10.25, 10.5, 20.5, 30.25), BLACK)],
    );
    assert!((area(&im) - 20.5 * 30.25).abs() < 0.3);
    for (x, y, a) in [
        (10, 20, 191),
        (10, 10, 96),
        (20, 20, 255),
        (30, 20, 191),
        (9, 20, 0),
        (31, 20, 0),
        (20, 40, 191),
    ] {
        assert_eq!(alpha(&im, x, y), a)
    }
    assert_eq!(
        area(&paint(
            20,
            20,
            vec![Node::fill(rect(-100., -50., 300., 400.), BLACK)]
        )),
        400.
    );
    assert_eq!(
        area(&paint(
            20,
            20,
            vec![Node::fill(rect(-30., 2., 40., 10.), BLACK)]
        )),
        100.
    );
    for (r, tol) in [(3., 0.01), (20., 0.005)] {
        let circle = Node::fill(Path::ellipse(Point::new(32., 32.), r, r), BLACK);
        let ratio = area(&paint(64, 64, vec![circle])) / (r * r * std::f32::consts::PI);
        assert!((ratio - 1.).abs() < tol, "{r}: {ratio}")
    }
}
#[test]
fn nonzero_even_odd_and_opacity_groups() {
    let mut path = rect(5., 5., 20., 20.);
    path.0.extend(rect(15., 15., 20., 20.).0);
    let nz = Node::fill(path.clone(), BLACK);
    let eo = Node::new(Kind::Fill(path.into(), BLACK.into(), Rule::EvenOdd));
    assert_eq!(area(&paint(40, 40, vec![nz])), 700.);
    assert_eq!(area(&paint(40, 40, vec![eo])), 600.);
    let shape = Node::fill(rect(5., 5., 20., 20.), BLACK);
    let im = paint(
        40,
        40,
        vec![Node::group(vec![shape.clone(), shape.at(Matrix::translate(10., 10.))]).alpha(0.5)],
    );
    assert_eq!(alpha(&im, 20, 20), 128);
    assert_eq!(alpha(&im, 6, 6), 128)
}
#[test]
fn thin_rules_keep_their_dash_spacing_under_stroke_adjustment() {
    let horizontal = |scale, adjust, fixed| {
        let pen = Pen {
            width: 0.25,
            dash: [3., 2.].into(),
            adjust,
            fixed,
            ..Default::default()
        };
        let path = Path::polygon(&[Point::new(0., 0.), Point::new(10., 0.)], false);
        let position = Matrix::translate(0., 4.5) * Matrix::scale(scale, scale);
        paint(
            90,
            10,
            vec![Node::new(Kind::Stroke(path.into(), BLACK.into(), pen.into())).at(position)],
        )
    };
    let thin = horizontal(2., true, false);
    assert_eq!(area(&thin), 12.);
    assert_eq!(alpha(&thin, 4, 4), 255);
    assert_eq!(alpha(&thin, 7, 4), 0);
    assert_eq!(alpha(&thin, 10, 4), 255);
    assert!((area(&horizontal(2., false, false)) - 6.).abs() < 0.1);
    assert!((area(&horizontal(2., false, true)) - 3.).abs() < 0.1);
    // Once the requested width exceeds one pixel, it scales normally.
    assert!((area(&horizontal(8., true, false)) - 96.).abs() < 0.3);
}

#[test]
fn dash_phase_and_odd_lists() {
    let apply = |dash: Vec<f32>, offset| {
        let pen = Pen {
            width: 2.,
            dash: dash.into(),
            offset,
            ..Default::default()
        };
        let p = Path::polygon(&[Point::new(0., 10.), Point::new(100., 10.)], false);
        paint(
            100,
            20,
            vec![Node::new(Kind::Stroke(p.into(), BLACK.into(), pen.into()))],
        )
    };
    for dash in [vec![10.], vec![10., 10.]] {
        let im = apply(dash, 0.);
        assert_eq!(area(&im), 100.);
        assert_eq!(alpha(&im, 5, 10), 255);
        assert_eq!(alpha(&im, 15, 10), 0)
    }
    let im = apply(vec![10., 10.], 5.);
    assert_eq!(alpha(&im, 2, 10), 255);
    assert_eq!(alpha(&im, 7, 10), 0);
    assert_eq!(alpha(&im, 16, 10), 255);
    for d in [vec![5., -1.], vec![0., 0.]] {
        assert_eq!(area(&apply(d, 0.)), 200.)
    }
}
#[test]
fn clipping_luminance_masks_and_repeat_gradients() {
    let gradient = Gradient {
        kind: GradientKind::Linear(Point::default(), Point::new(10., 0.)),
        transform: Matrix::ID,
        spread: Spread::Repeat,
        stops: vec![(0., BLACK), (1., [255; 4])].into(),
    };
    let mut group = Group {
        children: vec![Node::fill(
            rect(0., 0., 32., 32.),
            Brush::Gradient(gradient.into()),
        )]
        .into(),
        clip: Some(vec![Node::fill(rect(2., 2., 15., 8.), BLACK)].into()),
        ..Default::default()
    };
    let im = paint(32, 32, vec![Node::new(Kind::Group(group.clone()))]);
    assert_eq!(area(&im), 120.);
    assert_eq!(im.pixels[3 * 32 + 2], im.pixels[3 * 32 + 12]);
    group.mask = Some((
        vec![Node::fill(rect(0., 0., 5., 32.), [255; 4])].into(),
        true,
    ));
    let im = paint(32, 32, vec![Node::new(Kind::Group(group))]);
    assert_eq!(area(&im), 24.);
}
#[test]
fn rejects_excess_and_honours_cancellation() {
    let scene = Scene::new(12., 12., vec![Node::fill(rect(1., 1., 9., 8.), BLACK)]);
    assert!(render(&scene, 65536, 65536, Matrix::ID, BLACK, &|| false).is_err());
    assert!(render(&scene, 12, 12, Matrix::ID, BLACK, &|| true).is_err());
    let mut counter = 0;
    for value in [0., 1., 1e-25, 1e25, f32::INFINITY, f32::NAN] {
        let m = Matrix::translate(value, 1.) * Matrix::scale(value, 5.);
        let layers = vec![Node::fill(rect(value, -10., 50., value), BLACK).at(m)];
        let _ = paint(12, 12, layers);
        counter += 1
    }
    assert_eq!(counter, 6)
}

#[test]
fn cropped_nearly_quadratic_cubic_keeps_its_apex() {
    let p = cmedit_rs::formats::svg::path::data("M11.88 2.081 c2.771-2.773 7.267-2.773 10.041 0");
    assert!(p.bounds().unwrap().y.abs() < 0.01);
}

#[test]
fn mesh_fractional_edges_and_shared_diagonals_composite_once() {
    let rect = |a, b, c, d| {
        // Deliberately use opposite winding and a shared diagonal.
        Node::new(Kind::Mesh(
            vec![
                Triangle {
                    points: [a, b, c],
                    colors: [BLACK; 3],
                },
                Triangle {
                    points: [c, d, b],
                    colors: [BLACK; 3],
                },
            ]
            .into(),
        ))
        .alpha(0.5)
    };
    let frac = paint(
        2,
        2,
        vec![rect(
            Point::new(0.25, 0.25),
            Point::new(1.75, 0.25),
            Point::new(0.25, 1.75),
            Point::new(1.75, 1.75),
        )],
    );
    assert!(frac.pixels.iter().all(|p| p[3] == 72));
    // Span a band boundary with a diagonal that crosses pixel centres.
    let full = paint(
        512,
        512,
        vec![rect(
            Point::new(0., 0.),
            Point::new(512., 0.),
            Point::new(0., 512.),
            Point::new(512., 512.),
        )],
    );
    assert!(full.pixels.iter().all(|p| p[3] == 128));
}

#[test]
fn thin_mesh_triangle_preserves_coverage_without_a_center_sample() {
    let tri = Triangle {
        points: [Point::new(0., 0.), Point::new(4., 0.), Point::new(0., 0.25)],
        colors: [BLACK; 3],
    };
    let image = paint(4, 1, vec![Node::new(Kind::Mesh(vec![tri].into()))]);
    assert!((area(&image) - 0.5).abs() < 0.004);
    assert_eq!(
        image.pixels.iter().map(|p| p[3]).collect::<Vec<_>>(),
        [56, 40, 24, 8]
    );
}

#[test]
fn fractional_mesh_grid_keeps_the_area_of_its_union() {
    let mut grid = vec![];
    for i in 0..20 {
        for j in 0..20 {
            let x = 2. * i as f32 + 0.3;
            let y = 2. * j as f32 + 0.7;
            let [a, b, c, d] = Rect::new(x, y, 2., 2.).corners();
            for points in [[a, b, d], [b, c, d]] {
                grid.push(Triangle {
                    points,
                    colors: [BLACK; 3],
                });
            }
        }
    }
    let image = paint(44, 44, vec![Node::new(Kind::Mesh(grid.into()))]);
    assert!((area(&image) - 1600.).abs() < 0.5);
    assert_eq!(alpha(&image, 20, 20), 255);
}

fn bitmap(w: usize, h: usize, f: impl Fn(usize, usize) -> Pixel) -> std::sync::Arc<Image> {
    let mut src = paint(w, h, vec![]);
    for (i, p) in src.pixels.iter_mut().enumerate() {
        *p = f(i % w, i / w);
    }
    std::sync::Arc::new(src)
}

#[test]
fn minified_images_average_fractional_spans_in_premultiplied_colour() {
    let check = |w, h, src| {
        paint(
            w,
            h,
            vec![Node::new(Kind::Image(src, false)).at(Matrix::scale(w as f32, h as f32))],
        )
    };
    let stripes = bitmap(9, 9, |x, _| if x % 3 == 0 { [255; 4] } else { BLACK });
    assert!(
        check(3, 3, stripes)
            .pixels
            .iter()
            .all(|p| *p == [85, 85, 85, 255])
    );
    let rows = bitmap(1, 3, |_, y| if y == 1 { BLACK } else { [255; 4] });
    assert_eq!(check(1, 2, rows).pixels, [[170, 170, 170, 255]; 2]);
    let mask = bitmap(3, 1, |x, _| {
        if x == 1 {
            [255, 0, 0, 0]
        } else {
            [0, 0, 255, 255]
        }
    });
    assert_eq!(check(2, 1, mask).pixels, [[0, 0, 255, 170]; 2]);
}

#[test]
fn a_minified_crop_matches_the_same_region_of_a_full_render() {
    let src = bitmap(733, 451, |x, y| {
        [x as u8, y as u8, (x + y) as u8, ((2 * x + y) % 256) as u8]
    });
    for m in [
        Matrix(201.5, 0., 0., 119.25, 0.5, 0.),
        Matrix(160., 41., -28., 80., 29., 3.),
    ] {
        let picture = Node::new(Kind::Image(src.clone(), true)).at(m);
        let full = paint(240, 140, vec![picture.clone()]);
        let crop = paint(74, 42, vec![picture.at(Matrix::translate(-61., -43.))]);
        for y in 0..42 {
            for x in 0..74 {
                let a = full.pixels[(y + 43) * 240 + x + 61];
                let b = crop.pixels[y * 74 + x];
                assert!(
                    a.iter().zip(b).all(|(&p, q)| p.abs_diff(q) <= 1),
                    "{m:?} {x},{y} {a:?} {b:?}"
                );
            }
        }
    }
}

#[test]
fn image_coverage_is_geometric_and_magnification_respects_interpolation() {
    let bw = bitmap(2, 1, |x, _| if x == 0 { BLACK } else { [255; 4] });
    let draw = |smooth, m| {
        paint(
            20,
            20,
            vec![Node::new(Kind::Image(bw.clone(), smooth)).at(m)],
        )
    };
    let sharp = draw(false, Matrix::scale(20., 20.));
    assert_eq!(sharp.pixels[9], BLACK);
    assert_eq!(sharp.pixels[10], [255; 4]);
    let smooth = draw(true, Matrix::scale(20., 20.));
    assert!((100..130).contains(&smooth.pixels[9][0]));
    for m in [
        Matrix(10., 0., 0., 7., 1.25, 1.5),
        Matrix(9., 2., -3., 6., 4., 1.),
    ] {
        let image = draw(false, m);
        assert!((area(&image) - m.det().abs()).abs() < 0.15);
    }
}

fn stroke_image(path: Path, pen: Pen) -> Image {
    paint(
        100,
        80,
        vec![Node::new(Kind::Stroke(
            path.into(),
            BLACK.into(),
            pen.into(),
        ))],
    )
}

#[test]
fn a_dash_crossing_the_close_point_has_a_miter_join() {
    let make = |dash: Vec<f32>, offset| {
        stroke_image(
            rect(20., 20., 40., 40.),
            Pen {
                width: 4.,
                dash: dash.into(),
                offset,
                ..Pen::default()
            },
        )
    };
    let im = make(vec![50., 10.], 40.);
    assert_eq!(alpha(&im, 18, 18), 255);
    assert_eq!(alpha(&im, 19, 19), 255);
    assert_eq!(alpha(&im, 35, 20), 0);
    let full = make(vec![], 0.);
    assert_eq!(make(vec![200., 2.], 0.).pixels, full.pixels);
    assert_eq!(make(vec![0.0001, 0.0001], 0.).pixels, full.pixels);
}

#[test]
fn round_zero_length_dashes_are_dots_including_the_start_excluding_the_end() {
    let path = Path::polygon(&[Point::new(10., 10.), Point::new(90., 10.)], false);
    let dot = |offset| {
        stroke_image(
            path.clone(),
            Pen {
                cap: Cap::Round,
                width: 6.,
                dash: [0., 20.].into(),
                offset,
                ..Default::default()
            },
        )
    };
    let image = dot(0.);
    let wanted = 4. * std::f32::consts::PI * 9.;
    assert!((area(&image) - wanted).abs() / wanted < 0.03);
    for x in [10, 30, 50, 70] {
        assert_eq!(alpha(&image, x, 10), 255)
    }
    assert_eq!(alpha(&image, 90, 10), 0);
    assert_eq!(alpha(&dot(-5.), 15, 10), 255);
}

#[test]
fn zero_length_strokes_keep_their_caps_but_a_moveto_has_none() {
    let path = |commands, cap| {
        stroke_image(
            Path(commands),
            Pen {
                width: 10.,
                cap,
                ..Default::default()
            },
        )
    };
    let p = Point::new(20., 20.);
    let point = vec![Verb::Move(p), Verb::Line(p)];
    assert_eq!(area(&path(vec![Verb::Move(p)], Cap::Round)), 0.);
    assert_eq!(area(&path(point.clone(), Cap::Butt)), 0.);
    assert_eq!(area(&path(point.clone(), Cap::Square)), 100.);
    let dot = path(point, Cap::Round);
    assert!((area(&dot) - std::f32::consts::PI * 25.).abs() < 1.57);
    assert_eq!(
        dot.pixels,
        path(vec![Verb::Move(p), Verb::Close], Cap::Round).pixels
    );
}

#[test]
fn elliptical_paths_begin_on_the_right_and_advance_clockwise() {
    let e = Path::ellipse(Point::new(35., 19.), 20., 15.);
    assert_eq!(e.0[0], Verb::Move(Point::new(55., 19.)));
    let Verb::Cubic(_, _, p) = e.0[1] else {
        panic!("ellipse needs an arc")
    };
    assert_eq!(p, Point::new(35., 34.));
    assert_eq!(e.0.last(), Some(&Verb::Close));
    let im = stroke_image(
        e,
        Pen {
            width: 3.,
            dash: [8., 1000.].into(),
            ..Default::default()
        },
    );
    assert_eq!(alpha(&im, 54, 21), 255);
    assert_eq!(alpha(&im, 35, 4), 0);
}
