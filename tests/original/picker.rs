//! Spec.hs cached ranking and streaming picker. Send a capped discovery
//! packet through the walker's ordinary result channel.
use super::{Discovery, Walk};
use crate::{
    editor::{Editor, Effect},
    input::Key,
    original::{Checks, editor::editor},
    picker::{Picker, fuzzy, fuzzy_match},
};
use std::{
    sync::{Arc, mpsc},
    time::Duration,
};
fn blank() -> Picker {
    Picker::new("/w".into(), false, vec![])
}
fn files(p: &mut Picker, paths: &[&str]) {
    p.add_files(paths.iter().map(|s| p.root.join(s)).collect())
}
fn query(p: &mut Picker, s: &str) {
    p.field.text = s.into();
    p.rerank()
}
fn label(p: &Picker) -> Option<&str> {
    p.pick().map(|e| e.label.as_str())
}
fn fuzzy_cases(t: &mut Checks) {
    t.ok(3480, fuzzy("edi", "src/Editor.hs").is_some());
    t.ok(3481, fuzzy("zzz", "src/Editor.hs").is_none());
    t.ok(3482, fuzzy("EDI", "src/editor.hs").is_some());
    t.ok(
        3483,
        fuzzy("edit", "src/Editor.hs") > fuzzy("edit", "extra/dir/notes.txt"),
    );
    t.ok(
        3484,
        fuzzy("app", "src/App.hs") > fuzzy("app", "a/p/p/x.txt"),
    );
    t.eq(
        3485,
        fuzzy_match("cfg", "src/ConfigFile.hs").map(|x| x.1.len()),
        Some(3),
    );
    let mut p = blank();
    p.seed(["/w/recent.txt".into()]);
    files(&mut p, &["src/App.hs", "src/Editor.hs", "README.md"]);
    t.eq(3486, label(&p), Some("recent.txt"));
    query(&mut p, "edit");
    t.eq(3487, label(&p), Some("src/Editor.hs"));
    files(&mut p, &["docs/editing.md"]);
    t.ok(
        3488,
        p.ranked
            .iter()
            .any(|&(_, i)| p.entries[i].label == "docs/editing.md"),
    );
    t.eq(3489, p.total, 2);
    let mut p = blank();
    files(&mut p, &["long.txt", "longer.txt"]);
    p.select(1, 10);
    files(&mut p, &["x"]);
    t.eq(3490, label(&p), Some("longer.txt"));
    let mut p = blank();
    p.add_files((1..=500).map(|i| format!("/w/a{i}").into()).collect());
    query(&mut p, "a");
    query(&mut p, "a499");
    let n = p.total;
    query(&mut p, "a");
    t.eq(3491, (n, p.total), (1, 500));
    let mixed = [
        "path/Editor.hs",
        "src/EditorEdit.hs",
        "editor/Stuff",
        "Σ/Editor.hs",
        "a_bCd",
        "a.B-c",
        "A/B/a-b",
    ];
    let mut p = blank();
    files(&mut p, &mixed);
    for (idx, q) in ["edi", "ed", "e", "a", "ab", "Σ", "B", "no"]
        .into_iter()
        .enumerate()
    {
        query(&mut p, q);
        let mut got = p
            .ranked
            .iter()
            .map(|&(score, i)| (score, p.entries[i].label.as_str(), p.positions(i)))
            .collect::<Vec<_>>();
        let mut expected = mixed
            .iter()
            .filter_map(|&s| fuzzy_match(q, s).map(|(score, pos)| (score, s, pos)))
            .collect::<Vec<_>>();
        got.sort();
        expected.sort();
        t.eq(3492 + idx, got, expected);
    }
}
fn opened() -> (Editor, Vec<Effect>) {
    let mut e = editor("");
    e.doc_mut().path = Some("/w/x.txt".into());
    let fx = e.update(Key::Ctrl('p'));
    (e, fx)
}
pub(crate) fn run(t: &mut Checks) {
    fuzzy_cases(t);
    let (mut e, fx) = opened();
    t.ok(3500, e.picker.is_some());
    t.ok(3501, fx.contains(&Effect::Walk("/w".into())));
    let mut walk = Walk::default();
    let (tx, rx) = mpsc::channel();
    walk.job.notify_on_finish(Arc::new(move || {
        let _ = tx.send(());
    }));
    walk.job
        .start(|_, out| out.send(Discovery::Done(true)).unwrap());
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    walk.tick(&mut e);
    t.ok(3503, e.picker.as_ref().is_some_and(|p| p.truncated));
    for (i, k) in [Key::Enter, Key::Esc, Key::Ctrl('p')]
        .into_iter()
        .enumerate()
    {
        let (mut e, _) = opened();
        files(e.picker.as_mut().unwrap(), &["a.txt", "b/c.hs"]);
        let fx = e.update(k);
        match i {
            0 => {
                t.ok(3504, fx.contains(&Effect::Open("/w/a.txt".into())));
                t.ok(3505, e.picker.is_none());
            }
            1 => {
                t.eq(3502, fx, [Effect::CancelWalk]);
                t.ok(3506, e.picker.is_none());
            }
            _ => t.ok(3507, e.picker.is_none()),
        }
    }
    commands(t);
    folder_walk(t);
}

