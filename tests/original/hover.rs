//! Buttonless motion, stale sprite suppression and the size/zoom split.
use super::*;
use crate::{picture::original_annotation::seed_turn, render::original_wire::brush::diameter};
fn view() -> Editor {
    let mut e = picture("/tmp/hover.png", "PNG", 80, 60, true);
    e.resize(24, 80);
    e.doc_mut().image = Some(pattern(80, 60).into());
    e
}
fn tool(c: char) -> Editor {
    let mut e = edit(view());
    e.update(Key::Char(c));
    e
}
fn hover(e: &mut Editor, x: usize, y: usize) {
    report(e, at(e, x, y, false, true), Button::None, Mods::default());
}
fn cell(e: &mut Editor, x: usize, y: usize) {
    let mut m = mouse(x, y, false, true);
    m.button = Button::None;
    e.update(Key::CellMouse(m));
}
fn hovered() -> Editor {
    let mut e = tool('h');
    hover(&mut e, 20, 15);
    hover(&mut e, 35, 25);
    e
}
fn motion(t: &mut Checks) {
    let mut e = view();
    cell(&mut e, 40, 10);
    t.ok(
        6160,
        e.doc()
            .picture
            .as_ref()
            .is_none_or(|p| p.hover.is_none() && p.overlay == 0)
            && marks(&e).is_empty(),
    );
    let mut e = tool('h');
    // Sprites::update keys on the actual wanted sprite, separately from
    // the base generation and drawing state. No numeric hover counter.
    let key = |e: &Editor| (pic(e).generation, pic(e).state);
    let g = key(&e);
    let a = marks(&e);
    hover(&mut e, 20, 15);
    let b = marks(&e);
    let q = pic(&e).hover;
    let first = q.is_some() && b != a && key(&e) == g;
    hover(&mut e, 35, 25);
    let c = marks(&e);
    t.ok(
        6161,
        first && pic(&e).hover.is_some() && pic(&e).hover != q && c != b && key(&e) == g,
    );
    let l = e.layout();
    let moved = [
        (l.left + 2, 1),
        (5, 0),
        (10, e.rows - 1),
        (e.cols - 1, l.top + 3),
        (l.left, l.top),
    ]
    .map(|(x, y)| {
        let mut e = hovered();
        cell(&mut e, x, y);
        pic(&e).hover.is_none() && key(&e) == g && marks(&e) != c
    });
    t.eq(6162, moved, [true; 5]);
    let old = pic(&e).hover;
    let keep = [']', 'p', 'm', 's'].map(|ch| {
        let before = (marks(&e), pic(&e).tool);
        e.update(Key::Char(ch));
        pic(&e).hover == old && key(&e) == g && (marks(&e), pic(&e).tool) != before
    });
    t.eq(6163, keep, [true; 4]);
    let mut rect = hovered();
    rect.update(Key::Char('r'));
    let clear = pic(&rect).hover.is_none();
    let before = marks(&rect);
    hover(&mut rect, 25, 20);
    let mut line = hovered();
    line.update(Key::Char('l'));
    t.ok(
        6164,
        clear && pic(&rect).hover.is_none() && marks(&rect) == before && pic(&line).hover.is_none(),
    );
    let ctx = Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    );
    let hidden = [
        Some(Key::Alt('e')),
        Some(ctx.clone()),
        None,
        Some(Key::Char('x')),
        Some(Key::Char('g')),
        Some(Key::Char('e')),
    ]
    .map(|k| {
        let mut e = hovered();
        if let Some(key) = k {
            e.update(key);
        } else {
            e.picture_action(Action::Resize);
        }
        pic(&e).hover.is_none()
    });
    t.eq(6165, hidden, [true; 6]);
    let mut e = hovered();
    let canvas = hot(&mut e, 20, 15, false);
    cell(&mut e, l.left + 2, 1);
    let bar = pointer(&e);
    let mut e = hovered();
    e.update(ctx);
    let menu = hot(&mut e, 20, 15, false);
    t.ok(
        6166,
        canvas == "crosshair" && bar != "crosshair" && menu != "crosshair",
    );
}
fn drag_and_focus(t: &mut Checks) {
    let start = |c| {
        let mut e = tool(c);
        hover(&mut e, 20, 15);
        let had = pic(&e).hover.is_some();
        point(&mut e, 20, 15, true, false);
        let press = had && pic(&e).hover.is_none() && pic(&e).draft.is_some();
        (e, press)
    };
    let cancel = |c, k| {
        let (mut e, pressed) = start(c);
        e.update(k);
        pressed && pic(&e).hover.is_none() && pic(&e).draft.is_none()
    };
    let (mut e, _) = start('p');
    state(&mut e).hover = Some(Point::new(20., 15.));
    state(&mut e).cancel();
    t.eq(
        6169,
        [
            cancel('p', Key::Esc),
            cancel('p', Key::Ctrl('z')),
            cancel('h', Key::Esc),
            pic(&e).hover.is_none(),
        ],
        [true; 4],
    );
    let mut e = hovered();
    let before = pic(&e).hover;
    let owner = (e.active, e.terminal.focused, e.explorer.focused);
    e.update(Key::Focus(true));
    let kept = pic(&e).hover == before;
    e.update(Key::Focus(false));
    let mut busy = hovered();
    busy.picture_busy = true;
    busy.raster = Some(Work::Stroke);
    busy.update(Key::Focus(false));
    t.ok(
        6170,
        kept && pic(&e).hover.is_none()
            && owner == (e.active, e.terminal.focused, e.explorer.focused)
            && pic(&busy).hover.is_none(),
    );
    let mut e = kitty_edit(pattern(40, 30));
    e.doc_mut().track_photo((160, 120), 4).unwrap();
    let diameters = [Tool::Clone, Tool::Heal].map(|t| {
        e.picture_action(Action::Pick(t));
        state(&mut e).hover = Some(Point::new(10., 7.5));
        diameter(&e, 20)
    });
    e.canvas_pointer(
        mouse(1, 1, true, false),
        Point::new(10., 7.5),
        false,
        Tool::Heal,
    );
    let draft = live(&e).is_some() && pic(&e).draft.is_some();
    e.canvas_pointer(
        mouse(1, 1, false, false),
        Point::new(10., 7.5),
        true,
        Tool::Heal,
    );
    let radius = crate::picture::retouch::original_retouch::stroke_radius(pic(&e)).map(|r| r * 4.);
    t.eq(
        6171,
        (diameters, draft, radius),
        ([Some(40); 2], true, Some(4.)),
    );
}
fn restore(t: &mut Checks) {
    let paths = |seen: bool| {
        let mut pen = tool('p');
        if seen {
            hover(&mut pen, 18, 14);
        }
        let detected = pic(&pen).hover.is_some() == seen;
        paint(&mut pen, 20, 15, 25, 15);
        let fresh = || {
            let mut e = if seen { hovered() } else { edit(view()) };
            e.update(Key::Char('s'));
            e
        };
        let mut e = fresh();
        alt(&mut e, 20, 15);
        let mut g = fresh();
        g.update(Key::Char('g'));
        point(&mut g, 20, 15, true, false);
        [
            detected,
            pic(&pen).hover.is_some(),
            pic(&e).hover.is_some(),
            pic(&g).hover.is_some(),
        ]
    };
    t.eq(6172, paths(false), [true, false, false, false]);
    let mut e = hovered();
    source(&mut e, 20., 15.);
    let mut ctx = hovered();
    popup(&mut ctx, 20, 15);
    choose(&mut ctx, "Set Source Here");
    t.eq(
        6173,
        (
            paths(true),
            pic(&e).hover.is_none(),
            pic(&ctx).source.is_some() && pic(&ctx).hover.is_none(),
        ),
        ([true; 4], true, true),
    );
    let mut e = hovered();
    let n = pic(&e).brush;
    click_bar(&mut e, Action::Size(1));
    t.ok(6174, pic(&e).hover.is_none() && pic(&e).brush == n + 1);
    // No worker runs here. The Rust trigger reads the actual pixel count.
    let mut e = tool('h');
    let im = std::sync::Arc::make_mut(e.doc_mut().image.as_mut().unwrap());
    im.width = 4000;
    im.height = 4000;
    im.pixels = vec![[0; 4]; 4000 * 4000];
    seed_turn(state(&mut e));
    let checks = [false, true].map(|redo| {
        if redo {
            e.cancel_raster();
            crate::picture::original_annotation::shift_turn(state(&mut e));
        }
        state(&mut e).hover = Some(Point::new(100., 100.));
        let fx = e.update(Key::Ctrl(if redo { 'y' } else { 'z' }));
        matches!(fx.as_slice(),[Effect::Raster(Work::History(r,_))] if *r==redo)
            && e.picture_busy
            && pic(&e).hover.is_none()
    });
    t.eq(6175, checks, [true; 2]);
}
pub(super) fn run(t: &mut Checks) {
    motion(t);
    drag_and_focus(t);
    restore(t);
}
