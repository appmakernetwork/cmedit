use super::Checks;
use crate::{definition::Language, file, regex::Regex, search_panel::Query};
use std::path::Path;

fn literal(term: &str, line: &str, case: bool, word: bool) -> Vec<(usize, usize)> {
    Query {
        term: term.to_owned(),
        case,
        word,
        ..Default::default()
    }
    .compile()
    .unwrap()
    .matches(line, usize::MAX)
}

pub(super) fn run(t: &mut Checks) {
    // Spec.hs 5050–5072. Keep the reference output rather than using
    // Rust's case fold or word-boundary implementation as its own oracle.
    let mut id = 1565;
    for row in include_str!("literal.tsv").lines() {
        let mut fields = row.split('\t');
        assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), id);
        let term = fields.next().unwrap();
        let line = fields.next().unwrap().replace("\\t", "\t");
        for word in [false, true] {
            for case in [false, true] {
                let expected = fields.next().unwrap();
                let hits = literal(term, &line, case, word);
                t.eq(id, format!("{hits:?}").replace(' ', ""), expected);
                id += 1;
            }
        }
        assert!(fields.next().is_none());
    }
    assert_eq!(id, 2449);
    for (i, (term, line, cs, ww, want)) in [
        ("foo", "a foo foo", true, false, vec![(2, 3), (6, 3)]),
        ("foo", "FOO foo", false, false, vec![(0, 3), (4, 3)]),
        ("foo", "FOO foo", true, false, vec![(4, 3)]),
        ("foo", "foo food foo", true, true, vec![(0, 3), (9, 3)]),
        ("aa", "aaaa", true, false, vec![(0, 2), (2, 2)]),
        ("foo", "foofoo foo", true, true, vec![(7, 3)]),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(3037 + i, literal(term, line, cs, ww), want);
    }
    let huge = "ab".repeat(250000) + "needle" + &"ba".repeat(250000);
    t.eq(3043, literal("needle", &huge, false, false), [(500000, 6)]);
    for (id, path, lang) in [
        (3073, "/x/pl-member_award.sql", Some(Language::Sql)),
        (3074, "/x/App.tsx", Some(Language::Js)),
        (3075, "/x/notes.txt", None),
    ] {
        t.eq(id, Language::from_path(Path::new(path)), lang)
    }
    regex(t);
}

fn regex(t: &mut Checks) {
    let a = "a".repeat(100);
    let hit = a.clone() + "b";
    let long = "x".repeat(50000) + "needle";
    let brace = "a".repeat(5000);
    for (id, pat, line, want) in [
        (3195, "foo", "a foo foo", vec![(2, 3), (6, 3)]),
        (3196, "a.*b", "axxb yb", vec![(0, 7)]),
        (3197, r"\d+", "ab12cd345", vec![(2, 2), (6, 3)]),
        (3198, "[a-c]+", "aXbc", vec![(0, 1), (2, 2)]),
        (3199, "[^0-9 ]+", "ab 12 cd", vec![(0, 2), (6, 2)]),
        (3200, "^foo$", "foo", vec![(0, 3)]),
        (3201, "^foo$", "xfoo", vec![]),
        (3202, "cat|dog", "cat dog", vec![(0, 3), (4, 3)]),
        (3203, "(ab)+", "ababc", vec![(0, 4)]),
        (3204, "colou?r", "color colour", vec![(0, 5), (6, 6)]),
        (3205, r"\bfoo\b", "foo food foo", vec![(0, 3), (9, 3)]),
        (3206, "a{2,3}", "a aa aaaa", vec![(2, 2), (5, 3)]),
        (3207, "foo", "FOO Foo", vec![(0, 3), (4, 3)]),
        (3208, "<.*?>", "<a><b>", vec![(0, 3), (3, 3)]),
        (3210, "(a+)+b", &hit, vec![(0, 101)]),
        (3211, "(a+)+b", &a, vec![]),
        (3212, "nee+dle", &long, vec![(50000, 6)]),
        (3213, "ab|a", "ab", vec![(0, 2)]),
        (3214, "a{2,4}?", "aaaa", vec![(0, 2), (2, 2)]),
        (3215, "a{5000}", &brace, vec![(0, 5000)]),
    ] {
        let actual = Regex::compile(pat, id != 3207).map(|rx| rx.matches(line, 100));
        t.eq(id, actual, Ok(want))
    }
    t.ok(3209, Regex::compile("a(", true).is_err());
    t.ok(3216, Regex::compile("(a{9999}){9999}", true).is_err());
    for (id, pat, tmpl, line, n, want) in [
        (3217, r"(\w)+", "$1", "abc x", 2, "c x"),
        (
            3218,
            r"(\w+)@(\w+)",
            "$2.$1",
            "user@host x",
            1,
            "host.user x",
        ),
        (3219, r"\d", "#", "a1b2", 2, "a#b#"),
    ] {
        t.eq(
            id,
            Regex::compile(pat, true).and_then(|rx| rx.replace(line, tmpl)),
            Ok((n, want.to_string())),
        )
    }
    let m = Query {
        term: r"\d+".into(),
        case: true,
        regex: true,
        ..Default::default()
    }
    .compile()
    .unwrap();
    // The Rust buffer holds LF text. Preserve the complete input's
    // line endings through the same decode, replace, encode path as files.
    let mut doc = file::decode(b"a1\r\nb22\r\n").unwrap();
    let result = m.replace(&doc.buffer, "N").map(|(n, buffer)| {
        doc.buffer = buffer;
        let mut raw = vec![];
        file::encode(&doc, &mut raw).unwrap();
        (n, raw)
    });
    t.eq(3222, result, Ok((2, b"aN\r\nbN\r\n".to_vec())))
}
