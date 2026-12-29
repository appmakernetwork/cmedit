//! DirViewSpec. Use the same directory as the navigation suite and drive
//! the view through editor events. Install returned listings synchronously.
use super::{
    Checks,
    editor::{keys, screen},
    panel::{NONE, press},
};
use crate::{
    editor::{Editor, Effect},
    folder::{
        Action, Entry, Folder, Visit,
        header::{Header, Hit},
        original_dir_sort::{ROOT, act, entry, folder, get, gfx, many, model, name, names, view},
    },
    icons::Icon,
    input::{
        Button,
        Key::{self, *},
        Nav as N,
    },
    width,
};
use std::path::Path;
const DOCS: &str = "/w/proj/docs";
const MAIN: &str = "/w/proj/main.hs";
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
pub(crate) fn shown() -> Editor {
    view(files())
}
fn data(t: &mut Checks) {
    let mut f = model(files());
    t.eq(
        8939,
        names(&f),
        ["..", "docs", "src", "main.hs", "photo.JPG", "README.md"],
    );
    let mut e = shown();
    let fx = act(&mut e, Action::Hidden);
    if let [Effect::Folder(p, v)] = fx.as_slice() {
        e.folder_ready(p.clone(), files(), v.clone())
    }
    t.ok(
        8940,
        !names(&f).contains(&".hidden")
            && folder(&e).entries.len() == 7
            && names(folder(&e)).contains(&".hidden"),
    );
    t.eq(
        8941,
        f.entries.iter().map(|e| e.icon).collect::<Vec<_>>(),
        [
            Icon::FolderUp,
            Icon::Folder,
            Icon::Folder,
            Icon::Haskell,
            Icon::Image,
            Icon::Markdown,
        ],
    );
    let mut root = Folder::new("/".into());
    root.install(
        "/".into(),
        vec![Entry::new("/etc".into(), true, 0, 0)],
        Visit::Open,
    );
    t.eq(8942, names(&root), ["etc"]);
    let mut e = shown();
    e.folder_ready("/elsewhere".into(), files(), Visit::Refresh);
    t.eq(8943, folder(&e).dir.as_path(), Path::new(ROOT));
    f.select(3, false, false);
    let mut es = files();
    es.insert(0, entry("aaa", false, 1));
    f.install(ROOT.into(), es, Visit::Refresh);
    t.eq(8944, name(&f), "main.hs");
    f.install(ROOT.into(), files(), Visit::Select("/w/proj/src".into()));
    t.eq(8945, name(&f), "src");
    let mut e = shown();
    e.update(Char('r'));
    let readme = name(folder(&e)) == "README.md";
    let mut e = shown();
    get(&mut e).select(1, false, false);
    e.update(Char('D'));
    t.ok(8946, readme && name(folder(&e)) == "docs");
    let mut e = shown();
    keys(&mut e, (0..20).map(|_| Char('+')));
    let max = folder(&e).zoom;
    keys(&mut e, (0..20).map(|_| Char('-')));
    t.eq(8947, (max, folder(&e).zoom), (4, 0));
    // The reference caps at model installation. Rust's driver separately
    // limits read_dir, so this probes the model boundary and its notice.
    let e = view(many(20_005));
    t.ok(
        8948,
        folder(&e).entries.len() == 20_001 && super::editor::lines(&e).join(" ").contains("20,000"),
    );
}
fn geometry(t: &mut Checks) {
    let base = shown();
    let layout = |left, w| {
        let mut l = base.layout();
        l.top = 1;
        l.left = left;
        l.view.width = w;
        l.view.height = 30;
        l.terminal_top = 31;
        l
    };
    let f = folder(&base);
    let g = f.grid(layout(0, 100), Some((10, 20)));
    t.ok(
        8949,
        g.cols * g.w <= 100 && g.cols >= 2 && g.y == 3 && g.y + g.rows * g.h <= 31,
    );
    t.ok(8950, g.iw * 10 >= 96 && g.ih * 20 >= 96);
    t.ok(
        8951,
        (0..g.rows * g.cols).all(|i| {
            g.rect(0, i)
                .is_some_and(|r| g.at(0, 100, r.x + 1, r.y + 1) == Some(i))
        }),
    );
    t.ok(
        8952,
        g.at(0, 1, g.x + g.w + 1, g.y).is_none() && g.at(0, 100, 3, g.y - 1).is_none(),
    );
    let mut list = model(many(100));
    list.select(99, false, false);
    list.ensure(g);
    t.ok(
        8953,
        list.top * g.cols <= 99 && 99 < (list.top + g.rows) * g.cols,
    );
    t.ok(8954, f.grid(layout(0, 80), None).cols >= 1);
    let h = Header::new(layout(5, 100));
    let q = h.search.unwrap();
    let z = h.zoom.unwrap();
    t.ok(8955, h.path.x < q.x && q.x + q.w < z.x && z.x + z.w == 105);
    t.ok(
        8956,
        Header::new(layout(0, 32)).zoom.is_none() && Header::new(layout(0, 20)).search.is_none(),
    );
    let mut f = Folder::new("/home/ben/work/cmedit".into());
    f.home = Some("/home/ben".into());
    let cs = f.crumbs(layout(5, 100));
    t.eq(
        8957,
        cs.iter()
            .map(|(_, s, p)| (s.as_str(), p.to_str().unwrap()))
            .collect::<Vec<_>>(),
        [
            ("~", "/home/ben"),
            ("work", "/home/ben/work"),
            ("cmedit", "/home/ben/work/cmedit"),
        ],
    );
    f.dir = "/usr/share".into();
    let root = f.crumbs(layout(5, 100));
    t.eq(
        8958,
        root.iter().map(|(_, s, _)| s.as_str()).collect::<Vec<_>>(),
        ["/", "usr", "share"],
    );
    let deep = "/a/bbbbbbbbbb/cccccccccc/dddddddddd/eeeeeeeeee/ffff";
    let narrow = (1..=150)
        .map(|w| layout(0, w))
        .find(|&l| Header::new(l).path.w == 30)
        .unwrap();
    let cut = Folder::new(deep.into()).crumbs(narrow);
    let ell = cut.iter().find(|(_, s, _)| s == "…");
    t.ok(
        8959,
        cut.last().is_some_and(|(_, s, _)| s == "ffff")
            && ell.is_some()
            && cut.iter().map(|(_, s, _)| width::cells(s)).sum::<usize>()
                + 3 * cut.len().saturating_sub(1)
                <= 30,
    );
    t.ok(
        8960,
        ell.is_some_and(|(_, _, p)| Path::new(deep).starts_with(p) && p.as_os_str().len() > 2),
    );
    let x = cs[0].0;
    t.ok(
        8961,
        h.hit(x, &cs) == Hit::Crumb(0)
            && h.hit(x + 4, &cs) == Hit::Crumb(1)
            && !matches!(h.hit(x + 2, &cs), Hit::Crumb(_)),
    );
}
fn open(e: &mut Editor, fx: &[Effect], s: &str, list: Vec<Entry>) -> bool {
    let [Effect::Folder(p, v)] = fx else {
        return false;
    };
    if p != Path::new(s) {
        return false;
    }
    e.folder_ready(p.clone(), list, v.clone());
    if *v == Visit::Startup {
        e.docs
            .iter()
            .any(|d| d.folder.as_ref().is_some_and(|f| f.dir == p.as_path()))
    } else {
        folder(e).dir == p.as_path()
    }
}
fn lifecycle(t: &mut Checks) {
    let mut e = gfx(40, 120);
    e.root = ROOT.into();
    let fx = act(&mut e, Action::View);
    t.ok(
        8962,
        open(&mut e, &fx, ROOT, files()) && e.docs.len() == 1 && e.doc().path.is_none(),
    );
    t.eq(8963, shown().doc().name(), "proj/");
    let away = || {
        let mut e = shown();
        e.update(Ctrl('n'));
        e
    };
    let mut e = away();
    e.folder_ready(ROOT.into(), files(), Visit::Open);
    t.ok(8964, e.docs.len() == 2 && e.doc().folder.is_some());
    let mut e = shown();
    e.update(Nav(N::Right, NONE));
    let fx = e.update(Enter);
    t.ok(8965, open(&mut e, &fx, DOCS, vec![]));
    t.ok(
        8966,
        fx == [Effect::Folder(DOCS.into(), Visit::Push)] && e.explorer.panel.is_none(),
    );
    let mut e = shown();
    keys(&mut e, (0..3).map(|_| Nav(N::Right, NONE)));
    t.ok(
        8967,
        name(folder(&e)) == "main.hs" && e.update(Enter) == [Effect::Open(MAIN.into())],
    );
    let mut e = shown();
    let fx = e.update(Backspace);
    t.ok(
        8968,
        open(&mut e, &fx, "/w", vec![Entry::new(ROOT.into(), true, 0, 0)])
            && name(folder(&e)) == "proj",
    );
    let mut e = away();
    e.switch(0);
    t.ok(
        8969,
        e.doc()
            .folder
            .as_ref()
            .is_some_and(|f| f.dir == Path::new(ROOT) && name(f) == ".."),
    );
    let mut e = away();
    e.folder_ready(ROOT.into(), vec![entry("src", true, 0)], Visit::Refresh);
    e.switch(0);
    t.ok(
        8970,
        e.doc()
            .folder
            .as_ref()
            .is_some_and(|f| names(f) == ["..", "src"]),
    );
}
fn key_tests(t: &mut Checks) {
    let after = |key: Key| {
        let mut e = shown();
        e.update(key);
        e
    };
    let g = shown().grid().unwrap();
    t.ok(
        8972,
        name(folder(&after(Nav(N::Right, NONE)))) == "docs"
            && folder(&after(Nav(N::Down, NONE))).selected == 5.min(g.cols),
    );
    let mut e = after(Nav(N::End, NONE));
    let end = name(folder(&e)) == "README.md";
    e.update(Nav(N::Home, NONE));
    t.ok(8973, end && name(folder(&e)) == "..");
    t.ok(8974, folder(&after(Char('.'))).hidden);
    t.ok(
        8975,
        folder(&after(Char('+'))).zoom == 3 && folder(&after(Char('-'))).zoom == 1,
    );
    t.eq(8976, name(folder(&after(Char('m')))), "main.hs");
    let mut e = shown();
    keys(
        &mut e,
        [Nav(N::Delete, NONE), Enter, Tab]
            .into_iter()
            .chain("hello".chars().rev().map(Char)),
    );
    t.ok(8977, !e.doc().modified());
    let tile = g.rect(0, 1).unwrap();
    let m = |n| Mouse(press(tile.x + 2, tile.y + 1, n));
    let mut e = shown();
    let fx = e.update(m(1));
    t.ok(
        8978,
        folder(&e).dir == Path::new(ROOT) && folder(&e).selected == 1 && fx.is_empty(),
    );
    let fx = e.update(m(2));
    t.ok(8979, open(&mut e, &fx, DOCS, vec![]));
    let mut wheel = press(10, 10, 1);
    wheel.button = Button::WheelDown;
    t.eq(8980, folder(&after(Mouse(wheel))).top, 0);
    let mut e = shown();
    let l = e.layout();
    let x = folder(&e).header(l).path.x;
    let fx = e.update(Mouse(press(x, l.top, 1)));
    t.ok(
        8981,
        open(&mut e, &fx, "/", vec![Entry::new("/w".into(), true, 0, 0)])
            && name(folder(&e)) == "w",
    );
    t.ok(8982, screen(&shown()).cursor.is_none());
}
pub(super) fn run(t: &mut Checks) {
    data(t);
    geometry(t);
    lifecycle(t);
    key_tests(t);
    guard(t);
    search(t);
    context(t);
    startup(t);
    render(t);
    multi(t);
    snapshots(t);
    mark_rules(t);
    sync(t);
    deletes(t);
}

