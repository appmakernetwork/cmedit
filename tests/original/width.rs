//! Spec.hs randomized motion/wrap references and terminal-cell invariants.
use super::{
    Checks,
    editor::{editor, keys, load, screen},
};
use crate::{
    buffer::{Buffer, Pos},
    editor::Editor,
    input::{Key, Mods, Nav},
    render::{Screen, Style, highlight::Highlight},
    syntax::{Lang, State, lex},
    width::{self, display, wrap},
};
fn next(n: usize) -> usize {
    n.wrapping_mul(1103515245).wrapping_add(12345) % 2147483648
}
fn data(mut s: usize, n: usize, alphabet: &str) -> String {
    let chars = alphabet.chars().collect::<Vec<_>>();
    (0..n)
        .map(|_| {
            s = next(s);
            chars[s % chars.len()]
        })
        .collect()
}
fn word_case(seed: usize) -> bool {
    let s = next(seed);
    let n = 3 + s % 50;
    let text = data(s, n, "ab _.,!\t汉 __ zz");
    let b = Buffer::new(&text);
    let src = text.chars().collect::<Vec<_>>();
    let class = |i: usize| {
        (
            src[i].is_whitespace(),
            src[i].is_alphanumeric() || src[i] == '_',
        )
    };
    let c = s / 3 % (n + 1);
    let left = (s / 5 % (n + 1)).max(1);
    let mut l = left;
    while l > 0 && class(l - 1).0 {
        l -= 1
    }
    if l > 0 {
        let k = class(l - 1);
        while l > 0 && class(l - 1) == k {
            l -= 1
        }
    }
    let mut r = c;
    if c < n && !class(c).0 {
        while r < n && class(r) == class(c) {
            r += 1
        }
    }
    while r < n && class(r).0 {
        r += 1
    }
    let k = class(c.min(n - 1));
    let (mut start, mut end) = (c, c);
    while start > 0 && class(start - 1) == k {
        start -= 1
    }
    while end < n && class(end) == k {
        end += 1
    }
    let p = |i| Pos::new(0, i);
    b.word_right(p(c)) == p(r)
        && b.word_left(p(left)) == p(l)
        && b.word_range(p(c)) == (p(start), p(end))
}
fn line_case(seed: usize) -> bool {
    let s = next(seed);
    let line = data(s, 5 + s % 60, "fo bar_ FO,x ");
    let term = ["fo", "o", "bar", "x", "FO"][s / 7 % 5];
    let case = (s / 11).is_multiple_of(2);
    let word = (s / 13).is_multiple_of(2);
    let fold = |s: &str| {
        if case {
            s.to_owned()
        } else {
            s.to_ascii_lowercase()
        }
    };
    let is_word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    let (src, needle) = (fold(&line), fold(term));
    let mut at = 0;
    let mut want = vec![];
    while let Some(n) = src[at..].find(&needle) {
        let i = at + n;
        let end = i + needle.len();
        if !word
            || ((i == 0 || !is_word(src.as_bytes()[i - 1]))
                && (end == src.len() || !is_word(src.as_bytes()[end])))
        {
            want.push((i, needle.len()));
            at = end;
        } else {
            at = i + 1
        }
    }
    let q = crate::search_panel::Query {
        term: term.into(),
        case,
        word,
        ..Default::default()
    };
    q.compile().unwrap().matches(&line, usize::MAX) == want
}
fn words(t: &mut Checks) {
    t.ok(2980, (1..=300).all(word_case));
    let b = Buffer::new(&"a".repeat(300000));
    let end = Pos::new(0, 300000);
    t.eq(2981, b.word_right(Pos::ZERO), end);
    t.eq(2982, b.word_left(end), Pos::ZERO);
    t.eq(2983, b.word_range(Pos::new(0, 150000)), (Pos::ZERO, end));
    t.ok(2984, (1..=300).all(line_case));
    let q = crate::search_panel::Query {
        term: "foo".into(),
        case: true,
        word: true,
        ..Default::default()
    };
    t.eq(
        2985,
        q.compile()
            .unwrap()
            .matches(&"foo bar1 x ".repeat(40000), usize::MAX)
            .len(),
        40000,
    )
}
fn wrapped(s: &str, w: usize) -> Vec<(usize, usize)> {
    let chars = s.chars().collect::<Vec<_>>();
    let n = chars.len();
    let mut i = 0;
    let mut out = vec![];
    while i < n {
        let base = display(s, i, 4);
        let mut end = i + 1;
        while end < n && display(s, end + 1, 4) - base <= w {
            end += 1
        }
        if end < n
            && let Some(j) = (i + 1..=end).rev().find(|&j| chars[j - 1].is_whitespace())
        {
            end = j
        }
        out.push((i, end));
        i = end
    }
    out
}
fn named(path: &str, s: &str) -> Editor {
    let mut e = editor("");
    e.config.wrap = false;
    load(&mut e, path, s);
    e
}
fn wrapping(t: &mut Checks) {
    let rows = (0..300)
        .map(|i| "words go here and wrap about ".repeat(1 + i * 13 % 4))
        .collect::<Vec<_>>();
    let mut e = named("w.txt", &rows.join("\n"));
    e.config.wrap = true;
    let v = e.layout().view;
    let sizes = rows
        .iter()
        .map(|s| wrap(s, v.width, v.tab).len())
        .collect::<Vec<_>>();
    t.ok(
        2986,
        (1..=150).all(|n| {
            let s = next(n);
            let line = s % 300;
            let col = s / 7 % (rows[line].len() + 1);
            let d = e.doc_mut();
            d.cursor = Pos::new(line, col);
            d.top.line = s / 11 % 300;
            d.top.segment = 0;
            let seg = d.row_at(d.cursor, v).segment;
            let mut top = d.top.line.min(line);
            while top < line && seg + sizes[top..line].iter().sum::<usize>() >= v.height {
                top += 1
            }
            e.resize(24, 80);
            e.doc().top.line == top
        }),
    );
    let mut e = named(
        "big.txt",
        &vec!["some words that wrap around the place here from time to time ok yes"; 30000]
            .join("\n"),
    );
    e.config.wrap = true;
    e.update(Key::Nav(
        Nav::End,
        Mods {
            ctrl: true,
            ..Default::default()
        },
    ));
    let d = e.doc();
    let v = e.layout().view;
    let dest = d.row_at(d.cursor, v);
    t.ok(
        2987,
        d.cursor.line == 29999
            && d.top.line > 29900
            && (0..v.height).any(|y| d.step_row(d.top, y as isize, v) == dest),
    );
    let mut e = named("huge.txt", &vec!["line of text"; 60000].join("\n"));
    e.update(Key::Char('x'));
    t.ok(2988, e.doc().modified());
    e.update(Key::Backspace);
    t.ok(2989, !e.doc().modified());
    t.ok(
        2990,
        (1..=150).all(|s| {
            let line = data(s, 12 + s % 50, "ab \tc 汉x  y\x01z 字 w");
            [1, 2, 3, 5, 8, 13, 21, 34]
                .into_iter()
                .all(|w| wrap(&line, w, 4) == wrapped(&line, w))
        }),
    );
    t.ok(2991, !wrap(&"ab cd ".repeat(40000), 78, 4).is_empty());
    let x = "x".repeat(30000);
    let b = Buffer::new(&format!("select /* open\n{x}\nline two"));
    let mut h = Highlight::default();
    h.begin(Lang::Sql, &b, 2, 1);
    t.eq(2992, h.state(), State::Block(1));
    let mut runs = Vec::new();
    lex(Lang::Sql, State::Block(1), &x, &mut runs);
    t.ok(2993, runs.is_empty());
    let row = |path: &str, s: &str, left| {
        let mut e = named(path, s);
        e.doc_mut().left = left;
        let l = e.layout();
        let scr = screen(&e);
        let start = l.top * scr.cols + l.left;
        scr.cells[start..start + 10]
            .iter()
            .map(|c| c.ch)
            .collect::<String>()
    };
    t.eq(
        2994,
        row("long.txt", &"0123456789".repeat(10000), 50000),
        "0123456789",
    );
    let wide = row("wide.txt", &"汉".repeat(200), 101);
    t.eq(2995, wide.chars().next(), Some(' '));
    t.eq(2996, wide.chars().nth(1), Some('汉'));
}
fn well_formed(s: &Screen) -> bool {
    s.cells.chunks(s.cols).all(|row| {
        let mut cont = false;
        for g in row {
            if cont {
                if g.ch != '\0' {
                    return false;
                }
                cont = false
            } else if g.ch.is_control() {
                return false;
            } else {
                cont = width::char_width(g.ch) == 2
            }
        }
        !cont
    })
}
fn combining(t: &mut Checks) {
    let acc = "e\u{301}x";
    let w = |s: &str| display(s, usize::MAX, 8);
    t.eq(3004, w(acc), 2);
    t.eq(3005, [0, 1, 2, 3].map(|i| display(acc, i, 8)), [0, 1, 1, 2]);
    t.eq(3006, w("สวัสดี"), 4);
    t.eq(3007, w("\u{301}e"), 2);
    t.eq(3008, width::column(acc, 1, 8), 2);
    t.eq(3009, wrap("abe\u{301}cd", 3, 8), [(0, 4), (4, 6)]);
    t.eq(3010, w("❤\u{fe0f}"), 2);
    t.eq(3011, w("a\u{200b}b"), 3);
    let mut e = named("acc.txt", "e\u{301}x\n\u{301}y\na\u{200b}b");
    let s = screen(&e);
    let l = e.layout();
    let cell = |r: usize, k: usize| &s.cells[(l.top + r) * s.cols + l.left + k];
    t.eq(
        3012,
        (
            cell(0, 0).ch,
            cell(0, 0).marks(),
            cell(0, 1).ch,
            cell(0, 1).marks(),
        ),
        ('e', "\u{301}", 'x', ""),
    );
    t.eq(
        3013,
        (cell(1, 0).ch, cell(1, 0).marks(), cell(1, 1).ch),
        (' ', "\u{301}", 'y'),
    );
    t.eq(3014, [0, 1, 2].map(|i| cell(2, i).ch), ['a', '�', 'b']);
    let mut frame = String::new();
    s.emit(None, &mut frame);
    t.ok(3015, frame.contains(acc));
    for _ in 0..2 {
        e.update(Key::Nav(Nav::Right, Mods::default()));
    }
    t.eq(3016, screen(&e).cursor.map(|(_, x)| x), Some(l.left + 1));
}
fn windows(t: &mut Checks) {
    use width::{cells, input_window, suffix, take_cells};
    let cjk = "汉字汉字";
    t.eq(3017, [cjk, "e\u{301}x", "a\u{200b}b"].map(cells), [8, 2, 2]);
    t.eq(3018, take_cells(cjk, 5), "汉字");
    t.eq(3019, take_cells("e\u{301}x", 1), "e\u{301}");
    let mut s = Screen::default();
    s.reset(1, 5);
    s.clip(0, 0, 5, cjk, Style::Text);
    t.eq(3020, s.line_text(0), "汉字 ");
    t.eq(3021, suffix(&format!("ab{cjk}"), 5), "汉字");
    t.eq(3022, input_window(cjk, 4, 6), (2, 4));
    t.eq(3023, input_window(cjk, 2, 10), (0, 4));
    t.ok(
        3024,
        [
            cjk,
            &format!("ab{cjk}cd"),
            &"e\u{301}".repeat(4),
            &format!("a{cjk}"),
        ]
        .iter()
        .all(|s| {
            (1..=9).all(|w| {
                (0..=s.chars().count()).all(|cur| {
                    if s.chars().nth(cur).is_some_and(width::combining) {
                        return true;
                    }
                    let (off, cx) = input_window(s, cur, w);
                    cx < w
                        && off <= cur
                        && cells(&s.chars().skip(off).take(cur - off).collect::<String>()) == cx
                })
            })
        }),
    );
    let mut e = named(&format!("/w/{}.txt", cjk.repeat(12)), "x");
    t.ok(3025, well_formed(&screen(&e)));
    e.conflict(format!("/w/{cjk}{cjk}.txt").into(), None);
    let s = screen(&e);
    t.ok(3026, well_formed(&s));
    let msg = format!("{cjk}{cjk}.txt already exists.");
    t.ok(
        3027,
        (0..s.rows)
            .map(|i| s.line_text(i))
            .any(|line| line.contains(&msg) && line.matches('│').count() >= 2),
    );
    let mut e = named("/w/x.txt", "");
    e.update(Key::Ctrl('p'));
    let name = format!("{cjk}/{cjk}.md");
    let p = e.picker.as_mut().unwrap();
    p.add_files(vec![p.root.join(&name)]);
    let s = screen(&e);
    t.ok(
        3028,
        well_formed(&s) && (0..s.rows).any(|i| s.line_text(i).contains(&name)),
    );
    let mut e = named("/w/x.txt", "");
    e.update(Key::Ctrl('p'));
    keys(&mut e, cjk.repeat(30).chars().map(Key::Char));
    let r = e.picker.as_ref().unwrap().rect(24, 80).0;
    let s = screen(&e);
    t.ok(
        3029,
        s.cursor.is_some_and(|(_, x)| x > r.x && x < r.x + r.w - 1),
    );
    t.ok(3030, well_formed(&s));
}
pub(super) fn run(t: &mut Checks) {
    words(t);
    wrapping(t);
    t.ok(
        2997,
        well_formed(&screen(&named(
            "evil.csv",
            "a,\x1b]52;c;cHduZWQ=\x07,b\n1,\x1b[2J,3\n",
        ))),
    );
    t.ok(2998, well_formed(&screen(&named("/w/a\x1b[2Jb.txt", "x"))));
    let mut e = named("/w/汉字.txt", &("汉".repeat(60) + "\n").repeat(30));
    let plain = screen(&e);
    t.ok(2999, well_formed(&plain));
    e.doc_mut().left = 1;
    t.ok(3000, well_formed(&screen(&e)));
    e.doc_mut().left = 0;
    e.update(Key::Ctrl('g'));
    t.ok(3001, well_formed(&screen(&e)));
    e.update(Key::Esc);
    e.update(Key::Function(10, Mods::default()));
    t.ok(3002, well_formed(&screen(&e)));
    t.ok(3003, plain.line_text(plain.rows - 2).contains("汉字"));
    combining(t);
    windows(t)
}
