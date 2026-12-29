//! Terminal Activity is generated from data, never from the rendered grid.
use cmedit_rs::{
    terminal::{Clock, Panel, Tab},
    vt::Vt,
    width::cells,
};

fn stamp(ms: u64) -> Clock {
    Clock {
        ms,
        unix: 1_700_000_000 + ms / 1000,
    }
}
fn execute(t: &mut Tab, ms: u64, command: &str, trusted: bool) {
    let token = if trusted { "known" } else { "wrong" };
    let cmd = command.replace('\\', r"\\").replace(';', r"\x3b");
    let bytes = format!("\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;{cmd};{token}\x07\x1b]133;C\x07");
    t.feed_at(bytes.as_bytes(), stamp(ms));
}
fn done(t: &mut Tab, ms: u64, exit: i32) {
    t.feed_at(format!("\x1b]133;D;{exit}\x07").as_bytes(), stamp(ms));
}
fn tab(p: &mut Panel) -> &mut Tab {
    p.add("/work/試験".into(), Vt::new(4, 30, 100));
    let t = p.tab_mut().unwrap();
    t.shell = "bash".into();
    t.blocks.authenticate("known".into());
    t
}
fn scenarios(n: usize) -> Panel {
    let mut p = Panel::default();
    let t = tab(&mut p);
    for i in 0..n {
        let cmd = [
            "echo hello",
            "printf \"a,b\"",
            "A=b /bin/make -j4",
            "echo 界",
        ][i % 4];
        execute(t, i as u64 * 10000, cmd, true);
        done(
            t,
            i as u64 * 10000 + 1000 + (i % 4) as u64 * 250,
            [0, 1, 130, 143][i % 4],
        );
    }
    if matches!(n, 3 | 41) {
        execute(t, n as u64 * 10000, "make all", false);
        t.stats.tick(stamp(n as u64 * 10000 + 3000));
    }
    p
}
#[test]
fn all_commands_in_one_read_survive_and_only_verified_lines_can_be_replayed() {
    let mut p = Panel::default();
    let t = tab(&mut p);
    let one = "\x1b]633;E;first;wrong\x07\x1b]133;C\x07first\r\n\x1b]133;D;1\x07";
    let two = "\x1b]633;E;second;known\x07\x1b]133;C\x07second\r\n\x1b]133;D;0\x07";
    t.feed_at(format!("{one}{two}").as_bytes(), stamp(2300));
    assert_eq!(t.stats.finished, 2);
    let both = t
        .runs()
        .map(|r| (r.id, &*r.name, r.exit, r.trusted, r.line))
        .collect::<Vec<_>>();
    assert_eq!(
        both,
        [
            (2, "second", Some(0), true, Some(1)),
            (1, "first", Some(1), false, Some(0))
        ]
    );
    let (csv, n) = p.activity_csv();
    assert_eq!(n, 2);
    assert_eq!(
        csv.lines().nth(1).unwrap(),
        "Terminal 1,1,2023-11-14T22:13:22Z,first,/work/試験,0.000,1,0,0,0.00,0"
    );
}
#[test]
fn closed_tabs_release_their_grid_and_keep_bounded_command_history() {
    let mut p = scenarios(210);
    let r = p.report(0, 0);
    assert_eq!(r.text.lines().count(), r.lines.len());
    assert!(r.text.lines().all(|s| cells(s) <= 100));
    assert!(r.text.contains("160 older commands"));
    let link = *r.lines.iter().find(|l| l.run == 210).unwrap();
    let (csv, n) = p.activity_csv();
    assert_eq!(n, 200);
    assert!(csv.contains("\"printf \"\"a,b\"\"\""));
    assert!(csv.lines().nth(1).unwrap().starts_with("Terminal 1,11,"));
    p.remove(1);
    assert!(p.tabs.is_empty());
    assert_eq!(p.report_run(link).unwrap().name, "printf \"a,b\"");
    assert!(p.report(0, 0).text.contains("Terminal 1 (closed)"));
    for i in 0..8 {
        let t = tab(&mut p);
        let id = t.id;
        execute(t, 100, &format!("job{i}"), true);
        p.remove(id);
    }
    assert_eq!(p.activity_csv().1, 8);
    assert!(p.report_run(link).is_none());
    assert!(p.report(0, 0).text.contains("HUP"));
}
#[test]
#[ignore = "requires the sibling reference, run make parity-activity"]
fn report_and_csv_match_the_original_for_marked_commands() {
    for count in [-1i32, 0, 1, 3, 40, 41, 203] {
        let now = (1_700_000_003 + count * 10) as u64;
        let p = if count < 0 {
            Panel::default()
        } else {
            scenarios(count as usize)
        };
        let report = p.report(now, 3600);
        let data = format!("{}\n---CSV---\n{}", report.text, p.activity_csv().0);
        let result = std::process::Command::new("target/hs-oracle")
            .arg("activity")
            .arg(count.to_string())
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let expected = String::from_utf8(result.stdout).unwrap();
        for (i, (a, b)) in data.lines().zip(expected.lines()).enumerate() {
            assert_eq!(a, b, "count {count}, line {}", i + 1);
        }
        assert_eq!(data.len(), expected.len(), "count {count}");
    }
}

