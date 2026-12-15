//! Spec.hs disk polling and recovery of the previous version after reload.
//! Write distinct timestamps so the tests need no timer delays or race with
//! the debounce interval. Drive the same file reader as the application.
use super::{
    loader::{Loader, Target},
    poll::Poll,
};
use crate::{
    buffer::{Buffer, Pos},
    document::Document,
    editor::Editor,
    file,
    input::Key,
    original::{Checks, Scratch},
    render::{self, Screen},
};
use std::{
    fs::{self, File},
    path::Path,
    time::{Duration, Instant, SystemTime},
};
const BEFORE: &str = "one\ntwo\nthree";
const AFTER: &str = "one\nTWO\nthree\nfour";

fn write(path: &Path, text: impl AsRef<[u8]>, time: u64) {
    fs::write(path, text).unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(time))
        .unwrap();
}
fn loaded(path: &Path, text: &str) -> Editor {
    write(path, text, 100);
    let mut e = Editor::new(24, 80, Default::default());
    e.config.auto_reload = true;
    e.loaded(file::open(path, false).unwrap());
    e
}
fn changed(path: &Path) -> Editor {
    let e = loaded(path, BEFORE);
    write(path, AFTER, 200);
    e
}
fn drain(p: &mut Poll, e: &mut Editor) {
    let start = Instant::now();
    while p.reading() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "file reader did not settle"
        );
        p.tick(e);
        std::thread::yield_now()
    }
}
fn replacement(s: &str) -> Document {
    Document::new(Buffer::new(s), Default::default())
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    let path = tmp.0.join("r.txt");
    let a = tmp.0.join("a.txt");
    let mut e = loaded(&a, "aaa");
    let mut b = replacement("bbb");
    b.path = Some(tmp.0.join("b.txt"));
    e.loaded(b);
    write(&a, "updated", 200);
    Poll::default().tick(&mut e);
    t.ok(
        266,
        e.docs
            .iter()
            .any(|d| d.path.as_ref() == Some(&a) && d.disk_changed),
    );
    t.ok(267, !e.doc().disk_changed);
    let mut e = loaded(&a, "aaa");
    write(&a, "updated", 200);
    e.status.clear();
    e.config.auto_reload = false;
    Poll::default().tick(&mut e);
    t.ok(268, e.doc().disk_changed);
    t.ok(269, e.status.contains("changed on disk"));
    let mut e = changed(&path);
    let mut p = Poll::default();
    e.status.clear();
    p.tick(&mut e);
    t.ok(270, p.reading());
    t.ok(291, e.doc().disk_changed && !e.status.contains("Revert"));
    drain(&mut p, &mut e);
    t.eq(276, e.doc().buffer.text(), AFTER);
    t.ok(
        277,
        !e.doc().modified()
            && !e.doc().disk_changed
            && e.doc().stamp == file::stamp(&path).unwrap(),
    );
    t.ok(278, e.status.contains("Ctrl+Z"));
    t.eq(279, e.doc().history_depths().0, 1);
    e.update(Key::Ctrl('z'));
    t.eq(280, e.doc().buffer.text(), BEFORE);
    t.ok(281, e.doc().modified());
    let marker = e.doc().reload_markers().1;
    e.update(Key::Ctrl('y'));
    t.ok(282, e.doc().buffer.text() == AFTER && !e.doc().modified());
    t.ok(283, marker && e.doc().reload_markers().0);
    let mut e = loaded(&path, BEFORE);
    let mut p = Poll::default();
    p.tick(&mut e);
    t.ok(271, !p.reading());
    let mut e = changed(&path);
    e.config.auto_reload = false;
    let mut p = Poll::default();
    p.tick(&mut e);
    t.ok(272, !p.reading());
    t.ok(292, e.status.contains("Revert"));
    let mut e = changed(&path);
    e.update(Key::Char('x'));
    let mut p = Poll::default();
    p.tick(&mut e);
    t.ok(273, !p.reading());
    let mut e = loaded(&path, BEFORE);
    write(&path, "zzz", 200);
    let mut p = Poll::default();
    p.tick(&mut e);
    assert!(p.reading());
    e.update(Key::Char('x'));
    let dirty = e.doc().buffer.text().into_owned();
    drain(&mut p, &mut e);
    t.eq(274, e.doc().buffer.text(), dirty);
    let other = tmp.0.join("other.txt");
    let mut e = loaded(&other, BEFORE);
    write(&other, "zzz", 200);
    let mut p = Poll::default();
    p.tick(&mut e);
    assert!(p.reading());
    write(&path, BEFORE, 100);
    e.loaded(file::open(&path, false).unwrap());
    drain(&mut p, &mut e);
    t.eq(275, e.doc().buffer.text(), BEFORE);
    let mut e = loaded(&path, BEFORE);
    write(&path, BEFORE, 300);
    let mut p = Poll::default();
    p.tick(&mut e);
    drain(&mut p, &mut e);
    t.ok(
        284,
        e.doc().history_depths().0 == 0
            && !e.doc().disk_changed
            && e.doc().stamp == file::stamp(&path).unwrap(),
    );
    let mut e = loaded(&path, BEFORE);
    e.update(Key::Char('q'));
    e.doc_mut().mark_saved();
    e.doc_mut().reload(replacement("A"));
    t.eq(285, e.doc().history_depths().0, 2);
    e.doc_mut().reload(replacement("B"));
    t.eq(286, e.doc().history_depths().0, 1);
    e.update(Key::Ctrl('z'));
    t.eq(287, e.doc().buffer.text(), "A");
    for (id, from, to, s) in [
        (
            288,
            Pos::start(2),
            Pos::start(4),
            "one\ntwo\nthree\nfour\nfive",
        ),
        (289, Pos::new(1, 2), Pos::new(1, 2), "one\ntwo\nthree\nfour"),
        (290, Pos::new(2, 3), Pos::new(0, 1), "x"),
    ] {
        let mut d = replacement(BEFORE);
        d.cursor = from;
        d.reload(replacement(s));
        t.eq(id, d.cursor, to)
    }
    let mut e = loaded(&path, BEFORE);
    write(&path, b"\x7fELF\0\x01\x02", 200);
    let mut p = Poll::default();
    p.tick(&mut e);
    drain(&mut p, &mut e);
    t.ok(293, e.status.contains("Revert"));
    let path = tmp.0.join("t.csv");
    let mut e = loaded(&path, "a,b\n1,2");
    write(&path, "a,b\n1,2\n3,4", 200);
    let mut p = Poll::default();
    p.tick(&mut e);
    drain(&mut p, &mut e);
    let rows = |e: &Editor| e.doc().table.as_ref().map(|t| t.rows());
    t.ok(294, e.doc().table.is_some());
    t.eq(295, rows(&e), Some(3));
    t.ok(296, !e.doc().modified());
    e.update(Key::Ctrl('z'));
    t.eq(297, rows(&e), Some(2));
    t.ok(298, e.doc().modified());
    let mut e = loaded(&path, "a,b\n1,2");
    write(&path, "a,b\n1,2\n3,4", 200);
    e.update(Key::Char('z'));
    let mut p = Poll::default();
    p.tick(&mut e);
    t.ok(
        299,
        !p.reading() && e.doc().table.as_ref().unwrap().edit.is_some(),
    );
    t.ok(
        305,
        crate::file_ops::describe_bytes(2 * 1024 * 1024).contains("MB"),
    );
    let mut e = Editor::new(24, 80, Default::default());
    let mut loader = Loader::default();
    loader.open(
        &mut e,
        tmp.file("big.log", vec![b'x'; 2 * 1024 * 1024 + 1]),
        Target::File(0),
    );
    t.ok(307, e.loading.is_some());
    let mut frame = Instant::now();
    let now = frame + Duration::from_millis(100);
    let redraw = super::loader::spin(&mut e, &mut frame, now);
    t.ok(310, redraw && e.loading.as_ref().is_some_and(|l| l.1 == 1));
    e.update(Key::Char('x'));
    t.ok(308, e.doc().cursor == Pos::ZERO && !e.doc().modified());
    let mut s = Screen::default();
    render::draw(&e, &mut s);
    t.ok(311, (0..s.rows).any(|i| s.line_text(i).contains("Loading")));
    loader.cancel(&mut e);
    t.ok(309, e.loading.is_none());
    menu_stat(t);
    folder_poll(t);
}

