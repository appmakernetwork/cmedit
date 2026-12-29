//! Location forms emitted by compilers, tools and language runtimes.
use super::{
    Diagnostic, MAX_DIAGS, Problem,
    Severity::{self, *},
    Tool,
};
use crate::{buffer::Pos, control::line_suffix};
use std::collections::HashSet;
fn valid(path: &str) -> bool {
    !path.is_empty()
        && path.chars().count() <= 1024
        && !path
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "\"'<>|*?".contains(c))
        && (path.contains('/') || path.chars().skip(1).any(|c| c == '.'))
        && path.chars().any(char::is_alphanumeric)
        && !path.chars().all(|c| c.is_ascii_digit() || c == '.')
        && !(path.to_ascii_lowercase().starts_with("http") && path.contains("//"))
}
fn num(s: &str) -> Option<usize> {
    if s.len() > 9 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<usize>().ok()?.checked_sub(1)
}
fn digits(s: &str) -> (&str, &str) {
    s.split_at(s.bytes().take_while(u8::is_ascii_digit).count())
}
fn colon(s: &str) -> Option<(&str, Pos, &str)> {
    let (path, t) = s.split_once(':')?;
    if !valid(path) {
        return None;
    }
    let (line, col, msg) = if let Some(ghc) = t.strip_prefix('(') {
        let (l, t) = ghc.split_once(',')?;
        let (c, right) = digits(t);
        (num(l)?, num(c)?, right.split_once(':')?.1)
    } else {
        let (l, t) = t.split_once(':')?;
        let (c, right) = digits(t);
        if c.is_empty() {
            (num(l)?, 0, t)
        } else {
            let rest = right.strip_prefix('-').map_or(right, |s| digits(s).1);
            (num(l)?, num(c)?, rest.strip_prefix(':')?)
        }
    };
    (!msg.trim().is_empty()).then_some((path, Pos::new(line, col), msg.trim()))
}
fn paren(s: &str) -> Option<(&str, Pos, &str)> {
    let (path, r) = s.split_once('(')?;
    let (lc, msg) = r.split_once("):")?;
    let (l, c) = lc.split_once(',').unwrap_or((lc, "1"));
    (valid(path) && !msg.trim().is_empty()).then_some((
        path,
        Pos::new(num(l)?, num(c)?),
        msg.trim(),
    ))
}
pub fn location(s: &str) -> Option<(&str, Pos)> {
    let s = s.trim().trim_end_matches([':', ',', ';']);
    if let Some((p, l, c)) = line_suffix(s) {
        return valid(p).then_some((p, Pos::new(l - 1, c.unwrap_or(1) - 1)));
    }
    if let Some((p, lc)) = s.strip_suffix(')').and_then(|s| s.rsplit_once('(')) {
        let (l, c) = lc.split_once(',').unwrap_or((lc, "1"));
        return valid(p).then_some((p, Pos::new(num(l)?, num(c)?)));
    }
    valid(s).then_some((s, Pos::ZERO))
}
fn severity(msg: &str) -> Severity {
    let low = msg.to_ascii_lowercase();
    if low.starts_with("warning") || low.contains("[warning/") {
        Warning
    } else if ["note", "info", "hint"].iter().any(|s| low.starts_with(s)) {
        Info
    } else {
        Error
    }
}
fn make(path: &str, pos: Pos, level: Severity, msg: &str) -> Problem {
    Problem {
        path: path.into(),
        diag: Diagnostic::new(
            Tool::Terminal,
            pos,
            level,
            "",
            &msg.chars().take(300).collect::<String>(),
        ),
    }
}
pub fn parse_errors(text: &str) -> Vec<Problem> {
    let lines: Vec<_> = text.lines().take(10_000).collect();
    let mut out = Vec::new();
    let mut rust = None;
    for (i, &raw) in lines.iter().enumerate() {
        if out.len() == MAX_DIAGS {
            break;
        }
        let rest = &lines[i + 1..];
        let s = raw.trim_start();
        if (raw.starts_with("error") || raw.starts_with("warning"))
            && let Some((head, _)) = raw.split_once(':')
            && head
                .chars()
                .all(|c| c.is_alphanumeric() || "[]".contains(c))
        {
            rust = Some(raw.trim());
        } else if let Some(loc) = s.strip_prefix("--> ")
            && let Some((p, l, c)) = line_suffix(loc.trim())
            && !p.contains(':')
            && valid(p)
        {
            let msg = rust.take().unwrap_or("error");
            out.push(make(
                p,
                Pos::new(l - 1, c.unwrap_or(1) - 1),
                severity(msg),
                msg,
            ))
        } else if let Some((p, t)) = s
            .strip_prefix("File \"")
            .and_then(|s| s.split_once("\", line "))
            && valid(p)
            && let Some(line) = num(digits(t).0)
        {
            let msg = rest
                .iter()
                .take(60)
                .find(|s| {
                    !s.is_empty()
                        && !s.starts_with(char::is_whitespace)
                        && !s.starts_with("Traceback")
                })
                .copied()
                .unwrap_or("traceback");
            out.push(make(p, Pos::start(line), Error, msg))
        } else if let Some((path, pos, msg)) = colon(s).or_else(|| paren(s)) {
            let mut problem = make(path, pos, severity(msg), msg);
            if msg
                .split_whitespace()
                .filter(|s| !s.starts_with('['))
                .flat_map(str::chars)
                .filter(|c| c.is_alphanumeric())
                .take(8)
                .count()
                <= 7
                && rest.first().is_some_and(|s| s.starts_with([' ', '\t']))
                && let Some(t) = rest
                    .iter()
                    .take(4)
                    .map(|s| s.trim())
                    .find(|s| !s.is_empty())
            {
                problem.diag.message.push(' ');
                problem.diag.message.extend(
                    t.trim_start_matches(['•', '·', '*', ' '])
                        .chars()
                        .take(1024),
                );
            }
            out.push(problem)
        }
    }
    out
}
pub fn summary(items: &[Problem]) -> String {
    let n = items.iter().map(|p| &p.path).collect::<HashSet<_>>().len();
    let e = items.iter().filter(|p| p.diag.severity == Error).count();
    let w = items.len() - e;
    let count = |n, word| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    let mut parts = Vec::new();
    if e != 0 {
        parts.push(count(e, "error"))
    }
    if w != 0 {
        parts.push(count(w, if e == 0 { "problem" } else { "warning" }))
    }
    format!("{} in {}", parts.join(", "), count(n, "file"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_locations_and_messages() {
        let p = parse_errors(
            "x.c:3:3: error: boom\nsrc/a.ts(12,5): error TS2304: Cannot find name\nerror[E0425]: bug\n  --> src/main.rs:3:5\n  File \"m.py\", line 5, in f\n    code\nValueError: broken\nB.hs:(2,5)-(9,4): warning:\n    • other\n12.3:4:5: bad\nhttp://host:3:1: ignored",
        );
        assert_eq!(p.len(), 5);
        assert_eq!(summary(&p), "4 errors, 1 warning in 5 files");
        assert_eq!(p[1].diag.pos, Pos::new(11, 4));
        assert_eq!(p[2].diag.message, "error[E0425]: bug");
        assert_eq!(p[3].diag.message, "ValueError: broken");
        assert_eq!(p[4].diag.message, "warning: other");
    }
}
