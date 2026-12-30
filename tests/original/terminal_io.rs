//! TermPanelSpec synchronized-update deadlines and child notifications.
//! Hold the emitted row until the actual driver requests a repaint. Supply
//! deterministic instants so no wall clock sleeps or scheduler races apply.
use super::{Duration, Event, Instant, SYNC, notification, redraw};
use crate::{
    editor::Editor,
    original::{
        Checks,
        editor::screen,
        panel::{TOGGLE, active, shell, tab},
    },
    terminal::Clock,
};
#[cfg(target_os = "linux")]
#[path = "sampling.rs"]
mod sampling;
struct View {
    e: Editor,
    zero: Instant,
    since: Option<Instant>,
    line: String,
}
impl View {
    fn new() -> Self {
        let e = shell();
        let line = Self::row(&e);
        Self {
            e,
            zero: Instant::now(),
            since: None,
            line,
        }
    }
    fn row(e: &Editor) -> String {
        screen(e)
            .line_text(e.layout().terminal_top + 1)
            .chars()
            .skip(tab(e).blocks.gutter())
            .take(11)
            .collect()
    }
    fn read(&mut self, ms: u64, data: &str) {
        let now = self.zero + Duration::from_millis(ms);
        let tab = active(&mut self.e);
        tab.feed(data.as_bytes());
        if redraw(tab, &mut self.since, !data.is_empty(), || now) {
            self.line = Self::row(&self.e);
        }
    }
    fn hold(&mut self) {
        self.read(0, "\x1b[?2026h\x1b[2J\x1b[HNEWFRAME   ")
    }
    fn held(&self) -> bool {
        self.line == "hello world"
            && self.since == Some(self.zero)
            && SYNC == Duration::from_millis(150)
            && tab(&self.e).vt.modes.sync
    }
}
fn notices(e: &mut Editor, ms: u64, input: &str) -> Vec<(String, bool)> {
    let focused = e.terminal.focused;
    let mut results = vec![];
    let mut status = std::mem::take(&mut e.status);
    let tab = active(e);
    for ev in tab.feed_at(input.as_bytes(), Clock { ms, unix: 0 }) {
        if let Event::Notify(title, body) = ev
            && let Some(accepted) = notification(tab, focused, &mut status, ms, &title, &body)
        {
            results.push((accepted, tab.attention));
        }
    }
    e.status = status;
    results
}
pub(crate) fn run(t: &mut Checks) {
    let mut a = View::new();
    a.hold();
    let held = a.held();
    a.read(100, "!");
    t.ok(6535, held && a.held());
    a.read(120, "\x1b[?2026l");
    t.ok(6536, a.line == "NEWFRAME   " && a.since.is_none());
    let mut b = View::new();
    b.hold();
    b.read(140, "");
    let held = b.held();
    b.read(160, "");
    t.ok(6537, held && b.line == "NEWFRAME   " && b.since.is_none());
    let mut c = View::new();
    c.hold();
    c.read(200, "\x1b[1;1HLATEFRAME  ");
    let late = c.line == "LATEFRAME  ";
    c.read(250, "\x1b[1;1HNEWERFRAME ");
    t.ok(6538, late && c.line == "NEWERFRAME " && c.since.is_none());

    let away = || {
        let mut e = shell();
        e.update(TOGGLE);
        e
    };
    let mut e = away();
    let note = "\x1b]9;build done\x07";
    t.ok(
        6550,
        notices(&mut e, 100000, note) == [("build done".into(), true)] && e.status == "build done",
    );
    let mut e = shell();
    let status = e.status.clone();
    t.ok(
        6551,
        notices(&mut e, 100000, note) == [("build done".into(), false)] && e.status == status,
    );
    let mut e = away();
    t.eq(
        6552,
        notices(&mut e, 100000, "\x1b]777;notify;Tests;All passed\x07"),
        [("Tests: All passed".into(), true)],
    );
    let mut e = away();
    let dirty = notices(
        &mut e,
        100000,
        &format!(
            "\x1b]777;notify;T\x01\x7f\u{9b}\u{202e};{}\x07",
            "z".repeat(250)
        ),
    );
    let empty = notices(&mut e, 102000, "\x1b]777;notify;\x01\x02; \x7f\u{9b} \x07");
    t.ok(
        6553,
        matches!(dirty.as_slice(),[(s,_)] if s.chars().count()==200&&s.starts_with("T: zzz"))
            && empty.is_empty(),
    );
    let mut e = away();
    let first = notices(&mut e, 200000, "\x1b]9;first\x07\x1b]9;second\x07");
    let soon = notices(&mut e, 200500, "\x1b]9;too soon\x07");
    let kept = e.status == "first";
    let later = notices(&mut e, 201000, "\x1b]9;allowed\x07");
    t.ok(
        6554,
        first == [("first".into(), true)]
            && soon.is_empty()
            && kept
            && later == [("allowed".into(), true)]
            && e.status == "allowed",
    );
    rerun(t);
    #[cfg(target_os = "linux")]
    socket(t);
    #[cfg(target_os = "linux")]
    writer(t);
    let why = super::private_note(
        Some(std::path::Path::new("/home/someone")),
        "/home/someone/.cache/cmedit is writable by others",
    );
    t.ok(
        7943,
        why.starts_with("~/.cache/cmedit is writable by others")
            && why.ends_with("no shell integration or control socket"),
    );
    let long = super::private_note(
        Some(std::path::Path::new("/h")),
        &format!(
            "/very/long/{}cmedit is writable by others",
            "segment/".repeat(20)
        ),
    );
    t.ok(
        7944,
        crate::width::cells(&long) < 100
            && long.contains('…')
            && long.contains("cmedit is writable by others —"),
    );
    command_notes(t);
    schedule(t);
    #[cfg(target_os = "linux")]
    sampling::run(t);
}
fn rerun(t: &mut Checks) {
    use crate::original::couple::{run_at, sh};
    let mut e = sh();
    run_at(&mut e, 1000, "make test", "ok\r\n", 0);
    let done = tab(&e).blocks.finished;
    active(&mut e).blocks.rerunning = true;
    run_at(&mut e, 5000, "make test", "FAIL\r\n", 1);
    let mut status = String::new();
    super::rerun_result(active(&mut e), done, &mut status);
    t.ok(7835, status.starts_with("✗ make test failed, exit 1"));
}
#[cfg(target_os = "linux")]
fn socket(t: &mut Checks) {
    use crate::{
        control::{
            CLOSED,
            Content::{Open, Text},
            OK, Request as R,
        },
        input::Key,
        original::{Scratch, couple::sh},
        platform::control::original_shell::{local, response},
    };
    use std::io::{Read, Write};
    let tmp = Scratch::new();
    let base = || {
        let (server, c) = local();
        (
            super::Shells {
                server: Some(server),
                ..Default::default()
            },
            c,
            sh(),
        )
    };
    let (mut driver, mut client, mut e) = base();
    let req = |content, wait| R { content, wait }.encode().unwrap();
    let text = || Text("".into(), "a,b\n1,2\n".into());
    let no_data = |c: &mut std::os::unix::net::UnixStream| {
        c.read(&mut [0])
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
    };
    client.write_all(&req(text(), true)).unwrap();
    driver.pump(&mut e);
    t.ok(
        7811,
        response(&mut client, OK) && no_data(&mut client) && e.doc().readonly,
    );
    driver.pump(&mut e);
    t.ok(7812, no_data(&mut client));
    let id = e.doc().id;
    e.update(Key::Ctrl('w'));
    driver.pump(&mut e);
    t.ok(7814, response(&mut client, CLOSED));
    t.ok(
        7815,
        !e.docs.iter().any(|d| d.id == id) && client.read(&mut [0]).ok() == Some(0),
    );
    let path = tmp.file("x.txt", "x\n");
    {
        let (mut driver, mut first, mut e) = base();
        e.loading = Some(("a.pdf".into(), 0));
        let id = e.doc().id;
        first
            .write_all(&req(Open(path.clone(), None), false))
            .unwrap();
        driver.pump(&mut e);
        let ack = response(&mut first, OK);
        t.ok(7866, ack);
        let mut next =
            crate::platform::control::original_shell::connect(driver.server.as_ref().unwrap());
        next.write_all(&req(Text("".into(), "x\n".into()), false))
            .unwrap();
        driver.pump(&mut e);
        let queued = |d: &super::Shells| d.server.as_ref().unwrap().queued();
        let pending = e.doc().id == id && queued(&driver) == 2 && response(&mut next, OK);
        e.loading = None;
        driver.pump(&mut e);
        let opened = e.doc().path.as_ref() == Some(&path);
        t.ok(7867, pending && opened && queued(&driver) == 1);
        driver.pump(&mut e);
        t.ok(
            7870,
            queued(&driver) == 0
                && e.doc().readonly
                && e.doc().label.is_some()
                && e.doc().buffer.text() == "x",
        );
    }
    for busy in [true, false] {
        let (mut d, mut c, mut e) = base();
        let id = e.doc().id;
        e.picture_busy = busy;
        if !busy {
            e.loading = Some(("a.pdf".into(), 0))
        }
        c.write_all(&req(Open(path.clone(), None), false)).unwrap();
        d.pump(&mut e);
        t.ok(
            if busy { 7910 } else { 7865 },
            e.doc().id == id && d.server.as_ref().unwrap().queued() == 1 && response(&mut c, OK),
        );
        d.pump(&mut e);
        t.ok(
            if busy { 7911 } else { 7868 },
            e.doc().id == id && d.server.as_ref().unwrap().queued() == 1,
        );
        e.picture_busy = false;
        e.loading = None;
        d.pump(&mut e);
        t.ok(
            if busy { 7912 } else { 7869 },
            e.doc().path.as_ref() == Some(&path) && d.server.as_ref().unwrap().queued() == 0,
        );
    }
    let (mut d, mut c, mut e) = base();
    let id = e.doc().id;
    e.picture_busy = true;
    c.write_all(&req(text(), false)).unwrap();
    d.pump(&mut e);
    t.ok(
        7913,
        e.doc().id == id && response(&mut c, OK) && d.server.as_ref().unwrap().queued() == 1,
    );
}
#[cfg(target_os = "linux")]
fn writer(t: &mut Checks) {
    use super::{Live, MAX_QUEUE, Pty, Shells};
    use crate::{original::Scratch, terminal::Request};
    let tmp = Scratch::new();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .current_dir(&tmp.0)
        .args(["-c", "exec sleep 30"]);
    let pty = Pty::spawn(cmd, 24, 80, None).unwrap();
    let mut e = shell();
    let id = tab(&e).id;
    let mut driver = Shells::default();
    let mut live = Live {
        pty,
        pending: Default::default(),
        next_group: 0,
        final_run: None,
        notice: None,
        size: (24, 80, None),
        sync: None,
        started: Instant::now(),
        due: None,
        ramp: 0,
        directory: None,
    };
    t.ok(7881, live.enqueue(b"") && live.pending.is_empty());
    assert!(live.enqueue_up_to(b"abc", 100) && live.enqueue_up_to(b"defgh", 100));
    let mut chunks = vec![];
    let mut pending = live.pending.clone();
    while !pending.is_empty() {
        let slice = Live::front(&pending, 2);
        chunks.push(std::str::from_utf8(slice).unwrap().to_owned());
        pending.consume(slice.len());
    }
    t.eq(
        7877,
        (chunks, live.pending.len()),
        (["ab", "c", "de", "fg", "h"].map(String::from).to_vec(), 8),
    );
    t.ok(
        7878,
        !live.enqueue_up_to(b"xyz", 10)
            && live.pending.bytes == b"abcdefgh"
            && live.enqueue_up_to(b"xyz", 11),
    );
    live.pending.clear();
    t.ok(7882, std::hint::black_box(MAX_QUEUE) > 32 * 1024 * 1024);
    driver.live.insert(id, live);
    let chunk = vec![b'a'; 200 * 1024];
    e.status.clear();
    let now = Instant::now();
    driver.apply(&mut e, Request::Write(id, chunk));
    t.ok(
        7957,
        e.status.is_empty() && now.elapsed() < Duration::from_millis(200),
    );
    let l = driver.live.get_mut(&id).unwrap();
    let n = l.pending.len();
    l.write().unwrap();
    t.ok(7879, l.pending.len() < n && !l.pending.is_empty());
    let n = l.pending.len();
    driver.apply(&mut e, Request::Write(id, vec![b'b'; MAX_QUEUE]));
    t.ok(
        7958,
        e.status.contains("queue full") && driver.live[&id].pending.len() == n,
    );
    let at = Instant::now();
    driver.apply(&mut e, Request::Close(id));
    t.ok(
        7959,
        at.elapsed() < Duration::from_secs(2) && driver.live.is_empty(),
    );
    e.status.clear();
    driver.apply(&mut e, Request::Write(id, b"x".to_vec()));
    t.ok(7880, !driver.live.contains_key(&id));
    t.ok(7960, e.status.is_empty() && driver.live.is_empty());
}

