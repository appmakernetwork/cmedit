//! Spec.hs sessions use the actual store, private temp config and cache
//! directories, and real file stamps. Other tests' environment is untouched.
use super::{
    Store, atomic, changed_files, config_dir, read_session, session_path, sessions, snapshot_dir,
    write_snapshots,
};
use crate::{
    browser::Target,
    buffer::{Buffer, Pos},
    config::Config,
    document::Stamp,
    editor::Editor,
    input::Key,
    menu::Action,
    original::{
        Checks, Scratch,
        editor::{editor, keys, load},
    },
    persistence::{Journal, Session, SessionFile, journal_name, picos},
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

thread_local! {static STATE:RefCell<Option<PathBuf>>=const { RefCell::new(None) };}
pub(super) fn state(kind: &str) -> Option<PathBuf> {
    STATE.with_borrow(|p| p.as_ref().map(|p| p.join(kind)))
}
pub(crate) struct Isolation {
    _tmp: Scratch,
    previous: Option<PathBuf>,
}
pub(crate) fn isolate() -> Isolation {
    let tmp = Scratch::new();
    let previous = STATE.replace(Some(tmp.0.clone()));
    Isolation {
        _tmp: tmp,
        previous,
    }
}
impl Drop for Isolation {
    fn drop(&mut self) {
        STATE.set(self.previous.take());
    }
}
fn sf(path: &str, line: usize, col: usize, mtime: Option<i128>) -> SessionFile {
    SessionFile {
        path: path.into(),
        cursor: Pos::new(line, col),
        mtime,
    }
}
fn session(folder: Option<&str>, files: Vec<SessionFile>, active: usize, closed: i128) -> Session {
    Session {
        folder: folder.map(PathBuf::from),
        files,
        active,
        closed,
    }
}
fn parsing(t: &mut Checks) {
    let s = session(
        Some("/home/ben/my work"),
        vec![
            sf("/w/a.txt", 0, 0, Some(1753659000000000000000)),
            sf("/w/b:c:d.txt", 11, 4, None),
            sf("/w/spaced name.md", 3, 7, Some(1)),
        ],
        1,
        1753660000000000000000,
    );
    let mut no_times = s.clone();
    for f in &mut no_times.files {
        f.mtime = None
    }
    for (i, v) in [
        s.clone(),
        Session {
            folder: None,
            ..s.clone()
        },
        Session {
            closed: 0,
            ..s.clone()
        },
        no_times,
        session(Some("/w"), vec![], 0, 7),
        Session::default(),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(4005 + i, Session::parse(&v.encode()), Some(v));
    }
    t.ok(4011, s.encode().starts_with("cmedit-session 2\n"));
    t.eq(4012, s.encode().split_whitespace().nth(1), Some("2"));
    for (i, bad) in [
        "cmedit-session 3\nactive: 0\n1:1:-:/w/a.txt\n",
        "1:1:/w/a.txt\n",
        "",
        "\0\x01 not a session at all\n",
    ]
    .into_iter()
    .enumerate()
    {
        t.ok(4013 + i, Session::parse(bad).is_none())
    }
    let read = |v, s: &str| Session::parse(&format!("cmedit-session {v}\n{s}")).unwrap();
    t.eq(
        4017,
        read(2, "1:1:-:/w/a.txt\n12:3").files,
        [sf("/w/a.txt", 0, 0, None)],
    );
    t.eq(4018, read(2, "active: 99\n1:1:-:/w/a.txt\n").active, 99);
    t.eq(
        4019,
        read(2, "3:9:42:/w/a:b:c.txt\n").files,
        [sf("/w/a:b:c.txt", 2, 8, Some(42))],
    );
    t.eq(
        4020,
        read(1, "3:9:/w/a:b:c.txt\n").files,
        [sf("/w/a:b:c.txt", 2, 8, None)],
    );
    t.eq(
        4021,
        read(2, "1:2:3:/a:b").files,
        [sf("/a:b", 0, 1, Some(3))],
    );
    t.ok(
        4022,
        read(2, "1:2:/a").files.is_empty() && read(1, "1:2:").files.is_empty(),
    );
    t.eq(4023,read(1,"folder: /home/ben/work/cmedit\nactive: 2\n12:4:/w/App.hs\n1:1:/w/new.md\n340:18:/w/Editor.hs\n"),
        session(Some("/home/ben/work/cmedit"),vec![sf("/w/App.hs",11,3,None),sf("/w/new.md",0,0,None),sf("/w/Editor.hs",339,17,None)],2,0));
    t.eq(4024, read(1, "1:1:/w/a\n").closed, 0);
    t.eq(4025,Session::parse("cmedit-session 1\r\nfolder: /w\r\nactive: 1\r\n1:1:/w/a.txt\r\n\r\nlayout: split\r\n12:5:/w/b.txt\r\n"),Some(session(Some("/w"),vec![sf("/w/a.txt",0,0,None),sf("/w/b.txt",11,4,None)],1,0)));
    t.eq(4026, read(1, "1:1:/w/a.txt\n").active, 0);
    t.eq(4027, read(1, "folder:\n").folder, None);
}
fn restore(t: &mut Checks) {
    let plan = |exists: &[bool], active| {
        let tmp = Scratch::new();
        let mut files = vec![];
        for (i, name) in ["a", "b", "c"].into_iter().enumerate() {
            if exists.get(i) == Some(&true) {
                tmp.file(name, "first\nsecond\nthird\n");
            }
            files.push(SessionFile {
                path: tmp.0.join(name),
                cursor: Pos::start(i),
                mtime: None,
            });
        }
        let mut e = editor("");
        Store::default().restore(&mut e, session(None, files, active, 0));
        let names = e
            .docs
            .iter()
            .filter(|d| d.path.is_some())
            .map(|d| d.name())
            .collect::<Vec<_>>();
        (names, e.active, e.status)
    };
    let all = [true; 3];
    let abc = plan(&all, 2);
    t.eq(4028, abc.0, ["a", "b", "c"]);
    t.eq(4029, abc.1, 2);
    let ac = plan(&[true, false, true], 2);
    t.eq(4030, ac.0, ["a", "c"]);
    t.eq(4031, ac.1, 1);
    t.eq(4032, plan(&[false, false, true], 2).1, 0);
    t.eq(4033, plan(&[true, false, true], 1).1, 1);
    t.eq(4034, plan(&[true, false, false], 2).1, 0);
    t.eq(4035, plan(&all, 99).1, 2);
    t.ok(4036, ac.2.contains("2 of 3"));
    let empty = plan(&[false; 3], 2);
    t.ok(4037, empty.0.is_empty() && empty.1 == 0);
    t.eq(4038, plan(&[true], 2).0, ["a"]);
    let tmp = Scratch::new();
    let a = tmp.file("long.txt", "one\ntwo\nthree\n");
    let b = tmp.file("other.txt", "x");
    let open = |cursor: Pos, other: bool| {
        let mut files = vec![SessionFile {
            path: a.clone(),
            cursor,
            mtime: None,
        }];
        if other {
            files.push(SessionFile {
                path: b.clone(),
                cursor: Pos::default(),
                mtime: None,
            });
        }
        let mut e = editor("");
        Store::default().restore(&mut e, session(None, files, usize::from(other), 0));
        e
    };
    t.eq(
        4054,
        open(Pos::new(2, 3), false).doc().cursor,
        Pos::new(2, 3),
    );
    t.eq(
        4055,
        open(Pos::new(900, 900), false).doc().cursor,
        Pos::new(2, 5),
    );
    let mut e = open(Pos::new(1, 1), true);
    t.ok(4056, e.active == 1 && e.docs[0].cursor == Pos::new(1, 1));
    let before = e.docs.iter().map(|d| d.cursor).collect::<Vec<_>>();
    Store::default().restore(
        &mut e,
        session(
            None,
            vec![SessionFile {
                path: tmp.0.join("nope.txt"),
                cursor: Pos::new(1, 1),
                mtime: None,
            }],
            0,
            0,
        ),
    );
    t.eq(
        4057,
        e.docs.iter().map(|d| d.cursor).collect::<Vec<_>>(),
        before,
    );
}
fn persist(t: &mut Checks) {
    let _state = isolate();
    let mut e = editor("");
    load(&mut e, "/w/a.txt", "aaa");
    let mut store = Store::default();
    store.persist(&e, false).unwrap();
    let first = store.last.clone();
    load(&mut e, "/w/b.txt", "bbb\nbbb");
    store.persist(&e, false).unwrap();
    let sab = store.last.as_ref().unwrap().clone();
    let expected = [sf("/w/a.txt", 0, 0, None), sf("/w/b.txt", 0, 0, None)];
    let paths = |s: &Session| s.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>();
    t.eq(4039, &sab.files, &expected);
    t.eq(4040, sab.active, 1);
    let pure = Store::default().capture(&e, false, |d| d.cursor).unwrap();
    t.eq(4044, pure.closed, 0);
    t.ok(4045, sab.files.iter().all(|f| f.mtime.is_none()));
    t.ok(4049, first.is_some_and(|s| paths(&s) != paths(&sab)));
    e.doc_mut().cursor = Pos::new(1, 2);
    store.persist(&e, false).unwrap();
    t.eq(4048, store.last.as_ref(), Some(&sab));
    store.persist(&e, true).unwrap();
    t.eq(
        4047,
        &store.last.as_ref().unwrap().files,
        &[sf("/w/a.txt", 0, 0, None), sf("/w/b.txt", 1, 2, None)],
    );
    e.switch(0);
    store.persist(&e, false).unwrap();
    t.ok(4050, store.last.as_ref().unwrap().active != sab.active);
    e.switch(1);
    e.update(Key::Ctrl('n'));
    store.persist(&e, false).unwrap();
    let u = store.last.as_ref().unwrap();
    t.eq(4041, paths(u), paths(&sab));
    t.eq(4042, u.active, 1);
    e.update(Key::Ctrl('w'));
    e.action(Action::Manual);
    store.persist(&e, false).unwrap();
    t.eq(4043, paths(store.last.as_ref().unwrap()), paths(&sab));
    e.switch(1);
    e.listed(Target::Explorer, "/w".into(), vec![], true);
    store.persist(&e, false).unwrap();
    let ws = store.last.as_ref().unwrap();
    t.eq(4046, ws.folder.as_deref(), Some(Path::new("/w")));
    let dest = session_path(&config_dir().unwrap(), ws.folder.as_deref());
    let disk = read_session(&dest).unwrap();
    t.ok(
        4051,
        disk.folder == ws.folder && paths(&disk) == paths(ws) && disk.active == ws.active,
    );
    let mut c = Config::default();
    t.ok(4061, !c.restore);
    let warnings = c.apply("restore-session = on\n");
    t.ok(4058, c.restore);
    t.ok(4059, warnings.is_empty());
    let mut d = Config::default();
    d.apply(&crate::settings::rewrite("", &c));
    t.eq(4060, d, c);
}
pub(crate) fn run(t: &mut Checks) {
    parsing(t);
    restore(t);
    persist(t);
    history(t);
    names(t);
    menus(t);
    snapshots(t);
    installed(t);
    reading_limits(t);
    cursor_reads(t);
    legacy_recents(t);
}

fn history(t: &mut Checks) {
    let _scope = isolate();
    let cfg = config_dir().unwrap();
    let read = |text: &str| {
        atomic(&cfg.join("recent"), text.as_bytes()).unwrap();
        let mut e = editor("");
        Store::default().start(&mut e, false);
        e
    };
    let e = read("12:5:/tmp/a.txt\n1:1:/tmp/b.hs\nbroken line\n0:0:\n3:9:/tmp/with:colon.txt\n");
    t.eq(3388, e.recents.len(), 3);
    t.eq(
        3390,
        e.recents.get(2).map(|p| p.as_path()),
        Some(Path::new("/tmp/with:colon.txt")),
    );
    // The reference recent format stores 1-based row and column with the
    // path. Exercise the complete startup and open path with a private file.
    let temp = Scratch::new();
    let long = "line here\n".repeat(30);
    let path = temp.file("a.txt", &long);
    for (id, contents, line, col, expected) in [
        (3389, long.as_str(), 12, 5, Pos::new(11, 4)),
        (3397, long.as_str(), 10, 2, Pos::new(9, 1)),
        (3399, "one\ntwo", 10, 2, Pos::new(1, 1)),
    ] {
        fs::write(&path, contents).unwrap();
        let mut recent = read(&format!("{line}:{col}:{}\n", path.display()));
        let named = recent.recents.front() == Some(&path);
        crate::app::load(&mut recent, &path);
        t.ok(id, named && recent.doc().cursor == expected)
    }
    let restart = |e: &Editor| {
        Store::default().persist(e, true).unwrap();
        let mut next = editor("");
        Store::default().start(&mut next, false);
        next
    };
    let roundtrip = |items: &[(&str, usize, usize)]| {
        let mut original = editor("");
        for &(name, line, col) in items.iter().rev() {
            let file = temp.file(name, &long);
            crate::app::load(&mut original, &file);
            original.doc_mut().cursor = Pos::new(line, col);
        }
        let mut next = restart(&original);
        next.recents == original.recents
            && items.iter().all(|&(name, line, col)| {
                crate::app::load(&mut next, &temp.0.join(name));
                next.doc().cursor == Pos::new(line, col)
            })
    };
    t.ok(
        3391,
        roundtrip(&[("a.txt", 11, 4), ("b.hs", 0, 0), ("with:colon.txt", 2, 8)]),
    );
    t.ok(3393, roundtrip(&[("trail ", 0, 0), ("tab\t", 2, 3)]));
    let many = (1..=200)
        .map(|i| format!("1:1:/f{i}\n"))
        .collect::<String>();
    t.eq(3394, read(&many).recents.len(), 50);
    fs::write(&path, &long).unwrap();
    let mut e = editor("");
    crate::app::load(&mut e, &path);
    e.doc_mut().cursor = Pos::new(9, 1);
    let mut next = restart(&e);
    crate::app::load(&mut next, &path);
    t.eq(3404, next.doc().cursor.line, e.doc().cursor.line);
    e.update(Key::Ctrl('w'));
    let mut next = restart(&e);
    crate::app::load(&mut next, &path);
    t.eq(3400, next.doc().cursor, Pos::new(9, 1));
    e.search.find_history = ["multi\nline".into(), "plain".into()].into();
    e.search.replace_history = ["repl one".into()].into();
    let r = restart(&e);
    t.eq(
        3552,
        (r.search.find_history, r.search.replace_history),
        (e.search.find_history, e.search.replace_history),
    );
}
fn names(t: &mut Checks) {
    let _scope = isolate();
    let cfg = config_dir().unwrap();
    let name = |p: &str| session_path(&cfg, Some(Path::new(p)));
    let path = name("/home/ben/work/cmedit");
    let file = path.file_name().unwrap().to_str().unwrap();
    t.ok(
        4062,
        file.strip_suffix("-cmedit.session")
            .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit())),
    );
    t.ok(
        4063,
        name("/home/ben/work/api") != name("/home/ben/other/api"),
    );
    t.ok(4064, name("/w/x") == name("/w/x"));
    let key = |folder| {
        snapshot_dir(&session(folder, vec![], 0, 0))
            .unwrap()
            .file_name()
            .unwrap()
            .to_owned()
    };
    t.eq(4065, key(None), "no-folder");
    t.eq(
        4066,
        name("/w/x").file_stem(),
        Some(key(Some("/w/x")).as_os_str()),
    );
    let dir = cfg.join("sessions");
    for file in ["abc.session", "abc.txt", ".session"] {
        atomic(&dir.join(file), b"cmedit-session 2\n").unwrap();
    }
    t.eq(
        4067,
        sessions(&cfg)
            .into_iter()
            .map(|(p, _)| p.file_name().unwrap().to_owned())
            .collect::<Vec<_>>(),
        ["abc.session"],
    );
    for (i, (home, path, want)) in [
        ("/home/ben", "/home/ben/work/website", "~/work/website"),
        ("/home/ben", "/home/ben", "~"),
        ("/home/ben/", "/home/ben/work", "~/work"),
        ("/home/ben", "/home/benjamin/site", "/home/benjamin/site"),
        ("/home/ben", "/srv/data", "/srv/data"),
        ("", "/srv/data", "/srv/data"),
    ]
    .into_iter()
    .enumerate()
    {
        // Location fields append the directory separator for editing.
        let s = crate::folder::location::display(Path::new(path), Some(Path::new(home)));
        t.eq(4072 + i, s.trim_end_matches('/'), want);
    }
}
fn offer(items: &[(Option<&str>, i128, usize)], live: Option<&str>) -> Editor {
    let _scope = isolate();
    let cfg = config_dir().unwrap();
    for (i, &(dir, when, n)) in items.iter().enumerate() {
        let files = (0..n).map(|k| sf(&format!("/w/{k}"), 0, 0, None)).collect();
        let path = if dir.is_none() {
            cfg.join("session")
        } else {
            cfg.join("sessions").join(format!("{i}.session"))
        };
        let s = session(dir, files, 0, when);
        let text = if when == 0 {
            s.encode()
                .replace("cmedit-session 2", "cmedit-session 1")
                .replace(":-:/", ":/")
        } else {
            s.encode()
        };
        atomic(&path, text.as_bytes()).unwrap()
    }
    let mut e = editor("");
    if let Some(root) = live {
        e.listed(Target::Explorer, root.into(), vec![], true);
    }
    Store::default().start(&mut e, false);
    e
}
fn menus(t: &mut Checks) {
    let a = (Some("/w/api"), 200, 3);
    let b = (Some("/w/website"), 900, 6);
    let c = (None, 100, 1);
    let old = (Some("/w/old"), 0, 2);
    let newest = |items: &[(Option<&str>, i128, usize)]| {
        let _scope = isolate();
        let cfg = config_dir().unwrap();
        for (i, (folder, closed, n)) in items.iter().enumerate() {
            let session = session(
                *folder,
                (0..*n).map(|_| sf("/w/a", 0, 0, None)).collect(),
                0,
                *closed,
            );
            let text = if *closed == 0 {
                format!("cmedit-session 1\nfolder: {}\n1:1:/w/a\n", folder.unwrap())
            } else {
                session.encode()
            };
            atomic(
                &cfg.join("sessions").join(format!("{i}.session")),
                text.as_bytes(),
            )
            .unwrap();
        }
        sessions(&cfg)
            .into_iter()
            .next()
            .map(|(_, v)| (v.folder, v.files.len(), v.closed))
    };
    t.eq(
        4068,
        newest(&[a, b, c]).and_then(|s| s.0),
        Some("/w/website".into()),
    );
    t.eq(4069, newest(&[old, c]).map(|s| s.0), Some(None));
    t.eq(
        4070,
        newest(&[old]).and_then(|s| s.0),
        Some("/w/old".into()),
    );
    t.ok(4071, newest(&[]).is_none());
    t.eq(
        4078,
        newest(&[(Some("/w"), 5, 1)]),
        Some((Some("/w".into()), 1, 5)),
    );
    let labels = |e: &Editor| {
        e.sessions
            .iter()
            .map(|(_, l)| l.split(" (").next().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let mut e = offer(&[a, b, c], None);
    t.eq(4079, labels(&e), ["website", "api"]);
    let dirs = (1..=9).map(|i| format!("/w/{i}")).collect::<Vec<_>>();
    let nine = dirs
        .iter()
        .enumerate()
        .map(|(i, s)| (Some(s.as_str()), (i + 1) as i128, i + 1))
        .collect::<Vec<_>>();
    t.eq(4080, offer(&nine, None).sessions.len(), 4);
    t.eq(4081, labels(&offer(&[a, b, c], b.0)), ["api"]);
    t.eq(
        4082,
        labels(&offer(&[a, b, c], Some("/w/elsewhere"))),
        ["website", "api"],
    );
    let dup = offer(&[(a.0, 50, 9), (a.0, 800, 4)], None);
    t.ok(
        4083,
        dup.sessions.len() == 1 && dup.sessions[0].1.contains("(4 "),
    );
    let label = |ed: &Editor| ed.sessions.first().map(|s| s.1.clone()).unwrap_or_default();
    t.eq(4084, label(&e), "website (6 files)");
    t.eq(4085, label(&offer(&[(a.0, 1, 1)], None)), "api (1 file)");
    t.eq(
        4086,
        // The label is tested independently: folderless sessions have
        // no project to reopen and are omitted from the File menu.
        super::session_label(None, 1),
        "(no folder) (1 file)",
    );
    let long = format!("/w/{}", "x".repeat(90));
    let l = label(&offer(&[(Some(&long), 1, 2)], None));
    t.ok(4087, l.chars().count() <= 44 && l.starts_with('…'));
    let restored = |e: &Editor| {
        e.menu_items(0)
            .into_iter()
            .filter_map(|i| match i.action {
                Action::Restore(path) => Some((path, i.label)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    t.eq(4088, restored(&e), e.sessions.clone());
    e.recents.push_back("/w/r1.txt".into());
    let m = e.menu_items(0);
    let order = m
        .iter()
        .filter_map(|it| match it.action {
            Action::Restore(_) => Some(0),
            Action::Recent(_) => Some(1),
            Action::Key(Key::Ctrl(',')) => Some(2),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(4089, order, [0, 0, 1, 2]);
    t.ok(4090, restored(&editor("")).is_empty());
    let menu = |e: &Editor| {
        e.menu_items(0)
            .into_iter()
            .map(|i| (i.label, i.action))
            .collect::<Vec<_>>()
    };
    let current = Some("/w/current");
    t.eq(
        4091,
        menu(&offer(&[c], current)),
        menu(&offer(&[], current)),
    );
    let mnemonic = |names: &[&str]| {
        let mut e = editor("");
        e.recents = (1..=6)
            .map(|i| PathBuf::from(format!("/w/r{i}.txt")))
            .collect();
        e.sessions = names
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("/cfg/{i}").into(), format!("{s} (2 files)")))
            .collect();
        e
    };
    let initials = |e: &Editor| {
        e.menu_items(0)
            .iter()
            .filter(|i| matches!(i.action, Action::Restore(_)))
            .map(|i| i.mnemonic)
            .collect::<Vec<_>>()
    };
    for (id, s, want) in [
        (4092, "website", Some('w')),
        (4093, "cmedit", None),
        (4094, "2024-notes", None),
        (4100, "zebra", Some('z')),
    ] {
        t.eq(id, initials(&mnemonic(&[s])), [want])
    }
    t.ok(
        4095,
        initials(&offer(&[c], Some("/w/elsewhere"))).is_empty(),
    );
    let unique = |e: &Editor, bar| {
        let mut seen = std::collections::BTreeSet::new();
        e.menu_items(bar)
            .iter()
            .filter_map(|it| it.mnemonic)
            .all(|c| seen.insert(c))
    };
    t.ok(4096, unique(&mnemonic(&["wombat", "walrus"]), 0));
    t.ok(4097, unique(&mnemonic(&["api", "website", "zebra"]), 0));
    t.ok(
        4098,
        (0..6).all(|bar| unique(&mnemonic(&["api", "website"]), bar)),
    );
    let fixed = |e: &Editor| {
        e.menu_items(0)
            .into_iter()
            .filter(|v| !matches!(v.action, Action::Restore(_) | Action::Separator))
            .map(|v| (v.label, v.mnemonic, v.action))
            .collect::<Vec<_>>()
    };
    t.eq(4099, fixed(&mnemonic(&[])), fixed(&mnemonic(&["zebra"])));
}

fn stamp(n: u64) -> Stamp {
    Stamp {
        modified: SystemTime::UNIX_EPOCH + Duration::from_nanos(n),
        len: 6,
    }
}
fn snap(text: &str, path: &str, when: u64) -> Editor {
    let mut e = editor("");
    load(&mut e, path, text);
    e.doc_mut().stamp = Some(stamp(when));
    e
}
fn snapshots(t: &mut Checks) {
    let _scope = isolate();
    let mut s = session(None, vec![sf("/w/a.txt", 0, 0, Some(1000))], 0, 99);
    let dir = snapshot_dir(&s).unwrap();
    let files = |e: &Editor, s: &Session| {
        write_snapshots(e, s).unwrap();
        let mut names = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".cmj"))
            .collect::<Vec<_>>();
        names.sort();
        names
    };
    let name = |s: &str| journal_name(Some(Path::new(s)), 0);
    let a = name("/w/a.txt");
    let mut e = snap("alpha", "/w/a.txt", 1);
    let list = files(&e, &s);
    t.eq(4108, list.as_slice(), std::slice::from_ref(&a));
    t.ok(4109, !e.doc().modified() && list.len() == 1);
    let read = |p: &str| {
        fs::read_to_string(dir.join(p))
            .ok()
            .and_then(|s| Journal::parse(&s))
    };
    let j = Journal::capture(e.doc());
    t.ok(
        4115,
        read(&a).is_some_and(|d| d.header() == j.header() && d.buffer == j.buffer),
    );
    e.action(Action::Manual);
    t.eq(4112, files(&e, &s), [a]);
    let csv = snap("a,b\nc,d", "/w/t.csv", 1);
    s.files.push(sf("/w/t.csv", 0, 0, Some(1000)));
    files(&csv, &s);
    t.ok(
        4110,
        csv.doc().table.is_some()
            && read(&name("/w/t.csv")).is_some_and(|j| j.buffer.text() == "a,b\nc,d"),
    );
    t.ok(4111, files(&editor(""), &s).is_empty());
    let tmp = Scratch::new();
    let path = tmp.file("big.log", "sample text\n");
    let mut e = editor("");
    e.loaded(crate::pager::Pager::open(&path).unwrap());
    t.ok(4113, files(&e, &s).is_empty());
    let e = snap(&"x".repeat(super::SNAPSHOT_LIMIT + 10), "/w/huge.txt", 1);
    t.ok(4114, files(&e, &s).is_empty());
}
fn offered(record: Option<u64>, disk: Option<u64>, copy: bool, mismatch: bool) -> Editor {
    let _scope = isolate();
    let mut e = if let Some(n) = disk {
        snap("alpha", "/w/a.txt", n)
    } else {
        editor("")
    };
    let mt = record.map(|n| picos(stamp(n).modified));
    let s = session(None, vec![sf("/w/a.txt", 0, 2, mt)], 0, 100);
    if copy {
        let mut original = snap("alpha EDITED", "/w/a.txt", record.unwrap_or(1));
        original.doc_mut().cursor = Pos::new(0, 2);
        write_snapshots(&original, &s).unwrap();
        if mismatch {
            fs::write(snapshot_dir(&s).unwrap().join("stamp"), b"wrong").unwrap();
        }
    }
    changed_files(&mut e, &s);
    e
}
fn installed(t: &mut Checks) {
    for (id, baseline, disk, copy, mismatch, want) in [
        (4101, None, Some(5), true, false, 0),
        (4102, Some(5), Some(5), true, false, 0),
        (4103, Some(4), Some(5), true, false, 2),
        (4104, Some(4), Some(5), false, false, 1),
        (4105, Some(4), None, true, false, 0),
        (4106, Some(4), Some(5), true, true, 1),
        (4107, Some(9), Some(5), true, false, 2),
    ] {
        let e = offered(baseline, disk, copy, mismatch);
        t.eq(id, e.dialog.as_ref().map_or(0, |d| d.buttons.len()), want);
    }
    let full = || offered(Some(1), Some(5), true, false);
    let bare = || offered(Some(1), Some(5), false, false);
    let mut e = full();
    let d = e.dialog.as_ref().unwrap();
    t.eq(4126, d.title.as_str(), "Files Changed Since This Session");
    t.eq(4127, &d.buttons, &["Latest on Disk", "As You Left Them"]);
    t.ok(4130, d.message.contains("◆ a.txt"));
    e.submit(1);
    let doc = e.doc();
    t.ok(
        4116,
        doc.buffer.text() == "alpha EDITED" && doc.format.final_newline,
    );
    t.ok(4117, doc.modified());
    t.ok(4118, doc.disk_changed || doc.from_snapshot);
    t.eq(4119, doc.stamp.map(|s| picos(s.modified)), Some(1000));
    t.eq(4120, doc.saved_buffer().text().as_ref(), "alpha");
    t.ok(4121, e.snapshots.is_empty());
    let tmp = Scratch::new();
    let p = tmp.file("a.txt", "alpha\n");
    let mut pg = full();
    pg.doc_mut().pager = crate::pager::Pager::open(&p).unwrap().pager;
    pg.submit(1);
    t.ok(
        4122,
        !pg.doc().modified() && pg.doc().buffer.text() == "alpha",
    );
    let mut e = bare();
    let d = e.dialog.as_ref().unwrap();
    t.eq(4128, &d.buttons, &["OK"]);
    t.ok(4129, d.message.contains("no saved copy from that session"));
    e.submit(0);
    t.ok(
        4123,
        !e.doc().modified() && e.doc().buffer.text() == "alpha",
    );
    let mut dirty = full();
    // Inject a change between presentation and acceptance of the offer.
    let dlg = dirty.dialog.take();
    dirty.update(Key::Char('!'));
    dirty.dialog = dlg;
    dirty.submit(1);
    t.ok(
        4124,
        dirty.doc().modified()
            && dirty.doc().buffer.text() == "!alpha"
            && dirty.snapshots.is_empty(),
    );
    let mut e = full();
    let d = e.dialog.take();
    load(&mut e, "/w/b.txt", "beta");
    let idx = e.active;
    e.update(Key::Char('!'));
    e.switch(0);
    e.snapshots[0].path = Some("/w/b.txt".into());
    e.snapshots[0].buffer = Buffer::new("beta SNAPSHOT");
    e.dialog = d;
    e.submit(1);
    t.eq(4125, e.docs[idx].buffer.text().as_ref(), "!beta");
    t.ok(
        4131,
        offered(Some(5), Some(5), false, false).dialog.is_none(),
    );
    for (id, key) in [(4132, Key::Esc), (4133, Key::Enter)] {
        let mut e = full();
        e.update(key);
        t.ok(
            id,
            e.dialog.is_none() && !e.doc().modified() && e.snapshots.is_empty(),
        );
    }
    let mut e = full();
    keys(&mut e, [Key::Tab, Key::Enter]);
    t.ok(
        4134,
        e.dialog.is_none()
            && e.doc().modified()
            && (e.doc().disk_changed || e.doc().from_snapshot)
            && e.doc().buffer.text() == "alpha EDITED"
            && e.doc().format.final_newline,
    );
    let mut e = bare();
    keys(&mut e, [Key::Tab, Key::Enter]);
    t.ok(4135, e.dialog.is_none() && !e.doc().modified());
}

pub(crate) fn save_reading(e: &Editor) {
    let cfg = config_dir().unwrap();
    super::private_dir(&cfg).unwrap();
    super::save_positions(e, &cfg).unwrap();
}

fn reading_limits(t: &mut Checks) {
    use crate::{
        document::{Document, Place},
        formats::{Kind, Reader, Section},
    };
    let _scope = isolate();
    let mut e = editor("");
    e.docs.clear();
    for n in 1..=400 {
        let mut d = Document::reader(Reader::new(Kind::Pdf, vec![Section::text("Page", "x")]));
        d.path = Some(n.to_string().into());
        d.bookmarks.insert(Place {
            unit: n,
            ..Default::default()
        });
        e.docs.push(d)
    }
    save_reading(&e);
    let path = config_dir().unwrap().join("reading");
    let s = fs::read_to_string(&path).unwrap();
    t.eq(
        933,
        (
            // Positions and bookmarks have independent retention limits.
            s.lines()
                .filter(|r| r.split_whitespace().nth(1).and_then(Place::parse).is_some())
                .count(),
            s.lines()
                .map(|r| {
                    r.split_whitespace()
                        .skip(2)
                        .filter_map(Place::parse)
                        .count()
                })
                .sum::<usize>(),
        ),
        (100, 256),
    );
    let parked = &mut e.docs[255];
    parked.bookmarks.clear();
    super::load_position(parked);
    assert!(parked.bookmarks.contains(&Place {
        unit: 256,
        ..Default::default()
    }));
    let d = e.doc_mut();
    let key = super::path_key(d.path.as_ref().unwrap());
    fs::write(
        path,
        format!("CMeDit reading 1\nPEntry \"file\" (Page (-1))\nBbroken\n{key} -1:0 -1:1 broken\n"),
    )
    .unwrap();
    super::load_position(d);
    t.ok(
        934,
        d.reading_position() == Place::default() && d.bookmarks.is_empty(),
    );
}
pub(crate) fn activity_files(e: &Editor) -> (usize, usize) {
    let _tmp = isolate();
    let mut store = Store::default();
    store.persist(e, true).unwrap();
    let s = store.last.unwrap();
    let n = snapshot_dir(&s)
        .and_then(|d| d.read_dir().ok())
        .map_or(0, |files| {
            files
                .flatten()
                .filter(|f| f.path().extension().is_some_and(|x| x == "cmj"))
                .count()
        });
    (s.files.len(), n)
}

fn cursor_reads(t: &mut Checks) {
    let mut e = editor("");
    load(&mut e, "/w/t.csv", "a,b\nc,d\ne,f");
    e.doc_mut().table.as_mut().unwrap().current = crate::csv::Cell::new(2, 1);
    let mut store = Store::default();
    store.last = store.capture(&e, false, |d| d.cursor);
    store.active_id = Some(e.doc().id);
    // A read counter is the strict-language equivalent of the poisoned
    // cursor in Spec. It fires at the exact projection used for saving.
    let reads = std::cell::Cell::new(0);
    let cursor = |d: &crate::document::Document| {
        reads.set(reads.get() + 1);
        d.table.as_ref().unwrap().text_position(&d.buffer)
    };
    let off = store.capture(&e, false, cursor);
    t.ok(
        4052,
        off.is_none()
            && reads.get() == 0
            && store.last.as_ref().unwrap().files[0].path == Path::new("/w/t.csv"),
    );
    let on = store.capture(&e, true, cursor).unwrap();
    t.ok(
        4053,
        reads.get() == 1 && on.files[0].cursor == Pos::new(2, 2),
    );
}
fn legacy_recents(t: &mut Checks) {
    // Spec.hs recentCorpus and parseRecentPrev. Only 14 of the 7,400
    // entries parse in the reference. The golden values below were
    // produced by the original readMaybe implementation, including
    // the non-decimal and parenthesized integer forms.
    let mut corpus = vec![String::new()];
    let mut tail = 0;
    for _ in 0..4 {
        let start = tail;
        tail = corpus.len();
        for i in start..tail {
            for c in ":019-/a \t".chars() {
                corpus.push(format!("{}{c}", corpus[i]));
            }
        }
    }
    corpus.extend(
        [
            "1:1:/a",
            "-1:-1:/a",
            "+3:4:/x",
            "999999999999999999:1:/a",
            "0x10:2:/a",
            " 1: 1:/a",
            "1 :1 :/a",
            "1:1:",
            "::",
            ":::",
            "1::/a",
            "1:1:/a:b:c",
            "3:4:5:/x",
            "1:1:/a\r",
            "01:01:/a",
            "(1):1:/a",
            "1:(1):/a",
            "1:1:/a/b/c.txt",
            "1:1: ",
        ]
        .map(str::to_owned),
    );
    let mut e = editor("");
    let mut bad = 0;
    for (i, s) in corpus.iter().enumerate() {
        let want = match i {
            7381 | 7382 | 7386 | 7387 | 7394..=7397 => Some(("/a", 0, 0)),
            7384 => Some(("/a", 999_999_999_999_999_998u64, 0)),
            7385 => Some(("/a", 15, 1)),
            7392 => Some(("/a:b:c", 0, 0)),
            7393 => Some(("5:/x", 2, 3)),
            7398 => Some(("/a/b/c.txt", 0, 0)),
            7399 => Some((" ", 0, 0)),
            _ => None,
        };
        e.recents.clear();
        super::load_recent(&mut e, s);
        let actual = e.recents.front().and_then(|p| {
            let pos = e.recent_positions.get(p)?;
            Some((p.to_str()?, pos.line as u64, pos.col))
        });
        bad += usize::from(actual != want);
    }
    t.eq(3392, (corpus.len(), bad), (7400, 0));
}
