use super::{
    Checks, Scratch,
    editor::{editor, load, screen},
};
use crate::{
    browser::{Entry, FileAction, Operation, Target::Explorer, Tree},
    dialog::Kind,
    editor::{Editor, Effect},
    file_ops,
    input::{Button, Decoder, Key, Mods, Mouse, Nav},
    menu::Action,
};
use std::path::Path;

fn entries() -> Vec<Entry> {
    [("/w/a.txt", false), ("/w/sub", true), ("/w/b.txt", false)]
        .map(|(p, dir)| Entry {
            bytes: 0,
            path: p.into(),
            dir,
        })
        .into()
}
pub(super) fn panel() -> Editor {
    let mut e = editor("");
    e.listed(Explorer, "/w".into(), entries(), true);
    e
}
fn tree(e: &Editor) -> &Tree {
    e.explorer.panel.as_ref().unwrap()
}
fn nav(n: Nav) -> Key {
    Key::Nav(n, Mods::default())
}
fn click(x: usize, y: usize, button: Button) -> Key {
    Key::Mouse(Mouse {
        x,
        y,
        button,
        pressed: true,
        drag: false,
        clicks: 1,
        mods: Mods::default(),
    })
}
fn context() -> Editor {
    let mut e = panel();
    e.update(click(2, e.layout().top + 2, Button::Right));
    e
}
fn has(e: &Editor, action: FileAction) -> bool {
    e.menu
        .as_ref()
        .is_some_and(|m| m.items.iter().any(|i| i.action == Action::File(action)))
}
fn selected(e: &Editor) -> Option<&Action> {
    let m = e.menu.as_ref()?;
    m.items.get(m.selected).map(|i| &i.action)
}
fn choose(e: &mut Editor, action: FileAction) -> Vec<Effect> {
    for _ in 0..12 {
        if selected(e) == Some(&Action::File(action)) {
            return e.update(Key::Enter);
        }
        e.update(nav(Nav::Down));
    }
    vec![]
}
fn directory(effs: &[Effect]) -> bool {
    effs.iter()
        .any(|f| matches!(f,Effect::List(Explorer,p,_) if p==Path::new("/w/sub")))
}
fn open(effs: &[Effect]) -> bool {
    effs.contains(&Effect::Open("/w/a.txt".into()))
}
fn popup(t: &mut Checks) {
    use FileAction::*;
    let mut e = panel();
    let y = e.layout().top;
    let effects = e.update(click(2, y + 2, Button::Right));
    t.ok(216, e.menu.as_ref().is_some_and(|m| m.bar.is_none()));
    t.ok(217, effects.is_empty());
    t.eq(218, tree(&e).selected, 1);
    t.ok(219, !has(&e, Reload));
    t.ok(220, has(&e, Duplicate));
    e.update(Key::Esc);
    t.ok(221, e.menu.is_none());
    let mut e = context();
    e.update(Key::Char('b'));
    t.eq(222, tree(&e).selected, 1);
    t.ok(223, open(&context().update(Key::Enter)));
    let mut e = context();
    e.update(nav(Nav::Down));
    t.eq(224, selected(&e), Some(&Action::File(Cut)));
    let mut e = context();
    e.update(nav(Nav::Up));
    t.eq(225, selected(&e), Some(&Action::File(Relative)));
    t.ok(
        226,
        choose(&mut context(), Duplicate)
            .contains(&Effect::FileOp(Operation::Duplicate("/w/a.txt".into()))),
    );
    for (id, action, want) in [(227, Relative, "a.txt"), (228, CopyPath, "/w/a.txt")] {
        let mut e = context();
        t.ok(
            id,
            choose(&mut e, action).contains(&Effect::Copy) && e.clipboard == want,
        )
    }
    let mut e = context();
    choose(&mut e, Delete);
    t.ok(
        229,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, Kind::DeletePath(_))),
    );
    let mut e = context();
    choose(&mut e, Rename);
    t.ok(
        230,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, Kind::RenamePath(_))),
    );
    let mut e = context();
    let r = e.menu.as_ref().unwrap().rect(24, 80).0;
    t.ok(231, open(&e.update(click(r.x + 2, r.y + 1, Button::Left))));
    let mut e = context();
    let effs = e.update(click(60, y + 1, Button::Left));
    t.ok(232, e.menu.is_none() && effs.is_empty());
    let mut e = context();
    let m = e.menu.as_mut().unwrap();
    m.y = 23;
    let r = m.rect(24, 80).0;
    t.ok(233, r.y + r.h <= 24);
    let mut e = panel();
    e.update(Key::Function(
        10,
        Mods {
            shift: true,
            ..Default::default()
        },
    ));
    t.ok(234, e.menu.is_some());
    // The Rust Open action toggles a folder when the selected entry is a directory.
    t.ok(
        235,
        tree(&e).node().unwrap().entry.dir && selected(&e) == Some(&Action::File(Open)),
    );
    t.ok(236, !has(&e, Duplicate));
    t.ok(237, directory(&e.update(Key::Enter)));
    let mut e = panel();
    e.update(nav(Nav::Down));
    e.update(Key::Enter);
    load(&mut e, "/w/a.txt", "aaa");
    // Focus changes at the successful IO boundary, not in Editor::loaded.
    let dir = Scratch::new();
    dir.file("a.txt", "aaa");
    dir.file("b.txt", "bbb");
    std::fs::create_dir(dir.0.join("sub")).unwrap();
    let mut opened = editor("");
    crate::app::load(&mut opened, &dir.0);
    opened.update(nav(Nav::Down));
    for effect in opened.update(Key::Enter) {
        if let Effect::Open(path) = effect {
            crate::app::load(&mut opened, &path)
        }
    }
    t.ok(
        243,
        !opened.explorer.focused && opened.doc().buffer.text() == "aaa",
    );
    e.explorer.focused = true;
    e.update(click(2, y + 2, Button::Right));
    t.ok(238, has(&e, Reload));
    t.ok(
        239,
        choose(&mut e, Reload).contains(&Effect::Reload("/w/a.txt".into())),
    );
    let dir = Scratch::new();
    dir.file("a.tar-copy.gz", "");
    dir.file("a.tar-copy2.gz", "");
    for (id, name, want) in [
        (240, "a.txt", "a-copy.txt"),
        (241, "a.tar.gz", "a.tar-copy3.gz"),
        (242, ".env", ".env-copy"),
    ] {
        t.eq(
            id,
            file_ops::available_copy(&dir.0.join(name)).unwrap(),
            dir.0.join(want),
        )
    }
}
fn expand(e: &mut Editor) -> Vec<Effect> {
    let list = e.update(nav(Nav::Right));
    e.listed(
        Explorer,
        "/w/sub".into(),
        vec![Entry {
            bytes: 0,
            path: "/w/sub/inner.txt".into(),
            dir: false,
        }],
        false,
    );
    list
}
pub(super) fn run(t: &mut Checks) {
    let mut e = panel();
    t.ok(206, e.explorer.focused);
    t.ok(207, e.explorer.panel.is_some());
    let l = e.layout();
    t.eq(208, l.sidebar, e.sidebar());
    t.ok(209, e.sidebar() > 1);
    t.eq(210, l.left, l.sidebar + l.gutter);
    e.explorer.collapsed = true;
    t.eq(211, e.sidebar(), 1);
    t.eq(212, editor("").sidebar(), 0);
    let mut e = panel();
    e.update(nav(Nav::Down));
    t.eq(213, tree(&e).selected, 1);
    t.ok(214, open(&e.update(Key::Enter)));
    t.ok(215, e.explorer.focused);
    popup(t);
    let mut e = panel();
    t.ok(244, directory(&expand(&mut e)));
    e.update(nav(Nav::Down));
    t.ok(
        245,
        e.update(Key::Enter)
            .contains(&Effect::Open("/w/sub/inner.txt".into())),
    );
    let mut e = panel();
    e.update(Key::Ctrl('b'));
    t.ok(246, !e.explorer.focused);
    e.update(Key::Ctrl('b'));
    t.ok(247, e.explorer.focused);
    let s = screen(&e);
    t.eq(251, s.cells[s.cols + e.sidebar() - 1].ch, '│');
    t.eq(252, s.cells[s.cols * 2 + 1].ch, '▸');
    load(&mut e, "/w/a.txt", "aaa");
    e.doc_mut().disk_changed = true;
    let s = screen(&e);
    t.eq(253, s.cells[3 * s.cols + e.sidebar() - 2].ch, '◆');
    let mut e = panel();
    e.update(nav(Nav::Home));
    t.ok(254, directory(&expand(&mut e)));
    e.update(nav(Nav::Left));
    t.ok(255, directory(&e.update(nav(Nav::Right))));
    let mut e = panel();
    expand(&mut e);
    let old = tree(&e).node().unwrap().entry.path.clone();
    let paths = std::iter::once(tree(&e).root.clone())
        .chain(tree(&e).expanded.iter().cloned())
        .collect::<Vec<_>>();
    t.eq(259, paths, [Path::new("/w"), Path::new("/w/sub")]);
    let mut more = entries();
    more.push(Entry {
        bytes: 0,
        path: "/w/new.txt".into(),
        dir: false,
    });
    e.listed(Explorer, "/w".into(), more, false);
    let tr = tree(&e);
    let name = |s: &str| tr.rows.iter().any(|r| r.entry.name() == s);
    t.ok(
        256,
        tr.rows
            .iter()
            .any(|r| r.entry.name() == "sub" && r.expanded)
            && name("inner.txt"),
    );
    t.ok(257, name("new.txt"));
    t.eq(258, &tr.node().unwrap().entry.path, &old);
    for id in 260..=262 {
        let mut e = panel();
        e.explorer.focused = id == 261;
        if id == 262 {
            load(&mut e, "/w/t.csv", "a,b\n1,2");
            assert!(e.doc().table.is_some());
        }
        e.explorer.collapsed = true;
        e.update(Key::Ctrl('b'));
        t.ok(id, !e.explorer.collapsed && e.explorer.focused)
    }
    t.eq(
        263,
        Decoder::default().feed(b"\x1b[I", true),
        [Key::Focus(true)],
    );
    t.eq(
        264,
        Decoder::default().feed(b"\x1b[O", true),
        [Key::Focus(false)],
    );
    let mut e = panel();
    let sel = tree(&e).selected;
    t.ok(
        265,
        e.update(Key::Focus(true)).is_empty() && e.explorer.focused && tree(&e).selected == sel,
    );
    type_ahead(t);
    files(t);
    file_marks(t);
}
fn type_ahead(t: &mut Checks) {
    let items = ["alpha", "beta", "apple", "cherry", "avocado", "berry"].map(|name| Entry {
        bytes: 0,
        path: Path::new("/t").join(name),
        dir: false,
    });
    let mut tree = Tree::new("/t".into(), Explorer, items.into());
    t.ok(
        2977,
        (1..=80u64).all(|s| {
            let n = ((s * 1103515245 + 12345) % 2147483648) as usize;
            tree.selected = n % 6;
            let ch = ['a', 'b', 'c', 'z'][n / 3 % 4];
            let want = (1..=6)
                .map(|i| (tree.selected + i) % 6)
                .find(|&i| tree.rows[i].entry.name().starts_with(ch))
                .unwrap_or(tree.selected);
            tree.type_ahead(ch);
            tree.selected == want
        }),
    );
    tree.selected = 4;
    tree.type_ahead('a');
    t.eq(2978, tree.selected, 0);
    tree.selected = 2;
    tree.type_ahead('z');
    t.eq(2979, tree.selected, 2)
}

