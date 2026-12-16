//! Spec.hs preference indices and lint switches.
use super::{Line, ROWS, Settings, rewrite};
use crate::{
    config::Config,
    lint::{TOOLS, Tool},
    original::Checks,
};
pub(crate) fn run(t: &mut Checks) {
    let defaults = Config::default();
    // The standard specification is a contiguous prefix. The Advanced
    // section is separate and also participates in the round-trip below.
    t.eq(3778, super::SPEC.len(), 35 + TOOLS.len());
    assert!(
        ROWS.iter()
            .take(super::SPEC.len())
            .map(|r| r.key)
            .eq(super::SPEC.iter().map(|r| r.key))
    );
    let choose = |i, k| {
        let mut s = Settings::new(&defaults);
        s.selected = i;
        s.choose(k);
        s.draft
    };
    t.ok(
        3779,
        ROWS.iter()
            .enumerate()
            .all(|(i, r)| choose(i, r.current(&defaults)) == defaults),
    );
    t.ok(3780, !choose(12, 0).journal && choose(12, 1).journal);
    t.ok(3781, choose(13, 1).restore && !choose(13, 0).restore);
    t.ok(
        3782,
        !choose(19, 0).auto_reload && choose(19, 1).auto_reload,
    );
    let parse = |s: &str| {
        let mut c = Config::default();
        let w = c.apply(s);
        (c, w)
    };
    t.ok(3783, !parse("auto-reload = off\n").0.auto_reload);
    let (c, w) = parse("lint-pyright = on\nlint = off\n");
    t.ok(3784, !c.lint);
    t.ok(3785, c.lint_tools[Tool::Pyright as usize]);
    t.ok(3786, w.is_empty());
    t.eq(3787, parse("lint-foo = on\n").1.len(), 1);
    let want = Config {
        lint: false,
        lint_tools: TOOLS.map(|v| v == Tool::Pyright),
        ..Config::default()
    };
    let written = rewrite("", &want);
    t.eq(3788, parse(&written).0, want);
    t.ok(
        3789,
        ["lint = off", "lint-ruff = off", "lint-pyright = on"]
            .iter()
            .all(|s| written.contains(s)),
    );
    let mut s = Settings::new(&defaults);
    let fit = s.layout(200, 100);
    t.ok(3825, !fit.above && !fit.below);
    s.button = Some(1);
    let small = s.layout(13, 100);
    t.ok(
        3826,
        small.above
            && !small.below
            && small.visible.len() == 8
            && matches!(small.visible.last(), Some(Line::Buttons)),
    );
    choice_dialog(t);
}

// Spec.hs mixes fields, checks, choices and buttons in one ordinary
// dialog. Its small Theme fixture is distinct from the Settings sheet.
fn choice_dialog(t: &mut Checks) {
    use crate::{
        dialog::{Choice, Dialog, Kind, Result as DialogResult},
        input::{Key, Mods, Nav},
        original::editor::{editor, keys, lines},
    };
    let theme = Choice {
        label: "Theme",
        values: &["auto", "dark", "light"],
        index: 0,
        section: Some("Appearance"),
        hint: "Editor colour theme",
    };
    let tabs = Choice {
        label: "Tab width",
        values: &["2", "4", "8"],
        index: 1,
        section: None,
        hint: "Spaces per tab",
    };
    let mixed = || {
        Dialog::new(Kind::Message, "Settings", "", &["OK", "Cancel"])
            .field("Name:", "")
            .check("Wrap", false)
            .choice(theme.clone())
    };
    let mut d = mixed();
    t.eq(129, d.buttons_start() + d.buttons.len(), 5);
    t.ok(
        130,
        d.focus < d.fields.len() && d.focused_choice().is_none(),
    );
    d.update(&Key::Tab);
    let on_check = |d: &Dialog| {
        d.focus >= d.fields.len() && d.focused_choice().is_none() && d.focus < d.buttons_start()
    };
    t.ok(131, on_check(&d));
    d.update(&Key::Tab);
    t.ok(
        132,
        d.focused_choice() == Some(0) && d.focus < d.buttons_start(),
    );
    d.update(&Key::Tab);
    t.ok(
        133,
        d.focus == d.buttons_start() && d.update(&Key::Enter) == DialogResult::Submit(0),
    );
    d.update(&Key::BackTab);
    d.update(&Key::BackTab);
    t.ok(134, on_check(&d));

    let cycle = |index, next| {
        let mut c = theme.clone();
        c.index = index;
        c.cycle(next);
        c.index
    };
    t.eq(135, cycle(0, true), 1);
    t.eq(136, cycle(2, true), 0);
    t.eq(137, cycle(0, false), 2);

    let page = || {
        let mut e = editor("");
        e.dialog = Some(
            Dialog::new(Kind::Message, "Settings", "", &["OK"])
                .choice(theme.clone())
                .choice(tabs.clone()),
        );
        e
    };
    let right = Key::Nav(Nav::Right, Mods::default());
    for (id, k, n) in [
        (138, right.clone(), 1),
        (139, Key::Nav(Nav::Left, Mods::default()), 2),
        (140, Key::Char(' '), 1),
        (141, Key::Enter, 1),
    ] {
        let mut e = page();
        e.update(k);
        t.eq(id, e.dialog.as_ref().map(|d| d.choices[0].index), Some(n));
    }
    let mut e = page();
    e.update(Key::Enter);
    t.ok(142, e.dialog.is_some());
    let mut e = page();
    keys(&mut e, [Key::Tab, Key::Tab]);
    t.ok(
        143,
        e.dialog
            .as_ref()
            .is_some_and(|d| d.focus == d.buttons_start()),
    );
    e.update(Key::Enter);
    t.ok(144, e.dialog.is_none());
    let mut e = page();
    let rows = lines(&e);
    let has = |s: &str| rows.iter().any(|line| line.contains(s));
    for (i, text) in ["Theme", "auto", "‹", "›"].into_iter().enumerate() {
        t.ok(145 + i, has(text));
    }
    t.ok(
        149,
        rows.iter()
            .any(|r| ["Theme", "auto", "‹", "›"].iter().all(|s| r.contains(s))),
    );
    t.ok(150, has("Editor colour theme"));
    t.ok(151, has("Appearance"));
    e.update(right);
    t.ok(152, lines(&e).iter().any(|r| r.contains("dark")));
}
