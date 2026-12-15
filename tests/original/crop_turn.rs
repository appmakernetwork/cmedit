//! Rotation bands, signed angle arithmetic, drag ownership and rendering.
use super::*;
fn past(f: Frame, a: f32, b: f32, (sx, sy): (f32, f32)) -> P {
    let x = sx * (f.w as f32 * 0.5 + a);
    let y = sy * (f.h as f32 * 0.5 + b);
    pt(
        f.center.x + x * f.cos - y * f.sin,
        f.center.y + x * f.sin + y * f.cos,
    )
}
fn rotated(center: P, degrees: f32, p: P) -> P {
    let d = p - center;
    let (s, c) = degrees.to_radians().sin_cos();
    center + pt(d.x * c - d.y * s, d.x * s + d.y * c)
}
fn bands(t: &mut Checks) {
    let f = raw(SET, 0);
    let turn = |f: Frame, p| {
        if crop_hit(f, p, pt(1., 1.), 5., 20.) == CropHit::Turn {
            let q = f.local(p);
            Some((q.x.signum(), q.y.signum()))
        } else {
            None
        }
    };
    let at = |f, c, a, b| turn(f, past(f, a, b, c));
    t.ok(5862, CORNERS.iter().all(|&c| at(f, c, 10., 10.) == Some(c)));
    t.ok(
        5863,
        CORNERS.iter().all(|&c| {
            [(12., 0.), (0., 12.), (-4., 8.)]
                .iter()
                .all(|&(a, b)| at(f, c, a, b) == Some(c))
        }),
    );
    t.ok(
        5864,
        CORNERS
            .iter()
            .all(|&c| at(f, c, 25., 10.).is_none() && at(f, c, 10., 25.).is_none()),
    );
    t.ok(
        5865,
        [pt(100., 10.), pt(165., 50.), pt(60., 5.)]
            .iter()
            .all(|&p| turn(f, p).is_none()),
    );
    t.ok(
        5866,
        [pt(48., 22.), pt(53., 17.), pt(100., 50.), pt(145., 75.)]
            .iter()
            .all(|&p| turn(f, p).is_none()),
    );
    t.ok(
        5867,
        (25..=175).all(|x| {
            (-5..=105).all(|y| {
                let p = pt(x as f32, y as f32);
                turn(f, p).is_none()
                    || !matches!(crop_hit(f, p, pt(1., 1.), 5., 20.), CropHit::Corner(..))
            })
        }),
    );
    let ft = raw(SET, 300);
    t.ok(
        5868,
        CORNERS
            .iter()
            .all(|&c| at(ft, c, 10., 10.) == Some(c) && at(ft, c, 12., 0.) == Some(c)),
    );
    t.ok(
        5869,
        CORNERS.into_iter().zip(corners(ft)).all(|((x, y), p)| {
            turn(ft, p).is_none() && matches!(crop_hit(ft, p, pt(1., 1.), 5., 20.),CropHit::Corner(u,v) if (u.signum(),v.signum())==(x,y))
        }),
    );
    t.eq(5870, turn(ft, past(f, 10., 10., (-1., -1.))), None);
    // The page-independent crop hit test above takes explicit radii.
    // The following cases exercise the live editor's own skin and zoom.
    let grab = |b, p, alt, zoom| {
        let mut e = set(b, 0);
        let mut m = mouse(22, 10, true, false);
        m.mods.alt = alt;
        e.crop_at(m, p, pt(zoom, zoom));
        let s = pic(&e);
        if s.rotating.is_some() {
            CropHit::Turn
        } else if s.dragging {
            let q = raw(b, 0).local(s.draft.as_ref().unwrap().a());
            CropHit::Corner(-q.x.signum(), -q.y.signum())
        } else {
            CropHit::Draw
        }
    };
    let set_at = |x, y| grab(SET, pt(x, y), false, 1.);
    t.eq(5871, set_at(47., 17.), CropHit::Corner(-1., -1.));
    t.eq(
        5872,
        [set_at(35., 5.), set_at(165., 95.)],
        [CropHit::Turn; 2],
    );
    t.eq(5873, set_at(5., 5.), CropHit::Draw);
    t.eq(
        5874,
        [set_at(16., 16.), set_at(14., 14.)],
        [CropHit::Turn, CropHit::Draw],
    );
    t.eq(
        5875,
        [pt(-15., -15.), pt(215., 115.)].map(|p| grab(WHOLE, p, false, 1.)),
        [CropHit::Turn; 2],
    );
    t.eq(
        5876,
        [-5., -15.].map(|x| grab(WHOLE, pt(x, x), false, 4.)),
        [CropHit::Turn, CropHit::Draw],
    );
    let margin = |p, alt| {
        let mut e = zoomed(WHOLE);
        let mut m = mouse(0, 10, true, false);
        m.mods.alt = alt;
        e.crop_at(m, p, pt(1., 1.));
        pic(&e).dragging
    };
    t.ok(5877, !margin(pt(-15., -15.), false));
    t.ok(
        5878,
        [
            (WHOLE, pt(100., 50.)),
            (SET, pt(100., 50.)),
            (SET, pt(47., 17.)),
            (SET, pt(5., 5.)),
        ]
        .iter()
        .all(|&(b, p)| grab(b, p, true, 1.) == CropHit::Turn),
    );
    t.ok(5879, !margin(pt(20., 50.), true));
}
fn arithmetic(t: &mut Checks) {
    let o = pt(0., 0.);
    let deg = |n| rotated(o, n, pt(100., 0.));
    let from = |a, b| swept_angle(o, a, b, 0, false);
    let angle = |old, d| swept_angle(o, deg(0.), deg(d), old, false);
    let hi = pt(-10., 1.);
    let lo = pt(-10., -1.);
    t.eq(5880, angle(0, 10.), 100);
    t.eq(
        5881,
        [
            from(hi, lo),
            from(lo, hi),
            from(deg(175.), deg(-178.)),
            from(deg(-178.), deg(175.)),
        ],
        [114, -114, 70, -70],
    );
    t.eq(5882, swept_angle(o, hi, lo, 300, false), 414);
    t.eq(
        5883,
        [
            from(pt(10., 0.), pt(0., 10.)),
            from(pt(10., 0.), pt(0., -10.)),
            angle(400, 11.3),
            angle(-440, -3.),
        ],
        [450, -450, 450, -450],
    );
    t.eq(
        5884,
        [1.24, 1.26, -0.04, -0.06].map(|d| angle(0, d)),
        [12, 13, 0, -1],
    );
    t.eq(
        5885,
        [(0, 3.4), (15, 1.2), (0, -2.6), (445, 2.)]
            .map(|(n, d)| swept_angle(o, deg(0.), deg(d), n, true)),
        [30, 30, -30, 450],
    );
    t.eq(5886, swept_angle(o, deg(20.), deg(20.), 37, false), 37);
    t.eq(
        5887,
        swept_angle(pt(100., 50.), pt(110., 50.), pt(100., 60.), 0, false),
        450,
    );
}
fn session(t: &mut Checks) {
    let piv = pt(100., 50.);
    let p0 = pt(-15., -15.);
    let sweep = |d| rotated(piv, d, p0);
    let mut e = start();
    press(&mut e, p0);
    t.ok(5888, pic(&e).dragging && pic(&e).rotating.is_some());
    event(&mut e, sweep(2.), true, true, Mods::default(), 1.);
    t.ok(
        5889,
        pic(&e).angle == 20
            && pic(&e).rotating.is_some()
            && angle_label(&e).as_deref() == Some("2.0°"),
    );
    event(&mut e, sweep(3.33), true, true, Mods::default(), 1.);
    release(&mut e, sweep(3.33));
    t.eq(5890, (pic(&e).angle, pic(&e).dragging), (33, false));
    let f = cut(&e);
    t.ok(5891, f.w < 200 && f.center == piv && inside(f, 200., 100.));
    t.eq(
        5892,
        pic(&e).draft.as_ref().unwrap().bounds(),
        rect(WHOLE).bounds(),
    );
    let q = past(f, 15., 15., (-1., -1.));
    let back = stroke(&mut e, q, rotated(piv, -3.3, q), 1.);
    t.eq(
        5893,
        (pic(&e).angle, bounds(back), pending(&e)),
        (0, WHOLE, false),
    );
    let drag = |d, ctrl, down| {
        let mut e = start();
        press(&mut e, p0);
        event(
            &mut e,
            sweep(d),
            down,
            down,
            Mods {
                ctrl,
                ..Default::default()
            },
            1.,
        );
        pic(&e).angle
    };
    t.eq(
        5894,
        [drag(3.33, true, true), drag(-1.6, true, false)],
        [30, -20],
    );
    t.eq(5895, drag(70., false, true), 450);
    let alt = |p| {
        let mut e = set(SET, 0);
        event(
            &mut e,
            p,
            true,
            false,
            Mods {
                alt: true,
                ..Default::default()
            },
            1.,
        );
        e
    };
    let motion = |e: &mut Editor, p| {
        event(e, p, true, true, Mods::default(), 1.);
        pic(e).angle
    };
    let mut e = alt(pt(40., 50.));
    t.eq(
        5896,
        [motion(&mut e, pt(40., 45.)), motion(&mut e, pt(40., 55.))],
        [48, -48],
    );
    let mut e = alt(piv);
    t.eq(
        5897,
        [motion(&mut e, pt(105., 52.)), motion(&mut e, pt(130., 50.))],
        [0, 0],
    );
    t.eq(5898, motion(&mut e, rotated(piv, 4., pt(130., 50.))), 40);
    t.eq(5899, motion(&mut e, pt(101., 50.)), 40);
}
pub(super) fn run(t: &mut Checks) {
    bands(t);
    arithmetic(t);
    session(t);
    reports(t);
}

