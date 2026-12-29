//! Preserve config scopes from FolderPolishSpec. The Rust driver asks
//! Git for NUL-separated scope/name pairs, without reading command values.
use super::{Driver, filters, status_command};
use crate::{
    folder::{
        git::Marks,
        naming::original_naming::shown,
        original_dir_sort::{folder, get},
    },
    original::{Checks, Scratch},
};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};
pub(crate) fn run(t: &mut Checks) {
    let cmd = status_command(Path::new("git"), Path::new("/tmp"), BTreeSet::from(["pwn"]));
    let args = cmd
        .get_args()
        .map(|a| a.to_str().unwrap())
        .collect::<Vec<_>>();
    t.ok(
        9231,
        [
            "--no-optional-locks",
            "core.fsmonitor=",
            "safe.bareRepository=explicit",
            "--no-pager",
            "-z",
            "--porcelain=v1",
            "--ignored=matching",
            "--ignore-submodules=all",
            "--no-renames",
        ]
        .iter()
        .all(|s| args.contains(s))
            && args.ends_with(&["--", "."]),
    );
    let config=b"local\0filter.pwn.clean\0global\0filter.lfs.process\0local\0filter.a.b.process\0worktree\0filter.Mixed.smudge\0system\0filter.sys.clean\0local\0filter.pwn.required\0";
    t.eq(
        9232,
        filters(config),
        Some(BTreeSet::from(["Mixed", "a.b", "pwn"])),
    );
    t.eq(
        9233,
        filters(b"global\0filter.lfs.clean\0local\0filter.lfs.process\0"),
        Some(BTreeSet::from(["lfs"])),
    );
    t.ok(9234, filters(b"local\0filter.a=b.clean\0").is_none());
    let names = (1..=65)
        .map(|n| format!("local\0filter.f{n}.clean\0"))
        .collect::<String>();
    t.ok(9235, filters(names.as_bytes()).is_none());
    t.eq(9236, filters(b""), Some(BTreeSet::new()));
    let bad = |s: &[u8]| filters(&[&b"local\0filter."[..], s, &b".clean\0"[..]].concat()).is_none();
    t.ok(9237, bad("é".as_bytes()));
    t.ok(9238, bad("漢".as_bytes()));
    t.ok(9239, bad(b"x\xff\xfe"));
    t.ok(9240, bad(b"a\tb") && bad(b"a\x7f"));
    t.ok(
        9241,
        ["a\"b", "a\\b", "a b", "a*b", "a?b", "a'b", "$(x)"]
            .iter()
            .all(|s| bad(s.as_bytes())),
    );
    t.eq(
        9242,
        filters(
            b"local\0filter.lfs.clean\0local\0filter.git-crypt.clean\0local\0filter.a.b.clean\0local\0filter.x_y+z@v/w.clean\0",
        ),
        Some(BTreeSet::from(["a.b", "git-crypt", "lfs", "x_y+z@v/w"])),
    );
    t.ok(
        9243,
        args.windows(8).any(|v| {
            v == [
                "-c",
                "filter.pwn.clean=",
                "-c",
                "filter.pwn.smudge=",
                "-c",
                "filter.pwn.process=",
                "-c",
                "filter.pwn.required=false",
            ]
        }),
    );
    let tmp = Scratch::new();
    let mut e = shown();
    get(&mut e).dir = tmp.0.clone();
    get(&mut e).git = Marks::parse(b"", b" M main.hs\0");
    let mut d = Driver::default();
    e.config.folder_git = true;
    d.tick(&mut e);
    t.ok(9244, d.current == Some((e.doc().id, folder(&e).revision)));
    let start = Instant::now();
    while d.running() || folder(&e).git != Marks::default() {
        d.tick(&mut e);
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    t.eq(9248, &folder(&e).git, &Marks::default());
    e.config.folder_git = false;
    d.tick(&mut e);
    t.ok(9245, d.current.is_none() && !d.running());
    stale(t);
    #[cfg(target_os = "linux")]
    git_checks(t);
}

fn stale(t: &mut Checks) {
    use std::sync::mpsc;
    let tmp = Scratch::new();
    let mut e = shown();
    e.config.folder_git = true;
    get(&mut e).dir = tmp.0.join("elsewhere");
    let mut d = Driver {
        current: Some((e.doc().id, folder(&e).revision)),
        ..Default::default()
    };
    let (tx, rx) = mpsc::channel();
    d.job.start(move |_, send| {
        send.send(super::Answer {
            marks: Marks::parse(b"", b" M main.hs\0A  src/a.hs\0!! photo.JPG\0"),
            ..Default::default()
        })
        .unwrap();
        tx.send(()).unwrap();
    });
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    e.folder_ready(
        tmp.0.clone(),
        super::super::folder::listing(&tmp.0, &|| false).unwrap(),
        crate::folder::Visit::Push,
    );
    d.tick(&mut e);
    t.ok(9247, folder(&e).git == Marks::default());
}
#[cfg(target_os = "linux")]
thread_local! {
    static HOME:std::cell::RefCell<Option<std::path::PathBuf>>=const{std::cell::RefCell::new(None)};
    static REQUESTS:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
}
#[cfg(target_os = "linux")]
pub(super) fn isolate(c: &mut std::process::Command) {
    HOME.with_borrow(|dir| {
        if let Some(dir) = dir {
            c.env("HOME", dir)
                .env("XDG_CONFIG_HOME", dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("PATH", "/usr/bin:/bin");
        }
    });
    if c.get_args().any(|s| s == "--porcelain=v1") {
        REQUESTS.set(REQUESTS.get() + 1)
    }
}

// Every config, hook path, work tree, control marker and submodule here
// belongs to this test. Literal filters can only append to local markers.
// A plain control invocation proves that the marker test is sensitive.
#[cfg(target_os = "linux")]
fn git_checks(t: &mut Checks) {
    use super::{git_path, status};
    use crate::folder::{
        git::{Badge, State},
        original_dir_sort::entry,
    };
    use std::{
        fs,
        io::Write,
        process::{Command, Stdio},
        time::SystemTime,
    };
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            HOME.set(None);
        }
    }
    let scratch = Scratch::new();
    let home = scratch.0.join("config");
    fs::create_dir(&home).unwrap();
    HOME.set(Some(home.clone()));
    let _clear = Clear;
    let git = git_path(&scratch.0).expect("git is required for the original badge controls");
    let command = |dir: &Path| {
        let mut cmd = Command::new(&git);
        cmd.current_dir(dir)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .args([
                "--no-pager",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "core.hooksPath=/dev/null",
            ]);
        cmd
    };
    let run = |dir: &Path, args: &[&str]| {
        let out = command(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let init = |dir: &Path| {
        fs::create_dir(dir).unwrap();
        run(dir, &["init", "-q"]);
    };
    let commit = |dir: &Path| {
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-qm", "fixture"]);
    };
    let touch = |p: &Path| {
        fs::File::open(p)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_577_836_800))
            .unwrap();
    };
    let control = |dir: &Path| {
        let _out = command(dir)
            .args(["status", "--porcelain"])
            .output()
            .unwrap();
        dir.join("marker").metadata().is_ok_and(|m| m.len() > 0)
            || dir.join("sub/marker").metadata().is_ok_and(|m| m.len() > 0)
    };
    let source = scratch.0.join("source");
    init(&source);
    scratch.file("source/s.txt", "s\n");
    scratch.file("source/.gitattributes", "*.txt filter=subf\n");
    commit(&source);
    let dir = scratch.0.join("fixture");
    init(&dir);
    for (name, text) in [
        ("a.txt", "a\n"),
        ("z.dat", "z\n"),
        ("c.inc", "c\n"),
        ("clean.py", "x = 1\n"),
        ("mod.py", "m = 1\n"),
        (
            ".gitattributes",
            "*.txt filter=pwn\n*.dat filter=proc\n*.inc filter=inc\n",
        ),
    ] {
        fs::write(dir.join(name), text).unwrap();
    }
    run(
        &dir,
        &["submodule", "add", "-q", source.to_str().unwrap(), "sub"],
    );
    commit(&dir);
    let nested = dir.join("a/b");
    fs::create_dir_all(&nested).unwrap();
    let read = |p: &Path| status(p, &Default::default());
    let prefix = |d: &Path| read(d).map(|a| a.prefix);
    t.eq(
        9220,
        (prefix(&nested), prefix(&dir), prefix(&home)),
        (Some(b"a/b/".to_vec()), Some(vec![]), None),
    );
    run(
        &dir,
        &["config", "filter.pwn.clean", "echo clean >> marker; cat"],
    );
    run(&dir, &["config", "filter.pwn.required", "true"]);
    run(
        &dir,
        &["config", "filter.proc.process", "echo process >> marker"],
    );
    fs::write(
        dir.join("inc.cfg"),
        "[filter \"inc\"]\n\tclean = \"echo include >> marker; cat\"\n",
    )
    .unwrap();
    run(&dir, &["config", "include.path", "../inc.cfg"]);
    run(
        &dir.join("sub"),
        &[
            "config",
            "filter.subf.clean",
            "echo submodule >> marker; cat",
        ],
    );
    fs::write(dir.join("mod.py"), "m = 1\nm = 2\n").unwrap();
    for p in [
        "a.txt",
        "z.dat",
        "c.inc",
        "clean.py",
        "mod.py",
        "sub/s.txt",
        ".gitattributes",
        "sub/.gitattributes",
    ] {
        touch(&dir.join(p))
    }
    REQUESTS.set(0);
    let answer = read(&dir);
    t.eq(9285, REQUESTS.get(), 1);
    t.ok(
        9286,
        !dir.join("marker").exists() && !dir.join("sub/marker").exists(),
    );
    t.ok(
        9287,
        answer.is_some_and(|a| {
            let b = |name| a.marks.badge(&entry(name, false, 0));
            b("mod.py")
                == Some(Badge {
                    state: State::Modified,
                    inside: false,
                })
                && b("clean.py").is_none()
        }),
    );
    t.ok(9288, control(&dir));
    for (i, name) in ["é".as_bytes(), "漢".as_bytes(), b"x\xff\xfe"]
        .into_iter()
        .enumerate()
    {
        let repo = scratch.0.join(format!("named-{i}"));
        init(&repo);
        fs::write(
            repo.join(".gitattributes"),
            [b"*.txt filter=".as_slice(), name, b"\n"].concat(),
        )
        .unwrap();
        fs::write(repo.join("a.txt"), "a\n").unwrap();
        fs::write(repo.join("mod.py"), "m = 1\n").unwrap();
        commit(&repo);
        let mut config = fs::OpenOptions::new()
            .append(true)
            .open(repo.join(".git/config"))
            .unwrap();
        config
            .write_all(
                &[
                    b"[filter \"".as_slice(),
                    name,
                    b"\"]\n\tclean = \"echo ran >> marker; cat\"\n",
                ]
                .concat(),
            )
            .unwrap();
        drop(config);
        fs::write(repo.join("mod.py"), "m = 1\nm = 2\n").unwrap();
        touch(&repo.join("a.txt"));
        t.ok(
            9289 + i * 2,
            read(&repo).is_none() && !repo.join("marker").exists(),
        );
        t.ok(9290 + i * 2, control(&repo));
    }
}
