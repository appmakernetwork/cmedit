//! Original image-editor actions. Set up the raster at its actual
//! dimensions and drive the editor with the same terminal cell geometry.
use super::Editor;
use crate::{
    dialog::Field,
    document::Document,
    original::{Checks, editor::editor, encode::solid},
    picture::Action,
};
pub(crate) fn picture(path: &str, fmt: &'static str, w: usize, h: usize, gfx: bool) -> Editor {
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
    mode(t);
    colours(t);
    toolbar(t);
    draw(t);
    pixels(t);
    drags(t);
    drafts(t);
    chrome(t);
    pending(t);
    geometry::run(t);
    labels::run(t);
    palette::run(t);
    crop::run(t);
    actions::run(t);
}

use crate::{
    dialog::Kind,
    input::{Button, Key, Mods, Mouse},
    menu::Action as Menu,
    original::editor::keys,
    picture::{Picture, Point, Style, TOOLS, Tool},
    width::cells,
};
fn png() -> Editor {
    picture("/tmp/anno.png", "PNG", 200, 100, true)
}
pub(crate) fn edit(mut e: Editor) -> Editor {
    keys(&mut e, [Key::Char('e'), Key::Tab]);
    e
}
pub(crate) fn editing() -> Editor {
    edit(png())
}
pub(crate) fn pic(e: &Editor) -> &Picture {
    e.doc().picture.as_deref().unwrap()
}
fn state(e: &mut Editor) -> &mut Picture {
    e.doc_mut().picture.as_deref_mut().unwrap()
}
pub(crate) fn field(e: &Editor, k: Kind) -> bool {
    e.dialog.as_ref().is_some_and(|d| d.kind == k)
}
pub(crate) fn type_keys(e: &mut Editor, s: &str) {
    keys(e, s.chars().map(Key::Char))
}
fn mode(t: &mut Checks) {
    let has = |e: &Editor, action| {
        e.menu_items(1)
            .iter()
            .any(|i| i.action == Menu::Picture(action))
    };
    let mut e = picture("/tmp/cells.png", "PNG", 200, 100, false);
    e.update(Key::Char('e'));
    t.ok(5639, !e.editing_picture());
    t.ok(5640, e.status.contains("pixels"));
    t.ok(5641, !has(&e, Action::Edit));
    t.ok(
        5642,
        e.menu_items(1).iter().any(|it| {
            it.label == "Copy Image"
                && it.mnemonic == Some('c')
                && it.action == Menu::Picture(Action::Copy)
        }),
    );
    t.ok(
        5643,
        !e.menu_items(1)
            .iter()
            .any(|it| matches!(it.action, Menu::Key(Key::Ctrl('x' | 'v' | 'a')))),
    );
    let e = png();
    t.ok(5644, has(&e, Action::Edit));
    t.ok(5645, !e.editing_picture());
    let mut a = editing();
    t.ok(5646, a.editing_picture());
    t.ok(
        5647,
        a.layout().top == 2 && !a.picture_bar().is_empty() && !a.floating_tools(),
    );
    t.ok(5648, e.layout().top == 1 && e.picture_bar().is_empty());
    t.ok(
        5649,
        a.menu_items(1).iter().any(|it| {
            it.label == "Done Editing"
                && it.mnemonic == Some('i')
                && it.action == Menu::Picture(Action::Done)
        }),
    );
    a.action(Menu::Picture(Action::Done));
    t.ok(5650, !a.editing_picture());
    for (id, k) in [(5651, Key::Char('e')), (5652, Key::Esc)] {
        let mut a = editing();
        a.update(k);
        t.ok(id, !a.editing_picture());
    }
    t.ok(5654, !e.status_bar().0.contains("[RO]"));
    let mut a = editing();
    type_keys(&mut a, "r3]f");
    let p = pic(&a);
    t.eq(5655, p.tool, Tool::Rect);
    t.eq(5656, p.style.color, [0xfd, 0xd8, 0x35, 255]);
    t.eq(5657, p.style.width, Style::default().width + 1.);
    t.ok(5658, p.style.fill);
    let mut e = editing();
    e.update(Key::Char('#'));
    t.ok(5659, field(&e, Kind::PictureColor));
    type_keys(&mut e, "#00ff00");
    e.update(Key::Enter);
    t.ok(
        5660,
        e.dialog.is_none() && pic(&e).style.color == [0, 255, 0, 255],
    );
    let mut e = editing();
    type_keys(&mut e, "#zz");
    e.update(Key::Enter);
    t.ok(5661, field(&e, Kind::PictureColor));
    let mut text = editor("");
    text.caps = png().caps;
    t.ok(5662, !has(&text, Action::Edit));
}
fn colours(t: &mut Checks) {
    let parse = |s: &str| {
        let mut e = editing();
        e.picture_action(Action::Color);
        e.dialog.as_mut().unwrap().fields[0] = Field::new("Hex:", s);
        e.submit(0);
        e.dialog.is_none().then(|| pic(&e).style.color)
    };
    t.eq(5559, parse("#f80"), Some([255, 136, 0, 255]));
    t.eq(5560, parse(" #00FF7f "), Some([0, 255, 127, 255]));
    t.ok(5561, parse("#12345").is_none() && parse("red").is_none());
    let custom = [1, 2, 3, 255];
    t.eq(
        5562,
        parse(
            &Style {
                color: custom,
                ..Default::default()
            }
            .hex(),
        ),
        Some(custom),
    );
    let mut e = editing();
    e.update(Key::Char('c'));
    t.eq(5565, pic(&e).style.color, [0xfb, 0x8c, 0, 255]);
    let mut e = editing();
    e.picture_action(Action::Color);
    e.dialog.as_mut().unwrap().fields[0] = Field::new("Hex:", "#010203");
    e.submit(0);
    t.ok(5567, pic(&e).panel.recent.contains(&custom));
    for _ in 0..300 {
        e.picture_action(Action::Size(1));
    }
    let max = pic(&e).style.width;
    for _ in 0..300 {
        e.picture_action(Action::Size(-1));
    }
    t.eq(5568, (max, pic(&e).style.width), (250., 1.));
}
fn toolbar(t: &mut Checks) {
    let bar = |w, custom, max| {
        let mut e = editing();
        e.cols = w + 1;
        if custom {
            state(&mut e).style.color = [1, 2, 3, 255]
        }
        if max {
            state(&mut e).style.width = 250.
        }
        e.picture_bar()
    };
    let fits = |w, c, m| bar(w, c, m).iter().all(|(x, l, _)| x + cells(l) <= w);
    for (id, w) in [(5575, 160), (5576, 79)] {
        t.ok(id, fits(w, false, false))
    }
    t.ok(5577, fits(40, false, false) && fits(12, false, false));
    let named = |w, c, m| {
        bar(w, c, m)
            .iter()
            .any(|(_, s, a)| *a == Action::Pick(Tool::Arrow) && s.contains("Arrow"))
    };
    t.ok(5578, named(160, false, false));
    t.ok(
        5579,
        bar(160, false, false)
            .last()
            .is_some_and(|(x, s, a)| *a == Action::Done && x + cells(s) == 160),
    );
    t.ok(5580, named(119, false, false));
    t.ok(5581, named(119, true, false));
    t.ok(
        5582,
        [119, 79]
            .into_iter()
            .all(|w| fits(w, false, true) && fits(w, true, true))
            && named(119, true, true),
    );
    let narrow = bar(60, false, false);
    t.ok(
        5583,
        TOOLS
            .iter()
            .filter(|(tool, _, _)| *tool != Tool::Crop)
            .all(|(tool, _, _)| narrow.iter().any(|(_, _, a)| *a == Action::Pick(*tool))),
    );
    let mut e = editing();
    e.picture_action(Action::Pick(Tool::Rect));
    click_bar(&mut e, Action::Pick(Tool::Pen));
    t.eq(5683, pic(&e).tool, Tool::Pen);
    let mut e = editing();
    let blue = [0x1e, 0x88, 0xe5, 255];
    click_bar(&mut e, Action::Swatch(blue));
    t.eq(5684, pic(&e).style.color, blue);
    let mut e = editing();
    click_bar(&mut e, Action::Done);
    t.ok(5685, !e.editing_picture());
    let mut e = editing();
    click_bar(&mut e, Action::Color);
    t.ok(5686, field(&e, Kind::PictureColor));
    let mut e = editing();
    let custom = [1, 2, 3, 255];
    state(&mut e).panel.remember(custom);
    click_bar(&mut e, Action::Color);
    t.ok(5687, pic(&e).style.color == custom && e.dialog.is_none());
    let mut e = editing();
    state(&mut e).style.color = custom;
    state(&mut e).panel.remember(custom);
    click_bar(&mut e, Action::Color);
    t.ok(5688, field(&e, Kind::PictureColor));
}
fn mouse(x: usize, y: usize, pressed: bool, drag: bool) -> Mouse {
    Mouse {
        x,
        y,
        pressed,
        drag,
        button: Button::Left,
        clicks: 1,
        mods: Mods::default(),
    }
}
fn click_bar(e: &mut Editor, action: Action) {
    if let Some((x, _, _)) = e.picture_bar().into_iter().find(|(_, _, a)| *a == action) {
        e.update(Key::CellMouse(mouse(x, 1, true, false)));
    }
}
fn origin(e: &Editor) -> (usize, usize, usize, usize) {
    let l = e.layout();
    let img = e.doc().image.as_ref().unwrap();
    let g = img.pixel_geometry(l.view.width, l.view.height, 10, 20);
    let left = l.left + l.view.width.saturating_sub(g.width) / 2;
    let top = l.top + l.view.height.saturating_sub(g.height) / 2;
    (left * 10, top * 20, g.width * 10, g.height * 20)
}
fn at(e: &Editor, x: usize, y: usize, press: bool, drag: bool) -> Mouse {
    let (left, top, w, h) = origin(e);
    let img = e.doc().image.as_ref().unwrap();
    let g = img.pixel_geometry(e.layout().view.width, e.layout().view.height, 10, 20);
    mouse(
        (left + x * w / img.width).saturating_sub(g.left * 10),
        (top + y * h / img.height).saturating_sub(g.top * 20),
        press,
        drag,
    )
}
fn send(e: &mut Editor, m: Mouse) {
    e.caps.receive("[?1016;1$y");
    e.update(Key::Mouse(m));
}
pub(crate) fn point(e: &mut Editor, x: usize, y: usize, pressed: bool, drag: bool) {
    let m = at(e, x, y, pressed, drag);
    send(e, m);
}
pub(crate) fn drag(e: &mut Editor, (x, y): (usize, usize), (u, v): (usize, usize)) {
    point(e, x, y, true, false);
    point(e, (x + u) / 2, (y + v) / 2, true, true);
    point(e, u, v, true, true);
    point(e, u, v, false, false);
}
fn rectangle() -> Editor {
    let mut e = editing();
    type_keys(&mut e, "r");
    e
}
pub(crate) fn annotated() -> Editor {
    let mut e = rectangle();
    drag(&mut e, (20, 20), (80, 60));
    e
}
fn draw(t: &mut Checks) {
    let mut a = annotated();
    let p = pic(&a);
    let near = |p: Point, x: f32, y: f32| (p.x - x).abs() < 1. && (p.y - y).abs() < 1.;
    t.ok(5663,matches!(p.layers.as_slice(),[s] if s.tool==Tool::Rect&&!s.style.fill&&near(s.a(),20.,20.)&&near(s.b(),80.,60.)));
    t.ok(
        5664,
        p.layers
            .first()
            .is_some_and(|s| s.style.color == p.style.color),
    );
    t.ok(5665, a.doc().modified());
    t.ok(5666, p.draft.is_none());
    t.ok(5667, a.image_timer().is_none());
    a.update(Key::Ctrl('z'));
    t.ok(5668, pic(&a).layers.is_empty());
    t.ok(5669, !a.doc().modified());
    a.update(Key::Ctrl('y'));
    t.eq(5670, pic(&a).layers.len(), 1);
    let mut e = annotated();
    keys(&mut e, [Key::Char('e'), Key::Ctrl('z')]);
    t.ok(5671, pic(&e).layers.is_empty());
    let mut e = rectangle();
    point(&mut e, 20, 20, true, false);
    point(&mut e, 60, 40, true, true);
    t.ok(5672, pic(&e).draft.is_some());
    e.update(Key::Esc);
    t.ok(5673, pic(&e).draft.is_none() && e.editing_picture());
    let mut e = rectangle();
    let (x, y, _, _) = origin(&e);
    let (c, r) = (x / 10 + 2, y / 20 + 1);
    keys(
        &mut e,
        [
            mouse(c, r, true, false),
            mouse(c + 4, r + 2, true, true),
            mouse(c + 4, r + 2, false, false),
        ]
        .map(Key::CellMouse),
    );
    t.eq(
        5674,
        pic(&e).layers.first().map(|s| s.a()),
        Some(Point::new(
            (c * 10 + 5 - x) as f32,
            (r * 20 + 10 - y) as f32,
        )),
    );
    let mut e = rectangle();
    e.update(Key::CellMouse(mouse(1, 5, true, false)));
    t.ok(5675, pic(&e).draft.is_none());
    let mut e = editing();
    type_keys(&mut e, "n");
    for x in [10, 50] {
        point(&mut e, x, x, true, false);
        point(&mut e, x, x, false, false)
    }
    t.eq(
        5676,
        pic(&e)
            .layers
            .iter()
            .filter(|s| s.tool == Tool::Number)
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        ["1", "2"],
    );
    let typed = || {
        let mut e = editing();
        type_keys(&mut e, "t");
        point(&mut e, 5, 5, true, false);
        type_keys(&mut e, "Hi");
        keys(
            &mut e,
            [
                Key::ModEnter,
                Key::Char('x'),
                Key::Backspace,
                Key::Char('y'),
            ],
        );
        e
    };
    let mut e = typed();
    t.eq(
        5678,
        pic(&e).draft.as_ref().map(|s| s.text.as_str()),
        Some("Hi\ny"),
    );
    t.eq(5679, pic(&e).tool, Tool::Text);
    e.update(Key::Enter);
    t.eq(
        5680,
        pic(&e)
            .layers
            .iter()
            .filter(|s| s.tool == Tool::Text)
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>(),
        ["Hi\ny"],
    );
    let mut e = typed();
    e.update(Key::Esc);
    t.ok(5681, pic(&e).layers.is_empty() && e.editing_picture());
    let mut e = typed();
    e.update(Key::Ctrl('z'));
    t.ok(5682, pic(&e).layers.is_empty());
    let mut e = annotated();
    let mut p = crate::document::photo::Photo::new((200, 100), 4);
    p.den = 1;
    e.doc_mut().photo = Some(Box::new(p));
    e.doc_mut().park_photo();
    t.eq(5689, e.doc().image.as_ref().unwrap().width, 200);
    let zoom = || {
        let mut e = rectangle();
        let mut m = at(&e, 100, 50, true, false);
        m.mods.ctrl = true;
        m.button = Button::WheelUp;
        send(&mut e, m);
        e
    };
    let mut e = zoom();
    t.ok(5690, e.doc().image.as_ref().unwrap().zoom != 0);
    let mut m = at(&e, 100, 50, true, false);
    m.mods.ctrl = true;
    send(&mut e, m);
    t.ok(
        5691,
        pic(&e).draft.is_some() && e.doc().image_drag.is_none(),
    );
    let mut e = zoom();
    let mut m = at(&e, 100, 50, true, false);
    m.button = Button::Middle;
    send(&mut e, m);
    t.ok(
        5692,
        pic(&e).draft.is_none() && e.doc().image_drag.is_some(),
    );
}

