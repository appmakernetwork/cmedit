//! Spec.hs navigation stacks, switching tabs and restoring selections.
use super::Editor;
use crate::{
    buffer::Pos,
    input::{Key, Mods, Nav},
    original::{
        Checks,
        editor::{editor, keys, load},
    },
};
use std::path::Path;
fn start() -> Editor {
    let s = (1..=200).map(|i| format!("line {i}\n")).collect::<String>();
    let mut e = editor(&s);
    e.doc_mut().path = Some("/w/big.txt".into());
    e
}
fn go(e: &mut Editor, s: &str) {
    e.update(Key::Ctrl('g'));
    keys(e, s.chars().map(Key::Char));
    e.update(Key::Enter);
}
fn two() -> Editor {
    let mut e = start();
    go(&mut e, "150");
    load(&mut e, "/w/other.txt", "abc");
    e
}
fn grid() -> Editor {
    let mut e = two();
    load(&mut e, "/w/test.csv", "a,b\nc,d");
    e
}
pub(crate) fn run(t: &mut Checks) {
    let m = Mods::default();
    let alt = Mods { alt: true, ..m };
    let back = || Key::Nav(Nav::Left, alt);
    let mut e = start();
    go(&mut e, "150");
    t.eq(3508, e.doc().cursor.line, 149);
    t.eq(
        3509,
        e.navigation.back.iter().map(|s| s.pos).collect::<Vec<_>>(),
        [Pos::start(0)],
    );
    e.update(back());
    t.eq(3510, e.doc().cursor, Pos::start(0));
    t.eq(
        3511,
        e.navigation
            .forward
            .iter()
            .map(|s| s.pos)
            .collect::<Vec<_>>(),
        [Pos::start(149)],
    );
    e.update(Key::Nav(Nav::Right, alt));
    t.eq(3512, e.doc().cursor.line, 149);
    let n = e.navigation.back.len();
    go(&mut e, "152");
    t.eq(3513, e.navigation.back.len(), n);
    let mut e = start();
    e.update(Key::Nav(Nav::End, Mods { ctrl: true, ..m }));
    t.ok(3514, e.navigation.can_back());
    let mut e = start();
    e.update(back());
    t.ok(3515, e.status.contains("No earlier"));
    let switched = || {
        let mut e = two();
        e.update(Key::Alt('1'));
        e
    };
    let other = Some(Path::new("/w/other.txt"));
    let mut e = switched();
    t.eq(3516, e.doc().path.as_deref(), Some(Path::new("/w/big.txt")));
    e.update(back());
    t.eq(3517, e.doc().path.as_deref(), other);
    let mut e = two();
    e.doc_mut().anchor = Some(Pos::start(0));
    e.doc_mut().cursor = Pos::new(0, 2);
    keys(&mut e, [Key::Alt('.'), back()]);
    t.ok(
        3518,
        e.doc().path.as_deref() == other
            && e.doc().anchor == Some(Pos::start(0))
            && e.doc().cursor == Pos::new(0, 2),
    );
    let mut e = switched();
    e.update(Key::Alt('0'));
    t.eq(3519, e.doc().path.as_deref(), other);
    let mut e = switched();
    let fx = e.update(Key::CtrlTab);
    t.ok(
        3520,
        fx.is_empty() && e.picker.as_ref().is_some_and(|p| p.switching),
    );
    e.update(Key::Enter);
    t.eq(3521, e.doc().path.as_deref(), other);
    let mut e = grid();
    keys(&mut e, [Key::Nav(Nav::Down, m), Key::Alt('1'), back()]);
    t.eq(3522, e.doc().table.as_ref().map(|p| p.current.row), Some(1));
    let mut e = grid();
    let orig = e.active;
    e.update(back());
    t.ok(3523, !e.docs[orig].modified());
    let mut e = grid();
    e.update(Key::Nav(Nav::Left, Mods { shift: true, ..alt }));
    t.ok(3524, e.doc().modified());
    bounded(t);
    folder_back(t);
}

fn trail(mods: Mods) -> usize {
    let mut e = editor("");
    load(&mut e, "/f.txt", &"x\n".repeat(500));
    for i in 1..=2 * (100 + 50) {
        e.update(Key::Nav(
            if i % 2 == 0 { Nav::End } else { Nav::Home },
            mods,
        ));
    }
    e.navigation.back.len()
}
fn bounded(t: &mut Checks) {
    // Mods False True False sets Alt in Types.hs, despite the comment
    // mentioning Ctrl. Keep the reference keystrokes for its assertion.
    t.ok(
        2471,
        trail(Mods {
            alt: true,
            ..Default::default()
        }) <= 100,
    );
}
#[test]
fn ctrl_home_and_end_fill_the_native_navigation_bound() {
    assert_eq!(
        trail(Mods {
            ctrl: true,
            ..Default::default()
        }),
        200
    );
}

fn folder_back(t: &mut Checks) {
    use crate::{
        editor::test_hints,
        folder::{
            Visit,
            original_dir_sort::{ROOT, entry, get, view},
        },
    };
    let dead = |row| {
        let mut e = editor("one\ntwo\nthree\nfour");
        e.doc_mut().cursor = Pos { line: row, col: 0 };
        e.doc_mut().path = None;
        let stop = e.location();
        e.folder_ready(ROOT.into(), vec![entry("docs", true, 0)], Visit::Open);
        e.navigation.back.clear();
        e.navigation.back.push_back(stop);
        e
    };
    let mut e = dead(3);
    e.navigate_history(true);
    t.ok(
        9511,
        e.status == "No earlier location" && e.doc().folder.is_some(),
    );
    let mut reached = view(vec![entry("docs", true, 0)]);
    get(&mut reached).reveal(&Path::new(ROOT).join("docs"));
    reached.folder_ready(Path::new(ROOT).join("docs"), vec![], Visit::Push);
    let info = |e: &Editor| {
        (
            e.folder_history().0,
            test_hints(e).iter().any(|(_, label, _)| label == "Back"),
        )
    };
    t.eq(
        9607,
        [info(&dead(0)), info(&reached)],
        [(false, false), (true, true)],
    );
}
