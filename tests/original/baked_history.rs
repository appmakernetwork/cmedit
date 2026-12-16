//! History, queue, saving and playback while strokes merge vector drawings.
use super::*;
use crate::{
    document::photo::original_fit::timeline,
    picture::{
        font::original_label, original_annotation::prepared,
        retouch::original_retouch::presented::*,
    },
};
use std::sync::Arc;
type Layers = Vec<Arc<Shape>>;
fn add(e: &mut Editor, layers: Layers) {
    for s in layers {
        state(e).place((*s).clone());
    }
}
fn build(layers: Layers) -> Editor {
    let mut e = kitty_edit(solid(80, 60, [140; 4]));
    add(&mut e, layers);
    e
}
fn same(e: &Editor, layers: &[Arc<Shape>]) -> bool {
    let current = &pic(e).layers;
    current.len() == layers.len() && current.iter().zip(layers).all(|(a, b)| Arc::ptr_eq(a, b))
}
fn merge(e: &mut Editor) {
    e.update(Key::Char('h'));
    source(e, 15., 30.);
    paint(e, 40, 30, 40, 30);
    land(e);
}
fn history(t: &mut Checks) {
    const STATUS: &str = "Heal merged 1 drawing into the picture (Ctrl+Z restores it)";
    let mut e = build(three());
    let layers = pic(&e).layers.clone();
    let base = image(&e).clone();
    merge(&mut e);
    let merged = pic(&e).layers.clone();
    let after = image(&e).pixels.clone();
    t.ok(6121, merged.len() == 2 && e.status.contains(STATUS));
    step(&mut e, 'z');
    t.ok(6122, base.pixels == image(&e).pixels && same(&e, &layers));
    step(&mut e, 'y');
    t.ok(6123, after == image(&e).pixels && same(&e, &merged));
    let mut singular = build(two());
    merge(&mut singular);
    t.ok(6124, singular.status.contains(STATUS));
    step(&mut e, 'z');
    state(&mut e).layers.remove(0);
    step(&mut e, 'y');
    t.ok(6125, e.status.contains("out of sync"));

    let mut e = build(three());
    let full = pic(&e).layers.clone();
    merge(&mut e);
    let rest = pic(&e).layers.clone();
    prepared(&mut e, false, &base);
    let undo = same(&e, &full);
    prepared(&mut e, true, &base);
    let redo = same(&e, &rest);
    prepared(&mut e, false, &base);
    state(&mut e).layers.remove(0);
    let err = prepared(&mut e, true, &base);
    t.eq(6126, [undo, redo, err.contains("out of sync")], [true; 3]);

    let mut e = build(three());
    save(&mut e);
    let initial = e.doc().modified();
    merge(&mut e);
    let changed = e.doc().modified();
    step(&mut e, 'z');
    let undo = e.doc().modified();
    step(&mut e, 'y');
    t.eq(
        6127,
        [initial, changed, undo, e.doc().modified()],
        [false, true, false, true],
    );
}
fn font(t: &mut Checks) {
    let text = |tool| {
        let mut e = build(vec![label(30., 24., "AB", 14.)]);
        e.update(Key::Char(tool));
        source(&mut e, 5., 5.);
        e
    };
    let (hit, far) = missing();
    let mut e = text('s');
    let pixels = image(&e).pixels.clone();
    original_label::unavailable(false, || {
        paint(&mut e, 34, 26, 34, 26);
        land(&mut e);
    });
    t.ok(
        6128,
        hit && e.status.contains("font is not loaded")
            && pic(&e).layers.len() == 1
            && image(&e).pixels == pixels,
    );
    let mut e = text('s');
    original_label::unavailable(false, || {
        paint(&mut e, 5, 5, 5, 5);
        land(&mut e);
    });
    t.ok(
        6129,
        far && pic(&e).layers.len() == 1 && e.status.contains("Clone applied"),
    );
    t.eq(
        6131,
        original_label::with_face(|| {
            let mut e = text('h');
            paint(&mut e, 34, 22, 34, 22);
            land(&mut e);
            (pic(&e).layers.len(), e.status.contains("merged 1 drawing"))
        }),
        (0, true),
    );
}
fn queued_edits(t: &mut Checks) {
    let original = solid(80, 60, [140; 4]).pixels;
    for repeat in [false, true] {
        let mut e = build(if repeat { two() } else { pair_boxes() });
        let layers = pic(&e).layers.clone();
        e.update(Key::Char('s'));
        let ((sx, sy), (x, y), (u, v)) = if repeat {
            ((15., 30.), (40, 30), (41, 30))
        } else {
            ((40., 14.), (14, 14), (64, 44))
        };
        source(&mut e, sx, sy);
        let first = paint(&mut e, x, y, x, y);
        let plan = e.raster_plan(Work::Stroke).unwrap();
        let later = paint(&mut e, u, v, u, v);
        let next = e.raster_done(plan.run(|| false));
        let initial =
            stroke(&first) && !stroke(&later) && stroke(&next) && pic(&e).layers.len() == 1;
        let last = land(&mut e);
        let edited = image(&e).pixels.clone();
        let kept = pic(&e).layers.clone();
        let done = last.is_empty() && kept.len() == usize::from(repeat);
        let note = e.status.contains("Clone applied");
        step(&mut e, 'z');
        let one = pic(&e).layers.len() == 1;
        step(&mut e, 'z');
        let back = same(&e, &layers) && image(&e).pixels == original;
        let restored = initial && done && one && back;
        if repeat {
            step(&mut e, 'y');
            step(&mut e, 'y');
            t.ok(
                6150,
                restored && note && same(&e, &kept) && image(&e).pixels == edited,
            );
        } else {
            t.ok(6132, restored);
        }
    }
    let mut e = kitty_edit(solid(1200, 900, [130; 4]));
    add(&mut e, nested());
    let before = pic(&e).depth().0;
    e.update(Key::Char('s'));
    source(&mut e, 580., 450.);
    paint(&mut e, 600, 450, 600, 450);
    land(&mut e);
    t.ok(
        6139,
        pic(&e).layers.len() == 8
            && pic(&e).depth().0 == before + 1
            && e.status.contains("Clone applied")
            && !e.status.contains("merged"),
    );
}
fn frames(t: &mut Checks) {
    let mut e = picture("/tmp/anim-bake.gif", "GIF", 80, 60, true);
    e.resize(24, 120);
    let frames = [(50, 100), (140, 120), (210, 80)].map(|(c, d)| (solid(80, 60, [c; 4]), d));
    e.doc_mut().load_frames(frames.into());
    e.doc_mut().advance_frame();
    e.update(Key::Char('e'));
    add(&mut e, two());
    let layers = pic(&e).layers.clone();
    let start = timeline(e.doc());
    merge(&mut e);
    let merged = pic(&e).layers.clone();
    let pixels = image(&e).pixels.clone();
    let after = timeline(e.doc());
    step(&mut e, 'z');
    let restored = same(&e, &layers) && image(&e).pixels == solid(80, 60, [140; 4]).pixels;
    let back = timeline(e.doc());
    step(&mut e, 'y');
    let again = same(&e, &merged) && merged.len() == 1 && image(&e).pixels == pixels;
    t.eq(
        6149,
        ([start, after, back, timeline(e.doc())], restored, again),
        ([(3, 1), (1, 0), (3, 1), (1, 0)], true, true),
    );
}
fn save_and_branch(t: &mut Checks) {
    let mut e = build(two());
    let want = oracle(image(&e), &pic(&e).layers);
    state(&mut e).brush = 16;
    merge(&mut e);
    let dirty = e.doc().modified();
    let saved = crate::app::original_picture_output::save_baked(&mut e);
    let clean = !e.doc().modified();
    step(&mut e, 'z');
    let undo = e.doc().modified();
    step(&mut e, 'y');
    let output = saved.zip(want).map(|(s, r)| {
        [
            (s.width, s.height) == (r.width, r.height),
            grey(s.pixels[30 * s.width + 40]),
            s.pixels[5 * s.width + 70] == [30, 60, 220, 255],
        ]
    });
    t.eq(
        6151,
        ([dirty, clean, undo, !e.doc().modified()], output),
        ([true; 4], Some([true; 3])),
    );
    let mut e = build(three());
    let original = image(&e).pixels.clone();
    merge(&mut e);
    step(&mut e, 'z');
    let redo = pic(&e).depth().1 > 0;
    let mut line = Shape::new(
        Tool::Line,
        Style {
            color: [200, 200, 0, 255],
            width: 2.,
            ..Default::default()
        },
        Point::new(5., 5.),
    );
    line.extend(Point::new(15., 15.));
    state(&mut e).place(line);
    let branch = pic(&e).layers.clone();
    let cleared = pic(&e).depth().1 == 0 && branch.len() == 4;
    step(&mut e, 'y');
    let unchanged = same(&e, &branch) && image(&e).pixels == original;
    for _ in 0..4 {
        step(&mut e, 'z');
    }
    t.ok(
        6152,
        redo && cleared
            && unchanged
            && pic(&e).layers.is_empty()
            && pic(&e).depth().0 == 0
            && image(&e).pixels == original,
    );
}
pub(super) fn run(t: &mut Checks) {
    history(t);
    font(t);
    queued_edits(t);
    frames(t);
    save_and_branch(t);
}
