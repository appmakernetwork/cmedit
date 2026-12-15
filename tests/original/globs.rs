//! Small exhaustive-style reference from Spec.hs; the Rust matcher is
//! iterative, so only the bounded random cases use recursive backtracking.
use super::Checks;
use crate::{
    search_panel::{Query, glob, patterns},
    workspace::binary_extension,
};
use std::path::Path;

fn reference(prev: u8, pat: &[u8], s: &[u8]) -> bool {
    match pat {
        [] => s.is_empty(),
        [b'*', b'*', rest @ ..] => {
            let tail = rest
                .iter()
                .position(|&c| c != b'*')
                .map_or(&[][..], |i| &rest[i..]);
            reference(b'*', &pat[pat.len() - tail.len() - 1..], s)
                || (0..=s.len()).any(|i| reference(b'*', rest, &s[i..]))
                || (prev == b'/'
                    && tail
                        .strip_prefix(b"/")
                        .is_some_and(|p| reference(b'/', p, s)))
        }
        [b'*', rest @ ..] => {
            reference(b'*', rest, s)
                || (!s.is_empty() && s[0] != b'/' && reference(b'*', pat, &s[1..]))
        }
        [p, rest @ ..] => {
            !s.is_empty()
                && (*p == s[0] || *p == b'?' && s[0] != b'/')
                && reference(*p, rest, &s[1..])
        }
    }
}
fn next(n: usize) -> usize {
    n.wrapping_mul(1103515245).wrapping_add(12345) % 2147483648
}
fn sample(mut seed: usize, len: usize, alphabet: &[u8]) -> String {
    (0..len)
        .map(|_| {
            seed = next(seed);
            alphabet[seed % alphabet.len()] as char
        })
        .collect()
}
fn included(inc: &str, exc: &str, path: &str) -> bool {
    Query {
        root: ".".into(),
        include: inc.into(),
        exclude: exc.into(),
        ..Default::default()
    }
    .includes(Path::new(path))
}
pub(super) fn run(t: &mut Checks) {
    t.ok(
        3087,
        (1..=400).all(|i| {
            let seed = next(i);
            let pat = sample(seed, 1 + seed % 9, b"ab*?/*");
            let path = sample(next(seed), 1 + seed / 7 % 12, b"aab/b");
            let s = if pat.contains('/') {
                path.trim_start_matches('/')
            } else {
                path.rsplit('/').next().unwrap()
            };
            glob(&pat, &path)
                == reference(b'/', pat.trim_start_matches('/').as_bytes(), s.as_bytes())
        }),
    );
    let stars = "*a*a*a*a*a*a*a*a*a*b";
    t.ok(3088, !glob(stars, &("a".repeat(60) + ".txt")));
    t.ok(3089, glob(stars, &("a".repeat(60) + "b")));
    t.ok(3090, glob("*.hs", "src/Foo.hs"));
    t.ok(
        3091,
        glob("src/**/*.hs", "src/Foo.hs")
            && glob("**/*.hs", "Foo.hs")
            && glob("src/**/*.hs", "src/a/b/Foo.hs"),
    );
    t.ok(3092, !glob("a/**/b", "a/xb"));
    t.ok(
        3093,
        ["!vendor/**", "*.py, !vendor/**"]
            .iter()
            .all(|s| included(s, "", "src/a.py") && !included(s, "", "vendor/a.py")),
    );
    t.ok(3094, !glob("*.hs", "src/Foo.js"));
    t.ok(3095, glob("src/**/*.hs", "src/a/b/Foo.hs"));
    t.ok(3096, glob("a?c.txt", "a-c.txt"));
    t.ok(3097, glob("node_modules", "node_modules"));
    t.eq(
        3098,
        patterns("*.hs, src/**").collect::<Vec<_>>(),
        ["*.hs", "src/**"],
    );
    t.ok(3099, !included("", "", "node_modules/x.js"));
    t.ok(3100, included("*.hs", "", "a/b/Foo.hs"));
    t.ok(3101, !included("*.hs", "", "a/b/Foo.js"));
    t.ok(3102, !included("", "*.min.js", "a/b.min.js"));
    let scope = Query::default().scope();
    t.ok(3103, scope.pruned(".git"));
    t.ok(3104, scope.pruned(".cache"));
    t.ok(3105, !scope.pruned("src"));
    for (i, name) in [
        "photo.PNG",
        "backup.tar.gz",
        "Editor.o",
        "Editor.hs",
        "Makefile",
        ".gitignore",
    ]
    .iter()
    .enumerate()
    {
        t.eq(3106 + i, binary_extension(Path::new(name)), i < 3)
    }
}