fn reports(t: &mut Checks) {
    use crate::{editor::Effect, picture::Work};
    let piv = pt(100., 50.);
    let start_at = pt(-20., -20.);
    let turn = |deg| {
        let p = rotated(piv, deg, start_at);
        pt(p.x.round_ties_even(), p.y.round_ties_even())
    };
    let (mid, end) = (turn(2.), turn(5.));
    // Compute
    // the reference independently from the centres of the reported pixels.
    let expected_at = |a: P, b: P, scale: f64| {
        let center = |v: f32| ((v as f64 * scale).floor() + 0.5) / scale;
        let theta = |p: P| (center(p.y) - 50.).atan2(center(p.x) - 100.);
        ((theta(b) - theta(a)).to_degrees() * 10.).round_ties_even() as i16
    };
    let expect = |a, b| expected_at(a, b, 1.);
    let want = expect(start_at, end);
    let send_at = |e: &mut Editor, p: P, button, down, drag, mods| {
        let (x, y, w, h) = origin(e);
        let g = image(e).pixel_geometry(e.layout().view.width, e.layout().view.height, 10, 20);
        let mut m = mouse(
            (x as f32 + p.x * w as f32 / 200. - g.left as f32 * 10.).floor() as usize,
            (y as f32 + p.y * h as f32 / 100. - g.top as f32 * 20.).floor() as usize,
            down,
            drag,
        );
        m.button = button;
        m.mods = mods;
        e.caps.receive("[?1016;1$y");
        e.update(Key::Mouse(m))
    };
    let normal = Mods::default();
    let alt = Mods {
        alt: true,
        ..normal
    };
    let ctrl = Mods {
        ctrl: true,
        ..normal
    };
    let hover = |e: &mut Editor, p, mods| {
        send_at(e, p, Button::None, false, false, mods);
        pic(e).pointer_shape
    };
    t.eq(5900, hover(&mut start(), start_at, normal), "grab");
    t.eq(
        5901,
        hover(&mut start(), pt(-3., -3.), normal),
        "nwse-resize",
    );
    t.eq(
        5902,
        hover(&mut start(), pt(-60., -60.), normal),
        "crosshair",
    );
    let held = || {
        let mut e = start();
        send_at(&mut e, start_at, Button::Left, true, false, normal);
        e
    };
    let mut e = held();
    t.ok(5903, pic(&e).dragging && pic(&e).rotating.is_some());
    let mut moving = held();
    t.eq(
        5904,
        [piv, pt(2., 2.)].map(|p| {
            send_at(&mut moving, p, Button::Left, true, true, normal);
            pic(&moving).pointer_shape
        }),
        ["grabbing"; 2],
    );
    let mut fx = send_at(&mut e, mid, Button::Left, true, true, normal);
    let mid_angle = pic(&e).angle;
    fx.extend(send_at(&mut e, end, Button::Left, true, true, normal));
    t.eq(
        5905,
        (mid_angle, pic(&e).angle),
        (expect(start_at, mid), want),
    );
    t.ok(5906, pic(&e).angle.abs_diff(50) <= 3);
    let angle = format!("{:.1}°", want as f32 * 0.1);
    t.eq(5907, angle_label(&e), Some(angle.clone()));
    t.ok(
        5908,
        e.status.contains(&format!("Rotate {angle}")) && e.status.contains("whole degrees"),
    );
    let no_crop = |fx: &[Effect]| {
        !fx.iter()
            .any(|f| matches!(f, Effect::Raster(Work::Crop(_))))
    };
    t.ok(
        5909,
        no_crop(&fx) && (image(&e).width, image(&e).height) == (200, 100),
    );
    let release = send_at(&mut e, end, Button::Left, false, false, normal);
    t.eq(
        5910,
        (pic(&e).angle, pic(&e).dragging, pic(&e).rotating.is_none()),
        (want, false, true),
    );
    t.ok(
        5911,
        pic(&e).layers.is_empty()
            && pic(&e).depth() == (0, 0)
            && e.doc().modified()
            && no_crop(&release),
    );
    let turned = || {
        let mut e = held();
        send_at(&mut e, mid, Button::Left, true, true, normal);
        send_at(&mut e, end, Button::Left, true, true, normal);
        send_at(&mut e, end, Button::Left, false, false, normal);
        e
    };
    let mut undo = turned();
    undo.update(Key::Ctrl('z'));
    t.ok(5912, !pic(&undo).cropping && !undo.doc().modified());
    let mut esc = turned();
    esc.update(Key::Esc);
    t.ok(5913, !pic(&esc).cropping && esc.editing_picture());
    let mut esc = held();
    send_at(&mut esc, mid, Button::Left, true, true, normal);
    esc.update(Key::Esc);
    let cancelled = !pic(&esc).cropping;
    send_at(&mut esc, end, Button::Left, true, true, normal);
    send_at(&mut esc, end, Button::Left, false, false, normal);
    t.ok(
        5914,
        cancelled && !pic(&esc).cropping && !pic(&esc).dragging && pic(&esc).layers.is_empty(),
    );
    let mut constrained = held();
    send_at(&mut constrained, end, Button::Left, true, true, ctrl);
    t.eq(5915, pic(&constrained).angle, 10 * ((want + 5) / 10));
    let apply = e.update(Key::Enter);
    t.ok(
        5916,
        matches!(apply.as_slice(), [Effect::Raster(Work::Crop(_))]) && pic(&e).angle == want,
    );
    // Show the central 100x100 source square enlarged, as in the
    // reference. Zoom level eight rounds to 760x380 device pixels.
    let magnified = || {
        let mut e = start();
        e.resize(23, 38 + usize::from(e.config.vertical_bar));
        let i = std::sync::Arc::make_mut(e.doc_mut().image.as_mut().unwrap());
        i.fit(8);
        i.x = 19;
        let v = e.layout().view;
        let geometry = image(&e).pixel_geometry(v.width, v.height, 10, 20);
        assert_eq!(
            (
                v.width,
                v.height,
                geometry.width,
                geometry.height,
                geometry.left
            ),
            (38, 19, 76, 19, 19)
        );
        e
    };
    let mut plain = magnified();
    let a = pt(140., 10.);
    send_at(&mut plain, a, Button::Left, true, false, normal);
    t.ok(5917, pic(&plain).dragging && pic(&plain).rotating.is_none());
    let mut z = magnified();
    t.eq(5918, hover(&mut z, a, alt), "grab");
    send_at(&mut z, a, Button::Left, true, false, alt);
    let held = pic(&z).rotating.is_some();
    let b = rotated(piv, -3., a);
    send_at(&mut z, b, Button::Left, true, true, alt);
    send_at(&mut z, b, Button::Left, false, false, normal);
    t.ok(
        5919,
        held && pic(&z).angle == expected_at(a, b, 3.8) && pic(&z).angle.abs_diff(-30) <= 3,
    );
    t.ok(
        5920,
        !pic(&z).dragging && pic(&z).rotating.is_none() && pic(&z).angle != 0,
    );
}
