//! QuickLookSpec. Feed the same folder and drive the actual request,
//! page and selection state. No real document is opened by a key here.
use super::{
    Checks,
    editor::{keys, load, screen},
    image_view::blank,
    panel::{NONE, SHIFT, press},
};
use crate::{
    editor::{Editor, Effect, test_hints},
    folder::{
        Action, Entry, Order, Visit,
        details::size,
        original_dir_sort::{ROOT, act, entry, folder, get, name, right, view},
        preview::{self, Preview, Request, body, center},
    },
    input::{
        Button,
        Key::{self, *},
        Nav as N,
    },
    menu,
    render::original_frames::tiles,
};
use std::{path::Path, sync::Arc};
const SPACE: Key = Char(' ');
const MAIN: &str = "main.hs";
const PDF: &str = "paper.pdf";
fn files() -> Vec<Entry> {
    [
        ("src", 0),
        ("README.md", 120),
        (MAIN, 4000),
        ("photo.JPG", 900000),
        (PDF, 50000),
    ]
    .map(|(s, b)| entry(s, b == 0, b))
    .into()
}
fn on(s: &str) -> Editor {
    let mut e = view(files());
    get(&mut e).reveal(&Path::new(ROOT).join(s));
    e
}
fn opened(s: &str) -> Editor {
    let mut e = on(s);
    e.update(SPACE);
    e
}
fn looking(e: &Editor) -> bool {
    Request::current(e).is_some()
}
fn current(e: &Editor) -> &str {
    Request::current(e).map_or("", |w| folder(e).entries[w.index].name.as_str())
}
fn answer(e: &mut Editor, v: Preview) -> bool {
    Request::current(e).unwrap().publish(e, Arc::new(v))
}
fn pages() -> Preview {
    Preview {
        pages: 3,
        ..Preview::picture(blank(100, 100, "PDF"), String::new())
    }
}
fn nav(n: N) -> Key {
    Nav(n, NONE)
}
fn model(t: &mut Checks) {
    let mut e = opened(PDF);
    let w = Request::current(&e).unwrap();
    t.ok(
        8794,
        answer(&mut e, pages())
            && preview::shown(&e).is_some()
            && folder(&e).look.as_ref().unwrap().pages == 3,
    );
    let mut stale = opened(PDF);
    let mut wrong = Request::current(&stale).unwrap();
    wrong.session += 1;
    let refused = !wrong.publish(&mut stale, Default::default());
    let old = Request::current(&stale).unwrap();
    stale.update(Esc);
    t.ok(
        8795,
        refused && !old.publish(&mut stale, Default::default()),
    );
    let page = |e: &Editor| Request::current(e).unwrap().page;
    let mut empty = opened(PDF);
    get(&mut empty).turn_preview(1);
    let mut advance = |n| {
        get(&mut e).turn_preview(n);
        page(&e)
    };
    t.eq(
        8796,
        [advance(-1), advance(1), advance(5), page(&empty)],
        [0, 1, 2, 0],
    );
    e.update(nav(N::Right));
    t.ok(
        8798,
        current(&e) == "photo.JPG"
            && page(&e) == 0
            && w.session == Request::current(&e).unwrap().session
            && folder(&e).look.as_ref().unwrap().pages == 0,
    );
    let mut e = opened(PDF);
    let old = Request::current(&e).unwrap();
    let i = folder(&e).selected;
    get(&mut e).entries[i].icon = crate::icons::Icon::Folder;
    let same = Request::current(&e) == Some(old);
    keys(&mut e, [SPACE, SPACE]);
    t.ok(8799, same && Request::current(&e) != Some(old));
    let mut l = e.layout();
    l.top = 1;
    l.left = 0;
    l.view.width = 100;
    l.view.height = 30;
    let b = body(l);
    t.eq(8800, (b.x, b.y, b.w, b.h), (1, 4, 98, 26));
    let r = center(b, (10, 20), &blank(400, 260, "PNG"));
    t.eq(
        8802,
        (r.x, r.y, r.w, r.h),
        (b.x + (b.w - 40) / 2, b.y + (b.h - 13) / 2, 40, 13),
    );
    let mut huge = blank(1, 1, "PNG");
    huge.width = 99999;
    huge.height = 99999;
    t.eq(8803, center(b, (10, 20), &huge), b);
    l.view.width = 1;
    l.view.height = 1;
    t.eq(8804, (body(l).w, body(l).h), (0, 0));
}
fn samples(t: &mut Checks) {
    use preview::{lines, table, wrap};
    t.ok(8813, lines(b"ab\0cd").is_none());
    let decoded = lines(b"\xef\xbb\xbfone\r\n\ttwo\x1b\nthree").unwrap_or_default();
    t.ok(
        8814,
        decoded.starts_with(&["one".to_owned(), "\ttwo�".to_owned()])
            && wrap(&decoded, (80, 2)).len() == 2,
    );
    t.ok(
        8815,
        lines(b"a\xffz").unwrap_or_default() == ["a�z"]
            && lines(&[b'x'; 5000]).unwrap_or_default() == ["x".repeat(1000)],
    );
    t.eq(
        8816,
        wrap(
            &["one two three four".into(), "".into(), "x".repeat(25)],
            (10, 20),
        ),
        [
            "one two",
            "three four",
            "",
            "xxxxxxxxxx",
            "xxxxxxxxxx",
            "xxxxx",
        ],
    );
    t.ok(
        8817,
        wrap(&["中文字符串".into()], (6, 10))
            .iter()
            .all(|s| s.chars().count() <= 3),
    );
    t.eq(8818, wrap(&vec!["a b c d e f".into(); 10], (5, 3)).len(), 3);
    t.eq(
        8819,
        [12, 1536, 5 << 20, 3 << 30].map(size),
        ["12 B", "1.5 KB", "5.0 MB", "3.0 GB"],
    );
    t.ok(
        8820,
        table(&["a,bbb".into(), "cc,d".into()], (30, 4)) == ["a   bbb", "cc  d"]
            && table(&["abcdef,x".into()], (4, 4)) == ["abcd"],
    );
    t.ok(
        8821,
        wrap(&["abcdefghij".into()], (4, 8)) == ["abcd", "efgh", "ij"]
            && wrap(&["".into()], (4, 8)) == [""],
    );
}
fn after(k: Key) -> Editor {
    let mut e = opened(MAIN);
    e.update(k);
    e
}
fn hub(t: &mut Checks) {
    let mut e = opened(MAIN);
    let b = body(e.layout());
    t.eq(8824, current(&e), MAIN);
    let w = Request::current(&e).unwrap();
    t.ok(
        8825,
        w.cells == (b.w, b.h)
            && w.pixels == (b.w * 10, b.h * 20)
            && w.page == 0
            && folder(&e).active().unwrap().icon == crate::icons::Icon::Haskell,
    );
    e.update(SPACE);
    t.ok(8826, !looking(&e) && name(folder(&e)) == MAIN);
    t.ok(8827, !looking(&after(Esc)));
    let follows = |e: &Editor| looking(e) && current(e) == name(folder(e)) && current(e) != MAIN;
    t.ok(8828, follows(&after(nav(N::Right))));
    let mut m = press(20, 20, 1);
    m.button = Button::WheelDown;
    t.ok(8829, follows(&after(Mouse(m))));
    e.update(SPACE);
    t.ok(8830, Request::current(&e).unwrap().session > w.session);
    let mut e = after(Function(10, NONE));
    t.ok(8831, e.menu.is_some() && current(&e) == MAIN);
    e.update(Esc);
    t.ok(8832, e.menu.is_none() && looking(&e));
    let e = after(Alt('f'));
    t.ok(8833, e.menu.is_some() && looking(&e));
    t.ok(8834, !looking(&after(Function(10, SHIFT))));
    let mut e = opened(MAIN);
    load(&mut e, "/w/other.txt", "x");
    t.ok(
        8835,
        !looking(&e)
            && e.docs
                .iter()
                .all(|d| d.folder.as_ref().is_none_or(|f| f.look.is_none())),
    );
    e.switch(0);
    t.ok(8836, e.doc().folder.is_some() && !looking(&e));
    let mut e = after(Ctrl('n'));
    let closed = !looking(&e);
    e.switch(0);
    e.update(SPACE);
    e.switch(1);
    e.switch(0);
    t.ok(8837, closed && !looking(&e));
    t.ok(8838, marks(on(MAIN), N::Right));
    let mut e = opened(MAIN);
    t.ok(
        8839,
        e.update(Enter) == [Effect::Open("/w/proj/main.hs".into())] && !looking(&e),
    );
    t.ok(8840, !looking(&after(Mouse(press(5, b.y - 2, 1)))));
    t.ok(
        8841,
        !looking(&after(Mouse(press(b.x + b.w - 2, b.y - 1, 1)))),
    );
    let clicked = |n| Mouse(press(b.x + 2, b.y + 2, n));
    let e = after(clicked(1));
    t.ok(8842, current(&e) == MAIN && name(folder(&e)) == MAIN);
    let mut e = opened(MAIN);
    t.ok(
        8843,
        e.update(clicked(2)) == [Effect::Open("/w/proj/main.hs".into())] && !looking(&e),
    );
    t.ok(8844, !looking(&after(Function(5, NONE))));
    let mut e = opened(PDF);
    answer(&mut e, pages());
    let shown = preview::shown(&e).is_some();
    let page_hint = has(&e, nav(N::PageDown));
    e.update(nav(N::PageDown));
    let second = Request::current(&e).unwrap().page == 1;
    keys(&mut e, [nav(N::PageDown), nav(N::PageDown)]);
    t.ok(8845, second && Request::current(&e).unwrap().page == 2);
    let mut e = opened(PDF);
    let mut w = Request::current(&e).unwrap();
    w.session = 99;
    t.ok(
        8846,
        shown && !w.publish(&mut e, Arc::new(pages())) && preview::shown(&e).is_none(),
    );
    let mut e = on(MAIN);
    let r = e.grid().unwrap().rect(0, folder(&e).selected).unwrap();
    right(&mut e, r.x + 2, r.y + 1);
    let idx = e.menu.as_ref().and_then(|m| {
        m.items.iter().position(|it| {
            it.label == "Quick Look" && it.action == menu::Action::Folder(Action::Look)
        })
    });
    t.ok(8847, idx.is_some());
    if let Some(i) = idx {
        e.menu.as_mut().unwrap().selected = i;
        e.update(Enter);
    }
    t.eq(8848, current(&e), MAIN);
    let e = opened(MAIN);
    t.ok(
        8849,
        test_hints(&e)
            .iter()
            .any(|(_, l, k)| l == "Close" && *k == Some(SPACE))
            && has(&e, Enter)
            && !has(&e, nav(N::PageDown)),
    );
    t.ok(8850, has(&on(MAIN), SPACE));
    t.ok(8851, page_hint);
    let mut e = on(MAIN);
    keys(&mut e, [nav(N::Home), SPACE]);
    t.ok(
        8852,
        current(&e) == ".." && folder(&e).active().unwrap().dir(),
    );
    t.ok(8853, !looking(&after(Ctrl('l'))));
}
fn has(e: &Editor, key: Key) -> bool {
    test_hints(e)
        .iter()
        .any(|(_, _, k)| k.as_ref() == Some(&key))
}
fn marks(mut e: Editor, n: N) -> bool {
    e.update(Nav(n, SHIFT));
    let initial = folder(&e).marks.clone();
    e.update(SPACE);
    let active = looking(&e);
    e.update(Esc);
    let first = !looking(&e) && folder(&e).marks == initial;
    e.update(Esc);
    initial.len() == 2 && active && first && folder(&e).marks.is_empty()
}
fn chrome(t: &mut Checks) {
    let mut e = opened(MAIN);
    let b = body(e.layout());
    let s = screen(&e);
    let top = s.line_text(b.y - 1);
    t.ok(8854, top.contains(MAIN) && top.contains("[×]"));
    t.ok(
        8855,
        (b.y..b.y + 21).any(|y| s.line_text(y).contains("Loading")),
    );
    t.ok(8856, s.line_text(b.y + b.h).contains("Space Close"));
    answer(
        &mut e,
        Preview {
            lines: vec!["module Main where".into(), "中文 wide".into()],
            ..Default::default()
        },
    );
    let s = screen(&e);
    t.ok(
        8857,
        s.line_text(b.y).contains("module Main where")
            && s.cells[(b.y + 1) * s.cols + b.x].ch == '中'
            && s.cells[(b.y + 1) * s.cols + b.x + 1].ch == '\0',
    );
    answer(
        &mut e,
        Preview {
            lines: vec!["Cannot preview: broken".into()],
            ..Default::default()
        },
    );
    t.ok(8858, screen(&e).line_text(b.y).contains("Cannot preview"));
    answer(
        &mut e,
        Preview::picture(blank(300, 200, "PNG"), String::new()),
    );
    let r = center(
        b,
        (10, 20),
        preview::shown(&e).unwrap().image.as_ref().unwrap(),
    );
    let s = screen(&e);
    t.ok(
        8859,
        e.caps.pixels().is_some()
            && (r.y..r.y + r.h)
                .all(|y| s.line_text(y).chars().skip(r.x).take(r.w).all(|c| c == ' ')),
    );
    e.caps = Default::default();
    e.caps.receive("[6;20;10t");
    t.ok(8860, screen(&e).line_text(b.y).contains("picture"));
    t.ok(8861, tiles(&opened(MAIN)).is_empty());
}
fn details(t: &mut Checks) {
    let det = || {
        let mut e = on(MAIN);
        e.update(Ctrl('2'));
        e
    };
    let preview = || {
        let mut e = det();
        e.update(SPACE);
        e
    };
    let mut e = preview();
    t.ok(8912, folder(&e).details && current(&e) == MAIN);
    let before = folder(&e).selected;
    e.update(nav(N::Down));
    let step = current(&e) == PDF && folder(&e).selected == before + 1;
    e.update(nav(N::Up));
    t.ok(8913, step && current(&e) == MAIN);
    let g = e.grid().unwrap();
    t.ok(8914, body(e.layout()).y <= g.y && tiles(&e).is_empty());
    e.update(Esc);
    t.ok(
        8915,
        !looking(&e) && folder(&e).details && !tiles(&e).is_empty(),
    );
    let mut e = preview();
    let order = folder(&e).order;
    e.update(Mouse(press(g.x + 30, g.y - 1, 1)));
    t.eq(8916, folder(&e).order, order);
    t.ok(8917, marks(det(), N::Down));
    let mut e = preview();
    e.update(Ctrl('1'));
    t.ok(8918, !looking(&e) && !folder(&e).details);
    let e = after(Ctrl('2'));
    t.ok(8919, !looking(&e) && folder(&e).details);
    let e = after(Alt('s'));
    t.ok(
        8920,
        !looking(&e) && folder(&e).order != order && name(folder(&e)) == MAIN,
    );
    let e = after(Alt('S'));
    t.ok(
        8921,
        !looking(&e)
            && folder(&e).reverse != folder(&opened(MAIN)).reverse
            && name(folder(&e)) == MAIN,
    );
    let mut e = opened(MAIN);
    let w = Request::current(&e).unwrap();
    act(&mut e, Action::Sort(Order::Size));
    t.ok(
        8922,
        current(&e) == MAIN
            && Request::current(&e).is_some_and(|r| r.session == w.session && r.index != w.index),
    );
    let mut e = opened(MAIN);
    act(&mut e, Action::Details);
    t.ok(8923, folder(&e).details && current(&e) == MAIN);
    let mut e = opened(MAIN);
    let before = folder(&e).selected;
    let mut v = files();
    v.push(entry("aaa.txt", false, 1));
    e.folder_ready(ROOT.into(), v, Visit::Refresh);
    t.ok(8924, current(&e) == MAIN && folder(&e).selected != before);
    let mut e = opened(MAIN);
    let mut v = files();
    v.retain(|f| f.name != MAIN);
    e.folder_ready(ROOT.into(), v, Visit::Refresh);
    t.ok(
        8925,
        looking(&e) && current(&e) == name(folder(&e)) && current(&e) != MAIN,
    );
    let arrows = |e: &Editor, a: &str, b: &str| {
        test_hints(e).iter().any(|(k, l, _)| k == a && l == "Prev")
            && test_hints(e).iter().any(|(k, l, _)| k == b && l == "Next")
    };
    t.ok(
        8926,
        arrows(&preview(), "↑", "↓") && arrows(&opened(MAIN), "←", "→"),
    );
    let e = preview();
    let b = body(e.layout());
    t.ok(
        8928,
        screen(&e).line_text(b.y + b.h).contains("↑↓ Previous/Next"),
    );
}
pub(super) fn run(t: &mut Checks) {
    model(t);
    samples(t);
    hub(t);
    chrome(t);
    details(t);
    headers(t);
}