fn commands(t: &mut Checks) {
    let start = || {
        let mut e = editor("hello");
        e.doc_mut().path = Some("/w/a.txt".into());
        e
    };
    let cmd = || {
        let mut e = start();
        e.update(Key::Ctrl('p'));
        e.update(Key::Char('>'));
        e
    };
    let mut e = cmd();
    let p = e.picker.as_ref().unwrap();
    t.ok(3715, p.command_mode());
    t.ok(3716, p.total > 30);
    t.ok(3717, label(p).is_some_and(|s| s.starts_with("File: ")));
    for c in "word wrap".chars() {
        e.update(Key::Char(c));
    }
    t.ok(
        3718,
        e.picker
            .as_ref()
            .and_then(label)
            .is_some_and(|s| s.contains("Word Wrap")),
    );
    e.update(Key::Enter);
    t.ok(3719, e.config.wrap);
    t.ok(3720, e.picker.is_none());
    let mut e = start();
    t.ok(3721, e.update(Key::CtrlShift('p')).is_empty());
    t.ok(3723, e.picker.as_ref().is_some_and(Picker::command_mode));
    t.ok(
        3722,
        e.update(Key::Backspace)
            .iter()
            .any(|f| matches!(f, Effect::Walk(_))),
    );
    let mut e = cmd();
    e.update(Key::Backspace);
    t.ok(3724, e.picker.as_ref().is_none_or(|p| !p.command_mode()));
}

fn folder_walk(t: &mut Checks) {
    use crate::folder::{
        Visit,
        original_dir_sort::{folder, get, gfx, names},
    };
    use crate::original::{Scratch, editor::keys};
    let root = Scratch::new();
    let mut e = gfx(40, 120);
    e.folder_ready(root.0.clone(), vec![], Visit::Open);
    e.update(Key::Char('/'));
    let batch = |names: &[&str]| Discovery::Files(names.iter().map(|s| root.0.join(s)).collect());
    get(&mut e).search_batch(batch(&["src/Main.hs", "docs/manual.md", "src/Util.hs"]));
    keys(&mut e, "util".chars().map(Key::Char));
    let generation = |e: &Editor| folder(e).search.as_ref().unwrap().generation;
    let old = (e.doc().id, generation(&e) - 1);
    let mut walk = Walk {
        folder: Some(old),
        ..Default::default()
    };
    let late = batch(&["zzz/util.c"]);
    let (tx, rx) = mpsc::channel();
    walk.job.start(move |_, send| {
        send.send(late).unwrap();
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    // The stale packet is already queued when ownership changes.
    walk.tick(&mut e);
    t.ok(
        8991,
        walk.folder != Some(old) && names(folder(&e)) == ["Util.hs"],
    );
    e.update(Key::Esc);
    walk.tick(&mut e);
    e.update(Key::Char('/'));
    get(&mut e).search_batch(batch(&["sub/one.hs", "sub/two.hs", "sub/three.hs"]));
    e.update(Key::Char('s'));
    e.update(Key::Nav(crate::input::Nav::Down, Default::default()));
    // Replacing the listing by hits has moved the folder revision
    // one past the original walk (gen+1 in the reference).
    let old = generation(&e);
    let interrupted = folder(&e).revision;
    let before = walk.starts;
    get(&mut e).park_search();
    walk.tick(&mut e);
    walk.tick(&mut e);
    let s = folder(&e).search.as_ref().unwrap();
    t.eq(
        9106,
        (
            interrupted - old,
            generation(&e) - old,
            s.picker.field.text.as_str(),
            walk.starts - before,
        ),
        (1, 2, "s", 1),
    );
}
