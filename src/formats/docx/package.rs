//! Open Packaging Conventions. A relationship target is always an
//! archive-member lookup. No relationship turns into a filesystem path.
use super::{Result, node};
use crate::formats::{xml, zip::Archive};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{Read, Seek},
    sync::Arc,
};
const XML_LIMIT: usize = 64 * 1024 * 1024;
const PARTS: usize = 256;

fn unescape(name: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(name.len());
    let mut src = name.bytes();
    while let Some(c) = src.next() {
        if c == b'%' {
            let a = (src.next()? as char).to_digit(16)?;
            let b = (src.next()? as char).to_digit(16)?;
            let v = (16 * a + b) as u8;
            if matches!(v, b'/' | b'\\' | 0..=31) {
                return None;
            }
            bytes.push(v)
        } else {
            bytes.push(c)
        }
    }
    String::from_utf8(bytes).ok()
}
fn resolve(base: &str, target: &str) -> Option<String> {
    let raw = target.split('#').next()?;
    if raw.is_empty() || raw.len() > 4096 || raw.starts_with("//") {
        return None;
    }
    let s = unescape(raw)?;
    if s.contains([':', '\\', '?', '\0']) {
        return None;
    }
    let mut path = vec![];
    if !s.starts_with('/')
        && let Some((parent, _)) = base.rsplit_once('/')
    {
        path.extend(parent.split('/'))
    }
    for part in s.split('/') {
        match part {
            "" | "." => (),
            ".." => {
                path.pop()?;
            }
            _ => path.push(part),
        }
    }
    (!path.is_empty()).then(|| path.join("/"))
}
fn rel_name(base: &str) -> String {
    if base.is_empty() {
        return "_rels/.rels".into();
    }
    match base.rsplit_once('/') {
        None => format!("_rels/{base}.rels"),
        Some((parent, last)) => format!("{parent}/_rels/{last}.rels"),
    }
}
struct Rel {
    kind: String,
    path: String,
}
type Links = HashMap<String, Rel>;
fn links(text: &str, base: &str) -> Links {
    let mut result = Links::new();
    for event in xml::parse(text) {
        let xml::Event::Start(t) = event else {
            continue;
        };
        if t.name != "Relationship"
            || t.attr("TargetMode")
                .is_some_and(|s| !s.eq_ignore_ascii_case("Internal"))
        {
            continue;
        }
        let (Some(id), Some(kind), Some(target)) = (t.attr("Id"), t.attr("Type"), t.attr("Target"))
        else {
            continue;
        };
        if id.len() > 512 || kind.len() > 512 || target.len() > 4096 {
            continue;
        }
        let Some(path) = resolve(base, &target) else {
            continue;
        };
        result.entry(id.into_owned()).or_insert(Rel {
            kind: kind.rsplit('/').next().unwrap_or("").into(),
            path,
        });
        if result.len() >= 4096 {
            break;
        }
    }
    result
}
fn ci<R: Read + Seek>(zip: &Archive<R>, name: &str) -> Option<String> {
    if zip.has(name) {
        return Some(name.into());
    }
    zip.entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| e.name.clone())
}
pub fn main_part<R: Read + Seek>(zip: &mut Archive<R>) -> Option<String> {
    if let Some(rels) = ci(zip, "_rels/.rels")
        && let Ok(raw) = zip.text(&rels)
    {
        let links = links(&raw, "");
        let mut sorted: Vec<_> = links
            .iter()
            .filter(|(_, r)| r.kind == "officeDocument")
            .collect();
        sorted.sort_by_key(|(id, _)| *id);
        if let Some((_, r)) = sorted.first() {
            if r.path.eq_ignore_ascii_case("xl/workbook.xml")
                || r.path.eq_ignore_ascii_case("ppt/presentation.xml")
            {
                return None;
            }
            let name = ci(zip, &r.path)?;
            if name.eq_ignore_ascii_case("word/document.xml") {
                return Some(name);
            }
            let ct = ci(zip, "[Content_Types].xml")
                .and_then(|entry| zip.text(&entry).ok())
                .unwrap_or_default();
            if xml::parse(&ct).any(|e|matches!(e,xml::Event::Start(t) if
                t.name=="Override"&&t.attr("PartName").is_some_and(|s|s.trim_start_matches('/').eq_ignore_ascii_case(&name))&&
                t.attr("ContentType").is_some_and(|s|s.contains("wordprocessingml")||s.contains("ms-word")))){
                return Some(name)
            }
        }
    }
    ci(zip, "word/document.xml")
}

