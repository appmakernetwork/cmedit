//! ImageEditSpec. Interleave model edits and real worker results, preserving
//! each intermediate raster as an independent oracle for exact undo and redo.
use super::*;
use crate::{
    dialog::Rect,
    document::Stamp,
    editor::Effect,
    formats::image::Image,
    original::{editor::lines, encode::make},
    picture::{
        Shape, Turn, Work,
        original_annotation::snapshot_sizes,
        retouch::{Live, original_retouch::queued},
    },
    render::{original_frames::pointer, original_wire::marks},
};
pub(crate) fn pattern(w: usize, h: usize) -> Image {
    let mut im = make(w, h, |x, y| {
        [
            (x * 3 + y * 5) as u8,
            (x * 7 + y * 2 + 40) as u8,
            (x * 11 + y * 13 + 80) as u8,
            255,
        ]
    });
    im.kind = "PNG";
    im
}
pub(crate) fn base() -> Editor {
    kitty_edit(pattern(80, 60))
}
fn two_tone() -> Image {
    let mut im = make(60, 40, |x, _| {
        if x < 30 {
            [30, 200, 60, 255]
        } else {
            [40, 80, 220, 255]
        }
    });
    im.kind = "PNG";
    im
}
fn tone(tool: char) -> Editor {
    let mut e = kitty_edit(two_tone());
    e.update(Key::Char(tool));
    e
}
fn dims(e: &Editor) -> (usize, usize) {
    (image(e).width, image(e).height)
}
fn ink(e: &mut Editor, from: (f32, f32), to: (f32, f32), fill: bool) {
    let mut s = Shape::new(
        Tool::Rect,
        Style {
            width: 2.,
            color: [0xe5, 0x39, 0x35, 255],
            fill,
            ..Default::default()
        },
        Point::new(from.0, from.1),
    );
    s.extend(Point::new(to.0, to.1));
    state(e).place(s);
}
fn source(e: &mut Editor, x: f32, y: f32) {
    state(e).pointer = Some(Point::new(x, y));
    e.picture_action(Action::Source);
}
fn report(e: &mut Editor, mut m: Mouse, button: Button, mods: Mods) -> Vec<Effect> {
    m.button = button;
    m.mods = mods;
    e.caps.receive("[?1016;1$y");
    e.update(Key::Mouse(m))
}
fn release(e: &mut Editor, x: usize, y: usize) -> Vec<Effect> {
    report(e, at(e, x, y, false, false), Button::Left, Mods::default())
}
fn paint(e: &mut Editor, x: usize, y: usize, u: usize, v: usize) -> Vec<Effect> {
    point(e, x, y, true, false);
    release(e, u, v)
}
fn size(e: &mut Editor, w: usize, h: usize) -> Vec<Effect> {
    e.picture_action(Action::Resize);
    let d = e.dialog.as_mut().unwrap();
    d.fields[0] = Field::new("Width:", &w.to_string());
    d.fields[1] = Field::new("Height:", &h.to_string());
    e.submit(0)
}
fn step(e: &mut Editor, key: char) {
    e.update(Key::Ctrl(key));
    land(e);
}
fn clone_stroke(e: &mut Editor, end: usize) {
    e.update(Key::Char('s'));
    source(e, 50., 30.);
    paint(e, 10, 30, end, 30);
    land(e);
}
fn save(e: &mut Editor) {
    e.picture_saved(
        "/tmp/retouch.png".into(),
        Stamp {
            modified: std::time::SystemTime::UNIX_EPOCH,
            len: 10,
        },
        "PNG",
    );
}
fn history(t: &mut Checks) {
    let mut e = base();
    let original = image(&e).pixels.clone();
    ink(&mut e, (55., 2.), (75., 12.), true);
    let drawn = pic(&e).layers.len() == 1;
    clone_stroke(&mut e, 14);
    let edited = image(&e).pixels.clone();
    let kept = pic(&e).layers.len() == 1 && edited != original;
    e.update(Key::Char('x'));
    point(&mut e, 20, 15, true, false);
    point(&mut e, 60, 45, true, true);
    release(&mut e, 60, 45);
    e.update(Key::Enter);
    land(&mut e);
    let cropped = (dims(&e), image(&e).pixels.clone());
    let flat = cropped.0 == (40, 30) && pic(&e).layers.is_empty();
    e.picture_action(Action::Turn(Turn::Right));
    land(&mut e);
    let turned = (dims(&e), image(&e).pixels.clone());
    let lossless = turned.0 == (30, 40) && snapshot_sizes(pic(&e)).len() == 1;
    size(&mut e, 20, 25);
    land(&mut e);
    let resized = (dims(&e), image(&e).pixels.clone());
    t.ok(
        6020,
        drawn
            && kept
            && flat
            && lossless
            && resized.0 == (20, 25)
            && snapshot_sizes(pic(&e)).len() == 2,
    );
    step(&mut e, 'z');
    t.ok(6021, dims(&e) == turned.0 && image(&e).pixels == turned.1);
    step(&mut e, 'z');
    t.ok(6022, dims(&e) == cropped.0 && image(&e).pixels == cropped.1);
    step(&mut e, 'z');
    t.ok(
        6023,
        dims(&e) == (80, 60) && image(&e).pixels == edited && pic(&e).layers.len() == 1,
    );
    step(&mut e, 'z');
    t.ok(
        6024,
        image(&e).pixels == original && pic(&e).layers.len() == 1,
    );
    step(&mut e, 'z');
    t.ok(
        6025,
        image(&e).pixels == original && pic(&e).layers.is_empty() && !e.doc().modified(),
    );
    for _ in 0..5 {
        step(&mut e, 'y');
    }
    t.ok(
        6026,
        dims(&e) == resized.0 && image(&e).pixels == resized.1 && e.doc().modified(),
    );

    for id in 6030..=6033 {
        let mut e = base();
        save(&mut e);
        let saved = e.doc().modified();
        match id {
            6030 => clone_stroke(&mut e, 12),
            6031 => {
                e.picture_action(Action::Turn(Turn::Left));
            }
            6032 => {
                size(&mut e, 40, 30);
            }
            _ => {
                type_keys(&mut e, "x]");
                e.update(Key::Enter);
            }
        }
        land(&mut e);
        let changed = e.doc().modified();
        step(&mut e, 'z');
        let undo = e.doc().modified();
        step(&mut e, 'y');
        t.eq(
            id,
            [saved, changed, undo, e.doc().modified()],
            [false, true, false, true],
        );
    }
}

