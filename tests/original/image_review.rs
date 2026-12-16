//! Post-review cases from ImageEditSpec. Keep the worker boundary open
//! between input events to observe request ownership and queue ordering.
use super::*;
use crate::{
    document::photo::original_fit::frame_count,
    input::Nav,
    picture::{
        original_annotation::{seed_patch, seed_turn, trim_history},
        retouch::original_retouch::stroke_info,
    },
};
fn flat(w: usize, h: usize, c: u8) -> Image {
    let mut im = solid(w, h, [c; 4]);
    im.kind = "PNG";
    im
}
fn photo(e: &Editor) -> ((usize, usize), (usize, usize)) {
    e.doc().photo.as_ref().map_or((dims(e), (1, 1)), |p| {
        (
            p.full,
            (p.den, crate::document::photo::original_fit::initial(p)),
        )
    })
}
fn preview_resize(t: &mut Checks) {
    // Separate the failed preview's edit entry from Resize itself: the
    // editor defers Edit here, so also exercise the identical half-sized
    // raster in edit mode to observe size, history and refinement handling.
    let mut e = picture("/tmp/big.jpg", "JPEG", 40, 30, true);
    e.resize(24, 120);
    e.doc_mut().image = Some(pattern(40, 30).into());
    e.doc_mut().track_photo((80, 60), 2).unwrap();
    e.doc_mut().photo.as_mut().unwrap().failed = true;
    e.update(Key::Char('e'));
    let scale = photo(&e).1;
    e.picture_action(Action::Resize);
    let initial = values(&e);
    type_keys(&mut e, "60");
    let fx = e.update(Key::Enter);
    t.ok(
        6084,
        scale == (2, 2) && initial[..2] == ["80", "60"] && is_work(&fx, Work::Resize(60, 45)),
    );
    let mut e = kitty_edit(pattern(40, 30));
    e.doc_mut().track_photo((80, 60), 2).unwrap();
    e.doc_mut().photo.as_mut().unwrap().failed = true;
    size(&mut e, 60, 45);
    land(&mut e);
    t.eq(6085, (dims(&e), photo(&e)), ((60, 45), ((60, 45), (1, 1))));
    let settled = e.photo_want().is_none();
    step(&mut e, 'z');
    t.ok(
        6086,
        settled
            && photo(&e) == ((80, 60), (2, 2))
            && dims(&e) == (40, 30)
            && e.photo_want().is_none(),
    );
    let check = |x, y| {
        let mut e = kitty_edit(pattern(40, 30));
        e.doc_mut().track_photo((80, 60), 2).unwrap();
        e.doc_mut().photo.as_mut().unwrap().failed = true;
        is_work(&size(&mut e, x, y), Work::Resize(x, y))
    };
    t.eq(6087, [check(640, 480), check(320, 240)], [false, true]);
    let (out, msg) = accepted((4000, 1), "20001", "1");
    t.ok(6088, out.is_none() && msg.contains("20000"));
}
fn caps(t: &mut Checks) {
    let mut e = kitty_edit(flat(2100, 2100, 160));
    e.update(Key::Char('s'));
    source(&mut e, 15., 15.);
    state(&mut e).brush = 80;
    let touch = |e: &mut Editor, x: f32, dragging| {
        e.canvas_pointer(
            mouse(1, 1, true, dragging),
            Point::new(x, x),
            dragging,
            Tool::Clone,
        );
        (
            pic(e).draft.as_ref().map(|s| s.points.len()),
            e.status.contains("limited"),
        )
    };
    touch(&mut e, 10., false);
    t.eq(
        6089,
        [touch(&mut e, 900., true), touch(&mut e, 2090., true)],
        [(Some(2), false), (Some(2), true)],
    );
    let mut e = kitty_edit(flat(2000, 1000, 200));
    e.update(Key::Char('h'));
    type_keys(&mut e, &"]".repeat(40));
    point(&mut e, 300, 100, true, false);
    for i in 1..=20 {
        point(&mut e, 300 + i * 80, 100 + i * 40, true, true);
    }
    t.ok(
        6090,
        e.status.contains("Heal strokes are limited") && pic(&e).draft.is_some(),
    );
    let fx = release(&mut e, 1900, 900);
    t.ok(
        6091,
        stroke(&fx)
            && e.picture_busy
            && stroke_info(pic(&e)).is_some_and(|(points, r)| {
                r == 125.
                    && points.iter().all(|p| p.x < 1900.)
                    && points.iter().any(|p| p.x <= 305.)
            }),
    );
    let radius = |tool, den| {
        let mut e = tone(tool);
        if den > 1 {
            e.doc_mut().track_photo((60 * den, 40 * den), den).unwrap();
        }
        if tool == 's' {
            source(&mut e, 45., 20.);
        }
        state(&mut e).brush = 250;
        paint(&mut e, 15, 20, 18, 20);
        // Report the captured decoded radius in full-resolution pixels, as in brush_size.
        let r = stroke_info(pic(&e)).map(|(_, r)| r * den as f64);
        // This tests radius acceptance. Running Spot on this tiny picture
        // would also require an uncovered ring, a separate guard.
        let p = pic(&e);
        crate::picture::retouch::area(
            p.tool,
            p.brush_tip(),
            dims(&e),
            (Point::new(15., 20.), Point::new(18., 20.)),
        )
        .ok()
        .flatten()
        .and(r)
    };
    t.eq(
        6092,
        [radius('h', 1), radius('h', 2), radius('s', 1)],
        [Some(125.); 3],
    );
}
fn sampled() -> Editor {
    let mut e = tone('s');
    source(&mut e, 45., 20.);
    point(&mut e, 15, 20, true, false);
    point(&mut e, 18, 20, true, true);
    e
}
fn alignment(t: &mut Checks) {
    let pin =
        |e: &Editor| pic(e).source == Some(Point::new(45., 20.)) && pic(e).source_offset.is_none();
    let mut e = sampled();
    let fixed = pin(&e);
    e.update(Key::Esc);
    t.ok(6093, fixed && pin(&e) && pic(&e).draft.is_none());
    let mut failed = sampled();
    release(&mut failed, 18, 20);
    failed.raster_plan(Work::Stroke);
    failed.raster_done(Err("the job failed"));
    let mut cancel = sampled();
    let fx = release(&mut cancel, 18, 20);
    t.ok(
        6094,
        cancel_raster(&mut cancel, fx) && pin(&cancel) && pin(&failed),
    );
    let mut done = sampled();
    release(&mut done, 18, 20);
    land(&mut done);
    t.ok(6095, pic(&done).source_offset.is_some());
}
fn dab(e: &mut Editor, x: usize, y: usize) -> Vec<Effect> {
    paint(e, x, y, x + 1, y)
}
fn queue(t: &mut Checks) {
    let mut e = tone('h');
    let fx = dab(&mut e, 8, 8);
    let current = e.raster_plan(Work::Stroke).unwrap();
    let second = dab(&mut e, 50, 8);
    let third = dab(&mut e, 50, 32);
    t.ok(
        6096,
        stroke(&fx)
            && !stroke(&second)
            && !stroke(&third)
            && pic(&e).strokes.len() == 2
            && e.picture_busy
            && e.status.contains("2 queued"),
    );
    let a = current.run(|| false).unwrap();
    let state0 = a.state;
    let fx = e.raster_done(Ok(a));
    let b = e.raster_plan(Work::Stroke).unwrap().run(|| false).unwrap();
    t.ok(
        6097,
        stroke(&fx) && pic(&e).strokes.len() == 1 && b.state == pic(&e).state && b.state != state0,
    );
    let fx = e.raster_done(Ok(b));
    let end = land(&mut e);
    t.ok(
        6098,
        stroke(&fx)
            && !stroke(&end)
            && !e.picture_busy
            && pic(&e).strokes.is_empty()
            && pic(&e).depth().0 == 3,
    );
    let mut e = tone('h');
    dab(&mut e, 8, 8);
    let running = e.raster_plan(Work::Stroke);
    for i in 1..=9 {
        dab(&mut e, 10 + i * 4, 20);
    }
    t.eq(
        6099,
        (pic(&e).strokes.len(), e.status.contains("queue full")),
        (8, true),
    );
    drop(running);
    let mut e = tone('h');
    let fx = dab(&mut e, 8, 8);
    dab(&mut e, 50, 8);
    dab(&mut e, 50, 32);
    t.ok(
        6100,
        cancel_raster(&mut e, fx) && pic(&e).strokes.is_empty() && pic(&e).painting.is_none(),
    );
    let mut e = sampled();
    let m = at(&e, 30, 30, true, false);
    let fx = report(&mut e, m, Button::Left, Mods::default());
    t.ok(6101, stroke(&fx) && e.picture_busy);
}
pub(super) fn run(t: &mut Checks) {
    preview_resize(t);
    caps(t);
    alignment(t);
    queue(t);
    undo(t);
    animation(t);
    menu(t);
}

