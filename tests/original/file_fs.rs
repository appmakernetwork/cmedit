//! FileOpsSpec scratch filesystem checks. The actual transfer worker writes
//! and publishes these files. Prefixing every operand with a fresh root lets
//! the no-replace, cancellation and cleanup checks run without a workspace.
use super::super::{FileResult, execute};
use super::{collisions, listing, ops, perform, prepare};
use crate::{
    browser::Operation::{self, *},
    document::Stamp,
    file,
    input::Key,
    jobs::Worker,
    original::{Checks, Scratch},
    platform,
};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};
const MIB: usize = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(10);
#[cfg(target_os = "linux")]
const DEVICE: io::ErrorKind = io::ErrorKind::CrossesDevices;

fn run_one(op: Operation) -> io::Result<PathBuf> {
    perform(&op, &Default::default(), |_, _| {})
}
fn staged(dir: &Path) -> Vec<PathBuf> {
    dir.read_dir()
        .unwrap()
        .map(|p| p.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy();
            n.contains(".cmedit-part") || n.contains(".cmedit-old")
        })
        .collect()
}
fn replace(src: PathBuf, dest: PathBuf, moving: bool) -> Operation {
    // Deliver the same typed, stamp-checked operation as the dialog.
    let m = dest.symlink_metadata().unwrap();
    let stamp = Stamp {
        modified: m.modified().unwrap(),
        len: m.len(),
    };
    if m.is_dir() || src.is_dir() {
        ReplaceTree {
            source: src,
            dest,
            stamp,
            moving,
            dest_dir: m.is_dir(),
        }
    } else {
        Replace(src, dest, stamp, moving)
    }
}
fn text(path: impl AsRef<Path>, s: &str) -> bool {
    fs::read(path).is_ok_and(|v| v == s.as_bytes())
}
fn paste(e: &mut crate::editor::Editor, paths: Vec<PathBuf>, cut: bool) -> Vec<Operation> {
    e.explorer.clip = Some((paths[0].clone(), cut));
    e.explorer.files = paths;
    let items = ops(&e.update(Key::Ctrl('v')));
    super::super::plan(e, items).unwrap()
}
#[cfg(unix)]
fn tree(t: &mut Checks, src: &Path, dst: &Path) {
    use std::os::unix::fs::symlink;
    let tree = src.join("tree");
    let out = dst.join("tree");
    fs::create_dir_all(tree.join("inner/deeper")).unwrap();
    for (path, s) in [
        ("a.txt", "alpha"),
        ("inner/b.txt", "bravo"),
        ("inner/deeper/c.txt", "charlie"),
    ] {
        fs::write(tree.join(path), s).unwrap();
    }
    for (name, target) in [
        ("link-to-a", "a.txt"),
        ("link-to-inner", "inner"),
        ("broken", "nowhere"),
    ] {
        symlink(target, tree.join(name)).unwrap();
    }
    let mt = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_934_245);
    fs::File::open(tree.join("a.txt"))
        .unwrap()
        .set_modified(mt)
        .unwrap();
    let mut measured = 0u64;
    let result = perform(
        &Copy(tree.clone(), out.clone()),
        &Default::default(),
        |done, total| {
            // Rust obtains each regular file's length as the copy begins.
            if done == 0 {
                measured += total;
            }
        },
    );
    t.ok(
        9427,
        result.as_ref().is_ok_and(|p| p == &out)
            && text(out.join("a.txt"), "alpha")
            && text(out.join("inner/deeper/c.txt"), "charlie")
            && ["link-to-a", "link-to-inner", "broken"]
                .iter()
                .all(|n| out.join(n).is_symlink())
            && out
                .join("link-to-inner")
                .read_link()
                .is_ok_and(|n| n == Path::new("inner"))
            && tree.is_dir(),
    );
    t.ok(
        9428,
        out.join("a.txt")
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|v| v == mt),
    );
    t.ok(9429, staged(dst).is_empty());
    t.eq(9430, measured, 17);
}
fn moves(t: &mut Checks, src: &Path, dst: &Path) {
    let a = src.join("a.txt");
    let b = dst.join("a.txt");
    fs::write(&a, "new").unwrap();
    fs::write(&b, "old").unwrap();
    fs::create_dir(src.join("photos")).unwrap();
    fs::write(dst.join("photos"), "a file named photos").unwrap();
    let mut e = listing(dst);
    let plan = paste(
        &mut e,
        vec![a.clone(), src.join("photos"), src.join("missing")],
        true,
    );
    let clashes = collisions(&e, &plan)
        .map(|c| {
            (
                c.index,
                plan[c.index]
                    .transfer()
                    .unwrap()
                    .1
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            )
        })
        .collect::<Vec<_>>();
    t.eq(
        9431,
        (clashes, plan.len(), e.status.contains("missing")),
        (vec![(0, "a.txt".into()), (1, "photos".into())], 2, true),
    );
    let nested = src.join("tree/inner");
    fs::create_dir_all(&nested).unwrap();
    let mut v = listing(&nested.canonicalize().unwrap());
    let bad = paste(&mut v, vec![src.join("tree").canonicalize().unwrap()], true);
    t.ok(9432, bad.is_empty() && v.status.contains("inside it"));
    // Omit the skipped and absent source, then let Replace build the step.
    let candidate = plan.into_iter().take(1).collect();
    prepare(&mut e, candidate);
    let step = super::choose(&mut e, "Replace", false).and_then(|ops| ops.into_iter().next());
    let result = step.and_then(|op| run_one(op).ok());
    t.ok(
        9433,
        result.as_ref() == Some(&b) && text(&b, "new") && !a.exists(),
    );
    let box1 = src.join("box");
    let box2 = dst.join("box");
    fs::create_dir(&box1).unwrap();
    fs::create_dir(&box2).unwrap();
    fs::write(box1.join("new-only.txt"), "new").unwrap();
    fs::write(box2.join("old-only.txt"), "old").unwrap();
    let result = run_one(replace(box1, box2.clone(), true));
    t.eq(
        9434,
        (
            result.is_ok(),
            !box2.join("old-only.txt").exists(),
            box2.join("new-only.txt").is_file(),
            staged(dst).is_empty(),
        ),
        (true, true, true, true),
    );
    let keep = dst.join("keep.txt");
    fs::write(&keep, "keep me").unwrap();
    t.ok(
        9435,
        run_one(replace(src.join("no-such"), keep.clone(), true)).is_err(),
    );
    t.ok(9436, text(&keep, "keep me"));
    let a = src.join("m.txt");
    let b = dst.join("m.txt");
    fs::write(&a, "move me").unwrap();
    t.ok(
        9437,
        run_one(Move(a.clone(), b.clone())).is_ok_and(|p| p == b)
            && text(&b, "move me")
            && !a.exists(),
    );
    fs::write(&a, "second").unwrap();
    t.ok(
        9438,
        run_one(Move(a, b.clone())).is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists)
            && text(b, "move me"),
    );
}

