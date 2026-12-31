//! Limited, static CSS. Stylesheets have no network, scripting, font or
//! animation hooks. Charge selector matching and materialisation separately.
use super::dom::{Additions, Attribute, Tree};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    rc::Rc,
};

fn comments(mut s: &str) -> Cow<'_, str> {
    if !s.contains("/*") {
        return Cow::Borrowed(s);
    }
    let mut out = String::new();
    while let Some((a, b)) = s.split_once("/*") {
        out.push_str(a);
        out.push(' ');
        s = b.split_once("*/").map_or("", |x| x.1);
    }
    out.push_str(s);
    Cow::Owned(out)
}
pub(super) fn separator(s: &str, want: char) -> Option<usize> {
    let mut quote = None;
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None
            }
            continue;
        }
        if c == want && depth == 0 {
            return Some(i);
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => (),
        }
    }
    None
}
#[derive(Clone, Copy)]
struct Decl<'a> {
    key: &'a str,
    value: &'a str,
    important: bool,
}
// Reject malformed colours before choosing the cascade winner. In
// particular, 'none' is a valid paint but cannot supply currentColor.
fn valid_value(key: &str, value: &str) -> bool {
    if ["inherit", "initial", "unset"]
        .iter()
        .any(|k| value.eq_ignore_ascii_case(k))
    {
        return true;
    }
    match key {
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" => {
            super::values::fraction(value).is_some()
        }
        "fill" | "stroke" => {
            let paint = match super::url(value) {
                Some((_, "")) => return true,
                Some((_, fallback)) => fallback,
                None => value,
            };
            paint.eq_ignore_ascii_case("none")
                || matches!(paint, "context-fill" | "context-stroke")
                || super::color(paint, super::BLACK).is_some()
        }
        "color" | "stop-color" | "flood-color" | "lighting-color" => {
            super::color(value, super::BLACK).is_some()
        }
        _ => true,
    }
}
fn decls(mut text: &str) -> Vec<Decl<'_>> {
    let mut out = vec![];
    while !text.is_empty() && out.len() < 128 {
        let n = separator(text, ';').unwrap_or(text.len());
        let part = &text[..n];
        text = text.get(n + 1..).unwrap_or("");
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if key.len() > 64 || value.len() > 65536 || key.is_empty() || value.is_empty() {
            continue;
        }
        let force = value.strip_suffix("!important");
        let value = force.unwrap_or(value).trim_end();
        let important = force.is_some();
        if !valid_value(key, value) {
            continue;
        }
        if key == "font" {
            let mut rest = value;
            let mut style = "normal";
            let mut weight = "normal";
            for word in value.split_ascii_whitespace().take(10) {
                rest = rest[word.len()..].trim_start();
                match word {
                    "normal" | "small-caps" => continue,
                    "italic" | "oblique" => style = word,
                    "bold" | "bolder" | "lighter" | "100" | "200" | "300" | "400" | "500"
                    | "600" | "700" | "800" | "900" => weight = word,
                    size => {
                        let size = size.split('/').next().unwrap_or("");
                        if super::length(size, 1., 1.).is_none() {
                            break;
                        }
                        if let Some(line) = rest.strip_prefix('/') {
                            let line = line.trim_start();
                            rest = line
                                .split_once(char::is_whitespace)
                                .map_or("", |s| s.1.trim_start());
                        }
                        if !rest.is_empty() {
                            for (key, value) in [
                                ("font-style", style),
                                ("font-weight", weight),
                                ("font-size", size),
                                ("font-family", rest),
                            ] {
                                out.push(Decl {
                                    key,
                                    value,
                                    important,
                                });
                            }
                        }
                        break;
                    }
                }
            }
        } else {
            out.push(Decl {
                key,
                value,
                important,
            });
        }
    }
    out
}
enum Test<'a> {
    Type(&'a str),
    Class(&'a str),
    Id(&'a str),
    Attr(&'a str, Option<&'a str>),
    First,
    Root,
    Last,
    Never,
}
impl Test<'_> {
    fn matches(&self, tree: &Tree, id: usize) -> bool {
        let e = tree.get(id);
        match self {
            Self::Type(tag) => *tag == e.tag,
            Self::Class(name) => e.get("class").split_ascii_whitespace().any(|c| c == *name),
            Self::Id(name) => e.get("id") == *name,
            Self::Attr(k, x) => e.attr(k).is_some_and(|v| x.is_none_or(|s| s == v)),
            Self::First => e.position == 1,
            Self::Last => e
                .parent()
                .is_some_and(|p| tree.get(p).children.last() == Some(&id)),
            Self::Root => id == 0,
            Self::Never => false,
        }
    }
}
struct Selector<'a> {
    parts: Vec<(bool, Vec<Test<'a>>)>,
    priority: u32,
}
fn name<'a>(s: &mut &'a str) -> Option<&'a str> {
    let n = s
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_')))
        .unwrap_or(s.len());
    if n == 0 {
        return None;
    }
    let word = &s[..n];
    *s = &s[n..];
    Some(word)
}
fn parse_selector(mut s: &str) -> Option<Selector<'_>> {
    s = s.trim();
    if s.is_empty() || s.len() > 1024 {
        return None;
    }
    let (mut parts, mut priority, mut direct) = (vec![], 0u32, false);
    while !s.is_empty() {
        if parts.len() >= 16 {
            return None;
        }
        let before = s;
        let mut tests = vec![];
        if let Some(rest) = s.strip_prefix('*') {
            s = rest
        } else if let Some(word) = name(&mut s) {
            tests.push(Test::Type(word));
            priority += 1
        }
        while let Some(&b) = s.as_bytes().first() {
            let t = match b {
                b'.' => {
                    s = &s[1..];
                    Test::Class(name(&mut s)?)
                }
                b'#' => {
                    s = &s[1..];
                    priority += 65536 - 256;
                    Test::Id(name(&mut s)?)
                }
                b'[' => {
                    let (attr, tail) = s[1..].split_once(']')?;
                    s = tail;
                    let (k, v) = attr.split_once('=').map_or((attr, None), |(k, v)| {
                        (k, Some(v.trim().trim_matches(['\'', '"'])))
                    });
                    Test::Attr(k.trim(), v)
                }
                b':' => {
                    s = &s[1..];
                    match name(&mut s)? {
                        "first-child" => Test::First,
                        "last-child" => Test::Last,
                        "root" => Test::Root,
                        _ => Test::Never,
                    }
                }
                _ => break,
            };
            priority += 256;
            tests.push(t);
            if tests.len() > 12 {
                return None;
            }
        }
        if before.len() == s.len() {
            return None;
        }
        parts.push((direct, tests));
        let rest = s.trim_start();
        direct = rest.starts_with('>');
        if direct {
            s = rest[1..].trim_start();
            if s.is_empty() {
                return None;
            }
        } else {
            if !rest.is_empty() && rest.len() == s.len() {
                return None;
            }
            s = rest;
        }
    }
    Some(Selector { parts, priority })
}
impl Selector<'_> {
    fn matches(&self, tree: &Tree, mut i: usize, work: &mut usize) -> Result<bool, &'static str> {
        let mut immediate = true;
        for (n, (direct, tests)) in self.parts.iter().rev().enumerate() {
            if n > 0 {
                let Some(parent) = tree.get(i).parent() else {
                    return Ok(false);
                };
                i = parent
            }
            loop {
                let e = tree.get(i);
                let cost = 1 + tests.len() * (1 + e.attr_count() + e.get("class").len() / 8);
                *work = work.checked_sub(cost).ok_or("SVG stylesheet work limit")?;
                if tests.iter().all(|t| t.matches(tree, i)) {
                    break;
                }
                if immediate {
                    return Ok(false);
                }
                let Some(p) = e.parent() else {
                    return Ok(false);
                };
                i = p
            }
            immediate = *direct;
        }
        Ok(true)
    }
}
struct Rule<'a> {
    selectors: Vec<Selector<'a>>,
    values: Vec<Decl<'a>>,
}
fn sheet(mut s: &str) -> Vec<Rule<'_>> {
    let mut rules = vec![];
    while !s.trim_start().is_empty() && rules.len() < 2048 {
        s = s.trim_start();
        let Some(n) = s.find([';', '{']) else { break };
        let (head, rest) = s.split_at(n);
        if let Some(tail) = rest.strip_prefix(';') {
            s = tail;
            continue;
        }
        let Some(end) = separator(&rest[1..], '}') else {
            break;
        };
        let body = &rest[1..1 + end];
        s = &rest[2 + end..];
        if head.starts_with('@') || head.len() > 4096 {
            continue;
        }
        if let Some(selectors) = head
            .split(',')
            .map(parse_selector)
            .collect::<Option<Vec<_>>>()
        {
            rules.push(Rule {
                selectors,
                values: decls(body),
            })
        }
    }
    rules
}
type Winners<'a> = HashMap<&'a str, ((bool, u32), &'a str)>;
fn put<'a>(map: &mut Winners<'a>, d: Decl<'a>, score: u32) {
    let key = (d.important, score);
    if map.get(d.key).is_none_or(|v| v.0 <= key) {
        map.insert(d.key, (key, d.value));
    }
}
pub(super) fn apply(
    tree: &mut Tree,
    source: &str,
    stop: &dyn Fn() -> bool,
) -> Result<(), &'static str> {
    if source.len() > 1024 * 1024 {
        return Err("SVG stylesheet too large");
    }
    let css = comments(source);
    let rules = sheet(&css);
    let mut work = 96_000_000usize;
    let mut space = 24_000_000usize;
    // Resolve against the original attributes so a computed presentation
    // property cannot change the match of a later descendant selector.
    let mut pending = vec![];
    let mut repeated: HashMap<String, Rc<Additions>> = HashMap::new();
    let mut shared = HashSet::<Rc<Additions>>::new();
    for i in 0..tree.nodes.len() {
        let e = tree.get(i);
        if e.tag.is_empty() || rules.is_empty() && e.get("style").is_empty() {
            continue;
        }
        if stop() {
            return Err("Cancelled");
        }
        let raw = e.get("style");
        if rules.is_empty()
            && let Some(changes) = repeated.get(raw)
        {
            space = space
                .checked_sub(changes.cost)
                .ok_or("SVG stylesheet expansion limit")?;
            tree.nodes[i].merge(changes.clone());
            continue;
        }
        let inline = comments(raw);
        let mut map = HashMap::new();
        for r in &rules {
            let mut score = None;
            for sel in &r.selectors {
                if sel.matches(tree, i, &mut work)? {
                    score = Some(sel.priority.max(score.unwrap_or(0)))
                }
            }
            if let Some(score) = score {
                work = work
                    .checked_sub(r.values.len() * 4)
                    .ok_or("SVG cascade work limit")?;
                for &d in &r.values {
                    put(&mut map, d, score)
                }
            }
        }
        for d in decls(&inline) {
            put(&mut map, d, u32::MAX)
        }
        if map.is_empty() {
            continue;
        }
        let available = space;
        let mut changes = Vec::with_capacity(map.len());
        for (k, (_, v)) in map {
            space = space
                .checked_sub(64 + k.len() + v.len())
                .ok_or("SVG stylesheet expansion limit")?;
            changes.push(Attribute::resolved(k, v))
        }
        // Every use pays the full expansion cost. Bound both caches,
        // including inline keys that point into temporary comment buffers.
        changes.sort_unstable_by(|a, b| a.pair().0.cmp(b.pair().0));
        let additions = Additions::new(changes, available - space);
        if rules.is_empty() {
            let additions = Rc::new(additions);
            if repeated.len() < 256 && raw.len() <= 256 && additions.cost <= 1024 {
                repeated.insert(raw.to_owned(), additions.clone());
            }
            tree.nodes[i].merge(additions);
        } else {
            let list = if let Some(old) = shared.get(&additions) {
                old.clone()
            } else {
                let list = Rc::new(additions);
                if shared.len() < 256 && list.cost <= 1024 {
                    shared.insert(list.clone());
                }
                list
            };
            pending.push((i, list));
        }
    }
    for (i, values) in pending {
        tree.nodes[i].merge(values)
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/original/svg_css.rs"]
pub(super) mod original_svg_css;

#[cfg(test)]
mod tests {
    use crate::formats::svg::parse;
    use crate::vector::{Matrix, Pixel, render};

    fn swatch(attrs: &str) -> Pixel {
        let drawing = format!(
            r#"<svg width="8" height="8" fill="magenta" color="olive">
          <rect width="8" height="8" {attrs}/>
        </svg>"#
        );
        let scene = parse(drawing.as_bytes()).unwrap();
        render(&scene, 8, 8, Matrix::ID, [0; 4], &|| false)
            .unwrap()
            .image
            .pixels[36]
    }

    #[test]
    fn invalid_colours_and_opacity_leave_valid_fallbacks_in_effect() {
        for attrs in [
            "style='fill:red; fill:rgb(0, 100%, 30)'",
            "style='fill:red; fill:rgb(0,185,,0) !important'",
            "fill='red' style='fill:hsl(0,20% 30%)'",
            "style='fill:currentColor; color:red; color:none'",
            "style='fill:currentColor; color:red; color:url(#x)'",
            "style='fill:red; fill:url(#missing) bogus'",
        ] {
            assert_eq!(swatch(attrs), [255, 0, 0, 255], "{attrs}");
        }
        assert_eq!(
            swatch("style='fill:red;fill-opacity:20%;fill-opacity:bogus'"),
            [255, 0, 0, 51]
        );
    }

    #[test]
    fn gradient_stops_and_url_fallbacks_keep_their_own_colour_context() {
        let scene = parse(
            br##"<svg width="6" height="2" color="red">
          <defs>
            <linearGradient id="a">
              <stop color="initial" stop-color="currentColor"/>
            </linearGradient>
            <linearGradient id="b" color="hsl(240 100 50)">
              <stop style="stop-color:currentColor;stop-color:none"/>
            </linearGradient>
          </defs>
          <rect width="2" height="2" fill="url(#a)"/>
          <rect x="2" width="2" height="2" fill="url(#b)"/>
          <rect x="4" width="2" height="2" style="fill:url(#missing) currentColor"/>
        </svg>"##,
        )
        .unwrap();
        let image = render(&scene, 6, 2, Matrix::ID, [0; 4], &|| false)
            .unwrap()
            .image;
        assert_eq!(image.pixels[0], [0, 0, 0, 255]);
        assert_eq!(image.pixels[2], [0, 0, 255, 255]);
        assert_eq!(image.pixels[4], [255, 0, 0, 255]);
    }

    #[test]
    fn inherited_paint_can_be_reset_and_currentcolor_is_resolved_on_the_child() {
        assert_eq!(swatch("fill='initial'"), [0, 0, 0, 255]);
        assert_eq!(swatch("fill='unset'"), [255, 0, 255, 255]);
        assert_eq!(swatch("fill='NONE'"), [0; 4]);
        assert_eq!(
            swatch("fill='currentColor' color='initial'"),
            [0, 0, 0, 255]
        );
        assert_eq!(
            swatch("fill='currentColor' color='hsl(240 100 50)'"),
            [0, 0, 255, 255]
        );
        let scene = parse(
            br#"<svg width="4" height="2" stroke="red" fill="lime" fill-opacity=".2">
          <rect width="2" height="2" stroke="initial" fill-opacity="unset"/>
          <rect x="2" width="2" height="2" stroke="initial" fill-opacity="initial"/>
        </svg>"#,
        )
        .unwrap();
        let image = render(&scene, 4, 2, Matrix::ID, [0; 4], &|| false)
            .unwrap()
            .image;
        assert_eq!(
            &image.pixels[..4],
            &[
                [0, 255, 0, 51],
                [0, 255, 0, 51],
                [0, 255, 0, 255],
                [0, 255, 0, 255]
            ]
        );
    }
}