use crate::{
    browser::Operation,
    caps::Caps,
    folder::original_dir_sort::right,
    menu,
    render::original_frames::{popup, tiles},
    workspace::Discovery,
};
fn menu_items(e: &Editor) -> Vec<menu::Action> {
    (0..=6)
        .flat_map(|i| e.menu_items(i))
        .map(|i| i.action)
        .collect()
}
fn guard(t: &mut Checks) {
    let refused = |k| {
        let mut e = shown();
        let effects = e.action(menu::Action::Key(k));
        !effects
            .iter()
            .any(|f| matches!(f, Effect::Save(..) | Effect::Batch(_)))
            && e.doc().folder.is_some()
            && !e.doc().modified()
    };
    let mut e = shown();
    e.update(Ctrl('v'));
    t.ok(
        8983,
        [
            Ctrl('s'),
            CtrlShift('s'),
            Ctrl('z'),
            Ctrl('v'),
            Ctrl('a'),
            Ctrl('d'),
        ]
        .into_iter()
        .all(refused)
            && !e.doc().modified(),
    );
    let acts = menu_items(&shown());
    t.ok(
        8984,
        [Ctrl('s'), Ctrl('z'), Ctrl('r'), Function(12, NONE)]
            .into_iter()
            .all(|k| !acts.contains(&menu::Action::Key(k)))
            && acts.contains(&menu::Action::Folder(Action::Location)),
    );
    let can = |e: &Editor| menu_items(e).contains(&menu::Action::Folder(Action::View));
    t.ok(
        8985,
        can(&gfx(40, 120)) && !can(&Editor::new(40, 120, Default::default())),
    );
    let mut e = shown();
    let fx = e.action(menu::Action::Key(Ctrl('c')));
    t.ok(8986, fx.contains(&Effect::Copy) && e.clipboard == ROOT);
}
fn search(t: &mut Checks) {
    let mut e = shown();
    e.update(Char('/'));
    t.ok(
        8987,
        folder(&e).search.as_ref().is_some_and(|s| {
            s.picker.root == Path::new(ROOT) && s.picker.walking && s.generation != 0
        }),
    );
    let batch =
        |names: &[&str]| Discovery::Files(names.iter().map(|s| Path::new(ROOT).join(s)).collect());
    let find = || {
        let mut e = shown();
        e.update(Char('/'));
        get(&mut e).search_batch(batch(&["src/Main.hs", "docs/manual.md", "src/Util.hs"]));
        keys(&mut e, "util".chars().map(Char));
        e
    };
    let mut e = find();
    t.eq(8988, names(folder(&e)), ["Util.hs"]);
    t.ok(
        8989,
        e.update(Enter)
            .contains(&Effect::Open("/w/proj/src/Util.hs".into())),
    );
    let mut e = find();
    get(&mut e).search_batch(batch(&["lib/UtilX.hs"]));
    t.eq(8990, folder(&e).entries.len(), 2);
    let mut e = find();
    e.update(Esc);
    t.ok(
        8992,
        folder(&e).search.is_none() && names(folder(&e)) == names(folder(&shown())),
    );
    let mut e = shown();
    e.update(Ctrl('f'));
    t.ok(8993, folder(&e).search.is_some());
}
pub(crate) fn on_file() -> Editor {
    let mut e = shown();
    keys(&mut e, (0..3).map(|_| Nav(N::Right, NONE)));
    let r = e.grid().unwrap().rect(0, 3).unwrap();
    right(&mut e, r.x + 2, r.y + 1);
    e
}
fn has(e: &Editor, labels: &[&str]) -> bool {
    e.menu
        .as_ref()
        .is_some_and(|m| labels.iter().all(|s| m.items.iter().any(|i| i.label == *s)))
}
fn choose(e: &mut Editor, a: Action) -> Vec<Effect> {
    let Some(m) = e.menu.as_mut() else {
        return vec![];
    };
    let Some(i) = m
        .items
        .iter()
        .position(|i| i.action == menu::Action::Folder(a))
    else {
        return vec![];
    };
    m.selected = i;
    e.update(Enter)
}
pub(crate) fn ops(fx: &[Effect]) -> Vec<Operation> {
    fx.iter()
        .flat_map(|f| match f {
            Effect::FileOp(op) => std::slice::from_ref(op),
            Effect::FileBatch(xs) => xs.as_slice(),
            _ => &[],
        })
        .cloned()
        .collect()
}
fn context(t: &mut Checks) {
    let mut e = on_file();
    t.ok(
        8994,
        has(
            &e,
            &["Open", "Rename…", "Duplicate", "Delete…", "Copy Path"],
        ),
    );
    choose(&mut e, Action::Rename);
    t.ok(
        8995,
        folder(&e)
            .naming
            .as_ref()
            .is_some_and(|n| n.text == "main.hs" && n.selected() == "main")
            && e.dialog.is_none(),
    );
    let mut e = on_file();
    choose(&mut e, Action::Delete);
    e.update(Nav(N::Left, NONE));
    t.eq(
        8996,
        ops(&e.update(Enter)),
        [Operation::Delete(MAIN.into())],
    );
    let mut e = shown();
    let l = e.layout();
    right(&mut e, l.left + 3, l.top + l.view.height - 1);
    t.ok(8997, has(&e, &["Refresh", "Show Hidden Files"]));
    choose(&mut e, Action::New(false));
    keys(&mut e, "new".chars().map(Char));
    t.eq(
        8998,
        ops(&e.update(Enter)),
        [Operation::New("/w/proj/new.txt".into(), false)],
    );
}
fn startup(t: &mut Checks) {
    let resolve = |e: &mut Editor| {
        e.explorer.offer = Some(ROOT.into());
        let fx = e.offer_folder();
        open(e, &fx, ROOT, files())
    };
    let mut e = gfx(40, 120);
    t.ok(8999, resolve(&mut e) && e.explorer.offer.is_none());
    let mut e = Editor::new(40, 120, Default::default());
    t.ok(
        9000,
        !resolve(&mut e) && e.explorer.offer.is_none() && e.doc().folder.is_none(),
    );
    let mut e = gfx(40, 120);
    e.caps = Caps::window((10, 20));
    e.config.graphics = true;
    t.ok(9001, resolve(&mut e) && !tiles(&e).is_empty());
    let mut e = gfx(40, 120);
    e.config.folder_view = false;
    t.ok(9002, !resolve(&mut e) && e.doc().folder.is_none());
    let mut e = gfx(40, 120);
    e.update(Char('x'));
    resolve(&mut e);
    t.ok(
        9003,
        e.doc().folder.is_none()
            && e.docs.len() == 2
            && e.doc().modified()
            && e.docs[0]
                .folder
                .as_ref()
                .is_some_and(|f| f.dir == Path::new(ROOT)),
    );
}
fn text(e: &Editor) -> String {
    super::editor::lines(e).join("\n")
}
fn render(t: &mut Checks) {
    let e = shown();
    let txt = text(&e);
    t.ok(9004, txt.contains("proj") && txt.contains("Search"));
    let mut term = shown();
    term.config.folder_font = false;
    let s = text(&term);
    t.ok(
        9005,
        ["docs", "main.hs", "README.md"]
            .iter()
            .all(|n| s.contains(n)),
    );
    t.ok(
        9006,
        (1..=5).all(|i| tiles(&e).iter().any(|(j, label, _)| i == *j && *label))
            && !txt.contains("main.hs"),
    );
    let mut bar = shown();
    bar.update(Function(10, NONE));
    t.ok(9007, !tiles(&e).is_empty() && tiles(&bar) == tiles(&e));
    bar.update(Nav(N::Down, NONE));
    let menu_txt = text(&bar);
    t.ok(
        9008,
        !tiles(&bar).is_empty() && tiles(&bar) != tiles(&e) && !menu_txt.contains("README.md"),
    );
    let mut picker = shown();
    picker.update(Ctrl('p'));
    let q = text(&picker);
    t.ok(9009, tiles(&picker).is_empty() && q.contains("main.hs"));
    t.ok(9010, txt.contains("2 folders, 3 files"));
    t.ok(9011, !tiles(&e).is_empty() && !txt.contains(['▰', '■']));
    let icons = |s: &str| s.contains(['▰', '■', '▲']);
    t.ok(
        9012,
        !tiles(&bar).is_empty() && icons(&menu_txt) && tiles(&picker).is_empty() && icons(&q),
    );
    let mut e = shown();
    e.caps = Caps::default();
    e.caps.receive("[?1;2;4c");
    t.ok(9013, tiles(&e).is_empty());
    let mut e = shown();
    e.caps = Caps::window((10, 20));
    e.config.graphics = true;
    let graphical = tiles(&e).iter().any(|(_, label, _)| *label);
    e.config.graphics = false;
    t.ok(
        9014,
        graphical && tiles(&e).is_empty() && text(&e).contains("main.hs"),
    );
    e.config.graphics = true;
    e.update(Ctrl('f'));
    t.ok(9015, folder(&e).search.is_some());
    let status = |e: &Editor| screen(e).line_text(e.rows - 2);
    let mut e = shown();
    let s = status(&e);
    t.ok(
        9017,
        s.contains("FOLDER") && !s.contains("Ln ") && !s.contains("UTF-8"),
    );
    e.update(Char('m'));
    let s = status(&e);
    t.ok(9018, s.contains("Haskell") && s.contains('/'));
    for (id, n, w, want) in [
        (9019, "dist-ghc-test-o0", 13, ["dist-ghc-", "test-o0"]),
        (9020, "CONTRIBUTING.md", 13, ["CONTRIBUTING", ".md"]),
        (9021, "abcdefghij", 6, ["abcdef", "ghij"]),
        (9022, "notes.md", 13, ["notes.md", ""]),
    ] {
        t.eq(id, entry(n, false, 0).cell_labels(Path::new(ROOT), w), want);
    }
    t.ok(9026, !popup(&shown()) && shown().menu.is_none());
    let mut e = on_file();
    t.ok(9027, !tiles(&e).is_empty() && popup(&e));
    let s = text(&e);
    t.ok(
        9028,
        !s.contains(['▰', '■', '┌']) && !s.contains("main.hs") && !s.contains("Duplicate"),
    );
    e.caps = Caps::default();
    t.ok(
        9029,
        tiles(&e).is_empty() && !popup(&e) && text(&e).contains("Duplicate"),
    );
    let mut e = on_file();
    e.config.folder_font = false;
    t.ok(
        9030,
        !tiles(&e).is_empty()
            && !popup(&e)
            && tiles(&e) != tiles(&term)
            && text(&e).contains("Duplicate"),
    );
    let mut e = on_file();
    let active = popup(&e) && !tiles(&e).is_empty();
    e.caps = Caps::default();
    e.caps.receive("[?1;2;4c");
    t.ok(9031, active && !popup(&e) && tiles(&e).is_empty());
}

