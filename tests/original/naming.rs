//! FolderPolishSpec — a rename is a proposed operation, never a write in these tests.
use super::{Naming, stem, suggested, validate};
use crate::{
    browser::Operation,
    editor::{Editor, Effect},
    folder::{
        Action, Entry, Order, Visit,
        original_dir_sort::{ROOT, act, entry, folder, get, name, names, right, view},
    },
    input::{
        Key::{self, *},
        Nav as N,
    },
    original::{
        Checks,
        editor::{keys, lines},
        panel::{CTRL, NONE, SHIFT, press},
    },
};
use std::path::Path;
fn fields(t: &mut Checks) {
    let start = || Naming::new("report.final.txt".into(), false, None);
    let end = || {
        let mut f = start();
        f.edit(&Nav(N::End, NONE));
        f
    };
    let mut f = start();
    t.eq(9134, f.selected(), "report.final");
    f.edit(&Paste("summary".into()));
    t.eq(9135, f.text, "summary.txt");
    let mut f = end();
    t.ok(9136, f.selected().is_empty() && f.cursor == 16);
    f.edit(&Backspace);
    t.eq(9137, f.text, "report.final.tx");
    let mut f = end();
    f.edit(&Nav(N::Home, SHIFT));
    t.eq(9138, f.selected(), "report.final.txt");
    let mut f = end();
    f.edit(&Nav(N::Left, CTRL));
    t.ok(9139, (1..16).contains(&f.cursor));
    let mut f = end();
    f.edit(&Ctrl('w'));
    t.ok(9140, f.text.len() < 16);
    let mut f = Naming::new("".into(), false, None);
    f.edit(&Paste("a\nb\tc\x1b".into()));
    t.eq(9141, f.text, "abc");
    t.eq(
        9142,
        Naming::new("日本語.md".into(), false, None).selected(),
        "日本語",
    );
    let mut f = start();
    f.edit(&Ctrl('x'));
    t.eq(9143, f.text, ".txt");
    for (i, (s, n)) in [
        ("main.hs", 4),
        (".bashrc", 7),
        ("notes.", 6),
        ("a.tar.gz", 5),
        ("Makefile", 8),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(9144 + i, stem(s), n);
    }
    let posix = |s: &str| validate(s, false).is_ok();
    let win = |s: &str| validate(s, true).is_ok();
    t.ok(9149, !posix(""));
    t.ok(9150, !win(" ") && posix(" "));
    t.ok(9151, posix(" a ") && !win("a "));
    t.ok(
        9152,
        !win("CONIN$") && !win("conout$.txt") && posix("CONIN$"),
    );
    t.ok(
        9153,
        !win(&"😀".repeat(128)) && win(&"😀".repeat(127)) && win(&"日".repeat(255)),
    );
    t.ok(9154, !posix(".") && !posix(".."));
    t.ok(9155, !posix("a/b"));
    t.ok(9156, !posix("a\nb"));
    t.ok(9157, posix("a:b") && !win("a:b"));
    t.ok(9158, !win("CON") && !win("com1.txt"));
    t.ok(9159, !win("x."));
    t.ok(9160, posix(&"a".repeat(255)) && !posix(&"a".repeat(256)));
    t.ok(9161, !posix(&"日".repeat(86)));
    t.eq(
        9162,
        suggested(&[entry("a", false, 1)], false),
        "untitled.txt",
    );
    t.eq(
        9163,
        suggested(
            &["Untitled.TXT", "untitled 2.txt"].map(|s| entry(s, false, 1)),
            false,
        ),
        "untitled 3.txt",
    );
    t.eq(
        9164,
        suggested(&[entry("New Folder", true, 0)], true),
        "New Folder 2",
    );
}
pub(crate) fn listing() -> Vec<Entry> {
    [
        ("src", 0),
        ("README.md", 120),
        ("docs", 0),
        ("main.hs", 4000),
        ("makefile", 10),
        ("photo.JPG", 900000),
    ]
    .into_iter()
    .map(|(s, n)| entry(s, n == 0, n))
    .collect()
}
pub(crate) fn shown() -> Editor {
    let mut e = view(listing());
    e.caps.extended_keys = false;
    e
}
pub(crate) fn selected(s: &str) -> Editor {
    let mut e = shown();
    get(&mut e).reveal(&Path::new(ROOT).join(s));
    e
}
fn typing(e: &mut Editor, s: &str) {
    keys(e, s.chars().map(Char));
}
fn rename(s: &str) -> Editor {
    let mut e = selected("main.hs");
    e.update(Function(2, NONE));
    typing(&mut e, s);
    e
}
fn creating() -> Editor {
    let mut e = selected("main.hs");
    e.update(Nav(N::Insert, NONE));
    e
}
fn effect(fx: &[Effect]) -> Option<&Operation> {
    fx.iter().find_map(|f| {
        if let Effect::FileOp(op) = f {
            Some(op)
        } else {
            None
        }
    })
}
fn value(e: &Editor) -> &str {
    e.naming().map_or("", |n| &n.text)
}
fn inline(t: &mut Checks) {
    let e = rename("");
    t.ok(
        9165,
        value(&e) == "main.hs" && e.naming().unwrap().selected() == "main",
    );
    t.ok(9166, folder(&e).name_rect(e.grid().unwrap()).is_some());
    let mut e = rename("app");
    let fx = e.update(Enter);
    t.eq(
        9167,
        effect(&fx),
        Some(&Operation::Rename(
            "/w/proj/main.hs".into(),
            "/w/proj/app.hs".into(),
        )),
    );
    t.ok(9173, e.naming().is_some_and(|n| n.busy));
    e.name_finished(Some("that name is taken"), false);
    t.ok(
        9174,
        e.naming()
            .is_some_and(|n| !n.busy && n.note == "that name is taken"),
    );
    t.eq(9175, value(&e), "app.hs");
    e.update(Enter);
    e.name_finished(None, false);
    t.ok(9176, e.naming().is_none());
    let mut e = rename("zzz");
    t.ok(
        9168,
        effect(&e.update(Esc)).is_none() && e.naming().is_none(),
    );
    let mut e = rename("");
    t.ok(
        9169,
        effect(&e.update(Enter)).is_none() && e.naming().is_none(),
    );
    let mut e = rename("");
    e.update(Ctrl('a'));
    typing(&mut e, "a/b");
    t.ok(
        9170,
        effect(&e.update(Enter)).is_none() && e.naming().is_some_and(|n| !n.note.is_empty()),
    );
    let mut e = selected("docs");
    e.update(Function(2, NONE));
    t.ok(9171, e.naming().is_some_and(|n| n.selected() == "docs"));
    let e = rename(" ");
    t.ok(9172, value(&e) == " .hs" && folder(&e).look.is_none());
    let mut e = creating();
    t.ok(
        9177,
        names(folder(&e)).contains(&"untitled.txt")
            && name(folder(&e)) == "untitled.txt"
            && e.naming().is_some_and(|n| n.selected() == "untitled"),
    );
    t.ok(
        9178,
        lines(&e).join("\n").contains("2 folders, 4 files")
            && !e.status_right().contains("/8")
            && !e.status_right().contains("/7"),
    );
    get(&mut e).selected = 1;
    t.ok(9179, e.status_right().contains("2/7"));
    let mut e = selected("main.hs");
    act(&mut e, Action::Sort(Order::Date));
    e.update(Nav(N::Insert, NONE));
    let i = folder(&e).selected;
    get(&mut e).selected = i + 1;
    t.ok(
        9180,
        i + 1 < folder(&e).entries.len() && e.status_right().contains(&format!("{}/7", i + 1)),
    );
    let mut e = creating();
    e.update(Esc);
    t.ok(
        9181,
        !names(folder(&e)).contains(&"untitled.txt") && name(folder(&e)) == "main.hs",
    );
    let mut e = creating();
    typing(&mut e, "todo");
    t.eq(
        9182,
        effect(&e.update(Enter)),
        Some(&Operation::New("/w/proj/todo.txt".into(), false)),
    );
    let mut e = shown();
    e.update(CtrlShift('n'));
    t.ok(
        9184,
        names(folder(&e)).starts_with(&["..", "docs", "New Folder", "src"]),
    );
    typing(&mut e, "build");
    t.eq(
        9183,
        effect(&e.update(Enter)),
        Some(&Operation::New("/w/proj/build".into(), true)),
    );
    let mut e = rename("lib");
    let l = e.layout();
    let fx = e.update(Mouse(press(l.left + 2, l.top + l.view.height - 1, 1)));
    t.ok(
        9185,
        matches!(effect(&fx),Some(Operation::Rename(_,p)) if p==Path::new("/w/proj/lib.hs")),
    );
    let swallowed = |k: Key| {
        let mut e = rename("x");
        e.update(k).is_empty() && value(&e) == "x.hs"
    };
    t.ok(9186, swallowed(Function(5, NONE)));
    t.ok(9187, swallowed(Nav(N::PageDown, NONE)));
    t.ok(
        9188,
        [Ctrl('s'), Ctrl('o'), Ctrl('q'), Alt('f')]
            .into_iter()
            .all(swallowed),
    );
    let mut e = rename("x");
    t.ok(
        9189,
        effect(&e.update(Function(2, NONE))).is_none()
            && e.naming().is_some_and(|n| n.selected() == "x.hs"),
    );
    let mut e = rename("xyz");
    e.update(Ctrl('z'));
    t.eq(9190, value(&e), "main.hs");
    for (id, key, expected) in [(9191, 'u', "hs"), (9192, 'k', "main.")] {
        let mut e = rename("");
        keys(
            &mut e,
            [
                Nav(N::End, NONE),
                Nav(N::Left, NONE),
                Nav(N::Left, NONE),
                Ctrl(key),
            ],
        );
        t.eq(id, value(&e), expected);
    }
    t.ok(9193, effect(&rename("x").update(Tab)).is_some());
    let mut e = rename("x");
    t.ok(
        9194,
        effect(&e.update(Function(10, NONE))).is_none() && e.menu.is_some() && value(&e) == "x.hs",
    );
    let mut e = rename("x");
    let cmd = crate::menu::Action::Key;
    t.eq(9195, e.action(cmd(Ctrl('v'))), [Effect::Paste]);
    e.action(cmd(Ctrl('a')));
    t.ok(9196, e.naming().is_some_and(|f| f.selected() == "x.hs"));
    let mut e = rename("x");
    e.open_find(false);
    t.ok(
        9197,
        effect(&e.update(Char('q'))).is_none() && value(&e) == "x.hs",
    );
    keys(&mut e, [Esc, Char('w')]);
    t.ok(9198, e.dialog.is_none() && value(&e) == "xw.hs");
    let mut e = rename("x");
    e.folder_ready(
        "/w/other".into(),
        vec![Entry::new("/w/other/a".into(), false, 1, 0)],
        Visit::Push,
    );
    e.update(Nav(N::Down, NONE));
    t.ok(
        9199,
        e.naming().is_none() && e.status.contains("Not renamed"),
    );
    let mut e = rename("x");
    let mut less = listing();
    less.retain(|x| x.name != "main.hs");
    e.folder_ready(ROOT.into(), less, Visit::Refresh);
    t.ok(
        9200,
        e.naming().is_none() && e.status.contains("no longer there"),
    );
    let mut e = rename("x");
    e.folder_ready(ROOT.into(), listing(), Visit::Refresh);
    t.eq(9201, value(&e), "x.hs");
    e.update(Enter);
    e.name_finished(Some("File is no longer there — nothing was renamed"), true);
    t.ok(9202, e.naming().is_none());
    let offered = |extended| {
        let mut e = shown();
        e.caps.extended_keys = extended;
        right(&mut e, 1, 35);
        e.menu
            .is_some_and(|m| m.items.iter().any(|i| i.hint == "Ctrl+Shift+N"))
    };
    t.ok(9207, !offered(false) && offered(true));
    let mut e = rename("renamed");
    e.config.folder_font = false;
    let text = lines(&e).join("\n");
    t.ok(
        9208,
        text.contains("renamed.hs") && !text.contains("main.hs"),
    );
    t.ok(9209, text.contains("Cancel"));
    let e = rename("");
    let tiles = crate::render::original_frames::tiles(&e);
    t.ok(
        9210,
        !tiles.is_empty()
            && !tiles
                .iter()
                .any(|(i, label, _)| *i == folder(&e).selected && *label),
    );
    let mut e = rename("");
    t.eq(9211, e.update(Ctrl('v')), [Effect::Paste]);
    e.update(Paste("pasted".into()));
    t.eq(9212, value(&e), "pasted.hs");
}
#[cfg(target_os = "linux")]
fn raw(t: &mut Checks) {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(ROOT).join(std::ffi::OsStr::from_bytes(b"bad\xff.txt"));
    let begin = || {
        let mut l = listing();
        l.push(Entry::new(path.clone(), false, 3, 0));
        let mut e = view(l);
        get(&mut e).reveal(&path);
        e.update(Function(2, NONE));
        e
    };
    let mut e = begin();
    t.ok(9203, e.naming().is_some());
    t.ok(
        9204,
        effect(&e.update(Enter)).is_none() && e.naming().is_none(),
    );
    let mut e = begin();
    keys(&mut e, [Char('q'), Ctrl('z')]);
    t.ok(9205, effect(&e.update(Enter)).is_none());
    let mut e = begin();
    typing(&mut e, "good");
    t.eq(
        9206,
        effect(&e.update(Enter)),
        Some(&Operation::Rename(path, "/w/proj/good.txt".into())),
    );
}
pub(crate) fn run(t: &mut Checks) {
    fields(t);
    inline(t);
    #[cfg(target_os = "linux")]
    raw(t);
    combined(t);
}

