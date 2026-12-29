//! ImageEditSpec view geometry, toolbar and font use.
use super::*;
use crate::picture::{Shape, font::FACE_REQUESTS, paint::Canvas};
fn placed(tool: Tool, x: usize, y: usize, shift: bool) -> Option<std::sync::Arc<Shape>> {
    let mut e = editing();
    e.picture_action(Action::Pick(tool));
    for (u, v, press, drag) in [
        (30, 30, true, false),
        (x, y, true, true),
        (x, y, false, false),
    ] {
        let mut m = at(&e, u, v, press, drag);
        m.mods.shift = shift;
        send(&mut e, m);
    }
    pic(&e).layers.first().cloned()
}
fn geometry(t: &mut Checks) {
    let delta = |tool, x, y| {
        let s = placed(tool, x, y, true).unwrap();
        s.b() - s.a()
    };
    let a = delta(Tool::Arrow, 40, 31);
    let l = delta(Tool::Line, 40, 39);
    t.ok(5549, a.y.abs() < 1e-9 && a.x > 9.9);
    t.ok(5550, (l.x - l.y).abs() < 1e-9);
    t.eq(5551, delta(Tool::Rect, 40, 34), Point::new(10., 10.));
    t.eq(5552, delta(Tool::Oval, 27, 38), Point::new(-8., 8.));
    t.ok(5553, placed(Tool::Line, 31, 30, false).is_none());
    t.ok(
        5554,
        placed(Tool::Line, 50, 30, false)
            .is_some_and(|s| s.tool == Tool::Line && s.b() - s.a() == Point::new(20., 0.)),
    );
    let mut e = editing();
    let mut widths = vec![];
    for tool in [Tool::Line, Tool::Marker, Tool::Text, Tool::Number] {
        e.picture_action(Action::Pick(tool));
        point(&mut e, 50, 40, true, false);
        let p = pic(&e);
        let s = p
            .draft
            .as_ref()
            .or_else(|| p.layers.last().map(AsRef::as_ref))
            .unwrap();
        widths.push(match tool {
            Tool::Text => s.style.size,
            Tool::Number => {
                let (a, b) = s.bounds();
                (b.x - a.x) * 0.5
            }
            _ => s.style.width,
        });
        e.update(Key::Esc);
        if !e.editing_picture() {
            e.picture_action(Action::Edit);
        }
    }
    t.eq(5558, widths, [3., 3., 18., 12.]);
    // The automatic outline chooses a contrasting ink for a text colour.
    // As in ImageEdit.textCmds, it is drawn at 55% opacity.
    for (id, color, want) in [
        (5563, [0xfd, 0xd8, 0x35, 255], [0, 0, 0, 140]),
        (5564, [0x1e, 0x40, 0xa0, 255], [255, 255, 255, 140]),
    ] {
        let mut img = solid(100, 72, [0; 4]);
        let mut label = Shape::new(
            Tool::Text,
            Style {
                color,
                size: 48.,
                outline: 1,
                stroke: 10,
                ..Default::default()
            },
            Point::new(20., 10.),
        );
        label.text = "H".into();
        Canvas::new(&mut img).shape(&label, None);
        t.ok(id, img.pixels.contains(&want));
    }
    let mut e = editing();
    e.update(Key::Char('C'));
    t.eq(5566, pic(&e).style.color, [255; 4]);
    let mut e = editing();
    e.cols = 161;
    let bar = e.picture_bar();
    t.ok(
        5584,
        !bar.is_empty()
            && bar
                .iter()
                // The numeric size is a readout, like the crop angle.
                .all(|(x, _, a)| e.picture_bar_hit(*x) == (*a != Action::Size(0)).then_some(*a)),
    );
    t.ok(
        5585,
        bar.windows(2)
            .all(|v| (v[0].0 + cells(&v[0].1)..v[1].0).all(|x| e.picture_bar_hit(x).is_none())),
    );
}
fn fonts(t: &mut Checks) {
    use crate::picture::font::original_label::unavailable;
    let mut e = png();
    FACE_REQUESTS.set(0);
    crate::render::Renderer::default().frame(&e);
    let before = FACE_REQUESTS.take();
    e.update(Key::Char('e'));
    crate::render::Renderer::default().frame(&e);
    let after = FACE_REQUESTS.take();
    t.eq(5653, (before > 0, after > 0), (false, true));
    let mut e = editing();
    unavailable(false, || {
        e.update(Key::Char('t'));
        point(&mut e, 10, 10, true, false);
    });
    t.ok(5677, pic(&e).draft.is_none() && e.status.contains("font"));
    let mut n = editing();
    unavailable(false, || {
        n.update(Key::Char('n'));
        point(&mut n, 10, 10, true, false);
        point(&mut n, 10, 10, false, false);
    });
    t.ok(
        5786,
        pic(&n).layers.is_empty() && n.status.contains("No font"),
    );
    let mut n = editing();
    unavailable(true, || {
        n.update(Key::Char('n'));
        point(&mut n, 10, 10, true, false);
    });
    t.ok(
        5787,
        pic(&n).layers.is_empty() && n.status.contains("still loading"),
    );
    let needs = |tool| {
        let mut img = solid(32, 32, [0; 4]);
        let mut s = Shape::new(
            tool,
            Style {
                width: 5.,
                ..Default::default()
            },
            Point::new(0., 0.),
        );
        if tool == Tool::Number {
            s.text = "1".into()
        } else {
            s.extend(Point::new(1., 1.))
        }
        FACE_REQUESTS.set(0);
        Canvas::new(&mut img).shape(&s, None);
        FACE_REQUESTS.take() > 0
    };
    t.eq(
        5788,
        (needs(Tool::Number), needs(Tool::Line)),
        (true, false),
    );
}
pub(super) fn run(t: &mut Checks) {
    geometry(t);
    fonts(t);
}