pub(super) fn run(t: &mut Checks) {
    history(t);
    retouch(t);
    transforms(t);
    resize(t);
    context(t);
    hints(t);
    review::run(t);
    baked::run(t);
    hover::run(t);
    sizes::run(t);
}

use crate::app::original_picture_output::{cancel_raster, stale_raster};
fn hot(e: &mut Editor, x: usize, y: usize, alt: bool) -> String {
    report(
        e,
        at(e, x, y, false, true),
        Button::None,
        Mods {
            alt,
            ..Default::default()
        },
    );
    pointer(e)
}
fn alt(e: &mut Editor, x: usize, y: usize) {
    report(
        e,
        at(e, x, y, true, false),
        Button::Left,
        Mods {
            alt: true,
            ..Default::default()
        },
    );
}
fn live(e: &Editor) -> Option<Live> {
    let mut cache = None;
    Live::sync(&mut cache, e.doc().id, Some((image(e), pic(e))));
    cache
}
fn row(e: &Editor) -> String {
    lines(e).into_iter().rev().nth(1).unwrap()
}
fn cloning() -> Editor {
    let mut e = tone('s');
    alt(&mut e, 45, 20);
    point(&mut e, 15, 20, true, false);
    point(&mut e, 18, 20, true, true);
    e
}
fn stroke(fx: &[Effect]) -> bool {
    matches!(fx, [Effect::Raster(Work::Stroke)])
}
fn retouch(t: &mut Checks) {
    let mut e = tone('s');
    let mut h = tone('h');
    t.eq(
        6034,
        [pic(&e).tool, pic(&h).tool],
        [Tool::Clone, Tool::Heal],
    );
    let no = paint(&mut e, 15, 20, 18, 20);
    t.ok(
        6035,
        e.status.contains("Clone needs a source") && pic(&e).draft.is_none() && !stroke(&no),
    );
    t.eq(
        6036,
        [hot(&mut e, 15, 20, false), hot(&mut e, 15, 20, true)],
        ["not-allowed", "cell"],
    );
    alt(&mut e, 45, 20);
    let icon = hot(&mut e, 15, 20, false);
    t.ok(
        6037,
        pic(&e)
            .source
            .is_some_and(|a| (a.x - 45.).abs() < 2. && (a.y - 20.).abs() < 2.)
            && icon == "crosshair"
            && marks(&e).iter().any(|m| m.0 == "cross"),
    );
    let mut arm = tone('s');
    arm.update(Key::Char('g'));
    let cursor = hot(&mut arm, 15, 20, false);
    t.ok(
        6038,
        pic(&arm).source_pick && cursor == "cell" && row(&arm).contains("Pick source"),
    );
    arm.update(Key::Esc);
    t.ok(6039, !pic(&arm).source_pick && arm.editing_picture());
    let mut arm = tone('s');
    arm.update(Key::Char('g'));
    point(&mut arm, 45, 20, true, false);
    t.ok(6040, !pic(&arm).source_pick && pic(&arm).source.is_some());

    let mut e = cloning();
    let p = pic(&e);
    t.ok(
        6041,
        live(&e).is_some_and(|l| !l.tint && l.pixel(15, 20).is_some())
            && p.source.is_some()
            && p.source_offset.is_none()
            && p.draft
                .as_ref()
                .and_then(|s| p.retouch_offset(s.a()))
                .is_some(),
    );
    let fx = release(&mut e, 18, 20);
    let operation = queued(pic(&e));
    t.ok(6042,stroke(&fx)&&e.picture_busy && matches!(operation,Some((Tool::Clone,Some(q))) if (q.x-30.).abs()<3. && q.y.abs()<3.));
    let mut b = cloning();
    let stop = release(&mut b, 18, 20);
    t.ok(6043, cancel_raster(&mut b, stop) && pic(&b).draft.is_none());
    let mut s = cloning();
    let work = release(&mut s, 18, 20);
    t.ok(6044, stale_raster(&mut s, work));

    let window = Some(Rect {
        x: 5,
        y: 5,
        w: 40,
        h: 30,
    });
    e.doc_mut().track_photo((60, 40), 1).unwrap();
    e.doc_mut().photo.as_mut().unwrap().crop = window;
    land(&mut e);
    let [r, g, b, _] = pixel(&e, 15, 20);
    t.ok(
        6045,
        r < 80
            && g < 120
            && b > 180
            && e.doc().photo.as_ref().and_then(|p| p.crop) == window
            && pic(&e).pinned(),
    );
    let next = paint(&mut e, 15, 30, 17, 30);
    t.ok(6046,stroke(&next)&&matches!((operation,queued(pic(&e))),(Some((Tool::Clone,Some(a))),Some((Tool::Clone,Some(b)))) if (a.x-b.x).abs()<1e-6&&(a.y-b.y).abs()<1e-6));
    t.ok(6047, row(&h).contains("Heal: auto"));
    point(&mut h, 15, 20, true, false);
    point(&mut h, 18, 20, true, true);
    let mask =
        live(&h).is_some_and(|l| l.tint && l.pixel(15, 20).is_some_and(|p| p[3] > 0 && p[3] < 255));
    let spot = release(&mut h, 18, 20);
    t.ok(
        6048,
        mask && stroke(&spot) && queued(pic(&h)) == Some((Tool::Heal, None)),
    );
    let mut h = tone('h');
    source(&mut h, 45., 20.);
    let note = row(&h);
    let heal = paint(&mut h, 15, 20, 17, 20);
    t.ok(
        6049,
        note.contains("Heal: from source")
            && stroke(&heal)
            && matches!(queued(pic(&h)), Some((Tool::Heal, Some(_)))),
    );
    let mut h = tone('h');
    source(&mut h, 45., 20.);
    h.update(Key::Backspace);
    t.ok(
        6050,
        pic(&h).source.is_none() && row(&h).contains("Heal: auto"),
    );
    let mut e = picture("/tmp/big.jpg", "JPEG", 60, 40, true);
    e.resize(24, 120);
    e.doc_mut().image = Some(two_tone().into());
    e.doc_mut().track_photo((120, 80), 2).unwrap();
    type_keys(&mut e, "eh");
    point(&mut e, 15, 20, true, false);
    t.ok(
        6051,
        e.status.contains("still being read")
            && e.doc().picture.as_ref().is_none_or(|p| p.draft.is_none()),
    );
}

