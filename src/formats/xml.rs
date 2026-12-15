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
impl<'a> Tag<'a> {
    pub fn attributes(self) -> impl Iterator<Item = (&'a str, Cow<'a, str>)> {
        let mut s = self.attrs;
        std::iter::from_fn(move || {
            let (name, rest) = s.trim_start().split_once('=')?;
            let rest = rest.trim_start();
            let quote = rest.chars().next()?;
            if !matches!(quote, '\'' | '"') {
                return None;
            }
            let (value, tail) = rest[1..].split_once(quote)?;
            s = tail;
            Some((name.trim_end(), entities(value)))
        })
    }
    pub fn attr(self, key: &str) -> Option<Cow<'a, str>> {
        // Skip decoding values of other keys. Some office and SVG attributes
        // contain an entire embedded picture or path.
        let mut s = self.attrs;
        while !s.is_empty() {
            let (name, rest) = s.trim_start().split_once('=')?;
            let rest = rest.trim_start();
            let quote = rest.chars().next()?;
            if !matches!(quote, '\'' | '"') {
                return None;
            }
            let (value, tail) = rest[1..].split_once(quote)?;
            if name.trim_end() == key || local(name.trim_end()) == key {
                return Some(entities(value));
            }
            s = tail;
        }
        None
    }
}

#[derive(Debug)]
pub enum Event<'a> {
    Start(Tag<'a>),
    End(&'a str),
    Text(Cow<'a, str>),
}

pub struct Events<'a> {
    rest: &'a str,
    pending: Option<&'a str>,
    depth: usize,
    left: usize,
}
pub fn parse(source: &str) -> Events<'_> {
    Events {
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
            let s = self.rest;
            if !s.starts_with('<') {
                let n = s.find('<').unwrap_or(s.len());
                self.rest = &s[n..];
                return Some(Event::Text(entities(&s[..n])));
            }
            if let Some(inner) = s.strip_prefix("<!--") {
                self.rest = inner.split_once("-->")?.1;
                continue;
            }
            if let Some(inner) = s.strip_prefix("<![CDATA[") {
                let (text, tail) = inner.split_once("]]>")?;
                self.rest = tail;
                return Some(Event::Text(Cow::Borrowed(text)));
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
            if tag.starts_with(['?', '!']) {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                self.depth = self.depth.saturating_sub(1);
                return Some(Event::End(local(name.trim())));
            }
            let empty = tag.ends_with('/');
            let tag = tag.trim_end_matches('/').trim();
            let space = tag.find(char::is_whitespace).unwrap_or(tag.len());
            let name = local(&tag[..space]);
            if empty {
                self.pending = Some(name)
            } else {
                self.depth += 1;
                if self.depth > 128 {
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
