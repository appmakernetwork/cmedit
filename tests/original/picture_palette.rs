//! ImageEditSpec floating palette, selection, eraser and area filters.
use super::*;
use crate::{dialog::Rect, picture::palette::Card, render::gui::Surface};
const ORANGE: [u8; 4] = [0xfb, 0x8c, 0, 255];
const RED: [u8; 4] = [0xe5, 0x39, 0x35, 255];
fn opened() -> Editor {
    let mut e = png();
    e.update(Key::Char('e'));
    e
}
fn cell(e: &mut Editor, x: usize, y: usize, press: bool, drag: bool) {
    e.update(Key::CellMouse(mouse(x, y, press, drag)));
}
fn down(e: &mut Editor, x: usize, y: usize) {
    cell(e, x, y, true, false)
}
fn fit(t: &mut Checks) {
    let fallback = |e: &Editor| e.tools_rect().is_none() && e.layout().top == 2;
    let mut e = opened();
    let full = e.tools_rect().is_some() && e.layout().top == 1;
    let h = e.layout().view.height;
    e.update(Key::Tab);
    let hidden = fallback(&e) && e.layout().view.height + 1 == h;
    e.update(Key::Tab);
    t.ok(5608, full && hidden && e.tools_rect().is_some());
    let mut tight = opened();
    tight.resize(15, 80);
    let exact = tight.tools_rect().is_some();
    tight.resize(14, 80);
    let short = fallback(&tight);
    e.update(Key::Char('x'));
    let crop = fallback(&e);
    e.update(Key::Esc);
    let mut huge = opened();
    huge.caps.receive("[6;80;65t");
    t.eq(
        5609,
        (
            exact,
            short,
            crop,
            fallback(&huge),
            e.tools_rect().is_some(),
        ),
        (true, true, true, true, true),
    );
    let mut p = opened();
    let r = p.tools_rect().unwrap();
    down(&mut p, r.x + 1, r.y + 9);
    t.eq(
        5613,
        [(80, 24), (33, 16), (28, 16)].map(|(cols, rows)| {
            p.resize(rows + 3, cols + usize::from(p.config.vertical_bar));
            p.tools_rect().map(|r| (r.w, r.h))
        }),
        [Some((38, 22)), Some((33, 12)), Some((10, 12))],
    );
    let p = Picture::default();
    t.ok(
        5630,
        [10, 30, 38].into_iter().all(|w| {
            [12, 22].into_iter().all(|h| {
                let r = Rect { x: 0, y: 0, w, h };
                let controls = p.controls(r);
                labels::fits(&p, r)
                    && TOOLS.iter().all(|&(tool, _, _)| {
                        controls.iter().any(|c| c.action == Action::Pick(tool))
                    })
            })
        }),
    );
}
fn swatches(t: &mut Checks) {
    let r = opened().tools_rect().unwrap();
    let (x, y) = (r.x, r.y);
    let open = |second| {
        let mut p = opened();
        down(&mut p, x + if second { 5 } else { 1 }, y + 9);
        p
    };
    let secondary = || {
        let mut e = open(true);
        down(&mut e, x + 17, y + 11);
        e
    };
    let mut e = secondary();
    let second = pic(&e).secondary;
    e.update(Key::Char('w'));
    let primary = pic(&e).style.color;
    down(&mut e, x + 8, y + 9);
    t.eq(
        5610,
        (
            second,
            primary,
            pic(&e).style.color,
            pic(&e).draft.is_none(),
        ),
        (ORANGE, ORANGE, RED, true),
    );
    let mut sample = open(false);
    let style = |e: &Editor| {
        (
            pic(e).style.color,
            pic(e).secondary,
            pic(e).panel.recent.clone(),
            pic(e).panel.card,
        )
    };
    let orig = style(&sample);
    let scrub = || {
        let mut e = open(false);
        down(&mut e, x + 20, y + 2);
        cell(&mut e, x + 33, y + 3, true, true);
        e
    };
    let mut s = scrub();
    s.update(Key::Esc);
    let cancel = style(&s) == orig;
    let mut s = scrub();
    let before = style(&s);
    cell(&mut s, x + 33, y + 3, false, false);
    t.eq(
        5611,
        (
            cancel,
            before.2 == orig.2,
            pic(&s).style.color == before.0,
            pic(&s).panel.recent.len(),
            pic(&s).panel.drag.is_none(),
        ),
        (true, true, true, 1, true),
    );
    down(&mut sample, x + 36, y);
    let closed = sample.tools_rect() == Some(r) && pic(&sample).panel.card == Card::Closed;
    let mut field = open(false);
    down(&mut field, x + 20, y + 2);
    t.ok(
        5612,
        closed && pic(&field).style.color != orig.0 && pic(&field).secondary == orig.1,
    );
    let mut e = secondary();
    e.update(Key::Char('5'));
    t.eq(
        5614,
        (
            pic(&e).style.color,
            pic(&e).secondary,
            pic(&e).draft.is_none(),
            e.doc().modified(),
        ),
        (RED, [0x1e, 0x88, 0xe5, 255], true, false),
    );
    let mut e = open(true);
    down(&mut e, x + 34, y + 5);
    let sampling = e.tools_rect().is_none() && pic(&e).source_pick;
    point(&mut e, 50, 50, true, false);
    point(&mut e, 50, 50, false, false);
    t.eq(
        5615,
        (
            sampling,
            pic(&e).secondary,
            e.tools_rect().is_some(),
            e.doc().modified(),
        ),
        (true, [255; 4], true, false),
    );
}
fn picked() -> Editor {
    let mut e = opened();
    let r = e.tools_rect().unwrap();
    for (dx, dy) in [(0, 1), (0, 9), (17, 11), (0, 10)] {
        down(&mut e, r.x + dx, r.y + dy);
    }
    e
}
fn moving(t: &mut Checks) {
    let e = picked();
    let p = pic(&e);
    t.eq(
        5616,
        (p.tool, p.style.color, p.style.fill, p.draft.is_none()),
        (Tool::Pen, ORANGE, true, true),
    );
    let r = opened().tools_rect().unwrap();
    let grabbed = || {
        let mut e = picked();
        down(&mut e, r.x + 4, r.y);
        cell(&mut e, r.x + 9, r.y + 3, true, true);
        e
    };
    let mut m = grabbed();
    cell(&mut m, r.x + 9, r.y + 3, false, false);
    let shifted = Rect {
        x: r.x + 5,
        y: r.y + 3,
        ..r
    };
    let mut esc = grabbed();
    esc.update(Key::Esc);
    t.eq(
        5617,
        (m.tools_rect(), esc.tools_rect()),
        (Some(shifted), Some(r)),
    );
    let mut corner = grabbed();
    cell(&mut corner, 100, 40, true, true);
    cell(&mut corner, 100, 40, false, false);
    let l = corner.layout();
    let corner_pos = Rect {
        x: l.left + l.view.width - r.w,
        y: l.top + l.view.height - r.h,
        ..r
    };
    t.ok(
        5618,
        corner.tools_rect() == Some(corner_pos)
            && pic(&corner).panel.drag.is_none()
            && pic(&corner).draft.is_none(),
    );
    let mut window = Surface::default();
    let native = |e: &mut Editor| e.caps = crate::caps::Caps::window((10, 20));
    let mut initial = opened();
    native(&mut initial);
    let frame = labels::gui(&mut window, &initial);
    let terminal = m.caps;
    native(&mut m);
    let after = labels::gui(&mut window, &m);
    m.caps = terminal;
    down(&mut m, shifted.x + shifted.w - 1, shifted.y);
    let closed = m.layout().top == 2 && m.tools_rect().is_none();
    native(&mut m);
    let restored = labels::gui(&mut window, &m);
    t.eq(
        5620,
        (
            frame != after,
            after != restored,
            restored == labels::gui(&mut Surface::default(), &m),
        ),
        (true, true, true),
    );
    m.caps = terminal;
    m.update(Key::Tab);
    let back = m.tools_rect() == Some(shifted);
    let mut small = grabbed();
    cell(&mut small, r.x + 9, r.y + 3, false, false);
    small.resize(8, 16);
    let mut crop = grabbed();
    cell(&mut crop, r.x + 9, r.y + 3, false, false);
    crop.update(Key::Char('x'));
    t.eq(
        5619,
        (
            closed,
            back,
            crop.tools_rect().is_none(),
            small.tools_rect().is_none(),
        ),
        (true, true, true, true),
    );
}

