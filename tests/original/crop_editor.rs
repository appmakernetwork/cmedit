//! Keyboard, mouse, history, resampling and delayed results in crop mode.
use super::*;
use crate::{
    document::Stamp,
    editor::Effect,
    input::Nav,
    picture::{Work, original_annotation::snapshot_sizes},
};
use std::time::SystemTime;
fn dims(e: &Editor) -> (usize, usize) {
    (image(e).width, image(e).height)
}
fn full(e: &Editor) -> (usize, usize) {
    e.doc().photo.as_ref().map_or_else(|| dims(e), |p| p.full)
}
fn rotated() -> Editor {
    let mut e = start();
    e.update(Key::Char(']'));
    e
}
fn boxed() -> Editor {
    let mut e = annotated();
    e.update(Key::Char('x'));
    e
}
fn drawn() -> Editor {
    let mut e = boxed();
    drag(&mut e, (30, 25), (130, 75));
    type_keys(&mut e, "]}");
    e
}
fn save(e: &mut Editor, path: &str) {
    e.picture_saved(
        path.into(),
        Stamp {
            modified: SystemTime::UNIX_EPOCH,
            len: 10,
        },
        "PNG",
    );
}
fn is_crop(fx: &[Effect]) -> bool {
    matches!(fx, [Effect::Raster(Work::Crop(_))])
}
fn apply(t: &mut Checks) {
    let mut e = boxed();
    t.ok(5937, pic(&e).cropping && bounds(cut(&e)) == WHOLE);
    t.ok(
        5938,
        pic(&e).draft.is_some() && pic(&e).layers.len() == 1 && dims(&e) == (200, 100),
    );
    drag(&mut e, (30, 25), (130, 75));
    t.eq(5939, (cut(&e).w, cut(&e).h, pic(&e).angle), (100., 50., 0));
    type_keys(&mut e, "]}");
    t.eq(5940, pic(&e).angle, 11);
    t.ok(5941, e.status.contains("1.1°"));
    let fx = e.update(Key::Enter);
    t.ok(
        5942,
        matches!(fx.as_slice(), [Effect::Raster(Work::Crop(None))]) && pic(&e).angle == 11,
    );
    let tool = pic(&e).tool;
    let g = pic(&e).generation;
    e.update(Key::Char('r'));
    t.ok(5943, e.picture_busy && pic(&e).tool == tool);
    land(&mut e);
    t.eq(5944, (full(&e), image(&e).width), ((100, 50), 100));
    t.ok(5945, !pic(&e).cropping && !e.picture_busy);
    t.eq(
        5946,
        (pic(&e).layers.len(), snapshot_sizes(pic(&e))),
        (0, vec![1]),
    );
    t.ok(5947, e.doc().modified());
    t.ok(5948, pic(&e).generation != g);
    t.ok(
        5949,
        e.status.contains("Cropped to 100×50 and straightened 1.1°"),
    );
    e.update(Key::Ctrl('z'));
    t.eq(5950, (dims(&e), pic(&e).layers.len()), ((200, 100), 1));
    t.ok(5951, e.doc().modified());
    e.update(Key::Ctrl('z'));
    t.ok(5952, pic(&e).layers.is_empty() && !e.doc().modified());
    e.update(Key::Ctrl('y'));
    t.eq(5953, (dims(&e), pic(&e).layers.len()), ((200, 100), 1));
    e.update(Key::Ctrl('y'));
    t.ok(
        5954,
        dims(&e) == (100, 50) && pic(&e).layers.is_empty() && e.doc().modified(),
    );
    save(&mut e, "/tmp/anno.png");
    t.ok(5955, !e.doc().modified());
    t.eq(5957, e.photo_want(), None);
    e.update(Key::Ctrl('z'));
    t.ok(5956, e.doc().modified());
    let mut stale = drawn();
    stale.update(Key::Enter);
    let mut other = set((30., 30., 5., 5.), 0);
    let job = Work::Crop(None);
    let id = stale.doc().id + 7;
    let base = other.doc().image.clone().unwrap();
    state(&mut other).state = pic(&stale).state;
    let late = state(&mut other).plan(id, base, job).run(|| false);
    stale.raster_done(late);
    t.eq(5958, dims(&stale), (200, 100));
}
fn pending_frame(t: &mut Checks) {
    t.ok(5959, !start().doc().modified());
    let mut e = rotated();
    t.ok(5960, e.doc().modified());
    e.update(Key::Esc);
    t.ok(
        5961,
        !e.doc().modified() && !pic(&e).cropping && e.editing_picture(),
    );
    let mut e = rotated();
    e.update(Key::Ctrl('z'));
    t.ok(5962, !pic(&e).cropping);
    let mut e = rotated();
    e.update(Key::Backspace);
    t.ok(
        5963,
        pic(&e).cropping
            && pic(&e).draft.is_some()
            && bounds(cut(&e)) == WHOLE
            && pic(&e).angle == 0,
    );
    let mut e = start();
    let fx = e.update(Key::Enter);
    t.ok(5964, !is_crop(&fx) && !pic(&e).cropping);
    let mut e = rotated();
    e.update(Key::Char('p'));
    t.eq(5965, pic(&e).tool, Tool::Crop);
    let shift = |shift| {
        let mut e = start();
        drag(&mut e, (30, 25), (130, 75));
        let x = cut(&e).center().x;
        e.update(Key::Nav(
            Nav::Right,
            Mods {
                shift,
                ..Default::default()
            },
        ));
        cut(&e).center().x - x
    };
    t.eq(5966, [shift(false), shift(true)], [1., 10.]);
    let mut e = rotated();
    crate::original::editor::load(&mut e, "/tmp/other.txt", "other");
    e.switch(0);
    t.ok(5967, pic(&e).cropping && pic(&e).draft.is_some());
    let mut e = rotated();
    t.ok(
        5968,
        matches!(
            e.update(Key::Ctrl('s')).as_slice(),
            [Effect::Raster(Work::Crop(Some(false)))]
        ),
    );
    land(&mut e);
    t.ok(
        5969,
        matches!(
            e.dialog.as_ref().map(|d| &d.kind),
            Some(Kind::PictureReplace(..))
        ) && full(&e) != (200, 100),
    );
    let mut e = rotated();
    let fx = e.update(Key::Ctrl('c'));
    let after = land(&mut e);
    t.ok(5970, is_crop(&fx) && after == [Effect::PictureOut(None)]);
    let mut e = rotated();
    let fx = e.update(Key::Char('e'));
    land(&mut e);
    t.ok(5971, is_crop(&fx) && !e.editing_picture());
    let mut e = start();
    e.update(Key::Char('e'));
    t.ok(5972, !e.editing_picture());
    let mut e = rotated();
    let fx = e.update(Key::Enter);
    let stop = e.update(Key::Esc);
    t.ok(5973, is_crop(&fx) && stop == [Effect::CancelPicture]);
    crate::app::apply(&mut e, stop, &mut crate::app::Jobs::default());
    t.ok(
        5974,
        !e.picture_busy && pic(&e).cropping && pic(&e).draft.is_some(),
    );
    let mut e = editing();
    for _ in 0..4 {
        type_keys(&mut e, "x]");
        e.update(Key::Enter);
        land(&mut e);
    }
    t.eq(5975, snapshot_sizes(pic(&e)).len(), 3);
    for _ in 0..3 {
        e.update(Key::Ctrl('z'));
    }
    t.ok(
        5976,
        dims(&e) != (200, 100) && snapshot_sizes(pic(&e)).is_empty() && pic(&e).depth().0 == 0,
    );
    e.update(Key::Ctrl('z'));
    t.ok(5977, e.status.contains("older history was trimmed"));
}
pub(super) fn run(t: &mut Checks) {
    apply(t);
    pending_frame(t);
    jpeg(t);
    view(t);
    toolbar(t);
}

