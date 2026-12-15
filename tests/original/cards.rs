//! Original wordmark and help card, with guard rows and columns around
//! the logical canvas. A write beyond the canvas must be detectable.
use super::{Cell, Screen, about, help};
use crate::{
    dialog::{ABOUT_HEIGHT, ABOUT_LAST, Dialog, Kind, Rect},
    editor::Editor,
    input::{Key, Mods},
    menu::Action,
    original::{
        Checks,
        editor::{editor, keys},
    },
    width::char_width,
};
fn marks(s: &Screen, background: &Cell) -> Vec<(usize, usize, Cell)> {
    s.cells
        .iter()
        .enumerate()
        .filter(|(_, c)| *c != background)
        .map(|(i, c)| (i % s.cols, i / s.cols, c.clone()))
        .collect()
}
fn frame(w: usize, n: u8) -> Vec<(usize, usize, Cell)> {
    let mut s = Screen::default();
    s.reset(ABOUT_HEIGHT + 6, w + 12);
    let bg = s.cells[0].clone();
    about::draw(&mut s, 3, 6, w, n);
    marks(&s, &bg)
}
fn logo(t: &mut Checks) {
    let fits = |w| {
        (0..=ABOUT_LAST + 3).all(|n| {
            frame(w, n)
                .iter()
                .all(|(x, y, _)| (6..6 + w).contains(x) && (3..3 + ABOUT_HEIGHT).contains(y))
        })
    };
    t.ok(3334, fits(51));
    let end = frame(51, ABOUT_LAST);
    t.ok(3335, end == frame(51, ABOUT_LAST + 50));
    let x = || end.iter().map(|p| p.0);
    t.ok(
        3336,
        x().max()
            .zip(x().min())
            .is_some_and(|(hi, lo)| hi - lo >= 30),
    );
    t.ok(3337, fits(20));
    let mut e = editor("");
    e.action(Action::About);
    let d = e.dialog.as_mut().unwrap();
    t.eq(3338, d.about_frame(24), Some(0));
    for _ in 0..ABOUT_LAST + 10 {
        d.advance_about(d.about_frame(24).unwrap());
    }
    t.ok(
        3339,
        d.about_frame(24) == Some(ABOUT_LAST) && !d.advance_about(ABOUT_LAST),
    );
    // The Rust layout reserves rows separately from the message string.
    t.ok(
        3340,
        d.rect(24, 80).h >= ABOUT_HEIGHT + 4 + d.message.lines().count(),
    );
    t.ok(
        3341,
        d.message
            .contains(concat!("CMeDit Rust ", env!("CARGO_PKG_VERSION"))),
    );
}
fn card(w: usize) -> (Vec<(usize, usize, Cell)>, bool) {
    let r = Rect {
        x: 4,
        y: 3,
        w: w + 4,
        h: 29,
    };
    let d = Dialog::help();
    let card = d.card(r, 0);
    let height = card.height;
    let mut s = Screen::default();
    s.reset(r.h + 6, r.w + 40);
    let bg = s.cells[0].clone();
    help::draw(&mut s, r, card, "F9");
    let body = marks(&s, &bg);
    let fits = body
        .iter()
        .all(|(x, y, _)| (6..6 + w).contains(x) && (4..4 + height).contains(y));
    (body, fits)
}
pub(crate) fn run(t: &mut Checks) {
    logo(t);
    let mut e = Editor::new(30, 100, Default::default());
    let f1 = Key::Function(1, Mods::default());
    e.update(f1.clone());
    let d = e.dialog.as_ref().unwrap();
    t.eq(3342, &d.kind, &Kind::Help(0));
    t.eq(3343, d.buttons[d.focus].as_str(), "Close");
    let c = d.card(d.rect(30, 100), 0);
    t.ok(3344, c.height >= c.lines && d.message.is_empty());
    let (cells, fit) = card(71);
    t.ok(3345, !cells.is_empty());
    t.ok(3346, fit);
    t.ok(3347, card(40).1);
    t.ok(3348, cells.iter().all(|(_, _, c)| char_width(c.ch) == 1));
    e.update(Key::Enter);
    t.ok(3349, e.dialog.is_none());
    t.ok(3350, e.doc().path.is_none() && e.doc().buffer.is_empty());
    keys(&mut e, [f1, Key::Tab, Key::Enter]);
    let manual = |e: &Editor| matches!(e.doc().generated, crate::document::Generated::Manual);
    t.ok(3351, manual(&e));
    t.ok(3352, e.doc().readonly);
    let text = e.doc().buffer.text().into_owned();
    t.ok(3353, !text.is_empty());
    t.ok(3354, e.dialog.is_none());
    e.update(Key::Char('x'));
    t.ok(3355, e.doc().buffer.text() == text);
    t.ok(3356, !e.doc().modified());
    e.update(Key::Ctrl('n'));
    e.action(Action::Manual);
    t.eq(3357, e.docs.len(), 2);
    t.ok(3358, manual(&e));
    e.update(Key::Ctrl('w'));
    t.ok(3359, e.recents.is_empty());
}
