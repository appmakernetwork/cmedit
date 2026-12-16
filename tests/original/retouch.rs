//! ImageRetouchSpec. Exercise the same stroke queue, tiled live preview,
//! mask, source sampling, solver and reversible edits as the image editor.
//! A source offset is relative to the start in source pixels. Haskell's
//! Brush takes a radius while Rust's toolbar shows a diameter.
use super::{
    Edits, Image, Live, MAX_DOMAIN, MAX_PATCH, Mask, Patch, Picture, Pixel, Pixels, Point, Rect,
    Shape, Stroke, Tip, Tool, area,
};
use crate::original::{
    Checks,
    encode::{make, solid},
};
use Point as P;
use Tool::{Clone, Heal};
type Result<T> = std::result::Result<T, &'static str>;
fn tip(r: f64, h: f64) -> Tip {
    Tip {
        diameter: 2. * r,
        hardness: h,
    }
}
fn stroke(brush: Tip, points: &[Point], tool: Tool, off: Option<Point>) -> Result<Stroke> {
    let mut p = Picture {
        source: off.map(|_| Point::default()),
        source_offset: off,
        ..Default::default()
    };
    p.queue_stroke(Shape {
        tool,
        style: Default::default(),
        points: points.to_vec(),
        text: String::new(),
    })?;
    let mut s = p.strokes.pop_front().unwrap();
    s.tip = brush;
    Ok(s)
}
fn clone_at(brush: Tip, points: &[Point], off: Point) -> Stroke {
    stroke(brush, points, Clone, Some(off)).unwrap()
}
fn heal_at(brush: Tip, points: &[Point], off: Option<Point>) -> Stroke {
    stroke(brush, points, Heal, off).unwrap()
}
fn mask(img: &Image, s: &Stroke) -> Result<Option<Mask>> {
    s.area(img)?
        .map(|rect| Mask::rasterize(rect, s.tip, &s.shape.points, &|| false))
        .transpose()
}
fn edits(img: &Image, s: &Stroke) -> Result<Option<Edits>> {
    s.run(img, &[], &|| false).map(|out| out.map(|a| a.edits))
}
fn edited(img: &Image, s: &Stroke) -> Result<Image> {
    let mut out = img.clone();
    edits(img, s)?.ok_or("empty")?.swap(&mut out)?;
    Ok(out)
}
fn pixel(img: &Image, x: usize, y: usize) -> Pixel {
    img.pixels[y * img.width + x]
}
fn pixels(img: &Image) -> impl Iterator<Item = (usize, usize)> {
    let (w, h) = (img.width, img.height);
    (0..h).flat_map(move |y| (0..w).map(move |x| (x, y)))
}
fn extract(img: &Image, rect: Rect) -> Patch {
    let view = Pixels::new(img);
    let mut data = vec![];
    for row in 0..rect.h {
        view.row(rect, row, &mut data)
    }
    Patch {
        x: rect.x,
        y: rect.y,
        width: rect.w,
        data,
    }
}
fn basics(t: &mut Checks) {
    let dst = P::new(30., 5.);
    let source = P::new(10., 20.);
    let p = Picture {
        source: Some(source),
        ..Default::default()
    };
    let off = p.retouch_offset(dst).unwrap();
    t.eq(6195, off, P::new(-20., 15.));
    // The shifted 1×1 sampling rectangle gives the source pixel.
    let from = |d| {
        super::sample::Offset::new(d).shifted(
            Rect {
                x: 30,
                y: 5,
                w: 1,
                h: 1,
            },
            (64, 64),
        )
    };
    t.eq(
        6196,
        from(off),
        Rect {
            x: 10,
            y: 20,
            w: 1,
            h: 1,
        },
    );
    for (id, tool, offset) in [
        (6197, Clone, Some(off)),
        (6198, Heal, Some(off)),
        (6199, Heal, None),
    ] {
        let s = stroke(tip(3., 0.55), &[dst], tool, offset).unwrap();
        t.eq(
            id,
            s.offset.map(from),
            offset.map(|_| Rect {
                x: 10,
                y: 20,
                w: 1,
                h: 1,
            }),
        );
    }
    let img = solid(32, 32, [0; 4]);
    let dab = |r, h| {
        mask(
            &img,
            &clone_at(tip(r, h), &[P::new(16.5, 16.5)], Point::default()),
        )
        .unwrap()
        .unwrap()
    };
    let m = dab(5., 1.);
    t.ok(
        6200,
        !m.coverage.is_empty() && m.coverage.iter().any(|&c| c != 0),
    );
    t.eq(6201, m.at(16, 16), 255);
    t.eq(6202, (m.at(19, 16), m.at(16, 13)), (255, 255));
    t.eq(6203, (m.at(25, 16), m.at(16, 25)), (0, 0));
    let soft = dab(8., 0.);
    let v = [16, 19, 22, 26].map(|x| soft.at(x, 16));
    t.ok(
        6204,
        v[0] == 255 && v[3] == 0 && v.windows(2).all(|p| p[0] > p[1]),
    );
    let m = mask(
        &img,
        &clone_at(
            tip(2.5, 1.),
            &[P::new(6.5, 16.5), P::new(24.5, 16.5)],
            P::default(),
        ),
    )
    .unwrap()
    .unwrap();
    t.eq(
        6205,
        [m.at(6, 16), m.at(15, 16), m.at(24, 16), m.at(15, 22)],
        [255, 255, 255, 0],
    );
    let outside = |x| clone_at(tip(3., 1.), &[P::new(x, x)], P::default());
    t.ok(6206, matches!(mask(&img, &outside(-50.)), Ok(None)));
    t.ok(
        6207,
        matches!(
            edits(&solid(16, 16, [10, 20, 30, 255]), &outside(100.)),
            Ok(None)
        ),
    );
}
// Advance the visible stroke one point at a time. Any uncovered pixel
// in the sparse preview comes from the original image.
fn preview(img: &Image, mut s: Stroke) -> bool {
    let Ok(out) = edited(img, &s) else {
        return false;
    };
    let points = std::mem::take(&mut s.shape.points);
    let mut p = Picture {
        editing: true,
        ..Default::default()
    };
    p.strokes.push_back(s);
    let mut live = None;
    for point in points {
        p.strokes.back_mut().unwrap().shape.points.push(point);
        Live::sync(&mut live, 1, Some((img, &p)));
    }
    live.is_some_and(|l| {
        pixels(img)
            .all(|(x, y)| l.pixel(x, y).unwrap_or_else(|| pixel(img, x, y)) == pixel(&out, x, y))
    })
}
fn clone_tests(t: &mut Checks) {
    let img = make(48, 48, |x, y| {
        [(x * 5) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255]
    });
    let s = clone_at(tip(6., 1.), &[P::new(32.5, 32.5)], P::new(-20., -20.));
    let m = mask(&img, &s).unwrap().unwrap();
    let out = edited(&img, &s).unwrap();
    let mut full = pixels(&img).filter(|&(x, y)| m.at(x, y) == 255).peekable();
    t.ok(
        6208,
        full.peek().is_some()
            && full.all(|(x, y)| pixel(&out, x, y) == pixel(&img, x - 20, y - 20)),
    );
    t.ok(
        6209,
        pixels(&img).all(|(x, y)| m.at(x, y) != 0 || pixel(&out, x, y) == pixel(&img, x, y)),
    );
    t.ok(6210, preview(&img, s));
    let red = [250, 0, 0, 255];
    let blue = [0, 0, 250, 255];
    let split = make(48, 32, |x, _| if x < 24 { red } else { blue });
    let s = clone_at(
        tip(4., 1.),
        &[P::new(20.5, 16.5), P::new(38.5, 16.5)],
        P::new(-8., 0.),
    );
    let out = edited(&split, &s).unwrap();
    t.eq(
        6211,
        (pixel(&out, 26, 16), pixel(&out, 34, 16)),
        (red, blue),
    );
    let border = make(24, 24, |x, y| match (x, y) {
        (0, 0) => [11, 22, 33, 255],
        (0, _) => [44, 55, 66, 255],
        _ => [200, 200, 200, 255],
    });
    let at = |img: &Image, d| {
        pixel(
            &edited(img, &clone_at(tip(3., 1.), &[P::new(12.5, 12.5)], d)).unwrap(),
            12,
            12,
        )
    };
    t.eq(6212, at(&border, P::new(-50., -50.)), [11, 22, 33, 255]);
    let stripes = make(24, 24, |x, _| {
        let v = if x % 2 == 0 { 0 } else { 200 };
        [v, v, v, 255]
    });
    t.eq(6213, at(&stripes, P::new(0.5, 0.)), [100, 100, 100, 255]);
    let alpha = make(
        32,
        32,
        |x, _| if x < 16 { [255, 0, 0, 255] } else { [0; 4] },
    );
    let s = clone_at(tip(5., 0.), &[P::new(24.5, 16.5)], P::new(-16., 0.));
    t.ok(
        6214,
        matches!(
            pixel(&edited(&alpha, &s).unwrap(), 26, 16),
            [255, 0, 0, 1..=254]
        ),
    );
}
fn patches(t: &mut Checks) {
    let img = make(40, 40, |x, y| {
        [(x * 6) as u8, (y * 6) as u8, (x * 3 + y * 2) as u8, 255]
    });
    let off = Some(P::new(-12., -12.));
    for (id, op, off) in [(6215, Clone, off), (6217, Heal, off), (6219, Heal, None)] {
        let s = stroke(
            tip(6., 0.5),
            &[P::new(24.5, 24.5), P::new(28.5, 26.5)],
            op,
            off,
        )
        .unwrap();
        let mut delta = edits(&img, &s).unwrap().unwrap();
        let mut out = img.clone();
        delta.swap(&mut out).unwrap();
        let first = out.pixels.clone();
        delta.swap(&mut out).unwrap();
        t.ok(id, out.pixels == img.pixels);
        delta.swap(&mut out).unwrap();
        t.ok(id + 1, out.pixels == first);
    }
    let patch = extract(
        &img,
        Rect {
            x: 5,
            y: 6,
            w: 10,
            h: 12,
        },
    );
    let mut same = img.clone();
    t.ok(
        6221,
        Edits::Rectangle(patch).swap(&mut same).is_ok() && same.pixels == img.pixels,
    );
}
pub(crate) fn run(t: &mut Checks) {
    basics(t);
    clone_tests(t);
    patches(t);
    healing(t);
    spot(t);
    rejections(t);
    limits(t);
    windows(t);
    presented::run(t);
}

