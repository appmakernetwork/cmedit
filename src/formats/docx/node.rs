//! Small namespaced OOXML subtrees. Stream the body one block at a
//! time, including blocks inside structured document tags. Do not look up
//! a namespace on the network, expand a DTD, or follow an XML inclusion.
use super::{Result, units};
use crate::formats::xml::{self, Event, Tag};
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ns {
    Word,
    Drawing,
    Math,
    DublinCore,
    Markup,
    Unqualified,
    Xml,
    WordDrawing,
    Picture,
    LockedCanvas,
    Chart,
    Diagram,
    Relationship,
    Extended,
    PackageRel,
    ContentTypes,
    Core,
    Shape,
    Group,
    Canvas,
    Word14,
    Drawing14,
    DiagramDrawing,
    Svg,
    Vml,
    Office,
    Word10,
    DublinTerms,
    Other,
}
fn namespace(uri: &str) -> Ns {
    use Ns::*;
    match uri.trim() {
        "" => Unqualified,
        "http://www.w3.org/XML/1998/namespace" => Xml,
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        | "http://purl.oclc.org/ooxml/wordprocessingml/main"
        | "w" => Word,
        "http://schemas.openxmlformats.org/drawingml/2006/main"
        | "http://purl.oclc.org/ooxml/drawingml/main" => Drawing,
        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
        | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing" => WordDrawing,
        "http://schemas.openxmlformats.org/drawingml/2006/picture"
        | "http://purl.oclc.org/ooxml/drawingml/picture" => Picture,
        "http://schemas.openxmlformats.org/drawingml/2006/lockedCanvas"
        | "http://purl.oclc.org/ooxml/drawingml/lockedCanvas" => LockedCanvas,
        "http://schemas.openxmlformats.org/drawingml/2006/chart"
        | "http://purl.oclc.org/ooxml/drawingml/chart" => Chart,
        "http://schemas.openxmlformats.org/drawingml/2006/diagram"
        | "http://purl.oclc.org/ooxml/drawingml/diagram" => Diagram,
        "http://schemas.openxmlformats.org/officeDocument/2006/math"
        | "http://purl.oclc.org/ooxml/officeDocument/math" => Math,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
        | "http://purl.oclc.org/ooxml/officeDocument/relationships" => Relationship,
        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"
        | "http://purl.oclc.org/ooxml/officeDocument/extendedProperties" => Extended,
        "http://schemas.openxmlformats.org/markup-compatibility/2006" => Markup,
        "http://schemas.openxmlformats.org/package/2006/relationships" => PackageRel,
        "http://schemas.openxmlformats.org/package/2006/content-types" => ContentTypes,
        "http://schemas.openxmlformats.org/package/2006/metadata/core-properties" => Core,
        "http://schemas.microsoft.com/office/word/2010/wordprocessingShape" => Shape,
        "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" => Group,
        "http://schemas.microsoft.com/office/word/2010/wordprocessingCanvas" => Canvas,
        "http://schemas.microsoft.com/office/word/2010/wordml" => Word14,
        "http://schemas.microsoft.com/office/word/2010/wordprocessingDrawing" => Drawing14,
        "http://schemas.microsoft.com/office/drawing/2008/diagram" => DiagramDrawing,
        "http://schemas.microsoft.com/office/drawing/2016/SVG/main" => Svg,
        "urn:schemas-microsoft-com:vml" => Vml,
        "urn:schemas-microsoft-com:office:office" => Office,
        "urn:schemas-microsoft-com:office:word" => Word10,
        "http://purl.org/dc/elements/1.1/" => DublinCore,
        "http://purl.org/dc/terms/" => DublinTerms,
        _ => Other,
    }
}

fn resolve(scopes: &[(&str, Ns)], prefix: &str) -> Ns {
    if prefix == "xml" {
        return Ns::Xml;
    }
    scopes.iter().rev().find(|(k, _)| *k == prefix).map_or_else(
        || match prefix {
            "" => Ns::Unqualified,
            // Also read abbreviated parts that omit the usual declarations.
            "w" => Ns::Word,
            "a" => Ns::Drawing,
            "v" => Ns::Vml,
            "m" => Ns::Math,
            "mc" => Ns::Markup,
            _ => Ns::Other,
        },
        |(_, ns)| *ns,
    )
}

