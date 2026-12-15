//! FolderPolishSpec. Feed keys to the editor and age the driver's actual
//! generation timer without sleeping or relying on the machine clock.
use super::{Driver, Duration, Instant};
use crate::{
    editor::Editor,
    folder::{
        naming::original_naming::shown,
        original_dir_sort::{folder, name},
    },
    input::{Button, Key, Nav},
    original::{
        Checks,
        editor::{editor, keys, lines},
        panel::{NONE, press},
    },
};
fn typed(s: &str) -> Editor {
    let mut e = shown();
    keys(&mut e, s.chars().map(Key::Char));
    e
}
pub(crate) fn run(t: &mut Checks) {
    let mut e = typed("ma");
    t.eq(9255, name(folder(&e)), "main.hs");
    t.eq(9256, folder(&e).typeahead.as_str(), "ma");
    let mut d = Driver::default();
    d.tick(&mut e);
    let before = folder(&e).typed_generation;
    e.update(Key::Char('k'));
    t.eq(9257, name(folder(&e)), "makefile");
    t.ok(9258, lines(&e).join("\n").contains("Go to: mak"));
    d.typed.as_mut().unwrap().2 = Instant::now() - Duration::from_secs(2);
    d.tick(&mut e);
    let generation = folder(&e).typed_generation;
    t.ok(9260, generation != before && folder(&e).typeahead == "mak");
    let active = d
        .typed
        .is_some_and(|(id, g, _)| id == e.doc().id && g == generation);
    d.typed.as_mut().unwrap().2 = Instant::now() - Duration::from_secs(2);
    d.tick(&mut e);
    t.ok(9259, folder(&e).typeahead.is_empty());
    t.ok(9261, !lines(&e).join("\n").contains("Go to:"));
    t.ok(9264, active && d.typed.is_none());
    let e = typed("zq");
    t.ok(
        9262,
        name(folder(&e)) == name(folder(&shown()))
            && !folder(&e).matched
            && lines(&e).join("\n").contains("no name starts with that"),
    );
    let mut e = typed("ma");
    e.update(Key::Nav(Nav::Right, NONE));
    t.ok(9263, folder(&e).typeahead.is_empty());
    let mut e = shown();
    e.update(Key::Char(' '));
    t.ok(9265, folder(&e).look.is_some());
    let mut m = typed("ma");
    let fx = m.update(Key::Esc);
    t.ok(
        9266,
        fx.is_empty() && folder(&m).typeahead.is_empty() && name(folder(&m)) == "main.hs",
    );
    keys(&mut e, "ma".chars().map(Key::Char));
    let a = !folder(&e).typeahead.is_empty();
    e.update(Key::Esc);
    t.ok(
        9267,
        a && folder(&e).typeahead.is_empty() && folder(&e).look.is_some(),
    );
    let e = typed("ma ");
    t.ok(
        9268,
        folder(&e).typeahead == "ma " && folder(&e).look.is_none(),
    );
    let e = typed("README.");
    t.ok(
        9269,
        folder(&e).typeahead == "README." && name(folder(&e)) == "README.md",
    );
    let dialog = || {
        let mut e = editor("");
        e.search.term = "seeded".into();
        e.open_find(false);
        e
    };
    let mut e = dialog();
    let mut r = press(10, 3, 1);
    r.pressed = false;
    let mut m = press(11, 3, 1);
    m.button = Button::None;
    m.drag = true;
    keys(&mut e, [Key::Mouse(r), Key::Mouse(m), Key::Char('x')]);
    t.eq(9270, e.dialog.as_ref().map(|d| d.value(0)), Some("x"));
    let mut e = dialog();
    keys(&mut e, [Key::Nav(Nav::Right, NONE), Key::Char('y')]);
    t.eq(9271, e.dialog.as_ref().map(|d| d.value(0)), Some("seededy"));
    path_workers(t);
    follow(t);
}

