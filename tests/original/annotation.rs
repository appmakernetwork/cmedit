//! ImageEditSpec annotation model. Rust identifies edits by the picture's
//! state ID, and individual placed shapes by their shared allocation.
use super::{Picture, Point, Shape, Style, TOOLS, Tool, paint::Canvas};
use crate::{
    formats::image::Encoding,
    original::{Checks, encode::solid},
};
use std::{path::Path, sync::Arc};

fn shape(tool: Tool, a: (f32, f32), b: (f32, f32)) -> Shape {
    let mut s = Shape::new(
        tool,
        Style {
            width: 2.,
            color: [0xe5, 0x39, 0x35, 255],
            ..Style::default()
        },
        Point::new(a.0, a.1),
    );
    s.extend(Point::new(b.0, b.1));
    s
}
fn history(t: &mut Checks) {
    let mut p = Picture::default();
    let mut img = solid(40, 20, [255; 4]);
    t.ok(5534, !p.modified());
    let clean = !p.pinned();
    let line = shape(Tool::Line, (0., 0.), (10., 10.));
    p.place(line);
    let first = p.layers[0].clone();
    let id = p.state;
    t.ok(5545, clean && p.pinned());
    let g1 = p.generation;
    p.place(shape(Tool::Rect, (1., 1.), (5., 5.)));
    let second = p.layers[1].clone();
    let g2 = p.generation;
    t.ok(
        5532,
        id == 1
            && p.state == 2
            && Arc::ptr_eq(&p.layers[0], &first)
            && !Arc::ptr_eq(&first, &second)
            && second.tool == Tool::Rect,
    );
    t.ok(5533, p.modified());
    p.undo(&mut img, false);
    t.ok(
        5535,
        p.layers.len() == 1 && Arc::ptr_eq(&p.layers[0], &first),
    );
    t.ok(
        5536,
        p.future.len() == 1
            && p.future[0]
                .layers
                .get(1)
                .is_some_and(|s| Arc::ptr_eq(s, &second)),
    );
    t.ok(5541, g1 < g2 && g2 < p.generation);
    p.undo(&mut img, true);
    t.ok(
        5537,
        p.layers.len() == 2
            && Arc::ptr_eq(&p.layers[0], &first)
            && Arc::ptr_eq(&p.layers[1], &second),
    );
    p.saved();
    t.ok(5542, !p.modified());
    t.ok(5543, p.written);
    p.undo(&mut img, false);
    t.ok(5544, p.modified());
    p.place(shape(Tool::Line, (0., 0.), (3., 3.)));
    t.eq(5538, p.depth().1, 0);
    t.ok(
        5539,
        p.state == 3
            && p.layers.len() == 2
            && Arc::ptr_eq(&p.layers[0], &first)
            && !Arc::ptr_eq(&p.layers[1], &second),
    );
    t.eq(
        5540,
        Picture::default().undo(&mut img, false),
        "Nothing to undo",
    );
    let num = |s: &str| {
        let mut s1 = shape(Tool::Number, (1., 1.), (1., 1.));
        s1.text = s.into();
        s1.style.width = 3.;
        s1
    };
    let mut n = Picture::default();
    n.place(num("4"));
    t.eq(5548, n.number, 5);
    let mut full = Picture::default();
    for _ in 0..2000 {
        full.place(num("1"))
    }
    t.eq(5546, full.layers.len(), 2000);
    let before = full.state;
    full.place(num("1"));
    t.eq(5547, full.state, before);
}
fn geometry(t: &mut Checks) {
    let mut p = Picture::default();
    let mut label = shape(Tool::Text, (0., 0.), (0., 0.));
    label.text = " ".into();
    p.place(label);
    t.ok(5555, p.layers.is_empty());
    let mut pen = shape(Tool::Pen, (0., 0.), (0., 0.));
    pen.extend(Point::new(0.1, 0.));
    t.eq(5556, pen.points.len(), 1);
    pen.extend(Point::new(1., 0.));
    t.eq(5557, pen.points.len(), 2);
    let enc = |s: &str| Encoding::for_name(Path::new(s));
    t.eq(5569, enc("/a/b.PNG"), Some(Encoding::Png));
    t.ok(
        5570,
        ["x.jpg", "x.JPEG"]
            .iter()
            .all(|s| enc(s) == Some(Encoding::Jpeg)),
    );
    t.eq(5571, enc("x.gif"), None);
    t.ok(
        5574,
        TOOLS.iter().all(|&(tool, k, _)| Tool::key(k) == Some(tool)),
    );
}
fn flatten(t: &mut Checks) {
    let img = solid(40, 20, [255; 4]);
    let mut p = Picture::default();
    t.eq(5635, p.flattened(&img).pixels[0][0], 255);
    let mut s = shape(Tool::Rect, (10., 5.), (30., 15.));
    s.style.fill = true;
    s.style.width = 1.;
    let red = s.style.color;
    p.place(s.clone());
    let o = p.flattened(&img);
    t.eq(5631, o.pixels[10 * 40 + 20], red);
    t.eq(5632, o.pixels[82], [255; 4]);
    t.eq(5633, o.pixels.as_flattened().len(), 40 * 20 * 4);
    let mut half = solid(20, 10, [255; 4]);
    let mut paint = Canvas::new(&mut half);
    paint.view(Point::new(0.5, 0.5), Point::default());
    paint.shape(&s, None);
    t.ok(5634, half.pixels[110] == red && half.pixels[42] == [255; 4]);
    // A nonzero first byte occupies an extra partial RGBA slot when
    // preserving the reference array's absolute byte coordinates.
    let mut offset = solid(2, 2, [255; 4]);
    offset.pixels.push([255, 0, 0, 0]);
    t.ok(
        5636,
        [&mut Picture::default(), &mut p].into_iter().all(|pic| {
            pic.plan(
                0,
                offset.clone().into(),
                super::Work::Rotate(super::Turn::Right),
            )
            .run(|| false)
            .is_err()
        }),
    );
    // The raster worker checks the source before flattening its layers.
    let mut short = solid(2, 2, [255; 4]);
    short.pixels.pop();
    let mut huge = img;
    huge.width = 40_000_001;
    huge.height = 2;
    for (id, base) in [(5637, short), (5638, huge)] {
        t.ok(
            id,
            p.plan(0, base.into(), super::Work::Rotate(super::Turn::Right))
                .run(|| false)
                .is_err(),
        )
    }
}
pub(crate) fn run(t: &mut Checks) {
    history(t);
    geometry(t);
    flatten(t);
    budgets(t);
}

