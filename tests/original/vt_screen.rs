//! VtSpec. Assert screen text, cell attributes, replies and absolute lines
//! separately, including events that should leave no trace on screen.
use super::Checks;
use crate::vt::{self, Paint, Vt, text};
fn term(h: usize, w: usize, s: &str) -> Vt {
    let mut v = Vt::new(h, w, 100);
    v.feed(s.as_bytes());
    v
}
fn first<const N: usize>(v: &Vt) -> [String; N] {
    std::array::from_fn(|y| text(&v.view(0, y)))
}
fn cells(v: &Vt, n: usize) -> String {
    v.view(0, 0)[..n].iter().map(|g| g.ch).collect()
}
fn printing(t: &mut Checks) {
    let v = term(5, 10, "hello");
    t.ok(7126, first(&v) == ["hello"] && v.cursor() == Some((0, 5)));
    let v = term(5, 10, "abcdefghijkl");
    t.ok(
        7127,
        first(&v) == ["abcdefghij", "kl"] && v.cursor() == Some((1, 2)),
    );
    t.ok(
        7128,
        v.line(0) == Some(("abcdefghij".into(), true)) && v.line(1) == Some(("kl".into(), false)),
    );
    let full = |s: &str| term(5, 10, &format!("abcdefghij{s}"));
    t.eq(7129, full("").cursor(), Some((0, 9)));
    let v = full("\r\nX");
    t.ok(
        7130,
        first(&v) == ["abcdefghij", "X", ""] && v.line(0).map(|l| l.1) == Some(false),
    );
    t.eq(7131, first::<2>(&full("X")), ["abcdefghij", "X"]);
    t.eq(7132, first::<2>(&full("\x1b[1;1HX")), ["Xbcdefghij", ""]);
    let v = term(5, 10, "\x1b[?7labcdefghijkl");
    t.ok(
        7133,
        first(&v) == ["abcdefghil", ""] && v.cursor() == Some((0, 9)),
    );
    let v = term(3, 10, "中文x");
    t.ok(
        7134,
        cells(&v, 5) == "中\0文\0x" && v.cursor() == Some((0, 5)) && first(&v) == ["中文x"],
    );
    let v = term(3, 5, "abcd中");
    t.ok(
        7135,
        first(&v) == ["abcd", "中"]
            && v.cursor() == Some((1, 2))
            && v.line(0).map(|l| l.1) == Some(true)
            && v.view(0, 0)[4].ch == ' ',
    );
    t.eq(7136, cells(&term(3, 10, "中\rx"), 2), "x ");
    t.eq(7137, cells(&term(3, 10, "中\r\x1b[Cy"), 2), " y");
    let v = term(3, 10, "e\u{301}x");
    t.ok(
        7138,
        cells(&v, 2) == "ex"
            && v.view(0, 0)[0].marks() == "\u{301}"
            && v.cursor() == Some((0, 2))
            && v.line(0) == Some(("e\u{301}x".into(), false)),
    );
    t.eq(
        7139,
        term(3, 10, "中\u{301}").view(0, 0)[0].marks(),
        "\u{301}",
    );
    let v = term(3, 5, "abcde\u{301}");
    t.ok(
        7140,
        v.view(0, 0)[4].marks() == "\u{301}" && v.cursor() == Some((0, 4)),
    );
    t.eq(
        7141,
        term(3, 10, &format!("a{}", "\u{301}".repeat(50))).view(0, 0)[0]
            .marks()
            .chars()
            .count(),
        8,
    );
    t.eq(7142, first::<1>(&term(3, 10, "a\u{200b}b")), ["ab"]);
    let bytes = |b: &[u8]| {
        let mut v = Vt::new(3, 20, 10);
        v.feed(b);
        v
    };
    t.eq(7143, first::<1>(&bytes(b"a\xffb")), ["a�b"]);
    t.eq(
        7144,
        first::<1>(&bytes(b"\xc0\x80A\xe2\x82A\xed\xa0\x80Z")),
        ["��A�A���Z"],
    );
    t.eq(7145, cells(&bytes(b"\xf0\x9f\x98\x80A"), 3), "😀\0A");
    t.eq(7146, first::<1>(&bytes(b"abc\xc2\x9b1;1HX")), ["Xbc"]);
    t.ok(
        7147,
        ('\u{2500}'..='\u{259f}').all(|c| crate::width::char_width(c) == 1)
            && ('\u{4e00}'..='\u{9fff}')
                .chain('\u{ac00}'..='\u{d7a3}')
                .all(|c| crate::width::char_width(c) == 2),
    );
    t.eq(7148, first::<1>(&term(3, 10, "a\x7f\0b")), ["ab"]);
}
fn controls(t: &mut Checks) {
    let at = |w, s: &str| term(3, w, s).cursor();
    t.ok(
        7149,
        first(&term(3, 10, "abc\x08X")) == ["abX"] && at(10, "\x08\x08") == Some((0, 0)),
    );
    t.eq(7150, first::<1>(&term(3, 5, "abcde\x08X")), ["abcXe"]);
    t.eq(7151, term(3, 20, "a\tb").view(0, 0)[8].ch, 'b');
    t.eq(7152, at(10, &"\t".repeat(20)), Some((0, 9)));
    t.eq(7153, first::<2>(&term(3, 10, "ab\ncd")), ["ab", "  cd"]);
    let v = term(3, 10, "\x1b[20hab\ncd");
    t.ok(7154, first(&v) == ["ab", "cd"] && v.modes.newline);
    t.eq(
        7155,
        first::<3>(&term(3, 10, "a\x0bb\x0cc")),
        ["a", " b", "  c"],
    );
    t.eq(
        7156,
        term(3, 20, "\x1b[3g\x1b[4G\x1bH\r\tX").view(0, 0)[3].ch,
        'X',
    );
    t.eq(7157, at(20, "\x1b[3g\t"), Some((0, 19)));
    t.eq(7158, at(30, "\x1b[9G\x1b[g\r\t"), Some((0, 16)));
    t.eq(7159, at(20, "\x1b[2I"), Some((0, 16)));
    t.eq(
        7160,
        [at(20, "\x1b[10G\x1b[Z"), at(20, "\x1b[10G\x1b[5Z")],
        [Some((0, 8)), Some((0, 0))],
    );
    t.eq(7161, first::<1>(&term(3, 10, "\x1b[3\x181;1Hx")), ["1;1Hx"]);
    t.eq(7162, first::<2>(&term(3, 10, "ab\x1b[\n2Dx")), ["ab", "x"]);
    let cursor = |s: &str| term(10, 20, s).cursor();
    t.eq(7163, term(10, 20, "\x1b[5;7HX").view(0, 4)[6].ch, 'X');
    t.eq(7164, cursor("\x1b[99;99H"), Some((9, 19)));
    t.eq(
        7165,
        [cursor("\x1b[5;5H\x1b[H"), cursor("\x1b[;5H")],
        [Some((0, 0)), Some((0, 4))],
    );
    let at = |s: &str| cursor(&format!("\x1b[5;5H\x1b[{s}"));
    t.eq(
        7166,
        ["2A", "3B", "2C", "10D", "0A", "99B"].map(at),
        [(2, 4), (7, 4), (4, 6), (4, 0), (3, 4), (9, 4)].map(Some),
    );
    t.eq(7167, ["2E", "F"].map(at), [(6, 0), (3, 0)].map(Some));
    t.eq(
        7168,
        ["3G", "5`", "2a"].map(at),
        [(4, 2), (4, 4), (4, 6)].map(Some),
    );
    t.eq(7169, ["2d", "2e"].map(at), [(1, 4), (6, 4)].map(Some));
    t.eq(7170, at("2;3f"), Some((1, 2)));
    t.eq(7171, cursor("\x1b[3;6r\x1b[5;1H\x1b[10A"), Some((2, 0)));
    t.eq(7172, cursor("\x1b[3;6r\x1b[2;1H\x1b[5A"), Some((0, 0)));
    t.eq(7173, cursor("\x1b[3;6r\x1b[4;1H\x1b[10B"), Some((5, 0)));
}
fn erase(t: &mut Checks) {
    let ed = |suffix: &str| {
        term(
            3,
            5,
            &format!("abcde\r\nfghij\r\nklmno\x1b[2;3H\x1b[{suffix}"),
        )
    };
    t.eq(7174, first::<3>(&ed("J")), ["abcde", "fg", ""]);
    t.eq(7175, first::<3>(&ed("1J")), ["", "   ij", "klmno"]);
    t.ok(
        7176,
        first(&ed("2J")) == ["", "", ""] && ed("2J").cursor() == Some((1, 2)),
    );
    let row = |w, s: &str| text(&term(3, w, s).view(0, 0));
    t.eq(
        7177,
        ["K", "1K", "2K"].map(|k| row(5, &format!("abcde\x1b[1;3H\x1b[{k}"))),
        ["ab", "   de", ""],
    );
    t.eq(7178, row(5, "abcde\x1b[1;2H\x1b[2X"), "a  de");
    let v = term(3, 5, "\x1b[1;4;41m\x1b[2J");
    let c = &v.view(0, 1)[1];
    t.eq(
        7179,
        (c.ch, c.paint),
        (
            ' ',
            Paint {
                bg: 2,
                ..Paint::default()
            },
        ),
    );
    t.eq(7180, first::<2>(&term(3, 5, "abcde\x1b[KX")), ["abcdX", ""]);
    for (id, w, s, want) in [
        (7181, 5, "abcde\x1b[1;2H\x1b[2@", "a  bc"),
        (7182, 6, "ae\u{301}b\x1b[1;3H\x1b[@", "ae\u{301} b"),
        (7183, 5, "abcde\x1b[1;2H\x1b[2P", "ade"),
        (7184, 6, "a中b\x1b[1;3H\x1b[@", "a   b"),
        (7185, 6, "a中bc\x1b[1;3H\x1b[P", "a bc"),
    ] {
        t.eq(id, row(w, s), want)
    }
    let four = |s: &str| term(4, 5, &format!("a\r\nb\r\nc\r\nd\x1b[{s}"));
    let rows = |s| first::<4>(&four(s));
    let v = four("2;3H\x1b[L");
    t.ok(
        7186,
        first(&v) == ["a", "", "b", "c"] && v.cursor() == Some((1, 0)),
    );
    t.eq(7187, rows("2;1H\x1b[M"), ["a", "c", "d", ""]);
    t.eq(7188, rows("1;3r\x1b[2;1H\x1b[L"), ["a", "", "b", "d"]);
    let v = four("1;2r\x1b[4;3H\x1b[L");
    t.ok(
        7189,
        first(&v) == ["a", "b", "c", "d"] && v.cursor() == Some((3, 2)),
    );
    t.ok(
        7190,
        rows("S") == ["b", "c", "d", ""]
            && rows("T") == ["", "a", "b", "c"]
            && rows("2;3r\x1b[S") == ["a", "c", "", "d"],
    );
    t.eq(
        7191,
        [four("2S").history_len(), four("2T").history_len()],
        [2, 0],
    );
    t.eq(7192, row(10, "a\x1b[3b"), "aaaa");
    t.eq(7193, row(10, "中\x1b[2b"), "中中中");
    t.eq(7194, first::<2>(&term(3, 5, "x\x1b[6b")), ["xxxxx", "xx"]);
    t.eq(
        7195,
        ["a\x1b[2b\x1b[2b", "a\x1b[Ab\x1b[b", "a\r\x1b[b"].map(|s| row(10, s)),
        ["aaa", "abb", "a"],
    );
    t.ok(
        7196,
        ["0T", "1;1T"]
            .into_iter()
            .all(|s| rows(s) == ["a", "b", "c", "d"]),
    );
    t.eq(
        7197,
        ["4;1H", "?6h\x1b[2;1H"].map(|s| term(8, 5, &format!("\x1b[3;6r\x1b[{s}\x1b[9e")).cursor()),
        [Some((7, 0)), Some((5, 0))],
    );
    t.eq(
        7198,
        first::<2>(&term(3, 5, "\x1b[?7labcde\x1b[?7hX")),
        ["abcde", "X"],
    );
    t.eq(
        7199,
        ["abcd中", "abc中"].map(|s| row(5, &format!("\x1b[?7l{s}"))),
        ["abcd", "abc中"],
    );
    t.eq(
        7200,
        first::<2>(&term(3, 10, "abcdefghij\x1b[ZX")),
        ["abcdefghij", "X"],
    );
    t.eq(
        7201,
        first::<2>(&term(3, 5, "abcde\x1b[5KX")),
        ["abcde", "X"],
    );
    t.eq(
        7202,
        first::<2>(&term(3, 5, "abcde\x1b[!p\x1b[uX")),
        ["abcde", "X"],
    );
    t.eq(7203, first::<2>(&term(2, 3, "\x1b#8")), ["EEE", "EEE"]);
}
pub(super) fn run(t: &mut Checks) {
    printing(t);
    controls(t);
    erase(t);
    region(t);
    alternate(t);
    modes(t);
    sgr(t);
    queries(t);
    events(t);
    scrollback(t);
    resize(t);
}