fn path_workers(t: &mut Checks) {
    use super::{Found, inspect};
    use crate::{
        editor::Effect,
        folder::{Visit, location::Request},
        original::Scratch,
    };
    use std::fs;
    let tmp = Scratch::new();
    let dir = tmp.0.join("proj");
    fs::create_dir(&dir).unwrap();
    let docs = dir.join("docs");
    fs::create_dir(&docs).unwrap();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("README.md"), "x").unwrap();
    fs::write(dir.join(".hidden"), "x").unwrap();
    let other = tmp.0.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("notes.txt"), "x").unwrap();
    let begin = |path: &str, k: Key| {
        let mut e = editor("");
        e.folder_ready(
            dir.clone(),
            crate::app::folder::listing(&dir, &|| false).unwrap(),
            Visit::Open,
        );
        keys(
            &mut e,
            [Key::Ctrl('l'), Key::Ctrl('u'), Key::Paste(path.into())],
        );
        let Some(Effect::Inspect(req)) = e.update(k).pop() else {
            panic!("missing path worker")
        };
        let mut d = Driver::default();
        d.start(&e, req);
        (e, d)
    };
    let finish = |e: &mut Editor, d: &mut Driver| {
        let start = Instant::now();
        while d.target.is_some() {
            d.tick(e);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let path_text = |e: &Editor| {
        folder(e)
            .location
            .as_ref()
            .map(|f| f.field.text.clone())
            .unwrap_or_default()
    };
    let (mut e, mut d) = begin("sr", Key::Tab);
    e.update(Key::Char('x'));
    finish(&mut e, &mut d);
    t.ok(
        9534,
        path_text(&e) == "srx"
            && folder(&e)
                .location
                .as_ref()
                .is_some_and(|p| !p.open && p.matches.values.is_empty()),
    );
    let listed = |s: &str| {
        let (mut e, mut d) = begin(s, Key::Enter);
        finish(&mut e, &mut d);
        e
    };
    let e = listed("docs");
    t.ok(
        9540,
        folder(&e).dir == docs && folder(&e).location.is_none() && folder(&e).back.len() == 1,
    );
    let e = listed("../other/notes.txt");
    t.ok(
        9541,
        folder(&e).dir == other && name(folder(&e)) == "notes.txt" && e.docs.len() == 1,
    );
    let e = listed("README.md");
    t.ok(
        9542,
        folder(&e).dir == dir && name(folder(&e)) == "README.md",
    );
    let e = listed(".hidden");
    t.ok(9543, folder(&e).hidden && name(folder(&e)) == ".hidden");
    let (mut e, mut d) = begin("docs", Key::Enter);
    e.update(Key::Char('x'));
    finish(&mut e, &mut d);
    t.ok(9597, path_text(&e) == "docsx" && folder(&e).dir == dir);
    let (mut e, mut d) = begin("docs", Key::Enter);
    e.update(Key::Esc);
    e.update(Key::Ctrl('l'));
    finish(&mut e, &mut d);
    t.ok(9545, folder(&e).dir == dir && folder(&e).location.is_some());
    let top = tmp.0.join("crumbs");
    fs::create_dir(&top).unwrap();
    for item in ["proj", "alpha", ".git", "beta"] {
        fs::create_dir(top.join(item)).unwrap();
    }
    fs::write(top.join("file.txt"), "x").unwrap();
    let request = |hidden| Request::Children {
        dir: top.clone(),
        hidden,
        keep: Some(top.join("proj")),
    };
    let labels = |hidden| {
        let Found::Children(_, entries) = inspect(request(hidden), &Default::default()).unwrap()
        else {
            unreachable!()
        };
        entries
            .into_iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    t.eq(9555, labels(false), ["alpha", "beta", "proj"]);
    t.ok(9565, labels(true).iter().any(|s| s == ".git"));
    let mut e = shown();
    let mut d = Driver::default();
    crate::folder::original_dir_sort::get(&mut e).drop_pending = true;
    d.start(&e, request(false));
    e.folder_ready(dir, vec![], Visit::Push);
    finish(&mut e, &mut d);
    t.ok(9557, e.menu.is_none());
}

fn follow(t: &mut Checks) {
    use crate::{
        app::follow::Follow,
        folder::{
            Action, Visit,
            original_dir_sort::{act, gfx},
        },
        original::{
            Scratch,
            panel::{SHIFT, TOGGLE, active, tab},
        },
        vt::Event,
    };
    use std::{fs, path::Path};
    let tmp = Scratch::new();
    let dir = |n: &str| {
        let p = tmp.0.join(n);
        fs::create_dir(&p).unwrap();
        p.canonicalize().unwrap()
    };
    let root = dir("proj");
    let other = dir("other");
    let start = |on| {
        let mut e = gfx(40, 120);
        e.home = Some(root.parent().unwrap().into());
        e.config.folder_follow = on;
        e.folder_ready(root.clone(), vec![], Visit::Open);
        e.update(TOGGLE);
        active(&mut e).cwd = root.clone();
        e
    };
    let cd = |e: &mut Editor, host: &str, p: &Path| {
        let bytes = format!("\x1b]7;file://{host}{}\x07", p.display());
        let id = tab(e).id;
        for ev in active(e).feed(bytes.as_bytes()) {
            if let Event::Cwd(host, path) = ev {
                e.shell_directory(id, host, path.into(), "box");
            }
        }
    };
    let pending = |e: &Editor, p: &Path| {
        folder(e)
            .pending_dir
            .as_ref()
            .is_some_and(|(i, d)| *i == tab(e).id && d == p)
    };
    let showing = |e: &Editor, p: &Path| folder(e).dir == p && folder(e).pending_dir.is_none();
    let finish = |e: &mut Editor| {
        let mut driver = Follow::default();
        let start = Instant::now();
        while folder(e).pending_dir.is_some() && e.can_follow() {
            driver.tick(e);
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
    };
    let mut e = start(true);
    cd(&mut e, "localhost", &other);
    t.ok(9577, pending(&e, &other) && folder(&e).dir == root);
    finish(&mut e);
    t.ok(
        9578,
        showing(&e, &other) && folder(&e).back.len() == 1 && e.terminal.focused,
    );
    let mut e = start(true);
    let gone = tmp.0.join("missing");
    cd(&mut e, "localhost", &gone);
    finish(&mut e);
    t.ok(9579, showing(&e, &root));
    cd(&mut e, "localhost", &gone);
    t.ok(9580, showing(&e, &root));
    let mut e = start(true);
    cd(&mut e, "localhost", &root);
    t.ok(9581, showing(&e, &root));
    let mut e = start(false);
    cd(&mut e, "localhost", &other);
    t.ok(9582, showing(&e, &root));
    act(&mut e, Action::Follow);
    t.ok(
        9585,
        e.following() && pending(&e, &other) && tab(&e).cwd == other,
    );
    let mut e = start(true);
    cd(&mut e, "remote.example", Path::new("/etc"));
    t.ok(
        9609,
        showing(&e, &root) && e.status.contains("remote.example"),
    );
    cd(&mut e, "box", &other);
    t.ok(9610, pending(&e, &other));
    cd(&mut e, "", &root);
    finish(&mut e);
    t.ok(9584, showing(&e, &root) && folder(&e).back.is_empty());
    let mut e = start(true);
    let dirs = ["a", "b", "c"].map(dir);
    for d in &dirs {
        cd(&mut e, "", d);
        finish(&mut e);
    }
    t.ok(
        9611,
        showing(&e, &dirs[2]) && folder(&e).back.len() == 1 && folder(&e).back[0].0 == root,
    );
    let back = act(&mut e, Action::Back);
    t.ok(
        9612,
        matches!(back.as_slice(),[crate::editor::Effect::Folder(p,Visit::Back)] if p==&root),
    );
    let held = |field: bool| {
        let mut e = start(true);
        cd(&mut e, "", &other);
        e.terminal.focused = false;
        if field {
            keys(&mut e, [Key::Ctrl('l'), Key::Char('x')])
        } else {
            e.update(Key::Function(10, SHIFT));
        }
        Follow::default().tick(&mut e);
        e
    };
    let mut e = held(false);
    t.ok(
        9613,
        folder(&e).dir == root && pending(&e, &other) && e.menu.is_some() && !e.can_follow(),
    );
    e.update(Key::Esc);
    finish(&mut e);
    t.ok(9614, showing(&e, &other));
    let mut e = held(true);
    t.ok(
        9615,
        folder(&e).dir == root
            && pending(&e, &other)
            && !e.can_follow()
            && folder(&e)
                .location
                .as_ref()
                .is_some_and(|l| l.field.text == "~/proj/x"),
    );
    e.update(Key::Esc);
    finish(&mut e);
    t.ok(9616, showing(&e, &other) && folder(&e).location.is_none());
    let mut e = held(true);
    act(&mut e, Action::Follow);
    e.update(Key::Esc);
    finish(&mut e);
    t.ok(9617, showing(&e, &root));
}