fn undo(t: &mut Checks) {
    let mut big = kitty_edit(flat(3000, 2000, 0));
    seed_turn(state(&mut big));
    let big_turn = is_work(
        &big.update(Key::Ctrl('z')),
        Work::History(false, Turn::Left),
    );
    drop(big);
    let mut patch = kitty_edit(flat(1001, 1000, 0));
    seed_patch(state(&mut patch), &pattern(80, 60));
    let async_patch = patch
        .update(Key::Ctrl('z'))
        .iter()
        .any(|f| matches!(f, Effect::Raster(Work::History(false, _))));
    let turned = || {
        let mut e = base();
        e.picture_action(Action::Turn(Turn::Right));
        land(&mut e);
        e
    };
    let mut e = turned();
    let small = e.update(Key::Ctrl('z'));
    t.eq(
        6102,
        [big_turn, async_patch, small.is_empty() && !e.picture_busy],
        [true; 3],
    );
    let whole = dims(&e) == (80, 60) && image(&e).pixels == pattern(80, 60).pixels;
    let copy = e.update(Key::Ctrl('c'));
    let esc = e.update(Key::Esc);
    if esc == [Effect::CancelPicture] {
        e.cancel_raster();
    }
    let settled = !e.picture_busy && dims(&e) == (80, 60);
    e.update(Key::Ctrl('y'));
    t.ok(
        6103,
        whole && copy == [Effect::PictureOut(None)] && settled && dims(&e) == (60, 80),
    );

    // Force the asynchronous route with the original small turned image,
    // like the explicit UndoReq construction in the source fixture.
    let job = || {
        let mut e = turned();
        let inverse = pic(&e).pending_turn(false).unwrap();
        e.raster = Some(Work::History(false, inverse));
        e.picture_busy = true;
        e
    };
    let mut e = job();
    land(&mut e);
    let mut b = job();
    let fx = vec![Effect::Raster(b.raster.unwrap())];
    let stopped = cancel_raster(&mut b, fx);
    t.ok(
        6104,
        dims(&e) == (80, 60)
            && !e.picture_busy
            && pic(&e).depth().1 == 1
            && stopped
            && dims(&b) == (60, 80)
            && pic(&b).depth().0 == 1,
    );
}
pub(super) fn gif(first: Image, next: Image) -> Editor {
    let mut e = picture("/tmp/anim.gif", "GIF", first.width, first.height, true);
    e.resize(24, 120);
    e.doc_mut().load_frames(vec![(first, 100), (next, 100)]);
    e.update(Key::Char('e'));
    e
}
fn animation(t: &mut Checks) {
    let anim = || gif(pattern(40, 30), flat(40, 30, 90));
    let mut e = anim();
    let frames = frame_count(e.doc());
    e.update(Key::Char('s'));
    source(&mut e, 30., 15.);
    dab(&mut e, 8, 8);
    land(&mut e);
    let edited = frame_count(e.doc());
    step(&mut e, 'z');
    t.eq(6105, [frames, edited, frame_count(e.doc())], [2, 1, 2]);
    let mut e = anim();
    e.picture_action(Action::Turn(Turn::Horizontal));
    land(&mut e);
    let edited = frame_count(e.doc());
    step(&mut e, 'z');
    t.ok(
        6106,
        edited == 1 && frame_count(e.doc()) == 2 && image(&e).pixels == pattern(40, 30).pixels,
    );

    let preview = |x, u| {
        let mut e = kitty_edit(flat(60, 40, 30));
        ink(&mut e, (4., 4.), (20., 20.), true);
        std::sync::Arc::make_mut(&mut state(&mut e).layers[0])
            .style
            .color = [220, 40, 40, 255];
        e.update(Key::Char('s'));
        state(&mut e).brush = 10;
        source(&mut e, u, 12.);
        e.canvas_pointer(
            mouse(1, 1, true, false),
            Point::new(x, 12.),
            false,
            Tool::Clone,
        );
        let tile = live(&e);
        let sample = |x: usize, y: usize| {
            let [r, g, _, _] = tile
                .as_ref()
                .and_then(|l| l.pixel(x, y))
                .unwrap_or_else(|| {
                    pic(&e).presented_pixel(image(&e), Point::new(x as f32, y as f32))
                });
            (r, g)
        };
        [sample(x as usize, 12), sample(7, 7)]
    };
    let [over, corner] = preview(12., 45.);
    t.eq(
        6107,
        [over, corner, preview(45., 12.)[0]],
        [(30, 30), (220, 40), (220, 40)],
    );
}
fn menu(t: &mut Checks) {
    use Key::{BackTab, Backspace as Del, Char, Tab};
    let shift = Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    );
    let mut e = kitty_edit(two_tone());
    e.resize(12, 100);
    e.update(shift.clone());
    let menu = |e: &Editor| {
        e.menu.as_ref().filter(|m| m.bar.is_none()).map(|m| {
            let (r, top) = m.rect(e.rows, e.cols);
            (
                r.h,
                top,
                m.items.len(),
                m.items.iter().filter(|i| i.selectable()).count(),
            )
        })
    };
    // If Shift+F10 failed to open the picture menu, use the point menu
    // for the separate geometry, movement and Enter checks.
    if menu(&e).is_none() {
        e.update(Key::Esc);
        popup(&mut e, 10, 20);
    }
    t.ok(
        6108,
        menu(&e).is_some_and(|(h, top, n, _)| n + 2 > 12 && h <= 12 && top == 0)
            && lines(&e).iter().any(|r| r.contains('▼')),
    );
    let count = menu(&e).map_or(0, |m| m.3);
    for _ in 1..count {
        e.update(Key::Nav(Nav::Down, Mods::default()));
    }
    let rows = lines(&e);
    let selected = e
        .menu
        .as_ref()
        .and_then(|m| m.items.get(m.selected))
        .map(|item| item.label.as_str());
    t.ok(
        6109,
        selected == Some("Done Editing")
            && menu(&e).is_some_and(|m| m.1 > 0)
            && rows.iter().any(|r| r.contains("Done Editing"))
            && rows.iter().any(|r| r.contains('▲')),
    );
    e.update(Key::Enter);
    t.ok(6110, !e.editing_picture());
    let mut e = kitty_edit(two_tone());
    let canvas = hot(&mut e, 10, 10, false);
    e.update(shift.clone());
    let over = hot(&mut e, 10, 10, false);
    t.ok(6111, canvas == "crosshair" && over != "crosshair");
    let mut e = kitty_edit(two_tone());
    let mut num = Shape::new(
        Tool::Number,
        Style {
            color: [220, 40, 40, 255],
            width: 8.,
            ..Default::default()
        },
        Point::new(10., 10.),
    );
    num.text = "1".into();
    state(&mut e).place(num);
    e.update(shift);
    if menu(&e).is_none() {
        e.update(Key::Esc);
        popup(&mut e, 10, 20);
    }
    let n = labels(&e);
    t.ok(6112, n.contains(&"Undo Number") && !n.contains(&"Undo Num"));
    let back = |c| {
        let mut e = tone(c);
        e.status.clear();
        e.update(Del);
        e.status.to_lowercase()
    };
    t.ok(
        6113,
        !back('p').contains("retouch") && back('h').contains("source"),
    );
    let mut e = kitty_edit(two_tone());
    let retained = trim_history(state(&mut e));
    e.update(Key::Ctrl('z'));
    t.ok(
        6114,
        retained == 2500 && e.status.contains("2500 steps") && e.status.contains("64 MiB"),
    );
    let mut e = resize_dialog();
    keys(
        &mut e,
        [
            Tab,
            Tab,
            Tab,
            Char(' '),
            BackTab,
            BackTab,
            BackTab,
            Del,
            Del,
            Char('4'),
            Char('0'),
        ],
    );
    let width = values(&e);
    keys(&mut e, [Tab, Del, Del, Char('3'), Char('0')]);
    t.eq(
        6115,
        [width, values(&e)],
        [["40", "60", ""], ["40", "30", "50"]],
    );
}
