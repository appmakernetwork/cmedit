//! FileXferSpec work controls and sessions. Feed the real transfer driver
//! through its channels. Its only "terminal" here is a byte buffer.
use super::{Driver, Event};
use crate::{
    app::{Jobs, apply},
    browser::{Entry, Target},
    dialog::Kind,
    editor::{Editor, Effect, hint_positions, test_hints},
    folder::original_dir_sort::ROOT,
    input::Key::{self, *},
    original::{
        Checks,
        panel::press,
        xfer::{busy, hint, menu, shown},
    },
    transfer::Message,
};
use std::{sync::mpsc, time::Duration};
const TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(unix)]
#[path = "xfer_peer.rs"]
mod peer;

pub(crate) fn run(t: &mut Checks) {
    #[cfg(unix)]
    peer::run(t);
    events(t);
    work(t);
    quit(t, false);
    quit(t, true);
}

// End and progress cross the worker boundary independently. A late note
// must not overwrite the final status, even if it is already queued.
fn post(driver: &mut Driver, event: Event) {
    let (done, ack) = mpsc::channel();
    driver.worker.start(move |_, out| {
        out.send(event).unwrap();
        done.send(()).unwrap();
    });
    ack.recv_timeout(TIMEOUT).unwrap();
}
fn events(t: &mut Checks) {
    let mut e = busy(false);
    let mut driver = Driver::default();
    let (input, _) = mpsc::sync_channel(1);
    driver.input = Some(input);
    // pump normally keeps draining until the first byte packet or End.
    // Keep the sender live so disconnect cannot stand in for End.
    let (tx, ack) = mpsc::channel();
    let (hold, rx) = mpsc::channel();
    driver.worker.start(move |_, out| {
        out.send(Event::Note("Downloading 1/1".into())).unwrap();
        tx.send(()).unwrap();
        rx.recv_timeout(TIMEOUT).unwrap();
    });
    ack.recv_timeout(TIMEOUT).unwrap();
    driver.pump(&mut e, &mut Vec::new()).unwrap();
    let displayed = e.status == "Downloading 1/1" && e.transfer.active.is_some();
    hold.send(()).unwrap();
    post(&mut driver, Event::End("Done".into(), None));
    driver.pump(&mut e, &mut Vec::new()).unwrap();
    let ended = e.transfer.active.is_none();
    post(&mut driver, Event::Note("x".into()));
    driver.pump(&mut e, &mut Vec::new()).unwrap();
    t.ok(9797, displayed && ended && e.status != "x");

    let mut e = busy(true);
    let (input, _) = mpsc::sync_channel(1);
    driver.input = Some(input);
    post(&mut driver, Event::End("done".into(), None));
    driver.pump(&mut e, &mut Vec::new()).unwrap();
    t.ok(9806, e.transfer.active.is_none());
}
// Exercise a live session waiting at the permission gate. No transfer
// bytes reach stdout, and the pending download never opens the pathname.
fn session(both: bool) -> (Editor, Jobs) {
    let mut e = shown(true);
    let mut jobs = Jobs::default();
    jobs.transfer.start(
        &mut e,
        crate::transfer::Task::Download(vec!["/w/proj/README.md".into()], "~/Downloads".into()),
    );
    assert!(jobs.transfer.busy());
    e.file_work = both;
    (e, jobs)
}
fn actions(e: &mut Editor, jobs: &mut Jobs, key: Key) -> (bool, bool) {
    let effects = e.update(key);
    let stop = effects.contains(&Effect::CancelFiles);
    let cancel = effects.contains(&Effect::CancelTransfer);
    assert!(!apply(e, effects, jobs));
    (stop, cancel)
}
fn esc(e: &Editor) -> Vec<String> {
    test_hints(e)
        .into_iter()
        .filter(|(k, _, _)| k == "Esc")
        .map(|(_, l, _)| l)
        .collect()
}
fn work(t: &mut Checks) {
    let (mut e, mut jobs) = session(false);
    let click = hint_positions(&e)
        .find(|(_, _, l)| l == "StopTransfer")
        .map(|(x, _, _)| Mouse(press(x + 1, e.rows - 1, 1)));
    t.ok(
        9803,
        click.is_some_and(|k| actions(&mut e, &mut jobs, k) == (false, true))
            && jobs.transfer.cancelled,
    );
    t.ok(
        9804,
        !actions(&mut e, &mut jobs, Esc).1 && !hint(&e, "StopTransfer"),
    );
    let (mut e, mut jobs) = session(true);
    let first = actions(&mut e, &mut jobs, Esc);
    t.eq(
        9813,
        (first, esc(&e)),
        ((true, false), vec!["StopTransfer".to_string()]),
    );
    t.eq(
        9814,
        (actions(&mut e, &mut jobs, Esc), jobs.transfer.cancelled),
        ((false, true), true),
    );
    // Quit with both flags set after those two Esc presses.
    let (mut q, mut qjobs) = session(true);
    actions(&mut q, &mut qjobs, Esc);
    actions(&mut q, &mut qjobs, Esc);
    q.file_work = true;
    let fx = q.update(Ctrl('q'));
    let quitting = apply(&mut q, fx, &mut qjobs);
    t.ok(
        9824,
        !quitting
            && q.dialog.as_ref().is_some_and(|d| {
                matches!(d.kind, Kind::TerminalQuit)
                    && !d.message.contains("transfer")
                    && d.message.contains("move or copy")
            }),
    );
    t.eq(9815, actions(&mut e, &mut jobs, Esc), (false, false));
    let (mut e, mut jobs) = session(true);
    e.listed(
        Target::Explorer,
        ROOT.into(),
        vec![Entry {
            bytes: 0,
            path: "/w/proj/README.md".into(),
            dir: false,
        }],
        true,
    );
    let a = actions(&mut e, &mut jobs, Esc);
    let f = e.explorer.focused;
    let b = actions(&mut e, &mut jobs, Esc);
    t.eq(
        9817,
        (a, f, b.1, e.explorer.focused),
        ((true, false), true, true, true),
    );
    let rows = |mut e: Editor| {
        e.file_work = true;
        menu(e, "README.md")
            .menu
            .into_iter()
            .flat_map(|m| m.items)
            .map(|item| (item.label, item.hint))
            .collect::<Vec<_>>()
    };
    let both = rows(busy(false));
    t.eq(
        9819,
        both.iter()
            .take(2)
            .map(|(l, h)| (l.as_str(), h.as_str()))
            .collect::<Vec<_>>(),
        [("Cancel Move or Copy", "Esc"), ("Cancel Transfer", "")],
    );
    let download = |rows: &[(String, String)]| rows.iter().any(|(l, _)| l.starts_with("Download"));
    t.ok(9820, !download(&both) && download(&rows(shown(true))));
}
fn quit(t: &mut Checks, both: bool) {
    let ask = || {
        let (mut e, mut jobs) = session(both);
        let fx = e.update(Ctrl('q'));
        let quitting = apply(&mut e, fx, &mut jobs);
        let asked = !quitting
            && !jobs.transfer.cancelled
            && e.dialog.as_ref().is_some_and(|d| {
                matches!(d.kind, Kind::TerminalQuit)
                    && if both {
                        d.message.contains("move or copy") && d.message.contains("transfer")
                    } else {
                        d.title.contains("transfer")
                    }
            });
        (asked, e, jobs)
    };
    let (asked, mut e, mut jobs) = ask();
    let id = if both { 9821 } else { 9808 };
    t.ok(id, asked);
    let fx = e.update(Enter);
    let quitting = apply(&mut e, fx, &mut jobs);
    let mut bytes = Vec::new();
    if quitting {
        jobs.transfer.shutdown(&mut bytes);
    }
    let cancel = Message::new("cancel", &jobs.transfer.id);
    t.ok(
        id + 1,
        asked && quitting && e.dialog.is_none() && bytes == cancel.wire().as_bytes(),
    );
    let (asked, mut e, mut jobs) = ask();
    let fx = e.update(Esc);
    t.ok(
        id + 2,
        asked
            && !apply(&mut e, fx, &mut jobs)
            && jobs.transfer.busy()
            && !jobs.transfer.cancelled
            && e.file_work == both,
    );
}
