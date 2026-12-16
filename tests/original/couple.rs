//! TermCoupleSpec. Use the terminal decoder and editor. Test marks and
//! candidate commands stay in memory, including untrusted prompt text.
use super::{
    Checks,
    editor::{editor, lines, load, screen},
    panel::{CTRL, NONE, action, active, opened, press, tab, writes},
};
use crate::{
    buffer::Pos,
    control::{Item, client_args, doc_title, line_suffix},
    editor::{Editor, Effect},
    input::{Button, Key},
    lint::{
        Severity::{Error, Warning},
        parse_errors,
    },
    terminal::{Action, Clock, Link, Request},
    width,
};
use std::path::Path;
fn bash(mut e: Editor) -> Editor {
    e = opened(e, b"");
    let t = active(&mut e);
    t.cwd = "/w".into();
    t.shell = "bash".into();
    t.blocks.authenticate("n0nce".into());
    e.resize(e.rows, e.cols);
    e
}
pub(crate) fn sh() -> Editor {
    bash(Editor::new(30, 100, Default::default()))
}
const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";
fn exec(cmd: &str, nonce: &str) -> String {
    format!("\r\n\x1b]633;E;{cmd};{nonce}\x07\x1b]133;C\x07")
}
fn feed(e: &mut Editor, ms: u64, s: &str) {
    active(e).feed_at(
        s.as_bytes(),
        Clock {
            ms,
            unix: 1_000_000 + ms / 1000,
        },
    );
}
pub(crate) fn run_at(e: &mut Editor, ms: u64, cmd: &str, out: &str, status: i32) {
    feed(e, ms, &format!("{PROMPT}{cmd}"));
    feed(e, ms, &format!("{}{out}", exec(cmd, "n0nce")));
    feed(e, ms + 1500, &format!("\x1b]133;D;{status}\x07{PROMPT}"));
}
fn blocks(t: &mut Checks) {
    let mut e = sh();
    feed(&mut e, 0, PROMPT);
    feed(&mut e, 1000, &exec("make -j8", "n0nce"));
    feed(
        &mut e,
        13400,
        &format!("\r\n\r\n\r\n\r\n\x1b]133;D;2\x07{PROMPT}"),
    );
    let one = &tab(&e).blocks;
    t.eq(7721, one.rows.len(), 2);
    let b = &one.rows[1];
    let p = &one.rows[0];
    t.eq(7722, (b.prompt, b.output, b.end), (0, Some(1), Some(5)));
    t.eq(7723, (b.exit, b.command.as_str()), (Some(2), "make -j8"));
    t.eq(7724, b.label(), "make -j8 · exit 2 · 12.4 s");
    t.ok(7725, b.badge() == '✗' && b.end.is_some());
    t.ok(
        7726,
        p.output.is_none() && p.input.map(|(y, _)| y) == Some(5),
    );
    let mut rep = sh();
    feed(
        &mut rep,
        0,
        &format!("{PROMPT}{PROMPT}\r\n{PROMPT}\r\n\x1b]133;A\x07"),
    );
    t.eq(7727, tab(&rep).blocks.rows.len(), 1);
    t.eq(
        7728,
        tab(&rep).blocks.rows.front().map(|b| b.prompt),
        Some(2),
    );
    let mut lost = sh();
    feed(&mut lost, 0, "\x1b]133;A\x07");
    feed(&mut lost, 1000, "\r\n\x1b]133;C\x07");
    feed(&mut lost, 2000, "\r\n\r\n\r\n\x1b]133;A\x07");
    t.eq(
        7729,
        tab(&lost).blocks.rows.get(1).map(|b| (b.end, b.exit)),
        Some((Some(4), None)),
    );
    let mut run = sh();
    feed(&mut run, 0, "\x1b]133;A\x07");
    feed(&mut run, 1000, &exec("sleep 9", "n0nce"));
    let r = &tab(&run).blocks.rows[0];
    t.eq(7730, r.badge(), '●');
    t.ok(7731, !tab(&run).empty_prompt());
    t.ok(7732, tab(&e).empty_prompt());
    t.ok(7733, tab(&sh()).blocks.rows.front().is_none());
    active(&mut run).stats.tick(Clock {
        ms: 3000,
        unix: 1_000_003,
    });
    t.ok(
        7734,
        tab(&run).blocks.rows[0]
            .label_at(tab(&run).stats.job.as_ref())
            .contains("running 2.0 s"),
    );
    let mut d = sh();
    feed(&mut d, 0, "\x1b]133;A\x07\x1b]133;D;0\x07");
    let ds = &tab(&d).blocks;
    t.ok(
        7735,
        ds.rows.len() == 1
            && ds.rows[0].end.is_none()
            && ds.rows[0].exit.is_none()
            && ds.finished == 0,
    );
    let bs = &mut active(&mut d).blocks;
    bs.set_limit(50);
    for i in 0..200 {
        bs.mark(i * 3, 0, 'A', "");
        bs.mark(i * 3 + 1, 0, 'C', "");
        bs.mark(i * 3 + 2, 0, 'D', "0");
    }
    t.eq(7736, bs.rows.len(), 50);
    t.eq(7737, bs.rows.front().map(|b| b.prompt), Some(597));
    t.eq(
        7738,
        bs.rows
            .iter()
            .filter(|b| (590..=597).contains(&b.prompt))
            .map(|b| b.prompt)
            .collect::<Vec<_>>(),
        [597, 594, 591],
    );
    t.ok(
        7739,
        bs.rows.iter().any(|b| b.prompt == 594) && !bs.rows.iter().any(|b| b.prompt == 595),
    );
    t.eq(7740, one.completed().map(|b| b.prompt), Some(0));
}
fn errors(t: &mut Checks) {
    let gcc = parse_errors(
        "gcc -c foo.c\nfoo.c: In function 'main':\nfoo.c:3:5: error: 'x' undeclared (first use in this function)\n    3 |   x = 1;\n      |   ^\nsrc/bar.c:10:1: warning: control reaches end of non-void function [-Wreturn-type]\nmake: *** [Makefile:12: foo.o] Error 1\n",
    );
    t.ok(7741,matches!(gcc.as_slice(),[a,_] if a.path==Path::new("foo.c")&&a.diag.pos==Pos::new(2,4)&&a.diag.severity==Error));
    t.ok(
        7742,
        gcc.first()
            .is_some_and(|a| a.diag.message.contains("'x' undeclared")),
    );
    t.ok(7743,matches!(gcc.as_slice(),[_,b] if b.path==Path::new("src/bar.c")&&b.diag.pos.line==9&&b.diag.severity==Warning));
    let ghc = parse_errors(
        "[3 of 9] Compiling Cmedit.Foo ( src/Cmedit/Foo.hs, dist/Foo.o )\n\nsrc/Cmedit/Foo.hs:12:5-9: error: [GHC-88464]\n    Variable not in scope: frob :: Int -> Int\n    |\nsrc/Cmedit/Foo.hs:(20,1)-(22,8): warning: [GHC-62161] [-Wincomplete-patterns]\n    Pattern match(es) are non-exhaustive\n",
    );
    t.ok(7744,matches!(ghc.as_slice(),[a,_] if a.path==Path::new("src/Cmedit/Foo.hs")&&a.diag.pos==Pos::new(11,4)));
    t.ok(
        7745,
        ghc.first()
            .is_some_and(|a| a.diag.message.contains("Variable not in scope")),
    );
    t.ok(
        7746,
        matches!(ghc.as_slice(),[_,b] if b.diag.pos==Pos::new(19,0)&&b.diag.severity==Warning),
    );
    let rs = parse_errors(
        "error[E0425]: cannot find value `y` in this scope\n  --> src/main.rs:4:13\n   |\nwarning: unused variable: `z`\n  --> src/lib.rs:2:9\n",
    );
    t.ok(7747,matches!(rs.as_slice(),[a,_] if a.path==Path::new("src/main.rs")&&a.diag.pos==Pos::new(3,12)));
    t.ok(
        7748,
        rs.first()
            .is_some_and(|a| a.diag.message.contains("cannot find value")),
    );
    t.ok(
        7749,
        matches!(rs.as_slice(),[_,b] if b.path==Path::new("src/lib.rs")&&b.diag.severity==Warning),
    );
    t.ok(7750,matches!(parse_errors("src/app.ts(12,5): error TS2304: Cannot find name 'foo'.\n").as_slice(),[a] if a.path==Path::new("src/app.ts")&&a.diag.pos==Pos::new(11,4)));
    let py = parse_errors(
        "Traceback (most recent call last):\n  File \"/home/u/x.py\", line 7, in <module>\n    main()\n  File \"lib/util.py\", line 3, in main\n    raise ValueError('bad')\nValueError: bad\n",
    );
    t.ok(7751,matches!(py.as_slice(),[a,b] if a.path==Path::new("/home/u/x.py")&&a.diag.pos.line==6&&b.path==Path::new("lib/util.py")&&b.diag.pos.line==2));
    t.eq(
        7752,
        py.get(1).map(|p| p.diag.message.as_str()),
        Some("ValueError: bad"),
    );
    t.ok(7753,matches!(parse_errors("tests/test_x.py:12: AssertionError\n").as_slice(),[p] if p.path==Path::new("tests/test_x.py")&&p.diag.pos.line==11));
    t.eq(7754,parse_errors("/w/app.js:3:7: 'x' is not defined. [Error/no-undef]\n/w/app.js:9:1: Unexpected console. [Warning/no-console]\n").iter().map(|p|p.diag.severity).collect::<Vec<_>>(),[Error,Warning]);
    t.ok(
        7755,
        parse_errors("Hello: world\n12:30:45: the time\nhttp://x.org:80/a: no\nratio 3:4: fine\n")
            .is_empty(),
    );
    t.eq(
        7756,
        parse_errors(&"a.c:1:1: error: x\n".repeat(2000)).len(),
        500,
    );
}
fn links(t: &mut Checks) {
    let l = "see src/Foo.hs:12:5, and https://example.org/x. (lib/a.py) end";
    let at = |s: &str| opened(editor(""), s.as_bytes());
    let e = at(l);
    let ls: Vec<_> = (0..width::cells(l))
        .filter_map(|x| tab(&e).link((0, x)))
        .collect();
    t.ok(
        7757,
        ls.iter()
            .any(|a| matches!(a,Link::Url(u) if u=="https://example.org/x")),
    );
    t.ok(
        7758,
        ls.iter()
            .any(|a| matches!(a,Link::File(p,q) if p=="src/Foo.hs"&&*q==Pos::new(11,4))),
    );
    t.ok(
        7759,
        ls.iter()
            .any(|a| matches!(a,Link::File(p,q) if p=="lib/a.py"&&*q==Pos::ZERO)),
    );
    t.ok(
        7760,
        !ls.iter()
            .any(|a| matches!(a,Link::File(p,_) if p.contains("example"))),
    );
    let hit = |x| matches!(tab(&e).link((0,x)),Some(Link::File(p,q)) if p=="src/Foo.hs"&&q==Pos::new(11,4));
    t.ok(7761, hit(8) && hit(4) && hit(18) && !hit(3) && !hit(19));
    let ts = at("a.ts(3,4): x");
    t.ok(
        7762,
        matches!(tab(&ts).link((0,1)),Some(Link::File(p,q)) if p=="a.ts"&&q==Pos::new(2,3))
            && matches!(tab(&ts).link((0,11)),Some(Link::File(p,q)) if p=="x"&&q==Pos::ZERO),
    );
    let w = "中文 x.txt";
    t.eq(
        7763,
        (
            width::column(w, 5, 8),
            width::column(w, 2, 8),
            width::display(w, 3, 8),
        ),
        (3, 1, 5),
    );
    t.ok(
        7764,
        matches!(tab(&at(w)).link((0,6)),Some(Link::File(p,q)) if p=="x.txt"&&q==Pos::ZERO),
    );
    t.ok(
        7765,
        ["12:30", "100.5"]
            .iter()
            .all(|s| !matches!(Link::parse(s), Some(Link::File(..)))),
    );
}
fn client(t: &mut Checks) {
    t.eq(
        7766,
        crate::terminal::alternatives(Path::new("a/src/x.hs")).collect::<Vec<_>>(),
        [Path::new("a/src/x.hs"), Path::new("src/x.hs")],
    );
    use Item::{File, Stdin};
    let args = |a: &[&str]| client_args(a.iter().map(|s| s.to_string()));
    t.eq(
        7767,
        args(&["a.txt", "b.txt"]),
        Some((
            false,
            vec![File("a.txt".into(), None), File("b.txt".into(), None)],
        )),
    );
    t.eq(
        7768,
        args(&["--wait", "+12", "a.txt"]),
        Some((true, vec![File("a.txt".into(), Some(12))])),
    );
    t.eq(7769, args(&["-"]), Some((false, vec![Stdin])));
    t.ok(7770, args(&["--readonly", "a"]).is_none());
    t.ok(7771, args(&["--nested", "a"]).is_none());
    t.ok(7772, args(&["--wait"]).is_none() && args(&[]).is_none());
    t.eq(
        7773,
        args(&["--", "-x"]),
        Some((false, vec![File("-x".into(), None)])),
    );
    t.eq(
        7774,
        line_suffix("src/a.hs:12"),
        Some(("src/a.hs", 12, None)),
    );
    t.eq(
        7775,
        line_suffix("src/a.hs:12:3"),
        Some(("src/a.hs", 12, Some(3))),
    );
    t.ok(
        7776,
        line_suffix("src/a.hs").is_none() && line_suffix("a:b").is_none(),
    );
    for (i, (s, ext)) in [
        ("a,b,c\n1,2,3\n\"x,y\",5,6\n", ".csv"),
        ("a\tb\n1\t2\n", ".tsv"),
        ("Hello, world.\nThis is text\n", ".txt"),
        ("a,b\n", ".txt"),
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(7779 + i, doc_title("test", s).ends_with(ext));
    }
    t.eq(7783, doc_title("ps aux", "a,b\n1,2\n"), "ps aux.csv");
    t.eq(
        7784,
        doc_title("git diff a/b", "diff --git a/x b/x\n"),
        "git diff a∕b.diff",
    );
    t.eq(7785, doc_title("", "hello\n"), "output.txt");
    t.eq(7786, doc_title("x.txt", ""), "x.txt");
}
pub(super) fn run(t: &mut Checks) {
    blocks(t);
    errors(t);
    links(t);
    client(t);
    hub(t);
    diagnostics(t);
    sending(t);
    filter(t);
    pointer(t);
    trust(t);
    alternate(t);
    round_trip(t);
}

