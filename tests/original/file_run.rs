//! FileOpsSpec run/cancel, progress, result publication and replaced
//! documents. Use real worker channels for stale replies. The control
//! cases inject successful or failed results at the same channel boundary.
use super::super::{FileEvent, FileResult, Jobs, Progress, Report, apply, open_docs, tick};
use super::{answers, listing, message, paste};
use crate::{
    browser::{
        self,
        Operation::{self, Move, Replace},
        Target,
    },
    dialog::Kind,
    editor::{Editor, Effect},
    file,
    folder::original_dir_sort::{folder, get, right},
    input::{Key, Nav},
    original::{Checks, Scratch, editor::editor, panel::SHIFT},
};
use std::{
    fs, io,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const TIME: Duration = Duration::from_secs(10);
fn post(jobs: &mut Jobs, event: FileEvent) {
    let (tx, rx) = mpsc::channel();
    jobs.file.start(move |_, send| {
        send.send(event).unwrap();
        tx.send(()).unwrap();
    });
    rx.recv_timeout(TIME).unwrap();
}
fn send(e: &mut Editor, jobs: &mut Jobs, event: FileEvent) {
    post(jobs, event);
    assert!(tick(e, jobs));
}
fn active(r: &Scratch) -> Editor {
    let mut e = listing(&r.0.join("s"));
    e.file_work = true;
    e
}
fn moved(r: &Scratch, source: &str, dest: &str, problem: Option<&str>) -> FileResult {
    let path = r.0.join(dest);
    let op = Move(r.0.join(source), path.clone());
    (
        op,
        problem.map_or(Ok(path), |s| Err(io::Error::other(s.to_owned()))),
    )
}
fn reports(t: &mut Checks, r: &Scratch) {
    let report = |results, cancelled, skipped, leftovers| {
        let mut e = active(r);
        send(
            &mut e,
            &mut Jobs::default(),
            FileEvent::Done(
                results,
                cancelled,
                Report {
                    dest: r.0.join("d/photos"),
                    skipped,
                    leftovers,
                },
            ),
        );
        message(&e).replace(r.0.to_str().unwrap(), "")
    };
    let ok = |s: &str| moved(r, &format!("s/{s}"), &format!("d/{s}"), None);
    let fail = |s: &str, why: &str| moved(r, &format!("s/{s}"), &format!("d/{s}"), Some(why));
    t.eq(
        9343,
        report(
            vec![moved(r, "s/a.txt", "d/photos/a.txt", None)],
            false,
            0,
            vec![],
        ),
        "Moved “a.txt” to “photos”",
    );
    // As in FileOpsSpec, the report carries the requested destination and
    // skipped count separately from the two successful step paths.
    let ready = vec![ok("a"), ok("b")];
    t.eq(
        9344,
        report(ready, false, 1, vec![]),
        "Moved 2 items to “photos”; skipped 1",
    );
    t.eq(
        9345,
        report(
            vec![ok("a"), fail("b", "Permission denied"), fail("c", "x")],
            false,
            0,
            vec![],
        ),
        "Moved 1 of 3; could not move b: Permission denied (+1 more)",
    );
    t.eq(
        9346,
        report(vec![ok("a"), fail("b", "Cancelled")], true, 0, vec![]),
        "Cancelled: moved 1 of 2",
    );
    r.file("d/.a.cmedit-old", "old");
    t.eq(9347,report(vec![ok("a")],false,0,vec![(r.0.join("d/.a.cmedit-old"),"could not delete the replaced item: busy".into())]),"Moved “a” to “photos”; left behind: /d/.a.cmedit-old (could not delete the replaced item: busy)");
    let mut e = active(r);
    send(
        &mut e,
        &mut Jobs::default(),
        FileEvent::Progress(Progress {
            moving: false,
            index: 1,
            count: 3,
            done: 2 * 1024 * 1024,
            total: 10 * 1024 * 1024,
        }),
    );
    t.eq(
        9348,
        e.status,
        "Copying 2 of 3 items · 2.0 MB of 10.0 MB — Esc to cancel",
    );
}
fn clash(t: &mut Checks) {
    let r = Scratch::new();
    fs::create_dir(r.0.join("d")).unwrap();
    fs::create_dir(r.0.join("s")).unwrap();
    let src = r.file("s/main.hs", "source");
    let target = r.file("d/main.hs", "target");
    let ask = || {
        let (mut e, items) = paste(&r, &["s/main.hs"], true);
        let mut jobs = Jobs::default();
        apply(&mut e, vec![Effect::FileBatch(items)], &mut jobs);
        (e, jobs)
    };
    let (mut e, mut jobs) = ask();
    t.eq(
        9372,
        (
            e.dialog
                .as_ref()
                .is_some_and(|d| matches!(d.kind, Kind::FileClash(..))),
            jobs.file.running(),
            answers(&e),
        ),
        (true, false, vec!["Keep Both", "Replace", "Skip", "Cancel"]),
    );
    let (mut cancel, j) = ask();
    let fx = cancel.update(Key::Esc);
    t.ok(
        9375,
        fx.is_empty()
            && !j.file.running()
            && !cancel.file_work
            && cancel.dialog.is_none()
            && cancel.explorer.clip.is_some()
            && src.exists(),
    );
    let fx = e.update(Key::Enter);
    let keep = matches!(fx.as_slice(), [Effect::KeepBoth(_, indices)] if indices==&[0]);
    apply(&mut e, fx, &mut jobs);
    let launched = keep && e.file_work && jobs.file.running() && e.dialog.is_none();
    t.ok(
        9374,
        e.explorer.clip.is_none() && e.explorer.files.is_empty(),
    );
    let start = Instant::now();
    while e.file_work {
        tick(&mut e, &mut jobs);
        assert!(start.elapsed() < TIME);
        thread::yield_now();
    }
    t.ok(
        9373,
        launched
            && !src.exists()
            && fs::read(&target).unwrap() == b"target"
            && fs::read(r.0.join("d/main-copy.hs")).is_ok_and(|v| v == b"source"),
    );
    t.ok(9380, !e.file_work && e.status.contains("Moved"));
    for name in ["d/a", "d/b", "s/a", "s/b"] {
        r.file(name, "content");
    }
    let (mut e, ops) = paste(&r, &["s/a", "s/b"], false);
    apply(&mut e, vec![Effect::FileBatch(ops)], &mut jobs);
    let has_all = e.dialog.as_ref().is_some_and(|d| d.checks.len() == 1);
    let answer = super::choose(&mut e, "Replace", true);
    t.ok(
        9376,
        has_all
            && answer.is_some_and(|v| v.len() == 2 && v.iter().all(|op| matches!(op, Replace(..)))),
    );
    r.file("s/main.hs", "source");
    let (_, ops) = paste(&r, &["s/main.hs"], true);
    let mut e = editor("saved");
    e.doc_mut().path = Some(target);
    e.update(Key::Char('x'));
    assert!(e.doc().modified());
    apply(&mut e, vec![Effect::FileBatch(ops)], &mut jobs);
    t.ok(
        9392,
        !answers(&e).contains(&"Replace") && message(&e).contains("unsaved changes"),
    );
}

fn in_explorer(r: &Scratch) -> Editor {
    let mut e = active(r);
    let dir = r.0.join("s");
    e.listed(
        Target::Explorer,
        dir.clone(),
        vec![browser::Entry {
            bytes: 0,
            path: dir.join("a.txt"),
            dir: false,
        }],
        true,
    );
    e
}
fn failed(r: &Scratch) -> FileEvent {
    FileEvent::Done(
        vec![moved(r, "s/main.hs", "d/main.hs", Some("denied"))],
        false,
        Default::default(),
    )
}
fn finishes(t: &mut Checks, r: &Scratch) {
    let mut e = active(r);
    let mut jobs = Jobs::default();
    send(&mut e, &mut jobs, failed(r));
    t.ok(
        9381,
        e.dialog
            .as_ref()
            .is_some_and(|d| d.message.contains("denied")),
    );
    e.update(Key::Enter);
    t.ok(
        9382,
        e.dialog.is_none() && !e.explorer.focused && e.doc().folder.is_some(),
    );
    let mut doc = editor("text");
    doc.file_work = true;
    send(&mut doc, &mut jobs, failed(r));
    t.ok(
        9383,
        doc.dialog.is_none() && doc.status.contains("could not move"),
    );
    let mut exp = in_explorer(r);
    send(&mut exp, &mut jobs, failed(r));
    let asked = exp.dialog.is_some();
    exp.update(Key::Enter);
    t.ok(9384, asked && exp.explorer.focused && exp.dialog.is_none());
}
fn cancellation(t: &mut Checks, r: &Scratch) {
    let mut e = active(r);
    let mut jobs = Jobs::default();
    send(
        &mut e,
        &mut jobs,
        FileEvent::Progress(Progress {
            moving: true,
            index: 0,
            count: 1,
            done: 10,
            total: 100,
        }),
    );
    let progress = e.status.contains("Moving 1 of 1 item");
    let old = e.status.clone();
    // A generation change drops the old channel and all queued packets.
    post(
        &mut jobs,
        FileEvent::Progress(Progress {
            moving: true,
            index: 0,
            count: 1,
            done: 50,
            total: 100,
        }),
    );
    jobs.file.start(|_, _| {});
    tick(&mut e, &mut jobs);
    t.eq(9377, (progress, e.status == old), (true, true));
    let esc = e.update(Key::Esc);
    let cancel = esc.contains(&Effect::CancelFiles);
    apply(&mut e, esc, &mut jobs);
    t.eq(9378, (cancel, e.status.as_str()), (true, "Cancelling…"));
    let mut doc = editor("text");
    doc.file_work = true;
    t.ok(9385, !doc.update(Key::Esc).contains(&Effect::CancelFiles));
    let mut marked = active(r);
    get(&mut marked).selected = 1;
    marked.update(Key::Nav(Nav::Right, SHIFT));
    let had = folder(&marked).marks.len() > 1;
    let esc = marked.update(Key::Esc);
    t.eq(
        9386,
        (
            had,
            esc.contains(&Effect::CancelFiles),
            folder(&marked).marks.len(),
        ),
        (true, false, 0),
    );
    let mut exp = in_explorer(r);
    let stop = exp.update(Key::Esc);
    t.ok(9387, stop.contains(&Effect::CancelFiles));
    apply(&mut exp, stop, &mut jobs);
    t.ok(
        9388,
        !exp.update(Key::Esc).contains(&Effect::CancelFiles) && !exp.explorer.focused,
    );

    let mut quit = active(r);
    let effects = quit.update(Key::Ctrl('q'));
    let quitting = apply(&mut quit, effects, &mut jobs);
    let offered = quit
        .dialog
        .as_ref()
        .is_some_and(|d| d.buttons.iter().any(|s| s.contains("Quit")));
    t.ok(9389, offered && !quitting);
    let confirm = quit.update(Key::Enter);
    t.ok(9390, offered && apply(&mut quit, confirm, &mut jobs));
    let mut e = active(r);
    let effects = e.update(Key::Ctrl('q'));
    let quitting = apply(&mut e, effects, &mut jobs);
    let asked = e.dialog.is_some();
    let esc = e.update(Key::Esc);
    t.ok(
        9391,
        asked
            && !quitting
            && !esc.contains(&Effect::CancelFiles)
            && !apply(&mut e, esc, &mut jobs)
            && e.dialog.is_none()
            && e.file_work,
    );
    let mut e = active(r);
    post(
        &mut jobs,
        FileEvent::Done(vec![], false, Default::default()),
    );
    jobs.file.start(|_, _| {});
    tick(&mut e, &mut jobs);
    t.ok(9398, e.file_work);
    let tile = e.grid().unwrap().rect(0, 3).unwrap();
    right(&mut e, tile.x + 2, tile.y + 1);
    t.ok(
        9399,
        e.menu
            .as_ref()
            .is_some_and(|m| m.items.iter().any(|i| i.label == "Cancel Move or Copy")),
    );
    // Keep a first worker in flight while attempting a second operation.
    let mut e = active(r);
    let (tx, rx) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    jobs.file.start(move |_, _| {
        tx.send(()).unwrap();
        gate.recv_timeout(TIME).unwrap();
    });
    rx.recv_timeout(TIME).unwrap();
    let rejected = r.0.join("d/second");
    let again = Operation::Copy(r.0.join("s/a.txt"), rejected.clone());
    apply(&mut e, vec![Effect::FileBatch(vec![again])], &mut jobs);
    let says = e.status.contains("still running");
    release.send(()).unwrap();
    drop(jobs);
    t.eq(9379, (!rejected.exists(), says), (true, true));
}
fn documents(t: &mut Checks, r: &Scratch) {
    let source = r.file("s/a.txt", "new");
    let dest = r.file("d/a.txt", "original");
    let mut e = editor("saved");
    e.update(Key::Char('x'));
    assert!(e.doc().modified());
    e.doc_mut().id = 7;
    e.doc_mut().path = Some(dest.clone());
    for (id, path) in [(8, r.0.join("d/b.txt")), (9, dest.clone())] {
        let mut d = editor("plain").docs.remove(0);
        d.id = id;
        d.path = Some(path);
        e.docs.push(d);
    }
    t.eq(9393, open_docs(&e, &dest).collect::<Vec<_>>(), [7, 9]);
    let stamp = file::stamp(&dest).unwrap().unwrap();
    let op = Replace(source.clone(), dest.clone(), stamp, false);
    e.file_op_done(op, dest.clone());
    t.eq(
        9394,
        (e.doc().path.is_none(), e.doc().modified()),
        (true, true),
    );
    t.eq(9395, open_docs(&e, &dest).count(), 1);
    e.doc_mut().mark_saved();
    e.doc_mut().path = Some(source.clone());
    e.file_op_done(Replace(source, dest.clone(), stamp, true), dest.clone());
    t.eq(9396, open_docs(&e, &dest).collect::<Vec<_>>(), [7]);
}
pub(super) fn run(t: &mut Checks) {
    let r = super::fixture();
    reports(t, &r);
    clash(t);
    finishes(t, &r);
    cancellation(t, &r);
    documents(t, &r);
}
