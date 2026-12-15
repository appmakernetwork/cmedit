//! DocxViewSpec. Publish the same two-section page starts as the Haskell
//! reducer tests. The reflow is read from a real in-memory Word package.
use super::*;
use crate::{
    app::pagination::original_docx_worker::{deliver, wanted},
    formats::{
        docx::{Book, original_docx_fixture as fixture},
        office,
        zip::original_archive::package,
    },
    vector::pages::Goal,
};
use PageMode::{Auto, Page, Reflow};
use fixture::{checkpoints, model_sections, prefix};
use std::io::Cursor;

fn reader(content: &str) -> Reader {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{content}</w:body></w:document>"#
    );
    office::open(Cursor::new(package(&[("word/document.xml", &xml)]))).unwrap()
}
fn paragraphs() -> Reader {
    let mut text = String::new();
    for k in 0..40 {
        text.push_str(&format!(
            "<w:p><w:r><w:t>Paragraph {k} {}</w:t></w:r></w:p><w:p/>",
            "word ".repeat(30)
        ));
    }
    reader(&text)
}
fn start(mode: PageMode, gfx: bool, r: Reader) -> Editor {
    let mut e = Editor::new(
        40,
        100,
        Config {
            docx_view: mode,
            ..Default::default()
        },
    );
    if gfx {
        kitty(&mut e, "kitty")
    }
    install(&mut e, r, "/tmp/doc.docx");
    e
}
fn open(mode: PageMode, gfx: bool) -> Editor {
    start(mode, gfx, paragraphs())
}
fn publish(e: &mut Editor, b: Book) {
    e.doc_mut().layout_update(b)
}
fn ready(n: usize, done: bool) -> Editor {
    let mut e = open(Page, false);
    publish(&mut e, prefix(n, done));
    e
}
fn book(e: &Editor) -> &Book {
    pages(e).source.docx().unwrap()
}
fn count(e: &Editor) -> usize {
    fixture::len(book(e))
}
fn config(t: &mut Checks) {
    let c = Config::default();
    t.eq(5006, c.docx_view, Auto);
    t.eq(5007, parse_cfg("docx-view", "page").0.docx_view, Page);
    t.eq(5008, parse_cfg("docx-view", "auto").0.docx_view, Auto);
    t.eq(5009, parse_cfg("docx-view", "maybe").1.len(), 1);
    t.eq(
        5010,
        reread(&Config {
            docx_view: Auto,
            ..Default::default()
        })
        .docx_view,
        Auto,
    );
    t.ok(
        5011,
        include_str!("../../src/help.txt").contains("docx-view"),
    );
    let row = |i: usize| options(settings::ROWS[i].key);
    t.eq(
        5012,
        row(18).iter().map(|c| c.docx_view).collect::<Vec<_>>(),
        [Auto, Page, Reflow],
    );
    t.eq(
        5013,
        settings::ROWS.iter().position(|r| r.key == "lint"),
        Some(28),
    );
    let values = |i, get: fn(&Config) -> bool| row(i).iter().map(get).collect::<Vec<_>>();
    t.eq(5014, values(20, |c| c.folder_view), [false, true]);
    t.eq(5015, values(21, |c| c.folder_font), [false, true]);
    t.eq(
        5016,
        (c.folder_follow, values(22, |c| c.folder_follow)),
        (false, vec![false, true]),
    );
    t.eq(
        5017,
        (c.folder_git, values(23, |c| c.folder_git)),
        (true, vec![false, true]),
    );
    t.eq(5018, values(28, |c| c.lint), [false, true]);
}
fn modes(t: &mut Checks) {
    let r = open(Reflow, true);
    t.ok(
        5019,
        r.doc()
            .reader
            .as_ref()
            .and_then(|r| r.pages.as_ref()?.docx())
            .is_some(),
    );
    t.ok(5020, view(&r).pages.is_some() && !on(&r));
    t.ok(5021, on(&open(Config::default().docx_view, true)));
    t.ok(5022, !on(&open(Config::default().docx_view, false)));
    t.ok(5023, r.doc().reader.is_some());
    t.eq(5024, wanted(&r), None);
    let p = open(Page, false);
    t.ok(
        5025,
        on(&p) && p.doc().pages().is_some_and(|p| p.source.docx().is_some()),
    );
    t.eq(5026, wanted(&p), Some((p.doc().id, p.doc().revision)));
    t.ok(5027, book(&p).pending());
    t.eq(5028, request(&p), None);
    let mut e = open(Auto, false);
    t.ok(5029, !on(&e) && pages(&e).auto);
    caps(&mut e);
    t.ok(5030, on(&e));
    t.ok(5031, on(&open(Auto, true)));
}
fn paging(t: &mut Checks) {
    let mut e = ready(0, false);
    t.ok(5032, model_sections(book(&e)).is_some());
    t.eq(5033, model_sections(book(&e)), Some(2));
    publish(&mut e, prefix(1, false));
    t.ok(5034, parse_request(&e).is_some());
    t.eq(
        5035,
        parse_request(&e).map(|r| (r.doc, r.epoch, current(&e))),
        Some((e.doc().id, view(&e).epoch, 1)),
    );
    t.ok(5036, e.status_right().contains("Page 1/1…"));
    t.ok(5037, e.status_right().contains("DOCX"));
    publish(&mut e, prefix(3, false));
    t.eq(5038, count(&e), 3);
    t.eq(5039, pages(&e).source.count(), 3);
    publish(&mut e, prefix(2, false));
    t.eq(5040, count(&e), 3);
    let (id, revision) = wanted(&e).unwrap();
    for (test, key) in [(5041, (id, revision + 99)), (5042, (id + 1, revision))] {
        deliver(&mut e, key, Ok(prefix(4, false)));
        t.eq(test, count(&e), 3);
    }
    let mut stuck = ready(3, false);
    publish(&mut stuck, checkpoints(&[1, 2, 3, 4, 4, 6], false, 0));
    t.eq(5043, count(&stuck), 4);
    t.ok(
        5044,
        !book(&stuck).pending()
            && book(&stuck)
                .warnings
                .iter()
                .any(|s| s.contains("no progress")),
    );
    publish(&mut e, prefix(7, true));
    t.eq(5045, (book(&e).pending(), count(&e)), (false, 7));
    t.eq(5046, wanted(&e), None);
    publish(&mut e, prefix(8, true));
    t.eq(5047, count(&e), 7);
    let src = &pages(&e).source;
    let letter = Some(Rect::new(0., 0., 612., 792.));
    t.ok(
        5048,
        src.size(0) == letter
            && src.size(6) == src.size(5)
            && src.size(5).is_some_and(|r| (r.w - 841.9).abs() < 0.1),
    );
    e.update(Key::Char('w'));
    t.ok(
        5049,
        pages(&e).width
            && pages(&e).source.size(0) == letter
            && pages(&e).source.size(6).is_some_and(|r| r.w > 800.),
    );
    let mut err = ready(3, false);
    let key = wanted(&err).unwrap();
    deliver(&mut err, key, Err("the file has changed on disk"));
    t.ok(
        5050,
        err.status.contains("changed on disk")
            && wanted(&err).is_none()
            && request(&err).is_none()
            && err.doc().reader.is_some(),
    );
    for totals in [true, false] {
        let batch = |n, done| {
            if totals {
                fixture::totals(prefix(n, done))
            } else {
                prefix(n, done)
            }
        };
        let mut p = open(Page, false);
        publish(&mut p, batch(1, false));
        drive(&mut p);
        let painted = view(&p).scene.is_some() && current(&p) == 1;
        publish(&mut p, batch(2, true));
        if totals {
            t.ok(
                5051,
                painted && parse_request(&p).is_some() && current(&p) == 1,
            );
        } else {
            t.ok(5052, painted && parse_request(&p).is_none());
        }
    }
}
pub(super) fn run(t: &mut Checks) {
    config(t);
    modes(t);
    paging(t);
    fixture::odttf(t);
    fixture::pictures(t);
    goals(t);
    toggle(t);
    repaginate(t);
    parking(t);
    menus(t);
    review(t);
}

