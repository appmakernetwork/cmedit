//! Tool widths are measured on the actual draft (placed shape for
//! numbered badges) and captured stroke, in the original picture units.
use super::*;
use crate::{
    editor::{original_hint_bar::image_hints, test_hints},
    picture::retouch::original_retouch::stroke_radius,
    render::original_wire::brush::diameter,
};
fn set(e: &mut Editor, n: usize) {
    let p = state(e);
    p.brush = n;
    p.style.width = n as f32;
}
fn width(tool: Tool, n: usize, scale: f32, den: usize) -> Option<f32> {
    // Fit to a width of 50, 200 or 800 physical pixels to obtain exactly
    // 0.25, 1 and 4 times the width of the full-size image.
    let cols = (200. * scale / 5.) as usize;
    let mut e = edit(picture("/tmp/s.png", "PNG", 200 / den, 100 / den, true));
    e.resize(52, cols + 1);
    e.caps.receive("[6;10;5t");
    if den > 1 {
        e.doc_mut().track_photo((200, 100), den).unwrap();
    }
    let l = e.layout();
    let im = std::sync::Arc::make_mut(e.doc_mut().image.as_mut().unwrap());
    im.fit(1);
    let g = im.pixel_geometry(l.view.width, l.view.height, 5, 10);
    assert_eq!(g.width, cols);
    e.picture_action(Action::Pick(tool));
    set(&mut e, n);
    if tool == Tool::Clone {
        source(&mut e, 5., 5.);
    }
    let at = |x: f32, y: f32, down| {
        mouse(
            l.left * 5 + (x * scale) as usize,
            (l.top + l.view.height.saturating_sub(g.height) / 2) * 10 + (y * scale) as usize,
            down,
            false,
        )
    };
    send(&mut e, at(40., 30., true));
    let full = den as f32;
    let value = match tool {
        Tool::Clone | Tool::Heal => {
            send(&mut e, at(40., 30., false));
            stroke_radius(pic(&e))? as f32
        }
        Tool::Number => pic(&e).layers.first()?.badge_radius(1.),
        Tool::Text => {
            type_keys(&mut e, "Hi");
            pic(&e).draft.as_ref()?.style.size
        }
        _ => {
            let mut m = at(80., 60., true);
            m.drag = true;
            send(&mut e, m);
            pic(&e).draft.as_ref()?.stroke_radius(1.) * 2.
        }
    };
    Some(value * full)
}
fn widths(t: &mut Checks) {
    use Tool::*;
    let test = |tool, n| width(tool, n, 1., 1);
    let strokes = [Pen, Line, Arrow, Rect, Oval];
    let cases = [1, 3, 10, 50, 100];
    t.ok(
        6177,
        cases
            .map(|n| strokes.map(|tool| test(tool, n)))
            .iter()
            .zip(cases)
            .all(|(w, n)| *w == [Some(n as f32); 5]),
    );
    let brush = [1, 2, 3, 10, 50, 100].map(|n| {
        let mut e = base();
        let mut visible = |tool| {
            e.picture_action(Action::Pick(tool));
            set(&mut e, n);
            state(&mut e).hover = Some(Point::new(40., 30.));
            diameter(&e, 2)
        };
        let size = (n as f32 / 2.).max(1.);
        let radii = [test(Clone, n), test(Heal, n)];
        let diameters = [visible(Marker), visible(Clone), visible(Heal)];
        test(Marker, n) == Some(n as f32)
            && radii == [Some(size); 2]
            && diameters == [Some(2 * n), Some(2 * n.max(2)), Some(2 * n.max(2))]
    });
    t.eq(6178, brush, [true; 6]);
    let texts = cases.map(|n| [test(Text, n), test(Number, n)]);
    t.eq(
        6179,
        texts,
        cases.map(|n| [Some(6. * n as f32), Some(4. * n as f32)]),
    );
    let tools = [Pen, Marker, Line, Arrow, Rect, Oval, Text, Number];
    let expected = |tool| {
        Some(match tool {
            Text => 84.,
            Number => 56.,
            _ => 14.,
        })
    };
    let scales = [0.25, 1., 4.];
    let dens = [1, 2, 4];
    let zoom = tools.map(|tool| scales.map(|s| width(tool, 14, s, 1)) == [expected(tool); 3]);
    let decodes = tools[..7]
        .iter()
        .map(|&tool| dens.map(|den| width(tool, 14, 1., den)) == [expected(tool); 3])
        .collect::<Vec<_>>();
    t.eq(6180, zoom, [true; 8]);
    t.eq(6181, decodes, [true; 7]);
    let large = [Some(10.); 3];
    t.eq(
        6182,
        [
            scales.map(|s| width(Heal, 20, s, 1)),
            dens.map(|den| width(Heal, 20, 1., den)),
            dens.map(|den| width(Heal, 3, 1., den)),
        ],
        [large, large, [Some(1.5), Some(2.), Some(4.)]],
    );
}
fn ladder(t: &mut Checks) {
    let mut e = editing();
    let start = pic(&e).brush;
    type_keys(&mut e, "[[[[[");
    let lo = pic(&e).brush;
    let expected = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 16, 18, 20, 25, 30, 35, 40, 45, 50, 60, 70, 80, 90,
        100, 125, 150, 175, 200, 225, 250,
    ];
    let mut walk = |c| {
        expected.map(|_| {
            let n = pic(&e).brush;
            e.update(Key::Char(c));
            n
        })
    };
    let up = walk(']');
    let mut down = walk('[');
    down.reverse();
    t.eq(6176, (start, lo, down[31]), (3, 1, 250));
    t.ok(
        6183,
        up == expected && down == expected && pic(&e).brush == 1,
    );
    let off = [11, 23, 55].map(|n| {
        [1, -1].map(|dir| {
            set(&mut e, n);
            e.picture_action(Action::Size(dir));
            pic(&e).brush
        })
    });
    t.eq(6184, off, [[12, 10], [25, 20], [60, 50]]);
    let repeated = |s: &str, count, n| {
        let mut e = editing();
        type_keys(&mut e, &s.repeat(count));
        (pic(&e).brush == n, e.status == format!("Size {n} px"))
    };
    let mut e = editing();
    type_keys(&mut e, "]]]]]]]");
    let at_ten = pic(&e).brush == 10;
    let buttons = [(1, 12), (-1, 10)].map(|(d, n)| {
        click_bar(&mut e, Action::Size(d));
        (pic(&e).brush == n, e.status == format!("Size {n} px"))
    });
    let steps = [
        repeated("]", 1, 4),
        repeated("]", 8, 12),
        repeated("[", 5, 1),
        repeated("]", 40, 250),
    ];
    t.eq(
        6185,
        (at_ten, steps, buttons),
        (true, [(true, true); 4], [(true, true); 2]),
    );
}
pub(super) fn run(t: &mut Checks) {
    widths(t);
    ladder(t);
    wheel(t);
    hints(t);
}

