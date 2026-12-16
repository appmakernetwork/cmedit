//! Spec.hs file matches, search UI and staged workspace replacement. All
//! walked paths belong to the current invocation's disposable directory.
use crate::app::{
    loader,
    search::{self, Event},
};
use crate::{
    browser::Target,
    buffer::{Buffer, Pos},
    dialog::{Field, Kind},
    document::Document,
    editor::{Editor, Effect},
    input::{Button, Key, Mods},
    jobs::Worker,
    original::{Checks, Scratch},
    search_panel::{Hit, Query, ResultFile, Version},
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
fn project(tmp: &Scratch, text: &str) -> Editor {
    let mut e = Editor::new(24, 80, Default::default());
    e.listed(Target::Explorer, tmp.0.clone(), vec![], true);
    let mut d = Document::new(Buffer::new(text), Default::default());
    d.path = Some(tmp.0.join("a.txt"));
    e.loaded(d);
    e.explorer.focused = false;
    e
}
fn drain(w: &mut Worker<Event>, e: &mut Editor) {
    let start = Instant::now();
    while w.running() {
        if let Some(ev) = w.receive() {
            search::receive(e, ev);
        } else {
            std::thread::yield_now()
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "workspace worker did not settle"
        )
    }
}
fn run_query(e: &mut Editor, q: Query) {
    let mut worker = Worker::default();
    search::start(e, q, &mut worker);
    drain(&mut worker, e)
}
fn matches(t: &mut Checks, tmp: &Scratch) {
    let scan = |needle: &str, src: &str| {
        let mut e = project(tmp, src);
        let q = Query {
            term: needle.into(),
            case: true,
            root: tmp.0.clone(),
            ..Default::default()
        };
        run_query(&mut e, q);
        (
            e.panel
                .files
                .iter()
                .flat_map(|f| &f.hits)
                .map(|h| h.pos.line)
                .collect::<Vec<_>>(),
            e.panel.total,
            e.panel.truncated,
        )
    };
    let (lines, count, truncated) = scan("x", "x here\nno match\nx and x");
    t.eq(3044, lines, [0, 2]);
    t.eq(3045, count, 3);
    t.ok(3046, !truncated);
    let (rows, n, _) = scan("", "x");
    t.eq(3047, (rows.len(), n), (0, 0));
    t.ok(3048, scan("a\nb", "a\nb").0.is_empty());
}
fn fresh(tmp: &Scratch) -> Editor {
    let mut e = project(tmp, "hello world\nfind me here\nhello");
    e.update(Key::CtrlShift('f'));
    e
}
fn begin(e: &mut Editor, term: &str) -> Vec<Effect> {
    for c in term.chars() {
        e.update(Key::Char(c));
    }
    e.update(Key::Enter)
}
fn hit(p: PathBuf, row: usize, text: &str, len: usize) -> Event {
    let mut f = ResultFile::new(p, Version::Open(1, 0));
    f.count = 1;
    f.hits.push(Hit {
        unit: None,
        pos: Pos::start(row),
        len,
        count: 1,
        snippet: text.into(),
        offset: 0,
    });
    Event::File(f)
}
fn done(tmp: &Scratch) -> Editor {
    let mut e = fresh(tmp);
    begin(&mut e, "hello");
    search::receive(&mut e, hit(tmp.0.join("b.hs"), 4, "hello there", 5));
    search::receive(&mut e, Event::Done(false));
    e
}
fn panel(t: &mut Checks, tmp: &Scratch) {
    use Key::*;
    let mut e = fresh(tmp);
    t.ok(3112, e.panel.visible);
    t.ok(
        3113,
        e.panel.focus == 0 && e.panel.selected.is_none() && !e.explorer.focused,
    );
    let req = begin(&mut e, "hello");
    let queries = req
        .iter()
        .filter_map(|f| match f {
            Effect::Search(q) => Some(q.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(3114, queries.len(), 1);
    t.ok(3115, e.panel.running);
    t.eq(
        3116,
        queries.iter().map(|q| q.term.as_str()).collect::<Vec<_>>(),
        ["hello"],
    );
    let mut seed = project(tmp, "hello world\nfind me here\nhello");
    run_query(&mut seed, queries[0].clone());
    t.eq(
        3117,
        seed.panel
            .files
            .iter()
            .map(|f| f.path.clone())
            .collect::<Vec<_>>(),
        [tmp.0.join("a.txt")],
    );
    t.eq(3118, seed.panel.total, 2);
    let b = tmp.0.join("b.hs");
    search::receive(&mut e, hit(b.clone(), 4, "hello there", 5));
    t.eq(
        3119,
        e.panel.files.iter().map(|f| &f.path).collect::<Vec<_>>(),
        [&b],
    );
    e.panel.replace = true;
    t.ok(3125, e.update(Alt('r')).is_empty());
    e.panel.replace = false;
    search::receive(&mut e, Event::Done(false));
    t.ok(3120, !e.panel.running);
    t.ok(3121, e.panel.summary(&e.root).contains("result"));
    let mut w = Worker::default();
    let path = b.clone();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    w.start(move |_, out| {
        out.send(hit(path, 4, "hello there", 5)).unwrap();
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    w.cancel();
    drain(&mut w, &mut e);
    t.ok(3122, e.panel.files.len() == 1 && w.receive().is_none());
    e.panel.fields[1] = Field::new("", "new");
    t.ok(3126, e.panel.fresh(&e.root));
    e.update(Char('s'));
    e.panel.replace = true;
    t.ok(
        3123,
        !e.panel.fresh(&e.root) && e.update(Alt('r')).is_empty(),
    );
    let mut e = fresh(tmp);
    begin(&mut e, "hello");
    search::receive(&mut e, hit(b.clone(), 4, "hello there", 5));
    let mut worker = Worker::default();
    let path = b.clone();
    worker.start(move |_, tx| {
        let _ = tx.send(hit(path, 4, "hello there", 5));
    });
    e.panel.fields[0] = Field::default();
    let mut replaced = false;
    for f in e.update(Enter) {
        if let Effect::Search(q) = f {
            search::start(&e, q, &mut worker);
            replaced = true
        }
    }
    drain(&mut worker, &mut e);
    t.ok(
        3124,
        replaced && !e.panel.running && e.panel.files.is_empty(),
    );
    let mut e = done(tmp);
    e.update(Ctrl('p'));
    e.update(Esc);
    t.ok(3127, e.panel.visible && e.picker.is_none());
    let mut e = done(tmp);
    e.panel.selected = Some(1);
    e.update(Esc);
    e.update(Function(7, Mods::default()));
    t.ok(3128, e.panel.visible && e.panel.selected == Some(1));
    t.ok(
        3129,
        e.update(Function(11, Mods::default()))
            .contains(&Effect::Jump(b.clone(), Pos::start(4), 5)),
    );
    let mut e = done(tmp);
    e.panel.selected = Some(1);
    let effs = e.update(Enter);
    t.ok(
        3130,
        effs.iter()
            .any(|f| matches!(f,Effect::Jump(p,_,_) if p==&b)),
    );
    t.ok(
        3131,
        effs.contains(&Effect::Jump(b.clone(), Pos::start(4), 5)),
    );
    tmp.file("b.hs", "line0\nline1\nline2\nline3\nhello there");
    let mut loader = loader::Loader::default();
    for f in effs {
        if let Effect::Jump(p, pos, len) = f {
            loader.open(&mut e, p, loader::Target::Match(pos, len))
        }
    }
    t.eq(3132, e.doc().cursor.line, 4);
    t.ok(3134, e.doc().anchor.is_some());
    // A second unrelated open must not inherit a completed request's jump.
    loader.open(
        &mut e,
        tmp.file("c.txt", "zero\none\ntwo\nthree\nfour"),
        loader::Target::File(0),
    );
    t.ok(
        3133,
        e.doc().cursor == Pos::ZERO && e.doc().anchor.is_none(),
    );
}
fn dismiss(t: &mut Checks, tmp: &Scratch) {
    use Key::*;
    let mut e = fresh(tmp);
    e.update(CtrlShift('h'));
    t.ok(3146, e.panel.replace);
    e.update(CtrlShift('f'));
    t.ok(3147, !e.panel.replace);
    t.ok(3148, e.panel.visible);
    crate::app::load(&mut e, &tmp.file("b.hs", "module B where"));
    t.ok(3149, !e.panel.visible);
    t.ok(
        3150,
        !e.explorer.focused && !e.panel.visible && e.picker.is_none(),
    );
    e.update(CtrlShift('f'));
    crate::app::load(&mut e, &tmp.0.join("a.txt"));
    t.ok(3151, !e.panel.visible);
    let mut e = fresh(tmp);
    e.explorer.focused = true;
    e.update(Esc);
    t.ok(3152, !e.explorer.focused && e.panel.visible);
    t.ok(3153, e.panel.visible);
    let mut e = fresh(tmp);
    e.panel.visible = false;
    e.explorer.focused = true;
    e.update(Esc);
    t.ok(3154, !e.explorer.focused && !e.panel.visible);
    let mut e = fresh(tmp);
    let l = e.layout();
    e.update(Mouse(crate::input::Mouse {
        x: l.sidebar + 5,
        y: l.top + l.view.height - 2,
        button: Button::Left,
        pressed: true,
        drag: false,
        mods: Mods::default(),
        clicks: 1,
    }));
    t.ok(3155, !e.panel.visible);
    t.ok(3156, !e.explorer.focused && !e.panel.visible);
}
fn search_ready(tmp: &Scratch, src: &str, replace: &str) -> Editor {
    let mut e = project(tmp, src);
    e.update(Key::CtrlShift('h'));
    e.panel.fields[1].text = replace.into();
    let effects = begin(&mut e, "foo");
    let [Effect::Search(q)] = &effects[..] else {
        panic!("expected search request")
    };
    run_query(&mut e, q.clone());
    e
}
fn execute(e: &mut Editor, button: Key) -> (usize, usize, Vec<PathBuf>) {
    let mut open_count = 0;
    let mut count = 0;
    let mut closed = vec![];
    for effect in e.update(button) {
        if let Effect::Stage(which) = effect {
            let mut worker = Worker::default();
            search::replace(e, which, &mut worker);
            let start = Instant::now();
            while worker.running() {
                if let Some(ev) = worker.receive() {
                    if let Event::Replaced(ref plans, _) = ev {
                        count += plans.iter().map(|p| p.count).sum::<usize>();
                        open_count += plans
                            .iter()
                            .filter(|p| p.disk.is_none())
                            .map(|p| p.count)
                            .sum::<usize>();
                        closed.extend(
                            plans
                                .iter()
                                .filter(|p| p.disk.is_some())
                                .map(|p| p.path.clone()),
                        );
                    }
                    search::receive(e, ev);
                } else {
                    std::thread::yield_now()
                }
                assert!(start.elapsed() < Duration::from_secs(10));
            }
        }
    }
    (count, open_count, closed)
}
#[test]
fn confirmed_disk_replace_checks_versions_and_preserves_open_files() {
    use crate::app::{Jobs, apply};
    let tmp = Scratch::new();
    let files: Vec<_> = (0..51)
        .map(|i| tmp.file(&format!("file-{i}.txt"), b"foo\r\n"))
        .collect();
    let mut jobs = Jobs::default();
    let launch = |e: &mut Editor, jobs: &mut Jobs| {
        assert!(e.update(Key::Alt('r')).is_empty());
        assert!(
            e.dialog
                .as_ref()
                .unwrap()
                .message
                .contains("51 closed files")
        );
        let fx = e.update(Key::Enter);
        assert_eq!(fx, [Effect::ReplaceOnDisk]);
        apply(e, fx, jobs);
        let start = Instant::now();
        loop {
            if let Some(ev) = jobs.search.receive() {
                return ev;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::yield_now();
        }
    };
    let mut e = search_ready(&tmp, "foo", "bar");
    let ev = launch(&mut e, &mut jobs);
    e.panel.fields[1].text = "wrong".into();
    assert!(search::receive(&mut e, ev).is_empty());
    assert_eq!(e.doc().buffer.text(), "foo");
    e.panel.fields[1].text = "bar".into();
    let ev = launch(&mut e, &mut jobs);
    let effects = search::receive(&mut e, ev);
    assert!(matches!(effects.as_slice(),[Effect::Batch(tasks)] if tasks.len()==51));
    assert_eq!(e.doc().buffer.text(), "bar");
    assert!(e.doc().modified());
    assert!(e.doc_mut().undo(false));
    assert_eq!(e.doc().buffer.text(), "foo");
    assert!(
        files
            .iter()
            .all(|p| std::fs::read(p).unwrap() == b"foo\r\n")
    );
    std::fs::write(&files[0], "external change").unwrap();
    apply(&mut e, effects, &mut jobs);
    let start = Instant::now();
    loop {
        if let Some(results) = jobs.save.receive() {
            assert_eq!(results.iter().filter(|(_, r)| r.is_err()).count(), 1);
            e.batch_done(results);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::yield_now();
    }
    assert!(e.saving.is_none());
    assert_eq!(std::fs::read(&files[0]).unwrap(), b"external change");
    assert!(
        files[1..]
            .iter()
            .all(|p| std::fs::read(p).unwrap() == b"bar\r\n")
    );
}

fn ready(tmp: &Scratch) -> Editor {
    tmp.file("closed.txt", "foo");
    search_ready(tmp, "foo bar foo", "X")
}
fn button_focused(e: &Editor) -> bool {
    let mut screen = crate::render::Screen::default();
    crate::render::draw(e, &mut screen);
    (0..screen.rows).any(|y| {
        screen.cells[y * screen.cols..(y + 1) * screen.cols]
            .windows(13)
            .enumerate()
            .any(|(x, cells)| {
                cells.iter().map(|c| c.ch).eq("[Replace All]".chars())
                    && (matches!(
                        cells[1].style,
                        crate::render::Style::Focus | crate::render::Style::Button
                    ) || screen
                        .cursor
                        .is_some_and(|(r, c)| r == y && (x..x + 13).contains(&c)))
            })
    })
}
fn replacements(t: &mut Checks) {
    use Key::*;
    let tmp = Scratch::new();
    let mut e = ready(&tmp);
    let (_, n, closed) = execute(&mut e, Alt('r'));
    t.eq(3135, e.doc().buffer.line(0), "X bar X");
    t.ok(3136, e.doc().modified());
    e.update(Esc);
    e.update(Ctrl('z'));
    t.eq(3137, e.doc().buffer.line(0), "foo bar foo");
    t.eq(3138, &closed, &vec![tmp.0.join("closed.txt")]);
    t.eq(3139, n, 2);
    let mut e = ready(&tmp);
    e.panel.selected = Some(0);
    let (_, _, closed) = execute(&mut e, ModEnter);
    t.eq(3140, e.doc().buffer.line(0), "X bar X");
    t.ok(
        3141,
        closed.is_empty() && !e.docs.iter().any(|d| d.name() == "closed.txt"),
    );
    let mut e = ready(&tmp);
    e.panel.focus = 1;
    e.update(Tab);
    t.ok(3142, button_focused(&e));
    t.ok(3143, e.update(Enter).contains(&Effect::Stage(None)));
    let mut e = ready(&tmp);
    e.panel.focus = 1;
    e.update(Tab);
    t.ok(3144, e.update(Char(' ')).contains(&Effect::Stage(None)));
    let mut e = ready(&tmp);
    e.panel.replace = false;
    e.panel.focus = 2;
    t.ok(3145, !button_focused(&e));
    let many = |n: usize| {
        let mut e = project(&tmp, "");
        e.update(CtrlShift('h'));
        begin(&mut e, "foo");
        e.panel.fields[1].text = "X".into();
        for i in 1..=n {
            search::receive(&mut e, hit(tmp.0.join(format!("f{i}.txt")), 0, "foo", 3));
        }
        search::receive(&mut e, Event::Done(false));
        e
    };
    let mut e = many(11);
    t.ok(3157, e.update(Alt('r')).is_empty());
    t.ok(
        3158,
        e.dialog
            .as_ref()
            .is_some_and(|d| d.kind == Kind::ReplaceFiles),
    );
    t.ok(
        3159,
        e.update(Enter).contains(&Effect::Stage(None))
            && e.panel.replaceable_files(None).count() == 11,
    );
    let mut e = many(60);
    assert_eq!(e.panel.replaceable_files(None).count(), 60);
    e.update(Alt('r'));
    let fx = e.update(Enter);
    let staged = fx.iter().any(|f| matches!(f, Effect::Stage(_)));
    let write = fx.iter().any(|f| {
        matches!(
            f,
            Effect::Save(..) | Effect::Batch(_) | Effect::ReplaceOnDisk
        )
    });
    t.eq(
        3160,
        (e.panel.replaceable_files(None).count(), write, staged),
        (60, true, false),
    );
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    matches(t, &tmp);
    panel(t, &tmp);
    dismiss(t, &tmp);
    replacements(t);
    staged(t);
    regex(t);
}

fn dispatch(e: &mut Editor, quit: bool) -> Vec<crate::editor::SaveTask> {
    e.save_all(quit)
        .into_iter()
        .find_map(|effect| match effect {
            Effect::Batch(tasks) => Some(tasks),
            _ => None,
        })
        .unwrap_or_default()
}
fn saved(e: &mut Editor, pending: Vec<crate::editor::SaveTask>) {
    let results = pending
        .into_iter()
        .map(|task| {
            let stamp = crate::document::Stamp {
                modified: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(100),
                len: task.buffer.bytes() as u64,
            };
            (task, Ok(stamp))
        })
        .collect();
    e.batch_done(results);
}
fn staged(t: &mut Checks) {
    use Key::*;
    let tmp = Scratch::new();
    let new = tmp.file("new.txt", "foo and foo");
    let mut e = search_ready(&tmp, "", "BAR");
    let (n, _, _) = execute(&mut e, Alt('r'));
    t.eq(3161, n, 2);
    t.ok(
        3162,
        e.docs
            .iter()
            .enumerate()
            .any(|(i, d)| i != e.active && d.modified()),
    );
    t.eq(
        3163,
        e.docs
            .iter()
            .filter(|d| d.path.as_ref() == Some(&new))
            .map(|d| d.buffer.line(0))
            .collect::<Vec<_>>(),
        ["BAR and BAR"],
    );
    let tasks = dispatch(&mut e, false);
    t.eq(
        3165,
        tasks.iter().map(|task| &task.path).collect::<Vec<_>>(),
        [&new],
    );
    saved(&mut e, tasks);
    t.ok(3164, e.docs.iter().all(|d| !d.modified()));

    let tmp = Scratch::new();
    let csv = tmp.file("t.csv", "a,foo\nc,d");
    let mut e = search_ready(&tmp, "", "BAR");
    execute(&mut e, Alt('r'));
    let i = e
        .docs
        .iter()
        .position(|d| d.path.as_ref() == Some(&csv))
        .unwrap();
    e.switch(i);
    t.ok(3166, e.doc().modified() && e.doc().table.is_none());
    // Reach table view in either implementation before checking undo.
    if e.doc().table.is_none() {
        e.update(Alt('t'));
    }
    t.ok(3167, e.doc().table.is_some() && e.doc().modified());
    let live = |e: &Editor| {
        e.docs
            .iter()
            .filter(|d| d.journalable())
            .map(|d| crate::persistence::journal_name(d.path.as_deref(), d.id))
            .collect::<Vec<_>>()
    };
    let before = live(&e);
    e.update(Ctrl('z'));
    t.ok(3168, e.doc().modified());
    t.ok(3169, !before.is_empty() && live(&e) == before);

    let tmp = Scratch::new();
    let path = tmp.0.join("u.csv");
    let fresh = || {
        let mut e = Editor::new(24, 80, Default::default());
        let mut d = Document::new(Buffer::new("a,b\nc,d"), Default::default());
        d.path = Some(path.clone());
        e.loaded(d);
        e
    };
    let mut e = fresh();
    e.update(Ctrl('z'));
    t.ok(3177, !e.doc().modified() && e.doc().table.is_some());
    e.update(Char('X'));
    e.update(Enter);
    e.update(Ctrl('n'));
    let tasks = dispatch(&mut e, false);
    t.eq(
        3170,
        tasks
            .iter()
            .map(|task| task.buffer.line(0))
            .collect::<Vec<_>>(),
        ["X,b"],
    );
    let q = Query {
        root: tmp.0.clone(),
        term: "X".into(),
        ..Default::default()
    };
    run_query(&mut e, q);
    t.eq(
        3171,
        e.panel.files.iter().map(|f| &f.path).collect::<Vec<_>>(),
        [&path],
    );
    saved(&mut e, tasks);
    e.switch(0);
    let clean = !e.doc().modified() && e.doc().table.is_some();
    e.update(Ctrl('z'));
    t.ok(3172, clean && e.doc().modified());
    let edit = || {
        let mut e = fresh();
        e.update(Char('X'));
        e.update(Enter);
        e
    };
    for (id, park) in [(3173, false), (3174, true)] {
        let mut e = edit();
        let tasks = dispatch(&mut e, false);
        if !park {
            t.ok(3175, e.update(Ctrl('s')).is_empty())
        }
        e.update(Char('Y'));
        if park {
            e.update(Ctrl('n'));
        }
        saved(&mut e, tasks);
        e.switch(0);
        let d = e.doc();
        t.ok(
            id,
            d.modified()
                && e.saving.is_none()
                && d.table
                    .as_ref()
                    .is_some_and(|tb| tb.value(&d.buffer, tb.current) == "Y"),
        )
    }
    let mut e = edit();
    let tasks = dispatch(&mut e, true);
    let effs = e.batch_done(
        tasks
            .into_iter()
            .map(|task| (task, Err("test failure".into())))
            .collect(),
    );
    t.ok(
        3176,
        !effs.contains(&Effect::Quit)
            && e.saving.is_none()
            && e.doc().modified()
            && e.dialog.is_some(),
    )
}

fn regex(t: &mut Checks) {
    let tmp = Scratch::new();
    let mut e = project(&tmp, "foo bar\nno\nfizz here");
    run_query(
        &mut e,
        Query {
            term: r"f\w+".into(),
            root: tmp.0.clone(),
            case: true,
            regex: true,
            ..Default::default()
        },
    );
    t.eq(
        3220,
        e.panel
            .files
            .iter()
            .flat_map(|f| &f.hits)
            .map(|h| h.pos.line)
            .collect::<Vec<_>>(),
        [0, 2],
    );
    t.eq(3221, e.panel.total, 2);
    let make = || {
        let mut e = project(&tmp, "val = foo123\nno match\nbar456 x");
        e.update(Key::CtrlShift('f'));
        e.update(Key::Alt('x'));
        e
    };
    let mut e = make();
    t.ok(3223, e.panel.regex);
    let req = begin(&mut e, r"\w+\d+");
    t.ok(3224, matches!(&req[..],[Effect::Search(q)] if q.regex));
    for eff in req {
        if let Effect::Search(q) = eff {
            run_query(&mut e, q)
        }
    }
    t.eq(3225, e.panel.total, 2);
    let mut e = make();
    for eff in begin(&mut e, "a(") {
        if let Effect::Search(q) = eff {
            run_query(&mut e, q)
        }
    }
    t.ok(3226, e.panel.note.contains("Invalid regex"));
    let mut e = project(&tmp, "");
    e.update(Key::Function(4, Mods::default()));
    t.ok(3240, e.panel.visible);
    let mut e = project(&tmp, "");
    e.update(Key::Function(6, Mods::default()));
    t.ok(3241, e.panel.visible && e.panel.replace)
}