fn files(t: &mut Checks) {
    use super::editor::keys;
    let start = || {
        let mut e = editor("");
        e.listed(
            Explorer,
            "/w".into(),
            vec![
                Entry {
                    bytes: 0,
                    path: "/w/adir".into(),
                    dir: true,
                },
                Entry {
                    bytes: 0,
                    path: "/w/file.txt".into(),
                    dir: false,
                },
            ],
            true,
        );
        e
    };
    for (id, k) in [
        (3525, Key::Function(10, Mods::default())),
        (3526, Key::Ctrl('p')),
    ] {
        let mut e = start();
        keys(&mut e, [k, Key::Esc]);
        t.ok(
            id,
            e.menu.is_none() && e.picker.is_none() && e.explorer.focused,
        )
    }
    let new = || {
        let mut e = start();
        e.update(nav(Nav::Insert));
        e
    };
    let mut e = new();
    t.ok(
        3527,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, Kind::NewPath(_))),
    );
    t.ok(
        3528,
        e.dialog
            .as_ref()
            .is_some_and(|d| d.message.contains("/w/adir")),
    );
    keys(&mut e, "notes.md".chars().map(Key::Char));
    t.ok(
        3529,
        e.update(Key::Enter)
            .contains(&Effect::FileOp(Operation::New(
                "/w/adir/notes.md".into(),
                false,
            ))),
    );
    t.ok(3530, e.explorer.focused && e.dialog.is_none());
    let mut e = new();
    keys(&mut e, "sub/".chars().map(Key::Char));
    t.ok(
        3531,
        e.update(Key::Enter)
            .contains(&Effect::FileOp(Operation::New("/w/adir/sub".into(), true))),
    );
    let prompt = |key| {
        let mut e = start();
        keys(&mut e, [nav(Nav::Down), key]);
        e
    };
    let rename = || prompt(Key::Function(2, Mods::default()));
    let mut e = rename();
    t.ok(
        3532,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, Kind::RenamePath(_))),
    );
    t.eq(
        3533,
        e.dialog.as_ref().map(|d| d.value(0)),
        Some("file.txt"),
    );
    e.update(Key::Char('2'));
    t.ok(
        3534,
        e.update(Key::Enter)
            .contains(&Effect::FileOp(Operation::Rename(
                "/w/file.txt".into(),
                "/w/file.txt2".into(),
            ))),
    );
    t.ok(
        3535,
        !rename()
            .update(Key::Enter)
            .iter()
            .any(|f| matches!(f, Effect::FileOp(Operation::Rename(..)))),
    );
    let del = || prompt(nav(Nav::Delete));
    let mut e = del();
    t.ok(
        3536,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, Kind::DeletePath(_))),
    );
    t.eq(3537, e.dialog.as_ref().map(|d| d.focus), Some(1));
    t.ok(
        3538,
        !e.update(Key::Enter)
            .iter()
            .any(|f| matches!(f, Effect::FileOp(Operation::Delete(_)))),
    );
    let mut e = del();
    e.update(Key::Tab);
    t.ok(
        3539,
        e.update(Key::Enter)
            .contains(&Effect::FileOp(Operation::Delete("/w/file.txt".into()))),
    );
    let mut e = del();
    t.ok(3540, e.update(Key::Esc).is_empty());
    t.ok(3541, e.explorer.focused && e.dialog.is_none());
    let mut e = editor(&"line\n".repeat(100));
    e.doc_mut().path = Some("/w/adir/deep/a.hs".into());
    e.doc_mut().cursor = crate::buffer::Pos::start(1);
    e.recents = ["/w/adir/deep/a.hs".into(), "/w/other".into()].into();
    e.update(Key::Nav(
        Nav::End,
        Mods {
            ctrl: true,
            ..Default::default()
        },
    ));
    e.file_op_done(
        Operation::Rename("/w/adir".into(), "/w/bdir".into()),
        "/w/bdir".into(),
    );
    let path = Path::new("/w/bdir/deep/a.hs");
    t.eq(3542, e.doc().path.as_deref(), Some(path));
    t.eq(
        3543,
        e.recents.iter().map(|p| p.as_path()).collect::<Vec<_>>(),
        [path, Path::new("/w/other")],
    );
    e.update(Key::Nav(
        Nav::Left,
        Mods {
            alt: true,
            ..Default::default()
        },
    ));
    t.ok(
        3544,
        e.doc().path.as_deref() == Some(path) && e.doc().cursor.line == 1,
    );
}