// The preview retains the full source dimensions until the editor
// installs an owned raster. Exercise both pending and failed refinement.
pub(super) fn reduced(stuck: bool) -> Editor {
    let mut e = picture("/tmp/big.jpg", "JPEG", 200, 100, true);
    e.doc_mut().track_photo((400, 200), 2).unwrap();
    e.doc_mut().photo.as_mut().unwrap().failed = stuck;
    e.update(Key::Char('e'));
    e
}
fn den(e: &Editor) -> usize {
    e.doc().photo.as_ref().map_or(1, |p| p.den)
}
fn jpeg(t: &mut Checks) {
    let full_dec = || {
        let mut f = solid(400, 200, [255; 4]);
        f.kind = "JPEG";
        f
    };
    let mut waiting = reduced(false);
    type_keys(&mut waiting, "x]");
    let fx = waiting.update(Key::Enter);
    t.eq(
        5978,
        (is_crop(&fx), waiting.status.contains("still being read")),
        (false, true),
    );
    let mut cut = reduced(true);
    type_keys(&mut cut, "x]");
    let fx = cut.update(Key::Enter);
    let started = is_crop(&fx);
    land(&mut cut);
    let (w, h) = full(&cut);
    let applied = started && w < 400 && h < 200 && image(&cut).width == w.div_ceil(2);
    t.ok(5979, applied);
    // Rust refuses to enter edit mode on a failed preview. For the
    // independent post-crop guards install the same half-size photo on
    // an active editor, then let the real raster job cut it. This keeps
    // those checks about late results even when 5979 fails.
    let mut cut = edit(picture("/tmp/big.jpg", "JPEG", 200, 100, true));
    cut.doc_mut().track_photo((400, 200), 2).unwrap();
    cut.doc_mut().photo.as_mut().unwrap().failed = true;
    type_keys(&mut cut, "x]");
    let fx = cut.update(Key::Enter);
    land(&mut cut);
    assert!(is_crop(&fx) && dims(&cut) != (200, 100));
    let (w, h) = full(&cut);
    t.eq(5980, cut.photo_want(), None);
    let mut e = reduced(false);
    t.eq(5981, e.photo_want(), Some(1));
    e.refined(1, Ok(full_dec()));
    t.eq(5982, (den(&e), dims(&e)), (1, (400, 200)));
    let mut busy = reduced(false);
    busy.picture_busy = true;
    t.eq(5983, busy.photo_want(), None);
    busy.refined(1, Ok(full_dec()));
    t.eq(
        5984,
        (
            den(&busy),
            busy.doc().photo.as_ref().is_some_and(|p| p.failed),
        ),
        (2, false),
    );
    busy.picture_busy = false;
    save(&mut busy, "/tmp/big-edited.png");
    t.ok(5985, busy.status.contains("at 1/2 scale"));
    let want = busy.photo_want();
    busy.refined(1, Ok(full_dec()));
    t.eq(5986, (want, den(&busy)), (None, 2));
    let mut written = reduced(false);
    written
        .doc_mut()
        .picture
        .get_or_insert_with(Default::default)
        .written = true;
    written.refined(1, Ok(full_dec()));
    t.eq(5987, den(&written), 2);
    let before = (full(&cut), den(&cut), dims(&cut));
    cut.refined(1, Ok(full_dec()));
    t.eq(5988, (full(&cut), den(&cut), dims(&cut)), before);
    let mut replacement = solid(w, h, [255; 4]);
    replacement.kind = "JPEG";
    cut.refined(1, Ok(replacement));
    t.ok(
        5989,
        before.1 == 2 && den(&cut) == 2 && dims(&cut) == before.2,
    );
}
fn view(t: &mut Checks) {
    use crate::document::photo::original_fit::frame_count;
    let mut z = start();
    z.doc_mut().track_photo((200, 100), 1).unwrap();
    z.doc_mut().photo.as_mut().unwrap().crop = Some(crate::dialog::Rect {
        x: 50,
        y: 0,
        w: 100,
        h: 100,
    });
    let l = z.layout();
    let area = z
        .doc()
        .photo
        .as_ref()
        .unwrap()
        .placement((l.view.width, l.view.height), (10, 20))
        .area;
    let m = mouse(
        (l.left + area.x) * 10 - 60,
        (l.top + area.y) * 20 + area.h * 10,
        true,
        false,
    );
    let inside = m.x / 10 >= l.left && m.y / 20 >= l.top;
    let old = bounds(cut(&z));
    send(&mut z, m);
    t.ok(5990, inside && !pic(&z).dragging && bounds(cut(&z)) == old);
    let mut e = annotated();
    e.update(Key::Ctrl('z'));
    type_keys(&mut e, "x]");
    e.update(Key::Ctrl('y'));
    t.eq(
        5991,
        (
            e.status.contains("Finish the crop first"),
            pic(&e).cropping,
            pic(&e).depth().1 > 0,
            pic(&e).layers.len(),
        ),
        (true, true, true, 0),
    );
    let mut e = rotated();
    e.update(Key::Ctrl('y'));
    t.ok(5992, e.status.contains("Nothing to redo"));
    let mut e = drawn();
    let edge = cut(&e).corner(-1., 0.);
    let mut m = at(&e, edge.x as usize, edge.y as usize, false, false);
    m.button = Button::None;
    send(&mut e, m);
    t.eq(5993, pic(&e).pointer_shape, "ew-resize");
    e.update(Key::Enter);
    t.ok(
        5994,
        e.picture_busy
            && crate::render::Renderer::default()
                .frame(&e)
                .contains("\x1b]22;wait"),
    );
    let mut gif = picture("/tmp/anim.gif", "GIF", 40, 20, true);
    let mut frame = solid(40, 20, [255; 4]);
    frame.kind = "GIF";
    gif.doc_mut()
        .load_frames(vec![(frame.clone(), 50), (frame, 50)]);
    type_keys(&mut gif, "ex]");
    gif.update(Key::Enter);
    land(&mut gif);
    t.eq(
        5995,
        (frame_count(gif.doc()), gif.playback().is_none()),
        (1, true),
    );
    gif.update(Key::Ctrl('z'));
    t.eq(
        5996,
        (frame_count(gif.doc()), gif.playback().is_none()),
        (2, true),
    );
}

