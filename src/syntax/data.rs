//! Flat records, configuration files and stylesheets.
use super::{
    Lang, Run, State, Step, Token, alpha, ident, ident_start, push, quoted, span, through,
};
use Lang::*;
use State::*;
use Token::*;

pub(super) fn step(lang: Lang, state: State, s: &str, c: char) -> Step {
    match state {
        Quoted(q) => return quoted(s, 0, q, true),
        Block(_) => return through(s, 0, "*/", Comment, state),
        _ => (),
    }
    if lang == Csv {
        return match c {
            '"' => through(s, 1, "\"", Str, Normal),
            ',' | '\t' => (1, Punct, Normal),
            _ if c.is_ascii_digit() => (1, Number, Normal),
            _ => (c.len_utf8(), Text, Normal),
        };
    }
    if lang == Css {
        match c {
            '/' if s.starts_with("/*") => return through(s, 2, "*/", Comment, Block(1)),
            '/' if s.starts_with("//") => return (s.len(), Comment, Normal),
            '-' if s.starts_with("--") => return (span(s, key_char), Type, Normal),
            '#' => {
                let n = span(&s[1..], |c| c.is_ascii_hexdigit());
                return if matches!(n, 3 | 4 | 6 | 8) {
                    (1 + n, Number, Normal)
                } else {
                    (1 + span(&s[1..], ident), Keyword, Normal)
                };
            }
            '$' | '@' => {
                return (
                    1 + span(&s[1..], key_char),
                    if c == '$' { Type } else { Keyword },
                    Normal,
                );
            }
            '!' => return (span(s, |ch| ident(ch) || ch == '!'), Keyword, Normal),
            _ => (),
        }
    }
    if lang.line_comment().is_some_and(|p| s.starts_with(p)) || lang == Ini && c == ';' {
        return (s.len(), Comment, Normal);
    }
    if c == '"' || c == '\'' && lang != Json {
        let (n, t, next) = quoted(s, 1, c, true);
        let property = lang == Json && s[n..].trim_start_matches(' ').starts_with(':');
        return (n, if property { Property } else { t }, next);
    }
    if matches!(lang, Toml | Ini) && c == '[' {
        return through(s, 1, "]", Keyword, Normal);
    }
    if lang == Yaml {
        if s.starts_with("- ") || s == "-" {
            return (1, Punct, Normal);
        }
        if matches!(c, '&' | '*') {
            return (1 + span(&s[1..], ident), Type, Normal);
        }
    }
    if c.is_ascii_digit() || c == '-' && lang == Json {
        let n = span(s, |ch| match lang {
            Json => (ident(ch) && ch != '_') || ".+-".contains(ch),
            Css => (ident(ch) && ch != '_') || ".%".contains(ch),
            Toml => ident(ch) || ".:+-".contains(ch),
            _ => ident(ch) || ch == '.',
        });
        return (n, Number, Normal);
    }
    if ident_start(c) || lang == Ini && c == '.' {
        let n = span(s, |ch| {
            ident(ch) || lang != Json && ch == '-' || matches!(lang, Ini | Yaml) && ch == '.'
        });
        let word = &s[..n];
        let tail = &s[n..];
        let after = tail.trim_start_matches(' ');
        let token = match lang {
            Css if after.starts_with(':') => Property,
            Ini if after.starts_with(['=', ':']) => Property,
            Toml if after.starts_with('=') => Property,
            Yaml if tail == ":" || tail.starts_with(": ") => Property,
            Yaml if ["true", "false", "null", "yes", "no", "on", "off", "none"]
                .iter()
                .any(|s| word.eq_ignore_ascii_case(s)) =>
            {
                Builtin
            }
            Toml | Json if matches!(word, "true" | "false") => Builtin,
            Json if word == "null" => Builtin,
            _ => Text,
        };
        return (n, token, Normal);
    }
    (c.len_utf8(), Text, Normal)
}
fn key_char(c: char) -> bool {
    ident(c) || c == '-'
}

pub(super) fn rtf(s: &str, runs: &mut Vec<Run>) -> State {
    let mut chars = s.chars().enumerate().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '{' | '}' => push(runs, i + 1, Punct),
            '\\' => match chars.peek() {
                Some(&(_, c)) if alpha(c) => {
                    let mut end = i + 1;
                    while chars.next_if(|&(_, c)| alpha(c)).is_some() {
                        end += 1
                    }
                    push(runs, end, Keyword);
                    let first = end;
                    while chars.next_if(|&(_, c)| c == '-').is_some() {
                        end += 1
                    }
                    while chars.next_if(|&(_, c)| c.is_ascii_digit()).is_some() {
                        end += 1
                    }
                    if end > first {
                        push(runs, end, Number)
                    }
                }
                Some(&(_, q)) => {
                    let n = if q == '\'' { 3 } else { 1 };
                    push(runs, i + 1 + chars.by_ref().take(n).count(), Str)
                }
                None => push(runs, i + 1, Keyword),
            },
            _ => push(runs, i + 1, Text),
        }
    }
    Normal
}

pub(super) fn archive(s: &str, runs: &mut Vec<Run>) -> State {
    if s.chars().all(|c| c == '─') {
        push(runs, s.chars().count(), Comment);
        return Normal;
    }
    let start = span(s, |c| "│├└─ ".contains(c));
    let mut pos = s[..start].chars().count();
    push(runs, pos, Punct);
    let rest = &s[start..];
    let (name, meta) = rest.split_at(rest.find("  ").unwrap_or(rest.len()));
    if !name.is_empty() {
        pos += name.chars().count();
        let token = if start == 0 {
            Heading
        } else if name.ends_with('/') {
            Type
        } else {
            Text
        };
        push(runs, pos, token)
    }
    for c in meta.chars() {
        pos += 1;
        push(
            runs,
            pos,
            if start > 0 && c.is_ascii_digit() {
                Number
            } else {
                Comment
            },
        )
    }
    Normal
}
