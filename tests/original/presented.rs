//! ImageEditSpec's two independent render paths: flatten all the layers
//! before painting, or let the retouch worker merge just the touched ink,
//! apply its patch, then draw the remaining layers on top.
use super::*;
use crate::picture::{Style, font::original_label, paint::Canvas};
use std::sync::Arc;
type Ink = Vec<Arc<Shape>>;
const RED: Pixel = [220, 30, 30, 255];
const BLUE: Pixel = [30, 60, 220, 255];
const GREEN: Pixel = [20, 200, 20, 255];
const BRIGHT: Pixel = [230, 20, 20, 255];
fn shape(tool: Tool, [x, y, u, v]: [i32; 4], color: Pixel, width: f32, fill: bool) -> Arc<Shape> {
    let mut s = Shape::new(
        tool,
        Style {
            color,
            width,
            fill,
            ..Default::default()
        },
        P::new(x as f32, y as f32),
    );
    s.extend(P::new(u as f32, v as f32));
    Arc::new(s)
}
fn rect(r: [i32; 4], color: Pixel) -> Arc<Shape> {
    shape(Tool::Rect, r, color, 2., true)
}
pub(crate) fn two() -> Ink {
    vec![rect([34, 24, 46, 36], RED), rect([68, 2, 78, 10], BLUE)]
}
pub(crate) fn three() -> Ink {
    vec![
        rect([2, 2, 12, 12], GREEN),
        rect([34, 24, 46, 36], RED),
        rect([66, 46, 78, 58], BLUE),
    ]
}
pub(crate) fn pair_boxes() -> Ink {
    vec![rect([10, 10, 18, 18], RED), rect([60, 40, 68, 48], BLUE)]
}
pub(crate) fn nested() -> Ink {
    (1..=8)
        .map(|k| {
            shape(
                Tool::Rect,
                [40 * k, 30 * k, 1200 - 40 * k, 900 - 30 * k],
                BRIGHT,
                4.,
                false,
            )
        })
        .collect()
}
pub(crate) fn label(x: f32, y: f32, text: &str, size: f32) -> Arc<Shape> {
    let tool = if text == "7" {
        Tool::Number
    } else {
        Tool::Text
    };
    let mut s = Shape::new(
        tool,
        Style {
            color: RED,
            size,
            width: if tool == Tool::Number {
                size / 4.
            } else {
                size
            },
            bold: true,
            sans: true,
            outline: 1,
            ..Default::default()
        },
        P::new(x, y),
    );
    s.text = text.to_owned();
    Arc::new(s)
}
fn flat(base: &Image, ink: &Ink, scale: f32) -> Image {
    let mut out = base.clone();
    let mut paint = Canvas::new(&mut out);
    paint.view(P::new(scale, scale), P::default());
    for layer in ink {
        paint.shape(layer, None);
    }
    out
}
pub(crate) fn grey(px: Pixel) -> bool {
    px[..3].iter().all(|v| v.abs_diff(140) <= 3)
}
fn heal() -> Stroke {
    heal_at(tip(8., 0.55), &[P::new(40., 30.)], Some(P::new(-25., 0.)))
}
fn cloned(r: f64, x: f32, y: f32, dx: f32, dy: f32) -> Stroke {
    clone_at(tip(r, 0.55), &[P::new(x, y)], P::new(dx, dy))
}
fn baked(base: &Image, ink: &Ink, s: &Stroke) -> Result<Vec<usize>> {
    Ok(s.run(base, ink, &|| false)?.ok_or("empty")?.baked)
}
pub(crate) fn oracle(base: &Image, ink: &Ink) -> Option<Image> {
    edited(&flat(base, ink, 1.), &heal()).ok()
}
fn equivalent(
    base: &Image,
    layers: &Ink,
    s: &Stroke,
    want: &[usize],
    reference: &Image,
) -> Option<Image> {
    let mut r = s.run(base, layers, &|| false).ok()??;
    if r.baked != want {
        return None;
    }
    let mut img = base.clone();
    r.edits.swap(&mut img).ok()?;
    let mut rest = layers.clone();
    for &i in r.baked.iter().rev() {
        rest.remove(i);
    }
    let out = flat(&img, &rest, 1.);
    let expected = edited(reference, s).ok()?;
    r.edits.swap(&mut img).ok()?;
    (out.pixels == expected.pixels && img.pixels == base.pixels).then_some(out)
}
fn compare(base: &Image, layers: Ink, s: Stroke, want: &[usize]) -> Option<Image> {
    equivalent(base, &layers, &s, want, &flat(base, &layers, 1.))
}
pub(super) fn run(t: &mut Checks) {
    let base = solid(80, 60, [140; 4]);
    t.ok(
        6116,
        compare(&base, two(), heal(), &[0]).is_some_and(|i| grey(pixel(&i, 40, 30))),
    );
    let spot = vec![
        rect([14, 14, 18, 18], BRIGHT),
        rect([68, 48, 78, 58], [20, 200, 40, 255]),
    ];
    let dab = heal_at(tip(4., 0.55), &[P::new(16., 16.)], None);
    t.ok(
        6117,
        compare(&base, spot, dab, &[0]).is_some_and(|i| grey(pixel(&i, 16, 16))),
    );
    t.ok(
        6118,
        compare(&base, two(), cloned(5., 16., 44., 24., -14.), &[])
            .is_some_and(|i| pixel(&i, 16, 44) == RED),
    );
    t.ok(6119, compare(&base, three(), heal(), &[1]).is_some());
    t.eq(
        6120,
        baked(&base, &three(), &cloned(3., 16., 48., 10., 0.)),
        Ok(vec![]),
    );
    let text = label(50., 40., "HI", 10.);
    let box0 = rect([4, 4, 14, 14], BLUE);
    let c = cloned(3., 9., 9., 12., 0.);
    t.eq(
        6130,
        [
            baked(&base, &vec![text.clone(), box0.clone()], &c),
            baked(&base, &vec![box0, text], &c),
        ],
        [Ok(vec![1]), Ok(vec![0])],
    );
    half(t);
    storage(t);
    locality(t);
    overlap(t, &base);
    caps(t);
}
pub(crate) fn missing() -> (bool, bool) {
    original_label::unavailable(false, || {
        let base = solid(80, 60, [140; 4]);
        let text = vec![label(30., 24., "AB", 14.)];
        let badge = vec![label(60., 44., "7", 8.)];
        let a = baked(
            &base,
            &text,
            &heal_at(tip(4., 0.55), &[P::new(34., 26.)], None),
        );
        let b = baked(&base, &badge, &cloned(3., 60., 44., -20., 0.));
        let far = cloned(2., 5., 5., 0., 2.);
        let c = baked(&base, &text, &far);
        let d = baked(&base, &badge, &far);
        (a.is_err() && b.is_err(), c == Ok(vec![]) && d == Ok(vec![]))
    })
}
fn half(t: &mut Checks) {
    let base = solid(40, 30, [150; 4]);
    // Rust stores its drawings and pointer coordinates in decoded pixels.
    // Compare to a separately scaled Canvas, using full-size shapes there.
    let high = vec![
        shape(Tool::Rect, [20, 20, 40, 40], RED, 4., true),
        shape(Tool::Rect, [68, 48, 78, 58], BLUE, 4., true),
    ];
    let low = vec![rect([10, 10, 20, 20], RED), rect([34, 24, 39, 29], BLUE)];
    let c = cloned(4., 15., 15., -12., 0.);
    t.ok(
        6133,
        equivalent(&base, &low, &c, &[0], &flat(&base, &high, 0.5)).is_some(),
    );
    let text = vec![label(12., 10., "AB", 8.)];
    let c = cloned(4., 16., 14., -12., 0.);
    t.ok(
        6147,
        original_label::with_face(|| {
            let oracle = flat(&base, &vec![label(24., 20., "AB", 16.)], 0.5);
            equivalent(&base, &text, &c, &[0], &oracle).is_some()
        }),
    );
    let (hit, far) = original_label::unavailable(false, || {
        (
            baked(&base, &text, &c),
            baked(&base, &text, &cloned(2., 3., 3., 0., 2.)),
        )
    });
    t.ok(6148, hit.is_err() && far == Ok(vec![]));
}

