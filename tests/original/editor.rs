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

pub(crate) fn editor(s: &str) -> Editor {
    let mut e = Editor::new(24, 80, Default::default());
    e.doc_mut().buffer = Buffer::new(s);
    e.doc_mut().mark_saved();
    e
}
pub(crate) fn load(e: &mut Editor, path: &str, s: &str) {
    let mut d = Document::new(Buffer::new(s), Default::default());
    d.path = Some(path.into());
    e.loaded(d)
}
pub(crate) fn keys(e: &mut Editor, ks: impl IntoIterator<Item = Key>) {
    for k in ks {
        e.update(k);
    }
}
pub(crate) fn screen(e: &Editor) -> Screen {
    let mut s = Screen::default();
    render::draw(e, &mut s);
    s
}
pub(crate) fn lines(e: &Editor) -> Vec<String> {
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
    lifecycle(t);
    regressions(t);
    quit(t);
    history(t);
    complete(t);
}

fn regressions(t: &mut Checks) {
    use crate::input::Nav::{Down, Home, Left, Right, Up};
    use Key::*;
    let mouse = |x, y, pressed, drag| {
        Mouse(crate::input::Mouse {
            x,
            y,
            pressed,
            drag,
            button: Button::Left,
            clicks: 1,
            mods: Mods::default(),
        })
    };
    let mut e = editor("");
    e.open_error("blob.bin: binary file — cannot be edited".into());
    t.ok(3178, e.dialog.is_some());
    e.update(mouse(0, 0, true, false));
    t.ok(3179, e.dialog.is_none());
    let mut e = editor("");
    keys(&mut e, [Char('z'), Ctrl('q')]);
    t.ok(3180, e.dialog.is_some());
    e.update(mouse(0, 0, true, false));
    t.ok(3181, e.dialog.is_some());
    let mut e = editor("");
    keys(&mut e, [Ctrl('a'), Char('a'), Char('b'), Char('c')]);
    t.eq(3185, e.doc().buffer.text(), "abc");
    let m = Mods::default();
    let sh = Mods { shift: true, ..m };
    let mut e = editor("");
    keys(
        &mut e,
        [
            Char('h'),
            Char('i'),
            Nav(Left, sh),
            Nav(Right, sh),
            Char('!'),
            Char('?'),
        ],
    );
    t.eq(3186, e.doc().buffer.text(), "hi!?");
    let mut e = editor("");
    keys(
        &mut e,
        [
            Char('a'),
            Enter,
            Char('b'),
            Enter,
            Char('c'),
            Nav(Up, m),
            Nav(Home, m),
            Nav(Down, sh),
            Nav(Down, Mods { alt: true, ..m }),
        ],
    );
    t.eq(3187, e.doc().buffer.text(), "a\nc\nb");
    t.ok(3188, e.doc().cursor.line < e.doc().buffer.lines());
    let mut e = editor("");
    for _ in 0..3 {
        keys(&mut e, [Char('x'), Char('y'), Enter])
    }
    let l = e.layout();
    keys(
        &mut e,
        [
            mouse(l.left, l.top, true, false),
            mouse(l.left + 1, l.top + 1, true, true),
            mouse(l.left + 1, 23, false, false),
        ],
    );
    t.ok(3189, !e.selecting_text());
    let re = crate::regex::Regex::compile("[0-Z]", false).unwrap();
    t.ok(3192, re.matches("_`^", 10).is_empty());
    t.eq(3193, re.matches("aZ5", 10), [(0, 1), (1, 1), (2, 1)]);
    let md = "see [the docs](http://example.com and **more**";
    let mut runs = vec![];
    crate::syntax::lex(
        crate::syntax::Lang::Markdown,
        Default::default(),
        md,
        &mut runs,
    );
    t.eq(3194, runs.last().map(|r| r.end), Some(md.len()));
}
fn quit(t: &mut Checks) {
    use crate::dialog::Kind;
    use Key::*;
    let many = |n| {
        let mut e = editor("");
        for i in 1..=n {
            load(&mut e, &format!("/proj/f{i}.txt"), "x");
            e.update(Char('y'));
        }
        e.update(Ctrl('q'));
        e
    };
    let kind = |e: &Editor, want| e.dialog.as_ref().is_some_and(|d| d.kind == want);
    t.ok(3227, kind(&many(8), Kind::Unsaved));
    let mut e = many(9);
    t.ok(3228, kind(&e, Kind::QuitAll));
    t.ok(
        3229,
        e.dialog
            .as_ref()
            .is_some_and(|d| d.message.contains("9 files")),
    );
    e.update(Tab);
    t.ok(3230, e.update(Enter).contains(&Effect::Quit));
    t.ok(
        3231,
        many(9)
            .update(Enter)
            .iter()
            .any(|f| matches!(f,Effect::Batch(v) if v.len()==9)),
    );
    let mut e = many(9);
    keys(&mut e, [Tab, Tab]);
    let effs = e.update(Enter);
    t.ok(
        3232,
        e.dialog.is_none() && !effs.contains(&Effect::Quit) && e.docs.len() == 9,
    );
    let has = |e: &Editor| e.menu_items(0).iter().any(|i| i.action == Action::SaveAll);
    let mut e = editor("");
    t.ok(3235, !has(&e));
    e.update(Char('z'));
    t.ok(3233, !has(&e));
    load(&mut e, "/proj/n2.txt", "x");
    e.update(Char('y'));
    t.ok(3234, has(&e));
    let fx = e.action(Action::SaveAll);
    t.ok(3236, kind(&e, Kind::SaveAll));
    t.ok(3237, fx.is_empty());
    e.update(Tab);
    let fx = e.update(Enter);
    t.ok(3239, e.dialog.is_none() && fx.is_empty());
    e.action(Action::SaveAll);
    t.ok(
        3238,
        e.update(Enter)
            .iter()
            .any(|f| matches!(f, Effect::Batch(_))),
    );
}

