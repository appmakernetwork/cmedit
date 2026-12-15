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
fn sockets(t: &mut Checks, tmp: &Scratch) {
    let dir = Directory::create(&tmp.0).unwrap();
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
    drop((stream, client, server, dir));
    t.ok(6825, !path.exists());
    t.ok(6826, UnixStream::connect(&path).is_err());
    let file = tmp.file("regular", "keep");
    t.ok(
        6827,
        listen(&file).is_err() && fs::read(&file).unwrap() == b"keep",
    );
}
pub(crate) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    sockets(t, &tmp);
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
}