// Inclusive region, RGB only, as in regionRgbMae and regionRgbMaxErr.
fn errors(a: &Image, b: &Image, (x0, y0, x1, y1): (usize, usize, usize, usize)) -> (f64, u8) {
    let mut sum = 0usize;
    let mut max = 0;
    for y in y0..=y1 {
        for x in x0..=x1 {
            for i in 0..3 {
                let d = pixel(a, x, y)[i].abs_diff(pixel(b, x, y)[i]);
                sum += d as usize;
                max = max.max(d);
            }
        }
    }
    (sum as f64 / ((x1 - x0 + 1) * (y1 - y0 + 1) * 3) as f64, max)
}
fn healing(t: &mut Checks) {
    let heal =
        |img: &Image, brush, at, offset| edited(img, &heal_at(brush, &[at], Some(offset))).unwrap();
    let flat = make(48, 48, |x, _| {
        if x < 24 {
            [40, 200, 60, 255]
        } else {
            [200, 80, 180, 255]
        }
    });
    for (id, h) in [(6222, 1.), (6226, 0.)] {
        let other = heal(&flat, tip(7., h), P::new(36.5, 24.5), P::new(-24., 0.));
        t.ok(id, errors(&flat, &other, (0, 0, 47, 47)).1 <= 1);
    }
    let grad = make(64, 48, |x, y| {
        if x < 22 {
            [100, 100, 100, 255]
        } else {
            [
                (40 + (x - 22) * 4) as u8,
                (30 + y * 4) as u8,
                (50 + (x - 22) * 2 + y * 2) as u8,
                255,
            ]
        }
    });
    let center = P::new(44.5, 24.5);
    let out = heal(&grad, tip(8., 1.), center, P::new(-34., 0.));
    let (mean, peak) = errors(&grad, &out, (35, 15, 53, 33));
    t.ok(6223, mean < 0.5 && peak <= 2);
    let out = heal(&grad, tip(7., 1.), center, P::new(-33.5, 0.25));
    t.ok(6227, errors(&grad, &out, (36, 16, 52, 32)).1 <= 2);
    let bump = |x: i32, y: i32| {
        if x * x + y * y < 16 {
            (30. * (x as f64 * 1.2).cos() * (y as f64 * 1.2).cos()).round_ties_even() as i32
        } else {
            0
        }
    };
    let texture = make(64, 48, |x, y| {
        if x < 32 {
            let z = (60 + bump(x as i32 - 16, y as i32 - 24)) as u8;
            [z, z, z, 255]
        } else {
            [180, 120, 90, 255]
        }
    });
    let want = make(64, 48, |x, y| {
        if x < 32 {
            pixel(&texture, x, y)
        } else {
            let z = bump(x as i32 - 48, y as i32 - 24);
            [(180 + z) as u8, (120 + z) as u8, (90 + z) as u8, 255]
        }
    });
    let out = heal(&texture, tip(9., 1.), P::new(48.5, 24.5), P::new(-32., 0.));
    let [r, g, b, _] = pixel(&out, 48, 24);
    t.ok(
        6224,
        errors(&want, &out, (42, 18, 54, 30)).0 < 1.5
            && r.abs_diff(210) <= 3
            && g.abs_diff(150) <= 3
            && b.abs_diff(120) <= 3,
    );
    let alpha = make(32, 32, |x, _| {
        if x < 16 {
            [100, 100, 100, 255]
        } else {
            [180, 140, 100, 123]
        }
    });
    let out = heal(&alpha, tip(4., 1.), P::new(24.5, 16.5), P::new(-16., 0.));
    t.eq(6225, pixel(&out, 24, 16)[3], 123);
    let border = make(32, 32, |x, _| {
        if x < 16 {
            [170, 120, 80, 255]
        } else {
            [50, 50, 50, 255]
        }
    });
    let out = heal(&border, tip(4., 1.), P::new(1.5, 1.5), P::new(20., 10.));
    t.ok(6228, errors(&border, &out, (0, 0, 8, 8)).1 <= 1);
}
fn spot(t: &mut Checks) {
    let stain = |img: &Image, x0: usize, c| {
        make(img.width, img.height, |x, y| {
            if x.abs_diff(x0).pow(2) + y.abs_diff(x0).pow(2) <= 16 {
                c
            } else {
                pixel(img, x, y)
            }
        })
    };
    let clean = make(64, 64, |x, y| {
        [
            (40 + x * 3) as u8,
            (30 + y * 3) as u8,
            (60 + x + y) as u8,
            255,
        ]
    });
    let blemish = stain(&clean, 32, [255, 10, 200, 255]);
    let spot = heal_at(tip(6., 1.), &[P::new(32.5, 32.5)], None);
    let out = edited(&blemish, &spot).unwrap();
    let err = |i| errors(&clean, i, (26, 26, 38, 38)).0;
    t.ok(
        6229,
        err(&blemish) > 20. && err(&out) < 1.5 && err(&out) < err(&blemish) * 0.1,
    );
    let periodic = make(64, 64, |x, y| {
        let k = std::f64::consts::TAU / 12.;
        let a = (35. * (x as f64 * k).sin()).round_ties_even() as i32;
        let b = (25. * (y as f64 * k).cos()).round_ties_even() as i32;
        [(130 + a + b) as u8, (120 + a) as u8, (110 + b) as u8, 255]
    });
    let green = stain(&periodic, 32, [10, 250, 10, 255]);
    let out = edited(&green, &spot).unwrap();
    let err = |i| errors(&periodic, i, (24, 24, 40, 40)).0;
    t.ok(
        6230,
        err(&green) > 15. && err(&out) < 3. && err(&out) < err(&green) * 0.2,
    );
    let flat = solid(16, 16, [140, 160, 180, 255]);
    let tiny = stain(&flat, 8, [0, 0, 0, 255]);
    let s = heal_at(tip(5.5, 1.), &[P::new(8., 8.)], None);
    let m = mask(&tiny, &s).unwrap().unwrap();
    t.ok(
        6231,
        matches!(m.spot_offset(&Pixels::new(&tiny), &|| false), Ok(None)),
    );
    t.ok(
        6232,
        errors(&flat, &edited(&tiny, &s).unwrap(), (0, 0, 15, 15)).0 < 1.,
    );
}

