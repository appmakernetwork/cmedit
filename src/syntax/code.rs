//! Programming languages with a small continuation state. Unterminated
//! strings, block comments and templates resume at column zero.
use super::{Lang, State, Step, Token, ident, ident_start, quoted, span, through};
use Lang::*;
use State::*;
use Token::*;

pub(super) fn step(lang: Lang, state: State, s: &str, c: char) -> Step {
    match state {
        Block(depth) if matches!(lang, Haskell | Rust) => return nested(lang, s, depth, 0),
        Block(_) => return through(s, 0, "*/", Comment, state),
        Quoted('\'') if lang == Sql => return sql_string(s, 0),
        Quoted(q) => return quoted(s, 0, q, true),
        Triple(q) => return through(s, 0, triple(q), Str, state),
        Template => return quoted(s, 0, '`', true),
        _ => (),
    }
    match lang {
        Haskell => {
            if s.starts_with("{-#")
                && let Some(end) = s[3..].find("#-}")
            {
                return (end + 6, Decorator, Normal);
            }
            if s.starts_with("{-") {
                return nested(lang, s, 1, 2);
            }
            if s.starts_with("--") {
                let n = span(s, |ch| ch == '-');
                return if s[n..].starts_with(|ch| ":!#$%&*+./<=>?@\\^|~".contains(ch)) {
                    (n, Text, Normal)
                } else {
                    (s.len(), Comment, Normal)
                };
            }
            if c == '\''
                && let Some(n) = char_literal(&s[1..])
            {
                return (n, Str, Normal);
            }
        }
        Sql => {
            if c == '\'' {
                return sql_string(s, 1);
            }
            if c == '"' {
                return through(s, 1, "\"", Type, Normal);
            }
            if c == '$' {
                let n = 1 + span(&s[1..], ident);
                if s[n..].starts_with('$') {
                    return (n + 1, Str, Normal);
                }
            }
        }
        Python => {
            // A Python prefix contains at most two letters. Do not scan
            // through an entire identifier looking for a later quote.
            let prefix = s
                .bytes()
                .take(2)
                .take_while(|b| b"rbfuRBFU".contains(b))
                .count();
            if let Some(q @ ('\'' | '"')) = s[prefix..].chars().next() {
                if s[prefix..].starts_with(triple(q)) {
                    return through(s, prefix + 3, triple(q), Str, Triple(q));
                }
                return quoted(s, prefix + 1, q, true);
            }
        }
        Js if c == '`' => return quoted(s, 1, '`', true),
        Shell if c == '$' => return shell_variable(s),
        Rust if c == '\'' => {
            return match char_literal(&s[1..]) {
                Some(n) => (n, Str, Normal),
                None => (1, Text, Normal),
            };
        }
        _ => (),
    }
    if lang.line_comment().is_some_and(|p| s.starts_with(p)) {
        return (s.len(), Comment, Normal);
    }
    if matches!(lang, Sql | Js | Cpp | Rust) && s.starts_with("/*") {
        if lang == Rust {
            return nested(lang, s, 1, 2);
        }
        return through(s, 2, "*/", Comment, Block(1));
    }
    if c == '"' || c == '\'' && lang != Haskell {
        let (n, token, next) = quoted(s, 1, c, lang != Shell || c != '\'');
        return (n, token, if lang == Cpp { Normal } else { next });
    }
    if c == '@' && matches!(lang, Python | Js) && s[1..].starts_with(ident_start) {
        return (1, Decorator, Normal);
    }
    if c.is_ascii_digit() {
        return (
            span(s, |ch| {
                ident(ch) && (ch != '_' || !matches!(lang, Sql | Python)) || ch == '.'
            }),
            Number,
            Normal,
        );
    }
    if ident_start(c) || lang == Js && c == '$' {
        let n = span(s, |ch| {
            ident(ch) || lang == Js && ch == '$' || lang == Haskell && ch == '\''
        });
        return (n, lang.word(&s[..n]), Normal);
    }
    (c.len_utf8(), Text, Normal)
}

fn triple(q: char) -> &'static str {
    if q == '\'' { "'''" } else { "\"\"\"" }
}

// A doubled apostrophe remains part of the literal, even on subsequent lines.
fn sql_string(s: &str, mut pos: usize) -> Step {
    while let Some(n) = s[pos..].find('\'') {
        pos += n + 1;
        if !s[pos..].starts_with('\'') {
            return (pos, Str, Normal);
        }
        pos += 1;
    }
    (s.len(), Str, Quoted('\''))
}

fn shell_variable(s: &str) -> Step {
    let tail = &s[1..];
    match tail.chars().next() {
        Some('{') => through(s, 2, "}", Type, Normal),
        Some(c) if ident_start(c) => (1 + span(tail, ident), Type, Normal),
        Some(c) if "#@*?$!0123456789-".contains(c) => (2, Type, Normal),
        _ => (1, Text, Normal),
    }
}

// Return a complete literal length including both apostrophes. A lone
// apostrophe can instead introduce a promoted Haskell name or a lifetime.
fn char_literal(rest: &str) -> Option<usize> {
    let c = rest.chars().next()?;
    if c == '\\' {
        Some(rest[1..].find('\'')? + 3)
    } else {
        rest[c.len_utf8()..]
            .starts_with('\'')
            .then_some(c.len_utf8() + 2)
    }
}

fn nested(lang: Lang, s: &str, mut depth: usize, mut i: usize) -> Step {
    let (open, close) = if lang == Rust {
        (b"/*", b"*/")
    } else {
        (b"{-", b"-}")
    };
    let bytes = s.as_bytes();
    while let Some(pair) = bytes.get(i..i + 2) {
        if pair == open {
            depth = depth.saturating_add(1);
            i += 2;
        } else if pair == close {
            i += 2;
            if depth <= 1 {
                return (i, Comment, Normal);
            }
            depth -= 1;
        } else {
            i += 1
        }
    }
    (s.len(), Comment, Block(depth))
}
