//! DirSortSpec. Dates are the already-local fields passed to the pure
//! editor by the platform layer. Keep the machine timezone out of the tests.
use super::{
    Action, Entry, Folder, Grid,
    Order::{self, *},
    Visit,
    details::columns,
    natural,
};
use crate::{
    dialog::Rect,
    editor::{Editor, Effect, test_hints},
    input::{Button, Key, Nav},
    menu,
    original::{
        Checks,
        editor::{keys, screen},
        panel::{CTRL, NONE, SHIFT, click, press},
    },
    workspace::Discovery,
};
use std::path::Path;
pub(crate) const ROOT: &str = "/w/proj";
pub(crate) fn entry(name: &str, dir: bool, bytes: u64) -> Entry {
    Entry::new(Path::new(ROOT).join(name), dir, bytes, 0)
}
fn items() -> Vec<Entry> {
    [
        ("src", 0, 1, 9),
        ("Docs", 0, 9, 9),
        ("file10.txt", 300, 5, 9),
        ("file2.txt", 50, 10, 8),
        ("b.md", 7000, 3, 9),
        ("a.png", 900000, 2, 9),
        (".hidden", 1, 4, 9),
    ]
    .into_iter()
    .map(|(name, n, day, h)| {
        let mut e = entry(name, n == 0, n);
        e.local = [2026, 12, day, h, 0];
        e.mtime = (day * 24 + h) as u64 * 3600;
        e
    })
    .collect()
}
pub(crate) fn model(files: Vec<Entry>) -> Folder {
    let mut f = Folder::new(ROOT.into());
    f.install(ROOT.into(), files, Visit::Open);
    f
}
fn list() -> Folder {
    model(items())
}
pub(crate) fn names(f: &Folder) -> Vec<&str> {
    f.entries.iter().map(|e| e.name.as_str()).collect()
}
pub(crate) fn name(f: &Folder) -> &str {
    f.active().map_or("", |e| &e.name)
}
pub(crate) fn folder(e: &Editor) -> &Folder {
    e.doc().folder.as_deref().unwrap()
}
pub(crate) fn get(e: &mut Editor) -> &mut Folder {
    e.doc_mut().folder.as_deref_mut().unwrap()
}
pub(crate) fn gfx(rows: usize, cols: usize) -> Editor {
    let mut e = Editor::new(rows, cols, Default::default());
    e.caps.receive("[6;20;10t");
    e.caps.receive("[?1;2;4c");
    e.caps.extended_keys = true;
    e
}
pub(crate) fn view(files: Vec<Entry>) -> Editor {
    let mut e = gfx(40, 120);
    e.folder_ready(ROOT.into(), files, Visit::Open);
    get(&mut e).today = [2026, 12, 10, 0, 0];
    e
}
pub(crate) fn act(e: &mut Editor, a: Action) -> Vec<Effect> {
    e.action(menu::Action::Folder(a))
}
pub(crate) fn many(n: usize) -> Vec<Entry> {
    (1..=n).map(|i| entry(&format!("f{i}"), false, 1)).collect()
}
fn shown() -> Editor {
    view(items())
}
fn details() -> Editor {
    let mut e = shown();
    e.update(Key::Ctrl('2'));
    e
}
fn descending(f: &Folder) -> bool {
    f.order.descending(f.reverse)
}
fn compare(t: &mut Checks) {
    t.ok(9619, natural("file2", "file10").is_lt());
    t.ok(
        9620,
        natural("Apple", "banana").is_lt() && natural("apple", "Banana").is_lt(),
    );
    t.ok(
        9621,
        !natural("a01", "a1").is_eq() && natural("a01", "a1").reverse() == natural("a1", "a01"),
    );
    t.ok(
        9622,
        natural("x", "x").is_eq() && !natural("X", "x").is_eq(),
    );
    t.ok(
        9623,
        natural("v99999999999999999999", "v100000000000000000000").is_lt(),
    );
    t.ok(9624, natural("a1", "ab").is_lt());
    let mut ws = ["img12", "img1", "IMG3", "img02", "img2", "readme"];
    ws.sort_by(|a, b| natural(a, b));
    t.eq(
        9625,
        ws,
        ["img1", "img02", "img2", "IMG3", "img12", "readme"],
    );
}
fn order(t: &mut Checks) {
    let ordered = |o: Order, d, first| {
        let mut f = list();
        f.order = o;
        f.reverse = o.descending(d);
        f.dirs_first = first;
        f.sort();
        f
    };
    let by_name = [
        "..",
        "Docs",
        "src",
        "a.png",
        "b.md",
        "file2.txt",
        "file10.txt",
    ];
    let rev = [
        "..",
        "src",
        "Docs",
        "file10.txt",
        "file2.txt",
        "b.md",
        "a.png",
    ];
    t.eq(9626, names(&list()), by_name);
    t.eq(9627, names(&ordered(Name, true, true)), rev);
    t.eq(
        9628,
        names(&ordered(Name, false, false)),
        [
            "..",
            "a.png",
            "b.md",
            "Docs",
            "file2.txt",
            "file10.txt",
            "src",
        ],
    );
    t.eq(
        9629,
        names(&ordered(Date, false, true)),
        [
            "..",
            "src",
            "Docs",
            "a.png",
            "b.md",
            "file10.txt",
            "file2.txt",
        ],
    );
    t.eq(
        9630,
        names(&ordered(Date, true, true)),
        [
            "..",
            "Docs",
            "src",
            "file2.txt",
            "file10.txt",
            "b.md",
            "a.png",
        ],
    );
    t.eq(
        9631,
        names(&ordered(Size, true, true)),
        [
            "..",
            "src",
            "Docs",
            "a.png",
            "b.md",
            "file10.txt",
            "file2.txt",
        ],
    );
    t.eq(
        9632,
        names(&ordered(Size, false, false)),
        [
            "..",
            "Docs",
            "src",
            "file2.txt",
            "file10.txt",
            "b.md",
            "a.png",
        ],
    );
    t.eq(9633, names(&ordered(Type, false, true)), by_name);
    t.eq(9634, names(&ordered(Type, true, true)), rev);
    let mut f = Folder::new("/w/t".into());
    f.order = Type;
    f.install(
        "/w/t".into(),
        [
            "notes.txt",
            "run.log",
            "a.png",
            "z.jpg",
            "b.jpg",
            "Makefile",
        ]
        .into_iter()
        .map(|s| Entry::new(Path::new("/w/t").join(s), false, 1, 0))
        .collect(),
        Visit::Open,
    );
    t.eq(
        9635,
        names(&f),
        [
            "..",
            "Makefile",
            "b.jpg",
            "z.jpg",
            "a.png",
            "run.log",
            "notes.txt",
        ],
    );
    let mut f = Folder::new(ROOT.into());
    f.order = Size;
    f.install(ROOT.into(), items(), Visit::Open);
    t.eq(9636, names(&f), names(&ordered(Size, true, true)));
    let sort = |a| {
        let mut e = shown();
        act(&mut e, Action::Sort(a));
        e
    };
    t.ok(
        9637,
        descending(folder(&sort(Date)))
            && descending(folder(&sort(Size)))
            && !descending(folder(&sort(Type))),
    );
    let mut e = sort(Date);
    act(&mut e, Action::Sort(Date));
    t.ok(
        9638,
        descending(folder(&sort(Name))) && !descending(folder(&e)),
    );
    let mut e = shown();
    let mut orders = vec![folder(&e).order];
    for _ in 0..4 {
        e.update(Key::Alt('s'));
        orders.push(folder(&e).order);
    }
    t.eq(9639, orders, [Name, Date, Size, Type, Name]);
    let mut e = sort(Date);
    act(&mut e, Action::Reverse);
    t.ok(9640, folder(&e).order == Date && !descending(folder(&e)));
    let mut f = list();
    f.reveal(Path::new("/w/proj/b.md"));
    let at = f.selected;
    f.order = Date;
    f.sort();
    t.ok(9641, name(&f) == "b.md" && at != f.selected);
    let mut f = list();
    f.select(3, false, true);
    f.select(6, false, true);
    let old = f.marked_paths();
    let anchor = f.active_path();
    f.order = Date;
    f.sort();
    t.ok(
        9642,
        old.len() == 2 && old == f.marked_paths() && marked(&f) == ["file10.txt", "a.png"],
    );
    t.eq(9643, f.active_path(), anchor);
    f.hidden = true;
    f.install(ROOT.into(), items(), Visit::Refresh);
    t.eq(
        9644,
        &names(&f)[3..6],
        ["file2.txt", "file10.txt", ".hidden"],
    );
    let mut f = ordered(Date, true, true);
    f.reveal(Path::new("/w/proj/a.png"));
    let mut newer = items();
    newer[5].mtime = (10 * 24 + 12) * 3600;
    f.install(ROOT.into(), newer, Visit::Refresh);
    t.ok(
        9645,
        names(&f)[..4] == ["..", "Docs", "src", "a.png"] && name(&f) == "a.png",
    );
    let mut f = list();
    f.start_search();
    f.edit_search(&Key::Char('a'));
    f.search_batch(Discovery::Files(
        ["zeta.txt", "alpha.txt"]
            .map(|s| Path::new(ROOT).join(s))
            .to_vec(),
    ));
    let before = f.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    f.reverse = true;
    f.sort();
    t.ok(9647, !before.is_empty() && names(&f) == before);
}
fn marked(f: &Folder) -> Vec<&str> {
    f.marks
        .iter()
        .map(|&i| f.entries[i].name.as_str())
        .collect()
}
fn geometry(t: &mut Checks) {
    let make = |w| {
        let mut l = details().layout();
        l.left = 30;
        l.top = 1;
        l.view.width = w;
        l.view.height = 30;
        Grid::new(l, (10, 20), 2, true)
    };
    let g = make(90);
    t.eq(
        9648,
        (g.cols, g.h, g.y, g.rows, g.details),
        (1, 1, 4, 27, true),
    );
    let tile = g.rect(0, 2).unwrap();
    t.eq(
        9649,
        (tile, g.icon(tile)),
        (
            Rect {
                x: 30,
                y: 6,
                w: 90,
                h: 1,
            },
            Some(Rect {
                x: 31,
                y: 6,
                w: 2,
                h: 1,
            }),
        ),
    );
    t.eq(
        9650,
        [
            g.at(0, 7, 60, g.y + 3),
            g.at(2, 7, 60, g.y + 3),
            g.at(0, 7, 60, g.y - 1),
            g.at(0, 7, 60, g.y + 9),
        ],
        [Some(3), Some(5), None, None],
    );
    let mut e = details();
    let z = folder(&e).zoom;
    act(&mut e, Action::Zoom(1));
    t.eq(9651, folder(&e).zoom, z);
    let mut e = shown();
    let z = folder(&e).zoom;
    act(&mut e, Action::Zoom(1));
    t.eq(9652, folder(&e).zoom, z + 1);
    let fields = |w| {
        columns(0, w)
            .into_iter()
            .map(|(o, _)| o)
            .collect::<Vec<_>>()
    };
    t.eq(9653, fields(120), [Name, Size, Date, Type]);
    t.ok(
        9654,
        fields(50) == [Name, Size, Date]
            && fields(40) == [Name, Size]
            && fields(25) == [Name]
            && fields(6) == [Name],
    );
    // Columns include the final padding cell. Measure the usable span as drawn.
    t.ok(
        9655,
        (10..=200).all(|w| {
            let c = columns(0, w);
            c.first()
                .is_some_and(|(o, r)| *o == Name && (c.len() == 1 || r.w.saturating_sub(1) >= 14))
        }),
    );
    t.ok(
        9656,
        (6..=200).all(|w| {
            let c = columns(0, w);
            c.windows(2)
                .all(|p| p[0].1.x + p[0].1.w.saturating_sub(1) + 2 <= p[1].1.x)
                && c.iter().all(|(_, r)| r.x + r.w <= w)
        }),
    );
    t.ok(
        9657,
        (0..6).all(|w| columns(0, w).is_empty())
            && (0..=60).all(|w| {
                columns(7, w)
                    .iter()
                    .all(|(_, r)| r.x >= 7 && r.w >= 1 && r.x + r.w <= 7 + w)
            }),
    );
    let icon = |w| {
        let g = make(w);
        g.icon(g.rect(0, 0).unwrap())
    };
    t.ok(
        9658,
        (1..=8).all(|w| icon(w).is_none_or(|r| r.x >= 30 && r.x + r.w <= 30 + w))
            && icon(2).is_none()
            && icon(3).is_some(),
    );
    let mut s = details();
    keys(&mut s, [Key::Char('/'), Key::Char('a')]);
    let header = screen(&s).line_text(3);
    t.ok(
        9659,
        header.contains("Name")
            && header.contains("Folder")
            && header.contains("Type")
            && !header.contains("Size")
            && !header.contains("Modified"),
    );
    let cs = columns(0, 120);
    let x = |o| cs.iter().find(|(k, _)| *k == o).unwrap().1.x;
    let hit = |x| cs.iter().find(|(_, r)| r.contains(x, 3)).map(|(k, _)| *k);
    t.eq(
        9660,
        [hit(x(Size)), hit(x(Date) - 1), hit(4), hit(0)],
        [Some(Size), Some(Date), Some(Name), None],
    );
    let e = details();
    let s = screen(&e);
    let g = e.grid().unwrap();
    let field = |order, i| {
        let r = columns(g.x, g.w)
            .into_iter()
            .find(|(o, _)| *o == order)
            .unwrap()
            .1;
        s.line_text(g.y + i)
            .chars()
            .skip(r.x)
            .take(r.w.saturating_sub(1))
            .collect::<String>()
            .trim()
            .to_owned()
    };
    t.eq(
        9662,
        [field(Size, 4), field(Size, 2), field(Size, 0)],
        ["6.8 KB", "", ""],
    );
    t.eq(
        9663,
        [field(Date, 5), field(Date, 4)],
        ["08:00", "2026-12-03"],
    );
    t.eq(9665, [field(Type, 3), field(Type, 0)], ["Image", ""]);
}
pub(crate) fn run(t: &mut Checks) {
    compare(t);
    order(t);
    geometry(t);
    hub(t);
    menus(t);
    facts(t);
    config(t);
    edge_cases(t);
}