// fileMarkFor is a query over paths, independent of the painted explorer
// row. The Window menu is the Rust consumer of both active and dirty flags.
fn file_marks(t: &mut Checks) {
    let tmp = Scratch::new();
    let path = tmp.file("a.txt", "aaa");
    let other = tmp.file("b.txt", "bbb");
    let mut e = editor("");
    crate::app::load(&mut e, &tmp.0);
    crate::app::load(&mut e, &path);
    e.update(Key::Char('x'));
    let items = e.menu_items(4);
    let mark = |path: &Path| {
        let path = crate::file::canonical(path).unwrap();
        items.iter().find_map(|item| {
            let Action::Switch(i) = item.action else {
                return None;
            };
            (e.docs[i].path.as_ref() == Some(&path))
                .then(|| (item.label.contains('●'), item.label.starts_with('✓')))
        })
    };
    t.eq(248, mark(&path).map(|m| m.0), Some(true));
    t.ok(249, mark(&path).is_some_and(|m| m.1));
    t.eq(250, mark(&other), None);

    for (i, (n, want)) in [(512, "512"), (3 * 1024, "3K"), (52 * 1024 * 1024, "52M")]
        .into_iter()
        .enumerate()
    {
        t.eq(302 + i, crate::browser::short_size(n), want);
    }
    let tmp = Scratch::new();
    let path = tmp.file("huge.bin", []);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(100 * 1024 * 1024 + 1)
        .unwrap();
    let mut e = editor("");
    e.listed(
        Explorer,
        tmp.0.clone(),
        crate::file_ops::listing(&tmp.0, Explorer).unwrap(),
        true,
    );
    let s = screen(&e);
    let row = s
        .line_text(2)
        .chars()
        .take(e.sidebar() - 1)
        .collect::<String>();
    t.ok(306, row.contains("100M"));
}
