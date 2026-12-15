//! Spec.hs core modeless keys and document lifecycle.
use super::Checks;
use crate::{
    buffer::{Buffer, Pos},
    dialog::Field,
    document::{Document, Stamp},
    editor::{Editor, Effect},
    input::{Button, Key, Mods},
    menu::Action,
    render::{self, Screen},
    search::Pattern,
};
use std::{
    path::Path,
    time::{Duration, SystemTime},
};

pub(super) fn editor(s: &str) -> Editor {
    let mut e = Editor::new(24, 80, Default::default());
    e.doc_mut().buffer = Buffer::new(s);
    e.doc_mut().mark_saved();
    e
}
pub(super) fn load(e: &mut Editor, path: &str, s: &str) {
    let mut d = Document::new(Buffer::new(s), Default::default());
    d.path = Some(path.into());
    e.loaded(d)
}
pub(super) fn keys(e: &mut Editor, ks: impl IntoIterator<Item = Key>) {
    for k in ks {
        e.update(k);
    }
}
pub(super) fn screen(e: &Editor) -> Screen {
    let mut s = Screen::default();
    render::draw(e, &mut s);
    s
}
pub(super) fn lines(e: &Editor) -> Vec<String> {
    let s = screen(e);
    (0..s.rows).map(|i| s.line_text(i)).collect()
}
fn value(e: &Editor) -> &str {
    e.dialog.as_ref().map_or("?", |d| d.value(0))
}
fn cursor(e: &Editor) -> Option<usize> {
    e.dialog.as_ref()?.fields.first().map(|f| f.cursor)
}
fn find(s: &str) -> Editor {
    let mut e = editor("");
    e.update(Key::Ctrl('f'));
    keys(
        &mut e,
        s.chars().map(|c| {
            if c == '\n' {
                Key::ModEnter
            } else {
                Key::Char(c)
            }
        }),
    );
    e
}
fn replace(s: &str, src: &str, dst: &str) -> Editor {
    let mut e = editor(s);
    e.update(Key::Ctrl('r'));
    keys(
        &mut e,
        src.chars().map(|c| {
            if c == '\n' {
                Key::ModEnter
            } else {
                Key::Char(c)
            }
        }),
    );
    e.update(Key::Tab);
    keys(&mut e, dst.chars().map(Key::Char));
    keys(&mut e, [Key::Tab, Key::Tab, Key::Tab, Key::Enter]);
    e
}
fn fields(t: &mut Checks) {
    use Key::*;
    let mut e = editor("");
    keys(&mut e, [Char('h'), Char('i')]);
    t.eq(92, e.doc().buffer.line(0), "hi");
    e.update(Ctrl('a'));
    t.ok(93, e.doc().selection().is_some());
    t.ok(94, e.update(Ctrl('c')).contains(&Effect::Copy));
    e.update(Ctrl('r'));
    t.eq(95, value(&e), "hi");
    let mut e = editor("");
    keys(&mut e, [Char('h'), Char('i'), Ctrl('r')]);
    t.eq(96, value(&e), "");
    t.eq(97, value(&find("a\nb")), "a\nb");
    let mut e = find("");
    e.update(Paste("x\ny".into()));
    t.eq(98, value(&e), "x\ny");
    let mut e = find("");
    if e.update(Ctrl('v')).contains(&Effect::Paste) {
        e.update(Paste("p\nq".into()));
    }
    t.eq(99, value(&e), "p\nq");
    t.eq(100, Field::new("Find:", "a\nb\nc\nd").height(), 3);
    t.eq(101, Field::new("Find:", "abc").height(), 1);
    let mut e = find("ab\ncd");
    t.eq(102, cursor(&e), Some(5));
    e.update(Nav(crate::input::Nav::Home, Mods::default()));
    t.eq(103, cursor(&e), Some(3));
    let mut e = find("ab\ncd");
    e.update(Nav(crate::input::Nav::Up, Mods::default()));
    t.eq(104, cursor(&e), Some(2));
    let mut f = Field::new("Find:", "ab\ncd\nef");
    f.set_position(1, 1);
    t.eq(105, f.cursor, 4);
    f.set_position(9, 9);
    t.eq(106, f.cursor, 8);
    let mut e = find("ab\ncd\nef");
    let d = e.dialog.as_ref().unwrap();
    let rect = d.rect(24, 80);
    e.update(Mouse(crate::input::Mouse {
        x: rect.x + 2 + 6 + 1,
        y: rect.y + 3,
        button: Button::Left,
        pressed: true,
        drag: false,
        mods: Mods::default(),
        clicks: 1,
    }));
    t.eq(107, cursor(&e), Some(4));
    let mut e = editor("xxAB\nCDyy\nAB\nCD");
    keys(
        &mut e,
        [
            Ctrl('f'),
            Char('A'),
            Char('B'),
            ModEnter,
            Char('C'),
            Char('D'),
            Enter,
        ],
    );
    let d = e.doc();
    t.eq(108, d.selection(), Some((Pos::new(0, 2), Pos::new(1, 2))));
    t.eq(
        109,
        d.selection()
            .map(|(a, b)| d.buffer.range(a, b).into_owned()),
        Some("AB\nCD".into()),
    );
    let e = replace("AB\nCD\nAB\nCD", "AB\nCD", "Z");
    t.eq(110, e.doc().buffer.lines(), 2);
    t.eq(111, e.doc().buffer.line(0), "Z");
    t.eq(112, e.doc().buffer.line(1), "Z");
}
fn replacements(t: &mut Checks) {
    for (id, case, word, term, dst, s, n, want, end) in [
        (
            113,
            true,
            false,
            "ab",
            "X",
            "ab_ab_AB",
            2,
            "X_X_AB",
            Some(3),
        ),
        (
            114,
            false,
            false,
            "ab",
            "X",
            "ab_Ab_AB",
            3,
            "X_X_X",
            Some(5),
        ),
        (
            115,
            false,
            false,
            "foo",
            "X",
            "İstanbul foo bar",
            1,
            "İstanbul X bar",
            Some(10),
        ),
        (
            117,
            true,
            true,
            "cat",
            "DOG",
            "cat category cat",
            2,
            "DOG category DOG",
            Some(16),
        ),
        (
            118,
            false,
            false,
            "a\nb",
            "Z",
            "a\nb\na\nB",
            2,
            "Z\nZ",
            Some(3),
        ),
        (119, true, false, "x", "", "axbxc", 2, "abc", Some(2)),
        (120, false, false, "zz", "Q", "abc", 0, "abc", None),
    ] {
        let result = Pattern::new(term, case, word)
            .replace_all(&Buffer::new(s), dst)
            .unwrap();
        let got = result.map_or((0, s.to_owned(), None), |r| (r.count, r.text, Some(r.end)));
        t.eq(id, got, (n, want.to_owned(), end))
    }
    let hit = Pattern::new("foo", false, false).find(&Buffer::new("İİ foo"), Pos::ZERO, false);
    t.eq(116, hit.map(|h| (h.a.col, h.b.col - h.a.col)), Some((3, 3)));
    let r = Pattern::new("foo", false, false)
        .replace_all(&Buffer::new(&"foo ".repeat(50000)), "barbar")
        .unwrap()
        .unwrap();
    t.eq(121, r.count, 50000);
    t.eq(122, r.text.len(), 50000 * 7);
    t.eq(
        123,
        replace(&"x".repeat(12999), "x", "y").status,
        "Replaced 12,999 matches",
    );
    t.eq(124, replace("x", "x", "y").status, "Replaced 1 match");
    let e = replace("aXa\naXa", "X", "YY");
    t.ok(125, e.dialog.is_none());
    t.eq(126, e.doc().cursor, Pos::new(1, 3));
    t.eq(127, e.status.as_str(), "Replaced 2 matches");
    t.eq(128, e.doc().buffer.line(1), "aYYa");
}
fn lifecycle(t: &mut Checks) {
    use Key::*;
    let mut e = editor("hello");
    e.update(Ctrl('f'));
    t.ok(153, lines(&e).iter().any(|s| s.contains("Find")));
    let mut e = editor("a\nb\nc\nd");
    keys(&mut e, [Ctrl('g'), Char('3'), Enter]);
    t.ok(154, e.dialog.is_none() && e.doc().cursor == Pos::start(2));
    let mut e = editor("");
    keys(&mut e, [Char('h'), Char('i')]);
    t.ok(156, e.doc().modified());
    e.update(Ctrl('z'));
    t.ok(155, e.doc().buffer.len(0) < 2);
    t.ok(157, !e.doc().modified());
    e.update(Ctrl('y'));
    t.ok(158, e.doc().modified());
    let mut e = editor("");
    e.update(Char('q'));
    t.ok(159, e.doc().modified());
    e.update(Backspace);
    t.ok(160, !e.doc().modified());
    let mut e = editor(&(1..=50).map(|i| format!("{i}\n")).collect::<String>());
    for _ in 0..10 {
        e.update(Nav(crate::input::Nav::Down, Mods::default()));
    }
    t.eq(161, e.doc().cursor.line, 10);
    let fresh = || {
        let mut e = editor("");
        load(&mut e, "a.txt", "aaa");
        e
    };
    let has = |e: &Editor| e.menu_items(0).iter().any(|i| i.action == Action::Revert);
    let mut e = fresh();
    t.ok(162, !has(&e));
    t.ok(163, !has(&editor("")));
    e.update(Char('x'));
    t.ok(164, has(&e));
    let stamp = |seconds| Stamp {
        len: 3,
        modified: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
    };
    let mut e = fresh();
    e.doc_mut().stamp = Some(stamp(50));
    e.menu_stamp(Some(stamp(100)));
    t.ok(165, e.doc().disk_changed);
    t.ok(166, has(&e));
    e.saved("a.txt".into(), stamp(200));
    t.ok(169, !e.doc().disk_changed);
    t.eq(170, e.doc().stamp, Some(stamp(200)));
    let mut e = fresh();
    e.doc_mut().stamp = Some(stamp(50));
    e.menu_stamp(Some(stamp(50)));
    t.ok(167, !e.doc().disk_changed);
    e.menu_stamp(None);
    t.ok(168, !e.doc().disk_changed);
    let mut e = fresh();
    load(&mut e, "b.txt", "bbb");
    t.eq(173, e.docs.len(), 2);
    load(&mut e, "b.txt", "x");
    t.eq(177, e.docs.len(), 2);
    load(&mut e, "a.txt", "aaa-reloaded");
    t.eq(174, e.docs.len(), 2);
    t.eq(175, e.doc().path.as_deref(), Some(Path::new("a.txt")));
    t.eq(176, e.doc().buffer.line(0), "aaa");
}
pub(super) fn run(t: &mut Checks) {
    fields(t);
    replacements(t);
    lifecycle(t)
}
