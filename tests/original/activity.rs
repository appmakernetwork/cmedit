//! TermActivitySpec — run the editor with the original process observations,
//! authenticated shell boundaries and monotonically advancing report clock.
use crate::{
    buffer::Pos,
    editor::{Editor, Effect, test_hints},
    input::{Button, Key, Nav},
    menu,
    original::{
        Checks, Scratch,
        editor::{keys, screen},
        panel::{NONE, SHIFT, action, active, opened, press, send, tab},
    },
    terminal::{
        Action, Clock, Request, Signal,
        original_stats::{activity_clock, activity_sample},
    },
    width,
};
fn base() -> Editor {
    Editor::new(40, 120, Default::default())
}
pub(crate) fn shell() -> Editor {
    let mut e = opened(base(), b"");
    let t = active(&mut e);
    t.cwd = "/work".into();
    t.shell = "bash".into();
    e
}
pub(crate) fn at(e: &mut Editor, ms: u64, job: Option<(&str, u64)>) {
    activity_sample(&mut active(e).stats, ms, job)
}
pub(crate) fn running() -> Editor {
    let mut e = shell();
    at(&mut e, 9000, None);
    for (ms, n) in [(10000, 100), (10500, 200), (11000, 300), (12000, 300)] {
        at(&mut e, ms, Some(("make -j8", n)))
    }
    e
}
pub(crate) fn finished() -> Editor {
    let mut e = running();
    at(&mut e, 20000, Some(("make -j8", 300)));
    at(&mut e, 22500, None);
    e
}
pub(crate) fn mark(e: &mut Editor, ms: u64, s: &str) {
    active(e).blocks.authenticate("exact".into());
    active(e).feed_at(
        s.as_bytes(),
        Clock {
            ms,
            unix: 1_000_000 + ms / 1000,
        },
    );
}
pub(crate) fn report(mut e: Editor, sec: u64) -> Editor {
    action(&mut e, Action::Activity);
    e.refresh_activity(1_000_000 + sec, 0, true);
    e
}
fn refresh(e: &mut Editor, sec: u64) {
    e.refresh_activity(1_000_000 + sec, 0, false)
}
fn samples(t: &mut Checks) {
    t.ok(6623, base().terminal.tabs.is_empty());
    let mut e = shell();
    at(&mut e, 9000, None);
    t.ok(6624, tab(&e).stats.job.is_none());
    let run = running();
    let st = &tab(&run).stats;
    t.ok(
        6625,
        st.job.is_some() && !st.marks && st.sample.shell == 101 && st.current().is_some(),
    );
    t.eq(
        6626,
        st.job.as_ref().map(|r| r.name.as_str()),
        Some("make -j8"),
    );
    t.eq(6627, activity_clock(st), 12000);
    let mut f = finished();
    let st = &tab(&f).stats;
    t.ok(6628, st.job.is_none() && st.history.len() == 1);
    t.eq(6629, st.history[0].peak, 300 * 1024 * 1024);
    t.eq(6630, &*st.history[0].cwd, "/work");
    let mut e = shell();
    mark(
        &mut e,
        30000,
        "\r\n\r\n\r\n\r\n\r\n\r\n\r\n\x1b]633;E;echo hi;exact\x07\x1b]133;C\x07",
    );
    t.eq(
        6631,
        tab(&e)
            .stats
            .job
            .as_ref()
            .map(|r| (r.name.as_str(), r.line, r.trusted)),
        Some(("echo hi", Some(7), true)),
    );
    t.ok(6632, tab(&e).stats.marks);
    at(&mut e, 31000, Some(("echo hi", 1)));
    mark(&mut e, 31000, "\r\n\r\n\x1b]133;D;3\x07");
    t.eq(
        6633,
        tab(&e)
            .runs()
            .map(|r| (r.exit, r.samples))
            .collect::<Vec<_>>(),
        [(Some(3), 1)],
    );
    let mut e = shell();
    t.ok(
        6634,
        active(&mut e).feed(b"hello\r\n").is_empty() && !tab(&e).stats.marks,
    );
    let mut e = running();
    active(&mut e).stats.end(Some(9));
    t.ok(
        6635,
        tab(&e).stats.job.is_none() && tab(&e).stats.history[0].exit == Some(9),
    );
    active(&mut f).exit = Some(0);
    f.update(Key::Enter);
    t.eq(6636, tab(&f).stats.finished, 1);
    let mut f = finished();
    action(&mut f, Action::Close);
    t.ok(
        6637,
        f.terminal.closed.len() == 1
            && f.terminal
                .report(1_000_030, 0)
                .text
                .contains("Terminal 1 (closed)"),
    );
    let mut e = shell();
    action(&mut e, Action::Close);
    t.ok(6638, e.terminal.closed.is_empty());
    for _ in 0..12 {
        action(&mut e, Action::New);
        at(&mut e, 1000, None);
        at(&mut e, 2000, Some(("ls", 1)));
        at(&mut e, 3000, None);
        action(&mut e, Action::Close);
    }
    t.eq(6639, e.terminal.closed.len(), 8);
}
fn header(t: &mut Checks) {
    let info = |e: &Editor| screen(e).line_text(e.layout().terminal_top);
    let spark = |s: &str| s.chars().any(|c| ('▁'..='█').contains(&c));
    t.ok(6640, info(&shell()).contains("/work"));
    let mut run = running();
    let wide = info(&run);
    t.ok(6641, wide.contains("● make -j8"));
    t.ok(
        6642,
        ["2.0 s", "%", "300 MiB"].iter().all(|s| wide.contains(s)),
    );
    t.ok(6643, spark(&wide));
    t.ok(6644, info(&finished()).contains("/work"));
    let label = |w| tab(&run).stats.job.as_ref().unwrap().live_info(w);
    t.ok(6645, (1..=100).all(|w| width::cells(&label(w)) <= w));
    t.ok(
        6646,
        spark(&label(60)) && label(60).contains('%') && label(60).contains("MiB"),
    );
    t.ok(
        6647,
        !spark(&label(34)) && label(34).contains('%') && label(34).contains("MiB"),
    );
    t.ok(
        6648,
        !label(28).contains('%') && label(28).contains("MiB") && label(28).contains("make"),
    );
    t.ok(
        6649,
        !label(16).contains("MiB") && label(16).contains("2.0 s") && label(16).contains("make"),
    );
    t.eq(6650, label(8), "● 2.0 s");
    let mut long = shell();
    at(&mut long, 9000, None);
    at(&mut long, 10000, Some((&"word ".repeat(30), 1)));
    let l = tab(&long).stats.job.as_ref().unwrap().live_info(50);
    t.ok(6651, l.contains('…') && width::cells(&l) <= 50);
    t.ok(6652, tab(&shell()).stats.job.is_none());
    t.ok(
        6653,
        [20, 30, 40, 50, 60, 80, 100, 120, 200]
            .into_iter()
            .all(|n| {
                run.resize(40, n);
                let mut spans: Vec<_> = run
                    .terminal
                    .header(n, run.config.terminal_key)
                    .into_iter()
                    .map(|(x, s, _)| (x, x + width::cells(&s)))
                    .collect();
                spans.sort();
                spans.iter().all(|s| s.1 <= n) && spans.windows(2).all(|w| w[0].1 <= w[1].0)
            }),
    );
    let mut e = shell();
    let x = e
        .terminal
        .header(e.cols, e.config.terminal_key)
        .into_iter()
        .find(|(_, _, a)| *a == Action::Activity)
        .map(|(x, _, _)| x + 1);
    t.ok(6654, x.is_some());
    let fx = e.update(Key::Mouse(press(
        x.unwrap_or_default(),
        e.layout().terminal_top,
        1,
    )));
    t.ok(
        6655,
        e.doc().is_activity()
            && !e.terminal.focused
            && fx
                .iter()
                .any(|f| matches!(f, Effect::Terminal(Request::Report))),
    );
}
fn settings(t: &mut Checks) {
    let mut c = crate::config::Config::default();
    t.ok(
        6667,
        !c.apply("terminal-notify-after = -1\n").is_empty() && c.terminal_notify_after == 10,
    );
    c.terminal_notify_after = 30;
    t.ok(
        6668,
        crate::settings::rewrite("", &c).contains("terminal-notify-after = 30"),
    );
}
pub(crate) fn right(e: &mut Editor) {
    let mut m = press(30, e.layout().terminal_top, 1);
    m.button = Button::Right;
    e.update(Key::Mouse(m));
}
fn signal(fx: &[Effect], s: Signal) -> bool {
    matches!(fx,[Effect::Terminal(Request::Signal(1,a)|Request::SignalRun(1,_,a))] if *a==s)
}
fn menus(t: &mut Checks) {
    use Signal::*;
    let labels = |e: &Editor| {
        e.menu
            .as_ref()
            .map(|m| {
                m.items
                    .iter()
                    .filter(|i| i.selectable())
                    .map(|i| i.label.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let mut run = running();
    right(&mut run);
    let commands = labels(&run);
    t.eq(
        6669,
        &commands[..],
        &[
            "Interrupt (SIGINT)",
            "Terminate (SIGTERM)",
            "Kill (SIGKILL)",
            "Pause (SIGSTOP)",
            "Terminal Activity",
            "New Terminal",
            "Close Terminal",
        ][..],
    );
    let mut shortcut = running();
    shortcut.update(Key::Function(10, SHIFT));
    t.eq(6670, labels(&shortcut), commands);
    let mut prompt = shell();
    right(&mut prompt);
    t.eq(
        6671,
        labels(&prompt),
        [
            "Interrupt (SIGINT)",
            "Terminal Activity",
            "New Terminal",
            "Close Terminal",
        ],
    );
    t.ok(
        6672,
        signal(&run.update(Key::Enter), Interrupt) && run.menu.is_none() && run.terminal.focused,
    );
    let destructive = [Terminate, Kill, Pause];
    t.ok(
        6674,
        destructive
            .iter()
            .all(|s| signal(&action(&mut running(), Action::Signal(*s)), *s)),
    );
    t.ok(
        6675,
        destructive.iter().all(|s| {
            let mut e = shell();
            action(&mut e, Action::Signal(*s)).is_empty() && e.status == "Nothing is running"
        }),
    );
    t.ok(
        6676,
        signal(&action(&mut shell(), Action::Signal(Interrupt)), Interrupt),
    );
    let mut e = running();
    t.ok(
        6677,
        action(&mut e, Action::Signal(Resume)).is_empty() && e.status == "Nothing is paused",
    );
    let mut paused = shell();
    active(&mut paused).paused = true;
    right(&mut paused);
    t.ok(
        6678,
        labels(&paused)
            == [
                "Interrupt (SIGINT)",
                "Resume (SIGCONT)",
                "Terminal Activity",
                "New Terminal",
                "Close Terminal",
            ]
            && signal(&action(&mut paused, Action::Signal(Resume)), Resume),
    );
    let mut dead = shell();
    active(&mut dead).exit = Some(0);
    right(&mut dead);
    t.ok(
        6679,
        labels(&dead) == ["Terminal Activity", "New Terminal", "Close Terminal"]
            && !tab(&dead).paused,
    );
    let e = base();
    t.eq(
        6680,
        // TermActivitySpec inspects all menu definitions, even the
        // Terminal menu hidden until a tab has been opened.
        (0..menu::TITLES.len())
            .flat_map(|n| e.menu_items(n))
            .filter(|m| m.action == menu::Action::Terminal(Action::Activity))
            .count(),
        2,
    );
    let has = |e: &Editor, s| {
        e.menu_items(6)
            .iter()
            .any(|m| m.action == menu::Action::Terminal(Action::Signal(s)))
    };
    t.ok(
        6681,
        has(&shell(), Interrupt)
            && [Terminate, Kill, Pause, Resume]
                .iter()
                .all(|s| !has(&shell(), *s)),
    );
    t.ok(
        6682,
        [Interrupt, Terminate, Kill, Pause]
            .iter()
            .all(|s| has(&run, *s))
            && !has(&run, Resume)
            && !has(&e, Pause),
    );
    t.ok(6683, has(&paused, Resume) && !has(&paused, Pause));
    let mut e = base();
    e.update(Key::Function(9, NONE));
    t.ok(6684, e.doc().is_activity());
    let mut e = shell();
    t.ok(
        6685,
        !send(&mut e, Key::Function(9, NONE)).is_empty() && !e.doc().is_activity(),
    );
    e.update(Key::Function(9, SHIFT));
    t.ok(6686, e.doc().is_activity() && !e.terminal.focused);
    for (id, ms, want) in [(6687, 12400, Some(130)), (6688, 40000, None)] {
        let mut e = running();
        active(&mut e).stats.job.as_mut().unwrap().signal(Interrupt);
        if ms > 30000 {
            at(&mut e, 39000, Some(("make -j8", 1)));
        }
        at(&mut e, ms, None);
        t.eq(id, tab(&e).stats.history[0].exit, want);
    }
}
pub(crate) fn run(t: &mut Checks) {
    samples(t);
    header(t);
    settings(t);
    menus(t);
    document(t);
    regenerate(t);
    report_keys(t);
    csv(t);
}

pub(crate) fn rep() -> Editor {
    report(finished(), 30)
}
fn unmodified(e: &Editor) -> bool {
    !e.doc().modified() && e.doc().history_depths() == (0, 0) && e.doc().readonly
}
fn document(t: &mut Checks) {
    use crate::{input::Mods, menu::Action as A};
    let mut e = finished();
    let original = e.doc().id;
    let fx = action(&mut e, Action::Activity);
    t.ok(
        6689,
        e.doc().is_activity()
            && e.doc().name() == "Terminal Activity.md"
            && !e.doc().modified()
            && e.doc().readonly
            && !e.terminal.focused,
    );
    t.ok(
        6690,
        matches!(fx.as_slice(), [Effect::Terminal(Request::Report)]),
    );
    t.ok(
        6691,
        e.docs.len() == 1 || e.docs.iter().any(|d| d.id == original),
    );
    refresh(&mut e, 30);
    t.ok(
        6692,
        [
            "# Terminal Activity",
            "## Terminal 1",
            "### Recent commands",
            "`make -j8`",
            "300 MiB",
        ]
        .iter()
        .all(|s| e.doc().buffer.text().contains(s)),
    );
    t.ok(6693, unmodified(&e));
    t.ok(6694, e.status.starts_with("Terminal Activity — live"));
    t.eq(
        6695,
        test_hints(&e)
            .into_iter()
            .take(6)
            .map(|(_, _, k)| k)
            .collect::<Vec<_>>(),
        [
            Key::Enter,
            Key::Char('r'),
            Key::Char('c'),
            Key::Char('k'),
            Key::Char('K'),
            Key::Char('e'),
        ]
        .map(Some),
    );
    let id = e.doc().id;
    e.update(Key::Ctrl('n'));
    action(&mut e, Action::Activity);
    t.ok(
        6696,
        e.doc().id == id && e.docs.iter().filter(|d| d.is_activity()).count() == 1,
    );
    let alt = Mods { alt: true, ..NONE };
    let immutable = |a| {
        let mut d = rep();
        let buf = d.doc().buffer.clone();
        d.doc_mut().cursor = Pos::new(4, 2);
        d.clipboard = "x".into();
        d.action(a);
        d.doc().is_activity() && unmodified(&d) && d.doc().buffer == buf
    };
    t.ok(
        6697,
        [
            Key::Ctrl('x'),
            Key::Ctrl('v'),
            Key::Nav(Nav::Delete, NONE),
            Key::Ctrl('d'),
            Key::Nav(Nav::Up, alt),
            Key::Nav(Nav::Down, alt),
            Key::CtrlShift('k'),
            Key::Alt('j'),
            Key::Ctrl('/'),
            Key::Ctrl('z'),
            Key::Ctrl('y'),
            Key::Alt('t'),
        ]
        .into_iter()
        .map(A::Key)
        .chain([A::Eol, A::Bom])
        .all(immutable),
    );
    let mut e = rep();
    let original = e.doc().buffer.clone();
    t.ok(
        6698,
        e.action(A::Revert).is_empty() && e.dialog.is_none() && e.doc().buffer == original,
    );
    e.doc_mut().buffer = crate::buffer::Buffer::new("dirty");
    t.ok(6699, !e.doc().journalable());
    let mut e = rep();
    let (files, snapshots) = crate::app::original_session::activity_files(&e);
    t.eq(6700, snapshots, 0);
    t.eq(6701, files, 0);
    e.config.lint = true;
    t.ok(6702, !crate::app::original_lint::requested(&e));
    let nav = |e: &Editor| (e.navigation.can_back(), e.navigation.can_forward());
    let old = nav(&e);
    let stamp = |e: &Editor| {
        e.docs
            .iter()
            .filter(|d| d.journalable())
            .map(|d| (d.id, d.revision))
            .collect::<Vec<_>>()
    };
    let before = stamp(&e);
    refresh(&mut e, 31);
    t.eq(6703, stamp(&e), before);
    t.eq(6706, nav(&e), old);
    let recents = e.recents.clone();
    e.update(Key::Ctrl('w'));
    t.ok(6704, !e.doc().is_activity() && e.recents == recents);
    t.ok(6705, e.dialog.is_none());
    let mut e = rep();
    t.ok(
        6707,
        e.update(Key::Ctrl('s')).is_empty() && e.status.contains("read-only"),
    );
    let mut e = rep();
    e.update(Key::CtrlShift('s'));
    t.eq(
        6708,
        e.dialog.as_ref().map(|d| d.value(0)),
        Some("terminal-activity.md"),
    );
    let tmp = Scratch::new();
    let path = tmp.0.join("out.md");
    e.dialog.as_mut().unwrap().fields[0].text = path.display().to_string();
    let fx = e.update(Key::Enter);
    t.ok(
        6709,
        if let [Effect::Save(p, stamp)] = fx.as_slice()
            && p == &path
            && let Ok(time) = crate::file::save(e.doc(), p, *stamp)
        {
            e.saved(p.clone(), time);
            e.doc().is_activity()
                && std::fs::read_to_string(p).is_ok_and(|s| s.contains("### Recent commands"))
        } else {
            false
        },
    );
    let mut e = rep();
    keys(
        &mut e,
        [Key::Nav(Nav::Down, NONE), Key::Nav(Nav::Down, NONE)],
    );
    t.eq(6710, e.doc().cursor.line, 2);
    e.update(Key::Ctrl('f'));
    t.ok(6711, e.dialog.is_some());
    let mut e = rep();
    e.update(Key::Nav(Nav::Down, SHIFT));
    t.ok(6712, e.doc().anchor.is_some());
    let mut e = rep();
    keys(&mut e, [Key::Char('x'), Key::Char('q')]);
    t.eq(6713, &e.doc().buffer, &original);
    let id = e.doc().id;
    e.update(Key::Ctrl('n'));
    refresh(&mut e, 40);
    t.ok(
        6714,
        e.doc().path.is_none()
            && !e.doc().is_activity()
            && e.docs.iter().any(|d| d.id == id && d.buffer == original),
    );
    t.ok(
        6779,
        !e.doc().is_activity() && e.docs.iter().any(|d| d.is_activity()),
    );
    t.ok(
        6716,
        report(base(), 1)
            .doc()
            .buffer
            .text()
            .starts_with("# Terminal Activity"),
    );
    let mut e = finished();
    action(&mut e, Action::Close);
    let e = report(e, 30);
    t.ok(
        6717,
        e.doc().buffer.text().contains("Terminal 1 (closed)") && row(&e, 1).is_some(),
    );
}
fn locate(e: &Editor, p: impl Fn(&str) -> bool) -> Option<usize> {
    (0..e.doc().buffer.lines()).find(|&i| p(&e.doc().buffer.line(i)))
}
fn is_row(s: &str, n: usize) -> bool {
    s.chars()
        .take(12)
        .collect::<String>()
        .contains(&format!("#{n} "))
}
fn row(e: &Editor, n: usize) -> Option<usize> {
    locate(e, |s| is_row(s, n))
}
fn cursor(e: &Editor) -> String {
    e.doc().buffer.line(e.doc().cursor.line).to_string()
}
fn on(mut e: Editor) -> Editor {
    e.doc_mut().cursor = Pos::start(row(&e, 1).unwrap());
    e
}
fn regenerate(t: &mut Checks) {
    let start = |e: &mut Editor| {
        at(e, 31000, Some(("pytest -x", 50)));
        at(e, 33000, Some(("pytest -x", 80)));
        refresh(e, 33);
    };
    let mut e = on(rep());
    let one = e.doc().cursor.line;
    t.ok(6718, one > 0);
    start(&mut e);
    t.ok(6719, e.doc().buffer.text().contains("pytest -x"));
    let moved = e.doc().cursor.line != one && is_row(&cursor(&e), 1);
    let mut clean = unmodified(&e);
    at(&mut e, 35000, None);
    refresh(&mut e, 36);
    clean &= unmodified(&e);
    t.ok(6720, moved && is_row(&cursor(&e), 1));
    t.ok(6721, row(&e, 2).is_some_and(|r| r < e.doc().cursor.line));
    let mut e = on(rep());
    action(&mut e, Action::Hide);
    e.resize(14, 120);
    e.doc_mut().cursor = Pos::start(one);
    e.doc_mut().top.line = one - 3;
    start(&mut e);
    clean &= unmodified(&e);
    t.eq(
        6722,
        e.doc().cursor.line.saturating_sub(e.doc().top.line),
        3,
    );
    let mut e = rep();
    e.doc_mut().cursor = Pos::new(2, 5);
    e.doc_mut().top.line = 1;
    let text = e.doc().buffer.clone();
    refresh(&mut e, 31);
    t.eq(
        6723,
        (e.doc().cursor, e.doc().top.line),
        (Pos::new(2, 5), 1),
    );
    // The Haskell predicate ends in || True. Check the intended change.
    t.ok(6724, e.doc().buffer != text);
    let mut e = report(running(), 12);
    let mem = locate(&e, |s| s.trim_start().starts_with("memory")).unwrap_or(0);
    e.doc_mut().cursor = Pos::start(mem);
    at(&mut e, 20000, Some(("make -j8", 310)));
    refresh(&mut e, 20);
    clean &= unmodified(&e);
    t.ok(
        6725,
        mem > 0 && cursor(&e).trim_start().starts_with("memory"),
    );
    let mut e = on(report(running(), 12));
    at(&mut e, 22500, None);
    refresh(&mut e, 23);
    clean &= unmodified(&e);
    t.ok(6726, is_row(&cursor(&e), 1));
    let mut e = on(rep());
    e.doc_mut().anchor = Some(Pos::start(one - 1));
    refresh(&mut e, 31);
    t.ok(
        6727,
        e.doc().anchor == Some(Pos::start(one - 1)) && e.doc().cursor.line == one,
    );
    at(&mut e, 31000, Some(("pytest -x", 50)));
    refresh(&mut e, 33);
    t.eq(
        6728,
        e.doc().anchor.map(|a| a.line + 1),
        Some(e.doc().cursor.line),
    );
    let mut e = rep();
    let n = e.doc().buffer.lines();
    e.doc_mut().select(Pos::start(n - 2), Pos::start(n - 1));
    e.terminal = Default::default();
    refresh(&mut e, 36);
    t.ok(
        6729,
        e.doc().buffer.lines() < n - 1
            && e.doc().anchor.is_none()
            && e.doc().cursor.line == e.doc().buffer.lines() - 1,
    );
    t.ok(6730, clean && unmodified(&e));
}

fn marked(trusted: bool, typed: &str) -> Editor {
    let mut e = shell();
    let token = if trusted { "exact" } else { "wrong" };
    mark(
        &mut e,
        40000,
        &format!(
            "{}\x1b]633;E;echo hi;{token}\x07\x1b]133;C\x07",
            "line\r\n".repeat(5)
        ),
    );
    mark(
        &mut e,
        41000,
        &format!(
            "{}\x1b]133;D;0\x07\x1b]133;A\x07$ \x1b]133;B\x07{typed}",
            "line\r\n".repeat(75)
        ),
    );
    on(report(e, 42))
}
fn report_keys(t: &mut Checks) {
    use Key::{Char, Enter};
    use Signal::{Interrupt, Kill};
    let inert = |e: &mut Editor, k: Key| {
        let b = e.doc().buffer.clone();
        let focus = e.terminal.focused;
        e.update(k).is_empty()
            && e.doc().buffer == b
            && e.terminal.focused == focus
            && e.dialog.is_none()
    };
    t.ok(
        6731,
        [Enter, Char('r'), Char('c'), Char('k'), Char('K')]
            .into_iter()
            .all(|k| inert(&mut rep(), k)),
    );
    let heading = |mut e: Editor| {
        e.doc_mut().cursor = Pos::start(locate(&e, |l| l.starts_with("## Terminal 1")).unwrap());
        e
    };
    t.ok(
        6732,
        [Enter, Char('r'), Char('c')]
            .into_iter()
            .all(|k| inert(&mut heading(rep()), k)),
    );
    let mut e = heading(rep());
    t.ok(
        6733,
        e.update(Char('k')).is_empty() && e.status.starts_with("Nothing is running"),
    );
    let copy = |e: &mut Editor| e.update(Char('c')) == [Effect::Copy] && e.clipboard == "make -j8";
    t.ok(6734, copy(&mut on(rep())));
    let rerun = |e: &mut Editor, b: &[u8]| {
        matches!(e.update(Char('r')).as_slice(),[Effect::Terminal(Request::Rerun(1,bytes))] if bytes==b)
            && e.terminal.focused
    };
    let mut e = on(rep());
    let sent = rerun(&mut e, b"make -j8");
    assert!(sent, "a sampled command must not include Enter");
    t.ok(6735, sent && e.status.starts_with("Typed, not run"));
    t.ok(6736, rerun(&mut marked(true, ""), b"echo hi\r"));
    let mut e = marked(true, "ls");
    t.ok(
        6737,
        e.update(Char('r')).is_empty() && e.status == "Rerun skipped: the prompt has input",
    );
    let mut e = marked(false, "");
    let sent = rerun(&mut e, b"echo hi");
    assert!(sent, "unverified text must not include Enter");
    t.ok(
        6738,
        sent && e
            .status
            .starts_with("Typed, not run: the shell integration did not report"),
    );
    let mut e = marked(false, "");
    mark(&mut e, 43000, "\x1b]633;E;sleep 9;wrong\x07\x1b]133;C\x07");
    refresh(&mut e, 44);
    t.ok(6739, e.doc().buffer.text().contains("unverified"));
    let mut e = marked(true, "");
    e.update(Enter);
    t.ok(6740, e.terminal.focused && tab(&e).top() == 5);
    let mut e = marked(true, "");
    action(&mut e, Action::Hide);
    e.update(Enter);
    t.ok(6741, e.terminal.focused && e.terminal.visible);
    let mut e = on(rep());
    t.ok(
        6742,
        e.update(Enter).is_empty()
            && e.terminal.focused
            && e.status.starts_with("Without shell integration"),
    );
    let mut e = marked(true, "");
    mark(&mut e, 43000, "\x1b]633;E;sleep 9;exact\x07\x1b]133;C\x07");
    t.ok(
        6743,
        e.update(Char('r')).is_empty() && e.status.contains("is running a command"),
    );
    let live = || on(report(running(), 12));
    let mut e = live();
    t.ok(
        6744,
        signal(&e.update(Char('k')), Interrupt) && e.status == "Sent SIGINT to make -j8",
    );
    t.ok(6745, signal(&heading(live()).update(Char('k')), Interrupt));
    t.ok(
        6746,
        e.update(Char('K')).is_empty()
            && e.dialog
                .as_ref()
                .is_some_and(|d| matches!(d.kind, crate::dialog::Kind::TerminalKill(1, 1))),
    );
    t.ok(6747, e.update(Enter).is_empty() && e.dialog.is_none());
    let ask = || {
        let mut e = live();
        e.update(Char('K'));
        e
    };
    let mut e = ask();
    t.ok(6748, signal(&e.submit(0), Kill) && e.dialog.is_none());
    for (id, another) in [(6749, false), (6750, true)] {
        let mut e = ask();
        at(&mut e, 15000, None);
        if another {
            at(&mut e, 16000, Some(("sleep 99", 1)));
        }
        let fx = e.submit(0);
        assert!(fx.is_empty(), "a stale confirmation sent an effect: {fx:?}");
        t.ok(
            id,
            e.dialog.is_none() && e.status == "That command has already ended",
        );
    }
    t.ok(6751, inert(&mut on(rep()), Char('K')));
    let mut e = finished();
    action(&mut e, Action::Close);
    let mut e = on(report(e, 30));
    t.ok(6752, copy(&mut e));
    t.ok(
        6753,
        [Char('r'), Enter, Char('k'), Char('K')]
            .into_iter()
            .all(|k| e.update(k).is_empty()),
    );
}
fn csv(t: &mut Checks) {
    use crate::{dialog::Kind, menu::Action as A};
    let mut e = rep();
    let fx = e.update(Key::Char('e'));
    let table = |e: &Editor| {
        e.doc().table.is_some()
            && matches!(e.doc().generated, crate::document::Generated::Commands)
            && e.doc().name() == "terminal-activity.csv"
    };
    t.ok(
        6754,
        fx.is_empty() && table(&e) && !e.doc().readonly && !e.doc().modified(),
    );
    t.ok(6755, e.docs.iter().any(|d| d.is_activity()));
    let dirty = || {
        let mut e = rep();
        keys(&mut e, [Key::Char('e'), Key::Char('x'), Key::Enter]);
        assert!(e.doc().modified());
        e
    };
    let mut modified = dirty();
    modified.config.lint = true;
    t.ok(
        6756,
        !modified.doc().journalable()
            && crate::app::original_session::activity_files(&modified).0 == 0
            && !crate::app::original_lint::requested(&modified),
    );
    let save_as = |e: &Editor| e.dialog.as_ref().is_some_and(|d| d.kind == Kind::SaveAs);
    t.ok(
        6757,
        modified.update(Key::Ctrl('s')).is_empty() && save_as(&modified),
    );
    let item = |e: &Editor, action| e.menu_items(0).iter().any(|a| a.action == action);
    t.ok(
        6758,
        !item(&dirty(), A::Revert) && dirty().doc().path.is_none(),
    );
    for (id, k) in [(6759, 'w'), (6760, 'q')] {
        let mut e = dirty();
        e.update(Key::Ctrl(k));
        let fx = e.update(Key::Enter);
        t.ok(
            id,
            save_as(&e) && !fx.iter().any(|f| matches!(f, Effect::Save(..))),
        );
    }
    let real = |modify| {
        let mut e = dirty();
        crate::original::editor::load(&mut e, "/tmp/real.txt", "clean");
        if modify {
            e.update(Key::Char('x'));
        }
        e
    };
    let mut a = real(true);
    let count = a.docs.iter().filter(|d| d.batch_dirty()).count();
    let fx = a.action(A::SaveAll);
    assert!(
        matches!(fx.as_slice(),[Effect::Batch(tasks)] if tasks.len()==1&&tasks[0].path==std::path::Path::new("/tmp/real.txt"))
            || a.dialog.is_some()
    );
    t.ok(
        6761,
        count == 1 && a.dialog.is_some_and(|d| d.message.contains("Save 1 file ")),
    );
    let mut a = real(false);
    t.ok(
        6762,
        !a.docs.iter().any(|d| d.batch_dirty())
            && !item(&a, A::SaveAll)
            && a.action(A::SaveAll).is_empty()
            && a.dialog.is_none(),
    );
    let tmp = Scratch::new();
    let path = tmp.file("huge.log", "a\nb\nc\n");
    let pager = || {
        let mut e = finished();
        e.loaded(crate::pager::Pager::open(&path).unwrap());
        e
    };
    let mut from = report(pager(), 30);
    let activity = from.doc().is_activity() && from.doc().pager.is_none();
    from.update(Key::Char('e'));
    t.ok(6763, activity && table(&from));
    t.ok(
        6764,
        from.doc().pager.is_none() && from.doc().table.is_some(),
    );
    let mut manual = pager();
    manual.action(A::Manual);
    t.ok(
        6765,
        manual.doc().pager.is_none() && manual.doc().name() == "Manual.md",
    );
    let mut paired = rep();
    paired.doc_mut().pager = crate::pager::Pager::open(&path).unwrap().pager;
    t.ok(6766, !paired.doc().is_activity());
    let id = e.doc().id;
    let mut e = report(e, 31);
    e.update(Key::Char('e'));
    t.ok(
        6767,
        table(&e)
            && e.doc().id == id
            && e.docs
                .iter()
                .filter(|d| matches!(d.generated, crate::document::Generated::Commands))
                .count()
                == 1,
    );
    let mut e = base();
    e.update(Key::Char('r'));
    t.eq(6768, e.doc().buffer.text(), "r");
}