fn pending() -> Editor {
    let mut e = base();
    type_keys(&mut e, "x]");
    e
}
fn is_work(fx: &[Effect], work: Work) -> bool {
    fx == [Effect::Raster(work)]
}
fn values(e: &Editor) -> [String; 3] {
    std::array::from_fn(|i| e.dialog.as_ref().map_or("", |d| d.value(i)).to_owned())
}
fn transforms(t: &mut Checks) {
    use Turn::*;
    let mut e = base();
    let raw = image(&e).pixels.clone();
    let turn = Work::Rotate(Right);
    let fx = e.picture_action(Action::Turn(Right));
    let plan = e.raster_plan(turn).unwrap();
    t.ok(
        6052,
        is_work(&fx, turn) && e.picture_busy && !plan.flattens(),
    );
    let mut b = base();
    let work = b.picture_action(Action::Turn(Right));
    t.ok(6053, cancel_raster(&mut b, work));
    let mut b = base();
    let work = b.picture_action(Action::Turn(Right));
    t.ok(6054, stale_raster(&mut b, work));
    e.raster_done(plan.run(|| false));
    let plain = dims(&e) == (60, 80) && snapshot_sizes(pic(&e)).is_empty();
    step(&mut e, 'z');
    t.ok(
        6055,
        plain && dims(&e) == (80, 60) && image(&e).pixels == raw,
    );

    let mut e = base();
    ink(&mut e, (5., 5.), (25., 25.), false);
    let fx = e.picture_action(Action::Turn(Horizontal));
    let work = Work::Rotate(Horizontal);
    let plan = e.raster_plan(work).unwrap();
    let flatten = plan.flattens() && is_work(&fx, work);
    e.raster_done(plan.run(|| false));
    let flat = pic(&e).layers.is_empty() && snapshot_sizes(pic(&e)).len() == 1;
    step(&mut e, 'z');
    t.ok(
        6056,
        flatten && flat && pic(&e).layers.len() == 1 && image(&e).pixels == raw,
    );

    let mut e = pending();
    let fx = e.picture_action(Action::Turn(Right));
    let crop = is_work(&fx, Work::Crop(None));
    // Rust carries deferred actions on the editor. Observe the continuation
    // from the completed crop as well as the initial request.
    let follow = if crop { land(&mut e) } else { vec![] };
    t.ok(6057, crop && is_work(&follow, turn));
    t.ok(6058, is_work(&follow, turn) && e.picture_busy);
    let mut e = pending();
    let fx = e.picture_action(Action::Resize);
    land(&mut e);
    t.ok(
        6059,
        is_work(&fx, Work::Crop(None))
            && field(&e, Kind::PictureResize)
            && values(&e)[0] == dims(&e).0.to_string(),
    );
    let mut e = base();
    e.update(Key::Char('x'));
    let fx = e.picture_action(Action::Turn(Vertical));
    t.ok(
        6060,
        is_work(&fx, Work::Rotate(Vertical)) && !pic(&e).cropping,
    );
}
fn resize_dialog() -> Editor {
    let mut e = base();
    e.picture_action(Action::Resize);
    e
}
// Test dialog validation at the same boundary as validateResizeDims. No
// worker should be launched with bad dimensions. The dialog only reads
// metadata, so the 100 MP test needs no large input or output allocation.
fn accepted((w, h): (usize, usize), a: &str, b: &str) -> (Option<(usize, usize)>, String) {
    let mut e = kitty_edit(pattern(1, 1));
    let im = std::sync::Arc::make_mut(e.doc_mut().image.as_mut().unwrap());
    (im.width, im.height) = (w, h);
    e.picture_action(Action::Resize);
    let d = e.dialog.as_mut().unwrap();
    d.fields[0] = Field::new("Width:", a);
    d.fields[1] = Field::new("Height:", b);
    let out = e.submit(0);
    let requested = match out.as_slice() {
        [Effect::Raster(Work::Resize(x, y))] => Some((*x, *y)),
        _ => None,
    };
    (requested, e.status)
}
fn resize(t: &mut Checks) {
    use Key::{BackTab, Backspace as Del, Char, Tab};
    let mut e = resize_dialog();
    t.ok(
        6061,
        field(&e, Kind::PictureResize)
            && values(&e) == ["80", "60", "100"]
            && e.dialog.as_ref().unwrap().checks[0].1,
    );
    type_keys(&mut e, "40");
    t.eq(6062, values(&e), ["40", "30", "50"]);
    keys(&mut e, [Tab, Del, Del, Char('9'), Char('0')]);
    t.eq(6063, values(&e), ["120", "90", "150"]);
    keys(&mut e, [Tab, Del, Del, Del, Char('2'), Char('5')]);
    t.eq(6064, values(&e), ["20", "15", "25"]);
    keys(
        &mut e,
        [
            Tab,
            Char(' '),
            BackTab,
            BackTab,
            BackTab,
            Del,
            Del,
            Char('5'),
            Char('0'),
        ],
    );
    t.eq(6065, &values(&e)[..2], ["50", "15"]);
    keys(&mut e, [Tab, Tab, Tab, Char(' ')]);
    t.eq(6066, &values(&e)[..2], ["50", "38"]);
    let src = (80, 60);
    let cases = [
        (src, "0", "60"),
        (src, "abc", "60"),
        (src, "700", "60"),
        ((1000, 1000), "1", "1000"),
        ((10000, 10000), "20000", "20000"),
        (src, "40", "30"),
    ];
    t.eq(
        6067,
        cases.map(|(d, a, b)| accepted(d, a, b).0),
        [None, None, None, None, None, Some((40, 30))],
    );
    let mut e = resize_dialog();
    type_keys(&mut e, "40");
    let fx = e.update(Key::Enter);
    t.ok(
        6068,
        e.dialog.is_none() && is_work(&fx, Work::Resize(40, 30)),
    );
    let mut e = resize_dialog();
    type_keys(&mut e, "999");
    let fx = e.update(Key::Enter);
    t.ok(
        6069,
        field(&e, Kind::PictureResize)
            && e.status.contains("Cannot upscale")
            && !fx.iter().any(|f| matches!(f, Effect::Raster(_))),
    );
}