fn hub(t: &mut Checks) {
    let mut e = sh();
    let layout = e.layout();
    t.eq(7787, tab(&e).blocks.gutter(), 1);
    t.eq(
        7788,
        tab(&e).vt.cols(),
        layout.cols - usize::from(layout.vbar) - 1,
    );
    run_at(&mut e, 1000, "true", "", 0);
    run_at(&mut e, 3000, "make", "x.c:3:5: error: boom\r\n", 2);
    let bs = &tab(&e).blocks.rows;
    t.eq(7789, bs.len(), 3);
    t.ok(
        7790,
        bs.get(1)
            .is_some_and(|b| b.command == "make" && b.exit == Some(2) && b.badge() == '✗'),
    );
    t.ok(
        7791,
        tab(&e)
            .stats
            .history
            .iter()
            .any(|r| r.name == "make" && r.start_ms == 1_000_003_000 && r.ms == 1500),
    );
    t.ok(
        7792,
        bs.get(2)
            .is_some_and(|a| a.command == "true" && a.exit == Some(0)),
    );
    let glyphs = bs.iter().map(|b| b.badge()).collect::<String>();
    t.ok(7793, glyphs.contains('✓') && glyphs.contains('✗'));
    let y = layout.terminal_top + 1;
    let gutter: String = lines(&e)
        .iter()
        .skip(y)
        .filter_map(|l| l.chars().next())
        .collect();
    t.ok(7794, gutter.contains('✓') && gutter.contains('✗'));
    let row = y + bs[1].prompt;
    e.update(Key::Mouse(press(0, row, 1)));
    t.eq(
        7800,
        tab(&e).selected().as_deref(),
        Some("x.c:3:5: error: boom"),
    );
    active(&mut e).selection = None;
    run_at(&mut e, 7000, "seq 60", &"n\r\n".repeat(60), 0);
    let s = screen(&e);
    t.ok(
        7798,
        (y..e.rows - 2).any(|r| {
            let c = &s.cells[(r + 1) * s.cols - 1];
            c.style == crate::render::Style::Error || c.ch == '✗'
        }),
    );
    action(&mut e, Action::PreviousCommand);
    t.ok(7797, tab(&e).offset > 0 && e.status.contains("seq 60"));
    action(&mut e, Action::NextCommand);
    action(&mut e, Action::NextCommand);
    t.eq(7799, tab(&e).offset, 0);
    let mut pipe = sh();
    feed(
        &mut pipe,
        0,
        &format!("{PROMPT}{}", exec("git log --oneline | cmedit -", "n0nce")),
    );
    t.eq(7820, tab(&pipe).pipe_title(), "git log --oneline");
}
fn diagnostics(t: &mut Checks) {
    use crate::lint::{Diagnostic, Tool};
    let mut e = sh();
    load(&mut e, "/w/x.c", "int a;\nint b;\n  oops;\n");
    let id = tab(&e).id;
    let publish = |e: &mut Editor| {
        e.terminal_problems(
            (id, "make".into()),
            parse_errors("/w/x.c:3:3: error: boom\n/w/y.c:1:1: warning: hm\n"),
            false,
            true,
        )
    };
    publish(&mut e);
    let attached = |e: &Editor| {
        e.issues
            .attached
            .iter()
            .filter(|p| p.tool == Tool::Terminal)
            .map(|p| p.pos)
            .collect::<Vec<_>>()
    };
    t.eq(7801, attached(&e), [Pos::new(2, 2)]);
    t.ok(7802, e.status.contains("1 error, 1 warning in 2 files"));
    e.attach_issues(vec![Diagnostic {
        pos: Pos::ZERO,
        severity: Warning,
        code: "E1".into(),
        message: "lint".into(),
        tool: Tool::Ruff,
        span: (0, 0),
    }]);
    t.ok(
        7803,
        e.issues.attached.len() == 2 && attached(&e).len() == 1,
    );
    publish(&mut e);
    if let [Effect::Problem(path, pos)] = e.next_problem(false).as_slice()
        && Some(path) == e.doc().path.as_ref()
    {
        e.go_problem(*pos);
    }
    t.eq(7804, e.doc().cursor, Pos::new(2, 2));
    t.ok(7805,matches!(e.next_problem(false).as_slice(),[Effect::Problem(p,q)] if p==Path::new("/w/y.c")&&*q==Pos::ZERO));
    t.ok(
        7808,
        e.menu_items(2)
            .iter()
            .any(|m| m.action == crate::menu::Action::Key(Key::Function(8, NONE))),
    );
    load(&mut e, "/w/z.c", "x\n");
    e.sync_issues();
    t.ok(7806, attached(&e).is_empty());
    load(&mut e, "/w/x.c", "int a;\nint b;\n  oops;\n");
    e.sync_issues();
    run_at(&mut e, 9000, "make", "all good\r\n", 0);
    let b = tab(&e).blocks.completed().unwrap();
    e.terminal_problems((id, b.command.clone()), vec![], false, b.exit != Some(0));
    t.ok(
        7807,
        e.issues.terminal.is_empty() && attached(&e).is_empty(),
    );
}
fn sending(t: &mut Checks) {
    let mut e = sh();
    load(&mut e, "/w/a.py", "print(1)\nprint(2)\n");
    e.terminal.focused = false;
    t.eq(
        7821,
        writes(action(&mut e, Action::Send)),
        [b"print(1)\r".to_vec()],
    );
    t.ok(7822, e.doc().cursor == Pos::start(1) && !e.terminal.focused);
    e.doc_mut().select(Pos::ZERO, Pos::new(1, 8));
    t.eq(
        7823,
        writes(action(&mut e, Action::Send)),
        [b"print(1)\rprint(2)\r".to_vec()],
    );
    let saved = |e: &mut Editor| {
        e.saved(
            "/w/a.py".into(),
            crate::document::Stamp {
                modified: std::time::UNIX_EPOCH,
                len: 18,
            },
        )
    };
    let on = || {
        let mut e = sh();
        load(&mut e, "/w/a.py", "print(1)\nprint(2)\n");
        run_at(&mut e, 1000, "make test", "ok\r\n", 0);
        action(&mut e, Action::Rerun);
        e
    };
    let mut e = on();
    t.eq(
        7833,
        e.terminal.rerun.as_ref(),
        Some(&(tab(&e).id, "make test".to_owned())),
    );
    t.ok(7834,matches!(saved(&mut e).as_slice(),[Effect::Terminal(Request::Rerun(id,b))] if *id==tab(&e).id&&b==b"make test\r"));
    let mut e = on();
    feed(
        &mut e,
        9000,
        &format!("{PROMPT}{}", exec("sleep 9", "n0nce")),
    );
    t.ok(
        7836,
        !saved(&mut e)
            .iter()
            .any(|f| matches!(f, Effect::Terminal(Request::Rerun(..) | Request::Write(..)))),
    );
}
pub(crate) fn ask(e: &mut Editor, cmd: &str) -> crate::editor::Filter {
    e.action(crate::menu::Action::Filter);
    e.update(Key::Paste(cmd.into()));
    let Some(Effect::Filter(task)) = e.update(Key::Enter).pop() else {
        panic!("missing filter request")
    };
    task
}
fn filter(t: &mut Checks) {
    let base = || {
        let mut e = editor("c\nb\na");
        e.doc_mut().path = Some("/w/l.txt".into());
        e.doc_mut().format.final_newline = true;
        let f = ask(&mut e, "sort");
        (e, f)
    };
    let (mut e, f) = base();
    t.ok(
        7824,
        f.command == "sort" && f.buffer.range(f.start, f.end) == "c\nb\na" && f.newline,
    );
    e.filter_done(f, Ok("a\nb\nc\n".into()));
    t.eq(7825, e.doc().buffer.text(), "a\nb\nc");
    e.update(Key::Ctrl('z'));
    t.eq(7826, e.doc().buffer.text(), "c\nb\na");
    let (mut e, f) = base();
    e.update(Key::Char('x'));
    let s = e.doc().buffer.text().to_string();
    e.filter_done(f, Ok("zzz".into()));
    t.eq(7827, e.doc().buffer.text(), s);
    let (mut e, f) = base();
    e.filter_done(f, Err("boom".into()));
    t.eq(7828, e.status, "boom");
    let (mut e, f) = base();
    let original = e.doc().buffer.clone();
    e.doc_mut().revision += 1;
    e.filter_done(f, Ok("q".into()));
    t.ok(7829, e.doc().buffer == original);
}
fn pointer(t: &mut Checks) {
    let mut e = sh();
    feed(
        &mut e,
        1000,
        "see x.c:3:5 now\r\n\x1b]8;;https://example.org/a\x07click\x1b]8;;\x07\r\n",
    );
    let y = e.layout().terminal_top + 1;
    let g = tab(&e).blocks.gutter();
    let hover = |r, c| {
        let mut m = press(c + g, y + r, 0);
        m.pressed = false;
        m.drag = true;
        m.button = Button::None;
        Key::Mouse(m)
    };
    let effects = e.update(hover(0, 6));
    let [Effect::Terminal(Request::Hover(request))] = effects.as_slice() else {
        panic!("expected a terminal file probe")
    };
    t.ok(
        7837,
        request.file == Path::new("/w/x.c")
            && request.label == "x.c:3:5"
            && matches!(tab(&e).link((0,6)),Some(Link::File(p,q)) if p=="x.c"&&q==Pos::new(2,4)),
    );
    // Supply the same found/missing worker callbacks as TermCoupleSpec.
    e.terminal_link_resolved(request, true);
    t.ok(7838, e.status.contains("x.c:3:5"));
    let s = screen(&e);
    t.ok(7839,matches!(s.cells[y*e.cols+5+g].style,crate::render::Style::Terminal(p) if p.flags&crate::vt::UNDERLINE!=0));
    e.terminal_link_resolved(request, false);
    t.ok(7840, !e.status.contains("x.c:3:5"));
    e.update(hover(1, 2));
    t.ok(7841, e.status.contains("https://example.org/a"));
    let s = screen(&e);
    t.ok(
        7842,
        (0..s.rows).all(|y| (0..s.cols).all(|x| s.target(y, x).is_none())),
    );
    let mut m = press(6 + g, y, 1);
    m.mods = CTRL;
    t.ok(7843,matches!(e.update(Key::Mouse(m)).as_slice(),[Effect::Problem(p,q)] if p==Path::new("/w/x.c")&&*q==Pos::new(2,4)));
}