// The reader accepts abbreviated fragments such as <w:body><tbl>...
// Only infer a default at the root. An explicit xmlns='' still wins.
fn implicit_word_root(name: &str, scopes: &[(&str, Ns)], reading_body: bool) -> bool {
    if scopes.iter().any(|(prefix, _)| prefix.is_empty()) {
        return false;
    }
    match name {
        "document" => true,
        "body" => reading_body,
        "w:body" | "w:document" => reading_body && !scopes.iter().any(|(prefix, _)| *prefix == "w"),
        _ => false,
    }
}

fn supports(ns: Ns) -> bool {
    !matches!(ns, Ns::Unqualified | Ns::Other | Ns::Canvas | Ns::Drawing14)
}
#[derive(Debug)]
pub struct Element<'a> {
    pub ns: Ns,
    pub name: &'a str,
    pub text: Cow<'a, str>,
    pub children: Vec<Self>,
    tag: Tag<'a>,
    supported: bool,
    pub cut: bool,
    /// Body paragraph ordinal at entry, or MAX for a separate story.
    pub origin: usize,
    source: bool,
}
impl<'a> Element<'a> {
    pub fn attr(&self, k: &str) -> Cow<'a, str> {
        // Unqualified property names belong to the element vocabulary.
        // A relationship id must never masquerade as a paragraph/note id.
        let owner = self.tag.qualified.split_once(':').map(|(p, _)| p);
        let mut inherited = None;
        for (name, value) in self.tag.raw_attributes() {
            if name == k {
                return xml::entities(value);
            }
            if let Some((prefix, local)) = name.split_once(':')
                && local == k
                && (Some(prefix) == owner
                    || self.ns != Ns::Other && resolve(&[], prefix) == self.ns)
            {
                inherited.get_or_insert(value);
            }
        }
        inherited.map(xml::entities).unwrap_or_default()
    }
    pub fn relationship(&self, k: &str) -> Cow<'a, str> {
        self.tag.attr(k).unwrap_or_default()
    }
    pub fn val(&self) -> Cow<'a, str> {
        self.attr("val")
    }
    pub fn int(&self, k: &str) -> Option<i32> {
        units::integer(&self.attr(k)).map(|n| n.clamp(-100_000_000, 100_000_000) as i32)
    }
    pub fn n(&self) -> Option<i32> {
        self.int("val")
    }
    pub fn number(&self, k: &str) -> Option<f32> {
        self.int(k).map(|i| i as f32)
    }
    pub fn pt(&self, k: &str) -> Option<f32> {
        units::measure(&self.attr(k), 20.).map(|v| v.clamp(-32000., 32000.))
    }
    pub fn pct(&self, k: &str) -> Option<f32> {
        units::percent(&self.attr(k), 1000).map(|v| v as f32)
    }
    pub fn emu(&self, k: &str) -> Option<f32> {
        units::emu(&self.attr(k)).map(super::lines::pt)
    }
    pub fn on(&self) -> bool {
        let value = self.val();
        !["0", "off", "false", "none", "no"]
            .iter()
            .any(|k| value.trim().eq_ignore_ascii_case(k))
    }
    pub fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|e| e.name == name)
    }
    pub fn get(&self, name: &str) -> Cow<'a, str> {
        self.child(name).map_or_else(Cow::default, Self::val)
    }
    pub fn num(&self, name: &str) -> Option<i32> {
        self.child(name)?.n()
    }
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.child(name).map(Self::on)
    }
    pub fn all<'s>(&'s self, name: &'s str) -> impl Iterator<Item = &'s Self> + 's {
        self.children.iter().filter(move |e| e.name == name)
    }
    pub fn find(&self, name: &str) -> Option<&Self> {
        if self.name == name {
            Some(self)
        } else {
            self.children.iter().find_map(|e| e.find(name))
        }
    }
    pub fn visit(&self, f: &mut impl FnMut(&Self) -> bool) {
        if f(self) {
            for c in &self.children {
                c.visit(f)
            }
        }
    }
    /// A row in the reading view corresponds to the first paragraph
    /// that isn't covered by a vertical merge from an earlier row.
    pub fn row_origin(&self) -> usize {
        self.all("tc")
            .filter(|cell| {
                cell.child("tcPr")
                    .and_then(|p| p.child("vMerge"))
                    .is_none_or(|v| v.val() == "restart")
            })
            .find_map(|cell| {
                cell.find("p")
                    .map(|p| p.origin)
                    .filter(|&n| n != usize::MAX)
            })
            .unwrap_or(self.origin)
    }
    pub fn words(&self) -> String {
        let mut s = String::new();
        self.visit(&mut |e| {
            if e.name == "t" {
                s.push_str(&e.text)
            }
            !matches!(e.name, "del" | "moveFrom")
        });
        s
    }
}

