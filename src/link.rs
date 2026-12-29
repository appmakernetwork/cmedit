//! OSC 8 links use UTF-8 byte escaping and stable FNV-1a identifiers.
//! Bound each target and the window scanned outside a visible fragment.
use crate::buffer::{Buffer, Pos};
use std::{fmt::Write, path::Path};

const LIMIT: usize = 2048;
#[derive(Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub uri: String,
}
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/:?#[]@!$&'()*+,;=%".contains(&byte) {
            out.push(byte as char)
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
pub fn id(s: &str) -> u64 {
    s.bytes().fold(14695981039346656037, |h, b| {
        (h ^ b as u64).wrapping_mul(1099511628211)
    })
}
pub fn file_uri(path: &Path) -> Option<String> {
    let p = path.to_str()?;
    if p.len() > LIMIT {
        return None;
    }
    if p.starts_with('/') {
        Some(format!("file://{}", escape(p)))
    } else if matches!(p.as_bytes(),[d,b':',b'/'|b'\\',..] if d.is_ascii_alphabetic()) {
        Some(format!("file:///{}", escape(&p.replace('\\', "/"))))
    } else {
        None
    }
}
pub fn urls(text: &str) -> Vec<Span> {
    let mut found = vec![];
    if !text.contains("://") {
        return found;
    }
    let mut rest = text;
    let mut pos = 0;
    while let Some(i) = rest.find("http") {
        pos += rest[..i].chars().count();
        rest = &rest[i..];
        let scheme = if rest.starts_with("https://") {
            8
        } else if rest.starts_with("http://") {
            7
        } else {
            rest = &rest[4..];
            pos += 4;
            continue;
        };
        let end = rest
            .find(|c: char| c <= ' ' || matches!(c, '\x7f' | '"' | '\'' | '<' | '>' | '`'))
            .unwrap_or(rest.len());
        let word = &rest[..end];
        if word.len() <= LIMIT {
            let balance = |a, b| word.matches(a).count() >= word.matches(b).count();
            let parens = balance('(', ')');
            let brackets = balance('[', ']');
            let braces = balance('{', '}');
            let mut tail = word;
            while let Some(&b) = tail.as_bytes().last() {
                let discard = match b {
                    b'.' | b',' | b';' | b':' | b'!' | b'?' => true,
                    b')' => !parens,
                    b']' => !brackets,
                    b'}' => !braces,
                    _ => false,
                };
                if !discard {
                    break;
                }
                tail = &tail[..tail.len() - 1]
            }
            if tail.len() > scheme {
                found.push(Span {
                    start: pos,
                    end: pos + tail.chars().count(),
                    uri: escape(tail),
                })
            }
        }
        pos += word.chars().count();
        rest = &rest[end..]
    }
    found
}
pub fn window(b: &Buffer, row: usize, left: usize, right: usize) -> Vec<Span> {
    let n = b.len(row);
    let start = left.saturating_sub(LIMIT);
    let end = right.saturating_add(LIMIT).min(n);
    if end <= start {
        return vec![];
    }
    let s = if start == 0 && end == n {
        b.line(row)
    } else {
        b.range(Pos::new(row, start), Pos::new(row, end))
    };
    let mut found = urls(&s);
    found.retain_mut(|span| {
        span.start += start;
        span.end += start;
        span.end > left && span.start < right && !(end < n && span.end >= end)
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn urls_paths_and_escapes() {
        assert_eq!(
            file_uri(Path::new("/tmp/a b.txt")).unwrap(),
            "file:///tmp/a%20b.txt"
        );
        assert_eq!(
            file_uri(Path::new("/tmp/café.txt")).unwrap(),
            "file:///tmp/caf%C3%A9.txt"
        );
        assert_eq!(
            file_uri(Path::new("C:\\dir\\f.txt")).unwrap(),
            "file:///C:/dir/f.txt"
        );
        assert_eq!(file_uri(Path::new("cmedit://Manual.md")), None);
        assert_eq!(file_uri(Path::new("d.txt")), None);
        for (text, start, end, uri) in [
            (
                "see https://example.com/x. end",
                4,
                25,
                "https://example.com/x",
            ),
            ("(https://a.b/c)", 1, 14, "https://a.b/c"),
            (
                "https://en.wikipedia.org/wiki/Foo_(bar)",
                0,
                39,
                "https://en.wikipedia.org/wiki/Foo_(bar)",
            ),
            ("你 https://café.fr!?", 2, 17, "https://caf%C3%A9.fr"),
        ] {
            assert_eq!(
                urls(text),
                [Span {
                    start,
                    end,
                    uri: uri.into()
                }]
            )
        }
        assert!(urls("http:// nope").is_empty());
        assert_eq!(urls("https://a.b/1 and http://c.d/2").len(), 2);
        assert_eq!(urls("http://a\x1b]8;;https://b\x07")[0].uri, "http://a");
        assert!(urls(&format!("http://{}", "x".repeat(1_000_000))).is_empty());
        assert_eq!(id("hello"), 0xa430d84680aabd0b);
    }
    #[test]
    fn clipped_links_keep_offsets_without_scanning_giant_lines() {
        let b = Buffer::new(&format!(
            "{} See https://a.b/c! {}",
            "a".repeat(800000),
            "z".repeat(900000)
        ));
        let hits = window(&b, 0, 800009, 800013);
        assert_eq!(
            hits,
            [Span {
                start: 800005,
                end: 800018,
                uri: "https://a.b/c".into()
            }]
        );
        assert!(window(&b, 0, 1200000, 1200040).is_empty())
    }
}
