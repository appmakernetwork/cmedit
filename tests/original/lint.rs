//! Spec.hs lint parsers, discovery policy, selection and navigation.
//! The catalogue tests supply availability without launching user tools.
use super::{Lint, Version};
use crate::{
    buffer::Pos,
    editor::Editor,
    input::{Key, Mods, Nav},
    lint::{
        Diagnostic,
        Severity::{self, *},
        TOOLS,
        Tool::*,
        may_fetch, parse,
    },
    menu::Action,
    original::{
        Checks,
        editor::{editor, lines, load},
        image_view::blank,
    },
};
use std::path::Path;
fn severities(ds: &[Diagnostic]) -> Vec<Severity> {
    ds.iter().map(|d| d.severity).collect()
}
fn codes(ds: &[Diagnostic]) -> Vec<&str> {
    ds.iter().map(|d| d.code.as_str()).collect()
}
fn parsed(t: &mut Checks) {
    let r = parse(
        Ruff,
        "Found 2 errors.\n\nfoo.py:3:8: F401 [*] 'os' imported but unused\nfoo.py:10:1: E999 SyntaxError: invalid syntax\n",
    );
    t.eq(3725, r.len(), 2);
    t.eq(3726, r.first().map(|d| d.pos.line), Some(2));
    t.eq(3727, r.first().map(|d| d.pos.col), Some(7));
    t.eq(3728, r.first().map(|d| d.code.as_str()), Some("F401"));
    t.eq(3729, r.first().map(|d| d.severity), Some(Warning));
    t.eq(
        3730,
        r.first().map(|d| d.message.as_str()),
        Some("'os' imported but unused"),
    );
    t.eq(3731, severities(&r), [Warning, Error]);
    let f = parse(
        Flake8,
        "foo.py:1:1: E999 IndentationError: unexpected indent\nfoo.py:2:5: F401 'os' imported but unused\n",
    );
    t.eq(3732, severities(&f), [Error, Warning]);
    t.eq(3733, codes(&f), ["E999", "F401"]);
    let js=parse(Eslint,"/w/foo.js
   1:10  error    Unexpected var  no-var
  12:3   warning  'y' is assigned a value but never used. Allowed unused vars must match /^_/u  @typescript-eslint/no-unused-vars
   0:0   error    Parsing error: Unexpected token )

✖ 3 problems (2 errors, 1 warning)
  1 error and 0 warnings potentially fixable with the `--fix` option.\n");
    t.eq(3734, js.len(), 3);
    t.eq(3735, js.first().map(|d| d.pos), Some(Pos::start(0)));
    t.eq(3736, js.first().map(|d| d.code.as_str()), Some(""));
    t.eq(
        3737,
        js.first().map(|d| d.message.as_str()),
        Some("Parsing error: Unexpected token )"),
    );
    t.eq(3738, js.get(1).map(|d| d.pos), Some(Pos::new(0, 9)));
    t.eq(3739, js.get(1).map(|d| d.code.as_str()), Some("no-var"));
    t.eq(3740, js.get(1).map(|d| d.severity), Some(Error));
    t.eq(
        3741,
        js.get(1).map(|d| d.message.as_str()),
        Some("Unexpected var"),
    );
    t.eq(
        3742,
        js.get(2).map(|d| d.code.as_str()),
        Some("@typescript-eslint/no-unused-vars"),
    );
    t.eq(3743, js.get(2).map(|d| d.severity), Some(Warning));
    let css = parse(
        Stylelint,
        "a.scss:2:3: Unexpected unit [error]\na.scss:4:5: Unexpected thing (unit-no-unknown) [error]\n",
    );
    t.eq(3744, severities(&css), [Error, Error]);
    t.eq(3745, codes(&css), ["", "unit-no-unknown"]);
    t.eq(
        3746,
        css.iter().map(|d| d.message.as_str()).collect::<Vec<_>>(),
        ["Unexpected unit", "Unexpected thing"],
    );
    let sh = parse(
        Shellcheck,
        "-:2:1: warning: foo unused [SC2034]\n-:5:3: note: minor thing [SC2086]\n-:7:1: error: bad [SC1009]\n",
    );
    t.eq(3747, severities(&sh), [Warning, Info, Error]);
    t.eq(3748, codes(&sh), ["SC2034", "SC2086", "SC1009"]);
    let py = parse(
        Pyright,
        "  /path/foo.py:12:5 - error: Something wrong (reportGeneralTypeIssues)\n  /path/foo.py:3:1 - warning: mild (reportUnusedImport)\n1 error, 1 warning, 0 informations \n",
    );
    let d = py.iter().find(|d| d.severity == Error);
    t.eq(3749, py.len(), 2);
    t.eq(3750, d.map(|d| d.pos), Some(Pos::new(11, 4)));
    t.eq(
        3751,
        d.map(|d| d.code.as_str()),
        Some("reportGeneralTypeIssues"),
    );
    t.eq(3752, d.map(|d| d.message.as_str()), Some("Something wrong"));
    let win = parse(Flake8, "C:\\x\\foo.py:1:2: E501 line too long\n");
    t.eq(
        3753,
        win.iter()
            .map(|d| (d.pos, d.code.as_str()))
            .collect::<Vec<_>>(),
        [(Pos::new(0, 1), "E501")],
    );
    t.eq(
        3754,
        parse(Flake8, &"foo.py:1:1: E501 x\n".repeat(600)).len(),
        500,
    );
    for (i, (path, head, expected)) in [
        (
            "/home/u/.local/bin/pyright",
            "#!/bin/sh\nexec corepack yarn pyright \"$@\"\n",
            true,
        ),
        (
            "/usr/lib/node_modules/corepack/dist/yarn.js",
            "#!/usr/bin/env node\n",
            true,
        ),
        ("/usr/lib/node_modules/npm/bin/npx-cli", "", true),
        (
            "/venv/bin/pyright",
            "#!/venv/bin/python\nfrom pyright.cli import entrypoint\n",
            true,
        ),
        ("/usr/bin/shellcheck", "\x7fELF\0\0\0corepack", false),
        (
            "/venv/bin/ruff",
            "#!/venv/bin/python\nfrom ruff.__main__ import find_ruff_bin\n",
            false,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(
            3755 + i,
            may_fetch(Path::new(path), head.as_bytes()),
            expected,
        )
    }
}
fn diag(l: usize, c: usize, sev: Severity) -> Diagnostic {
    Diagnostic {
        pos: Pos::new(l, c),
        severity: sev,
        code: String::new(),
        message: String::new(),
        tool: Ruff,
        span: (0, 0),
    }
}
fn spans(t: &mut Checks) {
    for (i, (s, x, span)) in [
        ("foo bar", 0, (0, 3)),
        ("a+b", 1, (1, 2)),
        ("abc", 10, (2, 3)),
        ("", 0, (0, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut e = editor(s);
        e.attach_issues(vec![diag(0, x, Warning)]);
        t.eq(
            3766 + i,
            (e.issues.attached[0].span, e.issues.attached[0].severity),
            (span, Warning),
        );
    }
    let mut e = editor("foobar");
    e.attach_issues(vec![diag(0, 0, Warning), diag(0, 0, Error)]);
    t.eq(3770, severities(e.issues.at_line(0)), [Error, Warning]);
    t.eq(
        3771,
        e.issues.at(Pos::new(0, 2)).map(|d| d.severity),
        Some(Error),
    );
    t.ok(3772, e.issues.at(Pos::new(1, 2)).is_none());
    let tools = |name: &str| {
        TOOLS
            .into_iter()
            .filter(|v| v.matches(Path::new(name)))
            .collect::<Vec<_>>()
    };
    t.eq(3773, tools("a.PY"), [Ruff, Flake8, Pyright]);
    t.eq(3774, tools("a.tsx"), [Eslint]);
    t.ok(3775, tools("Makefile").is_empty());
    t.eq(3776, TOOLS[Shellcheck as usize], Shellcheck);
    t.eq(3777, TOOLS.len(), 6);
}
fn python() -> Editor {
    let mut e = editor("");
    load(&mut e, "/w/a.py", "import os\n");
    e.issues.tools = [Some(true); 6];
    e
}
fn gating(t: &mut Checks) {
    let runs = |e: &Editor, saved| {
        Version::get(e).map(|v| {
            let mut found = [None; 6];
            let mut out = vec![];
            for tool in TOOLS {
                if v.applies(tool, saved, &found) {
                    out.push(tool);
                    found[tool as usize] = Some(true);
                }
            }
            out
        })
    };
    let mut e = python();
    e.config.lint = false;
    t.ok(3790, runs(&e, false).is_none());
    t.eq(3791, runs(&python(), false), Some(vec![Ruff]));
    let mut e = python();
    e.config.lint_tools = [true; 6];
    t.eq(3792, runs(&e, false), Some(vec![Ruff]));
    t.eq(3793, runs(&e, true), Some(vec![Ruff, Pyright]));
    let mut e = python();
    e.config.lint_tools[Ruff as usize] = false;
    t.eq(3794, runs(&e, false), Some(vec![Flake8]));
    let mut e = editor("");
    load(&mut e, "/w/t.csv", "a,b\n1,2");
    t.ok(3795, Version::get(&e).is_none());
    let mut e = python();
    e.doc_mut().image = Some(blank(1, 1, "test").into());
    t.ok(3796, Version::get(&e).is_none());
    t.ok(3797, Version::get(&editor("x=1\n")).is_none());
    let mut e = python();
    e.doc_mut().path = Some("cmedit://x.py".into());
    t.ok(3798, Version::get(&e).is_none());
}
fn editor_checks(t: &mut Checks) {
    let plain = || {
        let mut e = editor("");
        load(&mut e, "/w/n.txt", "hello\nworld");
        e
    };
    let mut e = plain();
    for (i, key) in [Key::Char('z'), Key::Ctrl('z'), Key::Ctrl('y')]
        .into_iter()
        .enumerate()
    {
        let seq = e.doc().revision;
        e.update(key);
        t.ok(3799 + i, e.doc().revision > seq);
    }
    // Navigation branches from the typed document, before undo and redo.
    let mut nav = plain();
    nav.update(Key::Char('z'));
    let seq = nav.doc().revision;
    nav.update(Key::Nav(Nav::Down, Mods::default()));
    t.eq(3802, nav.doc().revision, seq);
    let menu = |e: &Editor| {
        e.menu_items(2)
            .iter()
            .any(|item| item.action == Action::Key(Key::Function(8, Mods::default())))
    };
    t.ok(3811, !menu(&plain()));
    let mut py = python();
    t.ok(3812, menu(&py));
    py.config.lint = false;
    t.ok(3814, !menu(&py));
    let mut e = editor("aaa\nbbb\nccccc");
    e.doc_mut().path = Some("/w/n.txt".into());
    let mut err = diag(0, 0, Error);
    err.code = "E1".into();
    err.message = "bad".into();
    let mut warn = diag(2, 0, Warning);
    warn.code = "W1".into();
    warn.message = "meh".into();
    let mut info = diag(2, 4, Info);
    info.message = "note".into();
    e.attach_issues(vec![err.clone(), warn, info]);
    let problems = e
        .issues
        .attached
        .iter()
        .map(|d| crate::lint::Problem {
            path: "/w/n.txt".into(),
            diag: d.clone(),
        })
        .collect::<Vec<_>>();
    let counts = crate::lint::summary(&problems);
    t.ok(3803, counts.starts_with("1 error, 2 warnings"));
    t.ok(3813, menu(&e));
    t.eq(
        3804,
        e.issues.at(e.doc().cursor).map(|d| d.severity),
        Some(Error),
    );
    t.ok(3809, e.status_right().contains("ruff: 1E 2W"));
    e.next_problem(false);
    t.eq(3805, e.doc().cursor.line, 2);
    e.doc_mut().cursor = Pos::new(2, 4);
    e.next_problem(false);
    t.eq(3806, e.doc().cursor.line, 0);
    e.attach_issues(vec![]);
    e.next_problem(false);
    t.eq(3807, e.doc().cursor, Pos::start(0));
    let mut pyr = diag(1, 0, Warning);
    pyr.tool = Pyright;
    pyr.code = "reportX".into();
    pyr.message = "hm".into();
    e.attach_issues(vec![pyr.clone(), err.clone()]);
    let badge = &e.issues.badge;
    t.ok(
        3808,
        badge
            .find("ruff")
            .zip(badge.find("pyright"))
            .is_some_and(|(a, b)| a < b),
    );
    e.attach_issues(vec![err.clone(), pyr]);
    t.ok(3810, e.status_right().contains("ruff+pyright: "));
    // A switch immediately invalidates any outstanding active-file results.
    let mut e = python();
    let mut lint = Lint::default();
    lint.tick(&mut e);
    e.attach_issues(vec![err]);
    lint.tick(&mut e);
    t.ok(3819, !e.issues.attached.is_empty());
    e.config.lint = false;
    lint.tick(&mut e);
    t.ok(3817, e.issues.attached.is_empty());
    let mut e = Editor::new(200, 110, Default::default());
    e.update(Key::Ctrl(','));
    let row = crate::settings::ROWS
        .iter()
        .position(|r| r.key == "lint-ruff")
        .unwrap();
    let snapshot = |e: &Editor| {
        let s = e.settings.as_ref().unwrap();
        (s.selected, crate::settings::ROWS[row].current(&s.draft))
    };
    let before = snapshot(&e);
    t.ok(3820, lines(&e).join("").contains('✗'));
    e.issues.tools = [Some(true); 6];
    t.ok(3821, lines(&e).join("").contains('✓'));
    t.ok(3822, before == snapshot(&e) && before.0 == 0);
    t.eq(3823, crate::width::char_width('✓'), 1);
    t.eq(3824, crate::width::char_width('✗'), 1);
}
pub(crate) fn run(t: &mut Checks) {
    parsed(t);
    spans(t);
    gating(t);
    editor_checks(t);
    inactive(t);
    detection(t);
}

fn inactive(t: &mut Checks) {
    use std::{
        sync::{Arc, mpsc},
        time::Duration,
    };
    let mut e = editor("");
    load(&mut e, "/w/a.py", "aaa");
    let a = e.active;
    let mut lint = Lint::default();
    let version = Version::get(&e).unwrap();
    lint.active = Some(version.clone());
    let (tx, rx) = mpsc::channel();
    lint.worker.notify_on_finish(Arc::new(move || {
        let _ = tx.send(());
    }));
    lint.worker.start(move |_, out| {
        let _ = out.send((version, vec![diag(0, 0, Error)], [None; 6]));
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    load(&mut e, "/w/b.py", "bbb");
    let b = e.active;
    lint.tick(&mut e);
    t.ok(3816, e.issues.attached.is_empty());
    e.switch(a);
    e.sync_issues();
    t.ok(
        3815,
        e.issues.attached.len() == 1 && e.issues.attached[0].severity == Error,
    );
    e.attach_issues(vec![diag(0, 0, Error)]);
    e.switch(b);
    e.attach_issues(vec![diag(0, 0, Error)]);
    e.config.lint = false;
    lint.tick(&mut e);
    e.switch(a);
    e.sync_issues();
    t.ok(3818, e.issues.attached.is_empty());
}
pub(crate) fn requested(e: &Editor) -> bool {
    Version::get(e).is_some()
}

fn detection(t: &mut Checks) {
    use std::fs;
    let tmp = crate::original::Scratch::new();
    let bin = tmp.0.join("bin");
    let ran = tmp.0.join("ran");
    let dist = tmp.0.join("lib/corepack/dist");
    for dir in [&bin, &ran, &dist] {
        fs::create_dir_all(dir).unwrap();
    }
    let script = |file: &Path, body: &str| {
        fs::write(file, format!("#!/bin/sh\n{body}\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
        }
    };
    let marker = |name: &str| {
        format!(
            ": > '{}'",
            ran.join(name).display().to_string().replace('\'', "'\\''")
        )
    };
    script(&bin.join("corepack"), &marker("corepack"));
    script(
        &bin.join("pyright"),
        &format!("{}\n# corepack yarn pyright", marker("corepack")),
    );
    script(
        &bin.join("ruff"),
        &format!("{}\necho 'ruff 9.9.9'", marker("ruff")),
    );
    script(&dist.join("eslint.js"), &marker("eslint"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(dist.join("eslint.js"), bin.join("eslint")).unwrap();
    #[cfg(not(unix))]
    script(
        &bin.join("eslint"),
        &format!("{}\n# corepack", marker("eslint")),
    );
    // Supply the search path directly. Never change a concurrently running
    // test's process environment or make the real system tools candidates.
    let probe =
        || super::discover(&tmp.0, false, Some(bin.as_os_str()), &Default::default()).unwrap();
    let before = probe();
    let untouched = || {
        ["corepack", "ruff", "eslint"]
            .iter()
            .all(|s| !ran.join(s).exists())
    };
    t.ok(3761, untouched());
    t.eq(
        3762,
        [Ruff, Pyright, Eslint, Flake8].map(|tool| before[tool as usize]),
        [Some(true), Some(true), Some(true), Some(false)],
    );
    let mut e = Editor::new(200, 110, Default::default());
    e.update(Key::Ctrl(','));
    // The installed PATH fixture lives outside the workspace. Run the
    // same bounded version phase as the settings worker.
    let root = tmp.0.join("workspace");
    fs::create_dir(&root).unwrap();
    let details = super::versions(
        &root,
        false,
        Some(bin.as_os_str()),
        before,
        &Default::default(),
    )
    .unwrap();
    e.issues.tools = details.found;
    e.issues.versions = details.versions;
    let status = lines(&e).join("\n");
    t.eq(
        3763,
        (ran.join("ruff").exists(), status.contains("ruff 9.9.9")),
        (true, true),
    );
    t.ok(
        3764,
        !ran.join("corepack").exists() && !ran.join("eslint").exists(),
    );
    t.ok(
        3765,
        [Pyright, Eslint]
            .iter()
            .all(|&tool| e.issues.tools[tool as usize] == Some(true))
            && status.matches("version unchecked").count() >= 2,
    );
}