fn pixels(t: &mut Checks) {
    let mut e = editing();
    e.rows = 40;
    e.cols = 120;
    e.caps.receive("[6;16;8t");
    let convert = |e: &Editor, x, y| e.pixel_to_cell(&Key::Mouse(mouse(x, y, true, false)));
    t.eq(5743, convert(&e, 50, 30), None);
    e.caps.receive("[?1016;2$y");
    t.ok(5744, e.wants_pixel_mouse() && convert(&e, 50, 30).is_none());
    t.eq(5745, convert(&e, 500, 300), Some((62, 18)));
    e.update(Key::Reply("[?2026;1$y".into()));
    t.ok(5750, e.wants_pixel_mouse() && !e.caps.reports_pixels());
    e.update(Key::Reply("[?1016;1$y".into()));
    t.ok(5746, e.caps.reports_pixels());
    t.eq(5747, convert(&e, 50, 30), Some((6, 1)));
    t.ok(5752, e.pixel_to_cell(&Key::Char('x')).is_none());
    e.update(Key::Alt('e'));
    t.ok(
        5748,
        !e.wants_pixel_mouse() && convert(&e, 50, 30) == Some((6, 1)),
    );
    e.update(Key::Reply("[?1016;2$y".into()));
    t.ok(
        5749,
        !e.caps.reports_pixels() && convert(&e, 50, 30).is_none(),
    );
    let mut e = editor("");
    e.caps.receive("[?1016;1$y");
    t.eq(5751, convert(&e, 50, 30), None);
    t.ok(5753, editing().picture_mouse_active());
    t.ok(5754, !png().picture_mouse_active());
    let mut e = editing();
    e.update(Key::Alt('e'));
    t.ok(5755, !e.picture_mouse_active());
    let mut e = editing();
    e.update(Key::Char('#'));
    t.ok(5756, !e.picture_mouse_active());
}
fn drags(t: &mut Checks) {
    let moving = || {
        let mut e = rectangle();
        point(&mut e, 20, 20, true, false);
        point(&mut e, 60, 40, true, true);
        e
    };
    let mut e = moving();
    let col = e
        .picture_bar()
        .into_iter()
        .find(|(_, _, a)| *a == Action::Pick(Tool::Pen))
        .map_or(0, |it| it.0);
    send(&mut e, mouse(col * 10 + 5, 30, false, false));
    t.ok(5757, pic(&e).draft.is_none() && pic(&e).layers.len() == 1);
    t.eq(5758, pic(&e).tool, Tool::Rect);
    let mut e = moving();
    send(&mut e, mouse(col * 10 + 5, 30, true, true));
    t.ok(5759, pic(&e).draft.is_some() && pic(&e).tool == Tool::Rect);
    let mut e = rectangle();
    e.listed(
        crate::browser::Target::Explorer,
        "/t".into(),
        ["/t/a.png", "/t/b.txt"]
            .map(|name| crate::browser::Entry {
                bytes: 0,
                path: name.into(),
                dir: false,
            })
            .into(),
        true,
    );
    e.explorer.focused = false;
    let l = e.layout();
    t.ok(5760, l.left > 0 && l.sidebar > 0);
    point(&mut e, 20, 20, true, false);
    let row = (l.top + 1) * 20 + 10;
    send(&mut e, mouse(15, row, true, true));
    t.ok(5761, pic(&e).draft.is_some() && !e.explorer.focused);
    send(&mut e, mouse(15, row, false, false));
    t.ok(
        5762,
        pic(&e).draft.is_none()
            && pic(&e).layers.len() == 1
            && !e.explorer.focused
            && e.doc().path.as_deref() == Some(std::path::Path::new("/tmp/anno.png")),
    );
    let mut e = moving();
    e.update(Key::CellMouse(mouse(1, 0, true, false)));
    t.ok(5763, pic(&e).draft.is_none() && pic(&e).layers.len() == 1);
    t.ok(5764, e.menu.is_some());
    t.ok(
        5765,
        [false, true].into_iter().all(|ctrl| {
            let mut e = moving();
            let size = pic(&e).style.width;
            let mut m = mouse(30, 10, true, false);
            m.button = Button::WheelUp;
            m.mods.ctrl = ctrl;
            e.update(Key::CellMouse(m));
            pic(&e).draft.is_some()
                && pic(&e).style.width == size
                && e.doc().image.as_ref().unwrap().zoom == 0
        }),
    );
}