fn rejections(t: &mut Checks) {
    let good = solid(16, 16, [100, 100, 100, 255]);
    let pt = P::new(8., 8.);
    let zero = P::default();
    let brush = tip(3., 0.5);
    let rect = Rect {
        x: 0,
        y: 0,
        w: 16,
        h: 16,
    };
    t.ok(6233, Mask::rasterize(rect, brush, &[], &|| false).is_err());
    let check = |p: &[Point], tool, b, off| {
        stroke(b, p, tool, off)
            .and_then(|s| edits(&good, &s))
            .is_err()
    };
    t.ok(6234, check(&[], Clone, brush, Some(zero)));
    t.ok(
        6235,
        check(&[P::new(f32::NAN, 5.)], Clone, brush, Some(zero)),
    );
    t.ok(
        6236,
        check(&[P::new(5., f32::INFINITY)], Heal, brush, Some(zero)),
    );
    t.ok(6237, check(&[pt], Clone, brush, Some(P::new(f32::NAN, 0.))));
    t.ok(
        6238,
        check(&[pt], Heal, brush, Some(P::new(0., f32::INFINITY))),
    );
    for (id, b) in [
        (6239, tip(0., 0.5)),
        (6240, tip(-2., 0.5)),
        (6241, tip(513., 0.5)),
        (6242, tip(f64::NAN, 0.5)),
        (6243, tip(3., 1.5)),
        (6244, tip(3., -0.1)),
    ] {
        t.ok(
            id,
            if id <= 6240 {
                check(&[pt], Heal, b, None)
            } else {
                check(&[pt], Clone, b, Some(zero))
            },
        );
    }
    // Keep the original absolute byte indices, padding the final partial
    // pixel. 1..=16 has an unused first byte and spans five RGBA slots.
    for (id, w, h, len, at) in [
        (6245, 16, 16, 11usize, pt),
        (6246, 0, 16, 0, pt),
        (6247, 2, 2, 17, P::new(1., 1.)),
    ] {
        let mut img = solid(len.div_ceil(4), 1, [0; 4]);
        img.width = w;
        img.height = h;
        t.ok(id, edits(&img, &clone_at(brush, &[at], zero)).is_err());
    }
    for (id, x, y, w, n) in [
        (6248, 14, 14, 4, 16),
        (6249, 0, 0, 2, 1),
        (6250, 0, 0, usize::MAX, 0),
    ] {
        let mut img = good.clone();
        let mut p = Edits::Rectangle(Patch {
            x,
            y,
            width: w,
            data: vec![[0; 4]; n],
        });
        t.ok(id, p.swap(&mut img).is_err() && img.pixels == good.pixels);
    }
    t.ok(
        6251,
        matches!(
            edits(&good, &clone_at(brush, &[P::new(1e30, 1e30)], zero)),
            Ok(None)
        ),
    );
    let big = solid(1400, 1400, [128; 4]);
    let s = heal_at(
        tip(240., 1.),
        &[P::new(200., 200.), P::new(1200., 1200.)],
        Some(zero),
    );
    t.ok(
        6252,
        MAX_DOMAIN < big.pixels.len() && edits(&big, &s).is_err(),
    );
}
fn limits(t: &mut Checks) {
    let img = make(48, 48, |x, y| {
        [
            (x * 7 + y * 3) as u8,
            (x * 3 + y * 11) as u8,
            (x * 5 + y * 5) as u8,
            255,
        ]
    });
    for (id, tool, offset) in [
        (6253, Clone, Some(P::new(-10.5, -8.25))),
        (6254, Heal, Some(P::new(-10., -8.))),
        (6255, Heal, None),
    ] {
        let s = stroke(
            tip(6., 0.4),
            &[P::new(20.5, 20.5), P::new(28.5, 26.5)],
            tool,
            offset,
        )
        .unwrap();
        let first = pair(&img, &s);
        t.ok(id, first.is_some() && first == pair(&img, &s));
    }
    let at = |x| P::new(x, x);
    let b = |r| tip(r, 0.55);
    let tiny = solid(2, 2, [200, 150, 100, 255]);
    t.ok(6256,matches!(edits(&tiny,&heal_at(b(2.),&[at(1.)],None)),Err(e)if e.contains("nothing around it to heal from")));
    let grad = make(8, 8, |x, y| [(x * 20) as u8, (y * 20) as u8, 90, 255]);
    t.ok(
        6257,
        matches!(
            edits(&grad, &heal_at(b(12.), &[at(4.)], Some(P::new(1., 0.)))),
            Ok(Some(_))
        ),
    );
    let big = solid(500, 500, [128; 4]);
    let side = 2 * (210.5f64.ceil() as usize) + 3;
    t.ok(
        6258,
        side * side <= MAX_DOMAIN
            && matches!(
                area(Heal, b(210.), (500, 500), (at(250.), at(250.))),
                Ok(Some(_))
            ),
    );
    t.ok(
        6259,
        [None, Some(P::new(3., 0.))].into_iter().all(|offset| {
            matches!(
                edits(&big, &heal_at(b(210.), &[at(250.)], offset)),
                Ok(Some(_))
            )
        }),
    );
    let huge = solid(1400, 1400, [128; 4]);
    let pts = [at(100.), at(1300.)];
    let s = heal_at(b(100.), &pts, None);
    let failed = edits(&huge, &s);
    t.ok(
        6260,
        area(Heal, s.tip, (1400, 1400), (pts[0], pts[1])).is_err() && failed.is_err(),
    );
    t.ok(6261,matches!(failed,Err(e)if e.contains("Heal strokes are limited")&&!e.contains("maxHealPixels")));
    let huge = solid(2100, 2100, [7; 4]);
    let s = clone_at(b(40.), &[at(10.), at(2090.)], at(1.));
    t.ok(
        6262,
        MAX_PATCH * 8 <= 64 * 1024 * 1024
            && area(Clone, s.tip, (2100, 2100), (at(10.), at(2090.))).is_err()
            && matches!(edits(&huge,&s),Err(e)if e.contains("Clone strokes are limited")),
    );
    t.ok(
        6263,
        matches!(
            area(Clone, s.tip, (2100, 2100), (at(100.), at(900.))),
            Ok(Some(_))
        ),
    );
    let img = make(64, 48, |x, y| {
        [(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8, 255]
    });
    let pts: Vec<_> = (0..=24)
        .map(|i| {
            P::new(
                (10. + i as f64 * 1.7) as f32,
                (12. + 9. * (i as f64 * 0.4).sin()) as f32,
            )
        })
        .collect();
    for (id, d) in [(6264, P::new(-20., 3.)), (6265, P::new(-17.5, 4.25))] {
        t.ok(id, preview(&img, clone_at(b(5.5), &pts, d)));
    }
    let wide = make(900, 160, |x, y| {
        [
            (x % 251) as u8,
            ((x * 3 + y) % 241) as u8,
            (y * 2) as u8,
            255,
        ]
    });
    let long: Vec<_> = (0..=200)
        .map(|i| {
            P::new(
                (30. + i as f64 * 4.1) as f32,
                (80. + 50. * (i as f64 * 0.09).sin()) as f32,
            )
        })
        .collect();
    t.ok(
        6266,
        preview(&wide, clone_at(b(6.), &long, P::new(-21.5, 7.25))),
    );
}

#[derive(PartialEq)]
struct Both {
    rect: Rect,
    before: Vec<Pixel>,
    after: Vec<Pixel>,
}
fn pair(img: &Image, s: &Stroke) -> Option<Both> {
    let Edits::Rectangle(p) = edits(img, s).ok()?? else {
        return None;
    };
    let rect = Rect {
        x: p.x,
        y: p.y,
        w: p.width,
        h: p.data.len() / p.width,
    };
    Some(Both {
        rect,
        before: extract(img, rect).data,
        after: p.data,
    })
}
fn windows(t: &mut Checks) {
    let (w, h) = (64, 48);
    let img = make(w, h, |x, y| {
        [
            (x * 5 + y * 3 + 20) as u8,
            (x * 2 + y * 7 + 40) as u8,
            (x * 11 + y * 2 + 10) as u8,
            255,
        ]
    });
    let a = &[P::new(14., 14.), P::new(20., 18.)][..];
    let b = &[P::new(16., 16.), P::new(22., 18.)][..];
    let dab = &[P::new(10., 10.)][..];
    // Rust keeps the source and destination windows separate. Test
    // their union, including the gap between far-apart sampling areas.
    let footprint = |s: &Stroke| {
        let rect = s.area(&img).ok()??;
        let (dest, src) = s.reads(rect, (w, h));
        let other = src.unwrap_or(dest);
        let x = other.x.min(dest.x);
        let y = other.y.min(dest.y);
        Some(Rect {
            x,
            y,
            w: (other.x + other.w).max(dest.x + dest.w) - x,
            h: (other.y + other.h).max(dest.y + dest.h) - y,
        })
    };
    for (id, tool, r, pts, off) in [
        (6267, Clone, 4., a, Some(P::new(20., 10.))),
        (6268, Clone, 4.5, a, Some(P::new(18.3, 9.7))),
        (
            6269,
            Clone,
            3.,
            &[P::new(30., 24.)][..],
            Some(P::new(1e12, -1e12)),
        ),
        (6270, Heal, 4., b, Some(P::new(20., 10.))),
        (6271, Heal, 4., b, Some(P::new(19.4, 9.6))),
        (6272, Heal, 2., dab, None),
    ] {
        let s = stroke(tip(r, 0.55), pts, tool, off).unwrap();
        let rect = footprint(&s).unwrap();
        let changed = make(w, h, |x, y| {
            let p = pixel(&img, x, y);
            if rect.contains(x, y) {
                p
            } else {
                [255 - p[0], 255 - p[1], 255 - p[2], p[3]]
            }
        });
        let first = pair(&img, &s);
        t.ok(
            id,
            rect.w > 0
                && rect.h > 0
                && first.as_ref().is_some_and(|before| {
                    let p = before.rect;
                    rect.contains(p.x, p.y) && rect.contains(p.x + p.w - 1, p.y + p.h - 1)
                })
                && first == pair(&changed, &s),
        );
    }
    t.ok(
        6273,
        footprint(&heal_at(tip(2., 0.55), dab, None)).is_some_and(|r| r.w < w && r.h < h),
    );
    let s = clone_at(tip(3., 0.55), &[P::new(200., 200.)], P::new(5., 5.));
    t.eq(6274, s.area(&img), Ok(None));
    let good = tip(3., 0.55);
    let pt = &[P::new(5., 5.)][..];
    t.ok(
        6275,
        heal_at(good, pt, None).area(&solid(0, 10, [0; 4])).is_err()
            && heal_at(tip(-1., 0.55), pt, None).area(&img).is_err()
            && stroke(good, &[], Heal, None).is_err()
            && stroke(good, pt, Clone, Some(P::new(f32::NAN, 0.))).is_err(),
    );
    let mut other = solid(w, h, [10, 20, 30, 255]);
    let p = extract(&img, Rect { x: 0, y: 0, w, h });
    t.ok(
        6276,
        Edits::Rectangle(p).swap(&mut other).is_ok() && other.pixels == img.pixels,
    );
}

#[test]
fn refused_undo_preserves_the_patch_and_the_saved_state() {
    let mut img = solid(4, 4, [0; 4]);
    let mut p = Picture::default();
    let patch = Patch {
        x: 3,
        y: 2,
        width: 2,
        data: vec![[255; 4]; 2],
    };
    p.record(
        "Clone",
        crate::picture::Change::Pixels(Edits::Rectangle(patch).into()),
    );
    let old = (p.generation, p.state, p.history.len(), p.retained);
    assert!(p.undo(&mut img, false).contains("does not fit"));
    assert_eq!(old, (p.generation, p.state, p.history.len(), p.retained));
    assert!(p.future.is_empty() && img.pixels.iter().all(|&v| v == [0; 4]));
}

pub(crate) fn queued(p: &Picture) -> Option<(Tool, Option<Point>)> {
    p.strokes.back().map(|s| (s.shape.tool, s.offset))
}

pub(crate) fn stroke_info(p: &Picture) -> Option<(&[Point], f64)> {
    let s = p.strokes.back()?;
    Some((&s.shape.points, s.tip.diameter / 2.))
}

#[path = "presented.rs"]
pub(crate) mod presented;

pub(crate) fn stroke_radius(p: &Picture) -> Option<f64> {
    Some(p.strokes.back()?.tip.radius())
}
