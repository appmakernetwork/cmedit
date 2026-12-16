//! Directory delivery, navigation errors and delete completion. The Rust
//! listing call is synchronous. Feed its actual install callback the same
//! out-of-order results that the reference guards with generation numbers.
use super::{Editor, Entry, Visit, install, open};
use crate::{
    browser::{self, Operation, Target},
    editor::Effect,
    folder::{
        Action,
        original_dir_sort::{ROOT, act, entry, folder, get, gfx, names, view},
    },
    input::Key,
    menu,
    original::{Checks, Scratch},
    workspace::Discovery,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
fn trail(t: &mut Checks) {
    let tmp = Scratch::new();
    let root = tmp.0.join("proj");
    let docs = root.join("docs");
    let src = root.join("src");
    let mut e = gfx(40, 120);
    for (p, v) in [
        (&root, Visit::Open),
        (&docs, Visit::Push),
        (&src, Visit::Push),
    ] {
        fs::create_dir(p).unwrap();
        open(&mut e, p.to_owned(), v);
    }
    fs::remove_dir(&docs).unwrap();
    let back = |e: &mut Editor| {
        let fx = act(e, Action::Back);
        if let [Effect::Folder(p, v)] = fx.as_slice() {
            open(e, p.clone(), v.clone());
        }
    };
    back(&mut e);
    let f = folder(&e);
    t.eq(
        9604,
        (
            f.dir == root,
            e.status.contains("no longer exists"),
            f.back.iter().chain(&f.forward).all(|(p, _)| *p != docs),
            f.forward.len() == 1 && f.forward[0].0 == src,
        ),
        (true, true, true, true),
    );
    // The directory we came from can disappear independently of
    // the current folder. Use siblings so removing it is safe.
    let other = tmp.0.join("left");
    fs::create_dir(&other).unwrap();
    let mut e = gfx(40, 120);
    open(&mut e, other.clone(), Visit::Open);
    open(&mut e, src.clone(), Visit::Push);
    fs::remove_dir(&other).unwrap();
    back(&mut e);
    let f = folder(&e);
    t.eq(
        9605,
        (f.dir == src, f.back.len(), f.forward.len()),
        (true, 0, 0),
    );
    let mut e = gfx(40, 120);
    open(&mut e, root, Visit::Open);
    open(&mut e, docs.clone(), Visit::Push);
    t.eq(
        9606,
        (
            folder(&e).dir == docs,
            e.status.contains("no longer exists"),
        ),
        (true, true),
    );
}
fn listings(t: &mut Checks) {
    // A generation's unique filename makes the accepted callback visible
    // even when every listing has the same number and size of entries.
    let deliver = |e: &mut Editor, path: &str, seq| {
        let name = format!("gen{seq}.txt");
        super::install_refresh(
            e,
            path.into(),
            vec![Entry::new(Path::new(path).join(&name), false, 1, 0)],
            seq,
        );
        folder(e).dir == Path::new(path) && names(folder(e)).contains(&name.as_str())
    };
    let current = |path: &str, n| {
        let mut e = gfx(40, 120);
        e.folder_ready(
            path.into(),
            vec![Entry::new(
                Path::new(path).join(format!("gen{n}.txt")),
                false,
                1,
                0,
            )],
            Visit::Open,
        );
        get(&mut e).revision = n;
        e
    };
    t.eq(
        9116,
        [
            deliver(&mut current("/w/a", 3), "/w/a", 3),
            deliver(&mut current("/w/a", 3), "/w/a", 2),
            deliver(&mut current("/w/a", 3), "/w/a", 1),
            deliver(&mut current("/w/b", 2), "/w/b", 2),
            deliver(&mut current("/w/b", 2), "/w/c", 1),
        ],
        [true, false, false, true, false],
    );
    let mut a = current("/w/a", 3);
    let sync = deliver(&mut a, "/w/a", 4);
    t.eq(9117, (sync, deliver(&mut a, "/w/a", 3)), (true, false));

    let docs = Path::new("/w/proj/docs");
    let src = Path::new("/w/proj/src");
    let reveal = |moved: bool, other: bool, visit| {
        let mut e = gfx(40, 120);
        let items = [docs, src, Path::new("/w/proj/tests")].map(|p| browser::Entry {
            bytes: 0,
            path: p.into(),
            dir: true,
        });
        e.listed(Target::Explorer, ROOT.into(), items.into(), true);
        e.folder_ready(docs.into(), vec![], Visit::Open);
        let tree = e.explorer.panel.as_mut().unwrap();
        tree.reveal(Path::new("/w/proj/tests"));
        let requested = tree.node().map(|n| n.entry.path.clone());
        if moved {
            tree.reveal(src)
        }
        if other {
            e.folder_ready(src.into(), vec![], Visit::Push);
        }
        super::install_at(&mut e, docs.into(), vec![], visit, requested);
        e.explorer
            .panel
            .unwrap()
            .node()
            .is_some_and(|n| n.entry.path == docs)
    };
    t.ok(9118, reveal(false, false, Visit::Push));
    t.ok(9119, !reveal(true, false, Visit::Push));
    t.ok(9120, !reveal(false, false, Visit::Refresh));
    t.ok(9121, !reveal(false, true, Visit::Refresh));

    let pair = |loaded: bool| {
        let mut e = current("/w/a", 1);
        let i = e.active;
        if !loaded {
            get(&mut e).entries.clear();
        }
        e.folder_ready("/w/b".into(), vec![], Visit::Open);
        (e, i)
    };
    let list_a =
        |v: Vec<Effect>| matches!(v.as_slice(),[Effect::Folder(p,_)] if p==Path::new("/w/a"));
    let (mut a, i) = pair(false);
    a.root = "/w/a".into();
    a.explorer.offer = Some(a.root.clone());
    let (mut b, _) = pair(false);
    let (mut c, _) = pair(false);
    let (mut d, _) = pair(false);
    t.eq(
        9122,
        [
            list_a(a.offer_folder()),
            list_a(b.action(menu::Action::Switch(i))),
            list_a(c.update(Key::Alt(','))),
            list_a(d.update(Key::Ctrl('w'))),
        ],
        [true; 4],
    );
    let (mut e, i) = pair(true);
    t.ok(
        9123,
        e.action(menu::Action::Switch(i)).is_empty() && e.active == i,
    );
}
fn paths(t: &mut Checks) {
    let expanded = |root: &str, p: &str| {
        let mut e = gfx(40, 120);
        e.listed(Target::Explorer, root.into(), vec![], true);
        install(&mut e, p.into(), vec![], Visit::Open);
        e.explorer.panel.unwrap().expanded
    };
    let under = |dir: &str, p: &str| expanded(dir, p).contains(Path::new(p));
    t.eq(
        9127,
        [
            under(ROOT, "/w/proj/a.hs"),
            under("/w/proj/", "/w/proj/sub/a.hs"),
            under(ROOT, ROOT),
            under(ROOT, "/w/proj/"),
            under(ROOT, "/w/proj2/a.hs"),
            under("/", "/tmp"),
            under("/", "/"),
        ],
        [true, true, false, false, false, true, false],
    );
    let parents = |p: &str| {
        expanded(ROOT, Path::new(p).parent().unwrap().to_str().unwrap())
            .into_iter()
            .collect::<Vec<_>>()
    };
    t.eq(
        9128,
        (parents("/w/proj/a.hs"), parents("/w/proj/sub/deep/a.hs")),
        (
            vec![],
            vec![
                PathBuf::from("/w/proj/sub"),
                PathBuf::from("/w/proj/sub/deep"),
            ],
        ),
    );
}
pub(crate) fn run(t: &mut Checks) {
    trail(t);
    listings(t);
    paths(t);
    deletions(t);
}

fn deletions(t: &mut Checks) {
    let mut e = view(vec![
        entry("main.hs", false, 10),
        entry("sub", true, 0),
        entry("sub2", true, 0),
    ]);
    let path = |name: &str| Path::new(ROOT).join(name);
    e.update(Key::Char('/'));
    let hits = ["main.hs", "sub/a.hs", "sub/b.hs", "sub2/c.hs"].map(path);
    get(&mut e).search_batch(Discovery::Files(hits.into()));
    e.update(Key::Char('s'));
    for p in ["main.hs", "sub"].map(path) {
        e.file_op_done(Operation::Delete(p.clone()), p);
    }
    t.eq(
        9100,
        folder(&e)
            .entries
            .iter()
            .map(|it| it.path.clone())
            .collect::<Vec<_>>(),
        [path("sub2/c.hs")],
    );
    use super::super::file_batch::delete_report;
    let good = |s: &str| (Operation::Delete(s.into()), Ok(s.into()));
    let bad = |s: &str, k: io::ErrorKind| (Operation::Delete(s.into()), Err(io::Error::from(k)));
    t.eq(
        9101,
        delete_report(&[good("/w/a.txt")]),
        Some(Ok("Deleted a.txt".into())),
    );
    t.eq(
        9102,
        delete_report(&[good("/w/a.txt"), good("/w/b.txt")]),
        Some(Ok("Deleted 2 items".into())),
    );
    t.eq(
        9103,
        delete_report(&[
            good("/w/a.txt"),
            bad("/w/b.txt", io::ErrorKind::PermissionDenied),
            good("/w/c.txt"),
        ]),
        Some(Err(
            "Deleted 2 of 3; could not delete b.txt: permission denied".into(),
        )),
    );
    t.eq(
        9104,
        delete_report(&[
            good("/w/a.txt"),
            bad("/w/gone.txt", io::ErrorKind::NotFound),
        ]),
        Some(Err(
            "Deleted 1 of 2; could not delete gone.txt: no longer exists".into(),
        )),
    );
}