fn hub(t: &mut Checks) {
    use Key::{Alt, Char, Ctrl};
    let mut e = details();
    let g = e.grid().unwrap();
    let first = folder(&e).details;
    e.update(Ctrl('1'));
    t.ok(9667, first && !folder(&e).details);
    let moved = |arrows: &[Nav]| {
        let mut e = details();
        keys(&mut e, arrows.iter().map(|&n| Key::Nav(n, NONE)));
        folder(&e).selected
    };
    t.eq(9668, moved(&[Nav::Down]), 1);
    t.eq(9669, moved(&[Nav::PageDown]), 6.min(g.rows));
    t.eq(
        9670,
        (moved(&[Nav::End]), moved(&[Nav::End, Nav::Home])),
        (6, 0),
    );
    let mut e = details();
    e.update(Char('f'));
    t.eq(9671, name(folder(&e)), "file2.txt");
    let mut e = details();
    keys(&mut e, [NONE, SHIFT, SHIFT].map(|m| Key::Nav(Nav::Down, m)));
    t.eq(9672, folder(&e).marks.len(), 3);
    let mut e = shown();
    e.update(Alt('s'));
    t.ok(
        9673,
        folder(&e).order == Date
            && e.status
                .starts_with("Sorted by date modified, newest first"),
    );
    let mut e = shown();
    e.update(Alt('S'));
    t.ok(9674, descending(folder(&e)));
    let mut e = details();
    let z = folder(&e).zoom;
    e.update(Char('+'));
    t.eq(9675, folder(&e).zoom, z);
    let col = |order| {
        columns(g.x, g.w)
            .into_iter()
            .find(|(k, _)| *k == order)
            .unwrap()
            .1
            .x
            + 1
    };
    let mut e = details();
    click(&mut e, col(Size), g.y - 1, 1);
    t.ok(9676, folder(&e).order == Size && descending(folder(&e)));
    click(&mut e, col(Size), g.y - 1, 1);
    t.ok(9677, !descending(folder(&e)));
    let mut e = details();
    let x = col(Name);
    click(&mut e, x, g.y + 3, 1);
    t.eq(9678, name(folder(&e)), "a.png");
    click(&mut e, x, g.y + 1, 1);
    let fx = e.update(Key::Mouse(press(x, g.y + 1, 2)));
    t.ok(
        9679,
        matches!(fx.as_slice(),[Effect::Folder(dir,Visit::Push)] if dir==Path::new("/w/proj/Docs")),
    );
    let mut e = details();
    click(&mut e, x, g.y + 4, 1);
    let mut m = press(x, g.y + 5, 1);
    m.mods = CTRL;
    e.update(Key::Mouse(m));
    m.pressed = false;
    e.update(Key::Mouse(m));
    t.eq(9680, folder(&e).marks.len(), 2);
    let e = details();
    let s = screen(&e);
    let h = s.line_text(g.y - 1);
    t.ok(
        9681,
        ["Name ↑", "Size", "Modified", "Type"]
            .iter()
            .all(|v| h.contains(v)),
    );
    t.ok(
        9682,
        (0..s.rows).any(|i| {
            ["b.md", "6.8 KB", "2026-12-03", "Markdown"]
                .iter()
                .all(|v| s.line_text(i).contains(v))
        }),
    );
    let tiles = crate::render::original_frames::tiles(&e);
    t.ok(
        9683,
        !tiles.is_empty() && tiles.iter().all(|(_, label, _)| !*label),
    );
    let mut e = details();
    e.folder_ready(ROOT.into(), many(200), Visit::Refresh);
    t.ok(9684, e.folder_bar(e.layout()).is_some());
    let mut e = shown();
    e.folder_ready(ROOT.into(), many(300), Visit::Refresh);
    keys(&mut e, [Key::Nav(Nav::End, NONE), Ctrl('2')]);
    let f = folder(&e);
    t.ok(
        9705,
        (f.top..f.top + e.grid().unwrap().rows).contains(&f.selected),
    );
}
pub(crate) fn right(e: &mut Editor, x: usize, y: usize) {
    let mut m = press(x, y, 1);
    m.button = Button::Right;
    e.update(Key::Mouse(m));
}
fn context(mut e: Editor) -> Editor {
    let g = e.grid().unwrap();
    right(&mut e, g.x + 1, g.y + g.h * g.rows - 1);
    e
}
fn pair(e: &Editor, label: &str, hint: &str) -> bool {
    e.menu.as_ref().is_some_and(|m| {
        m.items
            .iter()
            .any(|it| it.label == label && it.hint == hint)
    })
}
fn menus(t: &mut Checks) {
    use Action::{Details, DirsFirst, Layout, Reverse, Sort};
    use menu::Action::Folder as F;
    let mut e = context(details());
    t.ok(
        9685,
        [
            ("Grid View", "Ctrl+1"),
            ("Sort by Name", "↑"),
            ("Sort by Size", ""),
            ("Folders First", "on"),
        ]
        .iter()
        .all(|(a, b)| pair(&e, a, b)),
    );
    t.ok(9686, pair(&context(shown()), "Details View", "Ctrl+2"));
    let actions = e
        .menu
        .take()
        .unwrap()
        .items
        .into_iter()
        .filter(|m| m.label == "Sort by Size")
        .map(|m| m.action)
        .collect::<Vec<_>>();
    if let [a] = actions.as_slice() {
        e.action(a.clone());
    }
    t.ok(9687, actions == [F(Sort(Size))] && folder(&e).order == Size);
    let has = |e: &Editor, a| e.menu_items(3).iter().any(|m| m.action == F(a));
    let base = gfx(40, 120);
    t.ok(
        9688,
        has(&shown(), Layout(true))
            && has(&shown(), Sort(Date))
            && !has(&base, Layout(true))
            && !has(&base, Reverse),
    );
    let mut seen = std::collections::HashSet::new();
    t.ok(
        9689,
        shown()
            .menu_items(3)
            .iter()
            .filter_map(|m| m.mnemonic)
            .all(|c| seen.insert(c)),
    );
    let hint = |e: &Editor, a| {
        e.menu_items(3)
            .into_iter()
            .find(|m| m.action == F(a))
            .map(|m| m.hint)
    };
    let d = details();
    t.ok(
        9690,
        hint(&d, Sort(Name)).as_deref() == Some("↑")
            && hint(&d, Sort(Date)).as_deref() == Some("")
            && hint(&d, Layout(false)).as_deref() == Some("Ctrl+1"),
    );
    let mut e = shown();
    act(&mut e, Sort(Date));
    t.ok(9691, folder(&e).order == Date && descending(folder(&e)));
    act(&mut e, DirsFirst);
    t.ok(9693, !folder(&e).dirs_first);
    act(&mut e, Details);
    t.ok(9694, folder(&e).details);
    let legacy = |mut e: Editor| {
        e.caps.extended_keys = false;
        e
    };
    let named = |e: &Editor, k: &str| test_hints(e).iter().any(|(key, _, _)| key == k);
    let mut a = legacy(shown());
    let mut b = legacy(details());
    t.ok(
        9695,
        !named(&a, "^2") && !named(&b, "^1") && named(&a, "A+S"),
    );
    let hit = |e: &mut Editor, name: &str| {
        let keys = test_hints(e)
            .into_iter()
            .filter(|(_, l, _)| l == name)
            .filter_map(|(_, _, k)| k)
            .collect::<Vec<_>>();
        if let [k] = keys.as_slice() {
            e.update(k.clone());
            true
        } else {
            false
        }
    };
    t.ok(9696, hit(&mut a, "Details") && folder(&a).details);
    t.ok(9697, hit(&mut b, "Grid") && !folder(&b).details);
    t.ok(
        9698,
        pair(&context(legacy(shown())), "Details View", "")
            && hint(&legacy(details()), Layout(false)).as_deref() == Some(""),
    );
    let mut e = shown();
    keys(&mut e, [Key::Char('/'), Key::Char('a')]);
    get(&mut e).search.as_mut().unwrap().focused = false;
    t.ok(9699, folder(&e).searching() && !named(&e, "A+S"));
    let text = |c| {
        let mut e = gfx(30, 100);
        keys(&mut e, [Key::Char('x'), Key::Alt(c)]);
        e
    };
    t.ok(
        9700,
        text('Z').config.wrap == text('z').config.wrap && text('Z').config.wrap != base.config.wrap,
    );
    let bar = |mut e: Editor, c| {
        e.update(Key::Alt(c));
        e.menu.and_then(|m| m.bar)
    };
    t.ok(
        9701,
        text('F').menu.is_some() && text('F').menu.unwrap().bar == text('f').menu.unwrap().bar,
    );
    let mut e = shown();
    e.update(Key::Alt('S'));
    t.ok(
        9702,
        descending(folder(&e)) != descending(folder(&shown()))
            && bar(shown(), 'V') == bar(shown(), 'v'),
    );
    t.ok(9703, named(&d, "A+S") && named(&d, "^1") && !named(&d, "+"));
    t.ok(9704, named(&shown(), "^2") && named(&shown(), "+"));
}