fn page_goal(e: &Editor) -> Option<usize> {
    if let Some(Goal::Page(i)) = pages(e).goal {
        Some(i.saturating_add(1))
    } else {
        None
    }
}
fn goals(t: &mut Checks) {
    let mut e = ready(3, false);
    goto(&mut e, 6);
    t.eq(5053, current(&e), 3);
    t.eq(5054, page_goal(&e), Some(6));
    publish(&mut e, prefix(5, false));
    t.eq(5055, (page_goal(&e), current(&e)), (Some(6), 3));
    publish(&mut e, prefix(7, false));
    t.eq(5056, (current(&e), pages(&e).goal.is_none()), (6, true));
    let mut e = ready(3, false);
    e.update(nav(Nav::End));
    t.ok(5057, pages(&e).goal.is_some());
    publish(&mut e, prefix(5, true));
    t.eq(5058, (current(&e), pages(&e).goal.is_none()), (5, true));
    let mut e = ready(3, false);
    goto(&mut e, 6);
    e.update(nav(Nav::PageUp));
    t.ok(5059, pages(&e).goal.is_none());
    let mut e = ready(3, false);
    goto(&mut e, 2);
    t.eq(5060, (current(&e), pages(&e).goal.is_none()), (2, true));
    let mut e = ready(4, true);
    goto(&mut e, 99);
    t.eq(5061, current(&e), 4);
    let mut e = ready(3, false);
    e.update(nav(Nav::PageDown));
    t.eq(5062, current(&e), 2);
    goto(&mut e, 3);
    e.update(nav(Nav::PageDown));
    t.eq(5063, current(&e), 3);
    e.update(Key::Ctrl('g'));
    t.eq(
        5064,
        e.dialog.as_ref().map(|d| d.title.as_str()),
        Some("Go to Page"),
    );
}
fn paragraph(e: &Editor, k: usize) -> usize {
    e.doc().display_pos(crate::buffer::Pos::start(k)).line
}
fn move_reader(e: &mut Editor, k: usize) {
    e.doc_mut().top.line = paragraph(e, k);
    e.update(ALT);
}
fn toggle(t: &mut Checks) {
    let mut e = ready(6, true);
    goto(&mut e, 4);
    e.update(ALT);
    t.ok(5065, !on(&e) && e.doc().reader.is_some());
    t.eq(
        5066,
        (e.doc().top.line, e.doc().top.line > 0),
        (paragraph(&e, 12), true),
    );
    e.update(ALT);
    t.eq(5067, (on(&e), current(&e)), (true, 4));
    e.update(ALT);
    move_reader(&mut e, 20);
    t.eq(5068, current(&e), 6);
    e.update(ALT);
    move_reader(&mut e, 9);
    t.eq(5069, current(&e), 3);
    let mut q = ready(2, false);
    q.update(ALT);
    move_reader(&mut q, 30);
    t.ok(5070, matches!(pages(&q).goal, Some(Goal::Line(60))));
    publish(&mut q, prefix(9, false));
    t.eq(5071, (current(&q), pages(&q).goal.is_none()), (8, true));
    t.eq(5072, book(&e).page_for(24) + 1, 4);
    t.eq(5073, book(&e).page_for(25) + 1, 4);
    t.eq(5074, checkpoints(&[1, 1, 3], true, 0).page_for(0) + 1, 1);
    goto(&mut e, 4);
    e.update(Key::Ctrl('f'));
    t.ok(5075, !on(&e));
    let mut r = open(Reflow, false);
    r.update(ALT);
    t.ok(5076, on(&r));
}
// Build two snapshots of the same document, before and after a resolver
// can satisfy the run's font request. Rust resolves these in the layout
// worker rather than delivering a separate fonts-ready event.
fn font_prefix(supply: bool) -> Book {
    let xml = r#"<w:document><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="Test"/></w:rPr><w:t>Text</w:t><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:body></w:document>"#;
    let data = package(&[("word/document.xml", xml)]);
    let r = office::open(Cursor::new(&data)).unwrap();
    let face = Arc::new(
        vector::font::Face::parse(
            include_bytes!("../data/font/square.ttf").as_slice().into(),
            0,
        )
        .unwrap(),
    );
    let mut initial = None;
    let _ = r.pages.unwrap().docx().unwrap().paginate(
        Cursor::new(&data),
        &|_, _, _| supply.then(|| face.clone()),
        &|| false,
        |p| {
            initial = Some(p);
            false
        },
    );
    let first = initial.unwrap();
    assert!(first.ready() && first.pending());
    first
}
fn repaginate(t: &mut Checks) {
    let mut e = ready(4, false);
    goto(&mut e, 3);
    let stale = |e: &mut Editor| {
        let r = parse_request(e).unwrap();
        Driver::default().accept(e, r, Err("Stale layout checkpoint"));
    };
    let before = view(&e).epoch;
    stale(&mut e);
    t.ok(5077, view(&e).epoch != before);
    t.eq(
        5078,
        (count(&e), model_sections(book(&e)).is_some()),
        (0, true),
    );
    t.eq(5079, page_goal(&e), Some(3));
    publish(&mut e, prefix(1, false));
    t.eq(5080, count(&e), 0);
    publish(&mut e, prefix(4, false));
    if !on(&e) {
        e.update(ALT);
    }
    // A page turn clears a failed page request and permits a second job.
    goto(&mut e, 2);
    let before = view(&e).epoch;
    stale(&mut e);
    t.eq(5081, view(&e).epoch, before);
    t.ok(5082, !book(&e).warnings.is_empty());
    for (test, has_face) in [(5083, false), (5084, true)] {
        let mut p = open(Page, false);
        publish(&mut p, font_prefix(has_face));
        let epoch = view(&p).epoch;
        publish(&mut p, font_prefix(true));
        t.eq(test, view(&p).epoch != epoch, !has_face);
    }
}

