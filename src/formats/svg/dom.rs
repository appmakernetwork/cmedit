//! An index arena keeps references and CSS ancestry independent of the
//! expansion order of use/symbol and paint servers.
use super::css;
use crate::formats::{
    inflate,
    xml::{self, Event},
};
use std::{borrow::Cow, collections::HashMap};

pub const LIMIT: usize = 16 * 1024 * 1024;

pub fn decompress(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    const BAD: &str = "Invalid SVG gzip member";
    if bytes.len() < 18
        || bytes.len() > LIMIT
        || !bytes.starts_with(&[31, 139, 8])
        || bytes[3] & 224 != 0
    {
        return Err(BAD);
    }
    let flags = bytes[3];
    let (head, footer) = bytes.split_at(bytes.len() - 8);
    let mut data = &head[10..];
    if flags & 4 != 0 {
        let n = u16::from_le_bytes(data.get(..2).ok_or(BAD)?.try_into().unwrap());
        data = data.get(n as usize + 2..).ok_or(BAD)?;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            data = &data[data.iter().position(|x| *x == 0).ok_or(BAD)? + 1..]
        }
    }
    if flags & 2 != 0 {
        data = data.get(2..).ok_or(BAD)?
    }
    let out = inflate::raw(data, LIMIT)?;
    // Some producers omit both checksums (including CMeDit's fixtures).
    if footer != [0; 8]
        && (inflate::crc32(&out).to_le_bytes() != footer[..4]
            || (out.len() as u32).to_le_bytes() != footer[4..])
    {
        return Err("SVG gzip checksum mismatch");
    }
    Ok(out)
}
pub fn decode(data: &[u8]) -> Result<Cow<'_, str>, &'static str> {
    if data.len() > LIMIT {
        return Err("SVG exceeds 16 MiB");
    }
    if data.starts_with(&[31, 139]) {
        let bytes = decompress(data)?;
        if bytes.starts_with(&[31, 139]) {
            return Err("Nested gzip");
        }
        return decode(&bytes).map(|s| Cow::Owned(s.into_owned()));
    }
    let le = data.starts_with(&[255, 254]) || data.starts_with(b"<\0");
    if le || data.starts_with(&[254, 255]) || data.starts_with(b"\0<") {
        if !data.len().is_multiple_of(2) {
            return Err("Truncated UTF-16 SVG");
        }
        let seq = data.as_chunks::<2>().0.iter().map(|b| {
            if le {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        });
        return char::decode_utf16(seq)
            .collect::<Result<String, _>>()
            .map(Cow::Owned)
            .map_err(|_| "Invalid UTF-16 SVG");
    }
    std::str::from_utf8(data)
        .map(Cow::Borrowed)
        .map_err(|_| "Invalid UTF-8 SVG")
}
pub fn sniff(s: &str) -> bool {
    xml::parse(s)
        .find_map(|e| {
            if let Event::Start(t) = e {
                Some(t.name == "svg")
            } else {
                None
            }
        })
        .unwrap_or(false)
}
#[derive(Default, Debug)]
pub(super) struct Element {
    pub tag: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
    pub position: usize,
    pub text: String,
}
impl Element {
    pub fn attr(&self, k: &str) -> Option<&str> {
        self.attrs
            .iter()
            .rev()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    }
    pub fn get(&self, k: &str) -> &str {
        self.attr(k).unwrap_or("")
    }
    pub fn href(&self) -> &str {
        self.attr("href").unwrap_or_else(|| self.get("xlink:href"))
    }
}
pub(super) struct Tree {
    pub nodes: Vec<Element>,
    pub ids: HashMap<String, usize>,
}
impl Tree {
    pub fn get(&self, i: usize) -> &Element {
        &self.nodes[i]
    }
    pub fn by_id(&self, name: &str) -> Option<usize> {
        self.ids.get(name.trim().strip_prefix('#')?).copied()
    }
    pub fn read(source: &str, stop: &dyn Fn() -> bool) -> Result<Self, &'static str> {
        let mut tree = Self {
            nodes: vec![],
            ids: HashMap::new(),
        };
        let mut stack = Vec::<(usize, usize)>::new();
        let mut rules = String::new();
        let mut prefix = "";
        let mut left = 1_000_000usize;
        for event in xml::parse(source) {
            if tree.nodes.len() >= 300_000 {
                return Err("Too many SVG elements");
            }
            if stop() {
                return Err("Cancelled");
            }
            let mut node = match event {
                Event::Start(tag) => {
                    if tree.nodes.is_empty() {
                        if tag.name != "svg" {
                            return Err("Expected an SVG root");
                        }
                        prefix = tag.qualified.split_once(':').map_or("", |x| x.0);
                    }
                    let foreign = tag
                        .qualified
                        .split_once(':')
                        .is_some_and(|(ns, _)| ns != prefix && ns != "svg");
                    let mut attrs = vec![];
                    for (k, v) in tag.attributes() {
                        if k.len() > 256
                            || k.contains(':') && !matches!(k, "xlink:href" | "xml:space")
                        {
                            continue;
                        }
                        left = left.checked_sub(1).ok_or("Too many SVG attributes")?;
                        if attrs.len() >= 128 {
                            return Err("Too many attributes on SVG element");
                        }
                        attrs.push((k.to_owned(), v.into_owned()))
                    }
                    Element {
                        tag: if foreign { "foreignObject" } else { tag.name }.to_owned(),
                        attrs,
                        ..Default::default()
                    }
                }
                Event::Text(text) => {
                    let Some(&(i, _)) = stack.last() else {
                        continue;
                    };
                    match tree.get(i).tag.as_str() {
                        "style" => {
                            rules.push_str(&text);
                            rules.push('\n');
                            continue;
                        }
                        "tspan" | "text" | "textPath" | "a" => Element {
                            text: text.into_owned(),
                            ..Default::default()
                        },
                        _ => continue,
                    }
                }
                Event::End(name) => {
                    let (i, _) = stack.pop().ok_or("Unexpected SVG close tag")?;
                    if !matches!(tree.get(i).tag.as_str(), "foreignObject")
                        && tree.get(i).tag != name
                    {
                        return Err("Mismatched SVG close tag");
                    }
                    if stack.is_empty() {
                        break;
                    }
                    continue;
                }
            };
            let id = tree.nodes.len();
            if let Some((p, num)) = stack.last_mut() {
                if !node.tag.is_empty() {
                    *num += 1
                }
                node.position = *num;
                node.parent = Some(*p);
                tree.nodes[*p].children.push(id);
            }
            if !node.tag.is_empty() {
                stack.push((id, 0));
                if let Some(k) = node.attr("id").filter(|k| !k.is_empty() && k.len() < 4096) {
                    tree.ids.entry(k.to_owned()).or_insert(id);
                }
            }
            tree.nodes.push(node)
        }
        if tree.nodes.is_empty() || !stack.is_empty() {
            return Err("Empty or incomplete SVG");
        }
        css::apply(&mut tree, &rules, stop)?;
        Ok(tree)
    }
}
