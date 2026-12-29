//! Exercise the native sprite geometry and sixel damage path with
//! explicit cell sizes and pan, independent of terminal discovery.
use super::super::{Icon, Sprites};
use super::{Checks, Placement, Protocol, place, tx};
use crate::{
    dialog::Rect,
    editor::{Editor, original_picture_ui::picture},
    formats::image::Image,
    input::Key,
    picture::{Picture, Point, Tool},
};
fn editor(w: usize, h: usize) -> Editor {
    let mut e = picture("/tmp/hover.png", "PNG", w, h, true);
    e.update(Key::Char('e'));
    e
}
fn state(e: &mut Editor) -> &mut Picture {
    e.doc_mut().picture.as_deref_mut().unwrap()
}
fn img(e: &Editor) -> &Image {
    e.doc().image.as_deref().unwrap()
}
fn pic(e: &Editor) -> &Picture {
    e.doc().picture.as_deref().unwrap()
}
fn native(e: &Editor, p: Placement) -> Vec<(Icon, Rect, usize, usize)> {
    Sprites::native(e, p, img(e), pic(e))
}
fn points(e: &Editor, p: Placement) -> Vec<(Icon, usize, usize)> {
    native(e, p)
        .into_iter()
        .map(|(icon, r, x, y)| {
            let map = icon.image();
            (icon, r.x + map.width / 2 - x, r.y + map.height / 2 - y)
        })
        .collect()
}
fn ring(e: &Editor, p: Placement) -> Option<usize> {
    native(e, p).into_iter().find_map(|(icon, ..)| match icon {
        Icon::Ring(d) => Some(d),
        _ => None,
    })
}
pub(crate) fn diameter(e: &Editor, scale: usize) -> Option<usize> {
    let i = img(e);
    ring(e, place(0, 0, i.width * scale, i.height * scale))
}
pub(super) fn run(t: &mut Checks) {
    use Tool::*;
    let mut e = editor(80, 60);
    let p = place(0, 0, 160, 120);
    state(&mut e).hover = Some(Point::new(40., 30.));
    let tools = [
        Pen, Marker, Clone, Heal, Line, Arrow, Rect, Oval, Text, Number,
    ];
    let sizes = tools.map(|tool| {
        state(&mut e).tool = tool;
        ring(&e, p)
    });
    t.eq(
        6153,
        sizes.map(|s| s.is_some()),
        [
            true, true, true, true, false, false, false, false, false, false,
        ],
    );
    // At 2x magnification the initial 3-pixel brush covers six samples.
    // The reference floors the Heal radius at two full-size pixels for den=2.
    let mut reduced = editor(40, 30);
    reduced.doc_mut().track_photo((80, 60), 2).unwrap();
    state(&mut reduced).tool = Heal;
    state(&mut reduced).hover = Some(Point::new(20., 15.));
    let mut expected = [None; 10];
    expected[..4].fill(Some(6));
    t.eq(6154, (sizes, ring(&reduced, p)), (expected, Some(8)));
    let at = (Icon::Ring(6), 80, 60);
    let preview = |e: &mut Editor, tool| {
        state(e).tool = tool;
        points(e, p)
    };
    let dot = Icon::Ring(6).image();
    t.ok(
        6155,
        preview(&mut e, Heal) == [at]
            && dot.pixels.contains(&[255; 4])
            && dot.pixels.contains(&[0, 0, 0, 220])
            && dot.pixels[dot.pixels.len() / 2][3] == 0,
    );
    t.eq(
        6156,
        [preview(&mut e, Pen), preview(&mut e, Marker)],
        [vec![at], vec![at]],
    );
    state(&mut e).source = Some(Point::new(12., 14.));
    t.eq(
        6157,
        preview(&mut e, Clone),
        vec![at, (Icon::Cross, 24, 28)],
    );
    state(&mut e).source_offset = Some(Point::new(-15., 8.));
    let aligned = vec![at, (Icon::Cross, 50, 76)];
    t.eq(
        6158,
        [preview(&mut e, Clone), preview(&mut e, Heal)],
        [aligned.clone(), aligned],
    );
    let hidden = (0..5)
        .map(|mode| {
            let mut e = editor(80, 60);
            let edit = state(&mut e);
            edit.hover = Some(Point::new(40., 30.));
            edit.tool = if mode == 0 { Rect } else { Heal };
            match mode {
                1 => {
                    edit.dragging = true;
                    edit.draft = Some(crate::picture::Shape::new(
                        Pen,
                        edit.style,
                        edit.hover.unwrap(),
                    ));
                }
                2 => edit.cropping = true,
                3 => edit.source_pick = true,
                4 => edit.editing = false,
                _ => {}
            }
            native(&e, p).is_empty()
        })
        .collect::<Vec<_>>();
    t.eq(6159, hidden, [true; 5]);
    sixel(t);
    clipping(t);
}
fn clipping(t: &mut Checks) {
    // 224/128 and 140/80 both give 1.75. Clip the visible area to 200x120.
    let p = Placement {
        full_w: 224,
        full_h: 140,
        ..place(40, 20, 200, 120)
    };
    let mut e = editor(128, 80);
    let edit = state(&mut e);
    edit.tool = Tool::Heal;
    let mut all = true;
    // 25 and 26 display pixels cover both sprite centre conventions.
    for diameter in [14, 15] {
        state(&mut e).brush = diameter;
        for (start, y) in [(70, 70), (40, 22), (224, 138)] {
            for x in start..start + 16 {
                state(&mut e).hover = Some(Point::new(
                    (x as f32 - 40. + 0.5) / 1.75,
                    (y as f32 - 20. + 0.5) / 1.75,
                ));
                let here = points(&e, p);
                all &= matches!(here.as_slice(),[(Icon::Ring(_),u,v)] if (*u,*v)==(x,y));
            }
        }
    }
    t.ok(6168, all);
    let mut e = editor(20, 12);
    let edit = state(&mut e);
    edit.tool = Tool::Heal;
    // The Haskell fixture sets maxSize (250) despite the test title.
    edit.brush = 250;
    edit.hover = Some(Point::new(10., 6.));
    let markers = native(&e, place(0, 0, 200, 120));
    t.ok(
        6193,
        markers.iter().any(|(icon, r, x, y)| {
            let im = icon.image();
            !im.pixels.is_empty()
                && r.w > 0
                && r.h > 0
                && r.x + r.w <= 200
                && r.y + r.h <= 120
                && x + r.w <= im.width
                && y + r.h <= im.height
        }),
    );
}
fn send(s: &mut Sprites, e: &Editor, p: Placement) -> String {
    let mut out = String::from("\x1b[?2026l");
    s.update(e, Some(p), false, None, &mut tx(None, false), &mut out);
    out
}
fn sixel(t: &mut Checks) {
    let p = Placement {
        protocol: Protocol::Sixel,
        cell_w: 8,
        cell_h: 16,
        ..place(0, 0, 25, 7)
    };
    let mut e = editor(200, 112);
    let edit = state(&mut e);
    edit.tool = Tool::Clone;
    edit.source = Some(Point::new(140., 20.));
    edit.source_offset = Some(Point::new(120., 0.));
    edit.hover = Some(Point::new(20., 20.));
    let frames = |wire: &str| wire.matches("\x1bP0;1;0q").count();
    let far = frames(&send(&mut Sprites::default(), &e, p));
    let move_pin = |x, y| {
        // A 17x17 cross at (12,12) covers the first 3x3 8px cells.
        let p = Placement { cell_h: 8, ..p };
        let mut s = Sprites::default();
        let mut e = editor(200, 56);
        let edit = state(&mut e);
        edit.tool = Tool::Clone;
        edit.source = Some(Point::new(12., 12.));
        send(&mut s, &e, p);
        state(&mut e).source = Some(Point::new(x, y));
        send(&mut s, &e, p)
    };
    let h = move_pin(36., 12.);
    let v = move_pin(12., 36.);
    let separated = move_pin(92., 12.);
    let mut im = super::blank(2, 2, "PNG");
    im.pixels = vec![
        [255, 0, 0, 255],
        [0, 255, 0, 128],
        [0, 0, 255, 255],
        [1, 2, 3, 127],
    ];
    let crop = |x, y, w| {
        let r = Placement {
            pan_x: x,
            pan_y: y,
            w,
            h: 1,
            ..place(0, 0, 2, 2)
        }
        .raster(&im, None, None);
        let mut wire = String::new();
        super::super::sixel(&mut wire, w, 1, |i, _| r.pixels[i]);
        (
            r.pixels,
            wire.split('#')
                .skip(1)
                .filter(|s| s.split(';').nth(1) == Some("2"))
                .count(),
        )
    };
    let (solid, inks) = crop(0, 0, 2);
    let (alpha, none) = crop(1, 1, 1);
    let rgba = solid == im.pixels[..2] && inks == 2 && alpha == [[1, 2, 3, 127]] && none == 0;
    t.eq(
        6167,
        (
            far,
            frames(&h) == 1 && h.contains("\"1;1;48;24"),
            frames(&v) == 1 && v.contains("\"1;1;24;48"),
            frames(&separated),
            rgba,
        ),
        (2, true, true, 2, true),
    );
}