fn region(t: &mut Checks) {
    let five = |s: &str| term(5, 5, &format!("1\r\n2\r\n3\r\n4\r\n5\x1b[{s}"));
    t.eq(7204, five("2;4r").cursor(), Some((0, 0)));
    t.eq(
        7205,
        first::<5>(&five("2;4r\x1b[4;1H\n")),
        ["1", "3", "4", "", "5"],
    );
    t.eq(
        7206,
        first::<5>(&five("2;4r\x1b[2;1H\x1bM")),
        ["1", "", "2", "3", "5"],
    );
    t.eq(
        7207,
        first::<3>(&term(3, 5, "a\r\nb\x1b[H\x1bM")),
        ["", "a", "b"],
    );
    t.eq(7208, five("2;4r\x1b[4;1H\n\n\n").history_len(), 0);
    t.eq(
        7209,
        first::<5>(&five("1;3r\x1b[5;1H\n")),
        ["1", "2", "3", "4", "5"],
    );
    t.eq(
        7210,
        term(5, 5, "\x1b[3;3H\x1b[4;2r").cursor(),
        Some((2, 2)),
    );
    let mut v = five("2;4r\x1b[?6h\x1b[1;1HX");
    t.eq(7211, text(&v.view(0, 1)), "X");
    t.eq(7213, replies(&mut v, "\x1b[6n"), ["\x1b[1;2R"]);
    v.feed(b"\x1b[9;1H");
    t.eq(7212, v.cursor(), Some((3, 0)));
    t.eq(7214, term(5, 5, "\x1b[3;5r\x1b[?6h").cursor(), Some((2, 0)));
    let v = term(5, 10, "\x1b[3;4H\x1b[1;31m\x1b7\x1b[H\x1b[0m\x1b8X");
    let c = &v.view(0, 2)[3];
    t.eq(
        7215,
        (c.ch, c.paint),
        (
            'X',
            Paint {
                fg: 2,
                bg: 0,
                flags: vt::BOLD,
            },
        ),
    );
    t.eq(
        7216,
        term(5, 10, "\x1b[2;2H\x1b[s\x1b[H\x1b[uY").view(0, 1)[1].ch,
        'Y',
    );
    t.eq(
        7217,
        ["1s\x1b[H\x1b[u", "s\x1b[H\x1b[1u"]
            .map(|s| term(5, 10, &format!("\x1b[2;2H\x1b[{s}")).cursor()),
        [Some((0, 0)); 2],
    );
    t.eq(
        7218,
        term(8, 5, "\x1b[?6h\x1b[7;1H\x1b7\x1b[1;3r\x1b8").cursor(),
        Some((2, 0)),
    );
    t.eq(7219, term(5, 10, "\x1b[3;3H\x1b8").cursor(), Some((0, 0)));
    for (id, w, s, want) in [
        (7220, 10, "\x1b(0\x1b7\x1b(B\x1b8q", "─"),
        (7221, 10, "abc\r\x1b[4hX", "Xabc"),
        (7222, 5, "abcde\r\x1b[4hXY", "XYabc"),
        (7223, 10, "\x1b(0lqqk\x1b(Bq", "┌──┐q"),
        (7224, 10, "\x1b)0a\x0eq\x0fq", "a─q"),
    ] {
        t.eq(id, first::<1>(&term(3, w, s)), [want]);
    }
}