fn text_draft(s: &str) -> Editor {
    let mut e = editing();
    type_keys(&mut e, "t");
    point(&mut e, 5, 5, true, false);
    type_keys(&mut e, s);
    e
}
fn drafts(t: &mut Checks) {
    let mut e = text_draft("Hi");
    e.action(Menu::Picture(Action::Save));
    let has_hi =
        |p: &Picture| matches!(p.layers.as_slice(),[s] if s.tool==Tool::Text&&s.text=="Hi");
    t.ok(5778, has_hi(pic(&e)));
    t.ok(
        5779,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, Kind::PictureReplace(..))),
    );
    for (id, c) in [(5780, 'q'), (5781, 'w')] {
        let mut e = text_draft("Hi");
        e.action(Menu::Key(Key::Ctrl(c)));
        t.ok(id, field(&e, Kind::Unsaved));
    }
    let mut e = text_draft("Hi");
    e.action(Menu::Picture(Action::SaveAs));
    t.eq(
        5782,
        e.dialog.as_ref().map(|d| d.value(0)),
        Some("/tmp/anno-edited.png"),
    );
    let mut e = text_draft("Hi");
    e.action(Menu::Picture(Action::Undo));
    t.ok(5783, pic(&e).layers.is_empty() && pic(&e).draft.is_none());
    let mut e = text_draft("Hi");
    let pos = e.active;
    e.update(Key::Ctrl('n'));
    let hidden = &e.docs[pos];
    t.ok(
        5784,
        e.active != pos && hidden.modified() && hidden.picture.as_deref().is_some_and(has_hi),
    );
    let mut e = rectangle();
    point(&mut e, 20, 20, true, false);
    let pos = e.active;
    e.update(Key::Ctrl('n'));
    t.ok(
        5785,
        e.active != pos
            && e.docs[pos]
                .picture
                .as_ref()
                .is_some_and(|p| p.draft.is_none()),
    );
    let draft = |e: &Editor| pic(e).draft.as_ref().map(|s| s.text.clone());
    let mut e = text_draft("");
    e.update(Key::Paste("a\tb\u{7f}c\u{85}d\ne\x1b".into()));
    t.eq(5789, draft(&e).as_deref(), Some("abcd\ne"));
    let mut e = text_draft("Hi");
    type_keys(&mut e, "\u{85}\u{7f}!");
    t.eq(5790, draft(&e).as_deref(), Some("Hi!"));
    let mut e = text_draft("Hi");
    e.update(Key::Paste("x".repeat(6000)));
    t.eq(5791, draft(&e).map(|s| s.chars().count()), Some(2000));
}
fn chrome(t: &mut Checks) {
    use crate::original::editor::screen;
    let gap = |e: &Editor| {
        e.picture_bar()
            .first()
            .map_or(e.layout().left, |(x, s, _)| x + cells(s))
    };
    let mut e = editing();
    let s = screen(&e);
    t.eq(
        5792,
        s.cells[2 * s.cols - 1].style,
        s.cells[s.cols + gap(&e)].style,
    );
    e.listed(
        crate::browser::Target::Explorer,
        "/t".into(),
        vec![crate::browser::Entry {
            bytes: 0,
            path: "/t/a.png".into(),
            dir: false,
        }],
        true,
    );
    e.explorer.focused = false;
    let s = screen(&e);
    t.ok(
        5793,
        e.layout().left > 0 && s.cells[s.cols].style == s.cells[s.cols + gap(&e)].style,
    );
    let mut e = picture("/tmp/np.png", "PNG", 200, 100, false);
    e.caps.receive("_Gi=31;OK");
    e.update(Key::Char('e'));
    t.ok(5794, e.image_protocol().is_none() && !e.editing_picture());
    t.ok(5795, e.status.contains("cell size"));
    t.ok(
        5796,
        !e.menu_items(1)
            .iter()
            .any(|it| it.action == Menu::Picture(Action::Edit)),
    );
    let mut e = editing();
    type_keys(&mut e, "#zz");
    e.update(Key::Enter);
    t.ok(5797, e.status.contains("colour — type"));
    let pointer = |mut e: Editor, x, y, busy| {
        let mut m = mouse(x, y, false, false);
        m.button = Button::None;
        e.update(Key::CellMouse(m));
        e.picture_busy = busy;
        let mut renderer = crate::render::Renderer::default();
        let s = renderer.frame(&e);
        s.rsplit_once("\x1b]22;")
            .map_or("default", |(_, v)| {
                v.split(['\x07', '\x1b']).next().unwrap_or("default")
            })
            .to_owned()
    };
    let e = editing();
    let x = e
        .picture_bar()
        .into_iter()
        .find(|p| p.2 == Action::Pick(Tool::Pen))
        .unwrap()
        .0;
    t.eq(5798, pointer(e, x, 1, false), "pointer");
    let e = editing();
    t.eq(5799, pointer(editing(), gap(&e), 1, false), "default");
    t.eq(5800, pointer(annotated(), 10, 10, true), "wait");
    let files = |dirty| {
        let mut e = annotated();
        let idx = e.active;
        crate::original::editor::load(&mut e, "/tmp/t.txt", "");
        if dirty {
            e.update(Key::Char('a'));
        }
        e.switch(idx);
        e
    };
    let mut both = files(true);
    t.ok(5801, both.docs.len() == 2 && both.doc().modified());
    let menu = |e: &Editor| e.menu_items(0).iter().any(|it| it.action == Menu::SaveAll);
    let mut one = files(false);
    t.ok(5804, !menu(&one) && menu(&both));
    both.action(Menu::SaveAll);
    t.ok(
        5802,
        both.dialog.as_ref().is_some_and(|d| {
            d.kind == Kind::SaveAll
                && d.message.contains("Save 1 file ")
                && d.message.contains("pictures")
        }),
    );
    one.action(Menu::SaveAll);
    t.ok(5803, one.dialog.is_none() && one.status.contains("Ctrl+S"));
}
fn pending(t: &mut Checks) {
    use super::After;
    let jpeg = || {
        let mut e = picture("/tmp/half.jpg", "JPEG", 100, 50, true);
        e.doc_mut().track_photo((200, 100), 2).unwrap();
        type_keys(&mut e, "er");
        drag(&mut e, (20, 20), (80, 60));
        e
    };
    let mut e = jpeg();
    t.ok(
        5766,
        e.doc().modified()
            && e.doc()
                .picture
                .as_ref()
                .is_some_and(|p| p.layers.len() == 1),
    );
    let fx = e.update(Key::Ctrl('q'));
    t.ok(5767, field(&e, Kind::Unsaved));
    let fx2 = e.update(Key::Enter);
    t.ok(
        5768,
        e.status.contains("still being read")
            && !fx2
                .iter()
                .any(|f| matches!(f, super::Effect::PictureOut(_))),
    );
    t.ok(
        5769,
        !matches!(e.after, After::Quit(_))
            && !fx.iter().chain(&fx2).any(|f| *f == super::Effect::Quit),
    );
    let mut e = jpeg();
    e.update(Key::Ctrl('w'));
    t.ok(5770, field(&e, Kind::Unsaved));
    e.update(Key::Enter);
    t.ok(
        5771,
        !matches!(e.after, After::Close) && e.doc().image.is_some(),
    );
    let mut e = png();
    e.after = After::Quit(0);
    e.request_save(false);
    t.ok(5772, matches!(e.after, After::Stay));
    let waiting = || {
        let mut e = annotated();
        keys(&mut e, [Key::Ctrl('q'), Key::Enter]);
        let fx = e.submit(0);
        e.picture_busy = matches!(fx.as_slice(), [super::Effect::PictureOut(Some(_))]);
        e
    };
    let mut e = waiting();
    t.ok(5773, e.picture_busy && matches!(e.after, After::Quit(_)));
    e.error("Picture: disk full".into());
    t.ok(5774, matches!(e.after, After::Stay));
    let mut e = waiting();
    let fx = e.update(Key::Esc);
    crate::app::apply(&mut e, fx, &mut Default::default());
    t.ok(5775, matches!(e.after, After::Stay));
    let mut g = edit(picture("/tmp/anim.gif", "GIF", 200, 100, true));
    type_keys(&mut g, "r");
    drag(&mut g, (20, 20), (80, 60));
    keys(&mut g, [Key::Ctrl('q'), Key::Enter]);
    t.ok(
        5776,
        field(&g, Kind::PictureSaveAs) && matches!(g.after, After::Quit(_)),
    );
    g.update(Key::Esc);
    t.ok(5777, g.dialog.is_none() && matches!(g.after, After::Stay));
}

