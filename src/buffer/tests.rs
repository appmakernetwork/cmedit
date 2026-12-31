use super::*;
const P: fn(usize, usize) -> Pos = Pos::new;

#[test]
fn owned_chunks_match_a_normal_edit_across_utf8_crlf_and_reversed_selections() {
    let suffix = "β\n".repeat(174_741);
    for middle in ["\r\n", "🦀", "あ", "ü", "\n\r\n", "x\r"] {
        // The first 512 KiB - 64 B cut lands on the last byte of middle.
        let text = format!("{}{middle}{suffix}", "ĥello\r\n".repeat(114_000));
        let mut ordinary = Buffer::new("first\nsecond\nthird");
        let mut shared = ordinary.clone();
        let a = P(2, 2);
        let b = P(0, 3);
        let end = ordinary.replace(a, b, &text);
        let insert = Buffer::from_owned(text).unwrap();
        assert_eq!(shared.splice(a, b, insert), end);
        assert_eq!(shared.text(), ordinary.text());
    }
}

#[test]
fn reference_text_buffer() {
    let (b, fin) = Buffer::from_file("hello\nworld");
    assert!(!fin);
    assert_eq!(b.lines(), 2);
    assert_eq!(b.line(0), "hello");
    assert_eq!(b.text(), "hello\nworld");
    for (a, z, s, target, pos) in [
        (P(0, 5), P(0, 5), "!", "hello!\nworld", P(0, 6)),
        (P(0, 0), P(0, 0), "AB\nCD", "AB\nCDhello\nworld", P(1, 2)),
        (P(0, 2), P(0, 2), "\n", "he\nllo\nworld", P(1, 0)),
        (P(1, 0), P(0, 5), "", "helloworld", P(0, 5)),
        (P(0, 2), P(1, 2), "", "herld", P(0, 2)),
        (P(0, 1), P(0, 2), "X", "hXllo\nworld", P(0, 2)),
        (P(1, 2), P(1, 2), "zz", "hello\nwozzrld", P(1, 4)),
    ] {
        let mut edit = b.clone();
        assert_eq!(edit.replace(a, z, s), pos);
        assert_eq!(edit.text(), target);
        assert_eq!(
            edit.chars(),
            target.split('\n').map(|s| s.chars().count()).sum::<usize>()
        );
    }
    assert_eq!(b.range(P(0, 2), P(1, 2)), "llo\nwo");
    assert_eq!(b.line(42), "");
    assert_eq!(b.clamp(P(99, 100)), b.end());
    assert_eq!(
        Buffer::from_file("a\r\nb\r\r\n"),
        (Buffer::new("a\nb\n"), true)
    );
}

#[test]
fn reference_movement() {
    let b = Buffer::new("foo bar");
    assert_eq!(b.word_right(P(0, 0)), P(0, 4));
    assert_eq!(b.word_left(P(0, 7)), P(0, 4));
    let b = Buffer::new("hello world foo");
    assert_eq!(b.word_range(P(0, 8)), (P(0, 6), P(0, 11)));
    assert_eq!(b.word_range(P(0, 5)), (P(0, 5), P(0, 6)));
    let b = Buffer::new("aa\nbb\ncc");
    assert_eq!(b.line_range(P(1, 1)), (P(1, 0), P(2, 0)));
    assert_eq!(b.line_range(P(2, 0)), (P(2, 0), P(2, 2)));
    let b = Buffer::new("😎{xy\n{z}}");
    assert_eq!(b.brackets(P(0, 1)), Some((P(0, 1), P(1, 3))));
    assert_eq!(b.brackets(b.end()), Some((P(1, 3), P(0, 1))));
}