use super::panel::{CTRL, SHIFT};
use crate::input::Mods;
const PHOTO: &str = "/w/proj/photo.JPG";
fn tile(e: &mut Editor, i: usize, mods: Mods) {
    let r = e.grid().unwrap().rect(folder(e).top, i).unwrap();
    let mut m = press(r.x + 2, r.y + 1, 1);
    m.mods = mods;
    e.update(Mouse(m));
    m.pressed = false;
    e.update(Mouse(m));
}
pub(crate) fn select(indices: &[usize]) -> Editor {
    let mut e = shown();
    for (n, i) in indices.iter().enumerate() {
        tile(&mut e, *i, if n == 0 { NONE } else { CTRL });
    }
    e
}
fn marks(e: &Editor) -> Vec<usize> {
    folder(e).marks.iter().copied().collect()
}
fn marked() -> Editor {
    select(&[3, 4])
}
fn popup_marked(i: usize) -> Editor {
    let mut e = marked();
    let r = e.grid().unwrap().rect(0, i).unwrap();
    right(&mut e, r.x + 2, r.y + 1);
    e
}
fn batch(names: &[&str]) -> Discovery {
    Discovery::Files(names.iter().map(|s| Path::new(ROOT).join(s)).collect())
}
fn multi(t: &mut Checks) {
    t.eq(9074, marks(&marked()), [3, 4]);
    let mut e = marked();
    tile(&mut e, 3, CTRL);
    t.ok(
        9075,
        marks(&e).is_empty() && name(folder(&e)) == "photo.JPG",
    );
    let unmarked = e;
    let mut e = marked();
    tile(&mut e, 0, CTRL);
    t.ok(9076, marks(&e) == [3, 4] && folder(&e).selected == 4);
    let mut e = select(&[3]);
    let mut step = |n| {
        e.update(Nav(n, SHIFT));
        marks(&e)
    };
    let seq = [step(N::Right), step(N::Right), step(N::Left)];
    let mut e = select(&[3]);
    e.update(Nav(N::Home, SHIFT));
    t.ok(
        9077,
        seq == [vec![3, 4], vec![3, 4, 5], vec![3, 4]] && marks(&e) == [1, 2, 3],
    );
    let mut e = select(&[3]);
    tile(&mut e, 5, SHIFT);
    t.eq(9078, marks(&e), [3, 4, 5]);
    let mut e = shown();
    e.update(Ctrl('a'));
    let mut other = shown();
    other.action(menu::Action::Key(Ctrl('a')));
    t.ok(
        9079,
        [e, other].iter().all(|e| {
            marks(e) == [1, 2, 3, 4, 5] && e.doc().anchor.is_none() && !e.doc().modified()
        }),
    );
    let mut e = shown();
    e.update(Char('/'));
    get(&mut e).search_batch(batch(&["main.hs", "README.md"]));
    keys(&mut e, [Nav(N::Down, NONE), Ctrl('a')]);
    let marked_before = !marks(&e).is_empty();
    e.update(Esc);
    let closed = marks(&e).is_empty() && folder(&e).search.is_some();
    e.update(Esc);
    t.ok(9080, marked_before && closed && folder(&e).search.is_none());
    let mut e = marked();
    tile(&mut e, 5, NONE);
    t.ok(
        9081,
        marks(&e).is_empty() && name(folder(&e)) == "README.md",
    );
    let refresh = |mut e: Editor| {
        let mut list = files();
        list.retain(|v| v.path != Path::new(PHOTO));
        list.push(entry("extra.txt", false, 10));
        e.folder_ready(ROOT.into(), list, Visit::Refresh);
        e
    };
    let three = refresh(select(&[3, 4, 5]));
    let two = refresh(marked());
    t.ok(
        9082,
        marks(&three).len() == 2
            && folder(&three)
                .paths()
                .iter()
                .all(|p| p == Path::new(MAIN) || p == Path::new("/w/proj/README.md"))
            && marks(&two).is_empty()
            && name(folder(&two)) == "main.hs",
    );
    let status = |e: &Editor| screen(e).line_text(e.rows - 2);
    t.ok(
        9083,
        status(&marked()).contains("2 selected")
            && status(&select(&[3, 4, 5])).contains("3 selected")
            && !status(&select(&[3])).contains("selected")
            && !status(&unmarked).contains("selected"),
    );
    let mut e = popup_marked(3);
    let other = popup_marked(5);
    t.ok(
        9084,
        marks(&e) == [3, 4] && marks(&other).is_empty() && name(folder(&other)) == "README.md",
    );
    t.ok(
        9085,
        has(&e, &["Open", "Delete…", "Copy Path", "Copy Relative Path"])
            && !has(&e, &["Rename…"])
            && !has(&e, &["Duplicate"])
            && popup(&e),
    );
    let mut m = marked();
    let fx = m.action(menu::Action::Key(Ctrl('c')));
    t.ok(
        9086,
        fx.contains(&Effect::Copy) && m.clipboard == format!("{MAIN}\n{PHOTO}"),
    );
    let fx = choose(&mut e, Action::Path(true));
    t.ok(
        9087,
        fx.contains(&Effect::Copy) && e.clipboard == "main.hs\nphoto.JPG",
    );
    let mut e = select(&[3, 4, 1]);
    let r = e.grid().unwrap().rect(0, 3).unwrap();
    right(&mut e, r.x + 2, r.y + 1);
    t.eq(
        9088,
        e.update(Enter),
        [Effect::Open(MAIN.into()), Effect::Open(PHOTO.into())],
    );
}
fn prompt(i: &[usize]) -> Editor {
    let mut e = select(i);
    e.update(Nav(N::Delete, NONE));
    e
}
fn confirm(e: &mut Editor) -> Vec<Operation> {
    e.update(Nav(N::Left, NONE));
    ops(&e.update(Enter))
}
pub(crate) fn explorer(mut e: Editor) -> Editor {
    use crate::browser::{Entry, Target};
    let listing = files()
        .into_iter()
        .map(|f| Entry {
            bytes: f.bytes,
            dir: f.dir(),
            path: f.path,
        })
        .collect();
    e.listed(Target::Explorer, ROOT.into(), listing, true);
    e
}
fn snapshots(t: &mut Checks) {
    let mut e = prompt(&[3, 4]);
    let msg = |e: &Editor| {
        e.dialog
            .as_ref()
            .map(|d| d.message.clone())
            .unwrap_or_default()
    };
    let s = msg(&e);
    t.ok(
        9089,
        ["2", "main.hs", "photo.JPG"].iter().all(|n| s.contains(n)),
    );
    let pair = [
        Operation::Delete(MAIN.into()),
        Operation::Delete(PHOTO.into()),
    ];
    t.ok(9090, confirm(&mut e) == pair && marks(&e).is_empty());
    let mut e = prompt(&[3, 4]);
    get(&mut e).select(5, false, false);
    get(&mut e).select(1, false, true);
    t.ok(9091, confirm(&mut e) == pair && e.dialog.is_none());
    let mut e = prompt(&[3, 4]);
    e.folder_ready(
        ROOT.into(),
        vec![entry("README.md", false, 120)],
        Visit::Refresh,
    );
    t.ok(9092, confirm(&mut e) == pair && e.dialog.is_none());
    let mut e = prompt(&[3, 4]);
    let fx = e.update(Esc);
    t.ok(9093, e.dialog.is_none() && ops(&fx).is_empty());
    let mut e = prompt(&[3]);
    get(&mut e).select(5, false, false);
    t.ok(9094, confirm(&mut e) == pair[..1] && e.dialog.is_none());
    let mut e = explorer(gfx(30, 100));
    e.explorer.focused = true;
    e.explorer.panel.as_mut().unwrap().reveal(Path::new(MAIN));
    e.update(Nav(N::Delete, NONE));
    e.explorer.panel.as_mut().unwrap().step(1, 28);
    t.ok(9095, confirm(&mut e) == pair[..1] && e.dialog.is_none());
    t.ok(9096, msg(&prompt(&[1])).contains("and everything in it"));
    t.ok(
        9097,
        msg(&prompt(&[1, 3])).contains("Delete 2 items, including 1 folder and everything in it?"),
    );
    t.ok(
        9098,
        msg(&prompt(&[1, 3, 2]))
            .contains("Delete 3 items, including 2 folders and everything in them?"),
    );
    t.ok(9099, s.contains("Delete 2 items?") && !s.contains("folder"));
}
fn mark_rules(t: &mut Checks) {
    let search = |paths: &[&str], ch| {
        let mut e = shown();
        e.update(Char('/'));
        get(&mut e).search_batch(batch(paths));
        keys(&mut e, [Char(ch), Nav(N::Down, NONE)]);
        e
    };
    let sub = || search(&["sub/one.hs", "sub/two.hs", "sub/three.hs"], 's');
    let mut e = sub();
    let before = folder(&e).active().map(|f| f.path.clone());
    get(&mut e).search_batch(batch(&["s"]));
    t.ok(
        9105,
        before.is_some() && folder(&e).active().map(|f| f.path.clone()) == before,
    );
    let mut e = sub();
    e.update(Ctrl('a'));
    e.folder_ready(ROOT.into(), files(), Visit::Refresh);
    t.ok(
        9107,
        marks(&e).len() == 3
            && folder(&e)
                .paths()
                .iter()
                .all(|p| p.starts_with("/w/proj/sub")),
    );
    let mut e = search(&["zzzz/yyyy/xxxx/a1.txt", "zzzz/yyyy/xxxx/a2.txt"], 'a');
    e.update(Ctrl('a'));
    let n = marks(&e).len();
    get(&mut e).search_batch(Discovery::Files(
        (1000..1260)
            .map(|i| Path::new(ROOT).join(format!("a{i}")))
            .collect(),
    ));
    t.ok(9108, n == 2 && marks(&e).is_empty());
    let hidden = |e: &mut Editor| {
        let fx = e.update(Char('.'));
        open(e, &fx, ROOT, files());
    };
    let mut e = shown();
    hidden(&mut e);
    e.update(Ctrl('a'));
    let was = folder(&e).paths().iter().any(|p| p.ends_with(".hidden"));
    hidden(&mut e);
    t.ok(
        9109,
        was && marks(&e).len() == 5 && folder(&e).paths().iter().all(|p| !p.ends_with(".hidden")),
    );
    let mut e = shown();
    hidden(&mut e);
    get(&mut e).reveal(Path::new(MAIN));
    if let Some(i) = folder(&e).entries.iter().position(|v| v.name == ".hidden") {
        get(&mut e).select(i, false, true);
    }
    let n = marks(&e).len();
    hidden(&mut e);
    t.ok(
        9110,
        n == 2 && marks(&e).is_empty() && name(folder(&e)) == "main.hs",
    );
    let mut e = shown();
    e.update(Ctrl('a'));
    let all = !marks(&e).is_empty();
    e.update(Char('/'));
    t.ok(9111, all && marks(&e).is_empty());
    let mut e = shown();
    e.update(Ctrl('a'));
    let fx = e.update(Backspace);
    t.ok(
        9112,
        open(&mut e, &fx, "/w", vec![]) && marks(&e).is_empty(),
    );
    let mut e = select(&[3]);
    e.update(Nav(N::Right, SHIFT));
    let n = marks(&e).len();
    e.update(Nav(N::Left, SHIFT));
    t.ok(
        9113,
        n == 2 && marks(&e).is_empty() && name(folder(&e)) == "main.hs",
    );
    let mut e = view(vec![entry("solo.txt", false, 5)]);
    e.update(Ctrl('a'));
    t.ok(9114, marks(&e).is_empty() && name(folder(&e)) == "solo.txt");
    let mut e = select(&[3]);
    keys(&mut e, [Nav(N::Right, SHIFT), Function(2, NONE)]);
    t.ok(
        9115,
        e.dialog.is_none() && e.status.contains("single") && folder(&e).naming.is_none(),
    );
    let many = |n| {
        let mut e = gfx(40, 120);
        e.folder_ready(
            "/w/many".into(),
            (101..101 + n)
                .map(|i| Entry::new(format!("/w/many/f{i}.txt").into(), false, 10, 0))
                .collect(),
            Visit::Open,
        );
        e.update(Ctrl('a'));
        let fx = e.update(Enter);
        (fx, e.status)
    };
    t.eq(
        9124,
        many(20).0,
        (101..=120)
            .map(|i| Effect::Open(format!("/w/many/f{i}.txt").into()))
            .collect::<Vec<_>>(),
    );
    let (fx, status) = many(21);
    t.ok(
        9125,
        fx.is_empty() && status.contains("21") && status.contains("20"),
    );
    let mut e = gfx(40, 120);
    e.loading = Some(("big.png".into(), 0));
    t.eq(9126, e.update(Esc), [Effect::CancelLoad]);
}

