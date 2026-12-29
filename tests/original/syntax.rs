//! Spec.hs lexer and incremental highlight checks.
use super::Checks;
use crate::{
    buffer::Buffer,
    editor::Editor,
    render::{self, Screen, Style, highlight::Highlight},
    syntax::{Lang, Run, State, Token, lex},
};

// One code per character, independently exported from Haskell lexLine.
// Rust exposes only the compact API, so compare its expansion and final
// state with the original expanded API, never with a second copy of itself.
fn token(t: Token) -> char {
    use Token::*;
    match t {
        Text => '.',
        Keyword => 'k',
        Type => 't',
        Str => 's',
        Comment => 'c',
        Number => 'n',
        Function => 'f',
        Builtin => 'b',
        Decorator => '@',
        Tag => 'g',
        Attr => 'a',
        Heading => 'h',
        Emph => 'e',
        Strong => '*',
        Code => 'd',
        Link => 'l',
        Punct => ':',
        Property => 'p',
    }
}
fn expand(runs: &[Run]) -> String {
    let mut start = 0;
    let mut out = String::new();
    for run in runs {
        assert!(run.end > start);
        out.extend(std::iter::repeat_n(token(run.token), run.end - start));
        start = run.end
    }
    out
}

pub(super) fn run(t: &mut Checks) {
    use Lang::*;
    let mut runs = Vec::new();
    for (i, s) in [
        "x = 'abc' + \"def\";  // trailing",
        "\t\tif (a && b) { return c; }",
        "select a, b from t where x = 1 -- c",
    ]
    .iter()
    .enumerate()
    {
        for (j, lang) in [Js, Python, Sql, Haskell, Yaml].into_iter().enumerate() {
            lex(lang, State::Normal, s, &mut runs);
            t.eq(2479 + i * 5 + j, expand(&runs).len(), s.chars().count())
        }
    }
    let mut expected = include_str!("lex.tsv").lines();
    let mut id = 2494;
    for lang in [
        Sql, Python, Markdown, Html, Js, Css, Shell, Json, Yaml, Toml, Ini, Ftl, Jinja, Csv,
        Haskell, Rtf, Archive,
    ] {
        for s in [
            "var alpha = beta + 12; // tail",
            "# heading **bold** `code`",
            "{\\rtf1\\b bold}  12,34",
            "├─ file.txt  12  50%",
        ] {
            let mut row = expected.next().unwrap().split('\t');
            assert!(
                row.next()
                    .unwrap()
                    .eq_ignore_ascii_case(&format!("{lang:?}"))
            );
            assert_eq!(row.next(), Some("StNormal"));
            let want = row.next().unwrap();
            assert_eq!(want.len(), s.chars().count());
            let state = lex(lang, State::Normal, s, &mut runs);
            t.eq(id, (state, expand(&runs)), (State::Normal, want.to_owned()));
            t.ok(id + 1, runs.windows(2).all(|r| r[0].token != r[1].token));
            id += 2;
        }
    }
    assert!(expected.next().is_none());
    cache(t);
    haskell(t);
}