fn popup(e: &mut Editor, x: usize, y: usize) {
    report(e, at(e, x, y, true, false), Button::Right, Mods::default());
}
fn labels(e: &Editor) -> Vec<&str> {
    e.menu
        .as_ref()
        .filter(|m| m.bar.is_none())
        .map(|m| m.items.iter().map(|i| i.label.as_str()).collect())
        .unwrap_or_default()
}
fn choose(e: &mut Editor, label: &str) -> Vec<Effect> {
    let Some(i) = labels(e).iter().position(|s| *s == label) else {
        return vec![];
    };
    e.menu.as_mut().unwrap().selected = i;
    e.update(Key::Enter)
}
fn context(t: &mut Checks) {
    let open = || {
        let mut e = kitty_edit(two_tone());
        popup(&mut e, 10, 20);
        e
    };
    let mut e = open();
    let ls = labels(&e);
    t.ok(
        6070,
        [
            "Set Source Here",
            "Pick Colour Here",
            "Rotate Right 90°",
            "Resize…",
            "Copy Image",
            "Done Editing",
        ]
        .iter()
        .all(|s| ls.contains(s))
            && !ls.contains(&"Clear Source")
            && !ls.iter().any(|s| s.starts_with("Undo")),
    );
    let covered = e.overlay_protocol(image(&e)).is_none();
    e.update(Key::Esc);
    t.ok(6071, covered && e.overlay_protocol(image(&e)).is_some());
    let mut e = kitty_edit(two_tone());
    e.update(Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    let ls = labels(&e);
    t.ok(
        6072,
        !ls.contains(&"Set Source Here")
            && !ls.contains(&"Pick Colour Here")
            && ls.contains(&"Rotate Left 90°")
            && ls.contains(&"Done Editing"),
    );
    let mut e = kitty_edit(two_tone());
    ink(&mut e, (5., 5.), (15., 15.), true);
    e.update(Key::Char('h'));
    paint(&mut e, 10, 20, 12, 20);
    land(&mut e);
    source(&mut e, 45., 20.);
    step(&mut e, 'z');
    popup(&mut e, 10, 20);
    t.ok(
        6073,
        ["Undo Rect", "Redo Heal", "Clear Source"]
            .iter()
            .all(|s| labels(&e).contains(s)),
    );
    let mut fresh = tone('x');
    popup(&mut fresh, 10, 20);
    let mut crop = tone('x');
    crop.update(Key::Char(']'));
    popup(&mut crop, 10, 20);
    let a = labels(&fresh);
    let b = labels(&crop);
    t.ok(
        6074,
        a.contains(&"Cancel Crop")
            && !a.contains(&"Apply Crop")
            && ["Apply Crop", "Reset Crop", "Cancel Crop"]
                .iter()
                .all(|s| b.contains(s)),
    );
    let mut e = open();
    choose(&mut e, "Set Source Here");
    let set = pic(&e).source.is_some();
    popup(&mut e, 10, 20);
    choose(&mut e, "Clear Source");
    let turn = choose(&mut open(), "Rotate Right 90°");
    choose(&mut crop, "Cancel Crop");
    t.eq(
        6075,
        [
            set,
            pic(&e).source.is_none(),
            is_work(&turn, Work::Rotate(Turn::Right)),
            !pic(&crop).cropping,
        ],
        [true; 4],
    );

    let sample = |x| {
        let mut e = kitty_edit(two_tone());
        popup(&mut e, x, 20);
        choose(&mut e, "Pick Colour Here");
        pic(&e).style.color
    };
    let mut e = kitty_edit(two_tone());
    ink(&mut e, (5., 5.), (25., 35.), true);
    let p = state(&mut e);
    std::sync::Arc::make_mut(&mut p.layers[0]).style.color = [220, 40, 40, 255];
    p.pointer = Some(Point::new(15., 20.));
    e.picture_action(Action::Sample);
    t.eq(
        6076,
        [sample(10), sample(45), pic(&e).style.color],
        [[30, 200, 60, 255], [40, 80, 220, 255], [220, 40, 40, 255]],
    );

    use Action::{Pick, Resize, Turn as Rotate};
    let transforms = |e: &Editor| {
        let menu = e.menu_items(1);
        [
            Pick(Tool::Crop),
            Rotate(Turn::Left),
            Rotate(Turn::Right),
            Rotate(Turn::Half),
            Rotate(Turn::Horizontal),
            Rotate(Turn::Vertical),
            Resize,
        ]
        .map(|a| menu.iter().any(|i| i.action == Menu::Picture(a)))
    };
    let mut e = kitty_edit(two_tone());
    let editing = transforms(&e);
    e.update(Key::Char('e'));
    t.eq(6077, [editing, transforms(&e)], [[true; 7], [false; 7]]);
}

fn hints(t: &mut Checks) {
    use crate::editor::{original_hint_bar::image_hints, test_hints};
    for (id, width, c, h) in [(6078, 120, "Clone", "Heal"), (6079, 80, "S", "H")] {
        let mut e = editing();
        e.resize(24, width);
        let click = |tool, label: &str| {
            e.picture_bar().into_iter().any(|(x, s, a)| {
                a == Action::Pick(tool) && s.contains(label) && e.picture_bar_hit(x) == Some(a)
            })
        };
        t.ok(id, click(Tool::Clone, c) && click(Tool::Heal, h));
    }
    let clone = tone('s');
    let mut from = tone('s');
    source(&mut from, 45., 20.);
    let heal = tone('h');
    let mut src = tone('h');
    source(&mut src, 45., 20.);
    let mut pick = tone('s');
    pick.update(Key::Char('g'));
    let label = |e: &Editor, s: &str| test_hints(e).iter().any(|h| h.1 == s);
    let key = |e: &Editor, k: &str, want: Key| {
        test_hints(e)
            .iter()
            .any(|h| h.0 == k && h.2.as_ref() == Some(&want))
    };
    let states = [&clone, &from, &heal, &src, &pick];
    t.ok(
        6080,
        label(&clone, "Set source")
            && test_hints(&clone)
                .iter()
                .any(|h| h.0 == "G" && h.1 == "Source" && h.2 == Some(Key::Char('g')))
            && label(&from, "Clone")
            && label(&from, "Clear")
            && key(&from, "Bksp", Key::Backspace),
    );
    t.ok(
        6081,
        label(&heal, "Heal: auto")
            && !label(&heal, "Auto")
            && label(&src, "Heal: from source")
            && label(&src, "Auto")
            && states.iter().all(|e| {
                !["PickSrc", "Heal:src", "Heal:auto", "SetSource", "ClearSrc"]
                    .iter()
                    .any(|s| label(e, s))
            }),
    );
    t.ok(
        6082,
        label(&pick, "Set source") && key(&pick, "Esc", Key::Esc),
    );
    let fits = |w, e: &Editor| {
        let v = image_hints(e, w);
        v.len() == test_hints(e).len() && v.iter().all(|h| h.1)
    };
    let wheel = |e: &Editor| {
        let row = image_hints(e, 80);
        ["Size", "Zoom"]
            .iter()
            .all(|s| row.iter().any(|h| h.0 == *s && h.1))
    };
    t.ok(
        6083,
        states.iter().all(|e| fits(120, e))
            && fits(80, &pick)
            && states[..4].iter().all(|e| wheel(e)),
    );
}

#[path = "image_review.rs"]
mod review;

#[path = "baked_history.rs"]
mod baked;

#[path = "hover.rs"]
mod hover;

#[path = "brush_size.rs"]
mod sizes;
