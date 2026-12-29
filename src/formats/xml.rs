//! Small, non-validating, namespace-agnostic pull parser. It never fetches
//! external resources or expands DTD entities. A consumer can stop at any tag.
use std::borrow::Cow;

pub fn entities(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut parts = s.split('&');
    out.push_str(parts.next().unwrap());
    for part in parts {
        let decoded = part.split_once(';').and_then(|(name, tail)| {
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "mdash" => '—',
                "ndash" => '–',
                "lsquo" => '‘',
                "rsquo" => '’',
                "ldquo" => '“',
                "rdquo" => '”',
                _ if name.starts_with("#x") => {
                    char::from_u32(u32::from_str_radix(&name[2..], 16).ok()?)?
                }
                _ => char::from_u32(name.strip_prefix('#')?.parse().ok()?)?,
            };
            Some((c, tail))
        });
        if let Some((c, tail)) = decoded {
            out.push(c);
            out.push_str(tail)
        } else {
            out.push('&');
            out.push_str(part)
        }
    }
    Cow::Owned(out)
}
pub fn local(s: &str) -> &str {
    s.rsplit(':').next().unwrap_or(s)
}

#[derive(Clone, Copy, Debug)]
pub struct Tag<'a> {
    pub name: &'a str,
    pub qualified: &'a str,
    attrs: &'a str,
}
fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.') || !c.is_ascii()
}

impl<'a> Tag<'a> {
    // Use one tokenizer for iteration and keyed lookup. Leave values borrowed
    // until requested: an unrelated SVG attribute can contain an entire image.
    pub(crate) fn raw_attributes(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        let mut s = self.attrs;
        std::iter::from_fn(move || {
            s = s.trim_start_matches(|c| !name_char(c));
            if s.is_empty() {
                return None;
            }
            let (name, tail) = s.split_at(s.find(|c| !name_char(c)).unwrap_or(s.len()));
            s = tail.trim_start();
            let Some(rest) = s.strip_prefix('=') else {
                return Some((name, ""));
            };
            let rest = rest.trim_start();
            let (value, tail) = if let Some(&q @ (b'\'' | b'"')) = rest.as_bytes().first() {
                rest[1..].split_once(q as char)?
            } else {
                rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()))
            };
            s = tail;
            Some((name, value))
        })
        .take(256)
    }
    pub fn attributes(self) -> impl Iterator<Item = (&'a str, Cow<'a, str>)> {
        self.raw_attributes()
            .filter(|(key, _)| *key != "xmlns" && !key.starts_with("xmlns:"))
            .map(|(name, value)| (name, entities(value)))
    }
    pub fn attr(self, key: &str) -> Option<Cow<'a, str>> {
        let mut fallback = None;
        for (name, value) in self.raw_attributes() {
            if name == key {
                return Some(entities(value));
            }
            if fallback.is_none() && local(name) == key {
                fallback = Some(value);
            }
        }
        fallback.map(entities)
    }
}

// Skip a declaration as one unit. Its internal subset can contain comments,
// quoted ']' and '>' characters and other declarations, none of them text.
// Do not resolve external or user-declared entities.
fn after_declaration(mut s: &str) -> Option<&str> {
    let mut depth = 0usize;
    while let Some(i) = s.find(['<', '>', '[', ']', '\'', '"']) {
        s = &s[i..];
        let c = s.as_bytes()[0];
        s = &s[1..];
        match c {
            b'<' if s.starts_with("!--") => s = s[3..].split_once("-->")?.1,
            b'[' => depth += 1,
            b']' => depth = depth.saturating_sub(1),
            b'>' if depth == 0 => return Some(s),
            b'\'' | b'"' => s = s.split_once(c as char)?.1,
            _ => (),
        }
    }
    None
}

#[derive(Debug)]
pub enum Event<'a> {
    Start(Tag<'a>),
    End(&'a str),
    Text(Cow<'a, str>),
}

pub struct Events<'a> {
    qualified_ends: bool,
    rest: &'a str,
    pending: Option<&'a str>,
    depth: usize,
    depth_cap: usize,
    skip_deep: bool,
    left: usize,
}
pub fn parse(source: &str) -> Events<'_> {
    Events {
        depth_cap: 128,
        skip_deep: false,
        ..namespaced(source)
    }
}
/// SVG must pair a prefixed end tag with the exact opening name.
/// Other readers consume local names and manage their own namespace stack.
pub(crate) fn qualified(source: &str) -> Events<'_> {
    Events {
        qualified_ends: true,
        ..parse(source)
    }
}
/// Word's namespace reader keeps at most 256 open elements. When it
/// reaches that limit, skip the deeper subtree, including its text, and
/// resume at the parent's closing tag. No synthetic ends at ordinary EOF.
pub(crate) fn namespaced(source: &str) -> Events<'_> {
    Events {
        qualified_ends: false,
        depth_cap: 256,
        skip_deep: true,
        rest: source.trim_start_matches('\u{feff}'),
        pending: None,
        depth: 0,
        left: 2_000_000,
    }
}

