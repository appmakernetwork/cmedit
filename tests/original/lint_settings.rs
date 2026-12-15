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
}