fn alternate(t: &mut Checks) {
    let alt = |s: &str| term(5, 10, &format!("prompt$ \x1b[?1049h{s}"));
    let mut v = alt("");
    t.ok(
        7225,
        v.alternate() && first::<5>(&v).iter().all(String::is_empty),
    );
    t.eq(
        7226,
        ["\x1b[H\x1b8", "\x1b[?1049l"].map(|s| alt(&format!("\x1b[2;3H\x1b[?1049h{s}")).cursor()),
        [Some((1, 2)), Some((0, 8))],
    );
    t.eq(
        7227,
        term(5, 10, "\x1b[2;3H\x1b7\x1b[H\x1b[?1049l").cursor(),
        Some((1, 2)),
    );
    t.eq(
        7228,
        first::<1>(&term(3, 5, "abcde\x1b[?1049hX")),
        ["    X"],
    );
    v.feed(b"\x1b[Hvim stuff\x1b[?1049l");
    t.ok(
        7229,
        !v.alternate() && first(&v) == ["prompt$"] && v.cursor() == Some((0, 8)),
    );
    v.feed(b"\x1b[?1049h");
    t.ok(7230, first::<5>(&v).iter().all(String::is_empty));
    v.feed(&b"line\r\n".repeat(20));
    t.eq(7231, v.history_len(), 0);
    t.eq(7232, v.view(5, 0), v.view(0, 0));
    t.eq(7233, v.line(0).map(|l| l.0), Some("prompt$".to_string()));
    let mut v = term(3, 10, "\x1b[?47hx\x1b[?47l");
    let primary = first::<1>(&v);
    v.feed(b"\x1b[?47h");
    t.ok(7234, primary == [""] && first(&v) == ["x"]);
    t.eq(
        7235,
        first::<1>(&term(3, 10, "\x1b[?1047hx\x1b[?1047l\x1b[?1047h")),
        [""],
    );
    t.eq(
        7236,
        term(5, 10, "\x1b[3;3H\x1b[?1048h\x1b[H\x1b[?1048l").cursor(),
        Some((2, 2)),
    );
}
fn modes(t: &mut Checks) {
    let md = |s: &str| term(3, 10, s).modes;
    t.eq(
        7237,
        [
            "1000h",
            "1002h",
            "1003h",
            "9h",
            "1003h\x1b[?1003l",
            "1000;1006h",
        ]
        .map(|s| md(&format!("\x1b[?{s}")).mouse),
        [1000, 1002, 1003, 9, 0, 1000],
    );
    t.eq(
        7238,
        ["1006h", "1005h", "1015h", "1016h", "1006h\x1b[?1006l"]
            .map(|s| md(&format!("\x1b[?{s}")).mouse_encoding),
        [1006, 1005, 1015, 0, 0],
    );
    t.ok(
        7239,
        md("\x1b[?1004h").focus
            && md("\x1b[?2004h").paste
            && md("\x1b[?1h").app_cursor
            && !md("\x1b[?1h\x1b[?1l").app_cursor
            && md("\x1b=").app_keypad
            && !md("\x1b=\x1b>").app_keypad,
    );
    t.ok(
        7240,
        md("\x1b[?2026h").sync && !md("\x1b[?2026h\x1b[?2026l").sync,
    );
    t.ok(
        7241,
        term(3, 10, "\x1b[?25l").cursor().is_none()
            && term(3, 10, "\x1b[?25l\x1b[?25h").cursor() == Some((0, 0)),
    );
    t.eq(
        7242,
        [5, 2, 4, 0].map(|n| term(3, 10, &format!("\x1b[{n} q")).shape),
        [5, 2, 4, 1],
    );
    let k = |s: &str| term(3, 10, &format!("\x1b[{s}")).keyboard();
    t.eq(
        7243,
        [
            ">1u",
            ">1u\x1b[>5u",
            ">1u\x1b[>5u\x1b[<u",
            ">1u\x1b[>5u\x1b[<2u",
            "<5u",
        ]
        .map(k),
        [1, 5, 1, 0, 0],
    );
    t.eq(
        7244,
        ["=5;1u", "=5u\x1b[=8;2u", "=13u\x1b[=1;3u"].map(k),
        [5, 13, 12],
    );
    let rp = |s: &str| replies(&mut Vt::new(3, 10, 100), s);
    t.eq(7245, rp("\x1b[>5u\x1b[?u"), ["\x1b[?5u"]);
    t.ok(
        7246,
        [">31u", ">3u", "=2u", "=1u\x1b[=7;2u"].map(k) == [29, 1, 0, 5]
            && rp("\x1b[>31u\x1b[?u") == ["\x1b[?29u"],
    );
    t.eq(
        7247,
        [
            ">1u\x1b[?1049h",
            ">1u\x1b[?1049h\x1b[>4u",
            ">1u\x1b[?1049h\x1b[>4u\x1b[?1049l",
        ]
        .map(k),
        [0, 4, 1],
    );
    let mut v = term(3, 10, "abc\x1b[?25l\x1b[4h\x1b[?1h\x1b[!p");
    let reset = v.cursor() == Some((0, 3)) && !v.modes.app_cursor;
    v.feed(b"\rX");
    t.ok(7248, reset && first(&v) == ["Xbc"]);
    let mut v = term(3, 10, "\x1b]2;t\x07\x1b[?1049habc\x1b[?1000h\x1b[1mx\x1bc");
    let reset = !v.alternate()
        && first::<3>(&v).iter().all(String::is_empty)
        && v.modes == vt::Modes::default()
        && v.cursor() == Some((0, 0))
        && v.title == "t";
    v.feed(b"y");
    t.ok(7249, reset && v.view(0, 0)[0].paint.flags == 0);
}
fn sgr(t: &mut Checks) {
    use vt::{BOLD, DIM, ITALIC, REVERSE, STRIKE, TRUE, UNDERLINE};
    let st = |s: &str| term(3, 10, &format!("\x1b[{s}mX")).view(0, 0)[0].paint;
    let color = |fg, bg| Paint { fg, bg, flags: 0 };
    let attr = |flags| Paint {
        fg: 0,
        bg: 0,
        flags,
    };
    t.eq(
        7250,
        st("1;2;3;4;7;9").flags,
        BOLD | DIM | ITALIC | UNDERLINE | REVERSE | STRIKE,
    );
    t.eq(
        7251,
        ["31;42", "91;102", "37;40", "97;107"].map(st),
        [color(2, 3), color(10, 11), color(8, 1), color(16, 16)],
    );
    t.eq(7252, st("38;5;196;48;2;1;2;3"), color(197, TRUE | 0x010203));
    t.eq(
        7253,
        ["38:2:10:20:30;48:2::40:50:60", "38:5:100", "48:2:0:7:8:9"].map(st),
        [
            color(TRUE | 0x0a141e, TRUE | 0x28323c),
            color(101, 0),
            color(0, TRUE | 0x070809),
        ],
    );
    // Observe underline colour through the style emitted for an undercurl-capable host.
    let emit = |s: &str| {
        let mut out = String::new();
        st(s).sgr_with(&mut out, true, 0);
        out
    };
    t.eq(
        7254,
        [
            "4:3;58:2::9:8:7",
            "58;5;4",
            "4:3m\x1b[4",
            "4:3m\x1b[4:0",
            "4:4",
            "21",
        ]
        .map(emit),
        [
            "\x1b[0;4:3;58:2::9:8:7m",
            "\x1b[0;58:5:4m",
            "\x1b[0;4m",
            "\x1b[0m",
            "\x1b[0;4m",
            "\x1b[0;4m",
        ],
    );
    t.eq(
        7255,
        [
            "1;2;3;4;7;8;9m\x1b[22;23;24;27;28;29",
            "31;41;58:5:3m\x1b[39;49;59",
            "1;31m\x1b[",
            "1;0;3",
        ]
        .map(st),
        [attr(0), attr(0), attr(0), attr(ITALIC)],
    );
    t.eq(7256, ["38;5", "1;38;9"].map(st), [attr(0), attr(BOLD)]);
    let v = term(3, 10, "\x1b[8mab\x1b[28mc");
    t.ok(7257, cells(&v, 3) == "  c" && first(&v) == ["  c"]);
    t.eq(7258, [">1", "?1"].map(st), [attr(0); 2]);
}
fn replies(v: &mut Vt, s: &str) -> Vec<String> {
    v.feed(s.as_bytes())
        .into_iter()
        .filter_map(|e| match e {
            vt::Event::Reply(r) => Some(String::from_utf8(r).unwrap()),
            _ => None,
        })
        .collect()
}
fn queries(t: &mut Checks) {
    let rp = |s: &str| replies(&mut Vt::new(5, 10, 100), s);
    t.ok(
        7259,
        ["\x1b[c", "\x1b[0c", "\x1bZ"]
            .iter()
            .all(|q| rp(q) == ["\x1b[?62;22c"]),
    );
    t.eq(7260, rp("\x1b[>c"), ["\x1b[>1;10;0c"]);
    t.ok(
        7261,
        ["\x1b[=c", "\x1b[?15n", "\x1b[1c"]
            .iter()
            .all(|q| rp(q).is_empty()),
    );
    for (id, q, r) in [
        (7262, "\x1b[5n", "\x1b[0n"),
        (7263, "\x1b[3;4H\x1b[6n", "\x1b[3;4R"),
        (7264, "\x1b[3;4H\x1b[?6n", "\x1b[?3;4R"),
        (7265, "abcdefghij\x1b[6n", "\x1b[1;10R"),
    ] {
        t.eq(id, rp(q), [r])
    }
    let query = |q: &str, r: &str| rp(&format!("\x1b[{q}$p")) == [format!("\x1b[{r}$y")];
    t.ok(
        7266,
        [
            ("?2004", "?2004;2"),
            ("?2004h\x1b[?2004", "?2004;1"),
            ("?1049h\x1b[?1049", "?1049;1"),
            ("?9999", "?9999;0"),
            ("?7", "?7;1"),
            ("?2026", "?2026;2"),
        ]
        .into_iter()
        .all(|(q, r)| query(q, r)),
    );
    t.ok(
        7267,
        query("4h\x1b[4", "4;1") && query("20", "20;2") && query("3", "3;0"),
    );
    t.ok(
        7268,
        ["\x1b[>q", "\x1b[>0q"]
            .iter()
            .all(|q| rp(q) == ["\x1bP>|cmedit(0046)\x1b\\"]),
    );
    t.ok(
        7269,
        rp("\x1b]11;?\x07") == ["\x1b]11;rgb:0000/0000/0000\x07"]
            && rp("\x1b]10;?\x1b\\") == ["\x1b]10;rgb:ffff/ffff/ffff\x1b\\"]
            && rp("\x1b]12;?\x07") == ["\x1b]12;rgb:ffff/ffff/ffff\x07"]
            && rp("\x1b]10;?;?\x07")
                == [
                    "\x1b]10;rgb:ffff/ffff/ffff\x07",
                    "\x1b]11;rgb:0000/0000/0000\x07",
                ]
            && rp("\x1b]11;#123456\x07").is_empty(),
    );
    let mut v = Vt::new(5, 10, 10);
    v.foreground = 0x123456;
    v.background = 0xabcdef;
    t.eq(
        7270,
        replies(&mut v, "\x1b]10;?\x07\x1b]11;?\x07"),
        [
            "\x1b]10;rgb:1212/3434/5656\x07",
            "\x1b]11;rgb:abab/cdcd/efef\x07",
        ],
    );
    t.ok(
        7271,
        rp("\x1b[18t") == ["\x1b[8;5;10t"] && rp("\x1b[14t\x1b[16t").is_empty(),
    );
    t.eq(7272, rp("\x1b[5n\x1b[c"), ["\x1b[0n", "\x1b[?62;22c"]);
}