// Feed the requested prefix through the same API as the renderer, checking
// every intermediate state and token run against a fresh scan.
fn refresh(cache: &mut Highlight, lang: Lang, b: &Buffer, target: usize) -> (usize, State, bool) {
    let end = (target + 1).min(b.lines());
    cache.begin(lang, b, 0, end);
    validate(cache, lang, b, end)
}
fn validate(cache: &mut Highlight, lang: Lang, b: &Buffer, end: usize) -> (usize, State, bool) {
    let mut state = State::Normal;
    let mut runs = Vec::new();
    let mut ok = true;
    let mut before = state;
    for i in 0..end {
        before = cache.state();
        ok &= before == state;
        state = lex(lang, state, &b.line(i), &mut runs);
        ok &= cache.line(b, i) == runs && cache.state() == state;
    }
    (cache.coverage(), before, ok)
}
fn cache(t: &mut Checks) {
    let mut lines = (0..2500).map(|i| format!("line {i}")).collect::<Vec<_>>();
    lines[0] = "select /* open".into();
    let mut c = Highlight::default();
    let b = Buffer::new(&lines.join("\n"));
    let (coverage, state, ok) = refresh(&mut c, Lang::Sql, &b, 2400);
    t.eq(2630, state, State::Block(1));
    t.ok(2631, ok);
    t.eq(2632, refresh(&mut c, Lang::Sql, &b, 2400).0, coverage);
    let mut e = Editor::new(24, 80, Default::default());
    e.doc_mut().buffer = b.clone();
    e.doc_mut().path = Some("deep.sql".into());
    e.doc_mut().top.line = 2400;
    let mut screen = Screen::default();
    render::draw(&e, &mut screen);
    let l = e.layout();
    let cell = &screen.cells[l.top * screen.cols + l.left];
    t.ok(
        2641,
        cell.ch == 'l' && matches!(cell.style,Style::Terminal(p) if p.fg==9),
    );
    // Warm the complete snapshot before testing both refresh contracts.
    refresh(&mut c, Lang::Sql, &b, 2499);
    lines[5] = "edited!".into();
    let updated = Buffer::new(&lines.join("\n"));
    c.begin_snapshot(Lang::Sql, &updated, 11);
    let (adopted, _, valid) = validate(&mut c, Lang::Sql, &updated, 11);
    t.eq(2633, adopted, 2500);
    t.ok(2634, valid);
    refresh(&mut c, Lang::Sql, &b, 2499);
    let (n, _, agree) = refresh(&mut c, Lang::Sql, &updated, 10);
    t.eq(2635, n, 11);
    t.ok(2636, agree);
    lines[5] = "still */ closed".into();
    let mut check = |id, lines: &[String], want| {
        let (_, state, ok) = refresh(&mut c, Lang::Sql, &Buffer::new(&lines.join("\n")), 2400);
        t.ok(id, ok && state == want)
    };
    check(2637, &lines, State::Normal);
    lines.insert(100, "again /* new".into());
    check(2638, &lines, State::Block(1));
    lines.remove(100);
    check(2639, &lines, State::Normal);

    let next = |s: usize| s.wrapping_mul(1103515245).wrapping_add(12345) % 2147483648;
    let line = |n: usize| ["x = 1", "\"\"\"", "# comment", "s = \"str\"", "def f():"][n % 5];
    let mut lines = (0..60).map(line).collect::<Vec<_>>();
    let mut c = Highlight::default();
    refresh(&mut c, Lang::Python, &Buffer::new(&lines.join("\n")), 59);
    let mut seed = 42;
    t.ok(
        2640,
        (0..300).all(|_| {
            let r = next(seed);
            let i = r / 7 % lines.len();
            match r % 3 {
                0 => lines[i] = line(r / 11),
                1 => lines.insert(i, line(r / 11)),
                _ if lines.len() > 1 => {
                    lines.remove(i);
                }
                _ => (),
            }
            seed = next(r);
            let target = seed % (lines.len() + 2);
            let (n, _, agree) = refresh(
                &mut c,
                Lang::Python,
                &Buffer::new(&lines.join("\n")),
                target,
            );
            n >= (target + 1).min(lines.len()) && agree
        }),
    );
}

fn haskell(t: &mut Checks) {
    use Token::*;
    let lang = Lang::Haskell;
    let mut runs = vec![];
    t.eq(535, Lang::path(Some(std::path::Path::new("Foo.hs"))), lang);
    for (id, s, i, want) in [
        (536, "module Main where", 0, Keyword),
        (537, "data Foo = Bar", 5, Type),
        (538, "map f xs", 0, Builtin),
        (539, "x = 1 -- note", 6, Comment),
        (540, "a --> b", 2, Text),
        (541, "s = \"hi\"", 4, Str),
        (542, "c = 'x'", 4, Str),
        (547, "{-# LANGUAGE OverloadedStrings #-}", 0, Decorator),
    ] {
        lex(lang, State::Normal, s, &mut runs);
        t.eq(
            id,
            runs.iter().find(|r| r.end > i).map(|r| r.token),
            Some(want),
        );
    }
    lex(lang, State::Normal, "foldl' f", &mut runs);
    t.eq(
        543,
        runs.first().filter(|r| r.token == Builtin).map(|r| r.end),
        Some(6),
    );
    let st = lex(lang, State::Normal, "{- outer {- inner", &mut runs);
    t.eq(544, st, State::Block(2));
    t.eq(
        545,
        lex(lang, st, "still -} closed -} x", &mut runs),
        State::Normal,
    );
    t.eq(546, runs.last().map(|r| r.token), Some(Text))
}