fn parked_docs(e: &Editor) -> impl Iterator<Item = &Document> {
    e.docs
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != e.active)
        .map(|(_, d)| d)
}
fn stored(d: &Document) -> Option<&Book> {
    d.reader.as_ref()?.pages.as_ref()?.docx()
}
fn kept(e: &Editor) -> usize {
    parked_docs(e)
        .filter_map(stored)
        .filter(|b| model_sections(b).is_some())
        .count()
}
fn stack(bytes: usize) -> Editor {
    let mut e = open(Page, false);
    publish(&mut e, checkpoints(&[1, 2, 3], false, bytes));
    let mut driver = Driver::default();
    for i in 1..=5 {
        drive(&mut e);
        // Include a neighbour so the driver's inactive cache path has
        // something to evict, even for these otherwise empty pages.
        let s = Arc::new(rendered(&e, 2));
        pages_mut(&mut e).cache.insert(1, cached(s, 1));
        driver.last_doc = Some(e.active);
        install(&mut e, paragraphs(), &format!("/tmp/d{i}.docx"));
        driver.vector_tick(&mut e, false);
        let b = checkpoints(&[1, 2], false, bytes);
        assert_eq!(b.retained(), bytes);
        publish(&mut e, b);
    }
    e
}
fn parking(t: &mut Checks) {
    let mut e = stack(1000);
    t.eq(
        5085,
        parked_docs(&e)
            .filter_map(stored)
            .filter(|b| b.ready())
            .count(),
        5,
    );
    t.ok(
        5086,
        parked_docs(&e).all(|d| {
            d.vector
                .as_ref()
                .is_none_or(|v| v.pages.as_ref().is_none_or(|p| p.cache.is_empty()))
        }),
    );
    e.switch(0);
    let n = kept(&e);
    t.ok(5087, n <= 3);
    t.ok(5088, model_sections(book(&e)).is_some());
    let live = e
        .docs
        .iter()
        .filter_map(stored)
        .filter_map(fixture::environment)
        .collect::<std::collections::HashSet<_>>();
    t.eq(5089, live.len(), n + 1);
    let oldest_held = parked_docs(&e)
        .filter(|d| d.path.as_deref() == Some(std::path::Path::new("/tmp/doc.docx")))
        .all(|d| stored(d).and_then(model_sections).is_some());
    for i in 1..=5 {
        e.switch(i);
    }
    t.ok(
        5090,
        model_sections(book(&e)).is_some() || wanted(&e).is_some(),
    );
    let mut heavy = stack(200 * 1024 * 1024);
    heavy.switch(0);
    t.ok(5091, kept(&heavy) <= 1);
    let mut renderer = crate::render::Renderer::default();
    let mut source = Editor::new(40, 100, Config::default());
    load(&mut source, "/tmp/source.rs", "fn main() {}");
    renderer.frame(&source);
    assert!(renderer.highlight.retains_buffer());
    let mut page = ready(3, false);
    renderer.frame(&page);
    let dropped = !renderer.highlight.retains_buffer();
    renderer.frame(&source);
    page.update(ALT);
    renderer.frame(&page);
    t.ok(5092, dropped && !renderer.highlight.retains_buffer());
    renderer.frame(&source);
    let mut page = ready(3, false);
    page.update(Key::Ctrl('w'));
    renderer.frame(&page);
    t.ok(5093, !renderer.highlight.retains_buffer());
    t.ok(5094, oldest_held || n < 3);
}
fn menus(t: &mut Checks) {
    let mut p = ready(3, true);
    let view = p.menu_items(3);
    let entries = |a: Action| {
        view.iter()
            .filter(|item| item.action == a)
            .map(|i| {
                let mut name = i.label.clone();
                if i.mnemonic.is_some() {
                    name.insert(i.mnemonic_at, '&');
                }
                (name, i.hint.as_str())
            })
            .collect::<Vec<_>>()
    };
    let labels = |k| {
        entries(Action::Key(k))
            .into_iter()
            .map(|x| x.0)
            .collect::<Vec<_>>()
    };
    t.eq(5095, labels(ALT), ["&Reflow View"]);
    t.eq(
        5096,
        entries(Action::Archive),
        vec![("&Archive Contents".to_owned(), "")],
    );
    t.ok(
        5097,
        labels(Key::Char('w')) == ["F&it Width"]
            && labels(Key::Char('s')) == ["Drag Selects Te&xt"],
    );
    let effects = p.update(ALT);
    t.ok(
        5098,
        !on(&p) && effects.is_empty() && !p.doc().reader.as_ref().unwrap().show_listing,
    );
    let mut p = ready(3, true);
    t.ok(
        5099,
        p.action(Action::Revert)
            .iter()
            .any(|effect| matches!(effect, Effect::Reload(_))),
    );
    t.ok(5100, p.update(Key::Ctrl('s')).is_empty());
}
fn failed(mode: PageMode, gfx: bool, msg: &'static str) -> Editor {
    let mut e = open(mode, gfx);
    let key = wanted(&e).unwrap();
    deliver(&mut e, key, Err(msg));
    e
}
fn reopened(e: &Editor, mode: PageMode) -> Editor {
    // The loader restores the saved reading position before installation.
    let mut d = Document::reader(paragraphs());
    d.path = e.doc().path.clone();
    d.set_place(e.doc().reading_position());
    let mut new = Editor::new(
        40,
        100,
        Config {
            docx_view: mode,
            ..Default::default()
        },
    );
    new.loaded(d);
    new
}
fn review(t: &mut Checks) {
    let rtl = |mode, gfx| start(mode, gfx, reader("<w:p><w:r><w:t>שלום</w:t></w:r></w:p>"));
    let mut r = rtl(Auto, true);
    t.ok(5121, !on(&r));
    t.ok(5122, !pages(&r).auto);
    t.ok(5123, r.status.contains("Hebrew"));
    caps(&mut r);
    t.ok(5124, !on(&r));
    t.ok(5125, on(&rtl(Page, false)));
    let mut r = rtl(Auto, true);
    r.update(ALT);
    t.ok(5126, on(&r) && r.status.contains("Hebrew"));
    let failed_auto = failed(
        Auto,
        true,
        "this document's body is not one the page view reads",
    );
    t.ok(5127, on(&open(Auto, true)) && !on(&failed_auto));
    t.ok(5128, failed_auto.status.contains("body"));
    let manual = failed(Page, false, "broken");
    t.ok(5129, on(&manual) && manual.status.contains("broken"));
    let mut empty = open(Auto, true);
    publish(&mut empty, prefix(0, false));
    t.ok(5130, !on(&empty));
    let mut p = ready(6, true);
    goto(&mut p, 4);
    let back = reopened(&p, Reflow);
    t.ok(
        5131,
        on(&back) && page_goal(&back) == Some(4) && !pages(&back).auto,
    );
    let mut r = open(Reflow, false);
    r.doc_mut().top.line = 3;
    let same = reopened(&r, Page);
    t.ok(5132, !on(&same));
    t.eq(5133, same.doc().top.line, 3);
    t.eq(5134, current(&p), 4);
    let hints = crate::original::editor::lines(&open(Reflow, false)).join("");
    t.ok(5135, hints.contains("Pages") && !hints.contains("Archive"));
    let mut image = start(Auto, false, reader("<w:p><w:r><w:drawing/></w:r></w:p>"));
    t.ok(
        5136,
        image.doc().reader.is_some() && stored(image.doc()).is_some(),
    );
    keys(&mut image, [nav(Nav::PageDown), ALT]);
    t.ok(5137, on(&image));
    let mut e = open(Page, false);
    let pending = e.status.contains("laying out");
    let key = wanted(&e).unwrap();
    deliver(&mut e, key, Ok(prefix(2, true)));
    t.ok(5138, pending && !e.status.contains("laying out"));
    p.update(ALT);
    t.ok(
        5139,
        p.doc().cursor.line == p.doc().top.line && p.doc().top.line > 0,
    );
    let capped = ready(5000, true);
    t.ok(
        5140,
        book(&capped)
            .warnings
            .iter()
            .any(|s| s.contains("pages are laid out")),
    );
}