fn facts(t: &mut Checks) {
    let mut f = list();
    f.reveal(Path::new("/w/proj/b.md"));
    t.ok(
        9706,
        f.facts(true)
            .contains("Markdown document · 6.8 KB · 2026-12-03 09:00"),
    );
    f.reveal(Path::new("/w/proj/Docs"));
    t.ok(9707, f.facts(true).contains("Folder · 2026-12-09 09:00"));
    t.ok(
        9708,
        list().facts(true).contains("2 folders, 4 files · 886.0 KB"),
    );
    let range = |a, b| {
        let mut f = list();
        f.select(a, false, false);
        f.select(b, true, false);
        f
    };
    for (id, a, b, want) in [
        (9709, 5, 6, "2 selected · 350 B"),
        (9710, 1, 4, "4 selected · 885.7 KB + 2 folders"),
        (9711, 1, 2, "2 folders selected"),
    ] {
        t.eq(id, range(a, b).facts(true), want);
    }
    let fresh = |f: &Folder| {
        let entries = || f.marks.iter().map(|&i| &f.entries[i]);
        entries().filter(|e| e.dir()).count() == f.marked_dirs
            && entries().map(|e| u128::from(e.bytes)).sum::<u128>() == f.marked_bytes
    };
    let all = || {
        let mut f = list();
        f.mark_all();
        f
    };
    let mut f = all();
    let mut ok = fresh(&f)
        && f.marks.len() == 6
        && f.marked_dirs == 2
        && f.marked_bytes == 907350
        && fresh(&range(6, 2));
    f.clear_marks();
    ok &= fresh(&f);
    for i in [6, 3, 5, 5] {
        f.select(i, false, true);
        ok &= fresh(&f)
    }
    t.ok(9712, ok);
    let mut f = all();
    let mut bigger = items();
    bigger[5].bytes = 1000;
    f.install(ROOT.into(), bigger, Visit::Refresh);
    let mut gone = all();
    let mut left = items();
    left.retain(|e| e.name != "b.md");
    gone.install(ROOT.into(), left, Visit::Refresh);
    t.ok(
        9713,
        fresh(&f) && f.marked_bytes == 8350 && fresh(&gone) && gone.marks.len() == 5,
    );
    let mut f = all();
    f.start_search();
    t.ok(9714, f.marks.is_empty() && fresh(&f));
    t.eq(9715, all().facts(true), "6 selected · 886.0 KB + 2 folders");
    let mut f = range(3, 4);
    let path = f.entries[3].path.clone();
    let mut added = items();
    added.push(entry("0first.txt", false, 1));
    f.install(ROOT.into(), added, Visit::Refresh);
    t.ok(
        9716,
        f.marks.first().is_some_and(|&i| f.entries[i].path == path),
    );
    f.select(f.selected + 1, true, false);
    t.ok(9717, f.marks.len() == 3 && f.marked_paths().contains(&path));
    let mut e = shown();
    let s = e.status_right();
    t.ok(9718, s.contains("FOLDER") && s.contains("1/7"));
    get(&mut e).reveal(Path::new("/w/proj/b.md"));
    e.status = "Copied".into();
    t.ok(9719, e.status_right().contains("2026-12-03 09:00"));
    e.status = format!(
        "Copying “huge.bin”: 1.2 GB of 4.0 GB{}Esc to cancel",
        " ".repeat(30)
    );
    let s = e.status_right();
    t.ok(
        9720,
        !s.contains("2026-12-03") && s.contains("6.8 KB") && s.contains("FOLDER"),
    );
    e.resize(40, 70);
    t.eq(
        9721,
        ["Folder /w/proj", "Folder /w/proj/", "Folder /w/other"].map(|s| {
            e.status = s.into();
            e.status_right().contains("2026-12-03 09:00")
        }),
        [true, true, false],
    );
    act(&mut e, Action::Sort(Size));
    let msg = e.status.clone();
    act(&mut e, Action::DirsFirst);
    act(&mut e, Action::Sort(Type));
    t.eq(
        9722,
        (msg.as_str(), e.status.as_str()),
        (
            "Sorted by size, largest first (folders first)",
            "Sorted by type, A to Z",
        ),
    );
    let face = crate::picture::font::Font::fine(false);
    t.ok(
        9692,
        "↑↓".chars().all(|ch| face.id(ch) != 0)
            && crate::render::original_frames::popup(&context(shown())),
    );
}
fn config(t: &mut Checks) {
    use crate::{
        config::Config,
        settings::{ROWS, Settings, rewrite},
    };
    let parse = |s: &str| {
        let mut c = Config::default();
        let w = c.apply(s);
        (c, w)
    };
    let args = |c: &Config| {
        (
            c.folder_details,
            c.folder_order,
            c.folder_descending,
            c.folder_dirs_first,
        )
    };
    t.eq(9723, args(&Config::default()), (false, Name, false, true));
    let (c, w) = parse(
        "folder-layout = details\nfolder-sort = date\nfolder-sort-descending = on\nfolder-folders-first = off\n",
    );
    t.ok(9724, w.is_empty() && args(&c) == (true, Date, true, false));
    t.ok(
        9725,
        parse("folder-sort = size\n").0.folder_order == Size
            && parse("folder-sort = type\n").0.folder_order == Type
            && !parse("folder-sort = colour\n").1.is_empty()
            && !parse("folder-layout = tiles\n").1.is_empty(),
    );
    t.eq(9726, args(&parse(&rewrite("", &c)).0), args(&c));
    let mut e = gfx(40, 120);
    e.config = c.clone();
    e.folder_ready(ROOT.into(), items(), Visit::Open);
    let f = folder(&e);
    t.ok(
        9727,
        f.details && f.order == Date && descending(f) && !f.dirs_first,
    );
    t.ok(
        9728,
        ROWS[28].key == "lint"
            && ROWS[24..28].iter().map(|r| r.label).eq([
                "Folder view layout",
                "Folder view sort",
                "Folder view sort descending",
                "Folder view folders first",
            ]),
    );
    let apply = |idx, steps| {
        let mut s = Settings::new(&Config::default());
        s.selected = idx;
        for _ in 0..steps {
            s.update(Key::Nav(Nav::Right, NONE), 40, 120);
        }
        s.draft
    };
    t.ok(
        9729,
        apply(24, 1).folder_details
            && apply(25, 2).folder_order == Size
            && apply(26, 1).folder_descending
            && !apply(27, 1).folder_dirs_first,
    );
    t.eq(
        9730,
        ROWS[24..28]
            .iter()
            .map(|r| r.current(&c))
            .collect::<Vec<_>>(),
        [1, 1, 1, 0],
    );
}

