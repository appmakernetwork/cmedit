//! Original image-editor actions. Set up the raster at its actual
//! dimensions and drive the editor with the same terminal cell geometry.
use super::Editor;
use crate::{
    dialog::Field,
    document::Document,
    original::{Checks, editor::editor, encode::solid},
    picture::Action,
};
fn picture(path: &str, fmt: &'static str, w: usize, h: usize, gfx: bool) -> Editor {
    let mut e = editor("");
    if gfx {
        for reply in ["[6;20;10t", "_Gi=31;OK", "P>|kitty(0.32.2)"] {
            e.caps.receive(reply)
        }
    }
    let mut d = Document::default();
    d.path = Some(path.into());
    d.readonly = true;
    let mut img = solid(w, h, [255; 4]);
    img.kind = fmt;
    d.load_frames(vec![(img, 0)]);
    e.loaded(d);
    e
}
fn resize_dialog(t: &mut Checks) {
    // fitAspect and scalePercent are part of sync_picture_size in Rust.
    // Compare the two actual size fields after the edited field changes.
    let size = |w, h, index: usize, value: &str| {
        let mut e = picture("/tmp/size.png", "PNG", w, h, true);
        e.picture_action(Action::Edit);
        e.picture_action(Action::Resize);
        let dlg = e.dialog.as_mut().unwrap();
        dlg.focus = index;
        dlg.fields[index] = Field::new("dimension", value);
        e.sync_picture_size();
        let dlg = e.dialog.as_ref().unwrap();
        let field = |i| dlg.value(i).parse::<isize>().ok();
        field(0).zip(field(1))
    };
    for (i, (w, h, idx, value, want)) in [
        (100, 50, 0, "200", (200, 100)),
        (100, 50, 1, "25", (50, 25)),
        (1280, 1014, 0, "1280", (1280, 1014)),
        (1280, 1014, 1, "1014", (1280, 1014)),
        (2, 1, 0, "3", (3, 2)),
        (4, 1, 0, "5", (5, 1)),
        (4, 1, 0, "7", (7, 2)),
        (1000, 10, 0, "1", (1, 1)),
        (100, 50, 0, "0", (1, 1)),
        (100, 50, 1, "-10", (2, 1)),
        (10, 1000, 1, "-10", (1, 1)),
        (0, 0, 0, "5", (5, 5)),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(6326 + i, size(w, h, idx, value), Some(want));
    }
    t.ok(
        6338,
        size(1, 100, 0, &isize::MAX.to_string()).is_some_and(|(w, h)| w == isize::MAX && h > 0),
    );
    for (i, (w, h, pct, want)) in [
        (100, 50, "100", (100, 50)),
        (100, 50, "50", (50, 25)),
        (100, 50, "200", (200, 100)),
        (101, 3, "50", (51, 2)),
        (100, 50, "0.1", (1, 1)),
        (100, 50, "0", (1, 1)),
        (100, 50, "-25", (1, 1)),
        (100, 50, "NaN", (1, 1)),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(6339 + i, size(w, h, 2, pct), Some(want))
    }
}
pub(crate) fn run(t: &mut Checks) {
    resize_dialog(t);
}
