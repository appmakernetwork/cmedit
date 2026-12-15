//! HintBarSpec. Exercise the actual footer, clipped hit areas and drag owners.
use super::{Drag, fit, hit, inert, key, layout, menu};
use crate::{
    document::Document,
    editor::{
        Editor, Effect,
        original_picture_ui::{pic, point},
    },
    formats::image::{Image, Mode},
    input::{Button, Key, Nav},
    original::{
        Checks,
        editor::{editor, keys, lines, screen},
        encode::solid,
        panel::{CTRL, NONE, press},
    },
    render::Style,
    width,
};
fn red(w: usize, h: usize) -> Image {
    let mut img = solid(w, h, [200, 30, 30, 255]);
    img.kind = "PNG";
    img
}
fn doc(path: &str, w: usize, h: usize) -> Document {
    let mut d = Document::default();
    d.path = Some(path.into());
    d.readonly = true;
    d.load_frames(vec![(red(w, h), 0)]);
    d
}
fn cells() -> Editor {
    let mut e = editor("");
    e.loaded(doc("/tmp/hb.png", 200, 100));
    e
}
fn kitty() -> Editor {
    let mut e = cells();
    for s in ["[6;20;10t", "_Gi=31;OK", "P>|kitty(0.32.2)"] {
        e.caps.receive(s)
    }
    e
}
fn ascii() -> Editor {
    let mut e = kitty();
    e.update(Key::Char('a'));
    e
}
fn edit() -> Editor {
    let mut e = kitty();
    e.resize(30, 120);
    e.update(Key::Char('e'));
    e
}
fn text() -> Editor {
    let mut e = editor("");
    e.doc_mut().path = Some("/tmp/hb.txt".into());
    e
}
fn bar(e: &Editor) -> String {
    screen(e).line_text(e.rows - 1)
}
fn image(e: &Editor) -> &Image {
    e.doc().image.as_deref().unwrap()
}
fn view(e: &Editor) -> &'static str {
    image(e).mode.label(e.image_protocol().is_some())
}
fn overlay(e: &Editor) -> bool {
    e.overlay_protocol(image(e)).is_some()
}
fn toggle(e: &mut Editor) {
    e.update(Key::Char('a'));
}
fn active_cells(e: &Editor) -> (usize, usize) {
    let s = screen(e);
    let l = e.layout();
    let mut counts = (0, 0);
    for y in l.top..l.top + l.view.height {
        for x in l.left..l.left + l.view.width {
            let c = &s.cells[y * e.cols + x];
            counts.0 += usize::from(c.ch != ' ');
            counts.1 += usize::from(c.style == Style::Selected);
        }
    }
    counts
}
fn drag(e: &mut Editor, x: usize, y: usize, start: bool) {
    let mut m = press(x, y, 1);
    m.drag = !start;
    e.update(Key::CellMouse(m));
}
fn views(t: &mut Checks) {
    let mut e = kitty();
    t.ok(6391, view(&e) == "pixels" && overlay(&e));
    t.eq(6399, active_cells(&e).0, 0);
    let mut status = true;
    let mut labels = vec![];
    for phase in 0..3 {
        status &= lines(&e)
            .iter()
            .any(|s| s.contains(&format!("IMAGE/{}", view(&e))));
        labels.push(image(&e).mode.next(true).hint());
        toggle(&mut e);
        match phase {
            0 => {
                t.ok(6392, view(&e) == "ASCII" && image(&e).mode == Mode::Ascii);
                t.eq(6393, e.status.as_str(), "Image view: ASCII");
                t.ok(
                    6394,
                    !overlay(&e) && !crate::render::original_wire::image_placed(&e),
                );
                t.ok(6400, active_cells(&e).0 > 0);
            }
            1 => {
                t.ok(
                    6395,
                    view(&e) == "colour"
                        && image(&e).mode == Mode::Colour
                        && !overlay(&e)
                        && e.status == "Image view: colour (half-block)",
                );
                t.ok(
                    6401,
                    active_cells(&e).0 > 0 && lines(&e).iter().any(|s| s.contains('▀')),
                );
            }
            _ => t.ok(
                6396,
                view(&e) == "pixels" && overlay(&e) && e.status == "Image view: pixels",
            ),
        }
    }
    t.ok(6397, status);
    t.eq(6407, labels, ["ASCII", "Colour", "Pixels"]);
    let mut s = cells();
    s.caps.receive("[6;20;10t");
    s.caps.receive("[?1;2;4c");
    let mut states = vec![view(&s)];
    for _ in 0..3 {
        toggle(&mut s);
        states.push(view(&s));
    }
    toggle(&mut s);
    t.ok(
        6398,
        states == ["pixels", "ASCII", "colour", "pixels"] && !overlay(&s),
    );
    for (id, mut e) in [(6402, kitty()), (6403, ascii())] {
        let y = e.layout().top;
        drag(&mut e, 30, y + 2, true);
        drag(&mut e, 50, y + 6, false);
        t.ok(
            id,
            e.doc().image_drag.is_some() && (active_cells(&e).1 > 0) == (id == 6403),
        );
    }
    let mut c = cells();
    t.eq(6404, view(&c), "colour");
    t.ok(
        6408,
        layout(&c).any(|(_, _, h)| h.key == "a" && h.label == "ASCII/Colour"),
    );
    toggle(&mut c);
    let first = view(&c) == "ASCII" && c.status == "Image view: ASCII";
    toggle(&mut c);
    let second = view(&c) == "colour" && c.status == "Image view: colour (half-block)";
    toggle(&mut c);
    t.ok(6405, first && second && view(&c) == "ASCII");
    use Mode::{Ascii, Auto, Colour};
    t.eq(
        6406,
        [
            Colour.next(true),
            Colour.next(false),
            Auto.next(true),
            Ascii.next(true),
        ],
        [Auto, Ascii, Ascii, Colour],
    );
    let mut a = ascii();
    t.ok(
        6409,
        a.menu_items(1)
            .iter()
            .any(|m| m.action == crate::menu::Action::Picture(crate::picture::Action::Edit)),
    );
    a.update(Key::Char('e'));
    t.ok(
        6410,
        a.editing_picture() && view(&a) == "pixels" && overlay(&a),
    );
    t.ok(6411, image(&a).mode.label(false) == "colour");
    a.update(Key::Char('e'));
    t.eq(6412, view(&a), "pixels");
    let mut forced = edit();
    std::sync::Arc::make_mut(forced.doc_mut().image.as_mut().unwrap()).mode = Mode::Colour;
    t.ok(6413, forced.editing_picture() && overlay(&forced));
    let mut a = ascii();
    a.loaded(doc("/tmp/hb2.png", 50, 50));
    t.eq(6414, view(&a), "pixels");
    a.update(Key::Nav(Nav::PageUp, CTRL));
    t.ok(
        6415,
        a.doc().name() == "hb.png" && view(&a) == "ASCII" && !overlay(&a),
    );
    let mut anim = kitty();
    anim.doc_mut().path = Some("/tmp/hb.gif".into());
    anim.doc_mut()
        .load_frames(vec![(red(40, 20), 100), (red(40, 20), 100)]);
    t.ok(6416, anim.image_timer().is_none());
    toggle(&mut anim);
    t.ok(6417, anim.image_timer().is_some());
    toggle(&mut anim);
    toggle(&mut anim);
    t.ok(6418, anim.image_timer().is_none());
}
fn geometry(t: &mut Checks) {
    let hints = || {
        [
            key("↵", "Open", Key::Enter),
            key("漢", "Wide", Key::Tab),
            inert("↑↓", "Move"),
        ]
        .into_iter()
    };
    let spans = |width| {
        fit(width, hints())
            .map(|(x, n, _)| (x, n))
            .collect::<Vec<_>>()
    };
    let at = |w, x| hit(w, x, fit(w, hints()));
    t.eq(6419, spans(80), [(1, 6), (9, 7), (18, 7)]);
    t.eq(6420, (width::cells("漢"), width::cells("↑↓")), (2, 2));
    t.eq(6421, spans(12), [(1, 6), (9, 3)]);
    t.eq(6422, spans(9).len(), 1);
    t.eq(
        6423,
        [1, 6, 9].map(|x| at(80, x)),
        [Some(Key::Enter), Some(Key::Enter), Some(Key::Tab)],
    );
    t.ok(
        6424,
        [0, 7, 8, 16, 18, 22, 79]
            .into_iter()
            .all(|x| at(80, x).is_none()),
    );
    let f10 = |w| hit(w, 1, fit(w, std::iter::once(menu())));
    t.ok(
        6425,
        f10(2).is_none() && f10(4) == Some(Key::Function(10, NONE)),
    );
    t.ok(6426, at(12, 12).is_none() && at(12, 11) == Some(Key::Tab));
    let mut ed = kitty();
    ed.update(Key::Char('e'));
    let mut small = text();
    small.resize(24, 30);
    let mut slim = kitty();
    slim.resize(24, 40);
    t.ok(
        6427,
        [kitty(), ed, cells(), text(), small, slim].iter().all(|e| {
            let row = bar(e);
            let drawn = layout(e).all(|(x, w, h)| {
                row.chars()
                    .skip(x)
                    .take(w)
                    .eq(format!("{} {}", h.key, h.label).chars().take(w))
            });
            drawn
                && (0..e.cols).all(|c| {
                    let expected = layout(e)
                        .find(|(x, n, _)| (*x..x + n).contains(&c))
                        .and_then(|(x, _, h)| {
                            if x + width::cells(&h.key) <= e.cols {
                                h.action
                            } else {
                                None
                            }
                        });
                    e.hint_at(c) == expected
                })
        }),
    );
    t.ok(
        6428,
        bar(&kitty())
            .starts_with(" E Edit  a ASCII  ^C CopyImage  ^O Open  ^W Close  ^Q Quit  F10 Menu"),
    );
    let mut n = kitty();
    n.resize(24, 36);
    t.eq(6429, bar(&n), " E Edit  a ASCII  ^C CopyImage  ^O O");
    t.ok(
        6430,
        n.hint_at(35) == Some(Key::Ctrl('o')) && n.hint_at(36).is_none(),
    );
}
pub(crate) fn run(t: &mut Checks) {
    views(t);
    geometry(t);
    clicks(t);
    ownership(t);
}

