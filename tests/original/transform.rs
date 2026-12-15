//! ImageTransformSpec turns, alpha-aware resampling and worker inputs.
use super::{Image, Picture, Turn, Turn::*, Work, scale, transform::turn};
use crate::original::{
    Checks,
    encode::{dims, make, seeded, solid},
};
const TURNS: [Turn; 5] = [Right, Left, Half, Horizontal, Vertical];
fn exact(a: &Image, b: &Image) -> bool {
    dims(a) == dims(b) && a.kind == b.kind && a.pixels == b.pixels
}
fn turned(t: &mut Checks) {
    let [a, b, c, d, e, f] = [
        [10, 20, 30, 255],
        [40, 50, 60, 200],
        [70, 80, 90, 150],
        [100, 110, 120, 100],
        [130, 140, 150, 50],
        [160, 170, 180, 0],
    ];
    let grid = |w, p: &[[u8; 4]]| make(w, p.len() / w, |x, y| p[y * w + x]);
    let img = grid(3, &[a, b, c, d, e, f]);
    for (i, (mode, (w, arr))) in TURNS
        .into_iter()
        .zip([
            (2, [d, a, e, b, f, c]),
            (2, [c, f, b, e, a, d]),
            (3, [f, e, d, c, b, a]),
            (3, [c, b, a, f, e, d]),
            (3, [d, e, f, a, b, c]),
        ])
        .enumerate()
    {
        let r = turn(&img, mode);
        t.ok(6277 + i, exact(&r, &grid(w, &arr)));
        t.eq(6282 + i, dims(&r), (w, 6 / w));
    }
    let up = [a, b, c, d];
    let down = [d, c, b, a];
    for (i, (src, m, dst, order)) in [
        (1, Right, 4, down),
        (1, Left, 4, up),
        (1, Half, 1, down),
        (1, Horizontal, 1, up),
        (1, Vertical, 1, down),
        (4, Right, 1, up),
        (4, Left, 1, down),
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(
            6287 + i,
            exact(&turn(&grid(src, &up), m), &grid(dst, &order)),
        );
    }
    let one = solid(1, 1, [12, 34, 56, 78]);
    t.ok(6294, TURNS.iter().all(|&m| exact(&one, &turn(&one, m))));
    let img = seeded(41, 37, 0xdeadbeef, true);
    for (i, m) in TURNS.into_iter().enumerate() {
        t.ok(6295 + i, exact(&img, &turn(&turn(&img, m), m.inverse())));
    }
    for (i, (mode, n)) in [(Right, 4), (Left, 4), (Horizontal, 2), (Vertical, 2)]
        .into_iter()
        .enumerate()
    {
        t.ok(
            6300 + i,
            exact(&img, &(0..n).fold(img.clone(), |s, _| turn(&s, mode))),
        );
    }
    let half = turn(&img, Half);
    t.ok(6304, exact(&half, &turn(&turn(&img, Right), Right)));
    t.ok(6305, exact(&half, &turn(&turn(&img, Horizontal), Vertical)));
}
fn resized(t: &mut Checks) {
    let resize = |img: &Image, w, h| scale(img, w, h, &|| false).unwrap();
    for (id, seed, alpha) in [(6306, 0x12345678, false), (6307, 0x87654321, true)] {
        let img = seeded(23, 19, seed, alpha);
        t.ok(id, exact(&img, &resize(&img, 23, 19)))
    }
    let op = [42, 137, 201, 255];
    let al = [200, 100, 50, 128];
    let thin = [90, 140, 190, 255];
    for (id, w, h, x, y, pix) in [
        (6308, 40, 30, 20, 15, op),
        (6309, 40, 30, 13, 11, op),
        (6310, 40, 30, 17, 13, al),
        (6311, 40, 30, 55, 45, op),
        (6312, 40, 30, 55, 45, al),
        (6322, 1, 8, 4, 4, thin),
        (6323, 8, 1, 4, 4, thin),
        (6324, 1, 130, 1, 2, [33, 144, 211, 255]),
        (6325, 1, 130, 1, 2, [33, 144, 211, 160]),
    ] {
        let r = resize(&solid(w, h, pix), x, y);
        t.ok(id, dims(&r) == (x, y) && r.pixels.iter().all(|p| *p == pix));
    }
    let checker = make(64, 64, |x, y| {
        if (x + y) % 2 == 0 {
            [0, 0, 0, 255]
        } else {
            [255; 4]
        }
    });
    let r = resize(&checker, 32, 32);
    let mean = r.pixels.iter().map(|p| p[0] as f64).sum::<f64>() / 1024.;
    t.ok(
        6313,
        dims(&r) == (32, 32)
            && (mean - 127.5).abs() <= 1.
            && (3..=28).all(|y| {
                (3..=28).all(|x| {
                    let [r, g, b, a] = r.pixels[y * 32 + x];
                    r.abs_diff(128) <= 2 && r == g && g == b && a == 255
                })
            }),
    );
    for (id, n, p) in [
        (
            6314,
            2,
            [
                [255, 0, 0, 255],
                [0, 255, 0, 255],
                [0, 0, 255, 255],
                [255; 4],
            ],
        ),
        (
            6315,
            8,
            [
                [200, 40, 60, 255],
                [70, 90, 210, 255],
                [50, 180, 90, 255],
                [220, 190, 80, 255],
            ],
        ),
    ] {
        let img = make(n, n, |x, y| p[(x * 2 / n) + 2 * (y * 2 / n)]);
        let m = n * 3;
        let r = resize(&img, m, m);
        t.eq(
            id,
            [0, m - 1, m * (m - 1), m * m - 1].map(|i| r.pixels[i]),
            p,
        );
    }
    for (id, c) in [(6316, [255; 4]), (6318, [200, 100, 50, 128])] {
        let edge = make(32, 16, |x, _| if x < 16 { c } else { [0; 4] });
        for (i, (w, h)) in [(15, 8), (64, 32)].into_iter().enumerate() {
            let r = resize(&edge, w, h);
            t.ok(
                id + i,
                r.pixels.iter().any(|p| p[3] > 0 && p[3] < c[3])
                    && r.pixels
                        .iter()
                        .all(|p| p[3] == 0 || (0..3).all(|k| p[k].abs_diff(c[k]) <= 1)),
            );
        }
    }
    for (id, w, h) in [(6320, 32, 16), (6321, 16, 32)] {
        let stripe = |x, y| {
            if (if w == 32 { y } else { x }) % 2 == 0 {
                [240, 10, 20, 255]
            } else {
                [10, 240, 20, 255]
            }
        };
        t.ok(
            id,
            exact(&resize(&make(16, 16, stripe), w, h), &make(w, h, stripe)),
        );
    }
}
fn validation(t: &mut Checks) {
    let run = |img: Image, work| Picture::default().plan(1, img.into(), work).run(|| false);
    use Work::{Resize, Rotate};
    let max = isize::MAX as usize;
    let neg = |n: isize| (-n) as usize;
    // The reference image with byte indices 1..=64 claims to be 4×4.
    // A Rust Vec has no lower-bound field. Preserve those absolute byte
    // indices by leaving byte zero unused, padding the last partial pixel
    // to fit Vec<[u8;4]>. The valid 0..=63 control must pass both jobs.
    let indexed = |bytes: std::ops::RangeInclusive<usize>| {
        let mut img = solid(4, 4, [0; 4]);
        img.pixels.resize((bytes.end() + 1).div_ceil(4), [0; 4]);
        img.pixels.as_flattened_mut()[bytes].fill(0);
        img
    };
    for (id, op) in [(6357, Rotate(Vertical)), (6360, Resize(2, 2))] {
        t.ok(
            id,
            run(indexed(0..=63), op).is_ok() && run(indexed(1..=64), op).is_err(),
        );
    }
    for (id, w, h, len, work) in [
        (6347, 0, 4, 0, Rotate(Right)),
        (6348, 4, neg(1), 0, Rotate(Right)),
        (6349, 0, 4, 0, Resize(4, 4)),
        (6350, neg(2), 4, 0, Resize(4, 4)),
        (6355, 4, 4, 15, Rotate(Right)),
        (6356, 4, 4, 17, Rotate(Horizontal)),
        (6358, 4, 4, 15, Resize(2, 2)),
        (6359, 4, 4, 17, Resize(2, 2)),
        (6364, max, 2, 0, Rotate(Right)),
    ] {
        let mut img = solid(len, 1, [0; 4]);
        img.width = w;
        img.height = h;
        t.ok(id, run(img, work).is_err());
    }
    for (id, w, h, allowed) in [
        (6351, 0, 4, false),
        (6352, 4, 0, false),
        (6353, neg(4), 4, false),
        (6354, 4, neg(4), false),
        (6361, 10000, 5000, false),
        (6362, max, 2, false),
        (6363, 40_000_001, 1, false),
        (6365, 32, 4, true),
        (6366, 33, 4, false),
        (6367, 4, 33, false),
    ] {
        t.eq(
            id,
            run(solid(4, 4, [10, 20, 30, 255]), Resize(w, h)).is_ok(),
            allowed,
        );
    }
    let strip = |w| solid(w, 1, [50, 60, 70, 255]);
    t.ok(6368, run(strip(256), Resize(1, 1)).is_ok());
    t.ok(6369, run(strip(257), Resize(1, 1)).is_err());
    t.ok(
        6370,
        run(strip(4000), Resize(20001, 2)).is_err()
            && run(solid(1, 4000, [1, 2, 3, 255]), Resize(2, 20001)).is_err(),
    );
    for (id, mut img, w, h) in [
        (6371, strip(2500), 20000, 1),
        (6372, solid(1, 2500, [9, 8, 7, 255]), 1, 20000),
    ] {
        let mut p = Picture::default();
        let result = p.plan(1, img.clone().into(), Resize(w, h)).run(|| false);
        t.ok(
            id,
            result.is_ok_and(|r| {
                p.land(&mut img, r);
                dims(&img) == (w, h)
                    && img.pixels.len() == 20000
                    && if w == 1 {
                        img.pixels[19999][0] == 9
                    } else {
                        [0, 9999, 19999].into_iter().all(|i| img.pixels[i][1] == 60)
                    }
            }),
        );
    }
}
// Rust runs a single worker per image. Compare one run to four
// concurrent executions of the same transform sharing the input.
fn stable(f: impl Fn() -> Image + Sync) -> bool {
    let one = f();
    std::thread::scope(|s| {
        let jobs = std::array::from_fn::<_, 4, _>(|_| s.spawn(&f));
        jobs.into_iter()
            .all(|j| j.join().is_ok_and(|r| exact(&one, &r)))
    })
}
fn deterministic(t: &mut Checks) {
    let op = seeded(48, 37, 0xcafebabe, false);
    let al = seeded(48, 37, 0xfeedface, true);
    let tall = seeded(3, 140, 0x13572468, true);
    for (i, m) in TURNS.into_iter().enumerate() {
        t.ok(6373 + i, stable(|| turn(&al, m)))
    }
    for (i, (img, w, h)) in [
        (&op, 23, 17),
        (&op, 64, 53),
        (&al, 23, 17),
        (&al, 64, 53),
        (&al, 24, 37),
        (&al, 48, 19),
        (&tall, 3, 4),
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(6378 + i, stable(|| scale(img, w, h, &|| false).unwrap()));
    }
}
pub(crate) fn run(t: &mut Checks) {
    turned(t);
    resized(t);
    validation(t);
    deterministic(t);
    work(t);
    crop_samples(t);
}

