//! Spec.hs preferences and preserving user-written configuration.
use super::{
    Checks,
    editor::{editor, keys, lines, load},
};
use crate::{
    config::Config,
    editor::{Editor, Effect},
    input::Key,
    menu::Action,
    settings::rewrite,
};
use std::path::Path;
fn parse(s: &str) -> (Config, Vec<String>) {
    let mut c = Config::default();
    let w = c.apply(s);
    (c, w)
}
fn config(t: &mut Checks) {
    let defaults = Config::default();
    t.eq(3360, parse("").0, defaults.clone());
    let (c, w) =
        parse("tab-width = 8\nindent = spaces\nword-wrap = yes\n# comment\n\nline-numbers = on");
    t.eq(3361, c.tab_width, 8);
    t.ok(3362, c.spaces);
    t.ok(3363, c.wrap);
    t.ok(3364, c.numbers);
    t.ok(3365, w.is_empty());
    let e = Editor::new(24, 80, c);
    let (c, w) = parse("tab-width = 99\nbogus = 1\nauto-indent = false\nnonsense");
    t.eq(3366, c.tab_width, 4);
    t.ok(3367, !c.auto_indent);
    t.eq(3368, w.len(), 3);
    t.ok(
        3369,
        [1, 2, 4]
            .iter()
            .all(|n| w.iter().any(|s| s.contains(&format!("line {n}:")))),
    );
    t.ok(
        3370,
        parse("whitespace = true  # trailing comment").0.whitespace,
    );
    t.ok(
        3371,
        e.config.wrap && e.config.numbers && e.config.tab_width == 8,
    );
    let want = Config {
        tab_width: 8,
        wrap: true,
        spaces: true,
        theme: "light-terminal".into(),
        trim: true,
        ..Config::default()
    };
    let roundtrip = |s, c: &Config| parse(&rewrite(s, c)).0 == *c;
    t.ok(3372, roundtrip("", &want));
    t.ok(3373, roundtrip("# my settings\ntab-width = 4\n", &want));
    t.ok(3374, roundtrip("", &defaults));
    t.eq(3375, rewrite("# header\n", &defaults), "# header\n");
    let src =
        "# header comment\nword-wrap = off # keep wrapped\nbogus = 1\nnonsense\ntheme = dark\n";
    let out = rewrite(src, &want);
    for (i, p) in [
        "# header comment",
        "# keep wrapped",
        "word-wrap = on # keep wrapped",
        "bogus = 1",
        "nonsense",
        "theme = light",
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(3376 + i, out.contains(p))
    }
    t.ok(3382, roundtrip(src, &want));
    let wrap = Config {
        wrap: true,
        ..Default::default()
    };
    let dup = rewrite("word-wrap = off\nword-wrap = off\n", &wrap);
    t.ok(3383, parse(&dup).0.wrap);
    t.eq(
        3384,
        dup.lines().filter(|s| s.contains("word-wrap = on")).count(),
        2,
    );
    let out = rewrite("# a config\n", &wrap);
    t.ok(3385, out.contains("word-wrap = on"));
    t.ok(3386, !out.contains("tab-width"));
    t.ok(3387, out.contains("# a config"));
}
fn recent(t: &mut Checks) {
    let mut e = editor("");
    let a = Path::new("/tmp/a.txt");
    let b = Path::new("/tmp/b.hs");
    load(&mut e, "/tmp/a.txt", &"line here\n".repeat(30));
    e.doc_mut().cursor = crate::buffer::Pos { line: 9, col: 1 };
    load(&mut e, "/tmp/b.hs", "b");
    t.eq(
        3395,
        e.recents.iter().map(|p| p.as_path()).collect::<Vec<_>>(),
        [b, a],
    );
    load(&mut e, "/tmp/a.txt", &"line here\n".repeat(30));
    t.ok(
        3396,
        e.recents.front().is_some_and(|p| p == a)
            && e.doc().cursor == crate::buffer::Pos { line: 9, col: 1 },
    );
    t.ok(3398, e.recents.front().is_some_and(|p| p == a));
    t.ok(
        3402,
        !e.menu_items(0)
            .iter()
            .any(|it| it.action == Action::Recent(a.into())),
    );
    e.update(Key::Ctrl('w'));
    let menu = e.menu_items(0);
    t.ok(
        3401,
        menu.iter().any(|it| matches!(it.action, Action::Recent(_))),
    );
    e.update(Key::Alt('f'));
    if let Some(m) = &mut e.menu
        && let Some(i) = m
            .items
            .iter()
            .position(|it| it.action == Action::Recent(a.into()))
    {
        m.selected = i
    }
    t.ok(3403, e.update(Key::Enter).contains(&Effect::Open(a.into())));
}
pub(super) fn run(t: &mut Checks) {
    config(t);
    recent(t);
    let mut e = editor("hello world\nfind me here\nhello");
    keys(
        &mut e,
        [Key::CtrlShift('f'), Key::Paste("hello".into()), Key::Enter],
    );
    t.ok(3333, lines(&e).join("").contains("SEARCH"));
}