pub(crate) fn saved_id(p: &Picture) -> u64 {
    p.saved
}

pub(crate) fn snapshot_sizes(p: &Picture) -> Vec<usize> {
    p.history
        .iter()
        .filter_map(|step| {
            matches!(step.change, super::Change::Snapshot(_)).then_some(step.layers.len())
        })
        .collect()
}

// A Rust patch swaps sides in place. Compare the original 2,000 byte
// budget and verify the same two evictions for the status test.
fn budgets(t: &mut Checks) {
    use crate::editor::original_picture_ui::{actions::pattern, pic};
    use crate::input::Key;
    let img = pattern(20, 20);
    let push = |p: &mut Picture, budget| {
        let before = p.history.len();
        let data = img
            .pixels
            .as_chunks::<20>()
            .0
            .iter()
            .take(10)
            .flat_map(|r| r[..10].iter().copied())
            .collect::<Vec<_>>()
            .into_boxed_slice()
            .into_vec();
        let patch = super::Patch {
            x: 0,
            y: 0,
            width: 10,
            data,
        };
        p.record_within(
            "Heal",
            super::Change::Pixels(super::retouch::Edits::Rectangle(patch).into()),
            budget,
        );
        p.history.len() <= before
    };
    let mut p = Picture::default();
    let first = [push(&mut p, 2000), push(&mut p, 2000)];
    t.eq(
        6027,
        (first, p.depth().0, p.retained),
        ([false, false], 2, 1600),
    );
    let last = [push(&mut p, 2000), push(&mut p, 2000)];
    // state is the *before* ID. No branches in this history.
    let after = |p: &Picture| {
        p.history
            .iter()
            .rev()
            .map(|s| s.state + 1)
            .collect::<Vec<_>>()
    };
    t.eq(
        6028,
        (last, p.depth().0, p.retained <= 2000, after(&p)),
        ([true, true], 2, true, vec![4, 3]),
    );
    let mut e = crate::editor::original_picture_ui::actions::base();
    let p = e.doc_mut().picture.as_mut().unwrap();
    let evictions = std::array::from_fn(|_| push(p, 2000));
    assert_eq!(evictions, [false, false, true, true]);
    assert_eq!(after(p), [4, 3]);
    for _ in 0..3 {
        e.update(Key::Ctrl('z'));
    }
    t.ok(
        6029,
        pic(&e).state == 2
            && e.status.contains("older history was trimmed")
            && e.status.contains("MiB"),
    );
}

pub(crate) fn seed_turn(p: &mut Picture) {
    p.record("Rotate Right 90°", super::Change::Turn(super::Turn::Left));
}
pub(crate) fn seed_patch(p: &mut Picture, source: &crate::formats::image::Image) {
    let data = source
        .pixels
        .chunks_exact(source.width)
        .take(4)
        .flat_map(|r| r[..4].iter().copied())
        .collect();
    p.record(
        "Heal",
        super::Change::Pixels(
            super::retouch::Edits::Rectangle(super::Patch {
                x: 0,
                y: 0,
                width: 4,
                data,
            })
            .into(),
        ),
    );
}
pub(crate) fn trim_history(p: &mut Picture) -> usize {
    for _ in 0..2501 {
        p.record("Draw", super::Change::Draw);
    }
    let n = p.depth().0;
    let mut im = solid(60, 40, [0; 4]);
    for _ in 0..n {
        p.undo(&mut im, false);
    }
    n
}

// Equivalent of the finishUndoWithBase callback. Rust's prepared and
// immediate routes meet in undo_prepared. Only inverse turns normally
// require a prepared raster. Exercise the patch branch explicitly.
pub(crate) fn prepared(
    e: &mut crate::editor::Editor,
    redo: bool,
    base: &crate::formats::image::Image,
) -> String {
    let d = e.doc_mut();
    let img = Arc::make_mut(d.image.as_mut().unwrap());
    d.picture
        .as_mut()
        .unwrap()
        .undo_prepared(img, redo, Some(base.clone()))
}

pub(crate) fn shift_turn(p: &mut Picture) {
    let step = p.history.pop_back().unwrap();
    p.retained -= step.bytes();
    p.future.push(step);
}
