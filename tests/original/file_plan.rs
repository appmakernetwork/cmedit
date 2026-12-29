//! FileOpsSpec plans. Build a real scratch tree so the driver's metadata,
//! identities, destination checks and dialogs all participate. Intercept
//! each FileBatch before dispatch to inspect the actual chosen filenames.
use super::{collisions, keep_both, prepare};
use crate::{
    browser::Operation::{self, *},
    dialog::Kind,
    editor::{Editor, Effect},
    file_ops::{available_copy, perform},
    folder::{Visit, original_dir_sort::gfx},
    input::Key,
    original::{Checks, Scratch, dir_view::ops},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn fixture() -> Scratch {
    let r = Scratch::new();
    for d in ["s", "x", "y", "d/photos", "d/deep/deep"] {
        fs::create_dir_all(r.0.join(d)).unwrap();
    }
    for n in [
        "s/a.txt",
        "s/photos",
        "s/new.txt",
        "d/a.txt",
        "d/here.txt",
        "x/r.md",
        "y/r.md",
    ] {
        r.file(n, b"x");
    }
    r
}
fn listing(path: &Path) -> Editor {
    let mut e = gfx(40, 120);
    let list = super::super::folder::listing(path, &|| false).unwrap();
    e.folder_ready(path.into(), list, Visit::Open);
    e
}
fn paste(root: &Scratch, paths: &[&str], cut: bool) -> (Editor, Vec<Operation>) {
    let mut e = listing(&root.0.join("d"));
    e.explorer.files = paths.iter().map(|p| root.0.join(p)).collect();
    e.explorer.clip = Some((e.explorer.files[0].clone(), cut));
    let out = ops(&e.update(Key::Ctrl('v')));
    let out = super::plan(&mut e, out).unwrap();
    (e, out)
}
fn answers(e: &Editor) -> Vec<&str> {
    e.dialog
        .as_ref()
        .map_or_else(Vec::new, |d| d.buttons.iter().map(String::as_str).collect())
}
fn message(e: &Editor) -> &str {
    e.dialog.as_ref().map_or(&e.status, |d| &d.message)
}
fn choose(e: &mut Editor, button: &str, all: bool) -> Option<Vec<Operation>> {
    let d = e.dialog.as_mut()?;
    let i = d.buttons.iter().position(|v| v == button)?;
    if all {
        d.checks.first_mut()?.1 = true;
    }
    d.focus = d.buttons_start() + i;
    match e.update(Key::Enter).into_iter().next()? {
        Effect::FileBatch(ops) => Some(ops),
        Effect::KeepBoth(ops, indices) => keep_both(ops, &indices).ok(),
        _ => None,
    }
}
fn pending(e: &Editor, ops: &[Operation]) -> Vec<usize> {
    collisions(e, ops).map(|v| v.index).collect()
}
fn steps(root: &Scratch, ops: &[Operation]) -> Vec<(String, String, bool)> {
    let name = |p: &Path| {
        p.strip_prefix(&root.0)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    ops.iter()
        .filter_map(|op| match op {
            Move(s, d) | Copy(s, d) => Some((name(s), name(d), false)),
            Duplicate(s) => Some((name(s), name(&available_copy(s).ok()?), false)),
            Replace(s, d, _, _) => Some((name(s), name(d), true)),
            _ => None,
        })
        .collect()
}
fn step(a: &str, b: &str, r: bool) -> (String, String, bool) {
    (a.into(), b.into(), r)
}
fn plans(t: &mut Checks, r: &Scratch) {
    let src = [
        "s/a.txt",
        "s/photos",
        "s/new.txt",
        "d/here.txt",
        "s/gone.txt",
    ];
    let (mut e, items) = paste(r, &src, true);
    let clashes = collisions(&e, &items)
        .map(|c| {
            (
                c.index,
                items[c.index]
                    .transfer()
                    .unwrap()
                    .1
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                !c.folder,
            )
        })
        .collect::<Vec<_>>();
    // The reference checks target kinds independently of replaceability.
    let classified = clashes == [(0, "a.txt".into(), true), (1, "photos".into(), false)];
    let active = steps(r, &items);
    t.eq(9325, (classified, active.len()), (true, 3));
    t.eq(
        9326,
        (
            active.iter().all(|v| v.0 != "d/here.txt"),
            active.iter().all(|v| v.0 != "s/gone.txt"),
            e.status.contains("gone.txt"),
        ),
        (true, true, true),
    );
    t.eq(9327, pending(&e, &items), [0, 1]);
    let (mut copy, same) = paste(r, &["d/a.txt"], false);
    let same = prepare(&mut copy, same);
    t.eq(
        9328,
        same.as_deref().map(|s| steps(r, s)),
        Some(vec![step("d/a.txt", "d/a-copy.txt", false)]),
    );
    let deep = "d/deep/deep";
    let (mut inside, over) = paste(r, &[deep], true);
    let _ = prepare(&mut inside, over);
    t.eq(9329, answers(&inside), ["Keep Both", "Skip", "Cancel"]);
    let ask = |e: &mut Editor| prepare(e, items.clone());
    assert!(ask(&mut e).is_none());
    t.eq(
        9330,
        answers(&e),
        ["Keep Both", "Replace", "Skip", "Cancel"],
    );
    let one = choose(&mut e, "Replace", false).unwrap();
    t.eq(9331, pending(&e, &one), [1]);
    ask(&mut e);
    let skipped = choose(&mut e, "Skip", true);
    t.eq(
        9332,
        skipped.as_ref().map(|ops| pending(&e, ops)),
        Some(vec![]),
    );
    let (mut mixed, over) = paste(r, &["s/a.txt", deep], true);
    prepare(&mut mixed, over);
    let all = choose(&mut mixed, "Replace", true);
    t.eq(
        9333,
        all.as_ref().map(|ops| pending(&mixed, ops)),
        Some(vec![1]),
    );
    prepare(&mut e, one);
    let kept = choose(&mut e, "Keep Both", false);
    t.eq(
        9334,
        kept.as_ref().map(|ops| steps(r, ops)),
        Some(vec![
            step("s/a.txt", "d/a.txt", true),
            step("s/photos", "d/photos-copy", false),
            step("s/new.txt", "d/new.txt", false),
        ]),
    );
    t.eq(
        9335,
        skipped
            .as_ref()
            .map(|ops| steps(r, ops).into_iter().map(|v| v.0).collect::<Vec<_>>()),
        Some(vec!["s/new.txt".to_owned()]),
    );
    let twins = ["x/r.md", "y/r.md"];
    let (mut e, pair) = paste(r, &twins, false);
    let ordinary = prepare(&mut e, pair.clone());
    t.eq(
        9336,
        ordinary.as_ref().map(|ops| steps(r, ops)),
        Some(vec![
            step("x/r.md", "d/r.md", false),
            step("y/r.md", "d/r-copy.md", false),
        ]),
    );
    r.file("d/r.md", "existing");
    prepare(&mut e, pair);
    // Supply the same answer to each question if asked separately.
    let mut replaced = choose(&mut e, "Replace", false).unwrap();
    if !pending(&e, &replaced).is_empty() {
        prepare(&mut e, replaced);
        replaced = choose(&mut e, "Replace", false).unwrap();
    }
    t.eq(
        9337,
        steps(r, &replaced),
        [
            step("x/r.md", "d/r.md", true),
            step("y/r.md", "d/r-copy.md", false),
        ],
    );
    let (mut dir, items) = paste(r, &["s/photos"], true);
    fs::remove_file(r.0.join("s/photos")).unwrap();
    fs::create_dir(r.0.join("s/photos")).unwrap();
    prepare(&mut dir, items);
    t.ok(
        9341,
        message(&dir).contains("everything in it") && message(&dir).contains("not merged"),
    );
    let (mut file, items) = paste(r, &["s/a.txt", "s/photos"], true);
    fs::remove_dir(r.0.join("s/photos")).unwrap();
    r.file("s/photos", "file");
    prepare(&mut file, items);
    let one = choose(&mut file, "Replace", false).unwrap();
    prepare(&mut file, one);
    t.ok(
        9342,
        message(&file).contains("A folder named") && message(&file).contains("puts this file"),
    );
    r.file("d/photos/pic.jpg", "other source");
    let (mut mixed, items) = paste(r, &["s/photos", "d/photos/pic.jpg"], true);
    prepare(&mut mixed, items);
    t.ok(
        9397,
        matches!(
            mixed.dialog.as_ref().map(|d| &d.kind),
            Some(Kind::FileClash(_, clashes)) if clashes[0].index==0 && clashes[0].contains_source && clashes[0].stamp.is_none()
        ) && !answers(&mixed).contains(&"Replace"),
    );
}
fn copies(t: &mut Checks) {
    let d = Scratch::new();
    let candidate = |name: &str| {
        available_copy(&d.0.join(name))
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    for p in [
        "a.tar-copy.gz",
        "a.tar-copy2.gz",
        ".env-copy",
        "a-copy.txt",
        "a-copy2.txt",
    ] {
        d.file(p, b"");
    }
    fs::create_dir(d.0.join("my.folder")).unwrap();
    t.eq(
        9338,
        ["notes.txt", "a.tar.gz", "my.folder", ".env"].map(candidate),
        [
            "notes-copy.txt",
            "a.tar-copy3.gz",
            "my.folder-copy",
            ".env-copy2",
        ],
    );
    t.eq(9339, candidate("a.txt"), "a-copy3.txt");
    fs::create_dir(d.0.join("w")).unwrap();
    let p = d.file("w/a.txt", "example");
    let result = perform(&Duplicate(p), &Default::default(), |_, _| {});
    t.eq(
        9340,
        result
            .ok()
            .and_then(|p| p.strip_prefix(&d.0).ok().map(PathBuf::from)),
        Some("w/a-copy.txt".into()),
    );
}
#[path = "file_run.rs"]
mod jobs;
#[path = "file_fs.rs"]
mod paths;
pub(crate) fn run(t: &mut Checks) {
    paths::run(t);
    jobs::run(t);
    plans(t, &fixture());
    copies(t);
}