use cmedit_rs::{
    buffer::Pos,
    config::Config,
    document::Stamp,
    editor::{Editor, Effect},
    input::{Key, Mods, Nav},
    terminal::{Request, Signal},
};
fn open(e: &mut Editor) {
    let effects = e.update(Key::Function(
        9,
        Mods {
            shift: e.terminal.focused,
            ..Default::default()
        },
    ));
    assert!(effects.contains(&Effect::Terminal(Request::Report)));
    e.refresh_activity(1_700_000_900, 3600, true);
    assert!(e.doc().is_activity() && e.doc().readonly && e.doc().path.is_none());
    assert!(!e.doc().modified());
}
fn editor(n: usize) -> Editor {
    let mut e = Editor::new(20, 115, Config::default());
    e.terminal = scenarios(n);
    open(&mut e);
    e
}
fn go(e: &mut Editor, needle: &str) -> usize {
    let row = e
        .doc()
        .buffer
        .text()
        .lines()
        .position(|s| s.contains(needle))
        .unwrap();
    e.doc_mut().move_to(Pos::new(row, 3), false);
    e.ensure_visible();
    row
}

#[test]
fn f9_uses_normal_navigation_search_and_copy_without_allowing_edits() {
    let mut e = Editor::new(25, 110, Config::default());
    e.update(Key::Char('x'));
    e.terminal = scenarios(12);
    open(&mut e);
    let id = e.doc().id;
    assert_eq!(e.docs.len(), 2);
    let data = e.doc().buffer.text().into_owned();
    e.update(Key::Nav(Nav::Down, Mods::default()));
    assert_eq!(e.doc().cursor.line, 1);
    e.update(Key::Ctrl('f'));
    for c in "Recent commands".chars() {
        e.update(Key::Char(c));
    }
    e.update(Key::Enter);
    assert_eq!(e.doc().clipboard_text(), "Recent commands");
    assert_eq!(e.update(Key::Ctrl('c')), vec![Effect::Copy]);
    assert_eq!(e.clipboard, "Recent commands");
    for key in [
        Key::Char('!'),
        Key::Backspace,
        Key::Nav(Nav::Delete, Mods::default()),
        Key::Ctrl('x'),
        Key::Ctrl('z'),
        Key::Ctrl('y'),
    ] {
        e.update(key);
        assert_eq!(e.doc().buffer.text(), data);
        assert!(!e.doc().modified());
    }
    assert_eq!(e.doc().history_depths(), (0, 0));
    e.update(Key::CtrlShift('s'));
    assert_eq!(e.dialog.as_ref().unwrap().value(0), "terminal-activity.md");
    assert_eq!(
        e.submit(0),
        [Effect::Save("terminal-activity.md".into(), None)]
    );
    e.saved(
        "/tmp/report.md".into(),
        Stamp {
            modified: std::time::SystemTime::UNIX_EPOCH,
            len: data.len() as u64,
        },
    );
    assert!(e.doc().is_activity() && e.doc().path.is_none() && e.doc().readonly);
    assert!(e.recents.is_empty());
    e.switch(0);
    let revision = e.docs[1].revision;
    e.refresh_activity(100, 0, false);
    assert_eq!(e.docs[1].revision, revision);
    open(&mut e);
    assert_eq!((e.doc().id, e.docs.len()), (id, 2));
    assert!(e.update(Key::Ctrl('w')).is_empty());
    assert_eq!(e.doc().buffer.text(), "x");
    assert!(e.doc().modified() && e.dialog.is_none());
}

