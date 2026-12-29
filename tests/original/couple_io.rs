//! End-to-end terminal/document handoff. Resolve compiler paths inside
//! our own directory and run only the fixed filters from TermCoupleSpec.
use super::{control::open, problems::Scans};
use crate::{
    buffer::Pos,
    control::{Content, Request},
    editor::{Editor, test_hints},
    input::{Key, Mods, Nav},
    menu::Action,
    original::{
        Checks, Scratch,
        couple::{run_at, sh},
        editor::{editor, load},
        panel::{NONE, action, active},
    },
    terminal::Action as Term,
};
use std::{
    path::Path,
    time::{Duration, Instant},
};
fn text(title: &str, s: &str, wait: bool) -> Request {
    Request {
        content: Content::Text(title.into(), s.into()),
        wait,
    }
}
fn file(p: &Path, line: Option<usize>, wait: bool) -> Request {
    Request {
        content: Content::Open(p.to_owned(), line),
        wait,
    }
}
fn scan(e: &mut Editor, manual: bool) {
    let mut driver = Scans::default();
    driver.start(active(e), manual);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !driver.pump(e) {
        assert!(Instant::now() < deadline, "problem scan did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn diagnostics(t: &mut Checks, tmp: &Scratch) {
    let mut e = sh();
    active(&mut e).cwd = tmp.0.clone();
    let x = tmp.file("x.c", "int a;\nint b;\n  oops;\n");
    run_at(&mut e, 1000, "true", "", 0);
    run_at(&mut e, 3000, "make", "x.c:3:5: error: boom\r\n", 2);
    scan(&mut e, false);
    t.ok(
        7795,
        matches!(e.issues.terminal.as_slice(),[p] if p.path==x&&p.diag.pos==Pos::new(2,4))
            && e.issues.source.as_ref().is_some_and(|(_, s)| s == "make"),
    );
    tmp.file("a.c", "a\nb\nx = 1\n");
    run_at(&mut e, 6000, "grep -n x a.c", "a.c:3:x = 1\r\n", 0);
    scan(&mut e, false);
    t.ok(7796, e.issues.terminal.iter().all(|p| p.path == x));
    let mut e = sh();
    active(&mut e).cwd = tmp.0.clone();
    run_at(&mut e, 0, "make", "nope.c:1:1: error: boom\r\n", 2);
    e.status = "before".into();
    scan(&mut e, false);
    t.eq(7899, e.status.as_str(), "before");
    scan(&mut e, true);
    t.ok(7900, e.status.contains("name no file"));
    let path = tmp.file("nope.c", "x");
    scan(&mut e, false);
    t.ok(
        7901,
        matches!(e.issues.terminal.as_slice(),[p] if p.path==path) && e.status.contains("1 error"),
    );
    tmp.file("same.c", "x");
    let mut many = String::new();
    for i in 0..1000 {
        let name = if i % 2 == 0 {
            "same.c".to_string()
        } else {
            format!("f{i}.c")
        };
        if i % 2 == 1 && i < 240 {
            tmp.file(&name, "x");
        }
        many.push_str(&format!("{name}:{}:1: error: x\r\n", i + 1));
    }
    run_at(&mut e, 4000, "make", &many, 2);
    scan(&mut e, false);
    let paths: std::collections::HashSet<_> = e.issues.terminal.iter().map(|p| &p.path).collect();
    t.ok(
        7902,
        paths.len() == 100 && paths.iter().filter(|p| p.ends_with("same.c")).count() == 1,
    );
}
fn ctl(t: &mut Checks, tmp: &Scratch) {
    let mut e = editor("");
    let id = open(&mut e, text("", "a,b\n1,2\n", true)).unwrap();
    t.ok(
        7809,
        e.doc().label.as_deref() == Some("stdin.csv") && e.doc().readonly,
    );
    t.ok(7810, e.doc().table.is_some());
    t.ok(7813, id == Some(e.doc().id) && e.status.contains("waiting"));
    let path = tmp.file("y.txt", "a\nb\nc\nd\n");
    let r = open(&mut e, file(&path, Some(3), false));
    t.ok(
        7816,
        e.doc().path.as_ref() == Some(&path) && e.doc().cursor == Pos::start(2),
    );
    t.eq(7817, r, Ok(None));
    t.ok(
        7818,
        open(&mut e, file(&tmp.0.join("missing/gone.txt"), None, true)).is_err(),
    );
    open(&mut e, text("log", "x\n", false)).unwrap();
    let id = e.doc().id;
    open(&mut e, text("log", "y\n", false)).unwrap();
    t.ok(
        7819,
        id != e.doc().id && e.doc().label.as_deref() == Some("log (2).txt"),
    );
    let pager = || {
        let mut e = sh();
        e.loaded(crate::pager::Pager::open(&path).unwrap());
        e
    };
    let mut out = pager();
    run_at(&mut out, 1000, "build output", "line 1\r\nline 2\r\n", 0);
    action(&mut out, Term::OpenOutput);
    t.ok(
        7830,
        out.doc().pager.is_none()
            && out.doc().readonly
            && out.doc().buffer.text() == "line 1\nline 2",
    );
    let mut table = pager();
    open(&mut table, text("pipe", "a,b\n1,2\n", false)).unwrap();
    t.ok(
        7831,
        table.doc().pager.is_none() && table.doc().readonly && table.doc().table.is_some(),
    );
    let can_revert = |e: &Editor| e.menu_items(0).iter().any(|m| m.action == Action::Revert);
    let guard = !can_revert(&out)
        && !can_revert(&table)
        && out.update(Key::Ctrl('s')).is_empty()
        && out.dialog.is_none()
        && out.action(Action::Revert).is_empty();
    out.update(Key::CtrlShift('s'));
    t.ok(
        7832,
        guard && out.dialog.is_some() && !out.doc().batch_dirty(),
    );
    let mut a = editor("");
    a.update(Key::Ctrl('f'));
    let mut b = editor("");
    b.update(Key::Ctrl(','));
    t.ok(7883, a.dialog.is_some() && b.settings.is_some());
    open(&mut a, text("", "hello\n", false)).unwrap();
    open(&mut b, file(&path, None, false)).unwrap();
    t.ok(7884, a.dialog.is_none() && !a.terminal.focused);
    t.ok(7885, b.settings.is_none());
}
fn table(kind: u8) -> Editor {
    let mut e = editor("");
    if kind == 0 {
        open(&mut e, text("", "a,b\n1,2\n", false)).unwrap();
    } else {
        load(&mut e, "/w/t.csv", "a,b\n1,2");
        e.doc_mut().readonly = kind == 1;
    }
    e
}
fn csv(t: &mut Checks) {
    let keys = [
        Key::Char('x'),
        Key::Enter,
        Key::ModEnter,
        Key::Backspace,
        Key::Nav(Nav::Delete, NONE),
        Key::Paste("q".into()),
        Key::Function(2, NONE),
        Key::Ctrl('x'),
        Key::Ctrl('v'),
        Key::Ctrl('z'),
        Key::Ctrl('y'),
        Key::Nav(Nav::Down, Mods { alt: true, ..NONE }),
    ];
    let unchanged = |e: &Editor, rev| {
        !e.doc().modified()
            && e.doc().revision == rev
            && e.doc().table.as_ref().is_some_and(|c| c.edit.is_none())
    };
    t.ok(7858, (0..2).all(|n| table(n).doc().table.is_some()));
    for n in 0..2 {
        t.ok(
            7859 + n as usize,
            keys.iter().all(|k| {
                let mut e = table(n);
                let rev = e.doc().revision;
                e.update(k.clone());
                unchanged(&e, rev)
            }),
        );
    }
    let mut e = table(0);
    e.update(Key::Char('x'));
    t.eq(7861, e.status.as_str(), "File is read-only");
    let menu = table(0).menu_items(1);
    t.ok(
        7862,
        !menu.iter().any(|m| {
            matches!(
                m.action,
                Action::Key(Key::Ctrl('x' | 'v' | 'z' | 'y' | 'r'))
            )
        }) && menu.iter().any(|m| m.action == Action::Key(Key::Ctrl('c'))),
    );
    t.ok(
        7863,
        [
            Key::Ctrl('x'),
            Key::Ctrl('v'),
            Key::Nav(Nav::Delete, NONE),
            Key::Ctrl('z'),
            Key::Alt('s'),
        ]
        .into_iter()
        .all(|k| {
            let mut e = table(0);
            let rev = e.doc().revision;
            e.action(Action::Key(k)).is_empty() && unchanged(&e, rev)
        }),
    );
    let mut e = table(2);
    e.update(Key::Char('x'));
    t.ok(
        7864,
        e.doc().table.as_ref().is_some_and(|c| c.edit.is_some()),
    );
    let labels = |n| {
        test_hints(&table(n))
            .into_iter()
            .map(|(_, s, _)| s)
            .collect::<Vec<_>>()
    };
    let edits = ["Edit", "DelRow", "DelCol", "Save"];
    t.ok(7914, edits.iter().all(|s| labels(2).iter().any(|a| a == s)));
    t.ok(
        7915,
        (0..2).all(|n| labels(n).iter().all(|s| !edits.contains(&s.as_str()))),
    );
    t.ok(
        7916,
        !labels(0).is_empty()
            && (0..2).all(|n| {
                test_hints(&table(n))
                    .into_iter()
                    .filter_map(|(_, _, k)| k)
                    .all(|k| {
                        let mut e = table(n);
                        e.status.clear();
                        e.update(k);
                        !e.status.contains("read-only")
                    })
            }),
    );
    t.ok(
        7917,
        (0..2).all(|n| {
            let mut e = table(n);
            e.update(Key::CtrlShift('s'));
            e.dialog.is_some()
        }) && labels(0).iter().any(|s| s == "SaveAs"),
    );
    let mut e = table(1);
    e.update(Key::Alt('t'));
    t.ok(7918, e.doc().table.is_none());
}
#[cfg(target_os = "linux")]
fn filters(t: &mut Checks, tmp: &Scratch) {
    let request = |cmd: &str, input: &str| {
        let mut e = editor(input);
        e.doc_mut().format.final_newline = false;
        e.root = tmp.0.clone();
        let task = crate::original::couple::ask(&mut e, cmd);
        super::filter::run(&task, &Default::default())
    };
    t.eq(7844, request("tr a-z A-Z", "abc\n"), Ok("ABC\n".to_owned()));
    t.ok(
        7845,
        request("echo nope >&2; exit 3", "")
            .is_err_and(|m| m.contains("exit 3") && m.contains("nope")),
    );
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    diagnostics(t, &tmp);
    ctl(t, &tmp);
    csv(t);
    #[cfg(target_os = "linux")]
    filters(t, &tmp);
    #[cfg(target_os = "linux")]
    deadlines(t, &tmp);
}

#[cfg(target_os = "linux")]
fn deadlines(t: &mut Checks, tmp: &Scratch) {
    use crate::{
        jobs::Worker,
        platform::process::{filter_output, shell},
    };
    use std::{fs, io::ErrorKind};
    let run = |s: &str, seconds| {
        let mut c = shell(s);
        c.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .current_dir(&tmp.0);
        let now = Instant::now();
        let result = filter_output(
            &mut c,
            &[],
            now + Duration::from_secs(seconds),
            1024 * 1024,
            &Default::default(),
        );
        (result, now.elapsed())
    };
    let wait = |ms, ready: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_millis(ms);
        while !ready() {
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    };
    let pid = |name: &str| {
        fs::read_to_string(tmp.0.join(name))
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
    };
    let gone = |name: &str| pid(name).is_some_and(|n| !Path::new(&format!("/proc/{n}")).exists());
    let (r, elapsed) = run("sleep 120 & echo $! > bg.pid; wait", 1);
    t.ok(7950, r.is_err_and(|e| e.kind() == ErrorKind::TimedOut));
    t.ok(7951, elapsed < Duration::from_secs(5));
    t.ok(7952, wait(2000, &|| gone("bg.pid")));
    let (r, elapsed) = run("yes", 20);
    t.ok(
        7953,
        r.is_err_and(|e| e.to_string().contains("output too large")),
    );
    t.ok(7954, elapsed < Duration::from_secs(5));
    t.ok(
        7955,
        run("trap '' TERM; while :; do echo y; done", 20)
            .0
            .is_err_and(|e| e.to_string().contains("output too large")),
    );
    let mut worker = Worker::default();
    let mut e = editor("");
    e.root = tmp.0.clone();
    let task = crate::original::couple::ask(&mut e, "echo $$ > filter.pid; sleep 120");
    worker.start(move |stop, tx| {
        let _ = tx.send(super::filter::run(&task, &stop));
    });
    let started = wait(4000, &|| pid("filter.pid").is_some());
    let at = Instant::now();
    drop(worker);
    let prompt = at.elapsed() < Duration::from_millis(2500);
    t.ok(
        7956,
        started && prompt && wait(1000, &|| gone("filter.pid")),
    );
}