pub(super) fn run(t: &mut Checks) {
    fit(t);
    swatches(t);
    moving(t);
    selection(t);
    filters(t);
}

fn selection(t: &mut Checks) {
    use std::sync::Arc;
    let two = || {
        let mut e = editing();
        type_keys(&mut e, "rf");
        drag(&mut e, (20, 20), (60, 60));
        drag(&mut e, (100, 20), (130, 60));
        e
    };
    let move_first = |e: &mut Editor| {
        e.update(Key::Char('v'));
        drag(e, (30, 30), (40, 35));
    };
    let mut e = two();
    let original = pic(&e).layers.clone();
    let old = pic(&e).generation;
    move_first(&mut e);
    let moved = pic(&e).layers.clone();
    let mut expected = (*original[0]).clone();
    expected.translate(10., 5.);
    t.ok(5621,pic(&e).generation!=old&&matches!(moved.as_slice(),[a,b] if a.points==expected.points&&a.style.fill&&Arc::ptr_eq(b,&original[1])));
    let same = |e: &Editor, x: &[Arc<crate::picture::Shape>]| {
        let v = &pic(e).layers;
        v.len() == x.len() && v.iter().zip(x).all(|(a, b)| Arc::ptr_eq(a, b))
    };
    e.update(Key::Ctrl('z'));
    let undo = same(&e, &original);
    e.update(Key::Ctrl('y'));
    let redo = same(&e, &moved);
    let after = |key| {
        let mut e = two();
        move_first(&mut e);
        e.update(key);
        e
    };
    let wider = pic(&after(Key::Char(']'))).layers[0].style.width > moved[0].style.width;
    let count = pic(&after(Key::Char('j'))).layers.len();
    let colour = pic(&after(Key::Char('2'))).layers[0].style.color;
    let delete = after(Key::Nav(crate::input::Nav::Delete, Mods::default()));
    let gone = matches!(pic(&delete).layers.as_slice(),[b] if b.points==original[1].points);
    t.eq(
        5622,
        (undo, redo, wider, count, colour, gone),
        (true, true, true, 3, ORANGE, true),
    );
    let mut erase = two();
    move_first(&mut erase);
    let both = pic(&erase).layers.clone();
    erase.update(Key::Char('d'));
    point(&mut erase, 40, 40, true, false);
    point(&mut erase, 40, 40, false, false);
    let erased = pic(&erase).layers.clone();
    erase.update(Key::Ctrl('z'));
    let undo = same(&erase, &both);
    erase.update(Key::Ctrl('y'));
    t.ok(5623, erased.len() == 1 && undo && same(&erase, &erased));
}
fn filters(t: &mut Checks) {
    use crate::picture::{Shape, Work};
    let region = |e: &mut Editor, k| {
        e.update(Key::Char(k));
        point(e, 10, 10, true, false);
        point(e, 40, 40, false, false);
        land(e);
    };
    let source = gradient(80, 60);
    for (id, k) in [(5624, 'b'), (5626, 'i')] {
        let mut e = kitty_edit(source.clone());
        region(&mut e, k);
        let at = |x: usize, y: usize| source.pixels[y * 80 + x];
        let clip = e.doc().modified()
            && pixel(&e, 10, 10) != at(10, 10)
            && pixel(&e, 9, 10) == at(9, 10)
            && pixel(&e, 41, 39) == at(41, 39);
        if k == 'i' {
            t.ok(
                5629,
                pixel(&e, 10, 10) == pixel(&e, 12, 12) && pixel(&e, 13, 10) != pixel(&e, 10, 10),
            );
        }
        let out = image(&e).pixels.clone();
        e.update(Key::Ctrl('z'));
        let back = image(&e).pixels == source.pixels;
        e.update(Key::Ctrl('y'));
        t.eq(
            id,
            (clip, back, image(&e).pixels == out),
            (true, true, true),
        );
        let mut e = kitty_edit(source.clone());
        type_keys(&mut e, "rf");
        drag(&mut e, (15, 15), (35, 35));
        let orig = pic(&e).layers[0].clone();
        region(&mut e, k);
        let baked = pic(&e).layers.is_empty();
        e.update(Key::Ctrl('z'));
        t.ok(
            id + 1,
            baked && matches!(pic(&e).layers.as_slice(),[a]if std::sync::Arc::ptr_eq(a,&orig)),
        );
    }
    let transparent = crate::original::encode::make(2, 1, |x, _| {
        if x == 0 {
            [255, 0, 0, 0]
        } else {
            [0, 0, 255, 255]
        }
    });
    let filter = |op| {
        let mut s = Shape::new(op, Style::default(), Point::new(2., 1.));
        s.extend(Point::new(-5., -5.));
        let mut p = Picture::default();
        p.brush = 3;
        p.queue_stroke(s).unwrap();
        let out = p
            .plan(1, transparent.clone().into(), Work::Stroke)
            .run(|| false)
            .unwrap();
        let mut img = transparent.clone();
        p.land(&mut img, out);
        img.pixels
    };
    t.eq(
        5628,
        [Tool::Pixelate, Tool::Blur].map(filter),
        [vec![[0, 0, 255, 128]; 2], vec![[0, 0, 255, 128]; 2]],
    );
}