fn run_copy(ops: Vec<Operation>, cancel: bool) -> (Vec<FileResult>, (u64, u64), bool) {
    let mut worker = Worker::<()>::default();
    let (begin, started) = mpsc::channel();
    let (go, resume) = mpsc::channel();
    let (done, finish) = mpsc::channel();
    worker.start(move |stop, _| {
        let mut last = (0, 0);
        let mut first = true;
        let results = execute(ops, &stop, &mut vec![], |p| {
            let (n, total) = (p.done, p.total);
            last = (n, total);
            if cancel && n > 0 && first {
                first = false;
                begin.send(()).unwrap();
                resume.recv_timeout(WAIT).unwrap();
            }
        });
        done.send((results, last, stop.stopped())).unwrap();
    });
    if cancel {
        started.recv_timeout(WAIT).expect("no write progress");
        worker.request_stop();
        go.send(()).unwrap();
    }
    finish.recv_timeout(WAIT).unwrap()
}
fn cancelled(results: &[FileResult]) -> usize {
    results
        .iter()
        .filter(|(_, result)| result.as_ref().is_err_and(|e| e.to_string() == "Cancelled"))
        .count()
}
fn copy(t: &mut Checks, src: &Path, dst: &Path) {
    let len = 3 * MIB + 17;
    let a = src.join("big.bin");
    let b = dst.join("big.bin");
    fs::write(&a, vec![7; len]).unwrap();
    let large = Copy(a, b.clone());
    let second = Copy(src.join("m.txt"), dst.join("m2.txt"));
    let (results, _, stopped) = run_copy(vec![large.clone(), second], true);
    t.eq(
        9445,
        (
            stopped,
            cancelled(&results),
            !b.exists(),
            staged(dst).is_empty(),
        ),
        (true, 2, true, true),
    );
    let (results, last, _) = run_copy(vec![large], false);
    t.eq(
        9446,
        (last, results.iter().filter(|(_, v)| v.is_ok()).count()),
        ((len as u64, len as u64), 1),
    );
    let mut e = listing(dst);
    let items = paste(&mut e, vec![b], false);
    let output =
        prepare(&mut e, items).map(|ops| execute(ops, &Default::default(), &mut vec![], |_| {}));
    t.ok(
        9447,
        output.is_some_and(|v| matches!(v.as_slice(),[(_,Ok(p))] if *p==dst.join("big-copy.bin"))),
    );
    #[cfg(unix)]
    {
        let name = dst.join("lnk.bin");
        std::os::unix::fs::symlink("big.bin", &name).unwrap();
        let to = src.join("lnk.bin");
        t.ok(
            9448,
            run_one(Copy(name, to.clone())).is_ok_and(|p| p == to) && to.is_symlink(),
        );
    }
}
#[cfg(unix)]
fn unreadable(t: &mut Checks, src: &Path, dst: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let locked = src.join("locked");
    fs::create_dir_all(locked.join("in")).unwrap();
    let secret = locked.join("in/secret.txt");
    fs::write(locked.join("ok.txt"), "fine").unwrap();
    fs::write(&secret, "no").unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::symlink;
        let alt = Scratch::under(Path::new("/dev/shm"));
        let file = alt.file("test", "x");
        t.ok(
            9439,
            platform::rename_new(&file, &src.join("x-test")).is_err_and(|e| e.kind() == DEVICE),
        );
        let a = src.join("xd");
        let b = alt.0.join("xd");
        fs::create_dir_all(a.join("sub")).unwrap();
        fs::write(a.join("sub/f.txt"), "far").unwrap();
        symlink("sub", a.join("lnk")).unwrap();
        let far = run_one(Move(a.clone(), b.clone()));
        t.eq(
            9440,
            (
                far.is_ok(),
                text(b.join("sub/f.txt"), "far"),
                b.join("lnk").is_symlink(),
                !a.exists(),
            ),
            (true, true, true, true),
        );
        let b = alt.0.join("locked");
        let denied = run_one(Move(locked.clone(), b.clone()));
        t.eq(
            9441,
            (
                denied.is_err_and(|e| e.to_string().contains("secret.txt")),
                locked.join("ok.txt").is_file(),
                !b.exists(),
                staged(&alt.0).is_empty(),
            ),
            (true, true, true, true),
        );
    }
    let out = dst.join("locked");
    let plain = run_one(Copy(locked.clone(), out.clone()));
    t.eq(
        9442,
        (
            plain.is_err_and(|e| e.to_string().contains("secret.txt")),
            out.join("ok.txt").is_file(),
            !out.join("in/secret.txt").exists(),
        ),
        (true, true, true),
    );
    let results = execute(
        vec![
            Copy(secret.clone(), dst.join("secret.txt")),
            Copy(locked.join("ok.txt"), dst.join("ok2.txt")),
        ],
        &Default::default(),
        &mut vec![],
        |_| {},
    );
    t.ok(
        9443,
        matches!(results.as_slice(), [(_, Err(_)), (_, Ok(_))])
            && !dst.join("secret.txt").exists()
            && staged(dst).is_empty(),
    );
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    t.ok(
        9444,
        run_one(Copy("/dev/null".into(), dst.join("null-copy")))
            .is_err_and(|e| e.to_string().contains("not a regular file")),
    );
}
#[cfg(unix)]
fn modes(t: &mut Checks, src: &Path, dst: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let dir = src.join("priv");
    let dest = dst.join("priv");
    fs::create_dir(&dir).unwrap();
    let secret = dir.join("secret.bin");
    fs::write(&secret, vec![1; 2 * MIB + 5]).unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let mode = |p: &Path| p.metadata().unwrap().permissions().mode() & 0o7777;
    let mut part_modes = vec![];
    let copied = perform(&Copy(dir, dest.clone()), &Default::default(), |done, _| {
        if done > 0 {
            for staging in staged(dst).into_iter().filter(|p| p.is_dir()) {
                part_modes.extend(staged(&staging).iter().map(|p| mode(p)));
            }
        }
    });
    t.ok(
        9449,
        copied.is_ok() && mode(&dest) == 0o700 && mode(&dest.join("secret.bin")) == 0o600,
    );
    t.ok(
        9450,
        !part_modes.is_empty() && part_modes.iter().all(|n| *n == 0o600),
    );
    let a = src.join("rbox");
    let b = dst.join("rbox");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    fs::write(b.join("old.txt"), "old").unwrap();
    fs::write(a.join("ok.txt"), "ok").unwrap();
    fs::write(a.join("secret.txt"), "no").unwrap();
    fs::set_permissions(a.join("secret.txt"), fs::Permissions::from_mode(0o000)).unwrap();
    let r = run_one(replace(a.clone(), b.clone(), false));
    t.eq(
        9455,
        (
            r.is_err_and(|e| e.to_string().contains("secret.txt")),
            b.join("old.txt").is_file(),
            !b.join("ok.txt").exists(),
            staged(dst).is_empty(),
        ),
        (true, true, true, true),
    );
    fs::set_permissions(a.join("secret.txt"), fs::Permissions::from_mode(0o600)).unwrap();
}
fn safety(t: &mut Checks, src: &Path, dst: &Path) {
    let long = format!("{}.txt", "n".repeat(250));
    let a = src.join(&long);
    let b = dst.join(&long);
    fs::write(&a, "long new").unwrap();
    fs::write(&b, "long old").unwrap();
    // FileOpsSpec tests both pure name generation and recognition. An
    // atomic single-file rename never needs an on-disk set-aside file.
    let short = dst.join("a.txt");
    fs::write(src.join("a.txt"), "second version").unwrap();
    t.eq(
        9451,
        (
            file::working_name(&b, "part", 0) == dst.join(".cmedit-part-0"),
            file::working_name(&short, "old", 2) == dst.join(".a.txt.cmedit-old2"),
            file::is_working_name(Path::new(".cmedit-part-3"))
                && file::is_working_name(Path::new(".cmedit-old-0")),
        ),
        (true, true, true),
    );
    t.ok(
        9452,
        run_one(replace(a, b.clone(), false)).is_ok_and(|p| p == b)
            && text(b, "long new")
            && staged(dst).is_empty(),
    );
    let a = src.join("huge.bin");
    let b = dst.join("huge.bin");
    fs::write(&a, vec![3; 4 * MIB]).unwrap();
    fs::write(&b, "the original").unwrap();
    let op = replace(a, b.clone(), false);
    let (results, _, flag) = run_copy(vec![op.clone()], true);
    t.ok(
        9453,
        flag && cancelled(&results) == 1 && text(&b, "the original") && staged(dst).is_empty(),
    );
    // Simulate an exception unwinding the worker on the first nonempty
    // write. resume_unwind bypasses the process-wide panic hook.
    let (tx, rx) = mpsc::channel();
    let (kill, await_kill) = mpsc::channel();
    let worker = thread::spawn(move || {
        perform(&op, &Default::default(), |done, _| {
            if done > 0 {
                tx.send(()).unwrap();
                await_kill.recv_timeout(WAIT).unwrap();
                std::panic::resume_unwind(Box::new("interrupted copy"));
            }
        })
    });
    rx.recv_timeout(WAIT).unwrap();
    kill.send(()).unwrap();
    let interrupted = worker
        .join()
        .err()
        .is_some_and(|p| p.downcast_ref::<&str>() == Some(&"interrupted copy"));
    t.ok(
        9454,
        interrupted && text(&b, "the original") && staged(dst).is_empty(),
    );
}

