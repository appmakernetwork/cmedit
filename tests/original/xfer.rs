//! FileXferSpec. Exercise the wire codec and input decoder in memory.
//! A transfer request is an observable effect, never sent to a real peer.
use super::{Checks, panel::NONE};
use crate::{
    caps::Caps,
    encoding::decode64,
    formats::{
        deflate::{PIECE, Zlib},
        inflate,
    },
    input::{Decoder, Key::*, Nav as N},
    transfer::{Kind, Message, base, destination, dropped, join, paths, safe_name, supported},
};

fn payload(m: &Message) -> String {
    let wire = m.wire();
    wire.strip_prefix("\x1b]5113;")
        .unwrap()
        .strip_suffix("\x1b\\")
        .unwrap()
        .to_owned()
}
fn codec(t: &mut Checks) {
    let f = Message {
        file: "f1".into(),
        name: "/tmp/x".into(),
        size: Some(3),
        mode: Some(420),
        modified: Some(5),
        ..Message::new("file", "s1")
    };
    t.eq(
        9731,
        payload(&f),
        "ac=file;id=s1;fid=f1;mod=5;prm=420;sz=3;n=L3RtcC94",
    );
    t.eq(
        9732,
        Message::new("send", "a").wire(),
        "\x1b]5113;ac=send;id=a\x1b\\",
    );
    let samples = [
        f,
        Message {
            file: "f2".into(),
            data: (0..=255).collect(),
            ..Message::new("data", "s")
        },
        Message {
            file: "f2".into(),
            ..Message::new("end_data", "s")
        },
        Message {
            kind: Kind::Directory,
            name: "~/Déjà vu/日本".into(),
            ..Message::new("file", "s")
        },
        Message {
            zipped: true,
            name: "a;b=c".into(),
            ..Message::new("file", "s")
        },
        Message {
            status: "EPERM:User refused the transfer".into(),
            ..Message::new("status", "s")
        },
        Message {
            size: Some(2),
            ..Message::new("receive", "s")
        },
        Message {
            kind: Kind::Symlink,
            parent: "7".into(),
            status: "8".into(),
            ..Message::new("file", "s")
        },
        Message {
            modified: Some(1796869186692655038),
            ..Message::new("file", "s")
        },
        Message::new("cancel", "s"),
        Message::new("finish", "s"),
    ];
    t.ok(
        9733,
        samples
            .iter()
            .all(|m| Message::parse(&payload(m)).as_ref() == Some(m)),
    );
    let ex = Message::parse("ac=send;id=test;n=c29tZWZpbGU=;sz=3;d=AQID");
    t.ok(
        9734,
        ex == Message::parse("ac=send;id=test;n=c29tZWZpbGU;sz=3;d=AQID")
            && ex.is_some_and(|m| m.name == "somefile" && m.data == [1, 2, 3] && m.size == Some(3)),
    );
    t.ok(
        9735,
        Message::parse("ac=status;id=x;zz=12;pw=AAAA;st=T0s").is_some_and(|m| m.status == "OK"),
    );
    t.eq(
        9736,
        payload(&Message::new("send", "a b;c")),
        "ac=send;id=abc",
    );
    t.ok(
        9737,
        [
            "",
            "id=x",
            "ac=bogus;id=x",
            "ac=file;sz=12a",
            "ac=file;sz=1234567890123456789012",
            "ac=file;mod=9999999999999999999",
            "ac=file;n=@@@",
            "ac=file;n=//4",
            "ac=file;ft=pipe",
            "ac=data;d=A",
            &format!("ac=file;id={}", "a".repeat(300)),
            &format!("ac=data;d={}", "A".repeat(65546)),
        ]
        .iter()
        .all(|s| Message::parse(s).is_none()),
    );
    t.ok(
        9738,
        [
            ("OK", "OK"),
            ("STARTED", "STARTED"),
            ("PROGRESS", "PROGRESS"),
            ("CANCELED", "CANCELED"),
            ("EPERM:User refused the transfer", "EPERM"),
            ("ENOENT: Does not exist", "ENOENT"),
            ("Some error occurred", ""),
        ]
        .iter()
        .all(|&(s, want)| {
            let m = Message {
                status: s.into(),
                ..Message::new("status", "s")
            };
            Message::parse(&payload(&m)).is_some_and(|r| r.code() == want && r.status == s)
        }),
    );
    t.ok(
        9739,
        Message::parse("ac=status;sz=-1").is_some_and(|m| m.size.is_none()),
    );
}
fn encode(b: &[u8]) -> String {
    let m = Message {
        data: b.to_vec(),
        ..Message::new("data", "s")
    };
    payload(&m)
        .split_once(";d=")
        .map_or(String::new(), |(_, v)| v.to_owned())
}
fn b64(t: &mut Checks) {
    let samples: Vec<Vec<u8>> = (0..=20)
        .map(|n| {
            [0, 7, 255, 128, 61, 43]
                .into_iter()
                .cycle()
                .take(n)
                .collect()
        })
        .collect();
    t.ok(
        9740,
        samples
            .iter()
            .all(|b| decode64(&encode(b)).as_ref() == Some(b)),
    );
    t.ok(9741, samples.iter().all(|b| !encode(b).contains('=')));
    let dec = |s, b: &[u8]| decode64(s).as_deref() == Some(b);
    let bad = |strings: &[&str]| strings.iter().all(|s| decode64(s).is_none());
    t.ok(9742, dec("QQ==", b"A") && dec("QUI=", b"AB"));
    t.ok(9743, bad(&["QQ$=", "Q", "QUJDR"]));
    t.ok(
        9744,
        (4..8).all(|i| {
            let mut s = "QUJDQUJD".to_owned();
            s.replace_range(i..i + 1, "$");
            decode64(&s).is_none()
        }),
    );
    t.ok(9745, bad(&["QUJDQ$", "QUJD$Q"]));
    t.ok(
        9746,
        bad(&["QU\0D", "QU\u{80}D", "QU JD", "QUJD\nQUJD", "QUJD\r\n"]),
    );
    t.ok(9747, bad(&["QQ=Q", "QQ==QUJD"]));
    t.ok(9748, dec("QR", b"A") && dec("QUJ", b"AB"));
    t.ok(9749, dec("", b""));
    t.ok(9750, dec("====", b"") && dec("==", b""));
    let big = (0..=255).collect::<Vec<u8>>().repeat(16);
    t.ok(9751, dec(&encode(&big), &big));
}
fn path_cases(t: &mut Checks) {
    t.eq(
        9752,
        ["/home/u/a.txt", "/home/u/dir/", "x", "/"].map(|p| base(p).unwrap_or("")),
        ["a.txt", "dir", "x", ""],
    );
    t.ok(
        9753,
        safe_name("a.txt")
            && safe_name("my file")
            && [
                "",
                ".",
                "..",
                "a/b",
                "a\\b",
                "a\0b",
                "a\nb",
                &"x".repeat(256),
            ]
            .iter()
            .all(|n| !safe_name(n)),
    );
    t.ok(9754, !safe_name(&"日".repeat(100)));
    t.ok(
        9755,
        [
            "~/Downloads/",
            "Downloads",
            " /tmp/x// ",
            "~",
            "/",
            " ",
            "a\nb",
        ]
        .map(destination)
            == [
                Some("~/Downloads"),
                Some("~/Downloads"),
                Some("/tmp/x"),
                Some("~"),
                Some("/"),
                None,
                None,
            ]
            .map(|v| v.map(String::from)),
    );
    t.eq(9756, [join("~/D", "a"), join("/", "a")], ["~/D/a", "/a"]);
    for (id, s, want) in [
        (9757, "/home/u/a.txt", vec!["/home/u/a.txt"]),
        (
            9758,
            "'/home/u/My File.txt' '/home/u/b.png' ",
            vec!["/home/u/My File.txt", "/home/u/b.png"],
        ),
        (
            9759,
            "\"/a/x \\\"y\\\".txt\" /b/My\\ File",
            vec!["/a/x \"y\".txt", "/b/My File"],
        ),
        (
            9760,
            "file:///home/u/My%20File.txt\r\nfile://host/home/u/b%C3%A9.png\n",
            vec!["/home/u/My File.txt", "/home/u/bé.png"],
        ),
        (9761, "/a/x 'y'.txt\n/b/c d", vec!["/a/x 'y'.txt", "/b/c d"]),
        (9762, "'/a b'\n'/c'", vec!["/a b", "/c"]),
        (9763, "/home/u/My File.txt", vec!["/home/u/My File.txt"]),
    ] {
        t.eq(id, dropped(s).unwrap_or_default(), want);
    }
    t.ok(
        9764,
        [
            "hello world",
            "relative/path",
            "",
            " ",
            "/",
            "/a \x1b[31m",
            "~/a.txt",
        ]
        .iter()
        .all(|s| dropped(s).is_none()),
    );
    t.ok(
        9765,
        dropped(&"/a\n".repeat(101)).is_none() && dropped(&"'/a' ".repeat(101)).is_none(),
    );
    t.eq(
        9766,
        paths("~/a 'b c' file:///x%41").unwrap_or_default(),
        ["~/a", "b c", "/xA"],
    );
    t.ok(9767, paths("'abc").is_none());
    t.eq(
        9768,
        paths("file:///a%2/b%zz%41").unwrap_or_default(),
        ["/a%2/b%zzA"],
    );
    t.ok(
        9769,
        [
            "kitty(0.30.0)",
            "kitty(0.35.2)",
            "kitty(1.0.0)",
            "Kitty(0.40.1)",
        ]
        .into_iter()
        .all(supported),
    );
    t.ok(
        9770,
        ![
            "kitty(0.29.2)",
            "kitty(0.24.0)",
            "kitty(0.23.9)",
            "kitty(0.9.1)",
            "WezTerm 20240203",
            "tmux 3.4",
            "xterm(390)",
            "ghostty 1.1.0",
            "kitty",
            "kitty()",
            "kitty(abc)",
            "kitty(0.)",
            "kitty(99999.1)",
            "",
        ]
        .into_iter()
        .any(supported),
    );
    t.ok(9771, !Caps::default().transfer());
}
fn zlib(t: &mut Checks) {
    let text = (1..=6000)
        .map(|i| format!("line {i} of the transfer test\n"))
        .collect::<String>()
        .into_bytes();
    let noise = std::iter::successors(Some(7u32), |n| {
        Some(n.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff)
    })
    .take(70_000)
    .map(|n| n as u8)
    .collect::<Vec<_>>();
    let stream = |raw: &[u8]| {
        let mut z = Zlib::default();
        let mut out = vec![];
        for b in raw.chunks(PIECE) {
            out.extend(z.feed(b));
        }
        out.extend(z.finish());
        out
    };
    let ok = |raw: &[u8]| {
        let z = stream(raw);
        let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), &v| {
            let a = (a + u32::from(v)) % 65521;
            (a, (b + a) % 65521)
        });
        z.ends_with(&(b << 16 | a).to_be_bytes())
            && inflate::zlib(&z, raw.len() + 10).as_deref() == Ok(raw)
    };
    t.ok(9772, ok(&text));
    t.ok(9773, stream(&text).len() * 3 < text.len());
    t.ok(9774, ok(&noise) && stream(&noise).len() < noise.len() + 64);
    t.ok(9775, ok(&[]));
    t.ok(9776, ok(&[text.as_slice(), &noise, &text].concat()));
}
fn parse(t: &mut Checks) {
    let m = Message {
        file: "f1".into(),
        data: vec![0xab; 4096],
        ..Message::new("data", "s")
    };
    let wire = m.wire();
    // Decoder retains the OSC terminator. The transfer driver strips
    // exactly one ST or BEL before passing the payload to Message::parse.
    let reply = Reply(format!("]5113;{}\x1b\\", payload(&m)));
    let decode = |s: &str, n| {
        let mut d = Decoder::default();
        let mut out = Vec::new();
        for b in s.as_bytes().chunks(n) {
            out.extend(d.feed(b, false));
        }
        out.extend(d.feed(&[], true));
        out
    };
    t.eq(
        9777,
        decode(&format!("{wire}a"), 8192),
        [reply.clone(), Char('a')],
    );
    let status = "]5113;ac=status;id=x;st=T0s";
    t.eq(
        9778,
        decode("\x1b]5113;ac=status;id=x;st=T0s\x07b", 64),
        [Reply(format!("{status}\x07")), Char('b')],
    );
    t.eq(
        9779,
        decode(&format!("{wire}{wire}c"), 7),
        [reply.clone(), reply, Char('c')],
    );
    let other = decode("\x1b]52;c;aGk=\x07d", 64);
    t.eq(9780, other.first(), Some(&Unknown));
    t.eq(9781, other.get(1), Some(&Char('d')));
    t.eq(
        9782,
        decode(&format!("\x1b]5113;{}\x1b\\e", "A".repeat(70_000)), 4096),
        [Unknown, Char('e')],
    );
    t.eq(
        9783,
        decode("\x1b]5113;ac=status\x1b[A", 64),
        [Unknown, Nav(N::Up, NONE)],
    );
    let stalled = |active| {
        let mut d = Decoder::default();
        let mut out = d.feed(b"\x1b", false);
        if d.delay_ms(active).is_some_and(|ms| ms < 100) {
            out.extend(d.feed(&[], true));
        }
        out.extend(d.feed(b"]5113;ac=status;id=x;st=T0s\x1b\\", false));
        out.into_iter().next()
    };
    t.eq(9784, stalled(false), Some(Esc));
    t.eq(9785, stalled(true), Some(Reply(format!("{status}\x1b\\"))));
    t.eq(9786, stalled(false), Some(Esc));
}
pub(super) fn run(t: &mut Checks) {
    codec(t);
    b64(t);
    path_cases(t);
    zlib(t);
    parse(t);
    hub(t);
}

