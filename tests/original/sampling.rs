//! TermActivitySpec. Use the real sampler, two disposable PTYs and
//! injected deadlines. Synthetic PIDs 101/202 are the two child PIDs here.
use super::super::{Live, Pty, Reading, Request, Shells, sample_gap};
use crate::{
    editor::{
        Effect,
        original_activity::{at, mark, report, right, shell},
    },
    input::Key,
    original::{
        Checks, Scratch,
        panel::{NEW, active, tab},
    },
    terminal::Signal,
};
use std::{
    process::Command,
    time::{Duration, Instant},
};
fn live(tmp: &Scratch, start: Instant) -> Live {
    let mut cmd = Command::new("/bin/sleep");
    cmd.env_clear().current_dir(&tmp.0).arg("30");
    let size = (24, 80, None);
    let pty = Pty::spawn(cmd, size.0, size.1, size.2).unwrap();
    Live::new(pty, size, start)
}
pub(super) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    deadlines(t, &tmp);
    queue(t, &tmp);
    interrupt(t, &tmp);
}

fn deadlines(t: &mut Checks, tmp: &Scratch) {
    let mut e = shell();
    let begin = Instant::now();
    let sec = |n| begin + Duration::from_secs(n);
    let mut l = live(tmp, sec(100));
    let first = l.target(tab(&e));
    t.ok(
        6622,
        first.tab == 1 && first.shell == l.pty.id() && first.run.is_none() && !tab(&e).stats.marks,
    );
    mark(&mut e, 100000, "\x1b]133;A\x07");
    t.ok(
        6769,
        l.due == Some(sec(100))
            && tab(&e).stats.job.is_none()
            && l.request(tab(&e), true, false, || sec(100)).is_some(),
    );
    mark(&mut e, 200000, "\x1b]633;E;job;exact\x07\x1b]133;C\x07");
    t.ok(
        6771,
        l.reschedule(active(&mut e), first, 0, &mut String::new(), || sec(200))
            && l.due == Some(sec(200))
            && l.ramp == 0
            && tab(&e).stats.current().is_some(),
    );

    // A fresh report should not wait for the old idle deadline.
    let mut d = Shells::default();
    let mut r = report(shell(), 103);
    l.due = Some(sec(110));
    d.live.insert(1, l);
    let start = Instant::now();
    let refreshed = d.refresh_report(&mut r);
    t.ok(
        6778,
        refreshed
            && d.live[&1]
                .due
                .is_some_and(|at| at >= start && at <= Instant::now()),
    );
    let mut l = d.live.remove(&1).unwrap();

    let mut e = shell();
    at(&mut e, 100000, None);
    let idle = l.target(tab(&e));
    at(&mut e, 300000, Some(("sleep 5", 2)));
    l.reschedule(active(&mut e), idle, 0, &mut String::new(), || sec(300));
    let entered = l.request(tab(&e), true, false, || sec(300)).is_some();
    d.live.insert(1, l);
    let poll = d.wait();
    let mut l = d.live.remove(&1).unwrap();
    t.ok(
        6781,
        entered
            && tab(&e).stats.current().is_some()
            && l.ramp == 1
            && l.due == Some(sec(300) + Duration::from_millis(50))
            && poll == 100,
    );
    let busy = l.target(tab(&e));
    let before = (l.due, l.ramp);
    let changed = l.reschedule(active(&mut e), busy, 0, &mut String::new(), || sec(301));
    t.ok(6785, !changed && before == (l.due, l.ramp));
    at(&mut e, 310000, None);
    l.reschedule(active(&mut e), busy, 0, &mut String::new(), || sec(310));
    l.request(tab(&e), true, false, || sec(310));
    t.ok(
        6783,
        tab(&e).stats.current().is_none()
            && l.ramp == 0
            && l.due == Some(sec(320))
            && sample_gap(tab(&e), false, &mut 0) == Some(1000),
    );
    let restarted = live(tmp, sec(400));
    let replacement = restarted.target(tab(&e));
    t.ok(
        6784,
        replacement.shell != busy.shell
            && replacement.tab == busy.tab
            && replacement.run.is_none()
            && restarted.ramp == 0
            && restarted.due == Some(sec(400))
            && sample_gap(tab(&e), false, &mut 0) == Some(1000),
    );
}