fn wheel(t: &mut Checks) {
    let press = |e: &mut Editor, up, bar, mods| {
        let l = e.layout();
        let (x, y, w, h) = origin(e);
        let mut m = if bar {
            mouse(l.left + 2, 1, true, false)
        } else {
            mouse((x + w / 2) / 10, (y + h / 2) / 20, true, false)
        };
        m.button = if up {
            Button::WheelUp
        } else {
            Button::WheelDown
        };
        m.mods = mods;
        e.update(Key::CellMouse(m));
        (
            e.doc()
                .picture
                .as_ref()
                .map_or_else(|| Picture::default().brush, |p| p.brush),
            image(e).zoom != 0,
        )
    };
    let ctrl = Mods {
        ctrl: true,
        ..Default::default()
    };
    let plain = Mods::default();
    let mut e = editing();
    e.update(Key::Char('p'));
    let up = press(&mut e, true, false, plain);
    let su = e.status == "Size 4 px";
    let dn = press(&mut e, false, false, plain);
    t.eq(
        6186,
        (up, su, dn, e.status == "Size 3 px"),
        ((4, false), true, (3, false), true),
    );
    let mut e = editing();
    t.eq(
        6187,
        [
            press(&mut e, true, false, ctrl),
            press(&mut e, false, false, ctrl),
        ],
        [(3, true), (3, false)],
    );
    t.eq(
        6188,
        ["+", "=", "+-", "+0"].map(|s| {
            let mut e = editing();
            type_keys(&mut e, s);
            (pic(&e).brush, image(&e).zoom != 0)
        }),
        [(3, true), (3, true), (3, false), (3, false)],
    );
    t.eq(
        6189,
        [plain, ctrl].map(|m| press(&mut editing(), true, true, m)),
        [(4, false), (3, false)],
    );
    let start = || {
        let mut e = editing();
        e.update(Key::Char('x'));
        e
    };
    let mut e = start();
    e.update(Key::Char('+'));
    t.eq(
        6190,
        [
            press(&mut start(), true, false, plain),
            press(&mut start(), true, false, ctrl),
            (pic(&e).brush, image(&e).zoom != 0),
        ],
        [(3, true); 3],
    );
    let mut e = start();
    let angle = pic(&e).angle;
    let result = press(&mut e, true, false, Mods { alt: true, ..plain });
    t.ok(6191, pic(&e).angle != angle && result == (3, false));
    t.eq(6192, press(&mut png(), true, false, plain), (3, true));
}
fn hints(t: &mut Checks) {
    let mut e = editing();
    e.resize(24, 120);
    let rows = ['p', 's', 'h', 'x'].map(|c| {
        e.update(Key::Char(c));
        let hints = test_hints(&e);
        let inert = |k: &str, l: &str| hints.iter().any(|i| i.0 == k && i.1 == l && i.2.is_none());
        if c == 'x' {
            inert("wheel", "Zoom") && image_hints(&e, 80).iter().any(|h| h.0 == "Cancel")
        } else {
            inert("wheel", "Size")
                && inert("^wheel", "Zoom")
                && image_hints(&e, 120).iter().any(|h| h.0 == "Done")
        }
    });
    t.eq(6194, rows, [true; 4]);
}
