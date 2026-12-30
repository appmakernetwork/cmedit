//! PdfViewSpec and related page-view checks. Page numbers at the test
//! boundary are one-based. In Rust the reader and the page source index
//! from zero and use (document, revision, epoch) to identify a request.
#[path = "pdf_neighbors.rs"]
mod neighbors;
#[path = "page_strip.rs"]
mod strip;
#[path = "docx_view.rs"]
mod word;
use super::{
    Driver, Editor, Product, Request,
    original_svg_view::{cells, crop, ink, late, parse_request, scene, target, view},
    request,
};
use crate::{
    config::{Config, PageMode},
    dialog::Kind as DialogKind,
    document::Document,
    editor::Effect,
    formats::{Reader, pdf},
    input::{Button, Key, Mods, Mouse, Nav},
    menu::Action,
    original::{
        Checks,
        editor::{keys, load, screen},
        image_view::kitty,
    },
    settings::{self, Settings},
    vector::{
        self, Brush, Kind, Rect, Scene,
        pages::{Cached, Pages},
        view::Zoom,
    },
};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

const ALT: Key = Key::Alt('t');
fn nav(n: Nav) -> Key {
    Key::Nav(n, Mods::default())
}
fn pointer(x: usize, y: usize, button: Button, pressed: bool, drag: bool, ctrl: bool) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed,
        drag,
        clicks: 1,
        mods: Mods {
            ctrl,
            ..Default::default()
        },
    })
}
fn middle(e: &Editor, b: Button, ctrl: bool) -> Key {
    let l = e.layout();
    pointer(
        l.left + l.view.width / 2,
        l.top + l.view.height / 2,
        b,
        true,
        false,
        ctrl,
    )
}
fn goto(e: &mut Editor, n: usize) {
    e.update(Key::Ctrl('g'));
    keys(e, n.to_string().chars().map(Key::Char));
    e.update(Key::Enter);
}
fn pdf_bytes(n: usize) -> Vec<u8> {
    pdf_source(n, false, false)
}
fn pdf_source(n: usize, short: bool, cover: bool) -> Vec<u8> {
    use std::fmt::Write;
    let kids = (0..n)
        .map(|k| format!("{} 0 R", 4 + 2 * k))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    for k in 0..n {
        let i = k + 1;
        let mut data = format!("BT /F1 24 Tf 72 720 Td (This is page {i}) Tj ET\n");
        for j in 0..40 {
            writeln!(
                data,
                "BT /F1 11 Tf 72 {} Td (Body line {j} of page {i}) Tj ET",
                690 - 15 * j
            )
            .unwrap();
        }
        if short {
            data = if cover && k == 0 {
                "0 0 1 rg 100 100 400 400 re f".into()
            } else {
                format!("BT /F1 12 Tf 72 700 Td (Page {i}) Tj ET")
            };
        }
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",5+2*k));
        objs.push(format!(
            "<< /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        ));
    }
    let mut out = "%PDF-1.4\n".to_owned();
    for (i, s) in objs.iter().enumerate() {
        writeln!(out, "{} 0 obj\n{s}\nendobj", i + 1).unwrap();
    }
    write!(
        out,
        "trailer\n<< /Size {} /Root 1 0 R >>\n%%EOF\n",
        objs.len() + 1
    )
    .unwrap();
    out.into_bytes()
}
fn install(e: &mut Editor, r: Reader, path: &str) {
    let mut d = Document::reader(r);
    d.path = Some(path.into());
    e.loaded(d);
}
fn with_reader(cfg: Config, gfx: bool, reader: Reader) -> Editor {
    let mut e = Editor::new(40, 100, cfg);
    if gfx {
        kitty(&mut e, "kitty");
    }
    install(&mut e, reader, "/tmp/doc.pdf");
    e
}
fn open_n(n: usize, cfg: Config, gfx: bool) -> Editor {
    with_reader(cfg, gfx, pdf::read(&pdf_bytes(n)).unwrap())
}
fn opened(mode: PageMode, gfx: bool) -> Editor {
    open_n(
        5,
        Config {
            pdf_view: mode,
            ..Default::default()
        },
        gfx,
    )
}
fn page() -> Editor {
    opened(PageMode::Auto, true)
}
fn on(e: &Editor) -> bool {
    e.doc().pages().is_some()
}
fn pages(e: &Editor) -> &Pages {
    view(e).pages.as_ref().unwrap()
}
fn pages_mut(e: &mut Editor) -> &mut Pages {
    e.doc_mut().vector.as_mut().unwrap().pages.as_mut().unwrap()
}
fn current(e: &Editor) -> usize {
    pages(e).index + 1
}
fn reading(e: &Editor) -> usize {
    e.doc().reader.as_ref().unwrap().current + 1
}
fn caps(e: &mut Editor) {
    keys(
        e,
        ["[6;16;8t", "_Gi=31;OK"].map(|r| Key::Reply(r.to_owned())),
    );
}
fn parse_cfg(key: &str, value: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let errors = c.apply(&format!("{key} = {value}\n"));
    (c, errors)
}
fn reread(c: &Config) -> Config {
    let mut read = Config::default();
    read.apply(&settings::rewrite("", c));
    read
}
fn options(key: &str) -> Vec<Config> {
    let mut s = Settings::new(&Config::default());
    s.selected = settings::ROWS
        .iter()
        .position(|row| row.key == key)
        .unwrap();
    let row = &settings::ROWS[s.selected];
    let mut configs = vec![];
    for _ in row.choices {
        configs.push((row.current(&s.draft), s.draft.clone()));
        s.update(Key::Char(' '), 40, 100);
    }
    configs.sort_by_key(|c| c.0);
    configs.into_iter().map(|c| c.1).collect()
}
fn modes(t: &mut Checks) {
    use PageMode::*;
    let auto = || opened(Auto, false);
    let mut e = auto();
    t.eq(4891, pages(&e).source.count(), 5);
    t.ok(4892, !on(&e));
    t.ok(4893, pages(&e).auto);
    t.ok(4894, on(&page()));
    t.ok(4895, on(&opened(Page, false)));
    t.ok(4896, !on(&opened(Reflow, true)));
    caps(&mut e);
    t.ok(4897, on(&e));
    t.ok(4898, !pages(&e).auto);
    e.update(ALT);
    caps(&mut e);
    t.ok(4899, !on(&e));
    let mut manual = auto();
    manual.update(ALT);
    let page_on = on(&manual);
    manual.update(ALT);
    t.eq(4900, (page_on, on(&manual)), (true, false));
    caps(&mut manual);
    t.ok(4901, !on(&manual));
    let mut wait = auto();
    wait.update(Key::Reply("[?1;2c".into()));
    t.ok(4902, !on(&wait));
    let mut inactive = auto();
    load(&mut inactive, "/tmp/a.txt", "x");
    caps(&mut inactive);
    t.ok(4903, inactive.docs[0].pages().is_some());
    let (cfg, w) = parse_cfg("pdf-view", "reflow");
    t.ok(4904, cfg.pdf_view == Reflow && w.is_empty());
    let c = parse_cfg("pdf-view", "page").0;
    t.eq(4905, c.pdf_view, Page);
    t.eq(4906, parse_cfg("pdf-view", "both").1.len(), 1);
    t.eq(4907, Config::default().pdf_view, Auto);
    t.eq(4908, reread(&c).pdf_view, Page);
    t.ok(
        4909,
        include_str!("../../src/help.txt").contains("pdf-view"),
    );
    t.eq(
        4910,
        options("pdf-view")
            .iter()
            .map(|c| c.pdf_view)
            .collect::<Vec<_>>(),
        [Auto, Page, Reflow],
    );
    let mut e = page();
    load(&mut e, "/tmp/a.txt", "x");
    let v = e.docs[0].vector.as_ref().unwrap();
    t.ok(
        4912,
        v.scene.is_none() && v.pages.as_ref().unwrap().cache.is_empty(),
    );
    e.switch(0);
    t.ok(4911, on(&e));
    t.ok(4913, parse_request(&e).is_some());
}

fn rendered(e: &Editor, page: usize) -> Scene {
    pages(e)
        .source
        .render(page - 1, &|_, _, _| None, &|| false)
        .unwrap()
}
fn product(s: Scene) -> Product {
    let bytes = s.retained_bytes();
    Product::Scene(s, bytes)
}
fn drive(e: &mut Editor) {
    if let Some(r) = parse_request(e) {
        let scene = rendered(e, current(e));
        Driver::default().accept(e, r, Ok(product(scene)));
    }
}
fn driven() -> Editor {
    let mut e = page();
    drive(&mut e);
    e
}
fn navigation(t: &mut Checks) {
    use Nav::*;
    let run = |ks: &[Key]| {
        let mut e = driven();
        keys(&mut e, ks.iter().cloned());
        current(&e)
    };
    t.eq(4914, run(&[]), 1);
    t.eq(4915, run(&[nav(PageDown)]), 2);
    t.eq(4916, run(&[nav(PageUp)]), 1);
    t.eq(4917, run(&[nav(End)]), 5);
    t.eq(4918, run(&[nav(End), nav(PageDown)]), 5);
    t.eq(4919, run(&[nav(End), nav(Home)]), 1);
    t.eq(
        4920,
        (
            run(&[Key::Char(' ')]),
            run(&[Key::Char(']')]),
            run(&[Key::Char(']'), Key::Char('[')]),
        ),
        (2, 2, 1),
    );
    assert_eq!(run(&[Key::Char('n')]), 2);
    assert_eq!(run(&[Key::Char('n'), Key::Char('p')]), 1);
    t.eq(4921, [Right, Down].map(|k| run(&[nav(k)])), [2, 2]);
    for (id, goal, want) in [(4922, 4, 4), (4923, 99, 5)] {
        let mut e = driven();
        goto(&mut e, goal);
        t.eq(id, current(&e), want);
    }
    let mut r = open_n(20, Default::default(), false);
    r.doc_mut().set_part(2);
    let from = reading(&r);
    r.update(ALT);
    t.ok(4924, current(&r) == from && current(&r) > 1);
    r.update(nav(PageDown));
    let to = current(&r);
    r.update(ALT);
    t.eq(4925, reading(&r), to);
    let mut scroll = driven();
    scroll.update(nav(PageDown));
    let l = scroll.layout();
    let h = l.view.height;
    // Rust's whole-page scrollbar counts pages. Each page represents a
    // viewport of h rows in the reference.
    t.eq(
        4926,
        scroll
            .vertical_bar(l)
            .map(|b| (b.rect.h, b.total * h, b.shown * h)),
        Some((h, 5 * h, h)),
    );
    let mut click = driven();
    click.update(pointer(
        l.cols - 1,
        l.top + h * 3 / 5 + 1,
        Button::Left,
        true,
        false,
        false,
    ));
    t.eq(4927, current(&click), 4);
}
pub(crate) fn run(t: &mut Checks) {
    modes(t);
    navigation(t);
    neighbors::run(t);
    word::run(t);
    strip::run(t);
    identity(t);
    actions(t);
    zoom(t);
}

// Publish one job at a time. This lets tests stop after the current
// page is painted but before the next prefetch has been accepted.
fn complete(d: &mut Driver, e: &mut Editor) -> Request {
    let req = request(e).expect("no matching vector request");
    let (wake, done) = mpsc::channel();
    d.notify_on_finish(Arc::new(move || {
        let _ = wake.send(());
    }));
    d.start(req, e, false);
    done.recv_timeout(Duration::from_secs(15)).unwrap();
    let result = d.jobs.receive().expect("vector job did not publish");
    d.active = None;
    d.accept(e, req, result);
    req
}
fn painted(d: &mut Driver, e: &mut Editor) {
    for _ in 0..3 {
        if request(e).is_none_or(|r| r.ahead.is_some() || r.strip.is_some()) {
            break;
        }
        complete(d, e);
    }
}
fn cached(scene: Arc<Scene>, bytes: usize) -> Cached {
    Cached {
        scene,
        bytes,
        cells: None,
        pixels: None,
    }
}
fn pool(e: &Editor) -> Vec<usize> {
    pages(e).cache.keys().map(|i| i + 1).collect()
}
fn ahead(e: &Editor) -> Option<usize> {
    request(e)?.ahead.map(|i| i + 1)
}

fn identity(t: &mut Checks) {
    let mut p = page();
    let r = parse_request(&p).unwrap();
    t.ok(
        4928,
        current(&p) == 1
            && r.doc == p.doc().id
            && p.doc().path.as_deref() == Some(std::path::Path::new("/tmp/doc.pdf")),
    );
    t.eq(4938, ahead(&p), None);
    let page1 = rendered(&p, 1);
    late(
        &mut p,
        Request {
            epoch: r.epoch + 99,
            ..r
        },
        Ok(product(page1.clone())),
    );
    t.ok(4933, view(&p).scene.is_none());
    late(
        &mut p,
        Request {
            doc: r.doc + 1,
            ..r
        },
        Ok(product(page1.clone())),
    );
    t.ok(4934, view(&p).scene.is_none());

    let mut d = Driver {
        serial: 6,
        ..Default::default()
    };
    d.accept(&mut p, r, Ok(product(page1.clone())));
    t.eq(4930, scene(&p).view_box(), Rect::new(0., 0., 612., 792.));
    t.ok(4931, parse_request(&p).is_none());
    t.ok(4932,matches!(page1.nodes.first().map(|n|&n.op),Some(Kind::Fill(path,Brush::Solid(color),_)) if *color==[255;4]&&path.bounds()==Some(Rect::new(0.,0.,612.,792.))));
    painted(&mut d, &mut p);
    t.ok(
        4929,
        Arc::ptr_eq(&page1.nodes, &scene(&p).nodes)
            && view(&p).cells.as_ref().is_some_and(|s| s.serial == 7),
    );

    let far = rendered(&p, 4);
    let cost = far.retained_bytes();
    late(
        &mut p,
        Request {
            ahead: Some(3),
            ..r
        },
        Ok(Product::Ahead(Box::new(cached(Arc::new(far), cost)))),
    );
    t.ok(4935, pool(&p).is_empty());
    let mut reopened = driven();
    let prior = (reopened.doc().id, view(&reopened).epoch);
    reopened.update(Key::Ctrl('w'));
    install(
        &mut reopened,
        pdf::read(&pdf_bytes(5)).unwrap(),
        "/tmp/doc.pdf",
    );
    t.ok(
        4936,
        parse_request(&reopened).is_none_or(|r| (r.doc, r.epoch) != prior),
    );
    t.eq(4937, ahead(&p), Some(2));
    complete(&mut d, &mut p);
    t.eq(4939, pool(&p), [2]);
    t.eq(4940, ahead(&p), None);
    let neighbor = pages(&p).cache[&1].scene.clone();
    p.update(nav(Nav::PageDown));
    t.ok(
        4941,
        parse_request(&p).is_none() && Arc::ptr_eq(&neighbor, scene(&p)),
    );
    t.eq(4942, pool(&p), [1]);
    t.eq(4943, ahead(&p), Some(3));
    let mut trim = driven();
    let shared = scene(&trim).clone();
    let book = pages_mut(&mut trim);
    book.index = 2;
    for i in [0, 1, 3, 4] {
        book.cache
            .insert(i, cached(shared.clone(), shared.retained_bytes()));
    }
    book.trim();
    t.eq(4944, pool(&trim), [2, 4]);
    goto(&mut p, 5);
    t.ok(4945, current(&p) == 5 && pool(&p).iter().all(|k| *k >= 4));
}
fn toggle_item(e: &Editor) -> Option<String> {
    e.menu_items(3)
        .into_iter()
        .find(|item| item.action == Action::Key(ALT))
        .map(|item| item.label)
}
fn actions(t: &mut Checks) {
    let mut p = driven();
    t.ok(
        4946,
        !p.update(Key::Ctrl('c'))
            .iter()
            .any(|x| matches!(x, Effect::Copy)),
    );
    t.ok(4947, p.status.contains("reflow"));
    let mut f = driven();
    keys(&mut f, [nav(Nav::PageDown), Key::Ctrl('f')]);
    t.ok(
        4948,
        !on(&f)
            && f.dialog
                .as_ref()
                .is_some_and(|d| d.kind == DialogKind::Find),
    );
    t.eq(4949, reading(&f), 2);
    let before = p.doc().buffer.clone();
    p.update(Key::Char('x'));
    t.ok(4950, on(&p) && current(&p) == 1 && p.doc().buffer == before);
    t.ok(4951, toggle_item(&p).is_some());
    t.ok(4952, toggle_item(&p).is_some_and(|s| s.contains("Reflow")));
    t.ok(
        4953,
        toggle_item(&Editor::new(40, 100, Config::default())).is_none(),
    );
    t.ok(4954, p.status_right().starts_with("Page 1/5 · 100%"));
    t.eq(4955, screen(&p).cursor, None);
}
fn zoom(t: &mut Checks) {
    let mut p = driven();
    let up = middle(&p, Button::WheelUp, true);
    let down = middle(&p, Button::WheelDown, false);
    let mut fit = driven();
    fit.update(down.clone());
    t.eq(4957, current(&fit), 2);
    let original = crop(&p);
    p.update(up.clone());
    t.ok(4956, current(&p) == 1 && crop(&p).h < original.h);
    t.ok(4959, !p.status_right().contains("100%"));
    p.update(down);
    t.eq(4958, current(&p), 1);
    let mut moved = driven();
    keys(&mut moved, [Key::Char('+'), Key::Char('+')]);
    let at = crop(&moved);
    moved.update(nav(Nav::Down));
    t.ok(
        4960,
        at != original && at != crop(&moved) && current(&moved) == 1,
    );
    let mut pan = driven();
    pan.update(Key::Char('+'));
    keys(&mut pan, std::iter::repeat_n(nav(Nav::Right), 40));
    // Check the clamped origin directly, before the scale and its
    // inverse can add a rounding error to a full-width page.
    let grid = pan.vector_grid();
    let (origin, size) = view(&pan).geometry(grid).unwrap().viewport();
    let bounded = |offset: f32, content: f32, screen: usize| {
        let span = content - screen as f32;
        if span <= 0. {
            offset == span * 0.5
        } else {
            (0.0..=span).contains(&offset)
        }
    };
    t.ok(
        4961,
        bounded(origin.x, size.x, grid.cw * grid.w) && bounded(origin.y, size.y, grid.ch * grid.h),
    );
    for (id, key) in [
        (4962, Key::Char('0')),
        (4963, Key::Esc),
        (4964, nav(Nav::PageDown)),
    ] {
        let mut e = driven();
        keys(&mut e, [up.clone(), key]);
        t.eq(id, view(&e).zoom, Zoom::Fit);
    }
    let first = driven();
    t.ok(4965, ink(&first) > 50);
}
