//! Spec.hs line operations, live matching, format toggles and save fixups.
use super::{
    Checks,
    editor::{editor, keys, load, screen},
};
use crate::{
    buffer::{Buffer, Pos},
    config::Config,
    dialog::Kind,
    document::{Eol, Stamp},
    editor::{Editor, Effect},
    input::{Button, Key, Mods, Mouse, Nav},
    menu::Action,
    render::Style,
};
use std::time::SystemTime;
const BASE: &str = "alpha\nbravo\ncharlie\ndelta";
fn at(s: &str, l: usize, c: usize) -> Editor {
    let mut e = editor(s);
    e.doc_mut().cursor = Pos::new(l, c);
    e
}
fn content(e: &Editor) -> String {
    e.doc().buffer.text().into_owned()
}
fn file(s: &str, name: &str) -> Editor {
    let mut e = editor("");
    load(&mut e, name, s);
    e
}
fn line_ops(t: &mut Checks) {
    let dup = Key::Ctrl('d');
    let alt = Mods {
        alt: true,
        ..Default::default()
    };
    let mv = |d| Key::Nav(d, alt);
    let mut e = at(BASE, 1, 3);
    e.update(dup.clone());
    t.eq(3405, content(&e), "alpha\nbravo\nbravo\ncharlie\ndelta");
    t.eq(3406, e.doc().cursor, Pos::new(2, 3));
    let mut up = at(BASE, 1, 3);
    up.update(Key::Nav(Nav::Up, Mods { shift: true, ..alt }));
    t.eq(3407, content(&up), content(&e));
    t.eq(3408, up.doc().cursor, Pos::new(1, 3));
    let mut e = at(BASE, 1, 1);
    e.doc_mut().anchor = Some(Pos::new(2, 2));
    e.update(dup.clone());
    t.eq(
        3409,
        content(&e),
        "alpha\nbravo\ncharlie\nbravo\ncharlie\ndelta",
    );
    t.eq(
        3410,
        (e.doc().anchor, e.doc().cursor),
        (Some(Pos::new(4, 2)), Pos::new(3, 1)),
    );
    let mut e = at(BASE, 1, 2);
    e.update(mv(Nav::Down));
    t.eq(3411, content(&e), "alpha\ncharlie\nbravo\ndelta");
    t.eq(3412, e.doc().cursor, Pos::new(2, 2));
    e.update(mv(Nav::Up));
    t.eq(3413, content(&e), BASE);
    let mut e = at(BASE, 0, 0);
    e.update(mv(Nav::Up));
    t.eq(3414, content(&e), BASE);
    t.eq(3415, e.doc().history_depths().0, 0);
    let mut e = at(BASE, 0, 1);
    keys(&mut e, [mv(Nav::Down), mv(Nav::Down)]);
    t.eq(3416, e.doc().history_depths().0, 1);
    e.update(Key::Ctrl('z'));
    t.eq(3417, content(&e), BASE);
    for (id, s, l, c, out) in [
        (3418, BASE, 1, 4, "alpha\ncharlie\ndelta"),
        (3420, BASE, 3, 0, "alpha\nbravo\ncharlie"),
        (3421, "solo", 0, 2, ""),
        (3422, "foo   \n   bar\nbaz", 0, 0, "foo bar\nbaz"),
        (3424, "\nxyz", 0, 0, "xyz"),
        (3425, BASE, 3, 0, BASE),
    ] {
        let mut e = at(s, l, c);
        e.update(if id < 3422 {
            Key::CtrlShift('k')
        } else {
            Key::Alt('j')
        });
        t.eq(id, content(&e), out);
        if id == 3418 || id == 3422 {
            t.eq(id + 1, e.doc().cursor, Pos::new(l, 4))
        }
    }
    let mut csv = file("a,b\nc,d", "/tmp/t.csv");
    csv.update(Key::Alt('j'));
    t.ok(3426, csv.status.contains("text view"));
    t.ok(
        3427,
        csv.doc().table.is_some() && content(&csv) == "a,b\nc,d",
    );
    let has = |e: &Editor| {
        e.menu_items(1)
            .iter()
            .any(|i| i.action == Action::Key(dup.clone()))
    };
    t.ok(3428, has(&editor(BASE)));
    t.ok(3429, !has(&csv));
}
fn comments(t: &mut Checks) {
    let toggle = |e: &mut Editor| {
        e.update(Key::Ctrl('_'));
    };
    let python = "def f():\n    return 1";
    let mut e = file(python, "/x/t.py");
    e.doc_mut().cursor = Pos::new(0, 4);
    toggle(&mut e);
    t.eq(3430, content(&e), "# def f():\n    return 1");
    t.eq(3431, e.doc().cursor, Pos::new(0, 6));
    toggle(&mut e);
    t.eq(3432, content(&e), python);
    t.eq(3433, e.doc().cursor, Pos::new(0, 4));
    let src = "    a = 1\n\n        b = 2\n    # c = 3";
    let mut e = file(src, "/x/t.py");
    for (id, col, want) in [
        (3434, 9, "    # a = 1\n\n    #     b = 2\n    # # c = 3"),
        (3435, 11, src),
    ] {
        e.doc_mut().anchor = Some(Pos::new(3, col));
        e.doc_mut().cursor = Pos::new(0, 0);
        toggle(&mut e);
        t.eq(id, content(&e), want)
    }
    let mut h = file("  <p>hello</p>", "/x/p.html");
    h.doc_mut().cursor = Pos::new(0, 5);
    toggle(&mut h);
    t.eq(3436, content(&h), "  <!-- <p>hello</p> -->");
    toggle(&mut h);
    t.eq(3437, content(&h), "  <p>hello</p>");
    let mut e = file("select 1", "/x/q.sql");
    toggle(&mut e);
    t.eq(3438, content(&e), "-- select 1");
    let mut e = file("plain", "/x/notes.txt");
    toggle(&mut e);
    t.ok(3439, e.status.contains("No comment syntax"));
    t.eq(3440, content(&e), "plain");
    for (id, seq, k) in [(3441, b"\x1b[47;5u".as_slice(), '/'), (3442, b"\x1f", '_')] {
        t.eq(
            id,
            crate::input::Decoder::default().feed(seq, false),
            [Key::Ctrl(k)],
        )
    }
}
fn matches(t: &mut Checks) {
    let find = |s: &str| {
        let mut e = editor("cat dog cat\nbird\ncatalog");
        e.update(Key::Ctrl('f'));
        keys(&mut e, s.chars().map(Key::Char));
        e
    };
    let mut e = find("cat");
    let d = e.dialog.as_ref().unwrap();
    t.eq(3443, d.note.as_str(), "3 matches");
    let spans = d.live_find.as_ref().map(|p| {
        p.indices("cat dog cat".chars(), false)
            .map(|i| (i, i + 3))
            .collect::<Vec<_>>()
    });
    t.eq(3444, spans, Some(vec![(0, 3), (8, 11)]));
    t.ok(
        3445,
        find("zebra").dialog.is_some_and(|d| d.note == "No matches"),
    );
    t.ok(
        3446,
        screen(&e)
            .cells
            .iter()
            .filter(|c| c.style == Style::Find)
            .count()
            >= 6,
    );
    e.update(Key::Enter);
    t.eq(3447, e.status.as_str(), "Match 1 of 3");
    e.update(Key::Function(3, Mods::default()));
    t.eq(3448, e.status.as_str(), "Match 2 of 3");
    let src = "f(a, [b,\n {c}]\n) end";
    let b = Buffer::new(src);
    let p = Pos::new;
    let (l, r) = (p(0, 1), p(2, 0));
    for (i, (at, want)) in [
        (l, Some((l, r))),
        (r, Some((r, l))),
        (p(0, 5), Some((p(0, 5), p(1, 4)))),
        (p(0, 2), Some((l, r))),
        (p(2, 3), None),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(3449 + i, b.brackets(at), want)
    }
    t.eq(3454, Buffer::new("(abc").brackets(p(0, 0)), None);
    let mut e = at(src, 0, 1);
    let s = screen(&e);
    let layout = e.layout();
    t.ok(
        3456,
        [l, r].iter().all(|pos| {
            s.cells[(layout.top + pos.line) * s.cols + layout.left + pos.col].style
                == Style::Bracket
        }),
    );
    e.update(Key::Ctrl(']'));
    t.eq(3455, e.doc().cursor, r);
    let mut e = at(src, 2, 3);
    e.update(Key::Ctrl(']'));
    t.ok(3457, e.status.contains("No matching bracket"));
}
fn stamp() -> Stamp {
    Stamp {
        modified: SystemTime::UNIX_EPOCH,
        len: 8,
    }
}
fn format(t: &mut Checks) {
    let start = || file("one\ntwo", "/tmp/eol.txt");
    let show = |e: &Editor, s: &str| {
        e.menu_items(3)
            .iter()
            .any(|i| i.label == s && i.mnemonic == Some('n'))
    };
    let menu = |e: &mut Editor, a| {
        e.update(Key::Alt('v'));
        if let Some(m) = e.menu.as_mut()
            && let Some(idx) = m.items.iter().position(|i| i.action == a)
        {
            m.selected = idx;
        }
        e.update(Key::Enter);
    };
    let mut e = start();
    t.ok(3458, show(&e, "Line Endings: LF"));
    menu(&mut e, Action::Eol);
    t.eq(3459, e.doc().format.eol, Eol::CrLf);
    t.ok(3460, e.doc().modified());
    t.ok(3461, show(&e, "Line Endings: CRLF"));
    keys(&mut e, [Key::Char('x'), Key::Backspace]);
    t.ok(3462, e.doc().modified());
    e.saved("/tmp/eol.txt".into(), stamp());
    t.ok(3463, !e.doc().modified() && e.doc().format.eol == Eol::CrLf);
    let mut e = start();
    menu(&mut e, Action::Eol);
    menu(&mut e, Action::Eol);
    t.ok(3464, !e.doc().modified());
    let mut e = start();
    menu(&mut e, Action::Bom);
    t.ok(3465, e.doc().format.bom && e.doc().modified());
    let click = |label: &str| {
        let mut e = start();
        let status = e.status_right();
        let x = e.cols - crate::width::cells(&status) + status.find(label).unwrap();
        e.update(Key::Mouse(Mouse {
            x,
            y: 22,
            button: Button::Left,
            mods: Mods::default(),
            clicks: 1,
            pressed: true,
            drag: false,
        }));
        e
    };
    t.eq(3466, click("LF").doc().format.eol, Eol::CrLf);
    t.ok(3467, click("INS").doc().overwrite);
    t.ok(
        3468,
        click("Ln").dialog.is_some_and(|d| d.kind == Kind::GoTo),
    );
    t.ok(3469, click("UTF-8").doc().format.bom);
}
fn fixups(t: &mut Checks) {
    let on = Config {
        trim: true,
        final_newline: true,
        ..Default::default()
    };
    let dirty = "keep\ntrail   \n\ttabbed\t\t";
    let new = || {
        let mut e = at(dirty, 1, 8);
        e.doc_mut().format.final_newline = false;
        e
    };
    let mut e = new();
    e.doc_mut().fixup(&on);
    t.eq(3470, content(&e), "keep\ntrail\n\ttabbed");
    t.ok(3471, e.doc().format.final_newline);
    t.eq(3472, e.doc().cursor, Pos::new(1, 5));
    e.update(Key::Ctrl('z'));
    t.eq(3473, content(&e), dirty);
    let mut e = new();
    e.doc_mut().fixup(&Default::default());
    t.eq(3474, content(&e), dirty);
    t.ok(3475, !e.doc().format.final_newline);
    let mut e = editor("clean");
    e.doc_mut().fixup(&on);
    t.eq(3476, e.doc().history_depths().0, 0);
    let mut e = file("a ,b\nc,d ", "/tmp/x.csv");
    e.doc_mut().fixup(&on);
    t.ok(3477, e.doc().table.is_some() && content(&e) == "a ,b\nc,d ");
    let mut e = new();
    e.config = on;
    e.doc_mut().path = Some("/tmp/a.txt".into());
    e.update(Key::Ctrl('n'));
    let fx = e.save_all(false);
    for effect in fx {
        if let Effect::Batch(tasks) = effect {
            e.batch_done(tasks.into_iter().map(|task| (task, Ok(stamp()))).collect());
        }
    }
    t.ok(3478, e.active == 1 && e.docs[0].history_depths().0 > 0);
    t.eq(
        3479,
        e.docs[0].buffer.text().as_ref(),
        "keep\ntrail\n\ttabbed",
    );
}
pub(super) fn run(t: &mut Checks) {
    line_ops(t);
    comments(t);
    matches(t);
    format(t);
    fixups(t);
}