fn sync(t: &mut Checks) {
    use crate::browser::{Entry as File, Target};
    let with_tree = || {
        let mut e = explorer(shown());
        e.explorer.focused = false;
        e
    };
    let selected = |e: &Editor| {
        e.explorer
            .panel
            .as_ref()
            .unwrap()
            .node()
            .unwrap()
            .entry
            .path
            .clone()
    };
    let r = with_tree().grid().unwrap().rect(0, 3).unwrap();
    for (id, key, path) in [
        (9063, Mouse(press(r.x + 2, r.y + 1, 1)), MAIN),
        (9064, Nav(N::Right, NONE), DOCS),
        (9065, Char('p'), PHOTO),
        (9066, Nav(N::End, NONE), "/w/proj/README.md"),
    ] {
        let mut e = with_tree();
        let fx = e.update(key);
        t.ok(
            id,
            folder(&e).active_path() == Path::new(path)
                && selected(&e) == Path::new(path)
                && !e.explorer.focused
                && !fx.iter().any(|f| matches!(f, Effect::Folder(..))),
        );
    }
    let mut e = with_tree();
    e.update(Char('/'));
    get(&mut e).search_batch(batch(&["src/deep/inner.hs"]));
    keys(&mut e, "inner".chars().map(Char));
    let fx = e.update(Nav(N::Down, NONE));
    t.ok(
        9067,
        !e.explorer.focused
            && fx.iter().any(
                |f| matches!(f,Effect::List(Target::Explorer,p,_) if p==Path::new("/w/proj/src")),
            ),
    );
    let mut e = with_tree();
    e.update(Ctrl('b'));
    let quiet = (0..3).all(|_| e.update(Nav(N::Down, NONE)).is_empty());
    t.ok(
        9068,
        e.explorer.focused && folder(&e).active_path() == selected(&e) && quiet,
    );
    let mut e = with_tree();
    e.update(Ctrl('b'));
    // The Rust explorer has an extra parent row. Start at docs in both views.
    e.explorer.panel.as_mut().unwrap().reveal(Path::new(DOCS));
    e.update(Nav(N::Down, NONE));
    let fx = e.update(Nav(N::Up, NONE));
    t.ok(
        9069,
        e.explorer.focused
            && selected(&e) == Path::new(DOCS)
            && name(folder(&e)) == "docs"
            && folder(&e).dir == Path::new(ROOT)
            && fx.is_empty(),
    );
    let expand = |e: &mut Editor| {
        e.explorer.panel.as_mut().unwrap().reveal(Path::new(DOCS));
        e.update(Nav(N::Right, NONE));
        e.listed(
            Target::Explorer,
            DOCS.into(),
            ["guide.md", "ref.md"]
                .map(|s| File {
                    path: Path::new(DOCS).join(s),
                    dir: false,
                    bytes: 0,
                })
                .to_vec(),
            false,
        );
    };
    expand(&mut e);
    let fx = e.update(Nav(N::Down, NONE));
    let guide = Path::new(DOCS).join("guide.md");
    t.ok(
        9508,
        fx.iter()
            .any(|f| matches!(f,Effect::Folder(p,_) if p==Path::new(DOCS)))
            && folder(&e).dir == Path::new(DOCS)
            && !e.folder_history().0,
    );
    t.ok(
        9070,
        e.explorer.focused
            && selected(&e) == guide
            && fx == [Effect::Folder(DOCS.into(), Visit::Select(guide))],
    );
    let fx = e.update(Nav(N::Down, NONE));
    let target = Path::new(DOCS).join("ref.md");
    t.ok(
        9071,
        selected(&e) == target && fx.is_empty() && folder(&e).dir == Path::new(DOCS),
    );
    e.folder_ready(
        DOCS.into(),
        ["guide.md", "ref.md"]
            .map(|s| Entry::new(Path::new(DOCS).join(s), false, 50, 0))
            .into(),
        Visit::Refresh,
    );
    t.ok(
        9072,
        e.explorer.focused && folder(&e).active_path() == target,
    );
    let mut e = with_tree();
    keys(&mut e, [Ctrl('n'), Ctrl('b')]);
    expand(&mut e);
    let fx = e.update(Nav(N::Down, NONE));
    t.ok(
        9073,
        e.doc().folder.is_none() && !fx.iter().any(|f| matches!(f, Effect::Folder(..))),
    );
    let mut e = with_tree();
    right(&mut e, 4, 3);
    t.ok(
        9034,
        e.menu.is_some() && !popup(&e) && !tiles(&e).is_empty() && text(&e).contains('┌'),
    );
    let mut e = on_file();
    e.update(Esc);
    e.update(super::panel::TOGGLE);
    let y = e.layout().terminal_top + 2;
    right(&mut e, 10, y);
    t.ok(
        9035,
        e.menu.is_some() && !popup(&e) && !tiles(&e).is_empty() && text(&e).contains('┌'),
    );
    let mut e = shown();
    let before = tiles(&e);
    keys(&mut e, [Function(10, NONE), Nav(N::Down, NONE)]);
    let overlap = |r: crate::dialog::Rect, q: crate::dialog::Rect| {
        r.x < q.x + q.w && q.x < r.x + r.w && r.y < q.y + q.h && q.y < r.y + r.h
    };
    let rect = e.menu.as_ref().unwrap().rect(e.rows, e.cols).0;
    let after = tiles(&e);
    t.ok(
        9061,
        before.iter().any(|(_, _, r)| overlap(*r, rect))
            && before.iter().any(|(_, _, r)| !overlap(*r, rect))
            && !after.is_empty()
            && after.iter().all(|(_, _, r)| !overlap(*r, rect))
            && before
                .iter()
                .filter(|(_, _, r)| !overlap(*r, rect))
                .all(|piece| after.contains(piece)),
    );
    e.update(Esc);
    t.eq(9062, tiles(&e), before);
}
fn deletes(t: &mut Checks) {
    use std::{fs, io};
    let tmp = super::Scratch::new();
    let del = |p: &Path| {
        let operation = if p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            Operation::DeleteTree(p.into())
        } else {
            Operation::Delete(p.into())
        };
        crate::file_ops::perform(&operation, &Default::default(), |_, _| {})
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dir = tmp.0.join("target_dir");
        fs::create_dir(&dir).unwrap();
        let keep = tmp.file("target_dir/keep.txt", "must survive");
        let file = tmp.file("target_file.txt", "must survive too");
        let link = tmp.0.join("link");
        symlink(&dir, &link).unwrap();
        t.ok(
            9129,
            del(&link).is_ok()
                && !link.is_symlink()
                && dir.is_dir()
                && fs::read_to_string(keep).unwrap_or_default() == "must survive",
        );
        let link = tmp.0.join("file_link");
        symlink(&file, &link).unwrap();
        t.ok(
            9130,
            del(&link).is_ok()
                && !link.is_symlink()
                && fs::read_to_string(file).unwrap_or_default() == "must survive too",
        );
        let link = tmp.0.join("broken");
        symlink(tmp.0.join("does_not_exist"), &link).unwrap();
        t.ok(9131, del(&link).is_ok() && !link.is_symlink());
    }
    t.ok(
        9132,
        del(&tmp.0.join("never_existed")).is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
    );
    let file = tmp.file("plain.txt", "delete me");
    let dir = tmp.0.join("plain_dir");
    fs::create_dir(&dir).unwrap();
    tmp.file("plain_dir/inside.txt", "delete me too");
    t.ok(
        9133,
        del(&file).is_ok() && !file.exists() && del(&dir).is_ok() && !dir.exists(),
    );
}
