//! SvgViewSpec graphics payload sizes and the late driver regression cases.
use super::*;
use crate::{
    app::original_discovery::arrive,
    original::image_view::{blank, kitty},
    render::original_wire::{dimensions, image_placed},
    vector::original_raster::stroke_edges,
};
fn payloads(t: &mut Checks, dir: &Scratch) {
    let fit = |is_kitty: bool, w, h, sw, sh| {
        let mut e = Editor::new(
            h + 3,
            w,
            Config {
                vertical_bar: false,
                ..Default::default()
            },
        );
        if is_kitty {
            kitty(&mut e, "kitty");
        } else {
            e.caps.receive("[6;16;8t");
            e.caps.receive("[?1;2;4c");
        }
        let s = format!("<svg width='{sw}' height='{sh}'><rect width='5' height='6'/></svg>");
        e.loaded(doc(dir, "pic.svg", &s));
        assert_eq!((e.layout().view.width, e.layout().view.height), (w, h));
        settle(&mut e, &mut Driver::default());
        dimensions(&e)
    };
    let k = fit(true, 200, 50, 256, 128);
    t.eq(
        4867,
        k.map(|(_, (w, h))| (w * h <= 1_200_000, w * h * 100 >= 1_200_000 * 95, w > 256)),
        Some((true, true, true)),
    );
    let sx = fit(false, 200, 50, 256, 128);
    t.ok(
        4868,
        sx.is_some_and(|(display, raster)| display == raster && raster.0 >= 1500),
    );
    let mut b = Editor::new(
        53,
        200,
        Config {
            vertical_bar: false,
            ..Default::default()
        },
    );
    kitty(&mut b, "kitty");
    b.doc_mut().load_frames(vec![(blank(256, 128, "PNG"), 0)]);
    t.ok(
        4869,
        dimensions(&b).is_some_and(|(_, raster)| raster.0 <= 256),
    );
    let huge = fit(false, 400, 120, 4096, 4096);
    t.ok(
        4870,
        huge.is_some_and(|(display, raster)| display == raster && raster.0 * raster.1 <= 2_500_000),
    );
}
fn cached(e: &Editor) -> Vec<bool> {
    e.docs
        .iter()
        .map(|d| d.vector.as_ref().is_some_and(|v| v.scene.is_some()))
        .collect()
}
fn retention(t: &mut Checks, dir: &Scratch) {
    // Rust has no standalone keepScenes function. Give the driver scenes
    // with the requested relative weights and activate in timestamp order.
    // Complete the visits with a text tab so every subject is inactive.
    let retain = |cases: &[(usize, usize)]| {
        let mut e = Editor::new(24, 80, Default::default());
        let mut d = Driver::default();
        for (i, &(_, cost)) in cases.iter().enumerate() {
            let shapes = "<rect width='1' height='1'/>".repeat(cost);
            let src = format!("<svg width='100' height='100'>{shapes}</svg>");
            e.loaded(doc(dir, &format!("w{i}.svg"), &src));
            settle(&mut e, &mut d);
        }
        let mut visits: Vec<_> = (0..cases.len()).collect();
        visits.sort_by_key(|&i| cases[i].0);
        for i in visits {
            e.switch(i);
            d.tick(&mut e, false);
            settle(&mut e, &mut d);
        }
        e.loaded(doc(dir, "last.txt", ""));
        d.tick(&mut e, false);
        cached(&e)[..cases.len()].to_vec()
    };
    // Reference budgets (count, cost): (2,100), (3,10), (3,10).
    t.eq(
        4873,
        retain(&[(1, 1), (5, 1), (3, 1), (4, 1)]),
        [false, true, false, true],
    );
    t.eq(4874, retain(&[(9, 4), (8, 5), (7, 6)]), [true, true, false]);
    t.eq(
        4875,
        retain(&[(9, 50), (8, 5), (7, 6)]),
        [true, false, false],
    );
    let mut e = Editor::new(24, 80, Config::default());
    let mut d = Driver::default();
    for i in 1..=5 {
        e.loaded(doc(dir, &format!("p{i}.svg"), CIRCLE));
        settle(&mut e, &mut d);
    }
    for i in 0..5 {
        e.switch(i);
        d.tick(&mut e, false);
    }
    let retained = cached(&e)
        .iter()
        .enumerate()
        .filter(|(i, yes)| *i != e.active && **yes)
        .count();
    t.ok(4876, retained <= 2);
    e.switch(0);
    t.ok(
        4877,
        parse_request(&e).is_some() || view(&e).scene.is_some(),
    );
}
fn overlay(t: &mut Checks, dir: &Scratch) {
    let mut e = ready(dir, CIRCLE);
    kitty(&mut e, "kitty");
    let wanted = |e: &Editor| {
        request(e).is_some_and(|r| r.raster.is_some_and(|k| k.pixels))
            || e.overlay_image().is_some()
    };
    t.ok(4878, wanted(&e));
    t.ok(4879, !image_placed(&e) && ink(&e) > 0);
    settle(&mut e, &mut Driver::default());
    t.ok(4880, image_placed(&e));
    e.update(Key::Char('a'));
    t.eq(
        4881,
        (wanted(&e), image_placed(&e), e.status.as_str()),
        (false, false, "Image view: ASCII"),
    );
    t.ok(4882, cells(&e).is_some() || view(&e).cells.is_some());
    e.update(Key::Char('a'));
    let color = wanted(&e);
    e.update(Key::Char('a'));
    t.eq(4883, (color, wanted(&e)), (false, true));
}
fn fonts(t: &mut Checks, dir: &Scratch) {
    let mut d = Driver::default();
    let mut e = open(dir, CIRCLE);
    let before = parse_request(&e).unwrap();
    // With no provider the Rust parser falls back to its bundled faces.
    accept_parse(&mut e, &mut d);
    let marked = scene(&e).warnings.iter().any(|s| s.contains("font"));
    t.ok(4884, marked && parse_request(&e).is_none());
    arrive(&mut e);
    d.tick(&mut e, false);
    t.ok(
        4885,
        parse_request(&e).is_some_and(|r| r.epoch != before.epoch),
    );
    let mut delayed = open(dir, CIRCLE);
    let ticket = parse_request(&delayed).unwrap();
    let scene = svg::parse(CIRCLE.as_bytes()).unwrap();
    let bytes = scene.retained_bytes();
    arrive(&mut delayed);
    Driver::default().accept(&mut delayed, ticket, Ok(Product::Scene(scene, bytes)));
    t.ok(4886, parse_request(&delayed).is_some());
}
fn limits(t: &mut Checks, dir: &Scratch) {
    let mut d = Driver::default();
    let mut b = open(dir, &big());
    accept_parse(&mut b, &mut d);
    let req = cells(&b).unwrap();
    d.accept(&mut b, req, Err("failed"));
    t.ok(4887, cells(&b).is_none());

    let make = |inner: &str| {
        let mut e = open(
            dir,
            &format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\">{inner}</svg>"
            ),
        );
        accept_parse(&mut e, &mut Driver::default());
        e
    };
    let dashed=make(&(1..=40).map(|i|format!("<path d=\"M0 {i} L100 {i}\" stroke=\"black\" stroke-width=\"50\" stroke-dasharray=\"0.0011 0.0011\"/>")).collect::<String>());
    fn expensive(nodes: &[vector::Node]) -> bool {
        nodes.iter().any(|n| match &n.op {
            vector::Kind::Group(g) => expensive(&g.children),
            vector::Kind::Stroke(..) => stroke_edges(n).is_some_and(|count| count > 20000),
            _ => false,
        })
    }
    t.ok(
        4888,
        expensive(&scene(&dashed).nodes) && cells(&dashed).is_some(),
    );
    let layered = make(
        &"<rect width=\"100\" height=\"100\" fill=\"#336699\" fill-opacity=\"0.5\"/>".repeat(2500),
    );
    t.eq(
        4889,
        (
            segments(&scene(&layered).nodes) <= 20000,
            view(&layered).cells.is_some(),
            cells(&layered).is_some(),
        ),
        (true, true, true),
    );
    let mut src = ready(dir, CIRCLE);
    keys(&mut src, [ALT, Key::Char(' '), Key::Backspace]);
    t.ok(4890, parse_request(&src).is_none());
}
pub(super) fn run(t: &mut Checks, dir: &Scratch) {
    payloads(t, dir);
    retention(t, dir);
    overlay(t, dir);
    fonts(t, dir);
    limits(t, dir);
}