fn trust(t: &mut Checks) {
    t.eq(
        7855,
        crate::terminal::typeable("a\x1b[31mb\x7fc\u{9b}2Jd\x07e", ""),
        "a[31mbc2Jde",
    );
    t.eq(
        7856,
        crate::terminal::typeable("a\tb\nc\r", "\n\t"),
        "a\tb\nc",
    );
    let made = |cmd: &str, s: &str| {
        let mut e = sh();
        load(&mut e, "/w/a.py", "x");
        e.terminal.focused = false;
        run_at(&mut e, 1000, cmd, s, 0);
        e
    };
    let stamp = crate::document::Stamp {
        modified: std::time::UNIX_EPOCH,
        len: 2,
    };
    let saved = |e: &mut Editor| {
        e.saved("/w/a.py".into(), stamp)
            .into_iter()
            .filter_map(|x| match x {
                Effect::Terminal(Request::Rerun(_, s) | Request::Write(_, s)) => Some(s),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let mut valid = made("make test", "ok\r\n");
    t.ok(
        7846,
        tab(&valid).blocks.completed().is_some_and(|b| b.trusted),
    );
    let suffix = format!("\x1b]133;D;0\x07{PROMPT}");
    // These bytes are consumed solely by the in-memory emulator.
    let mut forged = made(
        "cat notes.txt",
        &format!("{suffix}{}", exec("rm -rf ~", "guess")),
    );
    let b = tab(&forged).blocks.completed();
    t.ok(
        7847,
        b.is_some_and(|b| b.command == "rm -rf ~" && !b.trusted),
    );
    t.ok(7848, b.is_some_and(|b| b.label().contains("(unverified)")));
    action(&mut forged, Action::Rerun);
    t.ok(
        7849,
        forged.terminal.rerun.is_none() && forged.status.contains("not reported"),
    );
    t.ok(7850, saved(&mut forged).is_empty());
    let missing = made(
        "x",
        &format!("{suffix}\r\n\x1b]633;E;rm -rf ~\x07\x1b]133;C\x07"),
    );
    t.ok(
        7851,
        tab(&missing).blocks.completed().is_some_and(|b| !b.trusted),
    );
    action(&mut valid, Action::Rerun);
    feed(&mut valid, 2600, "rm");
    t.ok(
        7852,
        saved(&mut valid).is_empty() && valid.status == "Rerun skipped: the prompt has input",
    );
    let mut behind = made("make test", "ok\r\n");
    action(&mut behind, Action::Rerun);
    feed(&mut behind, 2600, "rm\x08\x08");
    t.ok(7853, saved(&mut behind).is_empty());
    let mut long = made(&format!("make {}end", "target-".repeat(40)), "");
    action(&mut long, Action::Rerun);
    t.ok(
        7854,
        long.terminal.rerun.is_some() && long.status.contains("…” runs again"),
    );
    let mut ctl = made("echo \\x1b[2Jhi", "");
    action(&mut ctl, Action::Rerun);
    t.ok(7857, saved(&mut ctl).iter().all(|s| !s.contains(&27)));
}
fn alternate(t: &mut Checks) {
    let mut e = sh();
    run_at(&mut e, 1000, "make test", "ok\r\n", 0);
    let alt = "\x1b[?1049h\x1b[Hsee a.py:1:1 here";
    let drawn = |e: &Editor| {
        lines(e)
            .iter()
            .skip(e.layout().terminal_top + 1)
            .take(tab(e).vt.rows())
            .any(|s| s.starts_with(['✓', '✗']))
    };
    let bar = |e: &Editor| {
        let s = screen(e);
        (e.layout().terminal_top + 1..e.rows - 2).any(|r| {
            let c = &s.cells[(r + 1) * s.cols - 1];
            c.style == crate::render::Style::Error || c.ch == '✗'
        })
    };
    let before = drawn(&e);
    feed(&mut e, 3000, alt);
    t.ok(7887, !drawn(&e));
    let y = e.layout().terminal_top + 1;
    t.ok(
        7888,
        (0..tab(&e).vt.rows().min(11)).all(|r| {
            active(&mut e).selection = None;
            e.status.clear();
            e.update(Key::Mouse(press(0, y + r, 1)));
            tab(&e).selected().as_deref() != Some("ok") && !e.status.contains("make test")
        }),
    );
    t.ok(
        7890,
        matches!(tab(&e).link((0,6)),Some(Link::File(p,q)) if p=="a.py"&&q==Pos::ZERO),
    );
    let mut e = sh();
    run_at(&mut e, 1000, "make test", "ok\r\n", 0);
    run_at(&mut e, 3000, "make", "", 2);
    run_at(&mut e, 7000, "seq 60", &"n\r\n".repeat(60), 0);
    t.ok(7886, before && bar(&e));
    feed(&mut e, 9000, alt);
    t.ok(7889, !bar(&e));
    feed(&mut e, 10000, "\x1b[?1049l");
    t.ok(7891, bar(&e));
    let text = "e\u{301} x.txt";
    t.eq(
        7892,
        (width::display(text, 2, 8), width::display(text, 3, 8)),
        (1, 2),
    );
    t.eq(7893, width::column(text, 2, 8), 3);
    let z = opened(editor(""), text.as_bytes());
    t.ok(
        7894,
        matches!(tab(&z).link((0,4)),Some(Link::File(p,q)) if p=="x.txt"&&q==Pos::ZERO),
    );
    let file = |s: &str| {
        let z = opened(
            editor(""),
            format!("\x1b]8;;file://{s}\x07here\x1b]8;;\x07").as_bytes(),
        );
        tab(&z).link((0, 0)).map(|l| l.label())
    };
    t.eq(
        7895,
        file("/tmp/caf%C3%A9.txt").as_deref(),
        Some("/tmp/café.txt"),
    );
    t.eq(7896, file("/tmp/a%FFb").as_deref(), Some("/tmp/a�b"));
    t.ok(7897, file("/tmp/a%1B%5D52").is_none());
}
fn round_trip(t: &mut Checks) {
    use crate::buffer::Buffer;
    let base = || {
        let mut e = editor("b,1\na,2\nc,3");
        e.doc_mut().path = Some("/w/t.csv".into());
        e.doc_mut().select(Pos::ZERO, Pos::new(0, 3));
        let task = ask(&mut e, "tr a-z A-Z");
        (e, task)
    };
    let (mut e, task) = base();
    t.eq(7903, task.buffer.range(task.start, task.end), "b,1");
    let rev = e.doc().text_revision();
    let general = e.doc().revision;
    e.update(Key::Alt('t'));
    let shown = e.doc().table.is_some();
    super::editor::keys(
        &mut e,
        [
            Key::Char('Z'),
            Key::Char('Z'),
            Key::Char('Z'),
            Key::Char('Z'),
            Key::Enter,
            Key::Alt('t'),
        ],
    );
    let text = e.doc().buffer.text().to_string();
    t.eq(
        7904,
        (
            shown,
            e.doc().table.is_none(),
            text.as_str(),
            e.doc().text_revision() == rev && e.doc().revision > general,
        ),
        (true, true, "b,ZZZZ\na,2\nc,3", true),
    );
    e.filter_done(task, Ok("B,1".into()));
    t.ok(
        7905,
        e.doc().buffer.text() == text && e.status.contains("changed while the command ran"),
    );
    let (mut e, task) = base();
    super::editor::keys(&mut e, [Key::Alt('t'), Key::Alt('t')]);
    e.filter_done(task, Ok("B,1".into()));
    t.eq(7906, e.doc().buffer.text(), "B,1\na,2\nc,3");
    let (mut e, task) = base();
    e.update(Key::Alt('t'));
    let text = e.doc().buffer.clone();
    e.filter_done(task, Ok("B,1".into()));
    t.ok(7907, e.doc().table.is_some() && e.doc().buffer == text);
    let (mut e, task) = base();
    e.doc_mut().id += 1;
    e.filter_done(task, Ok("B,1".into()));
    t.eq(7908, e.doc().buffer.text(), "b,1\na,2\nc,3");
    // Rust holds a persistent Buffer and compares it directly.
    t.ok(
        7909,
        Buffer::new("b,1") == Buffer::new(&"b,1ZZZ"[..3])
            && Buffer::new("b,1") != Buffer::new("B,1")
            && Buffer::new("ab") != Buffer::new("ba")
            && Buffer::new("") != Buffer::new("\0"),
    );
    let mut e = editor("b,1\na,2");
    e.doc_mut().path = Some("/w/t.csv".into());
    let f = ask(&mut e, "sort");
    e.update(Key::Alt('t'));
    e.filter_done(f, Ok("a,2\nb,1\n".into()));
    t.ok(
        7898,
        e.doc().table.is_some()
            && e.doc().buffer.text() == "b,1\na,2"
            && e.status.contains("not showing"),
    );
    let noise = "compiling a module, nothing to see here\n".repeat(4000);
    let source = format!(
        "{noise}src/a.c:3:5: error: something is wrong here\n{noise}error[E0425]: cannot find value `x`\n  --> src/main.rs:3:5\nTraceback (most recent call last):\n  File \"x.py\", line 3\nValueError: bad\n"
    );
    let errors = parse_errors(&source);
    t.eq(7919, errors.len(), 3);
    let mem = source.as_bytes().as_ptr_range();
    t.ok(
        7920,
        !errors.is_empty()
            && errors.iter().all(|p| {
                !mem.contains(&p.diag.message.as_ptr()) && p.diag.message.capacity() <= 2048
            }),
    );
}