#[test]
fn refreshing_keeps_the_command_cursor_selection_and_viewport_in_step() {
    let mut e = editor(18);
    let old = go(&mut e, "#5 ");
    let d = e.doc_mut();
    d.top.line = old - 4;
    d.anchor = Some(Pos::new(old, 7));
    let t = e.terminal.tab_mut().unwrap();
    execute(t, 180000, "now-running", true);
    e.refresh_activity(1_700_000_180, 0, false);
    let d = e.doc();
    assert!(d.cursor.line > old);
    assert!(d.buffer.line(d.cursor.line).contains("#5 "));
    assert_eq!(d.cursor.line - d.top.line, 4);
    assert_eq!(d.anchor, Some(Pos::new(d.cursor.line, 7)));
    let moving = go(&mut e, "#19 ");
    e.doc_mut().cursor.line = moving + 2;
    e.refresh_activity(1_700_000_181, 0, false);
    assert_eq!(e.doc().cursor.line, moving + 2);
    done(e.terminal.tab_mut().unwrap(), 181000, 0);
    e.refresh_activity(1_700_000_182, 0, false);
    assert!(e.doc().buffer.line(e.doc().cursor.line).contains("#19 "));
    assert_eq!(e.update(Key::Char('c')), [Effect::Copy]);
    assert_eq!(e.clipboard, "now-running");
    assert!(!e.doc().modified());
    e.doc_mut().anchor = Some(Pos::new(1000, 0));
    e.terminal = Panel::default();
    e.refresh_activity(1_700_000_183, 0, false);
    assert!(e.doc().anchor.is_none() && e.doc().cursor.line < e.doc().buffer.lines());
}

#[test]
fn reruns_require_a_verified_line_and_empty_prompt_and_jump_to_the_right_tab() {
    let mut e = editor(1);
    let t = e.terminal.tab_mut().unwrap();
    t.feed_at(b"\r\n\x1b]133;A\x07$ \x1b]133;B\x07", stamp(1300));
    assert!(t.empty_prompt());
    tab(&mut e.terminal);
    e.refresh_activity(0, 0, false);
    go(&mut e, "#1 ");
    assert_eq!(
        e.update(Key::Char('r')),
        [Effect::Terminal(Request::Rerun(
            1,
            b"echo hello\r".to_vec()
        ))]
    );
    assert!(e.terminal.visible && e.terminal.focused && e.terminal.active == 0);
    let t = e.terminal.tab_mut().unwrap();
    t.blocks.rerunning = false;
    t.feed_at(b"already typed", stamp(1500));
    open(&mut e);
    go(&mut e, "#1 ");
    assert!(e.update(Key::Char('r')).is_empty());
    assert!(e.status.contains("prompt"));
    assert!(e.update(Key::Enter).is_empty());
    assert!(e.terminal.focused && e.terminal.active == 0);
    let t = e.terminal.tab_mut().unwrap();
    execute(t, 2000, "echo maybe", false);
    done(t, 2200, 1);
    open(&mut e);
    go(&mut e, "#2 ");
    assert_eq!(
        e.update(Key::Char('r')),
        [Effect::Terminal(Request::Rerun(1, b"echo maybe".to_vec()))]
    );
}