// There is no estimated CPU score in Rust. Count source pixels/taps
// consumed by the actual worker instead. Never use elapsed time to order
// transforms and never run a full-size transform in a key handler.
thread_local! {static VISITS:std::cell::Cell<u64>=const{std::cell::Cell::new(0)};}
pub(super) fn reads(count: usize) {
    VISITS.set(VISITS.get().saturating_add(count as u64))
}
fn work(t: &mut Checks) {
    use crate::{
        editor::{
            Effect,
            original_picture_ui::{edit, picture},
        },
        menu::Action::Picture as Act,
        picture::Action,
    };
    let cost = |side, op| {
        let mut img = solid(1, 1, [0; 4]);
        if side <= 2000 {
            img = solid(side, side, [0; 4]);
        } else {
            img.width = side;
            img.height = side;
        }
        let task = Picture::default().plan(1, img.into(), op);
        VISITS.set(0);
        let status = task.run(|| false).map(|_| ());
        (VISITS.take(), status)
    };
    let resize = |src, dst| {
        let (work, status) = cost(src, Work::Resize(dst, dst));
        status.unwrap();
        work
    };
    t.eq(
        6385,
        cost(1000, Work::Resize(1000, 1000)),
        (0, Err("Size unchanged")),
    );
    t.ok(
        6386,
        TURNS
            .iter()
            .all(|&turn| matches!(cost(100, Work::Rotate(turn)), (1.., Ok(())))),
    );
    t.ok(6387, resize(2000, 1000) > resize(200, 100));
    t.ok(
        6388,
        resize(1000, 500) > cost(1000, Work::Rotate(Vertical)).0,
    );
    // Exercise the nonzero synchronous threshold with an actual small
    // inverse turn. The forward action must still run on a worker.
    let mut e = edit(picture("/tmp/small.png", "PNG", 2, 1, true));
    let job = Work::Rotate(Right);
    let started = e.action(Act(Action::Turn(Right)));
    let result = e.raster_plan(job).unwrap().run(|| false);
    e.raster_done(result);
    let rotated = e.doc().image.as_ref().unwrap().height == 2;
    let undo = e.action(Act(Action::Undo));
    t.ok(
        6389,
        matches!(started.as_slice(),[Effect::Raster(w)]if *w==job)
            && rotated
            && undo.is_empty()
            && e.doc().image.as_ref().unwrap().height == 1,
    );
    let max = isize::MAX as usize;
    let (visited, result) = cost(max, Work::Resize(max, max));
    t.eq(
        6390,
        (visited, result),
        (0, Err("Invalid image dimensions")),
    );
}