#[derive(Default)]
pub struct Package {
    pub main: String,
    files: HashMap<String, Arc<[u8]>>,
    rels: HashMap<String, Links>,
}
impl Package {
    pub fn read<R: Read + Seek>(input: R, stop: &dyn Fn() -> bool) -> Result<Self> {
        let mut zip = Archive::open(input)?;
        let main = main_part(&mut zip).ok_or("Missing DOCX document part")?;
        let mut package = Self {
            main: main.clone(),
            ..Self::default()
        };
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([main.clone()]);
        let index: HashMap<_, _> = zip
            .entries
            .iter()
            .filter(|e| e.name.len() <= 4096)
            .map(|e| (e.name.to_ascii_lowercase(), (e.name.clone(), e.size)))
            .collect();
        let mut remaining = XML_LIMIT;
        let mut parts = 0;
        for name in [
            "styles.xml",
            "numbering.xml",
            "settings.xml",
            "fontTable.xml",
            "theme/theme1.xml",
            "footnotes.xml",
            "endnotes.xml",
        ] {
            if let Some(path) = resolve(&main, name)
                && zip.has(&path)
            {
                queue.push_back(path)
            }
        }
        while let Some(want) = queue.pop_front() {
            if stop() {
                return Err("Cancelled");
            }
            if parts >= PARTS {
                break;
            }
            let Some((name, size)) = index.get(&want.to_ascii_lowercase()) else {
                continue;
            };
            if !seen.insert(name.clone()) || *size > remaining as u64 {
                continue;
            }
            let Ok(data) = zip.member(name) else { continue };
            parts += 1;
            remaining -= data.len();
            package.files.insert(name.clone(), data.into());
            if parts >= PARTS {
                break;
            }
            let Some((rels, size)) = index.get(&rel_name(name).to_ascii_lowercase()) else {
                continue;
            };
            if *size > remaining as u64 || *size > 4 * 1024 * 1024 {
                continue;
            }
            let Ok(raw) = zip.text(rels) else { continue };
            parts += 1;
            remaining -= raw.len();
            let mut related = links(&raw, name);
            let mut paths = vec![];
            for r in related.values_mut() {
                if let Some((actual, _)) = index.get(&r.path.to_ascii_lowercase()) {
                    r.path.clone_from(actual);
                    if matches!(
                        r.kind.as_str(),
                        "styles"
                            | "numbering"
                            | "settings"
                            | "header"
                            | "footer"
                            | "footnotes"
                            | "endnotes"
                            | "theme"
                            | "fontTable"
                            | "font"
                            | "image"
                            | "chart"
                            | "diagramData"
                            | "diagramDrawing"
                    ) {
                        paths.push(actual.clone())
                    }
                }
            }
            paths.sort();
            paths.dedup();
            queue.extend(paths.into_iter().take(PARTS.saturating_sub(queue.len())));
            package.rels.insert(name.clone(), related);
        }
        if !package.files.contains_key(&main) {
            return Err("DOCX body could not be decoded");
        }
        Ok(package)
    }
    pub fn link(&self, base: &str, id: &str) -> Option<&str> {
        let path = &self.rels.get(base)?.get(id)?.path;
        self.files.contains_key(path).then_some(path)
    }
    pub fn part(&self, kind: &str) -> Option<&str> {
        self.rels
            .get(&self.main)
            .and_then(|rels| {
                rels.iter()
                    .filter(|(_, r)| r.kind == kind && self.files.contains_key(&r.path))
                    .min_by_key(|(id, _)| *id)
                    .map(|(_, r)| r.path.as_str())
            })
            .or_else(|| {
                let key = if kind == "theme" {
                    "theme/theme1.xml".to_owned()
                } else {
                    format!("{kind}.xml")
                };
                let path = resolve(&self.main, &key)?;
                self.files.get_key_value(&path).map(|(k, _)| k.as_str())
            })
    }
    pub fn bytes(&self, name: &str) -> Option<Arc<[u8]>> {
        self.files.get(name).cloned()
    }
    pub fn xml(&self, path: &str) -> Option<&str> {
        std::str::from_utf8(self.files.get(path)?).ok()
    }
    pub fn tree(&self, kind: &str) -> Option<node::Element<'_>> {
        node::tree(self.xml(self.part(kind)?)?)
    }
    pub fn parts(&self) -> impl Iterator<Item = (&str, &str)> {
        self.rels
            .get(&self.main)
            .into_iter()
            .flat_map(|x| x.values())
            .map(|r| (r.kind.as_str(), r.path.as_str()))
    }
}
pub fn deobfuscate(bytes: &mut [u8], guid: &str) -> Option<()> {
    let raw: String = guid
        .chars()
        .filter(|c| !matches!(c, '{' | '}' | '-'))
        .collect();
    if raw.len() != 32 || !raw.is_ascii() || bytes.len() < 32 {
        return None;
    }
    let mut key = [0u8; 16];
    for (i, v) in key.iter_mut().rev().enumerate() {
        *v = u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).ok()?
    }
    for i in 0..32 {
        bytes[i] ^= key[i % 16]
    }
    Some(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn members_never_escape_and_external_relationships_are_not_loaded() {
        for s in [
            "https://example.test/x",
            "//server/file",
            "C:\\file",
            "../../x",
            "%2E%2e/%2e%2E/x",
            "foo%2Fbar",
            "x%5c..",
            "/../a",
        ] {
            assert!(resolve("word/document.xml", s).is_none(), "{s}")
        }
        assert_eq!(
            resolve("word/document.xml", "../media/My%20Photo.png").as_deref(),
            Some("media/My Photo.png")
        );
        assert!(
            links(
                r#"<Relationship Id="x" TargetMode="External" Type="image" Target="word/p.png"/>"#,
                ""
            )
            .is_empty()
        );
    }
    #[test]
    fn font_key_uses_reverse_guid_bytes() {
        let mut data = [0; 35];
        let key = "{00112233-4455-6677-8899-AABBCCDDEEFF}";
        deobfuscate(&mut data, key).unwrap();
        assert_eq!(
            [data[0], data[1], data[15], data[16], data[32]],
            [255, 238, 0, 255, 0]
        );
        deobfuscate(&mut data, key).unwrap();
        assert_eq!(data, [0; 35])
    }
}