// local_parts consults the process timezone. Use child processes so
// parallel Cargo tests and the invoking terminal keep their own timezone.
#[test]
fn timezone_case() {
    let Ok(zone) = std::env::var("CMEDIT_TEST_OFFSET") else {
        return;
    };
    let (sec, expected) = match zone.as_str() {
        "XXX-10" => (1_796_328_000, "2026-12-04"),
        "XXX1" => (1_796_256_000, "2026-12-02 23:00"),
        _ => panic!("unknown test offset"),
    };
    let mut f = entry("test.txt", false, 0);
    f.local = crate::platform::local_parts(sec);
    assert_eq!(
        f.date((zone == "XXX-10").then_some([2026, 12, 10, 0, 0])),
        expected
    );
}
fn edge_cases(t: &mut Checks) {
    let mut large = Folder::new("/b".into());
    large.order = Size;
    let list = (1..=20005)
        .map(|i| Entry::new(format!("/b/f{i}").into(), false, i, 0))
        .collect();
    large.install("/b".into(), list, Visit::Open);
    t.eq(
        9646,
        (
            large.entries.len(),
            large.entries.iter().map(|e| e.bytes).max(),
        ),
        (20001, Some(20000)),
    );
    let orders = [Name, Size, Date, Type].map(|o| {
        let mut e = details();
        let col = columns(0, 120)
            .into_iter()
            .find(|(k, _)| *k == o)
            .unwrap()
            .1;
        e.update(Key::Mouse(press(col.x, col.y, 1)));
        folder(&e).order
    });
    let mut search = details();
    keys(&mut search, [Key::Char('/'), Key::Char('a')]);
    let s = screen(&search).line_text(3);
    let unchanged = (folder(&search).order, folder(&search).reverse);
    let x = s.find("Folder").unwrap_or(60);
    search.update(Key::Mouse(press(x, 3, 1)));
    t.ok(
        9661,
        orders == [Name, Size, Date, Type]
            && unchanged == (folder(&search).order, folder(&search).reverse),
    );
    let run = |zone: &str| {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "folder::original_dir_sort::timezone_case",
                "--nocapture",
            ])
            .env("TZ", zone)
            .env("CMEDIT_TEST_OFFSET", zone)
            .output()
            .unwrap();
        if !output.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        }
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed")
    };
    t.ok(9664, run("XXX-10") && run("XXX1"));
    use super::details::ellipsize;
    t.eq(
        9666,
        [
            ellipsize("日本語のファイル.txt", 7),
            ellipsize("short", 20),
            ellipsize("abc", 1),
            ellipsize("abc", 0),
        ],
        ["日本語…", "short", "…", ""],
    );
}