use super::{editor::keys, panel::SHIFT};
use crate::{
    editor::{Editor, Effect, test_hints},
    folder::original_dir_sort::{ROOT, entry, folder, get, view},
    transfer::Task,
};
use std::path::Path;
pub(crate) fn shown(on: bool) -> Editor {
    let mut e = view(vec![
        entry("src", true, 0),
        entry("README.md", false, 120),
        entry("main.hs", false, 4000),
    ]);
    if on {
        e.caps.receive("P>|kitty(0.35.2)");
    }
    e
}
pub(crate) fn menu(mut e: Editor, file: &str) -> Editor {
    get(&mut e).reveal(&Path::new(ROOT).join(file));
    e.update(Function(10, SHIFT));
    e
}
fn has(e: &Editor, s: &str) -> bool {
    e.menu
        .as_ref()
        .is_some_and(|m| m.items.iter().any(|i| i.label == s))
}
fn choose(e: &mut Editor, s: &str) {
    if let Some(m) = e.menu.as_mut()
        && let Some(i) = m.items.iter().position(|i| i.label == s)
    {
        m.selected = i;
        e.update(Enter);
    }
}
pub(crate) fn busy(upload: bool) -> Editor {
    let mut e = shown(true);
    e.transfer.active = Some(upload);
    e
}
pub(crate) fn hint(e: &Editor, s: &str) -> bool {
    test_hints(e).iter().any(|(_, l, _)| l == s)
}
fn hub(t: &mut Checks) {
    let file = "README.md";
    let dl = "Download to This Computer…";
    let upload = "Upload into Folder…";
    let off = menu(shown(false), file);
    t.ok(
        9787,
        off.menu
            .as_ref()
            .is_some_and(|m| !m.items.iter().any(|i| i.label.contains("Computer"))),
    );
    let mut e = menu(shown(true), file);
    t.ok(9788, has(&e, dl));
    let mut dir = menu(shown(true), "src");
    t.ok(9789, has(&dir, dl) && has(&dir, upload));
    choose(&mut e, dl);
    t.ok(
        9790,
        e.dialog.as_ref().is_some_and(|d| {
            matches!(d.kind, crate::dialog::Kind::Download(_)) && d.value(0) == "~/Downloads/"
        }),
    );
    keys(&mut e, "Desktop".chars().map(Char));
    t.eq(
        9791,
        e.update(Enter),
        [Effect::Transfer(Task::Download(
            vec!["/w/proj/README.md".into()],
            "~/Desktop".into(),
        ))],
    );
    t.eq(9792, e.transfer.destination, "Desktop");
    choose(&mut dir, upload);
    keys(&mut dir, "~/a.png 'b c.txt'".chars().map(Char));
    t.eq(
        9793,
        dir.update(Enter),
        [Effect::Transfer(Task::Upload(
            vec!["~/a.png".into(), "b c.txt".into()],
            "/w/proj/src".into(),
        ))],
    );
    t.ok(
        9794,
        busy(false).update(Esc).contains(&Effect::CancelTransfer),
    );
    t.ok(9795, has(&menu(busy(false), file), "Cancel Transfer"));
    let mut e = busy(false);
    e.update(Ctrl('a'));
    t.ok(
        9796,
        folder(&e).marks.len() > 1
            && !e.update(Esc).contains(&Effect::CancelTransfer)
            && folder(&e).marks.is_empty(),
    );
    let drop = |on, s: &str| shown(on).update(Paste(s.into()));
    t.eq(
        9798,
        drop(true, "'/Users/me/a b.png' /Users/me/c.txt"),
        [Effect::DropOffer(
            vec!["/Users/me/a b.png".into(), "/Users/me/c.txt".into()],
            ROOT.into(),
        )],
    );
    t.ok(
        9799,
        drop(false, "/Users/me/a.png")
            .into_iter()
            .chain(drop(true, "just some text"))
            .all(|f| !matches!(f, Effect::DropOffer(..))),
    );
    let offer = |n| {
        let mut e = shown(true);
        e.offer_upload(
            ["/Users/me/a.png", "/Users/me/Photos"]
                .into_iter()
                .take(n)
                .map(String::from)
                .collect(),
            ROOT.into(),
        );
        e
    };
    let mut e = offer(1);
    t.ok(
        9800,
        e.dialog
            .as_ref()
            .is_some_and(|d| matches!(d.kind, crate::dialog::Kind::DropUpload(..)))
            && e.update(Enter)
                == [Effect::Transfer(Task::Upload(
                    vec!["/Users/me/a.png".into()],
                    ROOT.into(),
                ))],
    );
    let title = |n| offer(n).dialog.unwrap().title;
    t.ok(
        9801,
        title(2).starts_with("Upload 2 items here?") && title(1).starts_with("Upload 1 item here?"),
    );
    let mut e = offer(1);
    t.ok(9802, e.update(Esc).is_empty() && e.dialog.is_none());
    let mut e = busy(true);
    t.ok(
        9805,
        hint(&e, "StopAfterFile")
            && !hint(&e, "StopTransfer")
            && e.update(Esc).contains(&Effect::CancelTransfer),
    );
    let mut e = Editor::new(40, 120, Default::default());
    e.caps.receive("P>|kitty(0.35.2)");
    e.transfer.active = Some(false);
    t.ok(
        9807,
        !e.update(Esc).contains(&Effect::CancelTransfer) && !hint(&e, "StopTransfer"),
    );
    let mut e = busy(false);
    e.file_work = true;
    let first = e.update(Esc);
    t.ok(
        9811,
        hint(&e, "Stop") && !hint(&e, "StopTransfer") && !first.contains(&Effect::CancelTransfer),
    );
    t.eq(9812, first, [Effect::CancelFiles]);
    let mut e = busy(false);
    e.update(Ctrl('l'));
    t.ok(
        9816,
        folder(&e).location.is_some()
            && !e.update(Esc).contains(&Effect::CancelTransfer)
            && folder(&e).location.is_none(),
    );
    let mut e = shown(true);
    e.update(Ctrl('l'));
    let fx = e.update(Paste("/Users/me/a.png".into()));
    t.ok(
        9818,
        !fx.iter().any(|f| matches!(f, Effect::DropOffer(..))) && folder(&e).location.is_some(),
    );
}
