//! Spec.hs journal cases. No global state directory, no sleeps. Bring
//! deadlines forward explicitly and wait for the actual writer notification.
use super::{Journals, delay, read_journal};
use crate::{
    buffer::{Buffer, Pos},
    dialog::Kind,
    document::{Document, Eol, Format, Stamp},
    editor::{Editor, Effect},
    input::Key,
    menu::Action,
    original::{
        Checks, Scratch,
        editor::{editor, keys, load},
        image_view::blank,
    },
    persistence::{Journal, journal_name, picos},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime},
};
fn original_time() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::new(1721890123, 456789000)
}
fn base() -> Journal {
    Journal {
        path: Some("/home/ben/work/x.py".into()),
        mtime: Some(picos(original_time())),
        format: Format::default(),
        readonly: false,
        cursor: Pos::new(412, 7),
        buffer: Buffer::new("alpha\nbeta"),
    }
}
fn encode(j: &Journal) -> String {
    j.header() + &j.buffer.text()
}
fn parsing(t: &mut Checks) {
    let j = base();
    let cr = Format {
        eol: Eol::CrLf,
        bom: true,
        final_newline: false,
    };
    let long = "x".repeat(200000);
    for (i, (j, body)) in [
        (base(), "alpha\nbeta"),
        (
            Journal {
                format: cr,
                ..base()
            },
            "alpha\nbeta",
        ),
        (
            Journal {
                path: None,
                mtime: None,
                ..base()
            },
            "alpha\nbeta",
        ),
        (
            Journal {
                readonly: true,
                ..base()
            },
            "alpha\nbeta",
        ),
        (
            Journal {
                mtime: None,
                ..base()
            },
            "alpha\nbeta",
        ),
        (base(), ""),
        (base(), "a\n"),
        (base(), "\n\n"),
        (base(), "a\rb\r\nc"),
        (base(), long.as_str()),
        (base(), "café あ 💩"),
        (
            Journal {
                path: Some("/tmp/we\nird \"name\".txt".into()),
                ..base()
            },
            "alpha\nbeta",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        // An embedded CR is lossless in the reference journal string.
        // Feed the original bytes even if Buffer::new would normalize them.
        let got = Journal::parse(&(j.header() + body));
        let summary = got.as_ref().map(|d| {
            (
                d.path == j.path,
                d.mtime == j.mtime,
                d.format == j.format,
                d.readonly == j.readonly,
                d.cursor,
                d.buffer.text() == body,
            )
        });
        t.eq(
            3889 + i,
            summary,
            Some((true, true, true, true, j.cursor, true)),
        );
    }
    let bytes = encode(&j);
    let mut recovered = Document::default();
    recovered.recover(Journal::parse(&bytes).unwrap());
    assert_eq!(recovered.cursor, Pos::new(1, 4));
    t.ok(3901, bytes.starts_with("cmedit-journal 1\n"));
    t.eq(3902, Journal::parse(&bytes).and_then(|j| j.mtime), j.mtime);
    t.eq(3903, picos(original_time()), 1_721_890_123_456_789_000_000);
    for (i, s) in [
        &(bytes + "\0"),
        "cmedit-journal 2\neol: lf\n--\nhi\n",
        "hello there\n",
        "cmedit-journal 1\neol: lf\n",
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(3904 + i, Journal::parse(s).is_none())
    }
    let j = Journal::parse("cmedit-journal 1\nfuture-key: 9\neol: cr\n--\nhi");
    t.eq(
        3908,
        j.as_ref().map(|j| j.buffer.text().into_owned()).as_deref(),
        Some("hi"),
    );
    t.eq(3909, j.as_ref().map(|j| j.format.eol), Some(Eol::Cr));
    t.eq(3910, j.as_ref().map(|j| j.format.final_newline), Some(true));
    t.eq(3911, j.map(|j| j.path), Some(None));
    let tmp = Scratch::new();
    let path = tmp.file("malformed.cmj", b"cmedit-journal 1\n--\na\xff\xfeb");
    let parsed = read_journal(&path, 1024)
        .ok()
        .and_then(|s| Journal::parse(&s));
    t.eq(
        3912,
        parsed.map(|j| j.buffer.text().into_owned()).as_deref(),
        Some("a��b"),
    );
    for (i, s) in ["", "a", "a\n", "a\n\n", "a\nb", "\n"]
        .into_iter()
        .enumerate()
    {
        let b = Buffer::new(s);
        let j = Journal {
            buffer: b.clone(),
            ..base()
        };
        t.ok(
            3913 + i,
            Journal::parse(&encode(&j))
                .is_some_and(|d| d.buffer == b && d.buffer.lines() == b.lines()),
        );
    }
    let name = |path: &str| journal_name(Some(Path::new(path)), 0);
    let x = name("/home/ben/work/x.py");
    t.eq(3919, &x, &journal_name(base().path.as_deref(), 7));
    t.ok(3920, name("/a/x.py") != name("/b/x.py"));
    t.ok(3921, x.ends_with(".cmj"));
    t.ok(3922, x.ends_with("-x.py.cmj"));
    t.ok(
        3923,
        name("/tmp/we ird*na/me?.txt")
            .chars()
            .all(|c| c.is_alphanumeric() || ".-_".contains(c)),
    );
    t.eq(3924, journal_name(None, 3), "untitled-3.cmj");
    let tmp = Scratch::new();
    tmp.file("recent", encode(&base()));
    let mut e = editor("");
    let mut js = Journals::default();
    js.scan_in(&mut e, Some(tmp.0.clone()));
    t.ok(3925, js.offers.is_empty() && e.dialog.is_none());
}
fn txt() -> Editor {
    let mut e = editor("");
    load(&mut e, "/w/a.txt", "aaa");
    e
}
fn typed() -> Editor {
    let mut e = txt();
    e.update(Key::Char('x'));
    e
}
fn book(tmp: &Scratch) -> Journals {
    Journals {
        dir: Some(tmp.0.join("journal")),
        ..Default::default()
    }
}
fn offer(e: &mut Editor, tmp: &Scratch, j: &Journal, id: u64) -> Journals {
    let name = journal_name(j.path.as_deref(), id);
    let dir = tmp.0.join("journal");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), encode(j)).unwrap();
    let mut js = Journals::default();
    js.scan_in(e, Some(dir));
    js
}
fn resolve(e: &mut Editor, js: &mut Journals) {
    let effects = e.submit(0);
    for fx in effects {
        if let Effect::Recover(answer) = fx {
            js.resolve(e, answer)
        }
    }
}
fn written(e: &mut Editor, j: &mut Journals, edit_during: bool) {
    j.tick(e).unwrap();
    for lease in j.owned.values_mut() {
        lease.due = Instant::now()
    }
    let (tx, rx) = mpsc::channel();
    j.writer.notify_on_finish(Arc::new(move || {
        let _ = tx.send(());
    }));
    j.tick(e).unwrap();
    if edit_during {
        e.update(Key::Char('z'));
    }
    rx.recv_timeout(Duration::from_secs(10))
        .expect("journal worker");
    j.tick(e).unwrap();
    j.tick(e).unwrap();
}
fn stale_keys(j: &Journals, e: &Editor) -> Vec<u64> {
    e.docs
        .iter()
        .filter(|d| {
            j.owned
                .get(&d.id)
                .is_some_and(|l| l.saved != Some((d.revision, d.format)))
        })
        .map(|d| d.id)
        .collect()
}
fn live(t: &mut Checks) {
    let tmp = Scratch::new();
    let mut j = book(&tmp);
    let mut e = txt();
    j.tick(&e).unwrap();
    t.ok(3941, j.owned.is_empty());
    e.update(Key::Char('x'));
    j.tick(&e).unwrap();
    t.eq(3942, j.owned.len(), 1);
    let a = e.doc().id;
    t.ok(3953, j.owned.contains_key(&a));
    written(&mut e, &mut j, false);
    let filename = j.owned[&a].path.clone();
    t.ok(
        3945,
        filename.exists() && stale_keys(&j, &e).is_empty() && !j.writer.running(),
    );
    e.config.journal = false;
    j.tick(&e).unwrap();
    t.ok(3943, !j.writer.running());
    t.ok(3944, j.owned.is_empty() && !filename.exists());
    e.config.journal = true;
    written(&mut e, &mut j, false);
    e.update(Key::Char('x'));
    j.tick(&e).unwrap();
    t.eq(3946, stale_keys(&j, &e), [a]);
    written(&mut e, &mut j, false);
    load(&mut e, "/w/b.txt", "bbb");
    e.update(Key::Char('x'));
    written(&mut e, &mut j, false);
    e.update(Key::Char('x'));
    j.tick(&e).unwrap();
    t.eq(3947, stale_keys(&j, &e), [e.doc().id]);
    let stamp = Stamp {
        modified: SystemTime::UNIX_EPOCH,
        len: 3,
    };
    for fx in e.save_all(false) {
        if let Effect::Batch(tasks) = fx {
            e.batch_done(tasks.into_iter().map(|p| (p, Ok(stamp))).collect());
        }
    }
    j.tick(&e).unwrap();
    t.ok(3956, j.owned.is_empty());
    for id in [3954, 3955, 3957] {
        let mut e = typed();
        j.tick(&e).unwrap();
        match id {
            3954 => {
                e.saved("/w/a.txt".into(), stamp);
            }
            3955 => {
                e.update(Key::Ctrl('w'));
                e.submit(1);
            }
            _ => {
                e.update(Key::Ctrl('z'));
            }
        }
        j.tick(&e).unwrap();
        t.ok(id, !j.owned.contains_key(&a));
    }
    let mut e = editor("");
    load(&mut e, "/w/t.csv", "a,b\n1,2");
    e.update(Key::Char('Z'));
    let mut j = book(&tmp);
    j.tick(&e).unwrap();
    t.eq(3948, j.owned.len(), 1);
    written(&mut e, &mut j, false);
    let s = fs::read_to_string(&j.owned[&e.doc().id].path).unwrap();
    t.ok(
        3949,
        Journal::parse(&s).is_some_and(|v| v.buffer.text().contains('Z')),
    );
    let mut e = typed();
    e.doc_mut().image = Some(blank(1, 1, "png").into());
    t.ok(3950, !e.doc().journalable());
    let mut e = editor("");
    e.action(Action::Manual);
    e.doc_mut().format.bom = true;
    t.ok(3951, !e.doc().journalable());
    let mut e = editor("");
    let mut d = Document::reader(crate::formats::Reader::new(
        crate::formats::Kind::Zip,
        vec![crate::formats::Section::text("", "listing")],
    ));
    d.path = Some("/w/x.zip".into());
    e.loaded(d);
    e.doc_mut().format.bom = true;
    t.ok(3952, !e.doc().journalable());
    let mut e = editor("");
    keys(&mut e, [Key::Char('x'), Key::Ctrl('n'), Key::Char('x')]);
    let mut j = book(&tmp);
    j.tick(&e).unwrap();
    let names = j
        .owned
        .values()
        .map(|v| &v.path)
        .collect::<std::collections::BTreeSet<_>>();
    t.eq(3958, names.len(), 2);
    let tmp = Scratch::new();
    let mut j = book(&tmp);
    fs::create_dir(j.dir.as_ref().unwrap()).unwrap();
    let kept = j.dir.as_ref().unwrap().join("untitled-9.cmj");
    fs::write(&kept, b"keep").unwrap();
    let mut e = editor("");
    e.doc_mut().id = 9;
    e.update(Key::Char('x'));
    j.tick(&e).unwrap();
    t.ok(
        3959,
        j.owned[&9].path != kept && fs::read(&kept).unwrap() == b"keep",
    );
}
fn timing(t: &mut Checks) {
    const MB: u64 = 1024 * 1024;
    let sizes = [0, 1, 100, MB, 4 * MB, 10 * MB, 40 * MB, 100 * MB, 1000 * MB];
    let us = |n| delay(n).as_micros();
    t.eq(3960, us(0), 2_000_000);
    t.ok(
        3961,
        [0, 1, 1000, 100 * 1024, MB, 2 * MB, 4 * MB]
            .into_iter()
            .all(|n| us(n) == 2_000_000),
    );
    t.ok(3962, sizes.windows(2).all(|p| us(p[0]) <= us(p[1])));
    t.ok(
        3963,
        sizes
            .into_iter()
            .chain([u64::MAX / 2, u64::MAX])
            .all(|n| (2_000_000..=30_000_000).contains(&us(n))),
    );
    t.ok(
        3964,
        [u64::MAX, 1000 * MB]
            .into_iter()
            .all(|n| us(n) == 30_000_000),
    );
    t.ok(3965, (18_000_000..=22_000_000).contains(&us(40 * MB)));
    t.ok(
        3966,
        [5, 10, 40, 60]
            .into_iter()
            .map(|n| n * MB)
            .all(|n| us(n) == 30_000_000 || n as u128 * 1_000_000 / us(n) <= 2 * MB as u128),
    );
    t.ok(
        3967,
        100 * MB as u128 * 1_000_000 / us(100 * MB) < 4 * MB as u128,
    );
    let tmp = Scratch::new();
    let mut j = book(&tmp);
    let mut e = editor("");
    let big = "abcdefghij\n".repeat(100000);
    load(&mut e, "/w/big.txt", &big);
    j.tick(&e).unwrap();
    t.ok(3968, j.owned.is_empty());
    e.update(Key::Char('x'));
    written(&mut e, &mut j, true);
    // Rust schedules one document at a time. Sum the same byte counts
    // over the outstanding revisions for the pass-size assertions.
    let pending = |js: &Journals, e: &Editor| {
        stale_keys(js, e)
            .into_iter()
            .filter_map(|id| e.docs.iter().find(|d| d.id == id))
            .map(|d| d.source_document().buffer.bytes() as u64)
            .sum::<u64>()
    };
    let n = pending(&j, &e);
    t.ok(3969, n > 1_000_000 && n < 1_300_000);
    t.eq(3970, us(n), 2_000_000);
    t.eq(3973, stale_keys(&j, &e), [e.doc().id]);
    written(&mut e, &mut j, false);
    t.ok(3974, stale_keys(&j, &e).is_empty());
    load(&mut e, "/w/big2.txt", &big);
    e.update(Key::Char('x'));
    e.switch(0);
    e.update(Key::Char('x'));
    j.tick(&e).unwrap();
    t.ok(3972, pending(&j, &e) >= 2 * n - 4);
    // Ignore a completed preparation for a document no longer owned.
    let orphan = tmp.0.join("no-such.cmj");
    let prepared = super::Prepared {
        id: u64::MAX,
        generation: 99,
        revision: (99, Format::default()),
        result: super::prepare(&orphan, &base(), None),
    };
    let (tx, rx) = mpsc::channel();
    j.writer.notify_on_finish(Arc::new(move || {
        let _ = tx.send(());
    }));
    j.writer.start(move |_, out| {
        let _ = out.send(prepared);
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let before = stale_keys(&j, &e);
    j.tick(&e).unwrap();
    t.ok(
        3975,
        !before.is_empty() && stale_keys(&j, &e) == before && !orphan.exists(),
    );
    e.config.journal = false;
    j.tick(&e).unwrap();
    t.ok(3971, j.owned.is_empty() && !j.writer.running());
}
pub(crate) fn run(t: &mut Checks) {
    parsing(t);
    live(t);
    timing(t);
    recoveries(t);
    classification(t);
    untitled_numbers(t);
}

const RESTORED: &str = "recovered\ntext";
fn saved(path: Option<PathBuf>) -> Journal {
    Journal {
        path,
        mtime: Some(500_000_000_000_000),
        format: Format {
            bom: true,
            eol: Eol::CrLf,
            final_newline: false,
        },
        readonly: false,
        cursor: Pos::new(1, 2),
        buffer: Buffer::new(RESTORED),
    }
}
fn on_disk(tmp: &Scratch, name: &str, seconds: u64, content: &str) -> PathBuf {
    let path = tmp.file(name, content);
    let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
    path.canonicalize().unwrap()
}
fn owns(js: &Journals, e: &Editor, name: &str) -> bool {
    js.owned
        .get(&e.doc().id)
        .is_some_and(|l| l.path.file_name() == Some(name.as_ref()))
}
fn recoveries(t: &mut Checks) {
    let tmp = Scratch::new();
    let mut e = editor("");
    let path = on_disk(&tmp, "a.txt", 200, "on disk\n");
    let name = journal_name(Some(&path), 0);
    let mut js = offer(&mut e, &tmp, &saved(Some(path.clone())), 0);
    let d = e.dialog.as_ref();
    t.ok(3976, d.is_some_and(|d| d.kind == Kind::Recovery));
    t.eq(
        3977,
        d.map(|d| d.buttons.iter().map(|b| b.as_str()).collect::<Vec<_>>()),
        Some(vec!["Recover", "Discard", "Keep for later"]),
    );
    t.ok(
        3978,
        d.is_some_and(|d| d.message.contains("a.txt") && d.message.contains("changed on disk")),
    );
    resolve(&mut e, &mut js);
    let doc = e.doc();
    t.eq(3979, doc.buffer.text().as_ref(), RESTORED);
    t.ok(3980, doc.modified());
    t.ok(3981, doc.path.as_ref() == Some(&path));
    t.eq(3982, doc.format.eol, Eol::CrLf);
    t.ok(3983, doc.format.bom);
    t.ok(3984, !doc.format.final_newline);
    t.eq(3985, doc.cursor, Pos::new(1, 2));
    t.eq(
        3986,
        doc.stamp.map(|s| picos(s.modified)),
        Some(500_000_000_000_000),
    );
    t.ok(3987, doc.disk_changed);
    t.ok(3988, e.dialog.is_none() && js.offers.is_empty());
    t.ok(3989, owns(&js, &e, &name));
    js.tick(&e).unwrap();
    t.ok(3990, stale_keys(&js, &e).is_empty() && !js.writer.running());
    e.update(Key::Char('x'));
    t.ok(
        3991,
        owns(&js, &e, &name) && stale_keys(&js, &e) == [e.doc().id],
    );
    let tmp = Scratch::new();
    let mut e = editor("");
    let mut js = offer(&mut e, &tmp, &saved(None), 4);
    resolve(&mut e, &mut js);
    t.ok(3992, e.doc().path.is_none() && e.doc().modified());
    t.ok(3993, owns(&js, &e, "untitled-4.cmj"));
    t.ok(3935, e.doc().path.is_none());
    let tmp = Scratch::new();
    let mut e = editor("");
    let p = on_disk(&tmp, "a.txt", 500, "on disk\n");
    crate::app::load(&mut e, &p);
    let mut js = offer(&mut e, &tmp, &saved(Some(p.clone())), 0);
    resolve(&mut e, &mut js);
    t.eq(3994, e.docs.len(), 1);
    t.eq(3995, e.doc().buffer.text().as_ref(), RESTORED);
    t.ok(3933, e.doc().path.as_ref() == Some(&p) && !e.doc().readonly);
    let tmp = Scratch::new();
    let mut e = editor("");
    let p = on_disk(&tmp, "a.txt", 500, "on disk\n");
    let mut data = saved(Some(p));
    data.readonly = true;
    let mut js = offer(&mut e, &tmp, &data, 0);
    let offered = e.dialog.is_some();
    resolve(&mut e, &mut js);
    t.ok(3934, e.doc().path.is_none() || e.doc().readonly);
    t.ok(
        3996,
        offered && (e.doc().path.is_none() || e.doc().readonly),
    );
    for undo in [true, false] {
        let tmp = Scratch::new();
        let mut e = editor("");
        let p = on_disk(&tmp, "a.csv", 200, "a,b\nc,d\n");
        let name = journal_name(Some(&p), 0);
        let mut data = saved(Some(p.clone()));
        data.buffer = Buffer::new("a,b\nc,RECOVERED");
        let mut js = offer(&mut e, &tmp, &data, 0);
        resolve(&mut e, &mut js);
        if undo {
            t.ok(
                3997,
                e.doc().table.is_some() && e.doc().buffer.text() == "a,b\nc,RECOVERED",
            );
            t.ok(3998, e.doc().modified());
            t.ok(
                3999,
                e.doc().table.is_some()
                    && e.doc().modified()
                    && e.doc().saved_buffer() != &e.doc().buffer,
            );
            e.update(Key::Ctrl('z'));
            js.tick(&e).unwrap();
            t.ok(4000, e.doc().modified());
            t.ok(4001, owns(&js, &e, &name));
        } else {
            keys(&mut e, [Key::Char('q'), Key::Ctrl('z')]);
            js.tick(&e).unwrap();
            t.ok(4002, e.doc().modified());
            t.ok(4003, owns(&js, &e, &name));
            e.doc_mut().mark_saved();
            t.ok(4004, e.doc().table.is_some() && !e.doc().modified());
        }
    }
    // Recovering another document must park the inactive JPEG (#3324).
    let tmp = Scratch::new();
    let mut e = editor("");
    crate::original::image_view::kitty(&mut e, "WezTerm");
    e.doc_mut().path = Some(tmp.0.join("p2.jpg"));
    e.doc_mut().image = Some(blank(1200, 1000, "JPEG").into());
    e.doc_mut().track_photo((2400, 2000), 2).unwrap();
    for _ in 0..12 {
        e.update(Key::Char('+'));
    }
    e.refined(1, Ok(blank(2400, 2000, "JPEG")));
    let full = e.doc().image.as_ref().unwrap().width == 2400;
    let p = tmp.0.join("r.txt");
    let mut j = saved(Some(p.clone()));
    j.mtime = None;
    j.buffer = Buffer::new("x");
    let mut js = offer(&mut e, &tmp, &j, 0);
    resolve(&mut e, &mut js);
    t.ok(
        3324,
        full && e.doc().path.as_ref() == Some(&p)
            && e.docs
                .iter()
                .filter_map(|d| Some((d.photo.as_ref()?.den, d.image.as_ref()?.width)))
                .collect::<Vec<_>>()
                == [(2, 1200)],
    );
}

// Rust performs the write-back decision during resolve, with no separate
// verdict enum. Observe the retained target and the user's warning.
fn classification(t: &mut Checks) {
    let mut caveats = [false; 2];
    for (id, untitled, baseline, disk) in [
        (3926, true, false, Some(200)),
        (3927, true, false, None),
        (3928, false, true, Some(500)),
        (3929, false, true, Some(200)),
        (3930, false, true, None),
        (3931, false, false, None),
        (3932, false, false, Some(200)),
    ] {
        let tmp = Scratch::new();
        let path = disk.map_or_else(
            || tmp.0.join("source.txt"),
            |n| on_disk(&tmp, "source.txt", n, "on disk\n"),
        );
        let mut j = saved((!untitled).then_some(path.clone()));
        if !baseline {
            j.mtime = None;
        }
        let mut e = editor("");
        let mut js = offer(&mut e, &tmp, &j, 0);
        let note = e.dialog.as_ref().unwrap().message.to_lowercase();
        resolve(&mut e, &mut js);
        let changed = note.contains("changed") || e.doc().disk_changed;
        let missing = note.contains("missing") || note.contains("gone");
        let named = e.doc().path.as_ref() == Some(&path);
        t.ok(
            id,
            match id {
                3926 | 3927 => e.doc().path.is_none() && !changed && !missing,
                3928 | 3931 => named && !changed && !missing,
                3930 => missing,
                _ => changed,
            },
        );
        if id == 3928 {
            t.ok(3936, !note.contains("changed") && !note.contains("missing"));
        }
        if id == 3929 {
            caveats[0] = changed
        }
        if id == 3930 {
            caveats[1] = missing
        }
    }
    t.ok(3937, caveats == [true, true]);
}

// Rust adopts a journal under an editor document ID. Go through startup
// recovery, rather than parsing a generated name inside the test itself.
fn untitled_numbers(t: &mut Checks) {
    let adopted = |name: &str, j: Journal| {
        let tmp = Scratch::new();
        tmp.file(name, encode(&j));
        let mut e = editor("");
        let mut js = Journals::default();
        js.scan_in(&mut e, Some(tmp.0.clone()));
        if js.offers.first().is_none_or(|o| o.data.path.is_some()) {
            return None;
        }
        resolve(&mut e, &mut js);
        js.owned.keys().next().copied()
    };
    t.eq(3938, adopted(&journal_name(None, 7), saved(None)), Some(7));
    let path = Path::new("/a/x.py");
    t.eq(
        3939,
        adopted(&journal_name(Some(path), 7), saved(Some(path.to_owned()))),
        None,
    );
    t.eq(3940, adopted("untitled-3.txt", saved(None)), None);
}