fn history(t: &mut Checks) {
    use crate::input::Nav;
    let nav = |n| Key::Nav(n, Mods::default());
    let past = || {
        let mut e = editor("alpha beta gamma");
        for s in ["alpha", "beta"] {
            e.update(Key::Ctrl('f'));
            keys(&mut e, s.chars().map(Key::Char));
            e.update(Key::Enter);
        }
        e.update(Key::Ctrl('f'));
        e
    };
    let mut e = past();
    t.eq(
        3545,
        e.search
            .find_history
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["beta", "alpha"],
    );
    for (i, (n, s)) in [
        (Nav::Up, "beta"),
        (Nav::Up, "alpha"),
        (Nav::Down, "beta"),
        (Nav::Down, "beta"),
    ]
    .into_iter()
    .enumerate()
    {
        e.update(nav(n));
        t.eq(3546 + i, value(&e), s)
    }
    t.ok(3550, e.search.recall.is_none());
    let mut e = editor("alpha beta gamma");
    keys(&mut e, [Key::Ctrl('g'), nav(Nav::Up)]);
    t.eq(3551, e.dialog.as_ref().map(|d| d.focus), Some(2));
    let mut e = past();
    e.update(Key::Char('x'));
    t.eq(3553, value(&e), "x");
    let mut e = past();
    keys(&mut e, [nav(Nav::Left), Key::Char('x')]);
    t.eq(3554, value(&e), "betxa");
}
fn complete(t: &mut Checks) {
    use crate::input::Nav;
    let start = |s: &str, c| {
        let mut e = editor(s);
        e.doc_mut().cursor = Pos::new(1, c);
        e
    };
    let open = || {
        let mut e = start("banana band bandit\nba", 2);
        e.update(Key::Ctrl(' '));
        e
    };
    let mut e = open();
    let items = |e: &Editor| e.completion.as_ref().map(|c| c.words.clone());
    t.eq(
        3555,
        items(&e).unwrap_or_default(),
        ["banana", "band", "bandit"],
    );
    let line = |e: &Editor| e.doc().buffer.line(1).to_string();
    t.eq(
        3556,
        e.completion
            .as_ref()
            .map(|c| {
                line(&e)
                    .chars()
                    .skip(c.start.col)
                    .take(c.prefix)
                    .collect::<String>()
            })
            .as_deref(),
        Some("ba"),
    );
    keys(&mut e, [Key::Nav(Nav::Down, Mods::default()), Key::Enter]);
    t.eq(3557, line(&e), "band");
    t.ok(3558, e.completion.is_none());
    e.update(Key::Ctrl('z'));
    t.eq(3559, line(&e), "ba");
    let mut e = open();
    keys(&mut e, "nd".chars().map(Key::Char));
    t.eq(3560, items(&e).unwrap_or_default(), ["bandit"]);
    e.update(Key::Tab);
    t.eq(3561, line(&e), "bandit");
    let mut e = start("banana band\nbana", 4);
    e.update(Key::Ctrl(' '));
    t.eq(3562, line(&e), "banana");
    t.ok(3563, e.completion.is_none());
    let mut e = open();
    e.update(Key::Esc);
    t.ok(3564, e.completion.is_none());
    t.eq(3565, line(&e), "ba");
    let mut e = start("banana band bandit\nba", 2);
    e.doc_mut().path = Some("/w/main.py".into());
    load(&mut e, "/w/lib.py", "bana");
    e.doc_mut().cursor = Pos::new(0, 4);
    e.update(Key::Ctrl(' '));
    t.eq(3566, e.doc().buffer.line(0).as_ref(), "banana");
    let mut e = start("zz\nqq", 2);
    e.update(Key::Ctrl(' '));
    t.ok(3567, e.status.contains("No completions"));
}