#[test]
fn restart_keeps_the_same_tab_and_no_stale_scrollback_targets() {
    let mut e = Editor::new(20, 115, Config::default());
    e.terminal = scenarios(2);
    tab(&mut e.terminal);
    e.terminal.active = 0;
    e.terminal.visible = true;
    e.terminal.focused = true;
    let old = e.terminal.tab_mut().unwrap();
    assert_eq!(old.stats.finished, 2);
    assert!(old.runs().any(|r| r.line.is_some()));
    old.exit = Some(0);
    let effects = e.update(Key::Enter);
    assert!(effects.contains(&Effect::Terminal(Request::Close(1))));
    assert!(effects.contains(&Effect::Terminal(Request::Spawn(3))));
    assert_eq!(e.terminal.active, 0);
    assert_eq!(e.terminal.tabs[1].id, 2);
    assert_eq!(e.terminal.activity_csv().1, 2);
    let restarted = e.terminal.tab_mut().unwrap();
    assert_eq!(restarted.id, 3);
    assert_eq!(restarted.stats.finished, 2);
    assert!(restarted.runs().all(|r| r.line.is_none()));
    execute(restarted, 35000, "next", false);
    assert_eq!(restarted.stats.job.as_ref().unwrap().id, 3);
}

#[test]
fn kill_defaults_to_cancel_and_never_targets_the_next_job() {
    let mut e = editor(3);
    go(&mut e, "## Terminal 1");
    assert_eq!(
        e.update(Key::Char('k')),
        [Effect::Terminal(Request::SignalRun(
            1,
            4,
            Signal::Interrupt
        ))]
    );
    assert!(e.update(Key::Char('K')).is_empty());
    assert_eq!(e.dialog.as_ref().unwrap().focus, 1);
    assert!(e.update(Key::Enter).is_empty());
    assert!(e.dialog.is_none());
    e.update(Key::Char('K'));
    assert_eq!(
        e.submit(0),
        [Effect::Terminal(Request::SignalRun(1, 4, Signal::Kill))]
    );
    e.update(Key::Char('K'));
    let t = e.terminal.tab_mut().unwrap();
    done(t, 34000, 0);
    execute(t, 35000, "new job", true);
    assert!(e.submit(0).is_empty());
    assert_eq!(e.status, "That command has already ended");
    go(&mut e, "make all");
    assert!(e.update(Key::Char('r')).is_empty());
    assert!(e.status.contains("running"));
    e.terminal.remove(1);
    e.refresh_activity(0, 0, false);
    assert_eq!(e.update(Key::Char('c')), [Effect::Copy]);
    assert_eq!(e.clipboard, "make all");
    assert!(e.update(Key::Enter).is_empty() && e.status.contains("closed"));
}

#[test]
fn history_exports_all_terminals_and_never_overwrites_an_edited_table() {
    let mut e = editor(2);
    let t = tab(&mut e.terminal);
    execute(t, 0, "another", true);
    done(t, 50, 0);
    e.terminal.remove(1);
    e.refresh_activity(0, 0, false);
    e.update(Key::Char('e'));
    let id = e.doc().id;
    assert!(e.doc().table.is_some() && !e.doc().readonly);
    assert_eq!(e.doc().buffer.lines(), 4);
    assert!(e.doc().buffer.text().contains("Terminal 1 (closed)"));
    open(&mut e);
    e.update(Key::Char('e'));
    assert_eq!((e.doc().id, e.docs.len()), (id, 2));
    e.update(Key::Char('Z'));
    e.update(Key::Enter);
    let changed = e.doc().buffer.text().into_owned();
    assert!(e.doc().modified());
    open(&mut e);
    e.update(Key::Char('e'));
    assert_eq!(e.doc().buffer.text(), changed);
    assert!(e.doc().modified() && e.status.contains("edits"));
}