fn pos(e: &Editor, label: &str) -> Option<(usize, usize)> {
    layout(e)
        .find(|(_, _, h)| h.label == label)
        .map(|(x, w, _)| (x, w))
}
fn click_at(e: &mut Editor, x: usize) -> Vec<Effect> {
    let mut m = press(x, e.rows - 1, 1);
    let mut fx = e.update(Key::CellMouse(m));
    m.pressed = false;
    fx.extend(e.update(Key::CellMouse(m)));
    fx
}
fn click(e: &mut Editor, label: &str) -> Option<Vec<Effect>> {
    let (x, w) = pos(e, label)?;
    Some(click_at(e, x + w - 1))
}
fn fingerprint(e: &Editor) -> String {
    let d = e.doc();
    let view = d
        .image
        .as_ref()
        .map(|img| (img.mode, img.zoom, img.x, img.y));
    let edits = d.picture.as_ref().map(|p| {
        (
            p.editing,
            p.cropping,
            p.layers.len(),
            p.tool,
            p.brush,
            p.draft.is_some(),
        )
    });
    let focus = (
        e.terminal.focused,
        e.panel.visible,
        e.explorer.focused,
        e.menu.as_ref().map(|m| m.bar),
        e.dialog.as_ref().map(|d| &d.kind),
    );
    format!(
        "{:?}",
        (
            focus,
            &e.status,
            &d.path,
            e.docs.len(),
            d.modified(),
            view,
            edits,
            d.cursor
        )
    )
}
fn same(make: fn() -> Editor, label: &str, k: Key) -> bool {
    let mut clicked = make();
    let mut typed = make();
    let a = click(&mut clicked, label);
    let b = typed.update(k);
    a.as_ref() == Some(&b) && fingerprint(&clicked) == fingerprint(&typed)
}
fn pointer(e: &mut Editor, x: usize) -> bool {
    let mut m = press(x, e.rows - 1, 0);
    m.button = Button::None;
    m.drag = true;
    m.pressed = false;
    e.update(Key::CellMouse(m));
    e.hint_hover
}
fn clicks(t: &mut Checks) {
    use Key::{Char, Ctrl, Function};
    t.ok(6431, same(kitty, "ASCII", Char('a')));
    let mut e = kitty();
    click(&mut e, "ASCII");
    t.eq(6432, view(&e), "ASCII");
    let mut e = kitty();
    click(&mut e, "Close");
    t.ok(
        6433,
        same(kitty, "Close", Ctrl('w')) && e.doc().image.is_none(),
    );
    let mut e = kitty();
    click(&mut e, "Edit");
    t.ok(6434, same(kitty, "Edit", Char('e')) && e.editing_picture());
    let mut e = kitty();
    click(&mut e, "Menu");
    t.ok(
        6435,
        same(kitty, "Menu", Function(10, NONE)) && e.menu.is_some(),
    );
    t.ok(6436, same(kitty, "Open", Ctrl('o')));
    t.ok(6437, same(kitty, "CopyImage", Ctrl('c')));
    let mut e = text();
    click(&mut e, "Go To");
    t.ok(6438, same(text, "Go To", Ctrl('g')) && e.dialog.is_some());
    t.ok(6439, same(text, "Quit", Ctrl('q')));
    let mut e = edit();
    click(&mut e, "Done");
    t.ok(6440, same(edit, "Done", Char('e')) && !e.editing_picture());
    let mut e = edit();
    click(&mut e, "Crop");
    t.ok(6441, same(edit, "Crop", Char('x')) && pic(&e).cropping);
    for (i, name) in ["Draw", "Tool", "Size"].into_iter().enumerate() {
        let mut e = edit();
        let old = fingerprint(&e);
        t.ok(
            6442 + i,
            click(&mut e, name).is_some() && fingerprint(&e) == old && pic(&e).draft.is_none(),
        );
    }
    let wide = || {
        let mut e = kitty();
        e.resize(24, 160);
        e
    };
    let mut e = wide();
    click(&mut e, "Mark");
    t.eq(6445, e.status, "Bookmark added");
    let mut e = wide();
    let old = fingerprint(&e);
    let x = e.cols - 1;
    t.ok(
        6446,
        bar(&e).ends_with(' ')
            && e.hint_at(x).is_none()
            && click_at(&mut e, x).is_empty()
            && fingerprint(&e) == old,
    );
    let mut e = kitty();
    let x = pos(&e, "Close").unwrap().0;
    let mut m = press(x, e.rows - 1, 1);
    m.button = Button::Right;
    let before = fingerprint(&e);
    let first = e.update(Key::CellMouse(m));
    m.button = Button::Left;
    m.pressed = false;
    t.ok(
        6447,
        first.is_empty() && e.update(Key::CellMouse(m)).is_empty() && fingerprint(&e) == before,
    );
    let searching = || {
        let mut e = text();
        e.resize(30, 120);
        e.update(Function(4, NONE));
        e
    };
    let mut e = searching();
    let search = e.panel.visible;
    click(&mut e, "Editor");
    let mut k = searching();
    k.update(Key::Esc);
    t.ok(
        6448,
        search && !e.panel.visible && e.panel.visible == k.panel.visible,
    );
    let mut e = searching();
    let mut k = searching();
    let old = e.panel.case;
    click(&mut e, "Case");
    k.update(Key::Alt('c'));
    t.ok(6449, e.panel.case != old && e.panel.case == k.panel.case);
    let mut e = edit();
    let draw = pos(&e, "Draw").map(|p| p.0);
    let undo = pos(&e, "Undo").map(|p| p.0);
    t.ok(
        6450,
        pointer(&mut kitty(), x)
            && !pointer(&mut kitty(), x - 1)
            && draw.is_some_and(|c| !pointer(&mut e, c))
            && undo.is_some_and(|c| pointer(&mut e, c)),
    );
    let mut e = kitty();
    e.update(Function(10, NONE));
    t.ok(6451, e.menu.is_some() && !e.hints_active());
    t.ok(6453, !pointer(&mut e, x));
    click(&mut e, "Close");
    t.ok(6452, e.menu.is_none() && e.doc().name() == "hb.png");
    let mut e = text();
    let x = pos(&e, "Save").unwrap().0;
    e.update(Ctrl('g'));
    let hidden = e.dialog.is_some() && !e.hints_active();
    t.ok(
        6454,
        hidden
            && !click_at(&mut e, x)
                .iter()
                .any(|f| matches!(f, Effect::Save(..))),
    );
}
fn release(e: &mut Editor, x: usize) {
    let mut m = press(x, e.rows - 1, 1);
    m.pressed = false;
    e.update(Key::CellMouse(m));
}
fn ownership(t: &mut Checks) {
    let moving = || {
        let mut e = edit();
        e.update(Key::Char('r'));
        point(&mut e, 20, 20, true, false);
        point(&mut e, 150, 80, true, true);
        e
    };
    let mut e = moving();
    let done = pos(&e, "Done").unwrap().0;
    let undo = pos(&e, "Undo").unwrap().0;
    t.ok(6455, pic(&e).dragging && !e.hints_active());
    let y = e.rows - 1;
    drag(&mut e, done, y, false);
    t.ok(6458, !e.hint_hover);
    release(&mut e, done);
    t.ok(
        6456,
        e.editing_picture() && !pic(&e).dragging && pic(&e).layers.len() == 1,
    );
    let mut e = moving();
    release(&mut e, undo);
    t.ok(6457, e.editing_picture() && pic(&e).layers.len() == 1);
    let mut e = cells();
    let y = e.layout().top;
    let x = pos(&e, "Close").unwrap().0;
    drag(&mut e, 5, y + 1, true);
    drag(&mut e, 30, y + 8, false);
    release(&mut e, x);
    t.ok(
        6459,
        e.doc().name() == "hb.png"
            && e.doc().image_drag.is_none()
            && e.doc().image.as_ref().is_some_and(|v| {
                v.zoom != 0 || e.doc().photo.as_ref().is_some_and(|p| p.crop.is_some())
            }),
    );
    let mut e = text();
    keys(&mut e, "hello world".chars().map(Key::Char));
    let l = e.layout();
    let x = pos(&e, "Paste").unwrap().0;
    drag(&mut e, l.left, l.top, true);
    drag(&mut e, l.left + 4, l.top, false);
    let selecting = !matches!(e.drag, Drag::None);
    release(&mut e, x);
    t.ok(
        6460,
        selecting && matches!(e.drag, Drag::None) && e.doc().buffer.text() == "hello world",
    );
}

pub(crate) fn image_hints(e: &Editor, cols: usize) -> Vec<(String, bool)> {
    fit(cols, super::items(e).into_iter())
        .map(|(_, n, h)| {
            (
                h.label.to_string(),
                n == width::cells(&h.key) + 1 + width::cells(&h.label),
            )
        })
        .collect()
}
