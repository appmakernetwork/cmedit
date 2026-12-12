//! Original recording fixtures and behavior examples from CMeDit VtSpec.
use cmedit_rs::{
    input::{Button, Key, Mods, Mouse, Nav},
    vt::{Event, Paint, REVERSE, Vt, text},
};

fn run(h: usize, w: usize, s: &str) -> Vt {
    let mut vt = Vt::new(h, w, 100);
    vt.feed(s.as_bytes());
    vt
}
fn rows(v: &Vt) -> Vec<String> {
    (0..v.rows()).map(|y| text(&v.view(0, y))).collect()
}
fn programs() -> [(&'static [u8], &'static [u8]); 5] {
    [
        (include_bytes!("fixtures/vt/bash.bin"), b""),
        (include_bytes!("fixtures/vt/ls.bin"), b""),
        (
            include_bytes!("fixtures/vt/vim.bin"),
            b"\x1b[24;1H\x1b[K\x1b[24;1H:q",
        ),
        (include_bytes!("fixtures/vt/less.bin"), b"\r\x1b[K\x1b[?1l"),
        (include_bytes!("fixtures/vt/top.bin"), b"\x1b[?1l\x1b>"),
    ]
}
#[test]
fn captured_program_screens() {
    for (i, (bytes, quit)) in programs().into_iter().enumerate() {
        let mut v = Vt::new(24, 80, 100);
        let n = if quit.is_empty() {
            bytes.len()
        } else {
            bytes.windows(quit.len()).position(|s| s == quit).unwrap()
        };
        v.feed(&bytes[..n]);
        let s = rows(&v);
        match i {
            0 => {
                assert_eq!(s[..4], ["$ echo hXello", "hXello", "$ exit", "exit"]);
                assert!(!v.modes.paste)
            }
            1 => {
                assert_eq!(
                    s[0].split_whitespace().collect::<Vec<_>>(),
                    ["adir", "link", "plain.txt", "run.sh"]
                );
                assert_eq!(
                    v.view(0, 0)[0].paint,
                    Paint {
                        fg: 5,
                        bg: 0,
                        flags: 1
                    }
                );
                assert_eq!(v.cursor(), Some((1, 0)))
            }
            2 | 3 => {
                let start = if i == 2 { 1 } else { 3 };
                for (j, line) in s.iter().take(23).enumerate() {
                    assert_eq!(*line, format!("line {} of the sample file", j + start))
                }
                if i == 2 {
                    assert!(s[23].starts_with("\"sample.txt\" 40 lines"));
                    assert!(v.modes.app_cursor && v.modes.app_keypad && v.modes.paste);
                    assert_eq!(v.cursor(), None)
                } else {
                    assert_eq!(s[23], ":");
                    assert_eq!(v.cursor(), Some((23, 1)))
                }
                assert!(v.alternate());
            }
            _ => {
                assert!(s[0].starts_with("top - ") && s[1].starts_with("Tasks:"));
                assert!(s.iter().any(|l| l.contains("sleep")));
                let hdr = s.iter().position(|l| l.contains("PID USER")).unwrap();
                assert_ne!(v.view(0, hdr)[4].paint.flags & REVERSE, 0)
            }
        }
        v.feed(&bytes[n..]);
        if i == 2 || i == 3 {
            assert!(!v.alternate() && rows(&v).iter().all(|s| s.is_empty()));
        }
        if i == 4 {
            assert_eq!(v.cursor(), Some((23, 0)))
        }
    }
}
#[test]
fn chunk_boundaries_and_untrusted_control_strings() {
    let s = "hello\t中e\u{301}💡\x1b[1;38:2::80:16:7mred\x1b[6n\x1b[?2004h\x1b[?2004$p\x1b]0;Hi\x1b\\\x1b]52;c;YWJj\x07\x1b]9;notice\x07\x1bPignored\x1b\\\x1b[3;1Hend";
    for step in 1..=s.len() {
        let mut v = Vt::new(5, 24, 8);
        let ev: Vec<_> = s.as_bytes().chunks(step).flat_map(|b| v.feed(b)).collect();
        assert_eq!(
            ev,
            [
                Event::Reply(b"\x1b[1;17R".to_vec()),
                Event::Reply(b"\x1b[?2004;1$y".to_vec()),
                Event::Notify("notice".into())
            ]
        );
        assert_eq!(rows(&v)[0], "hello   中e\u{301}💡red");
        assert_eq!(v.view(0, 0)[13].paint.fg, 0x1501007);
        assert_eq!(v.title, "Hi");
        assert_eq!(rows(&v)[2], "end");
    }
    let mut v = run(2, 20, "\x1b]2;");
    v.feed(&[b'x'; 150000]);
    v.feed(b"\x07Z");
    assert_eq!(v.title.len(), 4096);
    assert_eq!(v.all_text(), "Z");
}
#[test]
fn unicode_width_continuations_and_split_deletions() {
    let v = run(3, 6, "a中\u{301}b");
    assert_eq!(v.view(0, 0)[2].ch, '\0');
    assert_eq!(v.view(0, 0)[1].marks(), "\u{301}");
    for (s, want) in [
        ("中\rx", "x"),
        ("中\r\x1b[Cy", " y"),
        ("a中b\x1b[1;3H\x1b[@", "a   b"),
        ("a中bc\x1b[1;3H\x1b[P", "a bc"),
    ] {
        assert_eq!(rows(&run(3, 6, s))[0], want)
    }
    let v = run(2, 5, "abcd中x");
    assert_eq!(v.line(0), Some(("abcd".into(), true)));
    assert_eq!(v.all_text(), "abcd中x");
}
#[test]
fn primary_history_is_bounded_and_restored() {
    let mut v = Vt::new(3, 120, 10000);
    for i in 0..20000 {
        v.feed(format!("L{i}\r\n").as_bytes());
    }
    assert_eq!(v.history_len(), 10000);
    assert_eq!(v.first(), 9998);
    assert!(v.history_bytes() < 2 * 1024 * 1024);
    assert_eq!(v.range((19996, 1), (19998, 3)), "19996\nL19997\nL19");
    v.feed(b"\x1b[?1049h\x1b[HALT");
    assert_eq!(v.max_scroll(), 0);
    assert_eq!(v.all_text(), "ALT");
    v.feed(b"\x1b[?1049l\x1b[3J");
    assert_eq!(v.history_len(), 0);
    assert_eq!(v.first(), 19998);
    let mut v = run(5, 10, "1\r\n2\r\n3\r\n4\r\n5");
    v.resize(3, 10);
    assert_eq!(rows(&v), ["3", "4", "5"]);
    v.resize(5, 10);
    assert_eq!(rows(&v), ["1", "2", "3", "4", "5"]);
}
#[test]
fn keyboard_and_mouse_protocols() {
    let mut v = Vt::new(3, 10, 0);
    assert_eq!(v.encode(&Key::Ctrl('c')), b"\x03");
    v.feed(b"\x1b[?1h\x1b[?1002;1006;2004h");
    assert_eq!(v.encode(&Key::Nav(Nav::Up, Mods::default())), b"\x1bOA");
    assert_eq!(v.paste("a\x1b[201~\u{9b}b"), b"\x1b[200~a[201~b\x1b[201~");
    let m = Mouse {
        x: 3,
        y: 1,
        button: Button::Left,
        pressed: true,
        drag: true,
        mods: Mods {
            ctrl: true,
            ..Default::default()
        },
        clicks: 1,
    };
    assert_eq!(v.mouse(m), b"\x1b[<48;4;2M");
    assert_eq!(
        v.feed(b"\x1b[>31u\x1b[?u"),
        [Event::Reply(b"\x1b[?29u".to_vec())]
    );
    assert_eq!(v.encode(&Key::Char('A')), b"\x1b[97:65;2;65u");
    assert_eq!(v.encode(&Key::CtrlShift('f')), b"\x1b[102:70;6u");
    v.feed(b"\x1b[?1049h");
    assert_eq!(v.keyboard(), 0);
    v.feed(b"\x1b[?1049l");
    assert_eq!(v.keyboard(), 29);
}