fn calls(t: &mut Checks) {
    use crate::file_ops::create_new;
    let root = Scratch::new();
    let r = &root.0;
    let f = r.join("f.bin");
    let payload: Vec<u8> = (0..=250).cycle().take(300000).collect();
    let mut w = create_new(&f).unwrap();
    w.write_all(&payload[..100000]).unwrap();
    w.write_all(&payload[100000..]).unwrap();
    drop(w);
    let mut file = platform::open_regular(&f).unwrap();
    let mut back = vec![];
    let mut buf = vec![0; 65536];
    loop {
        let n = file.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        back.extend_from_slice(&buf[..n]);
    }
    t.ok(9456, back == payload && file.read(&mut buf).unwrap() == 0);
    drop(file);
    t.ok(
        9457,
        create_new(&f).is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists)
            && fs::read(&f).unwrap() == payload,
    );
    let keep = r.join("keep");
    fs::create_dir(&keep).unwrap();
    root.file("keep/k.txt", "k");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let target = r.join("target-not-there");
        let link = r.join("dangling");
        symlink(&target, &link).unwrap();
        t.ok(
            9458,
            create_new(&link).is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists)
                && !target.exists(),
        );
        let fifo = r.join("fifo");
        assert!(
            std::process::Command::new("mkfifo")
                .arg("-m")
                .arg("600")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            tx.send(
                platform::open_regular(&fifo)
                    .is_err_and(|e| e.to_string().to_lowercase().contains("not a regular file")),
            )
            .ok();
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        t.eq(9459, result, Ok(true));
        if result.is_ok() {
            worker.join().unwrap();
        }
        let file_link = r.join("link-to-f");
        symlink(&f, &file_link).unwrap();
        t.ok(9461, platform::open_regular(&file_link).is_err());
        let dir_link = r.join("dirlink");
        symlink(&keep, &dir_link).unwrap();
        t.ok(
            9462,
            run_one(Delete(dir_link.clone())).is_ok()
                && run_one(Delete(file_link)).is_ok()
                && !dir_link.is_symlink()
                && keep.join("k.txt").is_file()
                && f.is_file(),
        );
    }
    t.ok(9460, platform::open_regular(r).is_err());
    t.ok(
        9463,
        run_one(Delete(r.join("missing"))).is_err_and(|e| e.kind() == io::ErrorKind::NotFound),
    );
    let empty = r.join("empty");
    fs::create_dir(&empty).unwrap();
    t.ok(
        9464,
        run_one(Delete(keep.clone())).is_err()
            && run_one(Delete(empty.clone())).is_ok()
            && !empty.exists(),
    );
    let g = r.join("g.bin");
    let kept = r.join("kept");
    t.ok(
        9465,
        run_one(Rename(f, g.clone())).is_ok()
            && run_one(Rename(keep, kept.clone())).is_ok()
            && g.is_file()
            && kept.join("k.txt").is_file(),
    );
    #[cfg(target_os = "linux")]
    {
        let alt = Scratch::under(Path::new("/dev/shm"));
        let other = alt.file("other", "x");
        t.ok(
            9466,
            run_one(Rename(other, r.join("from-shm"))).is_err_and(|err| err.kind() == DEVICE),
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let tree = r.join("tree");
        fs::create_dir_all(tree.join("a/b")).unwrap();
        root.file("tree/a/b/deep.txt", "d");
        root.file("tree/top.txt", "t");
        symlink(&kept, tree.join("a/out")).unwrap();
        symlink(&g, tree.join("glink")).unwrap();
        let done = crate::file_ops::remove_tree_safe(&tree);
        t.eq(
            9467,
            (
                done.is_ok() && !tree.exists(),
                kept.join("k.txt").is_file() && g.is_file(),
            ),
            (true, true),
        );
    }
}
pub(super) fn run(t: &mut Checks) {
    let root = Scratch::new();
    let src = root.0.join("src");
    let dst = root.0.join("dst");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    #[cfg(unix)]
    tree(t, &src, &dst);
    moves(t, &src, &dst);
    #[cfg(unix)]
    unreadable(t, &src, &dst);
    copy(t, &src, &dst);
    #[cfg(unix)]
    modes(t, &src, &dst);
    safety(t, &src, &dst);
    calls(t);
}
