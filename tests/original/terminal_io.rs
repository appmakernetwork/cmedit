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
}
