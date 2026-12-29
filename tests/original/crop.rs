//! ImageEditSpec crop tests. The pure cases feed exact image coordinates
//! below the terminal-to-image conversion. The editor cases additionally
//! send SGR pixel/cell reports through Editor::update.
use super::*;
use crate::{
    editor::picture::{CropHit, crop_hit, swept_angle},
    picture::{Frame, Shape},
};
use Point as P;
type Bounds = (f32, f32, f32, f32);
const WHOLE: Bounds = (100., 50., 200., 100.);
const SET: Bounds = (100., 50., 100., 60.);
const CORNERS: [(f32, f32); 4] = [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)];
fn pt(x: f32, y: f32) -> P {
    P::new(x, y)
}
fn rect((x, y, w, h): Bounds) -> Shape {
    let mut s = Shape::new(Tool::Crop, Style::default(), pt(x - w * 0.5, y - h * 0.5));
    s.extend(pt(x + w * 0.5, y + h * 0.5));
    s
}
fn frame(bounds: Bounds, angle: i16) -> Frame {
    raw(bounds, angle).fit((200, 100))
}
fn cut(e: &Editor) -> Frame {
    let p = pic(e);
    Frame::new(image(e), p.draft.as_ref().unwrap(), p.angle)
}
fn bounds(f: Frame) -> Bounds {
    (f.center().x, f.center().y, f.w as f32, f.h as f32)
}
fn corners(f: Frame) -> [P; 4] {
    CORNERS.map(|(x, y)| f.corner(x, y))
}
fn inside(f: Frame, w: f32, h: f32) -> bool {
    corners(f)
        .iter()
        .all(|p| p.x >= -1e-6 && p.y >= -1e-6 && p.x <= w + 1e-6 && p.y <= h + 1e-6)
}
fn pending(e: &Editor) -> bool {
    pic(e).modified()
}
fn start() -> Editor {
    let mut e = editing();
    e.update(Key::Char('x'));
    e
}
fn set(b: Bounds, angle: i16) -> Editor {
    let mut e = start();
    let p = state(&mut e);
    p.draft = Some(rect(b));
    p.angle = angle;
    e
}
fn angle_label(e: &Editor) -> Option<String> {
    e.picture_bar()
        .into_iter()
        .find(|(_, s, a)| *a == Action::Size(0) && s.trim_end().ends_with('°'))
        .map(|(_, s, _)| s.split_whitespace().last().unwrap().to_owned())
}
fn fit(t: &mut Checks) {
    let f = frame(WHOLE, 0);
    t.ok(5805, bounds(f) == WHOLE && inside(f, 200., 100.));
    let f = frame(WHOLE, 100);
    let (s, c) = 10f64.to_radians().sin_cos();
    let scale = (100. / (100. * c + 50. * s)).min(50. / (100. * s + 50. * c));
    t.ok(5806, f.w < 200. && f.h < 100.);
    t.ok(
        5807,
        (f.w - 200. * scale).abs() <= 1e-6 && (f.h - 100. * scale).abs() <= 1e-6,
    );
    t.eq(5808, f.w, 2. * f.h);
    t.eq(5809, f.center(), pt(100., 50.));
    t.ok(5810, inside(f, 200., 100.));
    t.ok(
        5811,
        corners(f).iter().any(|p| {
            [p.x, p.y, p.x - 200., p.y - 100.]
                .iter()
                .any(|d| d.abs() <= 1e-6)
        }),
    );
    let ex = (f.cos * f.w + f.sin.abs() * f.h) * 0.5;
    let ey = (f.cos * f.h + f.sin.abs() * f.w) * 0.5;
    t.ok(
        5812,
        f.cx >= ex && f.cx + ex <= 200. && f.cy >= ey && f.cy + ey <= 100.,
    );
    let mirror = frame(WHOLE, -100);
    t.eq(
        5813,
        (mirror.w, mirror.sin, mirror.cos),
        (f.w, -f.sin, f.cos),
    );
    let small = (100., 50., 40., 20.);
    t.eq(5814, bounds(frame(small, 300)), small);
    let edge = frame((22., 50., 40., 20.), 300);
    t.ok(5815, edge.w < 40. && inside(edge, 200., 100.));
    let mut e = start();
    let initial = pending(&e);
    for _ in 0..10 {
        e.picture_action(Action::Size(1));
    }
    let changed = pending(&e);
    for _ in 0..10 {
        e.picture_action(Action::Size(-1));
    }
    t.eq(5816, (bounds(cut(&e)), pending(&e)), (WHOLE, false));
    t.eq(5817, (initial, changed), (false, true));
    t.eq(
        5818,
        [1, -1].map(|sign| {
            let mut e = start();
            for _ in 0..60 {
                e.picture_action(Action::Size(sign));
            }
            pic(&e).angle
        }),
        [450, -450],
    );
    t.eq(
        5819,
        [-15, 0, 450].map(|a| angle_label(&set(WHOLE, a))),
        ["−1.5°", "0.0°", "45.0°"].map(|s| Some(s.to_owned())),
    );
    let fractional = (50.3, 40.6, 20.2, 10.7);
    let sn = frame(fractional, 0);
    t.ok(
        5820,
        corners(sn)
            .iter()
            .all(|p| p.x.fract() == 0. && p.y.fract() == 0.),
    );
    t.eq(5821, bounds(frame(fractional, 5)), fractional);
    // Only dimensions are relevant to cropOutSize. Place the fractional
    // rectangle away from the boundary so no fit operation is needed.
    let f = frame((50., 50., 10.9, 5.2), 3);
    t.eq(5831, f.out_size(), (10, 5));
}