impl<'a> Iterator for Events<'a> {
    type Item = Event<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        if let Some(name) = self.pending.take() {
            return Some(Event::End(name));
        }
        while !self.rest.is_empty() {
            let hidden = self.depth > self.depth_cap;
            if hidden {
                if self.left == 0 {
                    return None;
                }
                self.left -= 1;
            }
            let s = self.rest;
            if !s.starts_with('<') {
                let n = s.find('<').unwrap_or(s.len());
                self.rest = &s[n..];
                if hidden {
                    continue;
                }
                return Some(Event::Text(entities(&s[..n])));
            }
            if let Some(inner) = s.strip_prefix("<!--") {
                self.rest = inner.split_once("-->")?.1;
                continue;
            }
            if let Some(inner) = s.strip_prefix("<![CDATA[") {
                let (text, tail) = inner.split_once("]]>")?;
                self.rest = tail;
                if hidden {
                    continue;
                }
                return Some(Event::Text(Cow::Borrowed(text)));
            }
            if let Some(decl) = s.strip_prefix("<!") {
                self.rest = after_declaration(decl)?;
                continue;
            }
            if !s[1..]
                .chars()
                .next()
                .is_some_and(|c| name_char(c) || matches!(c, '/' | '?'))
            {
                self.rest = &s[1..];
                if hidden {
                    continue;
                }
                return Some(Event::Text(Cow::Borrowed("<")));
            }
            let mut quote = None;
            let end = s.char_indices().find_map(|(i, c)| {
                if let Some(q) = quote {
                    if c == q {
                        quote = None
                    }
                } else if matches!(c, '\'' | '"') {
                    quote = Some(c)
                } else if c == '>' {
                    return Some(i);
                }
                None
            })?;
            let tag = s[1..end].trim();
            self.rest = &s[end + 1..];
            if tag.starts_with('?') {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                self.depth = self.depth.saturating_sub(1);
                if hidden {
                    continue;
                }
                return Some(Event::End(if self.qualified_ends {
                    name.trim()
                } else {
                    local(name.trim())
                }));
            }
            let empty = tag.ends_with('/');
            let tag = tag.trim_end_matches('/').trim();
            let space = tag.find(char::is_whitespace).unwrap_or(tag.len());
            let name = local(&tag[..space]);
            if empty {
                if self.skip_deep && self.depth >= self.depth_cap {
                    continue;
                }
                self.pending = Some(if self.qualified_ends {
                    &tag[..space]
                } else {
                    name
                })
            } else {
                self.depth += 1;
                if self.depth > self.depth_cap {
                    if self.skip_deep {
                        continue;
                    }
                    self.rest = "";
                    return None;
                }
            }
            return Some(Event::Start(Tag {
                name,
                qualified: &tag[..space],
                attrs: &tag[space..],
            }));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn html_style_attributes_preserve_following_keys_and_exact_names() {
        let mut events = parse("<a hidden n=2 w:v='one' v='two' path=foo/bar/>");
        let Some(Event::Start(t)) = events.next() else {
            panic!()
        };
        assert_eq!(t.attr("hidden").as_deref(), Some(""));
        assert_eq!(t.attr("v").as_deref(), Some("two"));
        assert_eq!(t.attr("w:v").as_deref(), Some("one"));
        assert_eq!(t.attr("path").as_deref(), Some("foo/bar"));
        assert_eq!(t.attributes().count(), 5);
        assert!(matches!(events.next(), Some(Event::End("a"))));
    }

    #[test]
    fn declarations_stay_inert_and_less_than_can_be_plain_text() {
        let xml = "<!DOCTYPE a [<!-- ]> --> <!ENTITY x ']>secret'>]><a>3 < 4 &x;</a>";
        let mut text = String::new();
        for event in parse(xml) {
            if let Event::Text(s) = event {
                text.push_str(&s);
            }
        }
        assert_eq!(text, "3 < 4 &x;");
    }

    #[test]
    fn attributes_entities_cdata_and_depth() {
        let mut p = parse(
            r#"<?xml version="1.0"?><x:a r:id='42' value="a &amp; b > c"><!-- hi --><![CDATA[abc]]>&#x1F680;<b/></x:a>"#,
        );
        let Some(Event::Start(t)) = p.next() else {
            panic!()
        };
        assert_eq!(t.name, "a");
        assert_eq!(t.attr("id").unwrap(), "42");
        assert_eq!(t.attr("value").unwrap(), "a & b > c");
        assert!(matches!(p.next(),Some(Event::Text(x)) if x=="abc"));
        assert!(matches!(p.next(),Some(Event::Text(x)) if x=="🚀"));
        assert!(matches!(p.next(), Some(Event::Start(_))));
        assert!(matches!(p.next(), Some(Event::End("b"))));
        assert_eq!(parse(&"<a>".repeat(500)).count(), 128);
    }
}