#[test]
fn randomized_cross_leaf_edits_match_string() {
    let mut expected = "⽂abc\nxyz\t🙃".repeat(1800);
    let mut buf = Buffer::new(&expected);
    let mut seed = 8713u64;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % n
    };
    let mut saved = Vec::new();
    for step in 0..2200 {
        let a = next(expected.len() + 1);
        let lo = expected.floor_char_boundary(a);
        let hi = expected.ceil_char_boundary((a + next(80)).min(expected.len()));
        let text = ["", "\n", "x😀x\n", "\n\n\n界", "a\t🙂", "abcdefghijklmno"]
            .get(next(6))
            .unwrap()
            .repeat(next(13));
        let pos = |i| {
            let start = &expected[..i];
            P(
                start.matches('\n').count(),
                start.rsplit('\n').next().unwrap().chars().count(),
            )
        };
        let (p, q) = (pos(lo), pos(hi));
        assert_eq!(buf.byte_pos(lo), p);
        assert_eq!(buf.byte_pos(hi), q);
        assert_eq!(buf.byte_range(lo, hi), expected[lo..hi]);
        let limit = (hi - lo) / 2;
        assert_eq!(
            buf.byte_prefix(lo, hi, limit),
            expected[lo..expected.floor_char_boundary(lo + limit)]
        );
        if step % 200 == 0 {
            saved.push((buf.clone(), expected.clone()))
        }
        assert_eq!(buf.range(p, q), expected[lo..hi]);
        let end = buf.replace(p, q, &text);
        expected.replace_range(lo..hi, &text);
        assert_eq!(buf.byte(end), lo + text.len());
        assert_eq!(buf.byte_pos(lo + text.len()), end);
        if step % 17 == 0 {
            buf.0.check();
            assert_eq!(buf.text(), expected);
            assert_eq!(buf.chars() + buf.lines() - 1, expected.chars().count());
        }
    }
    for (b, text) in saved {
        assert_eq!(b.text(), text)
    }
}

#[test]
fn big_edits_and_rebalancing() {
    let mut b = Buffer::new("a");
    let chunk = "🙂\n".repeat(1700);
    for i in 0..400 {
        let p = if i % 3 == 0 { b.end() } else { P(i, 0) };
        b.replace(p, p, &chunk);
    }
    b.0.check();
    assert_eq!(b.lines(), 680001);
    b.replace(P(0, 0), b.end(), "");
    assert!(b.is_empty());
    b.0.check();
}

#[test]
fn simple_cell_fast_path_is_exact_across_undo_and_rebalancing() {
    let mut b = Buffer::new(&"printable\n".repeat(3300));
    let original = b.clone();
    assert!(b.simple());
    for text in ["\t", "\x1b", "界", "\u{301}", "🌊"] {
        let p = P(200, 3);
        let q = b.replace(p, p, text);
        assert!(!b.simple());
        assert!(original.simple());
        b.replace(p, q, "");
        assert!(b.simple());
        assert_eq!(b, original);
    }
}

#[test]
fn indexed_blocks_and_tails_agree_on_all_ascii_bytes_and_unicode() {
    for i in 0..65 {
        for c in (0u8..=127).map(char::from).chain(['ë', '雪', '🐚']) {
            let s = format!("{}{c}\na\n", "x".repeat(i));
            // Keep a literal CR to exercise the byte classifier as well.
            let buf = Buffer::from_journal(&s);
            assert_eq!(buf.simple(), (' '..='~').contains(&c) || c == '\n');
            assert_eq!(buf.stream_len(), s.chars().count());
            assert_eq!(buf.lines(), s.split('\n').count());
            for (line, expected) in s.split('\n').enumerate() {
                assert_eq!(buf.line(line), expected);
            }
        }
    }
}

#[test]
fn streamed_leaves_match_whole_text_with_early_and_split_line_ends() {
    let s = format!(
        "{}\n{}🐚{}\n",
        "x".repeat(2111),
        "y".repeat(1982),
        "雪".repeat(8350)
    );
    let source = (s + &"z\n".repeat(7000)).repeat(2);
    let expected = Buffer::new(&source);
    for n in [
        1, 31, 32, 2047, 2048, 2112, 3120, 4094, 4095, 4096, 4097, 65536,
    ] {
        let mut builder = Builder::default();
        let mut rest = source.as_str();
        while !rest.is_empty() {
            let at = rest.ceil_char_boundary(n);
            builder.push(&rest[..at]);
            rest = &rest[at..];
        }
        let actual = builder.into_buffer();
        assert!(actual.chunks().eq(expected.chunks()), "read size {n}");
        actual.0.check();
    }
}
