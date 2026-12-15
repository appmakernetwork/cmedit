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
        if let Event::Notify(s) = ev {
            notification(tab, focused, &mut status, s);
            results.push((status.clone(), tab.attention));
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
        let (server, c) = local(&tmp);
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
            e.doc().id == id && no_data(&mut c),
        );
        d.pump(&mut e);
        t.ok(
            if busy { 7911 } else { 7868 },
            e.doc().id == id && no_data(&mut c),
        );
        e.picture_busy = false;
        e.loading = None;
        d.pump(&mut e);
        t.ok(
            if busy { 7912 } else { 7869 },
            e.doc().path.as_ref() == Some(&path) && response(&mut c, OK),
        );
    }
    let (mut d, mut c, mut e) = base();
    let id = e.doc().id;
    e.picture_busy = true;
    c.write_all(&req(text(), false)).unwrap();
    d.pump(&mut e);
    t.ok(7913, e.doc().id == id && no_data(&mut c));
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
        size: (24, 80, None),
        sync: None,
        started: Instant::now(),
        due: None,
        ramp: 0,
        directory: None,
    };
    t.ok(7881, live.enqueue(b"") && live.pending.is_empty());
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
    t.ok(7960, e.status.is_empty() && driver.live.is_empty());
}