#[test]
fn deletion_does_not_splice_unrelated_glyph_halves() {
    assert_eq!(rows(&run(2, 10, "中文abcd\x1b[2G\x1b[2P"))[0], "  abcd");
    assert_eq!(rows(&run(3, 4, "abcd\x1b[TX")), ["", "Xbcd", ""]);
}
#[test]
fn arbitrary_fragments_and_resizes_preserve_invariants() {
    let mut state = 8363u64;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 32) as usize
    };
    let tokens: &[&[u8]] = &[
        b"\x1b[?1049h",
        b"\x1b[?1049l",
        b"\x1b[3;6r",
        b"\x1b[99999999999L",
        b"\x1b[2D",
        b"\x1b]8;;test\x07",
        "中💡e\u{301}".as_bytes(),
        b"\x1b[?6h",
        b"\x1b[4h",
        b"\x1b[2P",
        b"\x1b[?7l",
        b"\x1b[?25h",
        b"\x1b[1;2H",
        b"\x1b[?7h",
        b"\x1b[J",
        b"\x1b[4:3;48:2::1:2:3m",
        b"\x1b8",
        b"\x1b7",
        b"\x1b[2@",
        b"\r\n",
    ];
    let mut v = Vt::new(5, 20, 8);
    for i in 0..30000 {
        match next() % 15 {
            0 => v.resize(next() % 10, next() % 40),
            1..=5 => {
                v.feed(&[next() as u8]);
            }
            _ => {
                v.feed(tokens[next() % tokens.len()]);
            }
        }
        if i % 32 != 0 {
            continue;
        }
        assert!(v.history_len() <= 8);
        if let Some((y, x)) = v.cursor() {
            assert!(y < v.rows() && x < v.cols())
        }
        for y in 0..v.rows() {
            let row = v.view(0, y);
            assert_eq!(row.len(), v.cols());
            for (x, g) in row.iter().enumerate() {
                assert_eq!(g.ch == '\0', x != 0 && row[x - 1].wide());
                if g.wide() {
                    assert!(x + 1 < row.len())
                }
            }
        }
    }
}