fn storage(t: &mut Checks) {
    let base = solid(1024, 1000, [120; 4]);
    let corner = vec![rect([0, 0, 6, 6], RED), rect([1018, 994, 1024, 1000], BLUE)];
    let check = |v: Ink, s: Stroke, ids: &[usize]| {
        let mut result = s.run(&base, &v, &|| false).ok()??;
        let mut pixels = base.clone();
        result.edits.swap(&mut pixels).ok()?;
        let whole = matches!(&result.edits,Edits::Rectangle(p) if (p.x,p.y,p.width,p.data.len())==(0,0,1024,1024*1000));
        let payload = result.edits.bytes();
        let mut p = Picture {
            layers: v,
            ..Picture::default()
        };
        p.record("Clone", crate::picture::Change::Pixels(result.edits.into()));
        for &i in result.baked.iter().rev() {
            p.layers.remove(i);
        }
        let bytes = p.retained;
        p.undo(&mut pixels, false);
        Some((
            result.baked == ids && pixels.pixels == base.pixels,
            whole,
            bytes,
            payload,
        ))
    };
    let tiny = check(corner, cloned(4., 1020., 996., -40., 0.), &[1]);
    // Preserve the reference's pair-of-patches accounting, even for a
    // backend with a single swappable side. Also check the actual budget.
    t.ok(
        6134,
        tiny.is_some_and(|(restored, _, bytes, one)| {
            restored && one > 0 && bytes < 64 * 1024 && bytes == 2 * one
        }),
    );
    let fill = check(
        vec![rect([0, 0, 1024, 1000], RED)],
        cloned(4., 500., 500., -40., 0.),
        &[0],
    );
    t.ok(
        6135,
        fill.is_some_and(|(restored, whole, bytes, _)| {
            restored && whole && bytes == 1024 * 1000 * 8
        }),
    );
    // Exercise the native invariants independently of pair representation.
    assert!(tiny.is_some_and(|(ok, _, charge, n)| ok && n > 0 && charge >= n && charge < 65536));
    assert!(fill.is_some_and(|(ok, _, charge, n)| ok && charge >= n && n >= 1024 * 1000 * 4));
}
fn locality(t: &mut Checks) {
    let base = solid(1200, 900, [130; 4]);
    let dots = (0..10)
        .map(|k| {
            shape(
                Tool::Oval,
                [60 + 100 * k, 450, 72 + 100 * k, 462],
                BRIGHT,
                2.,
                true,
            )
        })
        .collect();
    let arrow = vec![shape(Tool::Arrow, [10, 10, 1190, 890], BRIGHT, 6., false)];
    let stroke = |ink: Ink, s: Stroke, want: &[usize], max: usize| {
        s.run(&base, &ink, &|| false)
            .ok()
            .flatten()
            .is_some_and(|mut a| {
                let n = a.edits.bytes();
                let mut dst = base.clone();
                let applied = a.edits.swap(&mut dst).is_ok();
                let same = n == a.edits.bytes();
                let restored = a.edits.swap(&mut dst).is_ok() && dst.pixels == base.pixels;
                a.baked == want && n <= max && applied && same && restored
            })
    };
    t.ok(
        6136,
        stroke(
            dots,
            heal_at(tip(12.5, 0.55), &[P::new(966., 456.)], None),
            &[9],
            64 * 64 * 4,
        ),
    );
    t.ok(
        6137,
        stroke(arrow, cloned(7.5, 1000., 150., -30., 0.), &[], 64 * 64 * 4),
    );
    t.ok(
        6138,
        stroke(
            nested(),
            cloned(10., 600., 450., -20., 0.),
            &[],
            64 * 64 * 4,
        ),
    );
    let inner = heal_at(
        tip(6., 0.55),
        &[P::new(320., 400.), P::new(320., 500.)],
        Some(P::new(-15., 0.)),
    );
    t.ok(6140, stroke(nested(), inner, &[7], 1024 * 1024 - 1));
}
fn overlap(t: &mut Checks, base: &Image) {
    use super::super::layers;
    use crate::picture::paint::SAMPLES;
    // Select the outer outline at a point reached by neither test shape.
    // The only way to select the lower layer is a paint overlap. Count
    // samples scanned by the rasterizer during the operation.
    let outline = |k| {
        shape(
            Tool::Rect,
            [240 * k, 160 * k, 6000 - 240 * k, 4000 - 160 * k],
            BRIGHT,
            8.,
            false,
        )
    };
    let work = |bottom| {
        SAMPLES.set(0);
        let v = layers::baked(
            (6000, 4000),
            &[bottom, outline(1)],
            Rect {
                x: 240,
                y: 160,
                w: 1,
                h: 1,
            },
            &|| false,
        );
        (v, SAMPLES.get())
    };
    let (layers, n) = work(outline(2));
    t.eq(6141, (layers, n), (Ok(vec![1]), 0));
    let (layers, n) = work(shape(
        Tool::Line,
        [0, 2000, 6000, 2000],
        [0, 0, 0, 255],
        4.,
        false,
    ));
    t.eq(
        6142,
        (layers, n > 0, n < 64 * 1024),
        (Ok(vec![0, 1]), true, true),
    );
    let z = vec![
        rect([20, 20, 40, 40], GREEN),
        rect([50, 38, 56, 46], [200, 200, 20, 255]),
        shape(Tool::Rect, [30, 30, 75, 55], RED, 3., false),
        rect([2, 50, 8, 58], BLUE),
    ];
    let reference = flat(base, &z, 1.);
    t.ok(
        6143,
        equivalent(
            base,
            &z,
            &cloned(3., 75., 45., 0., -3.),
            &[0, 2],
            &reference,
        )
        .is_some(),
    );
    let pixels = Pixels::presented(
        base,
        &z,
        Rect {
            x: 0,
            y: 0,
            w: 80,
            h: 60,
        },
        None,
        &|| false,
    );
    t.ok(
        6144,
        pixels.is_ok_and(|view| {
            (0..60).all(|y| (0..80).all(|x| view.get(x, y) == pixel(&reference, x, y)))
        }),
    );
}
fn caps(t: &mut Checks) {
    let check = |side: usize, s: Stroke| {
        let big = solid(side, side, [128; 4]);
        let plain = edits(&big, &s).err();
        let with = baked(&big, &vec![rect([10, 10, 30, 30], RED)], &s).err();
        plain == with && plain.is_some_and(|msg| msg.contains("limited to"))
    };
    let drag = [P::new(5., 5.), P::new(1395., 1395.)];
    let heal = check(1400, heal_at(tip(8., 0.55), &drag, Some(P::default())));
    let spot = check(1400, heal_at(tip(8., 0.55), &drag, None));
    t.ok(6145, heal && spot);
    t.ok(
        6146,
        check(
            2050,
            clone_at(
                tip(8., 0.55),
                &[P::new(2., 2.), P::new(2048., 2048.)],
                P::default(),
            ),
        ),
    );
}

#[test]
fn filled_shapes_do_not_expand_by_the_outline_radius() {
    let base = solid(40, 40, [255; 4]);
    for tool in [Tool::Rect, Tool::Oval] {
        let draw = |w, fill| {
            flat(
                &base,
                &vec![shape(tool, [10, 10, 30, 30], RED, w, fill)],
                1.,
            )
        };
        let filled = draw(8., true);
        assert_eq!(filled.pixels, draw(1., true).pixels);
        assert_eq!(pixel(&filled, 9, 20), [255; 4]);
        assert_eq!(pixel(&filled, 15, 20), RED);
        assert_eq!(pixel(&draw(8., false), 9, 20), RED);
    }
}