fn crop_samples(t: &mut Checks) {
    use super::{Frame, Point, Shape, Tool, transform::resample};
    let grad = |w, h| {
        make(w, h, |x, y| {
            [(2 * x + 10) as u8, (3 * y + 5) as u8, (x + y) as u8, 255]
        })
    };
    let source = grad(60, 40);
    let frame = |x, y, w, h, deci: i16| {
        let (sin, cos) = (deci as f32 / 10.).to_radians().sin_cos();
        Frame {
            center: Point::new(x, y),
            sin,
            cos,
            w,
            h,
        }
    };
    let up = resample(&source, frame(12.5, 9.5, 11, 9, 0)).unwrap();
    t.eq(5921, dims(&up), (11, 9));
    t.ok(
        5922,
        (0..9)
            .all(|y| (0..11).all(|x| up.pixels[11 * y + x] == source.pixels[(5 + y) * 60 + x + 7])),
    );
    let whole = resample(&source, frame(30., 20., 60, 40, 0)).unwrap();
    t.ok(5923, whole.pixels == source.pixels);
    let out = resample(&source, frame(30.25, 19.5, 25, 15, 73)).unwrap();
    let (s, c) = 7.3f64.to_radians().sin_cos();
    t.ok(
        5924,
        dims(&out) == (25, 15)
            && out.pixels.iter().enumerate().all(|(i, p)| {
                let (u, v) = ((i % 25) as f64 - 12., (i / 25) as f64 - 7.);
                let (x, y) = (29.75 + u * c - v * s, 19. + u * s + v * c);
                [x * 2. + 10., y * 3. + 5., x + y, 255.]
                    .iter()
                    .zip(p)
                    .all(|(want, &a)| (a as f64 - want).abs() <= 0.500001)
            }),
    );
    t.ok(5925, out.pixels.iter().all(|p| p[3] == 255));
    let edge = resample(&source, frame(1., 1., 7, 5, -450)).unwrap();
    t.ok(
        5926,
        dims(&edge) == (7, 5) && edge.pixels.iter().all(|p| p[3] == 255),
    );
    let one = resample(&source, frame(10.5, 10.5, 1, 1, 0)).unwrap();
    t.eq(5927, (one.width, one.pixels[0]), (1, source.pixels[610]));
    t.eq(
        5928,
        resample(&source, frame(5., 5., 0, 0, 0)).unwrap().width,
        1,
    );
    let alpha = make(2, 1, |x, _| if x == 0 { [255, 0, 0, 255] } else { [0; 4] });
    let mid = resample(&alpha, frame(1., 0.5, 1, 1, 1)).unwrap().pixels[0];
    t.eq(5929, &mid[..3], [255, 0, 0]);
    t.ok(5930, mid[3].abs_diff(128) <= 2);
    let big = grad(600, 500);
    let cut = || resample(&big, frame(300., 250., 500, 400, 25)).unwrap();
    let large = cut();
    t.ok(
        5931,
        dims(&large) == (500, 400) && large.pixels == cut().pixels,
    );
    let mut short = solid(4, 4, [255; 4]);
    short.pixels.pop();
    t.ok(
        5932,
        [frame(2., 2., 4, 4, 0), frame(2., 2., 2, 2, 50)]
            .into_iter()
            .all(|f| resample(&short, f).is_err()),
    );
    let mut offset = solid(2, 2, [255; 4]);
    offset.pixels.push([255, 0, 0, 0]);
    t.ok(5933, resample(&offset, frame(1., 1., 2, 2, 0)).is_err());
    t.ok(
        5934,
        resample(&solid(0, 0, [0; 4]), frame(0., 0., 2, 2, 0)).is_err(),
    );
    t.ok(
        5935,
        [(20_000_001, 3), (4_000_000_000, 4_000_000_000)]
            .into_iter()
            .all(|(w, h)| resample(&source, frame(30., 20., w, h, 0)).is_err()),
    );
    t.ok(
        5936,
        [(f32::NAN, 1.), (1., f32::INFINITY)]
            .into_iter()
            .all(|(cx, hw)| {
                let mut shape = Shape::new(Tool::Crop, Default::default(), Point::new(cx - hw, 0.));
                shape.extend(Point::new(cx + hw, 2.));
                let mut p = Picture {
                    draft: Some(shape),
                    angle: 5,
                    ..Default::default()
                };
                p.plan(1, source.clone().into(), Work::Crop(None))
                    .run(|| false)
                    .is_err()
            }),
    );
}
