use super::Checks;
use crate::{
    buffer::{Buffer, Pos},
    document::Eol,
    width,
};

const P: fn(usize, usize) -> Pos = Pos::new;

pub(super) fn run(t: &mut Checks) {
    let base = Buffer::new("hello\nworld");
    t.eq(1, base.lines(), 2);
    t.eq(2, base.line(0), "hello");
    t.eq(3, base.text(), "hello\nworld");
    let changed = |a, b, s: &str| {
        let mut edit = base.clone();
        let end = edit.replace(a, b, s);
        (edit, end)
    };
    let (b1, p1) = changed(P(0, 5), P(0, 5), "!");
    t.eq(4, b1.line(0), "hello!");
    t.eq(5, p1, P(0, 6));
    let (b2, p2) = changed(Pos::ZERO, Pos::ZERO, "AB\nCD");
    t.eq(6, b2.lines(), 3);
    t.eq(7, b2.line(0), "AB");
    t.eq(8, b2.line(1), "CDhello");
    t.eq(9, p2, P(1, 2));
    let (b3, p3) = changed(P(0, 2), P(0, 2), "\n");
    t.eq(10, b3.line(0), "he");
    t.eq(11, b3.line(1), "llo");
    t.eq(12, p3, P(1, 0));
    let (b4, p4) = changed(P(1, 0), P(0, 5), "");
    t.eq(13, b4.line(0), "helloworld");
    t.eq(14, p4, P(0, 5));
    let (b5, _) = changed(P(0, 2), P(1, 2), "");
    t.eq(15, b5.line(0), "herld");
    t.eq(16, b5.lines(), 1);
    t.eq(17, base.range(P(0, 2), P(1, 2)), "llo\nwo");
    let words = Buffer::new("foo bar");
    t.eq(18, words.word_right(Pos::ZERO), P(0, 4));
    t.eq(19, words.word_left(P(0, 7)), P(0, 4));
    let words = Buffer::new("hello world foo");
    t.eq(20, words.word_range(P(0, 8)), (P(0, 6), P(0, 11)));
    t.eq(21, words.word_range(P(0, 5)), (P(0, 5), P(0, 6)));
    let rows = Buffer::new("aa\nbb\ncc");
    t.eq(22, rows.line_range(P(1, 1)), (P(1, 0), P(2, 0)));
    t.eq(23, rows.line_range(P(2, 0)), (P(2, 0), P(2, 2)));
    t.eq(24, Eol::detect("a\r\nb"), Eol::CrLf);
    t.eq(25, Eol::detect("a\nb"), Eol::Lf);
    let mut multi = Buffer::new("abc\ndef\nghi");
    multi.replace(P(0, 1), P(2, 1), "");
    for (i, b) in [
        &base,
        &Buffer::default(),
        &b1,
        &b2,
        &b3,
        &b4,
        &b5,
        &changed(P(0, 1), P(0, 2), "X").0,
        &changed(P(0, 5), P(0, 5), "X").0,
        &changed(P(0, 5), P(1, 0), "").0,
        &changed(P(1, 2), P(1, 2), "zz").0,
        &multi,
    ]
    .into_iter()
    .enumerate()
    {
        let count = (0..b.lines())
            .map(|i| b.line(i).chars().count())
            .sum::<usize>();
        t.eq(26 + i, b.chars(), count);
    }
    t.eq(38, width::display("\tx", 1, 4), 4);
    t.eq(39, width::display("abc", 3, 4), 3);
    t.eq(40, width::char_width('一'), 2);
    t.eq(41, width::char_width('\u{301}'), 0);
    t.eq(42, width::column("\tx", 4, 4), 1);
    t.eq(43, width::display("ℹ️x", 2, 4), 2);
    t.eq(44, width::display("ℹ️x", 3, 4), 3);
    t.eq(45, width::cells("ℹ️"), 2);
    t.eq(46, width::cells("👍 Reviews 📌 Map ℹ️ Information"), 32);
    for (i, ch) in "✨⌚⏳✅⚡🟥".chars().enumerate() {
        t.eq(47 + i, width::char_width(ch), 2);
    }
    t.eq(53, width::cells("✨The Portal✨ Mount Shasta"), 27);
}
