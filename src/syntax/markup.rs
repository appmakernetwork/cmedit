//! XML/HTML tags and template markers share the in-tag rules. Markdown
//! uses full line markers and a separate inline scanner.
use super::{Lang, Run, State, Step, Token, ident, ident_start, push, span, through};
use crate::width::break_space;
use Lang::*;
use State::*;
use Token::{Attr, Code, Comment, Emph, Heading, Keyword, Link, Str, Strong, Text, Type};

pub(super) fn tags(lang: Lang, state: State, s: &str, c: char) -> Step {
    match state {
        Block(_) => return through(s, 0, "-->", Comment, state),
        JinjaComment => return through(s, 0, "#}", Comment, state),
        Tag => {
            return match c {
                '>' => (1, Token::Tag, Normal),
                '/' => (1, Token::Tag, Tag),
                c if break_space(c) => (span(s, break_space), Text, Tag),
                '\'' | '"' => (s[1..].find(c).map_or(s.len(), |i| i + 2), Str, Tag),
                c if ident_start(c) => (
                    span(s, |ch| ident(ch) || matches!(ch, '-' | ':')),
                    Attr,
                    Tag,
                ),
                _ => (c.len_utf8(), Text, Tag),
            };
        }
        _ => (),
    }
    if s.starts_with("<!--") || lang == Ftl && s.starts_with("<#--") {
        return through(s, 4, "-->", Comment, Block(1));
    }
    if lang == Jinja {
        if s.starts_with("{#") {
            return through(s, 2, "#}", Comment, JinjaComment);
        }
        if s.starts_with("{{") {
            return through(s, 2, "}}", Type, Normal);
        }
        if s.starts_with("{%") {
            return through(s, 2, "%}", Keyword, Normal);
        }
    }
    if lang == Ftl {
        if s.starts_with("\x24{") {
            return through(s, 2, "}", Type, Normal);
        }
        if ["<#", "</#", "<@", "</@"].iter().any(|p| s.starts_with(p)) {
            let n = span(s, |ch| "</#@".contains(ch));
            return (n + span(&s[n..], ident), Keyword, Tag);
        }
    }
    if c == '<' {
        let n = 1 + usize::from(s.starts_with("</"));
        return (n + span(&s[n..], ident), Token::Tag, Tag);
    }
    if c == '&' && lang == Html {
        // Entity names are bounded. Avoid repeatedly looking for a remote
        // semicolon on a long line of literal ampersands.
        let n = s
            .char_indices()
            .take(12)
            .find(|&(_, c)| c == ';')
            .map_or(1, |(i, _)| i + 1);
        return (n, Type, Normal);
    }
    let special = match lang {
        Ftl => '$',
        Jinja => '{',
        _ => '&',
    };
    (
        span(s, |x| x != '<' && x != special).max(c.len_utf8()),
        Text,
        Normal,
    )
}

pub(super) fn markdown(s: &str, state: State, runs: &mut Vec<Run>) -> State {
    let start = s.trim_start_matches(break_space);
    let fence = start.starts_with("```") || start.starts_with("~~~");
    if state == Fence || fence {
        push(runs, s.chars().count(), Code);
        return if (state == Fence) ^ fence {
            Fence
        } else {
            Normal
        };
    }
    if start.starts_with(['#', '>']) {
        push(
            runs,
            s.chars().count(),
            if start.starts_with('#') {
                Heading
            } else {
                Comment
            },
        );
        return Normal;
    }
    let mut i = span(s, |c| c == ' ');
    push(runs, i, Text);
    if s[i..].starts_with(['-', '*', '+']) && s[i + 1..].starts_with(' ') {
        i += 1;
        push(runs, i, Keyword)
    }
    let mut col = i;
    // Cache a failed or distant closing bracket. Thousands of unmatched
    // openers must not each scan to the end of the line.
    let mut close = 0;
    let mut missing_paren = false;
    while i < s.len() {
        let rest = &s[i..];
        let (n, token) = match rest.as_bytes()[0] {
            b'`' | b'*' | b'_' if !rest.starts_with('_') || rest.starts_with("__") => {
                let (delim, token) = if rest.starts_with("**") {
                    ("**", Strong)
                } else if rest.starts_with("__") {
                    ("__", Strong)
                } else if rest.starts_with('*') {
                    ("*", Emph)
                } else {
                    ("`", Code)
                };
                let (n, _, _) = through(rest, delim.len(), delim, token, Normal);
                (n, token)
            }
            b'[' => {
                if close <= i {
                    close = rest.find(']').map_or(s.len(), |j| i + j)
                }
                if s[close..].starts_with("](") {
                    let after = close + 2;
                    if !missing_paren && let Some(end) = s[after..].find(')') {
                        (after + end + 1 - i, Link)
                    } else {
                        missing_paren = true;
                        (close - i, Link)
                    }
                } else {
                    (1, Text)
                }
            }
            _ => {
                let len = rest.chars().next().unwrap().len_utf8();
                (
                    rest[len..]
                        .find(['`', '*', '_', '['])
                        .map_or(rest.len(), |n| n + len),
                    Text,
                )
            }
        };
        col += rest[..n].chars().count();
        i += n;
        push(runs, col, token)
    }
    Normal
}