type Bar = Vec<(usize, String, Action)>;
fn has(bar: &Bar, a: Action) -> bool {
    bar.iter().any(|row| row.2 == a)
}
fn label(bar: &Bar, a: Action) -> &str {
    bar.iter()
        .find(|row| row.2 == a)
        .map_or("", |row| row.1.as_str())
}
fn fits(bar: &Bar, w: usize) -> bool {
    bar.iter().all(|row| row.0 + cells(&row.1) <= w)
}
fn bar_at(w: usize, angle: Option<i16>) -> Editor {
    let mut e = edit(picture("/tmp/anno.png", "PNG", 1234, 567, true));
    e.resize(24, w + 1);
    if let Some(angle) = angle {
        e.update(Key::Char('x'));
        state(&mut e).angle = angle;
    }
    e
}
fn toolbar(t: &mut Checks) {
    use Action::{Apply, Cancel, Done, Pick, Size};
    let main = bar_at(119, None).picture_bar();
    let compact = bar_at(79, None).picture_bar();
    let names = [
        (Tool::Pen, "Pen"),
        (Tool::Marker, "Marker"),
        (Tool::Line, "Line"),
        (Tool::Arrow, "Arrow"),
        (Tool::Rect, "Rect"),
        (Tool::Oval, "Oval"),
        (Tool::Text, "Text"),
        (Tool::Number, "Num"),
        (Tool::Clone, "Clone"),
        (Tool::Heal, "Heal"),
        (Tool::Crop, "Crop"),
    ];
    t.ok(
        5997,
        fits(&main, 119)
            && names
                .iter()
                .all(|&(tool, title)| label(&main, Pick(tool)).contains(title)),
    );
    t.ok(
        5998,
        [Action::Undo, Action::Redo, Action::Copy, Action::Save, Done]
            .iter()
            .all(|&a| has(&main, a)),
    );
    t.ok(
        5999,
        fits(&compact, 79) && names.iter().all(|&(tool, _)| has(&compact, Pick(tool))),
    );
    t.eq(6000, label(&compact, Pick(Tool::Crop)), " X ");
    let wide = bar_at(119, Some(0));
    let bar = wide.picture_bar();
    let short = bar_at(79, Some(-15)).picture_bar();
    let basic = |b: &Bar| {
        [Size(-10), Size(0), Size(10), Apply, Cancel]
            .iter()
            .all(|&a| has(b, a))
    };
    let reset = |b: &Bar| b.iter().any(|row| row.1.contains("Reset"));
    t.ok(6001, fits(&bar, 119));
    t.ok(
        6002,
        basic(&bar)
            && reset(&bar)
            && bar.iter().any(|row| row.1.contains("1234×567"))
            && label(&bar, Size(0)).contains("Rotate")
            && bar.iter().any(|row| row.1.contains("Crop")),
    );
    t.ok(6003, fits(&short, 79) && basic(&short) && reset(&short));
    t.ok(
        6004,
        bar.last()
            .is_some_and(|(x, s, a)| *a == Cancel && *x + cells(s) == 119),
    );
    t.eq(6005, label(&bar, Apply), " Apply ");
    let layout = |b: &Bar| {
        b.iter()
            .map(|(x, text, a)| (*x, cells(text), *a))
            .collect::<Vec<_>>()
    };
    t.eq(
        6006,
        layout(&bar),
        layout(&bar_at(119, Some(-450)).picture_bar()),
    );
    let tiny = bar_at(30, Some(25)).picture_bar();
    t.ok(6007, basic(&tiny) && fits(&tiny, 30));
    t.ok(
        6008,
        bar.iter()
            .all(|&(x, _, a)| wide.picture_bar_hit(x) == (a != Size(0)).then_some(a)),
    );
    let mut e = rotated();
    let b = e.picture_bar();
    t.ok(6009, has(&b, Apply) && !has(&b, Done));
    let click = |e: &mut Editor, a| {
        e.picture_bar()
            .iter()
            .find(|r| r.2 == a)
            .map(|row| row.0)
            .map_or(vec![], |x| {
                e.update(Key::CellMouse(mouse(x, 1, true, false)))
            })
    };
    t.ok(6010, is_crop(&click(&mut e, Apply)));
    let mut e = rotated();
    click(&mut e, Cancel);
    t.ok(6011, !pic(&e).cropping);
    t.eq(
        6012,
        [10, -10].map(|d| {
            let mut e = rotated();
            click(&mut e, Size(d));
            pic(&e).angle
        }),
        [20, 0],
    );
    let mut e = rotated();
    let reset = e.picture_bar().into_iter().find(|r| r.1.contains("Reset"));
    if let Some((x, _, _)) = reset {
        e.update(Key::CellMouse(mouse(x, 1, true, false)));
    }
    t.ok(
        6013,
        pic(&e).angle == 0 && pic(&e).draft.is_some() && bounds(cut(&e)) == WHOLE,
    );
    let mut e = editing();
    click(&mut e, Pick(Tool::Crop));
    t.ok(6014, pic(&e).cropping);
    let rows = crate::original::editor::lines(&rotated());
    t.ok(6015, rows.iter().any(|r| r.contains("Apply")));
    t.ok(
        6016,
        rows.iter()
            .any(|r| r.contains("A+drag Turn") && r.contains("Esc Cancel")),
    );
}
