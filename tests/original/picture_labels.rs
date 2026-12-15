//! Text card, annotation layout, insertion and the transient caret.
use super::*;
use crate::{
    dialog::Rect,
    input::Nav,
    picture::{Shape, font::original_label, palette::Card},
    render::{gui::Surface, original_wire::marks},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
pub(super) fn click(e: &mut Editor, a: Action) -> bool {
    let Some(r) = e.tools_rect() else {
        return false;
    };
    let Some(c) = pic(e).controls(r).into_iter().find(|c| c.action == a) else {
        return false;
    };
    for press in [true, false] {
        e.update(Key::CellMouse(mouse(c.rect.x, c.rect.y, press, false)));
    }
    true
}
pub(super) fn fits(p: &Picture, rect: Rect) -> bool {
    let controls = p.controls(rect);
    !controls.is_empty()
        && controls.iter().all(|c| {
            let r = c.rect;
            r.w > 0
                && r.h > 0
                && rect.contains(r.x, r.y)
                && rect.contains(r.x + r.w - 1, r.y + r.h - 1)
        })
        && (rect.y..rect.y + rect.h).all(|y| {
            (rect.x..rect.x + rect.w)
                .all(|x| controls.iter().filter(|c| c.rect.contains(x, y)).count() <= 1)
        })
}
fn card(t: &mut Checks) {
    let text = Action::Pick(Tool::Text);
    let button = |e: &mut Editor| click(e, text);
    let open = |e: &Editor| pic(e).panel.card == Card::Text;
    let mut e = editing();
    e.update(Key::Tab);
    let selected = button(&mut e) && pic(&e).tool == Tool::Text && !open(&e);
    let rect = e.tools_rect();
    let expanded = button(&mut e) && open(&e);
    t.ok(
        5586,
        selected && expanded && button(&mut e) && !open(&e) && e.tools_rect() == rect,
    );
    button(&mut e);
    t.ok(
        5590,
        [30, 38].into_iter().all(|w| {
            [12, 22]
                .into_iter()
                .all(|h| fits(pic(&e), Rect { x: 0, y: 0, w, h }))
        }),
    );
    let mut pen = editing();
    pen.update(Key::Tab);
    button(&mut pen);
    button(&mut pen);
    let pen_closed = click(&mut pen, Action::Pick(Tool::Pen)) && !open(&pen);
    point(&mut e, 140, 30, true, false);
    type_keys(&mut e, "AVt");
    let live = |e: &Editor| {
        pic(e).layers.is_empty() && pic(e).draft.as_ref().is_some_and(|s| s.text == "AVt")
    };
    let first = live(&e) && open(&e);
    let folded = button(&mut e) && live(&e) && !open(&e);
    button(&mut e);
    let closed = click(&mut e, Action::Fold) && live(&e) && !open(&e);
    let back = button(&mut e) && open(&e);
    let mut styled = true;
    for action in [
        Action::Family(1),
        Action::Bold,
        Action::Italic,
        Action::Align(2),
        Action::Outline(3),
        Action::Stroke(1),
        Action::Kern,
        Action::Spacing(1),
    ] {
        styled &= click(&mut e, action);
    }
    t.ok(
        5587,
        first && folded && closed && back && styled && live(&e),
    );
    let prefs = |s: &Style| {
        (
            s.mono, s.bold, s.italic, s.align, s.outline, s.stroke, s.kern, s.spacing,
        )
    };
    let st = prefs(&pic(&e).style);
    let color = click(&mut e, Action::Slot(true)) && pic(&e).panel.card == Card::Color(true);
    let reopened = button(&mut e) && open(&e);
    t.ok(5589, color && reopened && pen_closed);
    e.update(Key::Enter);
    let same = |p: &Picture| matches!(p.layers.as_slice(),[s] if prefs(&s.style)==st);
    let placed = same(pic(&e));
    let reset = click(&mut e, Action::ResetText) && same(pic(&e));
    keys(&mut e, [Key::Ctrl('z'), Key::Ctrl('y')]);
    t.eq(
        5588,
        (st, placed, reset, same(pic(&e))),
        ((true, false, true, 2, 3, 12, false, 2), true, true, true),
    );
}
fn layout(t: &mut Checks) {
    let plain = Style {
        color: [10, 20, 30, 255],
        size: 20.,
        kern: false,
        outline: 1,
        ..Default::default()
    };
    let draw = |style, text: &str| {
        let mut s = Shape::new(Tool::Text, style, Point::new(90., 20.));
        s.text = text.to_owned();
        original_label::draw(&s)
    };
    let layers = |outline| {
        let mut colors = draw(Style { outline, ..plain }, "A")
            .into_iter()
            .map(|(_, _, ink)| ink)
            .collect::<Vec<_>>();
        // Four translated passes form a single outline.
        colors.dedup();
        colors.len()
    };
    t.eq(5591, (layers(1), layers(0)), (2, 1));
    let xs = |style, text| {
        draw(style, text)
            .into_iter()
            .filter_map(|(_, p, c)| (c == plain.color).then_some(p.x))
            .collect::<Vec<_>>()
    };
    let [center, right] = [1, 2].map(|align| xs(Style { align, ..plain }, "AA"));
    t.ok(
        5592,
        matches!((&*center,&*right),([a,..],[b,..])if b<a&&*a<90.),
    );
    let kern = Style {
        kern: true,
        ..plain
    };
    t.ok(
        5593,
        matches!((&*xs(plain,"AB"),&*xs(kern,"AB")),([a,b],[c,d])if a==c&&(b-d-1.).abs()<1e-6)
            && xs(plain, "BA") == xs(kern, "BA"),
    );
    t.ok(5594,matches!((&*xs(plain,"AA"),&*xs(Style{spacing:10,..plain},"AA")),([a,b],[c,d])if a==c&&(d-b-2.).abs()<1e-6));
    let s = "A A\nAAAAAA\nA A";
    let left = xs(plain, s);
    let mut e = editing();
    e.picture_action(Action::Align(3));
    let full = xs(
        Style {
            align: pic(&e).style.align,
            ..plain
        },
        s,
    );
    t.ok(
        5595,
        full.len() >= 3 && left.len() >= 3 && full[2] > left[2] && full.last() == left.last(),
    );
    state(&mut e).style = plain;
    e.picture_action(Action::Spacing(100));
    e.picture_action(Action::Stroke(-100));
    t.eq(5596, (pic(&e).style.spacing, pic(&e).style.stroke), (50, 2));
}
pub(super) fn run(t: &mut Checks) {
    card(t);
    layout(t);
    caret(t);
    editing_labels(t);
}

fn label_at(x: usize, y: usize) -> Editor {
    let mut e = editing();
    e.update(Key::Char('t'));
    point(&mut e, x, y, true, false);
    e
}
fn draft(e: &Editor) -> Option<(&str, usize)> {
    pic(e).text.as_ref().map(|f| (f.text.as_str(), f.cursor))
}
fn art(e: &Editor) -> (u64, u64, u64) {
    let p = pic(e);
    (
        p.generation,
        p.state,
        crate::picture::original_annotation::saved_id(p),
    )
}
pub(super) fn gui(surface: &mut Surface, e: &Editor) -> Vec<[u8; 4]> {
    surface.frame(e, (800, 480), false);
    surface.image().pixels.clone()
}
fn caret(t: &mut Checks) {
    let tick = |e: &mut Editor, key: &mut Option<(u64, u64)>, blink: &mut Instant, now| {
        crate::app::tick_picture_caret(e, key, blink, || now)
    };
    let mut e = editing();
    e.update(Key::Char('t'));
    let mut owner = None;
    let start = Instant::now();
    let mut blink = start;
    let period = Duration::from_millis(520);
    let visible = |e: &Editor| marks(e).iter().any(|m| m.0 == "caret");
    tick(&mut e, &mut owner, &mut blink, start);
    let idle = owner.is_none();
    point(&mut e, 40, 30, true, false);
    tick(&mut e, &mut owner, &mut blink, start);
    let empty = owner.is_some() && visible(&e);
    tick(&mut e, &mut owner, &mut blink, start + period);
    t.ok(5597, idle && empty && !visible(&e));
    e.update(Key::Char('A'));
    let now = start + 2 * period;
    tick(&mut e, &mut owner, &mut blink, now);
    let typed = owner;
    let before = art(&e);
    let shown = visible(&e);
    let off = tick(&mut e, &mut owner, &mut blink, now + period) && !visible(&e);
    let stable = art(&e) == before && draft(&e) == Some(("A", 1)) && !e.doc().modified();
    let on = tick(&mut e, &mut owner, &mut blink, now + 2 * period) && visible(&e);
    t.eq(5598, (shown, off, stable, on), (true, true, true, true));
    tick(&mut e, &mut owner, &mut blink, now + 3 * period);
    e.update(Key::Char('B'));
    // A due tick from before the edit cannot hide the new caret.
    tick(&mut e, &mut owner, &mut blink, now + 4 * period);
    let more = visible(&e) && owner != typed;
    e.update(Key::Focus(false));
    let hidden = !visible(&e);
    e.update(Key::Focus(true));
    t.ok(5599, more && hidden && visible(&e));
    let editor = || {
        let mut e = label_at(40, 30);
        e.update(Key::Char('A'));
        e
    };
    let finish = |k, hide| {
        let mut e = editor();
        let (mut key, mut last) = (None, start);
        tick(&mut e, &mut key, &mut last, start);
        if hide {
            tick(&mut e, &mut key, &mut last, start + period);
        }
        e.update(k);
        tick(&mut e, &mut key, &mut last, start + 2 * period);
        (
            key,
            pic(&e)
                .layers
                .iter()
                .map(|s| (s.text.clone(), s.a()))
                .collect::<Vec<_>>(),
        )
    };
    let placed = finish(Key::Enter, true);
    t.ok(
        5600,
        finish(Key::Function(10, Mods::default()), false)
            .0
            .is_none()
            && finish(Key::Esc, false).0.is_none()
            && placed.0.is_none()
            && placed == finish(Key::Enter, false),
    );
    let mut g = editor();
    g.caps = crate::caps::Caps::window((10, 20));
    let (mut timer, mut time) = (None, start);
    let mut surface = Surface::default();
    tick(&mut g, &mut timer, &mut time, start);
    let a = gui(&mut surface, &g);
    tick(&mut g, &mut timer, &mut time, start + period);
    let b = gui(&mut surface, &g);
    let fresh = gui(&mut Surface::default(), &g);
    tick(&mut g, &mut timer, &mut time, start + 2 * period);
    let c = gui(&mut surface, &g);
    g.update(Key::Esc);
    let d = gui(&mut surface, &g);
    t.eq(
        5601,
        (
            a != b,
            a == c,
            b == fresh,
            d == gui(&mut Surface::default(), &g),
            pic(&g).draft.is_none(),
        ),
        (true, true, true, true, true),
    );
}
fn ctrl(e: &mut Editor, x: usize) {
    for press in [true, false] {
        let mut m = at(e, x, 30, press, false);
        m.mods.ctrl = true;
        send(e, m);
    }
}
fn nav(n: Nav) -> Key {
    Key::Nav(n, Mods::default())
}
fn two() -> Editor {
    let mut e = editing();
    e.update(Key::Char('t'));
    state(&mut e).style = Style {
        align: 2,
        bold: true,
        color: [20, 50, 90, 255],
        ..Style::default()
    };
    for (x, text) in [(90, "AB"), (170, "AA")] {
        point(&mut e, x, 25, true, false);
        keys(&mut e, [Key::Paste(text.into()), Key::Enter]);
    }
    state(&mut e).style = Style::default();
    e
}
fn editing_labels(t: &mut Checks) {
    use Nav::*;
    let empty = || label_at(40, 25);
    let paste = |s: &str| Key::Paste(s.to_owned());
    let mut e = empty();
    keys(
        &mut e,
        [
            paste("AβCD"),
            nav(Left),
            nav(Left),
            Key::Backspace,
            Key::Char('B'),
            nav(Delete),
            paste("C"),
        ],
    );
    let ok = draft(&e) == Some(("ABCD", 3));
    keys(&mut e, [nav(Right), Key::Char('!')]);
    let mut cap = empty();
    keys(&mut cap, [paste("AB"), nav(Left), paste(&"x".repeat(2000))]);
    let want = format!("A{}B", "x".repeat(1998));
    t.ok(
        5602,
        ok && draft(&e) == Some(("ABCD!", 5)) && draft(&cap) == Some((want.as_str(), 1999)),
    );
    let multi = || {
        let mut e = empty();
        keys(&mut e, [paste("AAA\nA\nAAA"), nav(Left)]);
        e
    };
    let mut e = multi();
    let text = "AAA\nA\nAAA";
    e.update(nav(Up));
    let mut again = multi();
    keys(&mut again, [nav(Up), nav(Up)]);
    let mut down = multi();
    keys(&mut down, [nav(Up), nav(Down)]);
    t.eq(
        5603,
        (draft(&e), draft(&again), draft(&down)),
        (Some((text, 5)), Some((text, 2)), draft(&multi())),
    );
    keys(&mut e, [nav(End), nav(Right), Key::ModEnter]);
    let mut join = multi();
    keys(&mut join, [nav(Home), Key::Backspace]);
    let mut zero = empty();
    keys(&mut zero, [nav(Left), Key::Backspace, nav(Delete)]);
    t.eq(
        5604,
        (draft(&join), draft(&e), draft(&zero)),
        (
            Some(("AAA\nAAAA", 5)),
            Some(("AAA\nA\n\nAAA", 7)),
            Some(("", 0)),
        ),
    );
    let mut e = two();
    let original = pic(&e).layers.clone();
    let old = art(&e);
    let same = |p: &Picture| {
        p.layers.len() == original.len()
            && p.layers
                .iter()
                .zip(&original)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    };
    ctrl(&mut e, 90);
    let opened = art(&e);
    let p = pic(&e);
    let correct = draft(&e) == Some(("AB", 2))
        && p.style.align == 2
        && p.style.bold
        && p.style.color == [20, 50, 90, 255]
        && p.replacing == Some(0)
        && same(p);
    keys(&mut e, [nav(Left), Key::Char('A')]);
    t.ok(
        5605,
        correct && same(pic(&e)) && opened == art(&e) && opened != old,
    );
    let mut miss = two();
    ctrl(&mut miss, 90);
    keys(&mut miss, [nav(Left), Key::Char('A')]);
    ctrl(&mut miss, 8);
    let mut cancel = two();
    ctrl(&mut cancel, 90);
    keys(&mut cancel, [nav(Left), Key::Char('A')]);
    ctrl(&mut cancel, 90);
    let moved = draft(&cancel) == Some(("AAB", 3));
    cancel.update(Key::Esc);
    let mut unchanged = two();
    ctrl(&mut unchanged, 90);
    unchanged.update(Key::Enter);
    let preserved = |e: &Editor| {
        pic(e).state == old.1 && pic(e).layers.iter().map(|s| &*s.text).eq(["AB", "AA"])
    };
    t.eq(
        5606,
        (
            draft(&miss) == draft(&e),
            moved,
            preserved(&cancel),
            preserved(&unchanged),
        ),
        (true, true, true, true),
    );
    e.update(Key::Enter);
    let replacement = |p: &Picture| matches!(p.layers.as_slice(),[a,b] if a.a()==original[0].a()&&a.text=="AAB"&&a.style.color==[20,50,90,255]&&a.style.bold&&a.style.align==2&&Arc::ptr_eq(b,&original[1]));
    let placed = replacement(pic(&e));
    e.update(Key::Ctrl('z'));
    let undo = same(pic(&e));
    e.update(Key::Ctrl('y'));
    let redo = replacement(pic(&e));
    let mut remove = two();
    ctrl(&mut remove, 90);
    keys(&mut remove, [Key::Backspace, Key::Backspace, Key::Enter]);
    let removed = matches!(pic(&remove).layers.as_slice(),[b]if b.text=="AA");
    remove.update(Key::Ctrl('z'));
    t.eq(
        5607,
        (placed, undo, redo, removed, preserved(&remove)),
        (true, true, true, true, true),
    );
}