fn panel_size(e: &mut Editor, w: usize, h: usize) {
    let before = body(e.layout());
    e.rows = e.rows - before.h + h;
    e.cols = e.cols - before.w + w;
}
fn title(e: &Editor) -> String {
    screen(e)
        .line_text(body(e.layout()).y - 1)
        .split("[×]")
        .next()
        .unwrap()
        .trim()
        .to_string()
}
fn footer(e: &Editor) -> String {
    let b = body(e.layout());
    screen(e).line_text(b.y + b.h).trim().to_string()
}
fn headers(t: &mut Checks) {
    let mut e = opened(PDF);
    panel_size(&mut e, 80, 30);
    assert_eq!(Request::current(&e).unwrap().pixels, (800, 600));
    answer(
        &mut e,
        Preview {
            pages: 3,
            ..Preview::picture(blank(400, 500, "PDF"), String::new())
        },
    );
    let shown = |e: &Editor| preview::shown(e).is_some();
    let fresh = shown(&e);
    let set = |e: &mut Editor, p| {
        get(e).look.as_mut().unwrap().page = p;
        shown(e)
    };
    let changed = set(&mut e, 1);
    set(&mut e, 0);
    panel_size(&mut e, 30, 30);
    let small = shown(&e);
    panel_size(&mut e, 100, 45);
    t.eq(
        8797,
        [fresh, changed, small, shown(&e)],
        [true, false, false, true],
    );
    panel_size(&mut e, 98, 26);
    let dims = Request::current(&e).unwrap().pixels;
    panel_size(&mut e, 998, 398);
    e.caps.receive("[6;40;20t");
    let (w, h) = Request::current(&e).unwrap().pixels;
    t.ok(
        8801,
        dims == (980, 520) && w <= 4096 && h <= 4096 && w * h <= 12_000_000,
    );

    let mut e = opened("src");
    panel_size(&mut e, 98, 26);
    let mut card = Preview::picture(blank(192, 192, "Folder"), String::new());
    card.card = true;
    card.lines = vec!["Folder".into(), "3 folders".into()];
    answer(&mut e, card);
    let b = body(e.layout());
    let mut upper = b;
    upper.h -= 3;
    let ir = center(
        upper,
        (10, 20),
        preview::shown(&e).unwrap().image.as_ref().unwrap(),
    );
    let line = screen(&e).line_text(ir.y + ir.h + 1);
    t.ok(
        8806,
        line.trim() == "Folder" && line.find("Folder").is_some_and(|x| x > b.x),
    );
    let mut e = view(vec![entry("p.jpg", false, 2048)]);
    get(&mut e).reveal(&Path::new(ROOT).join("p.jpg"));
    e.update(SPACE);
    t.eq(8808, title(&e), "p.jpg · 2.0 KB · Image");
    t.eq(8809, title(&opened("src")), "src · Folder");
    let response = || Preview {
        modified: Some([2026, 1, 2, 3, 4]),
        ..Preview::picture(blank(1, 1, "JPEG"), "JPEG · 4000 × 3000".into())
    };
    let expected = "p.jpg · 2.0 KB · 2026-01-02 03:04 · JPEG · 4000 × 3000";
    // Preview metadata supersedes the listing, including a stale timestamp.
    let i = folder(&e).selected;
    answer(&mut e, response());
    t.eq(8807, title(&e), expected);
    keys(&mut e, [Esc, SPACE]);
    get(&mut e).entries[i].mtime = 1;
    get(&mut e).entries[i].local = [2026, 1, 2, 4, 4];
    let before = title(&e);
    answer(&mut e, response());
    t.eq(
        8811,
        (before.as_str(), title(&e).as_str()),
        ("p.jpg · 2.0 KB · 2026-01-02 04:04 · Image", expected),
    );
    let mut e = view(
        (0..8)
            .map(|i| entry(&format!("{i}.pdf"), false, 10))
            .collect(),
    );
    get(&mut e).reveal(&Path::new(ROOT).join("1.pdf"));
    e.update(SPACE);
    answer(
        &mut e,
        Preview {
            pages: 4,
            ..Default::default()
        },
    );
    get(&mut e).turn_preview(1);
    let foot = footer(&e);
    t.ok(
        8810,
        foot.starts_with("3 of 9")
            && foot.contains("page 2 of 4")
            && foot.contains("Space Close")
            && !footer(&opened(MAIN)).contains("PgUp"),
    );
    let mut grid = on(MAIN);
    for entry in &mut get(&mut grid).entries {
        if entry.name != ".." {
            entry.local = [2026, 12, 5 + (entry.name.len() % 4) as i32, 10, 0];
            entry.mtime = 1;
        }
    }
    let hints = |e: &Editor| screen(e).line_text(e.rows - 1);
    let g = hints(&grid);
    grid.update(Ctrl('2'));
    let d = hints(&grid);
    t.ok(
        8927,
        [&g, &d]
            .iter()
            .all(|s| s.contains("Space QuickLook") && s.contains("A+S Sort"))
            && g.contains("^2 Details")
            && d.contains("^1 Grid"),
    );
    let status = |e: &Editor| screen(e).line_text(e.rows - 2);
    let old = status(&grid);
    grid.update(SPACE);
    t.ok(
        8812,
        footer(&opened(MAIN)).contains("←→ Previous/Next")
            && footer(&grid).contains("↑↓ Previous/Next"),
    );
    let facts = folder(&grid).facts(true);
    t.ok(
        8929,
        facts.contains("2026-12") && old.contains(&facts) && status(&grid).contains(&facts),
    );
    t.ok(8930, title(&grid).contains("2026-12-"));
}