fn dated() -> Vec<Entry> {
    [
        ("src", 0, 3),
        ("docs", 0, 8),
        ("README.md", 120, 9),
        ("main.hs", 4000, 5),
        ("zeta.txt", 10, 2),
        ("photo.JPG", 900000, 7),
    ]
    .into_iter()
    .map(|(s, b, d)| {
        let mut e = entry(s, b == 0, b);
        e.mtime = d;
        e.local = [2026, 12, d as i32, 10, 0];
        e
    })
    .collect()
}
fn combined(t: &mut Checks) {
    use Order::*;
    let order = |order: Order, down, dirs, items| {
        let mut e = view(items);
        let f = get(&mut e);
        f.order = order;
        f.reverse = order.descending(down);
        f.dirs_first = dirs;
        f.sort();
        e
    };
    for (id, dir) in [(9295, false), (9296, true)] {
        let mut same = true;
        for o in [Name, Date, Size, Type] {
            for d in [true, false] {
                for first in [true, false] {
                    let mut ph = order(o, d, first, dated());
                    ph.update(if dir {
                        CtrlShift('n')
                    } else {
                        Nav(N::Insert, NONE)
                    });
                    let label = if dir { "New Folder" } else { "untitled.txt" };
                    let mut added = entry(label, dir, 0);
                    added.mtime = 10;
                    let mut l = dated();
                    l.push(added);
                    let real = order(o, d, first, l);
                    same &=
                        names(folder(&ph)) == names(folder(&real)) && name(folder(&ph)) == label;
                }
            }
        }
        t.ok(id, same);
    }
    let mut e = order(Date, true, false, dated());
    e.update(Nav(N::Insert, NONE));
    t.ok(9297, names(folder(&e)).starts_with(&["..", "untitled.txt"]));
    let mut e = view(dated());
    e.update(Nav(N::Insert, NONE));
    let f = get(&mut e);
    f.order = Size;
    f.reverse = true;
    f.sort();
    let mut l = dated();
    l.push(entry("untitled.txt", false, 0));
    let real = order(Size, false, true, l);
    t.ok(
        9298,
        name(folder(&e)) == "untitled.txt"
            && folder(&e).name_rect(e.grid().unwrap()).is_some()
            && names(folder(&e)) == names(folder(&real)),
    );
    e.folder_ready(ROOT.into(), dated(), Visit::Refresh);
    t.ok(
        9299,
        names(folder(&e)).contains(&"untitled.txt")
            && name(folder(&e)) == "untitled.txt"
            && e.naming().is_some(),
    );
    let main = || {
        let mut e = view(dated());
        get(&mut e).reveal(Path::new("/w/proj/main.hs"));
        e
    };
    let details = || {
        let mut e = main();
        e.update(Ctrl('2'));
        e
    };
    let renamed = || {
        let mut e = details();
        e.update(Function(2, NONE));
        e
    };
    let mut e = renamed();
    let f = folder(&e);
    let g = e.grid().unwrap();
    let y = g.rect(f.top, f.selected).unwrap().y;
    let col = super::columns(g.x, g.w)
        .into_iter()
        .find(|(k, _)| *k == Name)
        .unwrap()
        .1;
    t.ok(
        9300,
        g.details
            && f.name_rect(g)
                .is_some_and(|r| r.y == y && r.x == col.x && r.w == col.w - 1),
    );
    typing(&mut e, "app");
    let row = &lines(&e)[y];
    t.ok(9301, row.contains("app.hs") && row.contains("Haskell"));
    t.eq(
        9302,
        effect(&e.update(Enter)),
        Some(&Operation::Rename(
            "/w/proj/main.hs".into(),
            "/w/proj/app.hs".into(),
        )),
    );
    let mut e = details();
    e.update(Nav(N::Insert, NONE));
    let f = folder(&e);
    t.ok(
        9303,
        name(f) == "untitled.txt"
            && f.name_rect(g)
                .is_some_and(|r| r.y == g.rect(f.top, f.selected).unwrap().y),
    );
    t.ok(
        9304,
        [Alt('s'), Alt('S'), Ctrl('1'), Ctrl('2')]
            .into_iter()
            .all(|k| {
                let mut e = renamed();
                e.update(Char('x'));
                e.update(k).is_empty()
                    && folder(&e).order == Name
                    && folder(&e).details
                    && value(&e) == "x.hs"
            }),
    );
    let look = || {
        let mut e = main();
        e.update(Char(' '));
        e
    };
    let mut e = look();
    e.update(Function(2, NONE));
    t.ok(9305, folder(&e).look.is_none() && e.naming().is_some());
    e.update(Char(' '));
    t.ok(9306, folder(&e).look.is_none() && value(&e) == " .hs");
    e.update(Esc);
    t.ok(9307, e.naming().is_none() && name(folder(&e)) == "main.hs");
    let mut e = look();
    typing(&mut e, "ma ");
    let mut close = look();
    close.update(Char(' '));
    t.ok(
        9308,
        folder(&e).look.is_some() && folder(&e).typeahead == "ma " && folder(&close).look.is_none(),
    );
    let marked = || {
        let mut e = view(dated());
        e.update(Ctrl('a'));
        e
    };
    let mut e = marked();
    typing(&mut e, "ma");
    let fresh = |e: &Editor| {
        let f = folder(e);
        let entries = || f.marks.iter().map(|&i| &f.entries[i]);
        f.marked_dirs == entries().filter(|v| v.dir()).count()
            && f.marked_bytes == entries().map(|v| u128::from(v.bytes)).sum::<u128>()
    };
    t.ok(
        9311,
        folder(&e).marks.is_empty() && fresh(&e) && lines(&e).join("\n").contains("Go to: ma"),
    );
    let mut e = marked();
    e.update(Nav(N::Insert, NONE));
    t.ok(9312, folder(&e).marks.is_empty() && fresh(&e));
    let mut e = marked();
    let mut l = dated();
    l[3] = entry("app.hs", false, 4000);
    e.folder_ready(ROOT.into(), l, Visit::Refresh);
    t.ok(9313, fresh(&e));
    let hints = crate::editor::test_hints(&renamed());
    let has = |s: &str| hints.iter().any(|(k, _, _)| k == s);
    t.ok(
        9314,
        ["A+S", "^1", "^2", "Space"].into_iter().all(|k| !has(k)) && has("↵"),
    );
}