/// The reading view can recover a partial document. Close open scopes
/// in reverse order if the tokenizer hits EOF or its depth limit. Keep
/// the raw stream for package parts whose completeness must be checked.
fn reading_events(s: &str) -> impl Iterator<Item = Event<'_>> {
    let mut source = xml::namespaced(s).fuse();
    let mut names = Vec::new();
    std::iter::from_fn(move || {
        loop {
            match source.next() {
                Some(Event::Start(t)) => {
                    names.push(t.name);
                    return Some(Event::Start(t));
                }
                Some(Event::End(_)) if names.is_empty() => continue,
                Some(Event::End(_)) | None => return names.pop().map(Event::End),
                Some(Event::Text(_)) if names.is_empty() => continue,
                other => return other,
            }
        }
    })
}

pub fn tree(s: &str) -> Option<Element<'_>> {
    parse_with(s, &|| false, None, 160_000, supports).ok()
}
#[cfg(test)]
pub fn body<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    mut block: impl FnMut(Element<'a>) -> Result<()>,
) -> Result<usize> {
    body_root(s, stop, &mut block).map(|(_, count)| count)
}
pub(super) fn body_root<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    mut block: impl FnMut(Element<'a>) -> Result<()>,
) -> Result<(Element<'a>, usize)> {
    scoped(s, stop, Some(&mut block), 160_000, supports, false)
}
type Sink<'a, 's> = &'s mut dyn FnMut(Element<'a>) -> Result<()>;
pub(super) fn reflow_body<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    mut block: impl FnMut(Element<'a>) -> Result<()>,
) -> Result<()> {
    scoped(s, stop, Some(&mut block), 160_000, supports, true).map(|_| ())
}
fn parse_with<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    block: Option<Sink<'a, '_>>,
    max_nodes: usize,
    accept: impl Fn(Ns) -> bool,
) -> Result<Element<'a>> {
    scoped(s, stop, block, max_nodes, accept, false).map(|(root, _)| root)
}
fn scoped<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    block: Option<Sink<'a, '_>>,
    max_nodes: usize,
    accept: impl Fn(Ns) -> bool,
    reflow: bool,
) -> Result<(Element<'a>, usize)> {
    if reflow {
        read_events(reading_events(s), stop, block, max_nodes, accept, true)
    } else {
        read_events(xml::namespaced(s), stop, block, max_nodes, accept, false)
    }
}

