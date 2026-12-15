//! FileOpsSpec clipboard, lexical paste refusals and navigation between
//! the two selection surfaces. Inspect effects without applying user IO.
use super::{Editor, Effect, Entry, Operation, Visit};
use crate::{
    folder::{
        Action,
        original_dir_sort::{ROOT, act, get, right, view},
    },
    input::{
        Key::{Ctrl, Enter, Esc, Function, Nav},
        Nav::Right,
    },
    original::{
        Checks,
        dir_view::{explorer, ops, shown},
        panel::SHIFT,
    },
};
use std::path::{Path, PathBuf};
const MAIN: &str = "/w/proj/main.hs";
const PHOTO: &str = "/w/proj/photo.JPG";
const SRC: &str = "/w/proj/src";
const READ: &str = "/w/proj/README.md";

fn at(i: usize) -> Editor {
    let mut e = shown();
    get(&mut e).selected = i;
    e
}
fn clipboard(paths: &[&str], cut: bool) -> Editor {
    let mut e = view(vec![]);
    let f = get(&mut e);
    // Present the same ordered source list to the clip constructor,
    // including a repeat that a normal directory cannot have.
    f.entries = paths
        .iter()
        .map(|p| Entry::new(p.into(), false, 1, 0))
        .collect();
    f.marks = (0..paths.len()).collect();
    act(&mut e, Action::Copy(cut));
    e
}
fn paths(e: &Editor) -> Vec<&Path> {
    e.explorer.files.iter().map(PathBuf::as_path).collect()
}
fn clip(t: &mut Checks) {
    t.ok(9315, clipboard(&[], true).explorer.clip.is_none());
    let cut = clipboard(&["/a/x", "/a/y", "/a/x"], true);
    t.eq(9316, paths(&cut), ["/a/x", "/a/y"].map(Path::new));
    let faded = |e: &Editor, p: &str| e.explorer.is_cut(Path::new(p));
    t.ok(
        9317,
        faded(&cut, "/a/x")
            && !faded(&cut, "/a/z")
            && !faded(&clipboard(&["/a/x"], false), "/a/x")
            && !faded(&shown(), "/a/x"),
    );
    let mut e = clipboard(&["/a/x", "/ab/y", "/a"], false);
    e.file_op_done(Operation::Rename("/a".into(), "/b".into()), "/b".into());
    t.eq(9318, paths(&e), ["/b/x", "/ab/y", "/b"].map(Path::new));
}
fn rules(t: &mut Checks) {
    let place = |paths: &[&str], dest: &str, cut| {
        let mut e = shown();
        let acts = e.place_files(paths.iter().map(PathBuf::from).collect(), dest.into(), cut);
        (ops(&acts), e.status)
    };
    let under = |base: &str, dir: &str| place(&[base], dir, false).1.contains("Cannot paste");
    t.eq(
        9319,
        [
            under("/a/b", "/a/b/c"),
            under("/a/b", "/a/b"),
            under("/a/b/", "/a/b/c"),
            under("/a/b", "/a/bc"),
            under("/a/b/c", "/a/b"),
        ],
        [true, true, true, false, false],
    );
    let list = place(&["/a/b/c.txt", "/a/b", "/a/d", "/a/b"], "/out", true).0;
    t.eq(
        9320,
        list,
        [
            Operation::Move("/a/b".into(), "/out/b".into()),
            Operation::Move("/a/d".into(), "/out/d".into()),
        ],
    );
    let (same, msg) = place(&["/w/src"], "/w/src", true);
    t.ok(9321, same.is_empty() && msg.contains("into itself"));
    let (nested, msg) = place(&["/w/src"], "/w/src/lib/deep", false);
    t.ok(9322, nested.is_empty() && msg.contains("inside it"));
    t.ok(9323, !place(&["/w/src"], "/w/srcs", true).0.is_empty());
    let allow = |ps: &[&str], dest: &str, cut| !place(ps, dest, cut).0.is_empty();
    t.eq(
        9324,
        [
            allow(&["/w/src"], "/w/src", true),
            allow(&["/w/src", "/w/a.txt"], "/w/src/x", true),
            allow(&["/w/a.txt"], "/w", true),
            allow(&["/w/a.txt"], "/w", false),
            allow(&["/w/a.txt"], "/w/src", true),
            allow(&["/w/a.txt", "/v/b.txt"], "/w", true),
            allow(&[], "/w/src", true),
        ],
        [false, false, false, true, true, true, false],
    );
}
fn popup(e: &mut Editor, i: usize) {
    let r = e.grid().unwrap().rect(0, i).unwrap();
    right(e, r.x + 2, r.y + 1);
}
fn labels(e: &Editor) -> Vec<&str> {
    e.menu
        .as_ref()
        .into_iter()
        .flat_map(|m| m.items.iter().map(|i| i.label.as_str()))
        .collect()
}
fn cut() -> Editor {
    let mut e = at(3);
    e.update(Ctrl('x'));
    e
}
fn hub(t: &mut Checks) {
    let mut e = at(3);
    let fx = e.update(Ctrl('x'));
    t.ok(
        9357,
        paths(&e) == [Path::new(MAIN)]
            && e.explorer.clip == Some((MAIN.into(), true))
            && fx.contains(&Effect::Copy)
            && e.clipboard == MAIN
            && e.status.contains("cut"),
    );
    let mut marked = at(3);
    marked.update(Nav(Right, SHIFT));
    let fx = marked.update(Ctrl('c'));
    t.ok(
        9358,
        paths(&marked) == [MAIN, PHOTO].map(Path::new)
            && marked.explorer.clip.as_ref().is_some_and(|(_, cut)| !*cut)
            && fx.contains(&Effect::Copy)
            && marked.clipboard == format!("{MAIN}\n{PHOTO}"),
    );
    let mut fresh = shown();
    let fx = fresh.update(Ctrl('c'));
    t.ok(
        9359,
        fx.contains(&Effect::Copy) && fresh.clipboard == ROOT && fresh.explorer.clip.is_none(),
    );
    let mut fresh = shown();
    t.ok(
        9360,
        ops(&fresh.update(Ctrl('v'))).is_empty() && fresh.status.contains("Nothing to paste"),
    );
    t.ok(
        9361,
        ops(&e.update(Ctrl('v'))).is_empty() && e.status.contains("Already in"),
    );
    t.eq(
        9362,
        ops(&marked.update(Ctrl('v'))),
        [MAIN, PHOTO].map(|p| Operation::Duplicate(p.into())),
    );
    let mut e = cut();
    popup(&mut e, 2);
    let options = ["Cut", "Copy", "Paste into Folder"];
    t.ok(9363, options.iter().all(|s| labels(&e).contains(s)));
    let pasted = if let Some(i) = labels(&e).iter().position(|&s| s == "Paste into Folder") {
        e.menu.as_mut().unwrap().selected = i;
        ops(&e.update(Enter))
    } else {
        vec![]
    };
    let moved = || Operation::Move(MAIN.into(), Path::new(SRC).join("main.hs"));
    t.eq(9364, pasted, [moved()]);
    let mut e = shown();
    popup(&mut e, 3);
    let l = labels(&e);
    t.ok(
        9365,
        !l.contains(&"Paste") && !l.contains(&"Paste into Folder") && l.contains(&"Cut"),
    );
    let mut e = at(2);
    e.update(Ctrl('x'));
    e.folder_ready(
        SRC.into(),
        vec![Entry::new(Path::new(SRC).join("lib"), true, 0, 0)],
        Visit::Push,
    );
    t.ok(
        9366,
        ops(&e.update(Ctrl('v'))).is_empty() && e.status.contains("into itself"),
    );
    let mut e = cut();
    e.update(Esc);
    t.ok(
        9367,
        e.explorer.clip.is_none() && e.status == "Cut cancelled",
    );
    let labels_edit = shown()
        .menu_items(1)
        .into_iter()
        .filter(|i| matches!(i.action, crate::menu::Action::Key(Ctrl('x' | 'c' | 'v'))))
        .map(|i| i.label)
        .collect::<Vec<_>>();
    t.eq(
        9368,
        labels_edit,
        ["Cut Files", "Copy Files", "Paste Files"],
    );
    let choose = |s: &str| {
        let mut e = explorer(cut());
        e.explorer.panel.as_mut().unwrap().reveal(Path::new(s));
        e
    };
    t.eq(9369, ops(&choose(SRC).update(Ctrl('v'))), [moved()]);
    let mut e = choose(READ);
    e.update(Ctrl('x'));
    t.eq(9370, paths(&e), [Path::new(READ)]);
    let mut e = choose(SRC);
    e.update(Function(10, SHIFT));
    t.ok(9371, options.iter().all(|s| labels(&e).contains(s)));
}
#[path = "file_drag.rs"]
mod drag;
pub(crate) fn run(t: &mut Checks) {
    drag::run(t);
    clip(t);
    rules(t);
    hub(t);
}
