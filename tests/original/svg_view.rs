//! SvgViewSpec. Use the real file classifier, editor and vector driver.
//! Keep the state just after accepting a parse separate from the state
//! after the asynchronous renderer finishes.
#[path = "svg_retention.rs"]
mod retention;
use super::{Driver, Editor, Product, Request, request, svg};
use crate::{
    buffer::{Buffer, Pos},
    config::Config,
    dialog::Kind,
    document::Document,
    editor::Effect,
    file,
    input::Key,
    menu::Action,
    original::{
        Checks, Scratch,
        editor::{keys, screen},
    },
    settings::{self, Settings},
    vector::{Scene, view::View},
};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const CIRCLE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\" viewBox=\"0 0 48 48\">\n<circle cx=\"24\" cy=\"24\" r=\"20\" fill=\"#ff0000\"/>\n</svg>\n";
const SQUARE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#0000ff\"/></svg>\n";
const ALT: Key = Key::Alt('t');
fn doc(dir: &Scratch, name: &str, s: &str) -> Document {
    file::open(&dir.file(name, s), false).unwrap()
}
fn open(dir: &Scratch, s: &str) -> Editor {
    let mut e = Editor::new(24, 80, Config::default());
    e.loaded(doc(dir, "pic.svg", s));
    e
}
pub(super) fn view(e: &Editor) -> &View {
    e.doc().vector.as_ref().unwrap()
}
pub(super) fn scene(e: &Editor) -> &Arc<Scene> {
    view(e).scene.as_ref().unwrap()
}
pub(super) fn parse_request(e: &Editor) -> Option<Request> {
    request(e).filter(|r| r.raster.is_none() && r.strip.is_none() && r.ahead.is_none())
}
pub(super) fn cells(e: &Editor) -> Option<Request> {
    request(e).filter(|r| r.raster.is_some_and(|t| !t.pixels))
}
pub(super) fn ink(e: &Editor) -> usize {
    if view(e).cells.is_none() {
        return 0;
    }
    let s = screen(e);
    let l = e.layout();
    let r = l.view;
    (l.top..l.top + r.height)
        .map(|y| {
            s.line_text(y)
                .chars()
                .skip(l.left)
                .take(r.width)
                .filter(|c| !c.is_whitespace())
                .count()
        })
        .sum()
}
fn accept_parse(e: &mut Editor, driver: &mut Driver) {
    let req = parse_request(e).expect("expected a scene request");
    let result = svg::parse(e.doc().buffer.text().as_bytes()).map(|s| {
        let cost = s.retained_bytes();
        Product::Scene(s, cost)
    });
    driver.accept(e, req, result)
}
/// The production main loop consumes an identical worker response. Wait
/// for the publish signal rather than racing the host scheduler.
pub(super) fn settle(e: &mut Editor, d: &mut Driver) {
    let t = Instant::now();
    let (wake, rx) = mpsc::channel();
    d.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    while d.running() || request(e).is_some() {
        d.tick(e, false);
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "vector driver did not settle"
        );
        if d.running() {
            let _ = rx.recv_timeout(Duration::from_millis(10));
        }
    }
}
fn ready(dir: &Scratch, s: &str) -> Editor {
    let mut e = open(dir, s);
    settle(&mut e, &mut Driver::default());
    e
}
/// Enqueue a completed response using a deliberately stale ticket.
pub(super) fn late(e: &mut Editor, req: Request, result: Result<Product, &'static str>) {
    let mut driver = Driver {
        active: Some(req),
        ..Default::default()
    };
    let (wake, rx) = mpsc::channel();
    driver.jobs.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    driver.jobs.start(move |_, tx| {
        let _ = tx.send(result);
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    driver.tick(e, false);
}
fn opening(t: &mut Checks, dir: &Scratch) {
    let mut e = open(dir, CIRCLE);
    let path = dir.0.join("pic.svg");
    t.ok(4774, e.doc().showing_vector());
    t.ok(
        4775,
        e.doc().buffer.text().trim_end() == CIRCLE.trim_end() && !e.doc().readonly,
    );
    let first = parse_request(&e).unwrap();
    t.ok(
        4776,
        e.doc().path.as_ref() == Some(&path)
            && first.doc == e.doc().id
            && first.revision == e.doc().revision,
    );
    // Rust assigns the driver's display serial to the first surface.
    let mut d = Driver {
        serial: 6,
        ..Default::default()
    };
    accept_parse(&mut e, &mut d);
    t.ok(4777, view(&e).scene.is_some());
    t.ok(4778, parse_request(&e).is_none());
    t.eq(
        4780,
        view(&e).label().split_whitespace().nth(1),
        Some("48×48"),
    );
    t.ok(4781, ink(&e) > 20);
    t.ok(4782, cells(&e).is_none());
    t.ok(4783, e.status_right().starts_with("SVG 48"));
    settle(&mut e, &mut d);
    t.eq(4779, view(&e).cells.as_ref().map(|s| s.serial), Some(7));
    let mut invalid = Editor::new(24, 80, Default::default());
    invalid.loaded(doc(dir, "x.svg", "<html><body><svg/></body></html>"));
    t.ok(
        4784,
        !invalid.doc().showing_vector() && invalid.doc().image.is_none(),
    );
    t.ok(4785, invalid.status.contains("does not look like SVG"));
    invalid.loaded(doc(dir, "doc.xml", CIRCLE));
    t.ok(4786, !invalid.doc().showing_vector());
    let mut jump = open(dir, CIRCLE);
    jump.doc_mut().goto_text(Pos::new(1, 0));
    t.ok(4787, !jump.doc().showing_vector());
    let mut failed = open(dir, CIRCLE);
    let req = parse_request(&failed).unwrap();
    Driver::default().accept(&mut failed, req, Err("boom"));
    t.ok(
        4788,
        !failed.doc().showing_vector() && view(&failed).error == Some("boom"),
    );
    t.ok(
        4789,
        failed.status.starts_with("Cannot show this SVG: boom"),
    );
    failed.update(ALT);
    t.ok(4790, !failed.doc().showing_vector());
    let mut stale = open(dir, CIRCLE);
    let status = stale.status.clone();
    let mut ticket = parse_request(&stale).unwrap();
    ticket.revision += 5;
    late(&mut stale, ticket, Err("late"));
    t.ok(4791, stale.doc().showing_vector() && stale.status == status);
    e.loaded(doc(dir, "two.svg", SQUARE));
    e.switch(0);
    t.ok(4792, e.docs.last().is_some_and(Document::showing_vector));
}
fn toggles(t: &mut Checks, dir: &Scratch) {
    let mut e = ready(dir, CIRCLE);
    let old = scene(&e).clone();
    e.update(ALT);
    t.ok(4793, !e.doc().showing_vector() && view(&e).scene.is_some());
    t.ok(4794, e.doc().image.is_none() && !e.doc().readonly);
    e.update(ALT);
    t.ok(4795, e.doc().showing_vector());
    t.ok(4796, parse_request(&e).is_none());
    t.ok(4797, Arc::ptr_eq(&old, scene(&e)));
    let item = |e: &Editor| {
        e.menu_items(3)
            .iter()
            .any(|i| i.action == Action::Key(ALT) && i.label.contains("SVG"))
    };
    t.ok(4798, item(&e));
    e.loaded(doc(dir, "a.txt", "x"));
    t.ok(4799, !item(&e));
    e.switch(0);
    t.ok(
        4800,
        e.doc().showing_vector() && parse_request(&e).is_none(),
    );
}
fn edits(t: &mut Checks, dir: &Scratch) {
    let mut e = ready(dir, CIRCLE);
    let old = scene(&e).clone();
    e.update(ALT);
    e.doc_mut().buffer = Buffer::new(&CIRCLE.replace("#ff0000", "#00ff00"));
    keys(&mut e, [Key::Char(' '), Key::Backspace, ALT]);
    t.eq(
        4801,
        parse_request(&e).map(|r| r.revision),
        Some(e.doc().revision),
    );
    t.ok(4802, ink(&e) > 20);
    settle(&mut e, &mut Driver::default());
    t.ok(4803, !Arc::ptr_eq(scene(&e), &old));
    let saved = e.update(Key::Ctrl('s'));
    let mut bytes = vec![];
    file::encode(e.doc(), &mut bytes).unwrap();
    t.ok(
        4804,
        saved
            .iter()
            .any(|effect| matches!(effect,Effect::Save(path,_) if *path==dir.0.join("pic.svg")))
            && String::from_utf8(bytes).unwrap().contains("#00ff00"),
    );
    t.ok(
        4805,
        e.doc().journalable() && e.doc().reader.is_none() && e.doc().image.is_none(),
    );
    e.update(Key::CtrlShift('s'));
    t.ok(
        4806,
        e.dialog.as_ref().is_some_and(|d| d.kind == Kind::SaveAs),
    );
    e.update(Key::Esc);
    let before = e.doc().buffer.clone();
    e.update(Key::Char('x'));
    let paste = e.update(Key::Ctrl('v'));
    keys(&mut e, [Key::Ctrl('a'), Key::Ctrl('x')]);
    t.ok(4807, e.doc().buffer == before);
    t.ok(4808, !paste.iter().any(|x| matches!(x, Effect::Paste)));
    let seq = e.doc().revision;
    e.update(Key::Ctrl('z'));
    t.ok(4809, e.doc().revision != seq && parse_request(&e).is_some());
}
fn config(t: &mut Checks, dir: &Scratch) {
    let mut source = Config::default();
    let warnings = source.apply("svg-view = source\n");
    t.ok(4810, !source.svg_picture && warnings.is_empty());
    let mut c = source.clone();
    c.apply("svg-view = picture\n");
    t.ok(4811, c.svg_picture);
    t.eq(4812, Config::default().apply("svg-view = maybe\n").len(), 1);
    t.ok(4813, Config::default().svg_picture);
    let mut read = Config::default();
    read.apply(&settings::rewrite("", &source));
    t.ok(4814, !read.svg_picture);
    t.ok(
        4815,
        include_str!("../../src/help.txt").contains("svg-view"),
    );
    let mut e = Editor::new(24, 80, source);
    e.loaded(doc(dir, "pic.svg", CIRCLE));
    t.ok(4816, !e.doc().showing_vector());
    e.update(ALT);
    t.ok(4817, e.doc().showing_vector());
    let mut options = Settings::new(&Config::default());
    options.selected = settings::ROWS
        .iter()
        .position(|r| r.key == "svg-view")
        .unwrap();
    let choices = [0, 1].map(|_| {
        options.update(Key::Char(' '), 24, 80);
        options.draft.svg_picture
    });
    t.eq(4818, choices, [false, true]);
}
pub(crate) fn run(t: &mut Checks) {
    let dir = Scratch::new();
    opening(t, &dir);
    toggles(t, &dir);
    edits(t, &dir);
    config(t, &dir);
    zoom(t, &dir);
    raster(t, &dir);
    queries(t);
    safety(t, &dir);
    jobs(t);
    epochs(t, &dir);
    retention::run(t, &dir);
}

use crate::{
    formats::deflate::Packed,
    input::{Button, Mouse},
    vector::{
        self, Matrix, Point, Rect,
        view::{Grid, Target, Zoom},
    },
};

fn mouse(e: &mut Editor, x: usize, y: usize, button: Button, pressed: bool, drag: bool) {
    let l = e.layout();
    e.update(Key::Mouse(Mouse {
        x: x + l.left,
        y: y + l.top,
        button,
        pressed,
        drag,
        clicks: 1,
        mods: Default::default(),
    }));
}
fn wheel(e: &mut Editor, up: bool) {
    let v = e.layout().view;
    mouse(
        e,
        v.width / 2,
        v.height / 2,
        if up {
            Button::WheelUp
        } else {
            Button::WheelDown
        },
        true,
        false,
    );
}
pub(super) fn target(e: &Editor, pixels: bool) -> Target {
    view(e).geometry(e.vector_grid()).unwrap().target(pixels)
}
// Native SVG coordinates in Rust are continuous. Convert the actual
// scene-to-cell transform back to source coordinates for crop comparisons.
pub(super) fn crop(e: &Editor) -> Rect {
    let t = target(e, false);
    Rect::new(0., 0., t.width as f32, t.height as f32).map(t.transform.inverse().unwrap())
}
fn zoom(t: &mut Checks, dir: &Scratch) {
    const SIDE: usize = 1 << 24;
    let mut e = ready(dir, CIRCLE);
    let dims = |s: &Scene| (s.width as usize, s.height as usize);
    t.eq(4819, dims(scene(&e)), (SIDE, SIDE));
    let size =
        |w, h| dims(&svg::parse(format!("<svg width='{w}' height='{h}'/>").as_bytes()).unwrap());
    t.eq(4820, size(200, 100), (SIDE, SIDE / 2));
    t.ok(4821, size(1000, 1).1 >= 16000);
    let fit = target(&e, true);
    t.ok(4822, fit.width > 48 && fit.height > 48);
    let before = crop(&e);
    wheel(&mut e, true);
    let new = crop(&e);
    let inside = |r: Rect| {
        r.x >= 0. && r.y >= 0. && r.w > 0. && r.h > 0. && r.right() <= 48. && r.bottom() <= 48.
    };
    t.ok(4823, inside(new) && new.w * new.h < 48. * 48.);
    let grid = view(&e).cells.as_ref().map(|s| s.target);
    t.ok(4824, grid == Some(target(&e, false)));
    for _ in 0..3 {
        wheel(&mut e, false);
    }
    let back = crop(&e);
    t.ok(
        4828,
        (back.w - before.w).abs() < 1e-4 && (back.h - before.h).abs() < 1e-4,
    );
    e.update(Key::Char('f'));
    for _ in 0..60 {
        wheel(&mut e, true);
    }
    let width = crop(&e).w / 48. * SIDE as f32;
    t.ok(4825, width < (SIDE / 100) as f32);
    wheel(&mut e, true);
    let deep = crop(&e).w / 48. * SIDE as f32;
    t.ok(4826, (deep - width).abs() * 50. <= width);
    t.ok(4827, width >= 30000.);
    // The 100x25 cell grid has 1:4 cells, giving a square viewport and
    // exactly 100x50 half-block samples for the centred half-width crop.
    let v = e.doc_mut().vector.as_mut().unwrap();
    v.reset(Zoom::Relative(2.));
    let m = v
        .geometry(Grid {
            w: 100,
            h: 25,
            cw: 1,
            ch: 4,
        })
        .unwrap()
        .target(false)
        .transform;
    let lo = m.map(Point::new(12., 12.));
    let hi = m.map(Point::new(36., 36.));
    t.ok(
        4829,
        lo.x.abs() < 1e-6
            && lo.y.abs() < 1e-6
            && (hi.x - 100.).abs() < 1e-6
            && (hi.y - 50.).abs() < 1e-6,
    );
    e.update(Key::Char('f'));
    mouse(&mut e, 10, 2, Button::Left, true, false);
    mouse(&mut e, 30, 8, Button::Left, true, true);
    mouse(&mut e, 30, 8, Button::Left, false, false);
    let region = crop(&e);
    t.ok(4830, inside(region) && region != before);
}

fn big() -> String {
    let mut data =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"100\">".to_owned();
    for i in 1..=9000 {
        data.push_str(&format!("<path d=\"M0 0 L{i} 100 L100 {} Z\"/>", i % 97));
    }
    data.push_str("</svg>");
    data
}
// The reference compares a command/segment estimate with 20,000.
// Count the emitted segments as a lower bound for these solid fixtures.
fn segments(nodes: &[vector::Node]) -> usize {
    nodes
        .iter()
        .map(|n| match &n.op {
            vector::Kind::Fill(p, ..) | vector::Kind::Stroke(p, ..) => 1 + p.0.len(),
            vector::Kind::Group(g) => 1 + segments(&g.children),
            _ => 1,
        })
        .sum()
}
fn raster(t: &mut Checks, dir: &Scratch) {
    let mut small = open(dir, CIRCLE);
    let mut d = Driver {
        serial: 3,
        ..Default::default()
    };
    settle(&mut small, &mut d);
    let key = view(&small).cells.as_ref().unwrap();
    t.ok(
        4831,
        key.serial == 4
            && key.epoch == view(&small).epoch
            && key.target.width > 0
            && key.target.height > 0
            && key.target.width <= small.layout().view.width,
    );
    let mut e = open(dir, &big());
    accept_parse(&mut e, &mut d);
    let sc = scene(&e).clone();
    t.ok(4832, segments(&sc.nodes) > 20000);
    let req = cells(&e).unwrap();
    t.ok(
        4833,
        req.doc == e.doc().id && req.epoch == view(&e).epoch && req.revision == e.doc().revision,
    );
    let k = req.raster.unwrap();
    let out = vector::render(&sc, k.width, k.height, k.transform, [0; 4], &|| false).unwrap();
    let response = || {
        Ok(Product::Surface(
            vector::Output {
                image: out.image.clone(),
                ..out
            },
            Packed::Untried,
        ))
    };
    late(&mut e, Request { epoch: 99, ..req }, response());
    t.ok(4835, view(&e).cells.is_none() && ink(&e) == 0);
    late(
        &mut e,
        Request {
            raster: Some(Target {
                width: k.width + 1,
                ..k
            }),
            ..req
        },
        response(),
    );
    t.ok(4836, view(&e).cells.is_none() && ink(&e) == 0);
    d.accept(&mut e, req, response());
    t.ok(4834, ink(&e) > 0 && cells(&e).is_none());
    wheel(&mut e, true);
    t.ok(
        4837,
        cells(&e).is_some_and(|r| r.raster.unwrap().transform != k.transform),
    );
    t.ok(4838, ink(&e) > 0);
    t.ok(
        4839,
        vector::render(&sc, 5000, 5000, Matrix::scale(500., 500.), [0; 4], &|| {
            false
        })
        .is_err(),
    );
    t.eq(
        4840,
        vector::render(&sc, 37, 19, Matrix::scale(0.37, 0.19), [0; 4], &|| false)
            .map(|r| (r.image.width, r.image.height)),
        Ok((37, 19)),
    );
    let start = Instant::now();
    let mut icon = ready(dir, CIRCLE);
    for _ in 0..8 {
        mouse(&mut icon, 5, 5, Button::WheelUp, true, false);
        settle(&mut icon, &mut d);
    }
    std::hint::black_box(ink(&icon));
    t.ok(4841, start.elapsed() < Duration::from_secs(2));
}

fn queries(t: &mut Checks) {
    use std::cell::{Cell, RefCell};
    let input = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><text font-family="Foo Sans, monospace" font-weight="bold">Hi<tspan font-style="italic">!</tspan></text><image href="pic.png" width="1" height="1"/><image href="data:image/png;base64,AA=="/></svg>"#;
    // There is no separate prepass. Observe every lookup made by the
    // actual parser before the scene is handed to the rasteriser.
    let refs = RefCell::new(vec![]);
    let fonts = RefCell::new(vec![]);
    let on_font = |name: &str, b: bool, i: bool| {
        fonts.borrow_mut().push((name.to_owned(), b, i));
        None
    };
    let scene = svg::parse_with_fonts(
        input,
        &|path| {
            refs.borrow_mut().push(path.to_owned());
            None
        },
        &on_font,
        &|| false,
    )
    .unwrap();
    let queries = fonts.take();
    t.eq(
        4842,
        queries.first(),
        Some(&("Foo Sans, monospace".to_owned(), true, false)),
    );
    let singles = ["monospace", "sans-serif", "serif"].map(|s| queries.iter().any(|v| v.0 == s));
    t.eq(4843, singles, [true; 3]);
    t.ok(4844, queries.iter().any(|v| v.2));
    svg::parse_with_fonts(CIRCLE, &|_| None, &on_font, &|| false).unwrap();
    t.ok(4845, fonts.borrow().is_empty());
    t.eq(4846, refs.take(), ["pic.png"]);
    t.ok(4850, scene.warnings.iter().any(|s| s.contains("no font")));
    // In Rust an interrupted font resolution must propagate Cancelled
    // through the SVG job, separately from an ordinary missing face.
    let interrupted = Cell::new(false);
    let cancelled = svg::parse_with_fonts(
        input,
        &|_| None,
        &|_, _, _| {
            interrupted.set(true);
            None
        },
        &|| interrupted.get(),
    );
    t.ok(
        4861,
        interrupted.get() && matches!(cancelled, Err("Cancelled")),
    );
}
fn safety(t: &mut Checks, dir: &Scratch) {
    let e = open(dir, CIRCLE);
    let s = screen(&e);
    t.ok(4851, s.rows == 24 && ink(&e) == 0);
    let junk = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"0\" height=\"0\"><path d=\"M Z Q\"/></svg>";
    let failed = ready(dir, junk);
    t.ok(4852, !failed.doc().showing_vector());
    let mut d = Driver::default();
    let (wake, done) = mpsc::channel();
    d.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    d.start(parse_request(&e).unwrap(), &e, false);
    done.recv_timeout(Duration::from_secs(5)).unwrap();
    let checked = match d.jobs.receive() {
        Some(Ok(Product::Scene(_, bytes))) => Some(bytes),
        _ => None,
    };
    let scene = svg::parse(CIRCLE.as_bytes()).unwrap();
    t.eq(4853, checked, Some(scene.retained_bytes()));
    t.ok(
        4854,
        (1..=10_000_000).contains(&segments(&scene.nodes)) && scene.retained_bytes() > 0,
    );
    t.eq(
        4855,
        ["a/B.SVG", "x.svgz", "x.xml"].map(|p| svg::is_path(p.as_ref())),
        [true, true, false],
    );
    let placeholder = e
        .doc()
        .image
        .as_deref()
        .or_else(|| view(&e).cells.as_ref().map(|s| &s.image));
    t.eq(
        4856,
        placeholder.map(|im| (im.width, im.height)),
        Some((1, 1)),
    );
}
fn jobs(t: &mut Checks) {
    use crate::jobs::Worker;
    let busy = |worker: &mut Worker<()>| {
        let (began, started) = mpsc::channel();
        let (end, died) = mpsc::channel();
        worker.start(move |stop, _| {
            let mut n = 1usize;
            let time = Instant::now();
            let mut signalled = false;
            while !stop.stopped() && time.elapsed() < Duration::from_secs(5) {
                n = n.to_string().len() + n % 7919 + 1;
                if !signalled && time.elapsed() >= Duration::from_millis(20) {
                    let _ = began.send(());
                    signalled = true;
                }
            }
            let _ = end.send(stop.stopped());
        });
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        died
    };
    let mut w = Worker::default();
    let died = busy(&mut w);
    let start = Instant::now();
    w.start(|_, _| {});
    let elapsed = start.elapsed();
    t.eq(4857, died.recv_timeout(Duration::from_secs(1)), Ok(true));
    t.ok(4858, elapsed < Duration::from_millis(50));
    let mut finished = Worker::<()>::default();
    let (wake, done) = mpsc::channel();
    finished.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    finished.start(|_, _| {});
    done.recv_timeout(Duration::from_secs(2)).unwrap();
    t.ok(4859, !finished.running());
    let died = busy(&mut w);
    w.cancel();
    t.ok(
        4860,
        died.recv_timeout(Duration::from_secs(1)) == Ok(true) && !w.running(),
    );
}
fn epochs(t: &mut Checks, dir: &Scratch) {
    let mut e = open(dir, CIRCLE);
    let before = parse_request(&e).unwrap();
    e.doc_mut().reload(doc(dir, "pic.svg", SQUARE));
    let after = parse_request(&e).unwrap();
    t.eq(
        4863,
        (
            after.epoch != before.epoch,
            after.revision == before.revision,
        ),
        (true, true),
    );
    let s = svg::parse(CIRCLE.as_bytes()).unwrap();
    let bytes = s.retained_bytes();
    late(&mut e, before, Ok(Product::Scene(s, bytes)));
    t.ok(4864, view(&e).scene.is_none());
    t.eq(4865, parse_request(&e), Some(after));
    let mut closed = ready(dir, CIRCLE);
    let old = (closed.doc().id, view(&closed).epoch);
    closed.update(Key::Ctrl('w'));
    closed.loaded(doc(dir, "pic.svg", CIRCLE));
    t.ok(
        4866,
        parse_request(&closed).is_some_and(|r| (r.doc, r.epoch) != old),
    );
    let mut saved = ready(dir, CIRCLE);
    let path = dir.file("notes.txt", CIRCLE);
    saved.saved(path.clone(), file::stamp(&path).unwrap().unwrap());
    t.ok(4871, !saved.doc().showing_vector());
    let mut rename = ready(dir, CIRCLE);
    rename.doc_mut().path = Some(dir.0.join("data.csv"));
    rename.update(ALT);
    t.ok(
        4872,
        !rename.doc().showing_vector() && rename.doc().table.is_none(),
    );
}
