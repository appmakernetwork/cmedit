//! DirNavSpec. Explicit listings stand in for scan results and the
//! editor supplies every navigation and completion request.
use super::{Candidate, Location, Matches, Request, complete, display, expand, split};
use crate::{
    editor::{Editor, Effect, test_hints},
    folder::{
        Action, Entry, Folder, Visit,
        header::{Header, Hit},
        original_dir_sort::{ROOT, act, entry, folder, get, gfx, name},
    },
    input::{
        Button,
        Key::{self, *},
        Mods, Nav as N,
    },
    menu,
    original::{
        Checks,
        editor::{keys, screen},
        panel::{NONE, click, press},
    },
    width,
};
use std::path::Path;
const DOCS: &str = "/w/proj/docs";
const ALT: Mods = Mods { alt: true, ..NONE };
fn files() -> Vec<Entry> {
    [
        ("src", 0),
        ("README.md", 120),
        ("docs", 0),
        ("main.hs", 4000),
        (".hidden", 1),
        ("photo.JPG", 900000),
    ]
    .into_iter()
    .map(|(s, n)| entry(s, n == 0, n))
    .collect()
}
fn docs() -> Vec<Entry> {
    ["a.md", "b.md"]
        .into_iter()
        .enumerate()
        .map(|(i, s)| Entry::new(Path::new(DOCS).join(s), false, i as u64 + 1, 0))
        .collect()
}
fn start() -> Editor {
    let mut e = gfx(40, 120);
    e.home = Some("/w".into());
    e.folder_ready(ROOT.into(), files(), Visit::Open);
    e
}
fn opened(s: &str) -> Editor {
    let mut e = start();
    e.update(Ctrl('l'));
    keys(&mut e, s.chars().map(Char));
    e
}
fn field(e: &Editor) -> &Location {
    folder(e).location.as_ref().unwrap()
}
fn text(e: &Editor) -> &str {
    folder(e).location.as_ref().map_or("", |f| &f.field.text)
}
fn candidates(es: &[(&str, bool)]) -> Vec<Candidate> {
    es.iter()
        .map(|&(s, folder)| Candidate {
            name: s.into(),
            folder,
        })
        .collect()
}
fn abc(fragment: &str) -> Matches {
    complete(
        candidates(&[
            ("src", true),
            ("scripts", true),
            ("setup.py", false),
            (".secret", false),
            ("README.md", false),
        ]),
        fragment,
        false,
    )
}
fn list(m: &Matches) -> Vec<&str> {
    m.values.iter().map(|v| v.name.as_str()).collect()
}
fn pure(t: &mut Checks) {
    let home = Some(Path::new("/home/ben"));
    let display_home = |s: &str| display(Path::new(s), home);
    t.ok(
        9468,
        [
            "/home/ben/work/cmedit",
            "/home/ben",
            "/usr/share",
            "/home/benjamin",
        ]
        .map(display_home)
            == ["~/work/cmedit/", "~/", "/usr/share/", "/home/benjamin/"]
            && display(Path::new("/"), None) == "/",
    );
    t.ok(
        9469,
        [
            ("~", "/home/ben"),
            ("~/", "/home/ben"),
            ("~/work", "/home/ben/work"),
        ]
        .iter()
        .all(|(s, p)| expand(home, Path::new("/x"), s) == Path::new(p)),
    );
    t.ok(
        9470,
        [
            ("/etc", "/etc"),
            ("src/x", "/w/proj/src/x"),
            ("../other", "/w/proj/../other"),
            ("", ROOT),
        ]
        .iter()
        .all(|(s, p)| expand(None, Path::new(ROOT), s) == Path::new(p)),
    );
    t.eq(
        9471,
        expand(home, Path::new("/w"), "~bob"),
        Path::new("/w/~bob"),
    );
    t.eq(
        9472,
        ["~/work/cm", "abc", "/", "/usr/"].map(split),
        [("~/work/", "cm"), ("", "abc"), ("/", ""), ("/usr/", "")],
    );
    let locate = |s: &str| {
        let mut f = Location::new(Path::new(ROOT), home);
        f.set(s.into());
        f.request(Path::new(ROOT), home, false, false)
    };
    t.ok(
        9473,
        [
            ("~/wo", "/home/ben"),
            ("sr", ROOT),
            ("src/Cm", "/w/proj/src"),
            ("/usr/sh", "/usr"),
        ]
        .iter()
        .all(|(s, p)| matches!(locate(s),Request::Complete{dir,..} if dir==Path::new(p))),
    );
    let item = |s: &str, dir| {
        Candidate {
            name: s.into(),
            folder: dir,
        }
        .label()
    };
    t.ok(
        9474,
        format!("~/w/{}", item("src", true)) == "~/w/src/" && item("a.txt", false) == "a.txt",
    );
    let mut f = Location::new(Path::new("/home/ben"), home);
    f.request(Path::new(ROOT), home, false, false);
    // The test supplies a specific order before exercising wraparound.
    f.apply(Matches {
        values: candidates(&[("a", true), ("b", false), ("c", true)]),
        common: String::new(),
        total: 3,
    });
    f.cycle(1);
    f.cycle(1);
    let first = f.field.text == "~/a/";
    f.cycle(4);
    let wrapped = f.field.text == "~/b";
    f.cycle(-2);
    t.ok(9475, first && wrapped && f.selected == Some(2));
    let mut e = opened("s");
    e.update(Tab);
    let f = get(&mut e).location.as_mut().unwrap();
    f.note = "n".into();
    f.open = true;
    e.update(Char('x'));
    let f = field(&e);
    t.ok(
        9476,
        !f.open && !f.pending && f.matches.values.is_empty() && f.note.is_empty(),
    );
    let mut e = opened("s");
    e.update(Enter);
    e.update(Char('x'));
    t.ok(9477, !field(&e).pending);
    let mut f = Location::new(Path::new(ROOT), None);
    f.apply(complete(
        (1..=30)
            .map(|i| Candidate {
                name: i.to_string(),
                folder: false,
            })
            .collect(),
        "",
        false,
    ));
    f.cycle(1);
    f.choose(25);
    let l = e.layout();
    t.ok(9478, (f.first(l)..f.first(l) + f.rows(l)).contains(&25));
    let unique = |m: Matches, n: &str, d| m.values == candidates(&[(n, d)]);
    t.ok(
        9479,
        unique(abc("sr"), "src", true) && unique(abc("R"), "README.md", false),
    );
    let group = abc("s");
    t.eq(
        9480,
        (group.common.as_str(), list(&group)),
        ("s", vec!["scripts", "setup.py", "src"]),
    );
    t.eq(
        9481,
        complete(
            candidates(&[("photo1.jpg", false), ("photo2.jpg", false)]),
            "",
            false,
        )
        .common,
        "photo",
    );
    let dot = |hidden| complete(candidates(&[(".a", false), ("b", false)]), "", hidden);
    t.ok(
        9482,
        unique(abc(".s"), ".secret", false)
            && unique(dot(false), "b", false)
            && !unique(dot(true), "b", false),
    );
    t.ok(
        9483,
        unique(abc("readme"), "README.md", false)
            && unique(
                complete(candidates(&[("Src", true), ("src", true)]), "S", false),
                "Src",
                true,
            ),
    );
    t.ok(
        9484,
        abc("zz").total == 0 && complete(vec![], "", false).total == 0,
    );
    t.ok(
        9485,
        unique(
            complete(
                candidates(&[("日本語", true), ("中文", false)]),
                "日",
                false,
            ),
            "日本語",
            true,
        ) && complete(candidates(&[("日本語", true), ("日本", true)]), "", false).common == "日本",
    );
    t.eq(
        9486,
        complete(
            candidates(&[("Photo1", false), ("PHOTO2", false)]),
            "",
            false,
        )
        .common,
        "Photo",
    );
}
fn geometry(t: &mut Checks) {
    let l = |left, w| {
        let mut l = start().layout();
        l.left = left;
        l.top = 1;
        l.view.width = w;
        l.terminal_top = 31;
        l
    };
    let h = Header::new(l(5, 100));
    let nav = h.nav.unwrap();
    let search = h.search.unwrap();
    let zoom = h.zoom.unwrap();
    t.ok(
        9487,
        nav.x == 6
            && nav.w == 6
            && h.path.x == 13
            && h.path.x + h.path.w < search.x
            && zoom.x + zoom.w == 105,
    );
    t.ok(
        9488,
        Header::new(l(0, 20)).nav.is_none()
            && Header::new(l(0, 24)).nav.is_some_and(|r| r.w == 6)
            && Header::new(l(0, 30)).zoom.is_none(),
    );
    let mut f = Folder::new("/home/ben/work/cmedit".into());
    f.home = Some("/home/ben".into());
    let cs = f.crumbs(l(5, 100));
    let end = |i: usize| cs[i].0 + width::cells(&cs[i].1);
    t.ok(
        9489,
        cs.len() == 3
            && [3, 3, 2]
                .into_iter()
                .enumerate()
                .all(|(i, w)| (0..w).all(|d| h.hit(end(i) + d, &cs) == Hit::Separator(i))),
    );
    let f = Folder::new("/a/bbbbbbbb/cccccccc/dddddddd/eeeeeeee/ffffffff/gggggggg".into());
    let narrow = (1..=150)
        .map(|n| l(0, n))
        .find(|&l| Header::new(l).path.w == 30)
        .unwrap();
    let r = Header::new(narrow).path;
    t.ok(
        9490,
        f.crumbs(narrow)
            .last()
            .is_some_and(|(x, s, _)| x + width::cells(s) + 2 <= r.x + r.w && s == "gggggggg"),
    );
    t.eq(
        9491,
        [
            nav.x,
            nav.x + 4,
            cs[1].0,
            end(1) + 1,
            h.path.x + 40,
            search.x,
            zoom.x,
            zoom.x + 4,
            0,
        ]
        .map(|x| h.hit(x, &cs)),
        [
            Hit::Back,
            Hit::Forward,
            Hit::Crumb(1),
            Hit::Separator(1),
            Hit::Path,
            Hit::Search,
            Hit::ZoomOut,
            Hit::ZoomIn,
            Hit::None,
        ],
    );
    t.eq(9492, h.hit(h.path.x + 2, &[]), Hit::Path);
    let popup = |width, bottom| {
        let mut loc = Location::new(Path::new(ROOT), None);
        loc.apply(complete(
            (0..40)
                .map(|i| Candidate {
                    name: format!("{i:0width$}"),
                    folder: false,
                })
                .collect(),
            "",
            false,
        ));
        loc.cycle(1);
        let mut l = l(5, 100);
        l.terminal_top = bottom;
        loc.popup(l).unwrap()
    };
    let p = popup(12, 31);
    t.ok(
        9493,
        p.y == 2 && p.x == h.path.x && p.h == 10 && p.w == 14 && p.w <= h.path.w,
    );
    t.eq(9494, popup(500, 31).w, h.path.w);
    t.eq(9495, popup(5, 5).h, 3);
}
pub(crate) fn run(t: &mut Checks) {
    pure(t);
    geometry(t);
    history(t);
    path_field(t);
}