fn event(e: &mut Editor, p: P, pressed: bool, drag: bool, mods: Mods, zoom: f32) {
    let mut m = mouse(30, 12, pressed, drag);
    m.mods = mods;
    let active = pic(e).dragging;
    if e.crop_at(m, p, pt(zoom, zoom), 10.) {
        return;
    }
    let img = image(e);
    let (w, h) = (img.width as f32, img.height as f32);
    if !active && (p.x < 0. || p.y < 0. || p.x >= w || p.y >= h) {
        return;
    }
    let q = pt(p.x.clamp(0., w - 0.001), p.y.clamp(0., h - 0.001));
    e.canvas_pointer(m, q, active, Tool::Crop);
}
fn press(e: &mut Editor, p: P) {
    event(e, p, true, false, Mods::default(), 1.)
}
fn release(e: &mut Editor, p: P) {
    event(e, p, false, false, Mods::default(), 1.)
}
fn stroke(e: &mut Editor, a: P, b: P, zoom: f32) -> Frame {
    event(e, a, true, false, Mods::default(), zoom);
    event(e, b, true, true, Mods::default(), zoom);
    event(e, b, false, false, Mods::default(), zoom);
    cut(e)
}
fn movement(t: &mut Checks) {
    let base = (100., 50., 40., 20.);
    // ImageEditSpec calls the pure operations with explicit minimum
    // sizes here. The editor's zoom-dependent drag policy is tested below.
    let dims = (200, 100);
    let mv = raw((50., 50., 40., 20.), 0).moved(dims, 500., 0.);
    t.eq(5822, (mv.corner(1., 0.).x, mv.w), (200., 40.));
    let mv = raw(base, 200).moved(dims, -500., -500.);
    t.ok(
        5823,
        inside(mv, 200., 100.) && corners(mv).iter().any(|p| p.x.abs() <= 1e-6),
    );
    let grown = raw(base, 0).resize(dims, 2., (1, 0), pt(120., 50.), pt(150., 50.));
    t.eq(
        5824,
        (grown.corner(-1., 0.).x, grown.corner(1., 0.).x, grown.h),
        (80., 150., 20.),
    );
    let drag = |a| raw(base, a).resize(dims, 2., (1, 1), pt(120., 60.), pt(900., 900.));
    let f = drag(0);
    t.eq(
        5825,
        (f.corner(-1., -1.), f.corner(1., 1.)),
        (pt(80., 40.), pt(200., 100.)),
    );
    let tiny = raw(base, 0).resize(dims, 6., (1, 0), pt(120., 50.), pt(0., 50.));
    t.eq(5826, tiny.w, 6.);
    let f = drag(150);
    t.ok(5827, inside(f, 200., 100.) && f.w > 40. && f.h > 20.);
    t.eq(
        5828,
        bounds(Frame::draw(dims, 0, pt(20., 20.), pt(120., 80.))),
        (70., 50., 100., 60.),
    );
    t.eq(
        5829,
        bounds(Frame::draw(dims, 0, pt(20., 20.), pt(500., 500.))),
        (110., 60., 180., 80.),
    );
    let tilted_frame = Frame::draw(dims, 100, pt(60., 30.), pt(120., 70.));
    t.ok(
        5830,
        (tilted_frame.sin - 10_f64.to_radians().sin()).abs() < 1e-12
            && [pt(60., 30.), pt(120., 70.)]
                .iter()
                .all(|p| corners(tilted_frame).iter().any(|v| p.distance(*v) <= 1e-6)),
    );
}
pub(super) fn run(t: &mut Checks) {
    fit(t);
    movement(t);
    hit_tests(t);
    handles(t);
    turns::run(t);
    editor_checks::run(t);
}