fn command_notes(t: &mut Checks) {
    use crate::editor::original_activity::{at, mark, running, shell};
    let note = |e: &mut Editor, threshold| {
        let mut out = String::new();
        super::command_notice(active(e), 0, threshold, &mut out);
        out
    };
    let announced = |ms: u64, exit, threshold| {
        let mut e = shell();
        mark(
            &mut e,
            100000,
            "\x1b]633;E;make -j8;exact\x07\x1b]133;C\x07",
        );
        mark(&mut e, 100000 + ms, &format!("\x1b]133;D;{exit}\x07"));
        note(&mut e, threshold)
    };
    t.eq(
        6656,
        announced(134000, 0, 10),
        "✓ make -j8 finished in 2m 14s",
    );
    t.eq(
        6657,
        announced(134000, 2, 10),
        "✗ make -j8 failed (exit 2) after 2m 14s",
    );
    t.ok(6658, announced(9900, 0, 10).is_empty());
    t.ok(6659, announced(500000, 0, 0).is_empty());
    let mut e = running();
    active(&mut e).stats.tick(Clock {
        ms: 510000,
        unix: 1_000_510,
    });
    t.ok(6660, note(&mut e, 10).is_empty());
    let end = |mode, ms, off| {
        let mut e = running();
        if mode == 1 {
            e.update(TOGGLE);
        } else if mode == 2 {
            crate::original::panel::action(&mut e, crate::terminal::Action::Hide);
        }
        if off {
            let warnings = e.config.apply("terminal-notify-after = 0\n");
            assert!(warnings.is_empty() && e.config.terminal_notify_after == 0);
        }
        if ms >= 20000 {
            at(&mut e, 20000, Some(("make -j8", 300)));
        }
        at(&mut e, ms, None);
        let threshold = if e.terminal.focused && e.terminal.visible {
            0
        } else {
            e.config.terminal_notify_after
        };
        note(&mut e, threshold)
    };
    t.ok(6661, end(0, 22500, false).is_empty());
    t.ok(
        6662,
        end(1, 22500, false).starts_with("✓ make -j8 ended after"),
    );
    t.ok(6663, end(2, 22500, false).contains("make -j8"));
    let mut e = shell();
    crate::original::panel::action(&mut e, crate::terminal::Action::Hide);
    mark(&mut e, 10000, "\x1b]633;E;long-job;exact\x07\x1b]133;C\x07");
    mark(&mut e, 25000, "\r\n\x1b]133;D;0\x07");
    t.ok(
        6664,
        note(&mut e, 10).contains("long-job") && tab(&e).attention && !e.terminal.visible,
    );
    t.ok(6665, end(1, 13000, false).is_empty());
    t.ok(6666, end(1, 22500, true).is_empty());
}
fn schedule(t: &mut Checks) {
    use super::{Shells, sample_gap, tree_gap};
    use crate::editor::original_activity::{mark, rep, report, running, shell};
    let mut driver = Shells::default();
    let interval = |d: &mut Shells, e: &mut Editor, ms| {
        d.report = Some((e.doc().id, Instant::now() - Duration::from_millis(ms)));
        d.refresh_report(e)
    };
    let mut idle = rep();
    let mut busy = report(running(), 13);
    t.ok(
        6715,
        !interval(&mut driver, &mut idle, 600)
            && interval(&mut driver, &mut idle, 1010)
            && !interval(&mut driver, &mut busy, 100)
            && interval(&mut driver, &mut busy, 600),
    );
    let mut marked = shell();
    mark(&mut marked, 100000, "\x1b]133;A\x07");
    t.eq(6770, sample_gap(tab(&marked), false, &mut 0), None);
    mark(
        &mut marked,
        200000,
        "\x1b]633;E;job;exact\x07\x1b]133;C\x07",
    );
    let walk = |e: &Editor, visible| {
        let mut gaps = vec![0u64];
        let mut ramp = 0;
        for _ in 0..6 {
            let n = sample_gap(tab(e), visible, &mut ramp).unwrap();
            gaps.push(gaps.last().unwrap() + n);
        }
        gaps
    };
    t.eq(
        6772,
        walk(&marked, false),
        [0, 50, 150, 350, 750, 1750, 2750],
    );
    t.eq(
        6773,
        walk(&marked, true),
        [0, 50, 150, 350, 750, 1250, 1750],
    );
    let mut ramp = 0;
    t.eq(
        6774,
        std::array::from_fn::<_, 4, _>(|_| sample_gap(tab(&marked), false, &mut ramp).unwrap()),
        [50, 100, 200, 400],
    );
    let idle = shell();
    t.eq(6775, sample_gap(tab(&idle), false, &mut 0), Some(1000));
    t.eq(6776, tree_gap(tab(&idle), false, &mut 0), Some(10000));
    t.eq(6777, sample_gap(tab(&idle), true, &mut 0), Some(1000));
    let mut e = rep();
    e.update(crate::input::Key::Ctrl('n'));
    let active_report = e.doc().is_activity();
    let mut idle_mark = shell();
    mark(&mut idle_mark, 0, "\x1b]133;A\x07");
    t.ok(
        6780,
        sample_gap(tab(&idle_mark), active_report, &mut 0).is_none()
            && tree_gap(tab(&idle), active_report, &mut 0) == Some(10000),
    );
    t.eq(
        6782,
        &walk(&running(), false)[1..=5],
        [50, 150, 350, 750, 1750],
    );
}