fn menu_stat(t: &mut Checks) {
    use crate::{
        input::Mods,
        original::editor::{editor, load},
    };
    let request = |named, key| {
        let mut e = editor("");
        if named {
            load(&mut e, "a.txt", "aaa");
        }
        let mut observed = None;
        super::update_with_menu_stat(&mut e, key, |p| {
            observed = Some(p.to_owned());
            Ok(None)
        });
        observed
    };
    let f10 = Key::Function(10, Mods::default());
    t.eq(
        171,
        request(true, f10.clone()).as_deref(),
        Some(Path::new("a.txt")),
    );
    t.eq(172, request(false, f10), None);
    assert_eq!(
        request(true, Key::Alt('f')).as_deref(),
        Some(Path::new("a.txt"))
    );
}

fn folder_poll(t: &mut Checks) {
    let temp = Scratch::new();
    let mut e = crate::folder::original_dir_sort::gfx(40, 120);
    e.folder_ready(temp.0.clone(), vec![], crate::folder::Visit::Open);
    e.loaded(replacement("other"));
    let mut p = Poll::default();
    p.tick(&mut e);
    t.ok(
        8971,
        e.doc().folder.is_none()
            && e.docs
                .iter()
                .any(|d| d.folder.as_ref().is_some_and(|f| f.dir == temp.0))
            && p.watching(&temp.0),
    );
}
