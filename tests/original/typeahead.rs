//! FolderPolishSpec. Feed keys to the editor and age the driver's actual
//! generation timer without sleeping or relying on the machine clock.
use super::{Driver, Duration, Instant};
use crate::{
    editor::Editor,
    folder::{
        naming::original_naming::shown,
        original_dir_sort::{folder, name},
    },
    input::{Button, Key, Nav},
    original::{
        Checks,
        editor::{editor, keys, lines},
        panel::{NONE, press},
    },
};
fn typed(s: &str) -> Editor {
    let mut e = shown();
    keys(&mut e, s.chars().map(Key::Char));
    e
}
pub(crate) fn run(t: &mut Checks) {
    let mut e = typed("ma");
    t.eq(9255, name(folder(&e)), "main.hs");
    t.eq(9256, folder(&e).typeahead.as_str(), "ma");
    let mut d = Driver::default();
    d.tick(&mut e);
    let before = folder(&e).typed_generation;
    e.update(Key::Char('k'));
    t.eq(9257, name(folder(&e)), "makefile");
    t.ok(9258, lines(&e).join("\n").contains("Go to: mak"));
    d.typed.as_mut().unwrap().2 = Instant::now() - Duration::from_secs(2);
    d.tick(&mut e);
    let generation = folder(&e).typed_generation;
    t.ok(9260, generation != before && folder(&e).typeahead == "mak");
    let active = d
        .typed
        .is_some_and(|(id, g, _)| id == e.doc().id && g == generation);
    d.typed.as_mut().unwrap().2 = Instant::now() - Duration::from_secs(2);
    d.tick(&mut e);
    t.ok(9259, folder(&e).typeahead.is_empty());
    t.ok(9261, !lines(&e).join("\n").contains("Go to:"));
    t.ok(9264, active && d.typed.is_none());
    let e = typed("zq");
    t.ok(
        9262,
        name(folder(&e)) == name(folder(&shown()))
            && !folder(&e).matched
            && lines(&e).join("\n").contains("no name starts with that"),
    );
    let mut e = typed("ma");
    e.update(Key::Nav(Nav::Right, NONE));
    t.ok(9263, folder(&e).typeahead.is_empty());
    let mut e = shown();
    e.update(Key::Char(' '));
    t.ok(9265, folder(&e).look.is_some());
    let mut m = typed("ma");
    let fx = m.update(Key::Esc);
    t.ok(
        9266,
        fx.is_empty() && folder(&m).typeahead.is_empty() && name(folder(&m)) == "main.hs",
    );
    keys(&mut e, "ma".chars().map(Key::Char));
    let a = !folder(&e).typeahead.is_empty();
    e.update(Key::Esc);
    t.ok(
        9267,
        a && folder(&e).typeahead.is_empty() && folder(&e).look.is_some(),
    );
    let e = typed("ma ");
    t.ok(
        9268,
        folder(&e).typeahead == "ma " && folder(&e).look.is_none(),
    );
    let e = typed("README.");
    t.ok(
        9269,
        folder(&e).typeahead == "README." && name(folder(&e)) == "README.md",
    );
    let dialog = || {
        let mut e = editor("");
        e.search.term = "seeded".into();
        e.open_find(false);
        e
    };
    let mut e = dialog();
    let mut r = press(10, 3, 1);
    r.pressed = false;
    let mut m = press(11, 3, 1);
    m.button = Button::None;
    m.drag = true;
    keys(&mut e, [Key::Mouse(r), Key::Mouse(m), Key::Char('x')]);
    t.eq(9270, e.dialog.as_ref().map(|d| d.value(0)), Some("x"));
    let mut e = dialog();
    keys(&mut e, [Key::Nav(Nav::Right, NONE), Key::Char('y')]);
    t.eq(9271, e.dialog.as_ref().map(|d| d.value(0)), Some("seededy"));
}