fn raw((x, y, w, h): Bounds, a: i16) -> Frame {
    Frame::rect(x.into(), y.into(), w.into(), h.into(), a)
}
fn hit_tests(t: &mut Checks) {
    let f = raw(SET, 0);
    let ft = raw(SET, 300);
    // Pair of signed axes as in HSide. (0,0) denotes moving the interior.
    let handle = |frame, p| match crop_hit(frame, p, pt(1., 1.), 5., 20.) {
        CropHit::Resize(x, y) => Some((x as f32, y as f32)),
        CropHit::Move => Some((0., 0.)),
        _ => None,
    };
    for (id, q, side) in [
        (5832, pt(100., 50.), (0., 0.)),
        (5833, pt(152., 50.), (1., 0.)),
        (5834, pt(53., 60.), (-1., 0.)),
        (5835, pt(100., 18.), (0., -1.)),
        (5836, pt(70., 83.), (0., 1.)),
        (5837, pt(48., 22.), (-1., -1.)),
        (5838, pt(151., 79.), (1., 1.)),
    ] {
        t.eq(id, handle(f, q), Some(side));
    }
    t.ok(
        5839,
        handle(f, pt(10., 10.)).is_none() && handle(f, pt(157., 50.)).is_none(),
    );
    t.eq(5840, handle(f, pt(157., 87.)), None);
    t.eq(5841, corners(ft).map(|p| handle(ft, p)), CORNERS.map(Some));
    t.eq(5842, handle(ft, ft.corner(1., 0.)), Some((1., 0.)));
    t.ok(5843, handle(ft, pt(150., 25.)) != Some((1., 0.)));
    let thin = raw((100., 50., 6., 40.), 0);
    t.eq(
        5844,
        [102., 98.].map(|x| handle(thin, pt(x, 50.))),
        [Some((1., 0.)), Some((-1., 0.))],
    );
}
fn zoomed(b: Bounds) -> Editor {
    let mut e = set(b, 0);
    e.resize(24, 10 + usize::from(e.config.vertical_bar));
    let img = std::sync::Arc::make_mut(e.doc_mut().image.as_mut().unwrap());
    img.fit(2);
    img.x = 5;
    let view = e.layout().view;
    let g = image(&e).pixel_geometry(view.width, view.height, 10, 20);
    assert_eq!((g.left * 10, view.width * 10, g.width * 10), (50, 100, 200));
    e
}
fn handles(t: &mut Checks) {
    let mut e = start();
    press(&mut e, pt(100., 50.));
    t.ok(
        5845,
        pic(&e).dragging
            && pic(&e).rotating.is_none()
            && pic(&e)
                .draft
                .as_ref()
                .is_some_and(|s| s.a() == pt(100., 50.)),
    );
    let drawn = || {
        let mut e = start();
        press(&mut e, pt(20., 20.));
        event(&mut e, pt(90., 60.), true, true, Mods::default(), 1.);
        release(&mut e, pt(120., 80.));
        e
    };
    let mut e = drawn();
    let initial = bounds(cut(&e));
    t.eq(5846, initial, (70., 50., 100., 60.));
    t.ok(5847, !pic(&e).dragging);
    press(&mut e, pt(100., 50.));
    release(&mut e, pt(110., 60.));
    t.eq(5848, bounds(cut(&e)), (80., 60., 100., 60.));
    let mut e = drawn();
    press(&mut e, pt(180., 90.));
    release(&mut e, pt(181., 91.));
    t.eq(5849, bounds(cut(&e)), initial);
    let mut e = drawn();
    press(&mut e, pt(-50., -50.));
    t.ok(5850, !pic(&e).dragging);
    press(&mut e, pt(120., 50.));
    release(&mut e, pt(170., 50.));
    let s = cut(&e);
    t.eq(5851, (s.corner(1., 0.).x, s.corner(-1., 0.).x), (170., 20.));
    e.update(Key::Backspace);
    t.ok(5852, pic(&e).draft.is_some() && bounds(cut(&e)) == WHOLE);
    let strip = |a, b| {
        let mut e = edit(picture("/tmp/thin.png", "PNG", 4000, 20, true));
        e.update(Key::Char('x'));
        stroke(&mut e, a, b, 0.25)
    };
    let end = pt(4000., 20.);
    let corner = strip(end, pt(3000., 15.));
    t.eq(
        5853,
        (corner.w, corner.h, inside(corner, 4000., 20.)),
        (3000., 20., true),
    );
    let whole = (2000., 10., 4000., 20.);
    t.eq(
        5854,
        [end, pt(2000., 0.)].map(|a| bounds(strip(a, a))),
        [whole, whole],
    );
    let session = strip(end, pt(3000., 18.));
    t.eq(5855, (session.w, session.h), (3000., 20.));
    let small = (195., 50., 10., 10.);
    let resize = |x| stroke(&mut set(small, 0), pt(190., 50.), pt(x, 50.), 0.2);
    let grown = resize(170.);
    t.eq(5856, (grown.w, grown.corner(1., 0.).x), (30., 200.));
    t.eq(5857, bounds(resize(195.)), small);
    // Outside the shown source interval [50,150), only the crop
    // hit-test runs. The standard picture mapping rejects the margin.
    let taken = |b, x| {
        let mut e = zoomed(b);
        e.crop_at(mouse(1, 10, true, false), pt(x, 50.), pt(1., 1.), 10.);
        (pic(&e).dragging, pic(&e).rotating.is_some())
    };
    t.ok(5858, !taken(WHOLE, 20.).0 && !taken(SET, 20.).0);
    t.ok(5859, !taken(WHOLE, 46.).0);
    t.eq(5860, taken(SET, 45.), (true, false));
    let mut e = zoomed(WHOLE);
    press(&mut e, pt(100., 50.));
    t.ok(
        5861,
        pic(&e).dragging && pic(&e).draft.as_ref().unwrap().a() == pt(100., 50.),
    );
}

#[path = "crop_turn.rs"]
mod turns;

#[path = "crop_editor.rs"]
mod editor_checks;
