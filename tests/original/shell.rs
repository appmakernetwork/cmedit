//! TermStatsSpec shell integration and PtySpec private local socket.
use super::{Directory, HOOKS, UnixStream, configure_shell, listen};
use crate::original::{Checks, Scratch};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

fn setup(name: &str, env: &[(&str, &str)]) -> Option<Command> {
    let mut c = Command::new(name);
    configure_shell(
        &mut c,
        Path::new(name),
        Path::new("/run/u/cm"),
        "test-only",
        |key| {
            env.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).into())
        },
    )?;
    Some(c)
}
fn val<'a>(c: &'a Command, key: &str) -> Option<&'a str> {
    c.get_envs().find(|(k, _)| k == &key)?.1?.to_str()
}
// The private directory already has a random name and mode 0700. Nesting it
// inside TMPDIR and another scratch directory can overflow Linux sun_path.
fn socket_dir() -> Directory {
    Directory::create(Path::new("/tmp")).unwrap()
}
fn sockets(t: &mut Checks) {
    let dir = socket_dir();
    let path = dir.0.join("ctl");
    let server = listen(&path).unwrap();
    t.eq(
        6821,
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600,
    );
    let mut client = UnixStream::connect(&path).unwrap();
    let (mut stream, _) = server.accept().unwrap();
    for c in [&client, &stream] {
        c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        c.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
    }
    client.write_all(b"ping-from-client").unwrap();
    let mut bytes = [0; 16];
    stream.read_exact(&mut bytes).unwrap();
    t.eq(6822, &bytes, b"ping-from-client");
    stream.write_all(b"pong:").unwrap();
    stream.write_all(&bytes).unwrap();
    let mut bytes = [0; 21];
    client.read_exact(&mut bytes).unwrap();
    t.eq(6823, &bytes, b"pong:ping-from-client");
    t.ok(6824, listen(&path).is_err());
    let file = dir.write("regular", "keep").unwrap();
    t.ok(
        6827,
        listen(&file).is_err() && fs::read(&file).unwrap() == b"keep",
    );
    fs::remove_file(file).unwrap();
    drop((stream, client, server, dir));
    t.ok(6825, !path.exists());
    t.ok(6826, UnixStream::connect(&path).is_err());
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    sockets(t);
    t.eq(
        7777,
        super::editor_command("/usr/bin/cmedit"),
        "/usr/bin/cmedit --wait",
    );
    t.eq(
        7778,
        super::editor_command("/opt/my apps/cm'edit"),
        "'/opt/my apps/cm'\\''edit' --wait",
    );
    t.ok(
        7677,
        [
            "/bin/bash",
            "-bash",
            "/usr/local/bin/zsh",
            "-zsh",
            "fish",
            "/usr/bin/fish",
        ]
        .iter()
        .enumerate()
        .all(|(i, s)| {
            setup(s, &[]).is_some_and(|c| match i / 2 {
                0 => c.get_args().any(|a| a == "--rcfile"),
                1 => val(&c, "ZDOTDIR").is_some(),
                _ => val(&c, "XDG_DATA_DIRS").is_some(),
            })
        }),
    );
    t.ok(
        7678,
        [
            "/bin/sh",
            "/bin/dash",
            "/usr/bin/nu",
            "bash.exe",
            "",
            "/opt/zsh/",
        ]
        .iter()
        .all(|s| setup(s, &[]).is_none()),
    );
    let b = setup("/bin/bash", &[]).unwrap();
    let z = setup("-zsh", &[("ZDOTDIR", "/home/u/.zsh")]).unwrap();
    let z0 = setup("zsh", &[]).unwrap();
    let f = setup("/usr/bin/fish", &[("XDG_DATA_DIRS", "/a:/b")]).unwrap();
    let f0 = setup("fish", &[]).unwrap();
    t.ok(
        7679,
        b.get_args().eq(["--rcfile", "/run/u/cm/bashrc"])
            && HOOKS.iter().any(|(p, _)| *p == "bashrc"),
    );
    t.ok(
        7680,
        [&b, &z, &z0, &f, &f0]
            .iter()
            .all(|c| val(c, "CMEDIT_TERM") == Some("1")),
    );
    t.eq(
        7681,
        (val(&z, "ZDOTDIR"), val(&z, "CMEDIT_ORIG_ZDOTDIR")),
        (Some("/run/u/cm/zsh"), Some("/home/u/.zsh")),
    );
    t.ok(
        7682,
        val(&z0, "CMEDIT_ORIG_ZDOTDIR").is_none() && z.get_args().next().is_none(),
    );
    t.ok(
        7683,
        [".zshenv", ".zprofile", ".zshrc", ".zlogin"]
            .iter()
            .all(|file| {
                HOOKS.iter().any(|(p, s)| {
                    *p == format!("zsh/{file}")
                        && s.contains(&format!("builtin source ${{ZDOTDIR-$HOME}}/{file}"))
                })
            }),
    );
    t.ok(
        7684,
        val(&f, "XDG_DATA_DIRS") == Some("/run/u/cm/fish:/a:/b")
            && val(&f, "CMEDIT_FISH_XDG_UNSET").is_none()
            && HOOKS
                .iter()
                .any(|(p, _)| *p == "fish/fish/vendor_conf.d/cmedit.fish"),
    );
    t.eq(
        7685,
        (val(&f0, "XDG_DATA_DIRS"), val(&f0, "CMEDIT_FISH_XDG_UNSET")),
        (
            Some("/run/u/cm/fish:/usr/local/share:/usr/share"),
            Some("1"),
        ),
    );
    t.ok(
        7686,
        [
            "bashrc",
            "zsh/.zshrc",
            "fish/fish/vendor_conf.d/cmedit.fish",
        ]
        .iter()
        .all(|file| {
            let script = HOOKS.iter().find(|p| p.0 == *file).unwrap().1;
            ["133;A", "133;B", "133;C", "133;D", "633;E", "]7;file://"]
                .iter()
                .all(|p| script.contains(p))
                && !script.contains(r"\e\\")
        }),
    );
    t.ok(
        7687,
        HOOKS
            .iter()
            .all(|(_, s)| s.bytes().all(|b| b == b'\n' || (32..127).contains(&b))),
    );

    let dir = Directory::create(&tmp.0).unwrap();
    let rc = dir.0.join("bashrc");
    t.ok(
        7688,
        Command::new("/bin/bash")
            .env_clear()
            .arg("-n")
            .arg(&rc)
            .output()
            .is_ok_and(|o| o.status.success()),
    );
    let home = tmp.0.join("home");
    fs::create_dir_all(home.join("w rk%dir")).unwrap();
    fs::write(home.join(".bashrc"),"CMEDIT_SPEC_RC=ran\nPROMPT_COMMAND='printf \"[pc:%s]\" \"$?\"'\nPS1='$ '\nHISTCONTROL=ignoreboth\n").unwrap();
    // The original hook test uses pipes for both prompts and commands.
    // Isolate interactive bash in its own session, with no user startup files.
    let mut command = Command::new("/usr/bin/setsid");
    command
        .env_clear()
        .current_dir(&home)
        .env("HOME", &home)
        .env("HOSTNAME", "spechost")
        .env("PATH", "/usr/bin:/bin")
        .env("CMEDIT_NONCE", "n0nce42")
        .env("CMEDIT_TERM", "1")
        .env("CMEDIT_SPEC_FILE", &rc)
        .args([
            "/bin/sh",
            "-c",
            r#"exec "$0" --rcfile "$1" -i 2>&1"#,
            "/bin/bash",
        ])
        .arg(&rc);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"echo hi\nfalse\necho \"a;b\\\\c\"\n\ncd 'w rk%dir'\necho rc=$CMEDIT_SPEC_RC term=$CMEDIT_TERM\necho n=${CMEDIT_NONCE:-unset}\n. \"$CMEDIT_SPEC_FILE\"\ntrue\nexit\n").unwrap();
    let out = child.wait_with_output().unwrap().stdout;
    let o = String::from_utf8_lossy(&out);
    let (c, d0, d1) = (
        o.find("\x1b]133;C\x07"),
        o.find("\x1b]133;D;0\x07"),
        o.find("\x1b]133;D;1\x07"),
    );
    t.ok(7689, c.is_some() && c < d0 && d0 < d1);
    t.ok(
        7690,
        o.contains("\x1b]633;E;echo hi;n0nce42\x07\x1b]133;C\x07"),
    );
    t.ok(7691, o.contains("n=unset") && !o.contains("n=n0nce42"));
    t.ok(7692, o.contains("\x1b]633;E;true;n0nce42\x07"));
    t.ok(
        7693,
        o.contains("\x1b]633;E;echo \"a\\x3bb\\\\\\\\c\";n0nce42\x07"),
    );
    t.ok(7694, o.contains("\x1b]133;A\x07$ \x1b]133;B\x07"));
    t.ok(
        7695,
        o.contains("\x1b]7;file://") && o.contains("/home/w%20rk%25dir\x07"),
    );
    t.ok(7696, o.contains("rc=ran term=1"));
    t.ok(7697, o.contains("[pc:0]") && o.contains("[pc:1]"));
    t.eq(
        7698,
        (
            o.matches("\x1b]133;C\x07").count(),
            o.matches("\x1b]133;D;").count(),
        ),
        (9, 8),
    );
    let tail = o.rsplit_once("CMEDIT_SPEC_FILE").unwrap().1;
    t.eq(
        7699,
        (
            tail.matches("\x1b]7;").count(),
            tail.matches("\x1b]133;D;").count(),
            tail.matches("[pc:").count(),
        ),
        (2, 2, 2),
    );
    frames(t);
    queue(t);
    modes(t);
}

