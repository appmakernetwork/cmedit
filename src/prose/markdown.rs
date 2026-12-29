//! Lossless, line-local Markdown. Source positions are character offsets,
//! including delimiters even when their advances are collapsed in preview.
use std::{ops::Range, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Normal,
    H1,
    H2,
    H3,
    H4,
    Code,
    Fence,
    Quote,
    Bullet,
    Rule,
}
impl Kind {
    pub fn heading(self) -> bool {
        matches!(self, Self::H1 | Self::H2 | Self::H3 | Self::H4)
    }
}
pub fn markdown(path: Option<&Path>) -> bool {
    path.and_then(Path::extension)
        .and_then(|s| s.to_str())
        .is_some_and(|s| {
            ["md", "markdown", "mdown", "mkd", "mdx"]
                .iter()
                .any(|ext| s.eq_ignore_ascii_case(ext))
        })
}
pub fn fence(s: &[char]) -> bool {
    s.starts_with(&['`'; 3]) || s.starts_with(&['~'; 3])
}
fn bullet(s: &[char]) -> Option<usize> {
    if matches!(s, ['-' | '*' | '+', ' ', ..]) {
        return Some(1);
    }
    let n = s.iter().take(5).take_while(|c| c.is_ascii_digit()).count();
    ((1..=4).contains(&n) && matches!(&s[n..], ['.' | ')', ' ', ..])).then_some(n + 1)
}
pub fn kind(md: bool, in_code: bool, line: &[char]) -> Kind {
    if !md {
        return Kind::Normal;
    }
    let s = &line[line.iter().take_while(|c| c.is_whitespace()).count()..];
    if fence(s) {
        return Kind::Fence;
    }
    if in_code {
        return Kind::Code;
    }
    if let Some(ch @ ('-' | '*' | '_')) = s.first() {
        let (mut count, mut rule) = (0, true);
        for c in s {
            if c == ch {
                count += 1;
            } else if *c != ' ' {
                rule = false;
                break;
            }
        }
        if rule && count >= 3 {
            return Kind::Rule;
        }
    }
    let hashes = s.iter().take_while(|c| **c == '#').count();
    if s.get(hashes) == Some(&' ') {
        match hashes {
            1 => return Kind::H1,
            2 => return Kind::H2,
            3 => return Kind::H3,
            4..=6 => return Kind::H4,
            _ => (),
        }
    }
    if s == ['>'] || s.starts_with(&['>', ' ']) {
        Kind::Quote
    } else if bullet(s).is_some() {
        Kind::Bullet
    } else {
        Kind::Normal
    }
}
pub const MONO: u16 = 1;
pub const BOLD: u16 = 2;
pub const ITALIC: u16 = 4;
pub const DIM: u16 = 8;
pub const SYNTAX: u16 = 16;
pub const ACCENT: u16 = 32;
pub const UNDER: u16 = 64;
pub const STRIKE: u16 = 128;
pub const PILL: u16 = 256;
const DELIM: u16 = DIM | SYNTAX;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: u16,
}
fn push(out: &mut Vec<Span>, range: Range<usize>, style: u16) {
    if !range.is_empty() {
        out.push(Span { range, style })
    }
}
/// A failed search only runs to the end once per delimiter family. With
/// nested unmatched '[' characters the next ']' is reused, not rescanned.
fn inline(line: &[char], start: usize, inherit: u16, out: &mut Vec<Span>) {
    let mut plain = start;
    let mut at = start;
    let mut exhausted = [false; 8];
    let mut label_end = 0;
    let mut url_end = 0;
    while at < line.len() {
        let c = line[at];
        if c == '[' {
            if label_end <= at {
                label_end = line[at + 1..]
                    .iter()
                    .position(|c| *c == ']')
                    .map_or(line.len(), |i| at + 1 + i);
            }
            if label_end > at + 1 && line.get(label_end + 1) == Some(&'(') {
                if url_end < label_end + 2 {
                    url_end = line[label_end + 2..]
                        .iter()
                        .position(|c| *c == ')')
                        .map_or(line.len(), |i| label_end + 2 + i);
                }
                if url_end < line.len() {
                    push(out, plain..at, inherit);
                    push(out, at..at + 1, DELIM | inherit);
                    push(out, at + 1..label_end, ACCENT | UNDER | inherit);
                    push(out, label_end..url_end + 1, DELIM | inherit);
                    at = url_end + 1;
                    plain = at;
                    continue;
                }
            }
            at += 1;
            continue;
        }
        let (n, slot, style) = match c {
            '`' => (1, 0, MONO | PILL),
            '~' if line.get(at + 1) == Some(&'~') => (2, 1, STRIKE),
            '*' | '_' => {
                let n = line[at..].iter().take(3).take_while(|&&x| x == c).count();
                (
                    n,
                    if c == '*' { 1 + n } else { 4 + n },
                    match n {
                        3 => BOLD | ITALIC,
                        2 => BOLD,
                        _ => ITALIC,
                    },
                )
            }
            _ => {
                at += 1;
                continue;
            }
        };
        if exhausted[slot] {
            at += n;
            continue;
        }
        let inner = at + n;
        let Some(len) = line[inner..].windows(n).position(|s| s == &line[at..inner]) else {
            exhausted[slot] = true;
            at += n;
            continue;
        };
        if len == 0 {
            at += n;
            continue;
        }
        let end = inner + len;
        let syntax = DELIM | inherit | (style & (MONO | PILL));
        push(out, plain..at, inherit);
        push(out, at..inner, syntax);
        push(out, inner..end, inherit | style);
        push(out, end..end + n, syntax);
        at = end + n;
        plain = at;
    }
    push(out, plain..line.len(), inherit);
}
pub fn spans(line: &[char], md: bool, kind: Kind) -> Vec<Span> {
    let mut out = vec![];
    let style = match kind {
        _ if !md => Some(0),
        Kind::Code => Some(MONO),
        Kind::Fence => Some(MONO | DIM),
        Kind::Rule => Some(DIM),
        _ => None,
    };
    if let Some(style) = style {
        push(&mut out, 0..line.len(), style);
        return out;
    }
    let first = line.iter().take_while(|c| c.is_whitespace()).count();
    let rest = &line[first..];
    let (n, prefix, inherit) = match kind {
        Kind::Quote => (
            rest.iter().take_while(|c| **c == '>').count(),
            DELIM,
            ITALIC,
        ),
        Kind::Bullet => (bullet(rest).unwrap_or(0), BOLD | ACCENT, 0),
        k if k.heading() => (
            rest.iter().take_while(|c| **c == '#').count(),
            DELIM | BOLD,
            BOLD | ACCENT,
        ),
        _ => (0, 0, 0),
    };
    let start = if n == 0 {
        0
    } else {
        let end = first + n;
        end + line[end..].iter().take_while(|c| **c == ' ').count()
    };
    push(&mut out, 0..start, prefix);
    inline(line, start, inherit, &mut out);
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifications_and_literal_contexts() {
        let k = |s: &str| kind(true, false, &s.chars().collect::<Vec<_>>());
        for (s, t) in [
            ("# H", Kind::H1),
            ("  ### H", Kind::H3),
            ("###### h", Kind::H4),
            ("####### h", Kind::Normal),
            ("#x", Kind::Normal),
            ("> hi", Kind::Quote),
            ("1) a", Kind::Bullet),
            ("1234. a", Kind::Bullet),
            ("12345. a", Kind::Normal),
            ("- - -", Kind::Rule),
            ("***", Kind::Rule),
            ("+ hi", Kind::Bullet),
            ("~~~rust", Kind::Fence),
            ("```", Kind::Fence),
        ] {
            assert_eq!(k(s), t, "{s}")
        }
        assert_eq!(kind(true, true, &['#', ' ', 'x']), Kind::Code);
        assert_eq!(kind(false, false, &['#', ' ', 'x']), Kind::Normal);
    }
    #[test]
    fn lossless_rich_spans_unclosed_and_hostile_delimiters() {
        for text in [
            "# Hello **bold** __bold__ and *italic* ✨ `code` ~~strike~~ [link](url)",
            "unmatched [foo](hello _bar ***",
            "> x _世界_ ###",
            "- hi ***all***",
            "1) good",
            "",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(["[".repeat(16000), "_".repeat(16000), "[x](".repeat(4000)])
        {
            let cs = text.chars().collect::<Vec<_>>();
            let mut at = 0;
            for s in spans(&cs, true, kind(true, false, &cs)) {
                assert_eq!(at, s.range.start);
                at = s.range.end;
                let piece = cs[s.range].iter().collect::<String>();
                let flag = match piece.as_str() {
                    "bold" => BOLD,
                    "italic" => ITALIC,
                    "link" => UNDER | ACCENT,
                    "strike" => STRIKE,
                    "code" => MONO | PILL,
                    "- " => BOLD | ACCENT,
                    "all" => BOLD | ITALIC,
                    _ => 0,
                };
                assert_eq!(s.style & flag, flag);
            }
            assert_eq!(at, cs.len());
        }
    }
}