fn requested(fx: &[Effect], s: &str) -> bool {
    matches!(fx,[Effect::Folder(p,_)] if p==Path::new(s))
}
fn land(e: &mut Editor, fx: Vec<Effect>) -> bool {
    let Some(Effect::Folder(path, visit)) = fx.into_iter().next() else {
        return false;
    };
    let l = if path == Path::new(ROOT) {
        files()
    } else if path == Path::new(DOCS) {
        docs()
    } else {
        vec![]
    };
    e.folder_ready(path, l, visit);
    true
}
fn enter() -> Editor {
    let mut e = start();
    get(&mut e).reveal(Path::new("/w/proj/main.hs"));
    e.folder_ready(DOCS.into(), docs(), Visit::Push);
    e
}
fn selected() -> Editor {
    let mut e = start();
    get(&mut e).reveal(Path::new("/w/proj/main.hs"));
    e
}
fn loaded() -> Editor {
    let mut e = selected();
    e.update(Enter);
    crate::original::editor::load(&mut e, "/w/proj/main.hs", "main = pure ()");
    e
}
fn button(b: Button, down: bool) -> Key {
    let mut m = press(30, 20, 1);
    m.button = b;
    m.pressed = down;
    Mouse(m)
}
fn history(t: &mut Checks) {
    let mut e = enter();
    let original = folder(&e).back.front().unwrap();
    t.ok(
        9496,
        original.0 == Path::new(ROOT)
            && original.1 == Path::new("/w/proj/main.hs")
            && folder(&e).forward.is_empty(),
    );
    t.ok(9497, start().doc().id != gfx(40, 120).doc().id);
    e.folder_ready(DOCS.into(), docs(), Visit::Refresh);
    t.eq(9498, folder(&e).back.len(), 1);
    let fx = act(&mut e, Action::Back);
    t.ok(
        9499,
        requested(&fx, ROOT) && folder(&e).back[0].1 == Path::new("/w/proj/main.hs"),
    );
    land(&mut e, fx);
    t.eq(9500, name(folder(&e)), "main.hs");
    t.ok(
        9501,
        folder(&e)
            .forward
            .front()
            .is_some_and(|v| v.0 == Path::new(DOCS))
            && folder(&e).back.is_empty(),
    );
    let fx = act(&mut e, Action::Forward);
    t.ok(
        9502,
        requested(&fx, DOCS) && land(&mut e, fx) && folder(&e).back.len() == 1,
    );
    let mut e = enter();
    e.folder_ready(ROOT.into(), files(), Visit::Push);
    get(&mut e).reveal(Path::new("/w/proj/README.md"));
    e.folder_ready("/w/proj/src".into(), vec![], Visit::Push);
    t.eq(
        9503,
        folder(&e)
            .back
            .iter()
            .map(|(p, _)| p.as_path())
            .collect::<Vec<_>>(),
        [ROOT, DOCS, ROOT].map(Path::new),
    );
    let mut e = selected();
    let fx = e.update(Enter);
    t.ok(
        9505,
        matches!(fx.as_slice(),[Effect::Open(path)] if path==Path::new("/w/proj/main.hs"))
            && e.folder_history().0,
    );
    let mut e = loaded();
    e.update(Nav(N::Left, ALT));
    t.ok(
        9506,
        e.doc()
            .folder
            .as_ref()
            .is_some_and(|f| f.dir == Path::new(ROOT) && name(f) == "main.hs")
            && e.doc().path.is_none(),
    );
    e.update(Nav(N::Right, ALT));
    t.eq(
        9507,
        e.doc().path.as_deref(),
        Some(Path::new("/w/proj/main.hs")),
    );
    let mut e = loaded();
    let index = e.docs.iter().position(|d| d.folder.is_some()).unwrap();
    e.switch(index);
    e.update(Ctrl('w'));
    let fx = e.update(Nav(N::Left, ALT));
    t.ok(9509, e.doc().folder.is_some() && requested(&fx, ROOT));
    let mut e = enter();
    get(&mut e).entries.clear();
    t.ok(
        9512,
        folder(&e)
            .back
            .front()
            .is_some_and(|v| v.0 == Path::new(ROOT) && v.1 == Path::new("/w/proj/main.hs")),
    );
    let mut e = enter();
    let h = folder(&e).header(e.layout());
    let nav = h.nav.unwrap();
    let fx = e.update(Mouse(press(nav.x + 1, nav.y, 1)));
    t.ok(9513, requested(&fx, ROOT));
    land(&mut e, fx);
    t.ok(
        9514,
        requested(&e.update(Mouse(press(nav.x + 4, nav.y, 1))), DOCS),
    );
    let mut e = enter();
    let fx = e.update(button(Button::Back, true));
    t.ok(9515, requested(&fx, ROOT));
    land(&mut e, fx);
    t.ok(
        9516,
        requested(&e.update(button(Button::Forward, true)), DOCS),
    );
    let mut e = enter();
    t.ok(
        9517,
        e.update(button(Button::Back, false)).is_empty() && folder(&e).dir == Path::new(DOCS),
    );
    t.ok(9518, requested(&enter().update(Nav(N::Left, ALT)), ROOT));
    let mut e = enter();
    e.open_find(false);
    t.ok(
        9519,
        e.update(button(Button::Back, true)).is_empty() && folder(&e).dir == Path::new(DOCS),
    );
    let e = enter();
    let s = screen(&e);
    let row = s.line_text(nav.y);
    t.eq(
        9520,
        row.chars().skip(nav.x).take(6).collect::<String>(),
        "[‹][›]",
    );
    let c = &folder(&e).crumbs(e.layout())[0];
    t.eq(
        9521,
        row.chars().nth(c.0 + width::cells(&c.1) + 1),
        Some('›'),
    );
    let mut e = loaded();
    e.update(button(Button::Back, true));
    t.ok(9522, e.doc().folder.is_some());
}
fn path_field(t: &mut Checks) {
    let mut e = opened("");
    t.eq(9523, text(&e), "~/proj/");
    t.ok(
        9524,
        e.menu_items(2).iter().any(|v| {
            v.action == menu::Action::Folder(Action::Location) && v.label == "Go to Folder…"
        }),
    );
    e.update(Esc);
    t.ok(9525, folder(&e).location.is_none());
    let h = folder(&e).header(e.layout());
    let last = folder(&e).crumbs(e.layout()).pop().unwrap();
    click(&mut e, last.0 + width::cells(&last.1) + 5, h.path.y, 1);
    t.eq(9526, text(&e), "~/proj/");
    let mut e = opened("s");
    let fx = e.update(Tab);
    t.ok(9527,matches!(fx.as_slice(),[Effect::Inspect(Request::Complete{dir,fragment,..})] if dir==Path::new(ROOT)&&fragment=="s")&&field(&e).pending);
    e.path_candidates(abc("s"));
    t.ok(
        9528,
        text(&e) == "~/proj/s"
            && field(&e).matches.total == 3
            && field(&e).note.contains("Tab again"),
    );
    t.ok(
        9529,
        e.update(Tab).is_empty()
            && field(&e).open
            && list(&field(&e).matches) == ["scripts", "setup.py", "src"]
            && field(&e).selected.is_none(),
    );
    let r = field(&e).popup(e.layout()).unwrap();
    let planned = crate::render::original_frames::tiles(&e);
    t.ok(
        9532,
        r.h == 3
            && planned.iter().all(|(_, _, q)| {
                q.x >= r.x + r.w || r.x >= q.x + q.w || q.y >= r.y + r.h || r.y >= q.y + q.h
            }),
    );
    e.update(Tab);
    let first = text(&e) == "~/proj/scripts/";
    e.update(Tab);
    let second = text(&e) == "~/proj/setup.py";
    keys(&mut e, [BackTab, BackTab]);
    t.ok(9530, first && second && text(&e) == "~/proj/src/");
    e.update(Tab);
    e.update(Esc);
    let keep = text(&e) == "~/proj/scripts/" && !field(&e).open;
    e.update(Esc);
    t.ok(9531, keep && folder(&e).location.is_none());
    let mut e = opened("sr");
    e.update(Tab);
    e.path_candidates(abc("sr"));
    t.eq(9533, text(&e), "~/proj/src/");
    e.update(Backspace);
    e.update(Tab);
    // The original disjunction checks only that the field still exists.
    // It does not assert how many listing requests were emitted.
    t.ok(9535, folder(&e).location.is_some());
    let mut e = opened("sr");
    e.update(Tab);
    e.path_error("Cannot read /w/proj: permission denied".into());
    t.ok(
        9536,
        text(&e) == "~/proj/sr" && field(&e).note.contains("permission denied"),
    );
    let mut e = opened("");
    keys(&mut e, (0..7).map(|_| Backspace));
    keys(&mut e, [Char('~'), Tab]);
    t.eq(9537, text(&e), "~/");
    let mut e = opened("");
    keys(&mut e, [Ctrl('u'), Paste("docs\n".into())]);
    t.eq(9538, text(&e), "docs");
    let s = screen(&e);
    t.eq(
        9547,
        s.line_text(h.path.y)
            .chars()
            .skip(h.path.x)
            .take(4)
            .collect::<String>(),
        "docs",
    );
    t.eq(9548, s.cursor, Some((h.path.y, h.path.x + 4)));
    t.ok(9539,matches!(e.update(Enter).as_slice(),[Effect::Inspect(Request::Visit(p))] if p==Path::new(DOCS))&&field(&e).pending);
    e.path_error("No such file or folder: /w/proj/docs".into());
    t.ok(
        9544,
        text(&e) == "docs" && e.status.contains("No such") && !field(&e).pending,
    );
    e.update(Ctrl('u'));
    t.ok(
        9546,
        e.update(Enter).is_empty() && !field(&e).note.is_empty(),
    );
    let mut e = opened("");
    keys(&mut e, [Ctrl('u'), Paste("日本/".repeat(40))]);
    t.ok(
        9549,
        screen(&e)
            .cursor
            .is_some_and(|(_, x)| (h.path.x..=h.path.x + h.path.w).contains(&x)),
    );
    let has = |e: &Editor, s: &str| test_hints(e).iter().any(|(_, l, _)| l == s);
    t.ok(9550, has(&e, "Complete") && has(&e, "Go"));
    t.ok(9551, has(&start(), "Path"));
    let mut e = opened("s");
    e.update(Tab);
    e.path_candidates(abc("s"));
    e.update(Tab);
    e.update(Mouse(press(r.x + 1, r.y + 2, 1)));
    t.ok(9552, text(&e) == "~/proj/src/" && !field(&e).open);
    let mut e = opened("");
    e.update(Mouse(press(3, 7, 1)));
    t.ok(9553, folder(&e).location.is_none());
}