pub(crate) fn local() -> (super::Server, UnixStream) {
    let dir = socket_dir();
    let path = dir.0.join("ctl");
    let listener = listen(&path).unwrap();
    let c = UnixStream::connect(path).unwrap();
    c.set_nonblocking(true).unwrap();
    (
        super::Server {
            queue: Default::default(),
            listener,
            dir,
            peers: vec![],
            more: false,
        },
        c,
    )
}
pub(crate) fn response(c: &mut UnixStream, tag: u8) -> bool {
    super::response(c, tag).is_ok()
}
fn frames(t: &mut Checks) {
    use super::Peer;
    use crate::control::{Content, MAX_FRAME, Request};
    let header = |n: usize| [&[0xc1, 1][..], &(n as u32).to_be_bytes()].concat();
    let receive = |s: &[u8], closed: bool| {
        let (mut w, stream) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        w.write_all(s).unwrap();
        if closed {
            drop(w)
        }
        let mut peer = Peer {
            stream,
            data: vec![],
            since: std::time::Instant::now(),
            wait: None,
        };
        let mut budget = super::BATCH;
        let r = peer.receive(&mut budget);
        (r, peer.data.capacity())
    };
    let req = Request {
        content: Content::Open("/w/x".into(), None),
        wait: false,
    };
    t.eq(
        7921,
        receive(&req.encode().unwrap(), true).0.unwrap(),
        Some(req),
    );
    let mut h = header(1000);
    h.extend([0; 10]);
    t.ok(
        7922,
        receive(&h, true)
            .0
            .is_err_and(|e| e.to_string().to_lowercase().contains("truncated")),
    );
    t.ok(
        7923,
        receive(&header(MAX_FRAME + 1), true)
            .0
            .is_err_and(|e| e.to_string().contains("too large")),
    );
    let mut h = header(16 * 1024 * 1024);
    h.extend([0; 1000]);
    let (r, cap) = receive(&h, false);
    t.ok(7924, matches!(r, Ok(None)));
    t.ok(7925, cap < 4 * 1024 * 1024);
}
fn modes(t: &mut Checks) {
    use super::{base, private};
    use std::os::unix::fs::{MetadataExt, symlink};
    let tmp = Scratch::new();
    let d = tmp.0.join("loose");
    fs::create_dir(&d).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().mode() & 0o777;
    let set = |m| fs::set_permissions(&d, fs::Permissions::from_mode(m)).unwrap();
    set(0o700);
    t.ok(7926, private(&d).is_ok());
    let other = fs::metadata(&d).unwrap().uid().wrapping_add(1);
    t.ok(7928, super::base_as(&d, false, other).is_err());
    t.ok(
        7934,
        super::base_as(&d, true, other).is_err() && mode(&d) == 0o700,
    );
    set(0o777);
    t.ok(
        7936,
        super::base_as(&d, true, other).is_err() && mode(&d) == 0o777,
    );
    set(0o750);
    t.ok(7927, private(&d).is_err());
    let link = tmp.0.join("link");
    symlink(&d, &link).unwrap();
    set(0o700);
    t.ok(7929, private(&link).is_err());
    let file = tmp.file("plain", b"");
    t.ok(7930, private(&file).is_err());
    set(0o755);
    t.ok(7931, base(&d, false).is_ok());
    set(0o1777);
    t.ok(7932, base(&d, false).is_err());
    set(0o775);
    t.ok(7933, base(&d, false).is_err());
    t.ok(7935, base(&d, true).is_ok() && mode(&d) == 0o700);
    set(0o775);
    t.ok(7937, base(&link, true).is_err() && mode(&d) == 0o775);
    set(0o755);
    t.ok(7938, base(&d, true).is_ok() && mode(&d) == 0o755);
    set(0o775);
    t.ok(7939, base(&d, true).is_ok() && base(&d, false).is_ok());
    t.eq(7940, mode(&d), 0o700);
    let p = tmp.0.join("fresh");
    t.ok(7941, base(&p, true).is_ok() && mode(&p) == 0o700);
    t.ok(
        7942,
        base(&file, true).is_err_and(|e| e.to_string().contains("is not a directory")),
    );
    let dir = Directory::create(&tmp.0).unwrap();
    t.ok(
        7945,
        private(&dir.0).is_ok()
            && mode(&dir.0) == 0o700
            && fs::metadata(&dir.0).unwrap().uid() == fs::metadata(&tmp.0).unwrap().uid(),
    );
    fs::create_dir(dir.0.join("a")).unwrap();
    let rc = dir.write("a/rc", "one").unwrap();
    let b = dir.write("b", "two").unwrap();
    t.ok(7946, mode(&rc) == 0o600 && mode(&b) == 0o600);
    let victim = tmp.file("victim", "keep");
    fs::remove_file(&b).unwrap();
    symlink(&victim, &b).unwrap();
    let ok = dir.write("b", "evil").is_ok();
    let unchanged = fs::read_to_string(victim).unwrap() == "keep";
    assert!(unchanged, "the private writer followed a symlink");
    t.ok(7947, ok && unchanged && !b.is_symlink());
    t.ok(7948, dir.write("../x", "no").is_err());
    t.ok(7949, !tmp.0.join("x").exists());
}

