//! Small namespaced OOXML subtrees. Stream the body one block at a
//! time, including blocks inside structured document tags. Do not look up
//! a namespace on the network, expand a DTD, or follow an XML inclusion.
use super::Result;
use crate::formats::xml::{self, Event, Tag};
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ns {
    Word,
    Drawing,
    Math,
    DublinCore,
    Markup,
    Other,
}
fn namespace(uri: &str) -> Ns {
    match uri {
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        | "http://purl.oclc.org/ooxml/wordprocessingml/main"
        | "w" => Ns::Word,
        "http://schemas.openxmlformats.org/drawingml/2006/main"
        | "http://purl.oclc.org/ooxml/drawingml/main" => Ns::Drawing,
        "http://schemas.openxmlformats.org/officeDocument/2006/math"
        | "http://purl.oclc.org/ooxml/officeDocument/math" => Ns::Math,
        "http://purl.org/dc/elements/1.1/" => Ns::DublinCore,
        "http://schemas.openxmlformats.org/markup-compatibility/2006" => Ns::Markup,
        _ => Ns::Other,
    }
}
#[derive(Debug)]
pub struct Element<'a> {
    pub ns: Ns,
    pub name: &'a str,
    pub text: Cow<'a, str>,
    pub children: Vec<Self>,
    tag: Tag<'a>,
    supported: bool,
}
impl<'a> Element<'a> {
    pub fn attr(&self, k: &str) -> Cow<'a, str> {
        self.tag.attr(k).unwrap_or_default()
    }
    pub fn val(&self) -> Cow<'a, str> {
        self.attr("val")
    }
    pub fn int(&self, k: &str) -> Option<i32> {
        self.attr(k)
            .parse::<i64>()
            .ok()
            .map(|n| n.clamp(-100_000_000, 100_000_000) as i32)
    }
    pub fn n(&self) -> Option<i32> {
        self.int("val")
    }
    pub fn number(&self, k: &str) -> Option<f32> {
        self.int(k).map(|i| i as f32)
    }
    pub fn pt(&self, k: &str) -> Option<f32> {
        self.number(k).map(|v| (v / 20.).clamp(-32000., 32000.))
    }
    pub fn on(&self) -> bool {
        !matches!(self.val().as_ref(), "0" | "off" | "false" | "none" | "no")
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

pub fn tree(s: &str) -> Option<Element<'_>> {
    parse(s, &|| false, None).ok()
}
pub fn body<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    mut block: impl FnMut(Element<'a>) -> Result<()>,
) -> Result<()> {
    parse(s, stop, Some(&mut block)).map(|_| ())
}
type Sink<'a, 's> = &'s mut dyn FnMut(Element<'a>) -> Result<()>;
fn parse<'a>(
    s: &'a str,
    stop: &dyn Fn() -> bool,
    mut block: Option<Sink<'a, '_>>,
) -> Result<Element<'a>> {
    let mut stack: Vec<(Element<'a>, usize, bool)> = vec![];
    let mut scopes = vec![];
    let mut has_body = false;
    let mut count = 0usize;
    for (event_id, event) in xml::parse(s).enumerate() {
        if event_id.is_multiple_of(1024) && stop() {
            return Err("Cancelled");
        }
        match event {
            Event::Start(tag) => {
                count += 1;
                if count > 160000 || stack.len() >= 96 {
                    return Err("DOCX XML nesting or node limit");
                }
                let prev = scopes.len();
                for (key, uri) in tag.attributes().take(128) {
                    if let Some(prefix) = key
                        .strip_prefix("xmlns:")
                        .or_else(|| (key == "xmlns").then_some(""))
                    {
                        if scopes.len() >= 1024 {
                            return Err("DOCX namespace limit");
                        }
                        scopes.push((prefix, namespace(&uri)))
                    }
                }
                let lookup = |key: &str| {
                    scopes.iter().rev().find(|(k, _)| *k == key).map_or_else(
                        || match key {
                            "" | "w" => Ns::Word,
                            "a" => Ns::Drawing,
                            "m" => Ns::Math,
                            "mc" => Ns::Markup,
                            _ => Ns::Other,
                        },
                        |(_, v)| *v,
                    )
                };
                let prefix = tag.qualified.split_once(':').map_or("", |(a, _)| a);
                let ns = lookup(prefix);
                let name = tag.name;
                let supported = name != "Choice"
                    || tag.attr("Requires").is_some_and(|v| {
                        v.split_whitespace().all(|k| {
                            matches!(k, "wps" | "wpg" | "wpc" | "w14" | "pic" | "asvg")
                                || lookup(k) != Ns::Other
                        })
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
                stack.push((
                    Element {
                        ns,
                        name,
                        text: Cow::Borrowed(""),
                        children: vec![],
                        tag,
                        supported,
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
                if e.ns == Ns::Markup && name == "AlternateContent" {
                    let choice = e
                        .children
                        .iter()
                        .position(|x| x.name == "Choice" && x.supported)
                        .or_else(|| e.children.iter().position(|x| x.name == "Fallback"));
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
                    } else if !container {
                        parent.children.push(e)
                    }
                } else if block.is_some() && !has_body {
                    return Err("DOCX has no document body");
                } else {
                    return Ok(e);
                }
            }
            Event::Text(s) => {
                if let Some((e, _, _)) = stack.last_mut()
                    && (matches!(e.name, "t" | "v" | "instrText" | "delText" | "f")
                        || !s.trim().is_empty())
                {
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