fn interrupt(t: &mut Checks, tmp: &Scratch) {
    // Rust requests the immediate sample at successful signal delivery,
    // inside the interpreter rather than as a separate editor effect.
    let mut e = shell();
    mark(&mut e, 0, "\x1b]633;E;sleep 30;exact\x07\x1b]133;C\x07");
    let mut l = live(tmp, Instant::now());
    l.due = None;
    let mut d = Shells::default();
    d.live.insert(1, l);
    right(&mut e);
    let start = Instant::now();
    for fx in e.update(Key::Enter) {
        if let Effect::Terminal(
            req @ (Request::Signal(1, Signal::Interrupt)
            | Request::SignalRun(1, _, Signal::Interrupt)),
        ) = fx
        {
            d.apply(&mut e, req);
        }
    }
    t.ok(
        6673,
        d.live[&1]
            .due
            .is_some_and(|at| at >= start && at <= Instant::now()),
    );
}

fn queue(t: &mut Checks, tmp: &Scratch) {
    let mut d = Shells::default();
    let mut e = shell();
    mark(&mut e, 0, "\x1b]633;E;job;exact\x07\x1b]133;C\x07");
    e.update(NEW);
    let start = Instant::now();
    for id in [1, 2] {
        d.live.insert(id, live(tmp, start));
    }
    let request = |d: &mut Shells, id: usize| {
        let tab = &e.terminal.tabs[id - 1];
        d.live
            .get_mut(&tab.id)
            .unwrap()
            .request(tab, !d.sampler.running(), false, || start)
    };
    // Both due tabs join the same batch. Rust uses the position as the
    // key and only dispatches once the pass over live tabs has ended.
    let one = request(&mut d, 1);
    let two = request(&mut d, 2);
    let batch = one.into_iter().chain(two).collect::<Vec<_>>();
    let ids = batch.iter().map(|(s, _)| s.tab).collect::<Vec<_>>();
    d.start_sampler(batch);
    t.ok(6786, ids.first() == Some(&1) && d.sampler.running());
    t.eq(6787, ids, [1, 2]);
    let initial = d.live[&1].due;
    t.ok(
        6788,
        request(&mut d, 1).is_none() && d.live[&1].due == initial,
    );
    let before = d.live[&1].target(&e.terminal.tabs[0]);
    e.terminal.active = 0;
    mark(&mut e, 500, "\x1b]133;D;0\x07");
    let first = d.live.get_mut(&1).unwrap();
    first.reschedule(active(&mut e), before, 0, &mut String::new(), Instant::now);
    let last = first.request(tab(&e), !d.sampler.running(), false, Instant::now);
    t.ok(6789, last.is_some() && d.sampler.running());

    d.start_sampler(last.into_iter().collect());
    // Dequeue without landing results until all responses are here.
    let mut waiting: Vec<Reading> = vec![];
    let cutoff = Instant::now() + Duration::from_secs(5);
    while Instant::now() < cutoff {
        if let Some(reading) = d.take_reading() {
            waiting.push(reading);
        } else if d.sampler.running() {
            std::thread::yield_now();
        } else {
            break;
        }
    }
    let taken = waiting.iter().map(|r| r.target.tab).collect::<Vec<_>>();
    t.eq(6790, taken, [1, 2, 1]);
    let finals = waiting
        .iter()
        .map(|r| r.target.finished > before.finished && r.target.closing.is_some())
        .collect::<Vec<_>>();
    let last_group = waiting
        .last()
        .and_then(|r| r.target.closing.map(|(_, group)| group));
    t.eq(
        6791,
        (finals, last_group == Some(before.shell)),
        (vec![false, false, true], true),
    );
    t.ok(6792, !d.sampler.running());
    let outstanding =
        |queue: &[Reading]| [1, 2].map(|id| queue.iter().filter(|r| r.target.tab == id).count());
    t.eq(6793, outstanding(&waiting), [2, 1]);
    for r in waiting.drain(..) {
        d.land(&mut e, r);
    }
    t.ok(
        6794,
        outstanding(&waiting) == [0, 0]
            && !d.sampler.running()
            && e.terminal.tabs[1].stats.sample.shell == d.live[&2].pty.id()
            && e.terminal.tabs[0].stats.sample.shell != before.shell,
    );
    let next =
        d.live
            .get_mut(&1)
            .unwrap()
            .request(tab(&e), !d.sampler.running(), false, Instant::now);
    d.start_sampler(next.into_iter().collect());
    t.ok(6795, next.is_some() && d.sampler.running());
}