// Use disposable sockets for both the wire reader and the queue of
// decoded requests. Only the latter holds an acknowledged request.
pub(crate) fn connect(server: &super::Server) -> UnixStream {
    let c = UnixStream::connect(server.dir.0.join("ctl")).unwrap();
    c.set_nonblocking(true).unwrap();
    c
}
fn queue(t: &mut Checks) {
    use super::{MAX_PENDING, Peer};
    use crate::control::{Content, ERROR, HEADER, MAX_TEXT, Request};
    let refused = |c: &mut UnixStream| {
        let mut buf = [0; HEADER];
        c.read_exact(&mut buf).is_ok() && buf[1] == ERROR
    };
    let path = |name: &str| {
        Request {
            content: Content::Open(name.into(), None),
            wait: false,
        }
        .encode()
        .unwrap()
    };
    {
        let (mut s, first) = local();
        let b = path("/w/q");
        let mut client = first;
        for n in 0..128 {
            if n > 0 {
                client = connect(&s);
            }
            client.write_all(&b).unwrap();
            assert!(s.dispatch(true, |_| unreachable!()));
            assert!(response(&mut client, crate::control::OK));
        }
        let mut next = connect(&s);
        next.write_all(&b).unwrap();
        assert!(s.dispatch(true, |_| unreachable!()));
        t.ok(7871, s.queued() == 128 && refused(&mut next));
    }
    let (mut server, unused) = local();
    drop(unused);
    assert!(server.receive().is_none());
    // The Haskell cases exercise the queue *after* the frame reader.
    // Stage a decoded 16 MiB request and use the real reply path.
    let stage = |s: &mut super::Server| {
        let (c, stream) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        c.set_nonblocking(true).unwrap();
        let i = s.peers.len();
        s.peers.push(Peer {
            stream,
            data: Vec::new(),
            since: std::time::Instant::now(),
            wait: None,
        });
        s.defer(
            i,
            Request {
                content: Content::Text(String::new(), "x".repeat(MAX_TEXT)),
                wait: false,
            },
        );
        c
    };
    for _ in 0..3 {
        assert!(response(&mut stage(&mut server), crate::control::OK));
    }
    assert_eq!(server.queued(), 3);
    let mut small = connect(&server);
    small.write_all(&path("/w/small")).unwrap();
    assert!(server.dispatch(true, |_| unreachable!()));
    t.ok(
        7876,
        server.queued() == 4 && response(&mut small, crate::control::OK),
    );
    server.queue.pop_back();
    assert!(response(&mut stage(&mut server), crate::control::OK));
    t.eq(7872, server.queued(), 4);
    let mut last = stage(&mut server);
    t.ok(7873, refused(&mut last));
    t.eq(7874, server.queued(), 4);
    t.eq(
        7875,
        (super::held(&server.queue[0].0), MAX_PENDING),
        (16 * 1024 * 1024, 64 * 1024 * 1024),
    );
}