fn read_events<'a>(
    events: impl Iterator<Item = Event<'a>>,
    stop: &dyn Fn() -> bool,
    mut block: Option<Sink<'a, '_>>,
    max_nodes: usize,
    accept: impl Fn(Ns) -> bool,
    reflow: bool,
) -> Result<(Element<'a>, usize)> {
    let mut paragraphs = 0usize;
    let mut stack: Vec<(Element<'a>, usize, bool)> = vec![];
    let mut scopes = vec![];
    let mut has_body = false;
    let mut count = 0usize;
    let mut skip = 0usize;
    for (event_id, event) in events.enumerate() {
        if event_id.is_multiple_of(1024) && stop() {
            return Err("Cancelled");
        }
        if skip > 0 {
            match event {
                Event::Start(_) => skip += 1,
                Event::End(_) => skip -= 1,
                Event::Text(_) => {}
            }
            continue;
        }
        match event {
            Event::Start(tag) => {
                if stack.len() >= 256 {
                    return Err("DOCX XML nesting or node limit");
                }
                if count >= max_nodes
                    && let Some((parent, _, false)) = stack.last_mut()
                {
                    parent.cut = true;
                    skip = 1;
                    continue;
                }
                count = count.saturating_add(1);
                let prev = scopes.len();
                for (key, raw) in tag.raw_attributes() {
                    if let Some(prefix) = key
                        .strip_prefix("xmlns:")
                        .or_else(|| (key == "xmlns").then_some(""))
                    {
                        if scopes.len() >= 64 {
                            break;
                        }
                        let uri = xml::entities(raw);
                        let mut ns = namespace(&uri);
                        // As with an undeclared w prefix, the text-only reader
                        // accepts abbreviated documents with a symbolic root
                        // binding. Preserve real URIs and nested redeclarations.
                        if reflow
                            && stack.is_empty()
                            && tag.qualified == "w:document"
                            && prefix == "w"
                            && ns == Ns::Other
                            && uri.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                        {
                            ns = Ns::Word;
                        }
                        scopes.push((prefix, ns))
                    }
                }
                if stack.is_empty() && implicit_word_root(tag.qualified, &scopes, block.is_some()) {
                    scopes.push(("", Ns::Word));
                }
                count = count.saturating_add(
                    tag.raw_attributes()
                        .filter(|(k, _)| *k != "xmlns" && !k.starts_with("xmlns:"))
                        .count(),
                );
                let prefix = tag.qualified.split_once(':').map_or("", |(a, _)| a);
                let ns = resolve(&scopes, prefix);
                let name = tag.name;
                let supported = name != "Choice"
                    || tag.attr("Requires").is_some_and(|v| {
                        !v.trim().is_empty()
                            && v.split_whitespace().all(|k| accept(resolve(&scopes, k)))
                    });
                let container = block.is_some()
                    && ns == Ns::Word
                    && (name == "body"
                        || stack.last().is_some_and(|p| p.2)
                            && matches!(
                                name,
                                "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo"
                            ));
                has_body |= ns == Ns::Word && name == "body";
                // Number the source stream *before* choosing a markup branch.
                // All choices consume ordinals. A selected fallback repeats
                // the preceding ordinal. Auxiliary stories have no body origin.
                let parent = stack.last().map(|(e, _, _)| e);
                let separate = ns == Ns::Word
                    && matches!(
                        name,
                        "drawing"
                            | "pict"
                            | "object"
                            | "txbxContent"
                            | "del"
                            | "moveFrom"
                            | "sectPr"
                            | "background"
                            | "sdtPr"
                            | "sdtEndPr"
                            | "rPrChange"
                            | "pPrChange"
                            | "framePr"
                    );
                let source = (block.is_some() && ns == Ns::Word && name == "body"
                    || parent.is_some_and(|p| p.source))
                    && !separate
                    && !(ns == Ns::Markup && name == "Fallback");
                let origin = if source {
                    let n = paragraphs;
                    if ns == Ns::Word && name == "p" {
                        paragraphs += 1;
                    }
                    n
                } else if !separate && parent.is_some_and(|p| p.origin != usize::MAX) {
                    paragraphs.saturating_sub(1)
                } else {
                    usize::MAX
                };
                stack.push((
                    Element {
                        source,
                        origin,
                        ns,
                        name,
                        text: Cow::Borrowed(""),
                        children: vec![],
                        tag,
                        supported,
                        cut: count > max_nodes,
                    },
                    prev,
                    container,
                ));
            }
            Event::End(name) => {
                let Some((mut e, prev, container)) = stack.pop() else {
                    continue;
                };
                if name != e.name {
                    return Err("Malformed DOCX XML");
                }
                scopes.truncate(prev);
                let alternate = e.ns == Ns::Markup && name == "AlternateContent";
                if alternate {
                    let choice = e
                        .children
                        .iter()
                        .position(|x| x.ns == Ns::Markup && x.name == "Choice" && x.supported)
                        .or_else(|| {
                            e.children
                                .iter()
                                .position(|x| x.ns == Ns::Markup && x.name == "Fallback")
                        });
                    let keep = choice
                        .map_or_else(Vec::new, |i| std::mem::take(&mut e.children[i].children));
                    e.children = keep;
                }
                if let Some((parent, _, stream)) = stack.last_mut() {
                    if *stream && !container {
                        if let Some(cb) = &mut block {
                            cb(e)?
                        }
                        count = 0;
                    } else if alternate {
                        parent.cut |= e.cut;
                        parent.children.append(&mut e.children)
                    } else if !container {
                        parent.cut |= e.cut;
                        parent.children.push(e)
                    }
                } else if block.is_some() && !has_body {
                    return Err("DOCX has no document body");
                } else {
                    return Ok((e, paragraphs));
                }
            }
            Event::Text(s) => {
                if let Some((e, _, _)) = stack.last_mut()
                    && (matches!(e.name, "t" | "v" | "instrText" | "delText" | "f")
                        || !s.trim().is_empty())
                {
                    if count >= max_nodes {
                        e.cut = true;
                        continue;
                    }
                    count += 1;
                    if e.text.is_empty() {
                        e.text = s
                    } else {
                        e.text.to_mut().push_str(&s)
                    }
                }
            }
        }
    }
    Err("Incomplete DOCX XML")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_text_reflow_synthesizes_trailing_end_tags() {
        let truncated = "<w:document><w:body><w:p><w:r><w:t>hello";
        let mut text = String::new();
        reflow_body(truncated, &|| false, |e| {
            text.push_str(&e.words());
            Ok(())
        })
        .unwrap();
        assert_eq!(text, "hello");
        assert!(body(truncated, &|| false, |_| Ok(())).is_err());
        assert!(tree(truncated).is_none());
    }
    #[test]
    fn abbreviated_body_allows_plain_children_without_overriding_explicit_scopes() {
        let children = |s| {
            let mut got = Vec::new();
            body(s, &|| false, |e| {
                got.push(e.ns);
                Ok(())
            })
            .unwrap();
            got
        };
        assert_eq!(
            children("<w:body><tbl/><p xmlns=''/><p/></w:body>"),
            [Ns::Word, Ns::Unqualified, Ns::Word]
        );
        assert_eq!(children("<body><p/></body>"), [Ns::Word]);
        assert_eq!(
            children("<w:body xmlns:w='w'><tbl/><w:p/></w:body>"),
            [Ns::Unqualified, Ns::Word]
        );
        assert_eq!(
            children("<w:document xmlns=''><w:body><p/></w:body></w:document>"),
            [Ns::Unqualified]
        );
        assert_eq!(
            tree("<w:body><tbl/></w:body>").unwrap().children[0].ns,
            Ns::Unqualified
        );
    }

    #[test]
    fn namespace_scope_and_alternate_content() {
        let s = r#"<x:document xmlns:x="http://purl.oclc.org/ooxml/wordprocessingml/main"><x:body><x:p><x:t>one</x:t><x:t xmlns:x="unknown">ignored</x:t><x:t>two</x:t></x:p><mc:AlternateContent><mc:Choice Requires="unknown"><x:p><x:t>no</x:t></x:p></mc:Choice><mc:Fallback><x:p><x:t>yes</x:t></x:p></mc:Fallback></mc:AlternateContent></x:body></x:document>"#;
        let mut text = String::new();
        body(s, &|| false, |b| {
            b.visit(&mut |e| {
                if e.ns == Ns::Word {
                    text.push_str(&e.text)
                }
                true
            });
            Ok(())
        })
        .unwrap();
        assert_eq!(text, "onetwoyes")
    }
}

#[cfg(test)]
#[path = "../../../tests/original/xml_ns.rs"]
pub(crate) mod original_xml_ns;