#[test]
fn annotation_paste_preserves_the_existing_suffix_at_the_limit() {
    let mut e = text_draft("a終");
    e.update(Key::Nav(crate::input::Nav::Left, Mods::default()));
    e.update(Key::Paste("é".repeat(6000)));
    e.update(Key::Char('x'));
    let text = &pic(&e).draft.as_ref().unwrap().text;
    assert_eq!(text.chars().count(), 2000);
    assert!(text.starts_with("aé") && text.ends_with("é終"));
}

#[path = "picture_geometry.rs"]
mod geometry;

#[path = "picture_labels.rs"]
mod labels;

#[path = "picture_palette.rs"]
mod palette;

// The editor issues one raster effect, whose worker result re-enters
// the editor. Run it synchronously in the test to control exactly which
// snapshot commands observe.
fn land(e: &mut Editor) -> Vec<crate::editor::Effect> {
    let Some(work) = e.raster else { return vec![] };
    let result = e.raster_plan(work).unwrap().run(|| false);
    e.raster_done(result)
}
fn image(e: &Editor) -> &crate::formats::image::Image {
    e.doc().image.as_deref().unwrap()
}
fn pixel(e: &Editor, x: usize, y: usize) -> [u8; 4] {
    let i = image(e);
    i.pixels[y * i.width + x]
}
fn gradient(w: usize, h: usize) -> crate::formats::image::Image {
    let mut img = crate::original::encode::make(w, h, |x, y| {
        [(x * 2 + 10) as u8, (y * 3 + 5) as u8, (x + y) as u8, 255]
    });
    img.kind = "PNG";
    img
}
fn kitty_edit(i: crate::formats::image::Image) -> Editor {
    let mut e = picture("/tmp/retouch.png", "PNG", i.width, i.height, true);
    e.resize(24, 120);
    e.doc_mut().image = Some(i.into());
    e.update(Key::Char('e'));
    e
}

#[path = "crop.rs"]
mod crop;

#[path = "image_actions.rs"]
pub(crate) mod actions;
