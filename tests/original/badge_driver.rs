//! Git status policy and argument construction. The Rust driver requests
//! NUL-terminated keys with --name-only and disables filters from all scopes.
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
    let config=b"filter.pwn.clean\0filter.lfs.process\0filter.a.b.process\0filter.Mixed.smudge\0filter.sys.clean\0filter.pwn.required\0";
    t.eq(
        9232,
        filters(config),
        Some(BTreeSet::from(["Mixed", "a.b", "pwn"])),
    );
    t.eq(
        9233,
        filters(b"filter.lfs.clean\0filter.lfs.process\0"),
        Some(BTreeSet::from(["lfs"])),
    );
    t.ok(9234, filters(b"filter.a=b.clean\0").is_none());
    let names = (1..=65)
        .map(|n| format!("filter.f{n}.clean\0"))
        .collect::<String>();
    t.ok(9235, filters(names.as_bytes()).is_none());
    t.eq(9236, filters(b""), Some(BTreeSet::new()));
    let bad = |s: &[u8]| filters(&[&b"filter."[..], s, &b".clean\0"[..]].concat()).is_none();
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
            b"filter.lfs.clean\0filter.git-crypt.clean\0filter.a.b.clean\0filter.x_y+z@v/w.clean\0",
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
}
