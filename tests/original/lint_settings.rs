//! Spec.hs preference indices and lint switches.
use super::{Line, ROWS, Settings, rewrite};
use crate::{
    config::Config,
    lint::{TOOLS, Tool},
    original::Checks,
};
pub(crate) fn run(t: &mut Checks) {
    let defaults = Config::default();
    t.eq(3778, ROWS.len(), 35 + TOOLS.len());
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

// Spec's first fixture mixes one field, option, choice and two buttons.
// Rust currently puts choices in Settings, separate from ordinary Dialog.
// Observe where Tab and Enter land without inventing an extra focus slot.
fn choice_dialog(t: &mut Checks) {
    use crate::{
        dialog::{Dialog, Kind, Result as DialogResult},
        editor::Effect,
        input::{Key, Mods, Nav},
        original::editor::{editor, keys, lines},
    };
    let mixed = || {
        Dialog::new(Kind::Message, "Settings", "", &["OK", "Cancel"])
            .field("Name:", "")
            .check("Wrap", false)
    };
    let mut d = mixed();
    let mut count = 0;
    for _ in 0..10 {
        d.update(&Key::Tab);
        count += 1;
        if d.focus == 0 {
            break;
        }
    }
    t.eq(129, count, 5);
    t.ok(130, d.focus < d.fields.len());
    d.update(&Key::Tab);
    t.ok(
        131,
        d.focus == d.fields.len() && d.focus < d.buttons_start(),
    );
    d.update(&Key::Tab);
    t.ok(
        132,
        d.focus == 2 && d.focus < d.buttons_start() && d.update(&Key::Enter) == DialogResult::Stay,
    );
    let mut prev = mixed();
    prev.update(&Key::Tab);
    prev.update(&Key::Tab);
    d.update(&Key::Tab);
    t.eq(133, d.update(&Key::Enter), DialogResult::Submit(0));
    prev.update(&Key::BackTab);
    t.ok(
        134,
        prev.focus >= prev.fields.len() && prev.focus < prev.buttons_start(),
    );

    // The original Theme fixture has three choices. Exercise both an
    // actual three-choice row and the longer theme list, starting at auto.
    let index = |key| ROWS.iter().position(|r| r.key == key).unwrap();
    let theme = index("theme");
    let choices = [index("pdf-view"), theme];
    let last = [2, ROWS[theme].choices.len() - 1];
    let page = |index| {
        let mut e = editor("");
        let mut s = Settings::new(&e.config);
        s.focus(index);
        e.settings = Some(s);
        e
    };
    let cycle = |start: [usize; 2], next| -> [usize; 2] {
        std::array::from_fn(|i| {
            let mut s = Settings::new(&Config::default());
            s.focus(choices[i]);
            s.choose(start[i]);
            s.cycle(next);
            ROWS[choices[i]].current(&s.draft)
        })
    };
    t.eq(135, cycle([0, 0], true), [1, 1]);
    t.eq(136, cycle(last, true), [0, 0]);
    t.eq(137, cycle([0, 0], false), last);
    let right = Key::Nav(Nav::Right, Mods::default());
    for (id, k, n) in [
        (138, right.clone(), [1, 1]),
        (139, Key::Nav(Nav::Left, Mods::default()), last),
        (140, Key::Char(' '), [1, 1]),
        (141, Key::Enter, [1, 1]),
    ] {
        let after = choices.map(|i| {
            let mut e = page(i);
            e.update(k.clone());
            e.settings.as_ref().map(|s| ROWS[i].current(&s.draft))
        });
        t.eq(id, after, n.map(Some));
    }
    let mut e = page(theme);
    e.update(Key::Enter);
    t.ok(142, e.settings.is_some());
    // Start two choices before the buttons, as in the two-row fixture.
    let mut e = page(ROWS.len() - 2);
    keys(&mut e, [Key::Tab, Key::Tab]);
    t.ok(143, e.settings.as_ref().is_some_and(|s| s.button.is_some()));
    let save = e.update(Key::Enter);
    if save == [Effect::SaveSettings] {
        e.settings_saved(Ok(()));
    }
    t.ok(144, e.settings.is_none());
    let mut e = page(theme);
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