fn events(t: &mut Checks) {
    use vt::Event::*;
    let ev = |s: &str| Vt::new(3, 10, 100).feed(s.as_bytes());
    let title = |s: &str| term(3, 10, s).title;
    t.ok(7273, ev("\x07") == [Bell] && ev("\x07\x07\x07") == [Bell]);
    t.eq(
        7274,
        [title("\x1b]0;hello\x07"), title("\x1b]2;wor ld\x1b\\")],
        ["hello", "wor ld"],
    );
    t.ok(
        7275,
        ev("\x1b]1;icon\x07").is_empty() && title("\x1b]1;icon\x07").is_empty(),
    );
    t.eq(
        7276,
        title(&format!("\x1b]2;{}\x07", "x".repeat(10000))).len(),
        4096,
    );
    t.eq(7277, title("\x1b]2;a\tb\u{85}c\x07"), "abc");
    t.ok(
        7278,
        title("\x1b]2;one\x07\x1b[22;0t\x1b]2;two\x07\x1b[23;0t") == "one"
            && title("\x1b]2;one\x07\x1b[22;2t\x1b]2;two\x07\x1b[23;1t") == "two"
            && ev("\x1b[23;0t").is_empty(),
    );
    t.ok(
        7279,
        ev("\x1b]7;file://host/home/u/My%20Dir\x07")
            == [Cwd("host".into(), "/home/u/My Dir".into())]
            && ev("\x1b]7;file://host/caf%C3%A9\x07") == [Cwd("host".into(), "/café".into())]
            && ev("\x1b]7;http://x/y\x07").is_empty(),
    );
    let mk = |s: &str| Vt::new(5, 20, 100).feed(format!("abc\r\n{s}").as_bytes());
    let mark = |kind, value: &str| Mark {
        line: 1,
        col: 0,
        kind,
        value: value.into(),
    };
    t.ok(
        7280,
        ["A", "B", "C", "D;2", "D"].map(|s| mk(&format!("\x1b]133;{s}\x07")))
            == [
                [mark('A', "")],
                [mark('B', "")],
                [mark('C', "")],
                [mark('D', "2")],
                [mark('D', "")],
            ]
            && matches!(
                mk("\x1b]133;A;k=i\x1b\\").as_slice(),
                [Mark {
                    line: 1,
                    kind: 'A',
                    ..
                }]
            ),
    );
    // Rust joins E and C in the panel callback, one layer after VT parsing.
    let commands = |s: &str, nonce: bool| {
        let mut panel = crate::terminal::Panel::default();
        panel.add("/".into(), Vt::new(5, 20, 100));
        let tab = panel.tab_mut().unwrap();
        if nonce {
            tab.blocks.authenticate("s3cr3t".into())
        }
        tab.feed(format!("abc\r\n{s}").as_bytes());
        tab.blocks
            .rows
            .iter()
            .rev()
            .map(|b| (b.output, b.command.clone(), b.trusted))
            .collect::<Vec<_>>()
    };
    let cmd = |line, s: &str, trusted| (Some(line), s.to_string(), trusted);
    t.ok(
        7281,
        commands(
            "\x1b]633;E;ls\\x3b echo \\\\x;nonce\x07\x1b]633;C\x07\x1b]133;C\x07",
            false,
        ) == [cmd(1, "ls; echo \\x", false), cmd(1, "", false)]
            && mk("\x1b]633;A\x07\x1b]633;B\x07\x1b]633;D;0\x07")
                == [mark('A', ""), mark('B', ""), mark('D', "0")],
    );
    let auth = |s: &str| commands(&format!("\x1b]633;E;{s}\x07\x1b]133;C\x07"), true);
    t.eq(7282, auth("make test;s3cr3t"), [cmd(1, "make test", true)]);
    t.eq(
        7283,
        [
            "make test",
            "make test;guess",
            "make test;s3cr3t;x",
            "make test\\x3bs3cr3t",
        ]
        .map(auth),
        [
            [cmd(1, "make test", false)],
            [cmd(1, "make test", false)],
            [cmd(1, "make test", true)],
            [cmd(1, "make test;s3cr3t", false)],
        ],
    );
    t.eq(
        7284,
        commands("\x1b]633;E;ls;\x07\x1b]133;C\x07", false),
        [cmd(1, "ls", false)],
    );
    t.eq(
        7285,
        commands("\x1bc\x1b]633;E;ls;s3cr3t\x07\x1b]133;C\x07", true),
        [cmd(0, "ls", true)],
    );
    t.eq(
        7286,
        Vt::new(5, 20, 100).feed(b"$ \x1b]133;B\x07"),
        [Mark {
            line: 0,
            col: 2,
            kind: 'B',
            value: String::new(),
        }],
    );
    t.eq(
        7287,
        ["9;Build done", "9;4;1;50", "777;notify;T;B;c"].map(|s| ev(&format!("\x1b]{s}\x07"))),
        [
            vec![Notify("Build done".into())],
            vec![],
            vec![Notify("T;B;c".into())],
        ],
    );
    // No child clipboard event in Rust yet (7288). 7289 only needs counts.
    let big = "A".repeat(70000);
    let osc = format!("\x1b]2;{big}\x07");
    t.ok(
        7289,
        ev(&format!("\x1b]52;c;{big}\x07")).len() == 1
            && ev(&osc).is_empty()
            && title(&osc).is_empty()
            && first(&term(3, 10, &format!("{osc}x"))) == ["x"],
    );
    let links = |s: &str, n| {
        term(3, 10, s)
            .view(0, 0)
            .iter()
            .take(n)
            .map(|c| c.link().map(|u| u.to_string()))
            .collect::<Vec<_>>()
    };
    let url = Some("https://x.org".to_string());
    t.eq(
        7290,
        links("\x1b]8;;https://x.org\x07ab\x1b]8;;\x07cd", 4),
        [url.clone(), url, None, None],
    );
    t.eq(7291, links("\x1b]8;;javascript:alert(1)\x07ab", 1), [None]);
    t.eq(
        7292,
        links("\x1b]8;id=1;file:///tmp\x07中", 2),
        vec![Some("file:///tmp".to_string()); 2],
    );
    t.eq(
        7293,
        links(&format!("\x1b]8;;http://{}\x07x", "a".repeat(3000)), 1),
        [None],
    );
    t.ok(
        7294,
        ev("\x1b]1337;foo\x07\x1b]4;1;?\x07").is_empty()
            && first(&term(3, 10, "\x1b]1337;foo\x07x")) == ["x"],
    );
    t.ok(
        7295,
        first(&term(
            3,
            10,
            "a\x1bP1$r0m\x1b\\b\x1b_Gi=31;OK\x1b\\c\x1b^pm\x1b\\d\x1bXsos\x1b\\e",
        )) == ["abcde"]
            && ev("\x1bP+q544e\x1b\\").is_empty(),
    );
}
fn scrollback(t: &mut Checks) {
    let lines = (0..20).map(|i| format!("L{i}")).collect::<Vec<_>>();
    let data = lines.join("\r\n");
    let capped = |n| {
        let mut v = Vt::new(3, 10, n);
        v.feed(data.as_bytes());
        v
    };
    let v = capped(5);
    let line = |s: &str, w| Some((s.to_owned(), w));
    t.eq(
        7296,
        (
            v.history_len(),
            v.first(),
            v.live_top() + v.rows() - v.first(),
        ),
        (5, 12, 8),
    );
    t.eq(
        7297,
        [12, 17, 19, 11, 20].map(|i| v.line(i)),
        [
            line("L12", false),
            line("L17", false),
            line("L19", false),
            None,
            None,
        ],
    );
    t.eq(
        7298,
        [(2, 0), (2, 2), (99, 0)].map(|(back, y)| text(&v.view(back, y))),
        ["L15", "L17", "L12"],
    );
    let mut clear = capped(5);
    clear.feed(b"\x1b[3J");
    t.ok(
        7299,
        clear.history_len() == 0
            && clear.first() == 17
            && clear.line(17) == line("L17", false)
            && first(&clear) == ["L17"],
    );
    let zero = capped(0);
    t.ok(
        7300,
        zero.history_len() == 0 && zero.first() == 17 && zero.line(18) == line("L18", false),
    );
    let w = term(2, 5, "abcdefgh\r\n1\r\n2");
    t.eq(
        7301,
        [w.line(0), w.line(1)],
        [line("abcde", true), line("fgh", false)],
    );
    let col = term(
        2,
        10,
        "\x1b[31mred\x1b[0m \x1b[4:3;58:5:2mx\x1b[m\r\n1\r\n2\r\n3",
    );
    t.eq(
        7302,
        [0, 4, 3].map(|i| {
            let mut out = String::new();
            col.view(3, 0)[i].paint.sgr_with(&mut out, true, 0);
            out
        }),
        ["\x1b[0;31m", "\x1b[0;4:3;58:5:2m", "\x1b[0m"],
    );
    let a = term(
        2,
        10,
        "\x1b]8;;http://a\x07ab\x1b]8;;\x07e\u{301}\r\n1\r\n2",
    );
    let b = term(
        2,
        10,
        "\x1b]8;;http://a\x07a\x1b]8;;http://b\x07b\u{301}\x1b]8;;\x07\r\n1\r\n2",
    );
    for (id, v, r, i) in [(7303, a, "http://a", 2), (7304, b, "http://b", 1)] {
        let row = v.view(1, 0);
        t.ok(
            id,
            [0, 1, 2].map(|n| row[n].link().map(|s| s.as_ref()))
                == [Some("http://a"), Some(r), None]
                && row[i].marks() == "\u{301}",
        );
    }
    t.eq(
        7305,
        term(3, 5, "abcdefgh").range((0, 0), (1, 3)),
        "abcdefgh",
    );
    t.eq(7306, term(3, 5, "ab\r\ncd").range((0, 0), (1, 2)), "ab\ncd");
    t.eq(7307, term(3, 5, "abcde").range((0, 1), (0, 3)), "bc");
    t.eq(7308, term(3, 5, "abcde").range((0, 3), (0, 1)), "bc");
    t.eq(7309, v.range((15, 1), (18, 2)), "15\nL16\nL17\nL1");
    t.ok(
        7310,
        term(4, 5, "abcdefg\r\nx\r\n").all_text() == "abcdefg\nx"
            && v.all_text() == lines[12..].join("\n"),
    );
    let mut marks = capped(100);
    marks.feed(b"\r\n\x1b]133;A\x07");
    t.eq(
        7311,
        marks.feed(b"\x1b]133;A\x07"),
        [vt::Event::Mark {
            line: 20,
            col: 0,
            kind: 'A',
            value: String::new(),
        }],
    );
}
fn resize(t: &mut Checks) {
    let mut v = term(5, 10, "1\r\n2\r\n3\r\n4\r\n5");
    v.resize(3, 10);
    t.ok(
        7312,
        first(&v) == ["3", "4", "5"]
            && v.cursor() == Some((2, 1))
            && v.history_len() == 2
            && v.first() == 0,
    );
    v.resize(5, 10);
    t.ok(
        7313,
        first(&v) == ["1", "2", "3", "4", "5"]
            && v.cursor() == Some((4, 1))
            && v.history_len() == 0,
    );
    let mut v = term(3, 10, "a\r\nb\r\nc\x1b[H");
    v.resize(2, 10);
    t.ok(7314, first(&v) == ["a", "b"] && v.history_len() == 0);
    let mut v = term(3, 10, "abcdefghij");
    v.resize(3, 5);
    t.ok(
        7315,
        first(&v) == ["abcde"]
            && v.cursor() == Some((0, 4))
            && (0..3).all(|y| v.view(0, y).len() == 5),
    );
    v.resize(3, 12);
    t.ok(7316, first(&v) == ["abcde"] && v.view(0, 0).len() == 12);
    let mut v = term(3, 10, "abcd中");
    v.resize(3, 5);
    t.eq(7317, cells(&v, 5), "abcd ");
    let mut v = term(3, 20, "\x1b[3g");
    v.resize(3, 21);
    v.feed(b"\r\t");
    t.eq(7318, v.cursor(), Some((0, 8)));
    let mut v = term(3, 10, "a\r\nb\r\nc\x1b[1;2r");
    v.resize(3, 11);
    v.feed(b"\x1b[3;1H\n");
    t.eq(7319, first::<3>(&v), ["b", "c", ""]);
    let mut v = Vt::new(3, 3, 1);
    v.resize(0, 5000);
    let size = |v: &Vt| (v.rows(), v.cols());
    t.eq(7320, [size(&v), size(&Vt::new(0, 2000, 1))], [(1, 1000); 2]);
    let mut v = term(5, 10, "p1\r\np2\r\np3\x1b[?1049h\x1b[5;9Hx");
    v.resize(2, 6);
    t.ok(
        7321,
        v.alternate() && v.cursor() == Some((1, 5)) && size(&v) == (2, 6),
    );
    v.feed(b"\x1b[?1049l");
    t.ok(
        7322,
        !v.alternate() && first(&v) == ["p2", "p3"] && v.cursor() == Some((1, 2)),
    );
    let mut v = term(2, 10, "abcdefghij\r\n\r\n");
    v.resize(2, 3);
    t.ok(
        7323,
        v.view(5, 0).len() == 3 && v.line(0) == Some(("abcdefghij".into(), false)),
    );
}
