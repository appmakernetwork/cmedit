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
                        underline: 0,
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
                Event::Clipboard("abc".into()),
                Event::Notify(String::new(), "notice".into())
            ]
        );
        assert_eq!(rows(&v)[0], "hello   中e\u{301}💡red");
        assert_eq!(v.view(0, 0)[13].paint.fg, 0x1501007);
        assert_eq!(v.title, "Hi");
        assert_eq!(rows(&v)[2], "end");
    }
    let mut v = run(2, 20, "\x1b]2;");
    v.feed(&[b'x'; 8000]);
    v.feed(b"\x07");
    assert_eq!(v.title.len(), 4096);
    // Excessive packets are dropped whole, including their prefix.
    v.feed(b"\x1b]2;prior\x07\x1b]2;");
    v.feed(&[b'x'; 150000]);
    v.feed(b"\x07Z");
    assert_eq!(v.title, "prior");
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

fn replies(v: &mut Vt, bytes: &[u8]) -> Vec<u8> {
    bytes
        .chunks(1)
        .flat_map(|chunk| v.feed(chunk))
        .flat_map(|ev| match ev {
            Event::Reply(data) => data,
            other => panic!("Unexpected {other:?}"),
        })
        .collect()
}

#[test]
fn child_probes_see_only_available_geometry_and_capabilities() {
    let mut v = Vt::new(10, 40, 100);
    assert_eq!(
        replies(&mut v, b"\x1b[c\x1b[?1;1S\x1b[16t\x1b[?1016$p\x1b[?80$p"),
        b"\x1b[?62;22c\x1b[?1016;0$y\x1b[?80;0$y"
    );
    v.set_host(None, true);
    assert_eq!(
        replies(&mut v, b"\x1bZ\x1b[?1006h\x1b[?1016h\x1b[?1006$p"),
        b"\x1b[?62;22c\x1b[?1006;1$y"
    );
    v.set_host(Some((10, 20)), false);
    assert_eq!(
        replies(&mut v, b"\x1b[16t\x1b[14t\x1b[18t\x1b[?2;1S\x1b[?1016$p"),
        b"\x1b[6;20;10t\x1b[4;200;400t\x1b[8;10;40t\x1b[?1016;2$y"
    );
    v.set_host(Some((10, 20)), true);
    assert_eq!(
        replies(
            &mut v,
            b"\x1bc\x1b[c\x1b[?1;1S\x1b[?2;4S\x1b[?1;5S\x1b[?9;1S"
        ),
        b"\x1b[?62;4;22c\x1b[?1;0;1024S\x1b[?2;0;400;200S\x1b[?1;2;0S\x1b[?9;1;0S"
    );
    assert_eq!(
        replies(
            &mut v,
            b"\x1b[?80h\x1b[?80$p\x1b[?8452$p\x1b[?1006;1016h\x1b[?1006$p\x1b[?1016$p"
        ),
        b"\x1b[?80;1$y\x1b[?8452;2$y\x1b[?1006;2$y\x1b[?1016;1$y"
    );
    v.feed(b"\x1b[?1016l");
    assert_eq!(v.modes.mouse_encoding, 0);
    assert!(!v.modes.sgr_mouse && !v.modes.pixel_mouse);
}

#[test]
fn child_status_strings_cursor_and_pointer_are_bounded_and_sanitized() {
    let mut v = Vt::new(10, 40, 100);
    assert_eq!(
        replies(
            &mut v,
            b"\x1b[2;5r\x1bP$qr\x1b\\\x1b[5 q\x1bP$q q\x1b\\\x1b[?12l\x1bP$q q\x1b\\"
        ),
        b"\x1bP1$r2;5r\x1b\\\x1bP1$r5 q\x1b\\\x1bP1$r6 q\x1b\\"
    );
    assert_eq!(
        replies(
            &mut v,
            b"\x1bP$q\"p\x1b\\\x1bP$qm\x1b\\\x1b[1m\x1bP$qm\x1b\\\x1bP$qzz\x1b\\"
        ),
        b"\x1bP1$r62;1\"p\x1b\\\x1bP1$r0m\x1b\\\x1bP0$r\x1b\\\x1bP0$r\x1b\\"
    );
    assert_eq!(
        replies(&mut v, b"\x1b]12;#ff8000\x07\x1b]12;?\x07"),
        b"\x1b]12;rgb:ffff/8080/0000\x07"
    );
    v.feed(
        b"\x1b]12;rgb:00/80/ff\x1b\\\x1b]12;broken\x07\x1b]22;zoom-in\x07\x1b]22;?__current__\x07",
    );
    assert_eq!(v.pointer(), Some("zoom-in"));
    assert_eq!(v.cursor_color(), Some([0, 128, 255]));
    v.feed(b"\x1b]112\x07");
    assert_eq!(v.cursor_color(), None);
    for shape in [
        "",
        "bad name",
        "x;echo",
        "123456789012345678901234567890123",
        "☃",
    ] {
        v.feed(format!("\x1b]22;text\x07\x1b]22;{shape}\x07").as_bytes());
        assert_eq!(v.pointer(), None);
    }
}

#[test]
fn child_keyboard_stack_resets_and_legacy_keys() {
    let mut v = Vt::new(4, 12, 0);
    v.feed(b"\x1b[20h");
    assert_eq!(v.encode(&Key::ModEnter), b"\r");
    assert_eq!(v.encode(&Key::Enter), b"\r\n");
    assert_eq!(v.encode(&Key::Ctrl('~')), b"\x1e");
    assert_eq!(v.paste("a\r\nb"), b"a\r\rb");
    v.feed(b"\x1b[=31u\x1b[?1;1004;2004h\x1b[!p");
    assert_eq!(v.keyboard(), 29);
    assert!(!v.modes.app_cursor && v.modes.focus && v.modes.paste);
    assert_eq!(v.encode(&Key::Char('É')), b"\x1b[233:201;2;201u");
    assert_eq!(v.encode(&Key::Alt('A')), b"\x1b[97:65;4u");
    assert_eq!(v.encode(&Key::Alt('\x01')), b"\x1b[97;7u");
    assert_eq!(v.encode(&Key::CtrlShift('`')), b"\x1b[96;6u");
    assert_eq!(v.encode(&Key::Char('K')), b"\x1b[8490;;8490u");
    assert_eq!(v.encode(&Key::Function(3, Mods::default())), b"\x1b[13~");
    v.feed(b"\x1b[<u");
    assert_eq!(v.keyboard(), 0);
    for _ in 0..17 {
        v.feed(b"\x1b[>5u");
    }
    v.feed(b"\x1b[<16u");
    assert_eq!(v.keyboard(), 5);
    v.feed(b"\x1b[<u");
    assert_eq!(v.keyboard(), 0);
}
