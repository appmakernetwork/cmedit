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
pub(super) const PARTS: usize = 256;

use crate::formats::zip::member_path as resolve;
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
    local: bool,
    order: usize,
}
type Links = HashMap<String, Rel>;
fn links(text: &str, base: &str) -> Links {
    let mut result = relationships(text, base);
    result.retain(|_, r| r.local);
    result
}
fn relationships(text: &str, base: &str) -> Links {
    let mut result = Links::new();
    for event in xml::parse(text) {
        let xml::Event::Start(t) = event else {
            continue;
        };
        if t.name != "Relationship" {
            continue;
        }
        let (Some(id), Some(kind), Some(target)) = (t.attr("Id"), t.attr("Type"), t.attr("Target"))
        else {
            continue;
        };
        if id.len() > 512 || kind.len() > 512 || target.len() > 4096 {
            continue;
        }
        // Keep relation metadata in source order. Only a resolved
        // internal member may participate in a read or a link lookup.
        let external = t
            .attr("TargetMode")
            .is_some_and(|m| !m.eq_ignore_ascii_case("Internal"));
        let member = if external {
            None
        } else {
            resolve(base, &target)
        };
        let local = member.is_some();
        let path = member.unwrap_or_else(|| {
            if external {
                target.into_owned()
            } else {
                String::new()
            }
        });
        let order = result.len();
        result.entry(id.into_owned()).or_insert(Rel {
            kind: kind.rsplit('/').next().unwrap_or("").into(),
            path,
            local,
            order,
        });
        if result.len() >= 4096 {
            break;
        }
    }
    result
}
#[inline]
fn ends_with_ci(s: &str, suffix: &str) -> bool {
    let bytes = s.as_bytes();
    let tail = suffix.as_bytes();
    bytes.len() >= tail.len() && bytes[bytes.len() - tail.len()..].eq_ignore_ascii_case(tail)
}

fn word_main_type(t: &str) -> bool {
    matches!(
        t,
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
            | "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml"
            | "application/vnd.ms-word.document.macroEnabled.main+xml"
            | "application/vnd.ms-word.template.macroEnabledTemplate.main+xml"
    )
}

// Keep the content-type declarations lazy. Only explicit part overrides
// can identify a Word body. A default applies to an entire extension.
fn content_types(raw: &str) -> impl Iterator<Item = xml::Tag<'_>> {
    xml::parse(raw).filter_map(|event| match event {
        xml::Event::Start(t) if matches!(t.name, "Default" | "Override") => Some(t),
        _ => None,
    })
}

fn find_wanted_entry<'a>(
    entries: &'a [crate::formats::zip::Entry],
    wanted: &[(usize, String)],
) -> Option<&'a str> {
    let mut best: Option<(usize, bool, &str)> = None;
    for e in entries {
        let path = e.name.trim_start_matches('/');
        for (order, target) in wanted {
            if path.len() == target.len() && path.eq_ignore_ascii_case(target) {
                let candidate = (*order, target.as_str() != path, e.name.as_str());
                if best.is_none_or(|b| (candidate.0, candidate.1) < (b.0, b.1)) {
                    best = Some(candidate);
                    if candidate.0 == 0 && !candidate.1 {
                        return Some(candidate.2);
                    }
                }
                break;
            }
        }
    }
    best.map(|(_, _, name)| name)
}

/// Resolve the same body for reflow, classification, and printing. Only
/// inspect a bounded number of relationships before scanning the directory.
pub fn main_part<R: Read + Seek>(zip: &mut Archive<R>) -> Option<String> {
    main_part_with_rels(zip).0
}

fn main_part_with_rels<R: Read + Seek>(
    zip: &mut Archive<R>,
) -> (Option<String>, Option<(String, String)>) {
    let exact_rels = zip.scan_has("_rels/.rels");
    let mut scanned = false;
    let (mut ci_rels, mut ci_ct, mut ci_word_doc, mut fallback_doc) = (None, None, None, None);
    let scan = |entries: &[crate::formats::zip::Entry],
                ci_rels: &mut Option<usize>,
                ci_ct: &mut Option<usize>,
                ci_word_doc: &mut Option<usize>,
                fallback_doc: &mut Option<usize>| {
        for (i, e) in entries.iter().enumerate() {
            let n = e.name.as_str();
            match n.len() {
                11 if ci_rels.is_none() && n.eq_ignore_ascii_case("_rels/.rels") => {
                    *ci_rels = Some(i);
                }
                19 if ci_ct.is_none() && n.eq_ignore_ascii_case("[Content_Types].xml") => {
                    *ci_ct = Some(i);
                }
                17 if ci_word_doc.is_none() && n.eq_ignore_ascii_case("word/document.xml") => {
                    *ci_word_doc = Some(i);
                }
                _ => {}
            }
            if fallback_doc.is_none() && n.ends_with("/document.xml") && n.contains("word") {
                *fallback_doc = Some(i);
            }
        }
    };

    let rels_name = if exact_rels {
        Some("_rels/.rels".to_string())
    } else {
        scan(
            &zip.entries,
            &mut ci_rels,
            &mut ci_ct,
            &mut ci_word_doc,
            &mut fallback_doc,
        );
        scanned = true;
        ci_rels.map(|i| zip.entries[i].name.clone())
    };
    let mut cached_rels = None;
    if let Some(rels) = rels_name
        && let Ok(raw) = zip.text(&rels)
    {
        let mut wanted: Vec<(usize, String)> = Vec::new();
        for e in xml::parse(&raw)
            .filter(|e| matches!(e, xml::Event::Start(t) if t.name == "Relationship"))
            .take(64)
        {
            let xml::Event::Start(t) = e else { continue };
            if t.attr("TargetMode")
                .is_some_and(|m| !m.eq_ignore_ascii_case("Internal"))
                || !t
                    .attr("Type")
                    .is_some_and(|s| s.rsplit('/').next() == Some("officeDocument"))
            {
                continue;
            }
            if let Some(p) = t.attr("Target").and_then(|s| resolve("", &s))
                && !wanted.iter().any(|(_, prev)| prev.eq_ignore_ascii_case(&p))
            {
                let order = wanted.len();
                wanted.push((order, p));
            }
        }
        if raw.len() <= 512 * 1024 {
            cached_rels = Some((rels, raw));
        }
        if let Some(name) = find_wanted_entry(&zip.entries, &wanted) {
            let trimmed = name.trim_start_matches('/');
            if trimmed
                .get(..3)
                .is_some_and(|p| p.eq_ignore_ascii_case("xl/"))
                || trimmed
                    .get(..4)
                    .is_some_and(|p| p.eq_ignore_ascii_case("ppt/"))
            {
                return (None, cached_rels);
            }
            return (Some(name.to_owned()), cached_rels);
        }
    }
    let ct_name = if !scanned && zip.scan_has("[Content_Types].xml") {
        Some("[Content_Types].xml".to_string())
    } else {
        if !scanned {
            scan(
                &zip.entries,
                &mut ci_rels,
                &mut ci_ct,
                &mut ci_word_doc,
                &mut fallback_doc,
            );
            scanned = true;
        }
        ci_ct.map(|i| zip.entries[i].name.clone())
    };
    if let Some(ct) = ct_name
        && let Ok(raw) = zip.text(&ct)
    {
        let mut overrides = HashSet::new();
        for t in content_types(&raw) {
            if t.name == "Override"
                && t.attr("ContentType").is_some_and(|t| word_main_type(&t))
                && let Some(name) = t.attr("PartName").and_then(|s| resolve("", &s))
            {
                overrides.insert(name.to_ascii_lowercase());
                if overrides.len() >= 4096 {
                    break;
                }
            }
        }
        if !overrides.is_empty() {
            let mut mains = zip.entries.iter().filter(|e| {
                let trimmed = e.name.trim_start_matches('/');
                overrides.contains(&trimmed.to_ascii_lowercase())
            });
            if let Some(e) = mains.next()
                && mains.next().is_none()
            {
                return (Some(e.name.clone()), cached_rels);
            }
        }
    }
    if !scanned && zip.scan_has("word/document.xml") {
        return (Some("word/document.xml".into()), cached_rels);
    }
    if !scanned {
        scan(
            &zip.entries,
            &mut ci_rels,
            &mut ci_ct,
            &mut ci_word_doc,
            &mut fallback_doc,
        );
    }
    let found = ci_word_doc
        .or(fallback_doc)
        .map(|i| zip.entries[i].name.clone());
    (found, cached_rels)
}

/// Rank XML names before expanding any part. Pick the first directory
/// entries within each priority tier, then sort just the bounded selection.
/// Media remain lazy and only an internal relationship can request them.
pub(super) fn part_order<'a>(
    entries: &'a [crate::formats::zip::Entry],
    body: Option<&str>,
) -> Vec<&'a str> {
    let norm = |s: &str| s.trim_start_matches('/').to_ascii_lowercase();
    let main = body.map(norm).unwrap_or_default();
    let own = rel_name(&main);
    let mut rels = HashSet::new();
    for e in entries.iter().filter(|e| e.name.len() <= 4096) {
        if e.name
            .get(e.name.len().saturating_sub(5)..)
            .is_some_and(|s| s.eq_ignore_ascii_case(".rels"))
        {
            rels.insert(norm(&e.name));
        }
    }
    let mut selected = std::collections::BinaryHeap::new();
    for (i, entry) in entries.iter().enumerate() {
        if entry.directory
            || entry.name.len() > 4096
            || !(ends_with_ci(&entry.name, ".xml") || ends_with_ci(&entry.name, ".rels"))
        {
            continue;
        }
        let name = norm(&entry.name);
        let base = name.rsplit('/').next().unwrap_or("");
        if name.starts_with("customxml/")
            || ["/media/", "/embeddings/", "/fonts/", "/customxml/"]
                .iter()
                .any(|s| name.contains(s))
        {
            continue;
        }
        let auxiliary = [
            "styles",
            "numbering",
            "settings",
            "fonttable",
            "theme",
            "footnotes",
            "endnotes",
            "header",
            "footer",
            "comments",
            "websettings",
            "people",
            "glossary",
            "item",
            "customizations",
            "vbadata",
            "keymapcustomizations",
            "app.xml",
            "core.xml",
            "custom.xml",
        ]
        .iter()
        .any(|prefix| base.starts_with(prefix));
        let rank = if name == "[content_types].xml" {
            0
        } else if name == "_rels/.rels" {
            1
        } else if name == main {
            2
        } else if base == "document.xml" {
            3
        } else if !auxiliary
            && name.ends_with(".xml")
            && name.matches('/').count() <= 1
            && !name.starts_with("docprops/")
            && rels.contains(&rel_name(&name))
        {
            4
        } else if name == own {
            5
        } else if base == "document.xml.rels" {
            6
        } else if !auxiliary && name.ends_with(".xml.rels") {
            7
        } else if matches!(
            base,
            "styles.xml" | "settings.xml" | "numbering.xml" | "fonttable.xml"
        ) || base.starts_with("theme")
        {
            8
        } else if base.starts_with("footnotes") || base.starts_with("endnotes") {
            9
        } else if base.starts_with("header") || base.starts_with("footer") {
            10
        } else if name.starts_with("docprops/") {
            11
        } else {
            12
        };
        selected.push((rank, i));
        if selected.len() > PARTS {
            selected.pop();
        }
    }
    let mut chosen = selected.into_vec();
    chosen.sort_by_cached_key(|&(tier, i)| (tier, norm(&entries[i].name)));
    chosen
        .into_iter()
        .map(|(_, i)| entries[i].name.as_str())
        .collect()
}
// XML parts are shared like binary parts: `bytes()` hands out the same
// allocation on every call, so callers that keep the result (drawings,
// fonts) cannot multiply one decompressed member into many copies.
enum Part {
    Xml(Arc<str>),
    Binary(Arc<[u8]>),
}

#[derive(Default)]
pub struct Package {
    pub(super) unverified: bool,
    pub main: String,
    pub title: Option<Arc<str>>,
    pub author: Option<Arc<str>>,
    files: HashMap<String, Part>,
    rels: HashMap<String, Links>,
}
impl Package {
    pub fn read<R: Read + Seek>(input: R, stop: &dyn Fn() -> bool) -> Result<Self> {
        let mut zip = Archive::open_checked(input, stop)?.for_view();
        let (Some(main), mut cached_root_rels) = main_part_with_rels(&mut zip) else {
            // The archive opened, but has no document part. Report this
            // through an empty diagnostic model. No invalid member is read.
            return if stop() {
                Err("Cancelled")
            } else {
                Ok(Self::default())
            };
        };
        let mut package = Self {
            main: main.clone(),
            ..Self::default()
        };
        let mut seen = HashSet::new();
        let mut queue = VecDeque::from([main.clone()]);
        // OPC part names may include the root slash. Keep the original
        // spelling for ZIP reads and prefer a literal spelling when an
        // archive also contains the slash-prefixed form.
        let order = part_order(&zip.entries, Some(&main));
        let chosen: HashSet<usize> = order
            .into_iter()
            .filter_map(|name| zip.lookup(name))
            .collect();
        let mut index: HashMap<String, usize> = HashMap::new();
        for (i, entry) in zip.entries.iter().enumerate() {
            if entry.name.len() > 4096 {
                continue;
            }
            if (ends_with_ci(&entry.name, ".xml") || ends_with_ci(&entry.name, ".rels"))
                && !chosen.contains(&i)
            {
                continue;
            }
            let name = entry.name.trim_start_matches('/');
            let key = name.to_ascii_lowercase();
            if entry.name == name {
                index.insert(key, i);
            } else {
                index.entry(key).or_insert(i);
            }
        }
        drop(chosen);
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
            let Some(&entry_idx) = index.get(&want.trim_start_matches('/').to_ascii_lowercase())
            else {
                continue;
            };
            let entry = &zip.entries[entry_idx];
            if entry.size > remaining as u64 {
                continue;
            }
            let name = entry.name.clone();
            if !seen.insert(name.clone()) {
                continue;
            }
            let Ok(data) = zip.member(&name) else {
                continue;
            };
            let (part_len, part) = if name == main || ends_with_ci(&name, ".xml") {
                let Ok(decoded) = crate::formats::zip::member_text(data) else {
                    continue;
                };
                (decoded.len(), Part::Xml(decoded.into()))
            } else {
                (data.len(), Part::Binary(data.into()))
            };
            if part_len > remaining {
                continue;
            }
            parts += 1;
            remaining -= part_len;
            package.files.insert(name.clone(), part);
            if parts >= PARTS {
                break;
            }
            let Some(&rels_idx) =
                index.get(&rel_name(name.trim_start_matches('/')).to_ascii_lowercase())
            else {
                continue;
            };
            let rels_entry = &zip.entries[rels_idx];
            if rels_entry.size > remaining as u64 || rels_entry.size > 4 * 1024 * 1024 {
                continue;
            }
            let rels_name = rels_entry.name.clone();
            let Ok(raw) = zip.text(&rels_name) else {
                continue;
            };
            if raw.len() > remaining || raw.len() > 4 * 1024 * 1024 {
                continue;
            }
            parts += 1;
            remaining -= raw.len();
            let mut related = relationships(&raw, name.trim_start_matches('/'));
            let mut paths = vec![];
            for r in related.values_mut().filter(|r| r.local) {
                if let Some(&actual_idx) = index.get(&r.path.to_ascii_lowercase()) {
                    let actual = &zip.entries[actual_idx].name;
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
            package.rels.insert(name, related);
        }
        if stop() {
            return Err("Cancelled");
        }
        // Missing, over-limit or undecodable members remain absent. A
        // malformed body cannot become a renderable document.
        if !package.files.contains_key(&main) {
            return Ok(package);
        }
        // Optional properties come last. A large or malformed property
        // part must not displace the body, styles or page resources.
        if parts + 2 <= PARTS && !stop() {
            let mut property = |name: &str, cached: Option<(String, String)>| {
                let &entry_idx = index.get(&name.to_ascii_lowercase())?;
                let entry = &zip.entries[entry_idx];
                if entry.size > remaining.min(512 * 1024) as u64 {
                    return None;
                }
                let text = match cached {
                    Some((cached_name, text)) if cached_name == entry.name => text,
                    _ => {
                        let path = entry.name.clone();
                        zip.text(&path).ok()?
                    }
                };
                if text.len() > 512 * 1024 {
                    return None;
                }
                remaining = remaining.checked_sub(text.len())?;
                Some(text)
            };
            let path = property("_rels/.rels", cached_root_rels.take()).and_then(|rels| {
                links(&rels, "")
                    .into_iter()
                    .filter(|(_, r)| {
                        r.kind == "core-properties"
                            && index.contains_key(&r.path.to_ascii_lowercase())
                    })
                    .min_by(|(a, _), (b, _)| a.cmp(b))
                    .map(|(_, r)| r.path)
            });
            if let Some(data) = property(path.as_deref().unwrap_or("docProps/core.xml"), None)
                && let Some(core) = node::tree(&data)
            {
                let field = |name| {
                    let value = core
                        .children
                        .iter()
                        .find(|e| e.ns == node::Ns::DublinCore && e.name == name)?
                        .text
                        .trim();
                    (!value.is_empty() && value.len() <= 4096).then(|| Arc::from(value))
                };
                package.title = field("title");
                package.author = field("creator");
            }
        }
        package.unverified = zip.unverified();
        Ok(package)
    }
    pub fn link(&self, base: &str, id: &str) -> Option<&str> {
        let r = self.rels.get(base)?.get(id)?;
        (r.local && self.files.contains_key(&r.path)).then_some(r.path.as_str())
    }
    // SmartArt points to cached drawing data from a diagramData part.
    // The relationship ID is in the containing document's scope.
    pub(super) fn diagram(&self, base: &str, id: &str) -> std::result::Result<&str, &'static str> {
        let missing = "SmartArt has no usable cached drawing";
        let rels = self.rels.get(base).ok_or(missing)?;
        let drawing =
            |r: &&Rel| r.local && r.kind == "diagramDrawing" && self.files.contains_key(&r.path);
        if let Some(part) = rels.get(id).filter(|r| r.local && r.kind == "diagramData")
            && let Some(xml) = self.xml(&part.path).filter(|s| s.len() <= 4 << 20)
            && let Some(tree) = node::tree(xml)
            && let Some(ext) = tree.find("dataModelExt")
            && let Some(target) = rels.get(ext.attr("relId").as_ref()).filter(drawing)
        {
            return Ok(&target.path);
        }
        let mut candidates = rels.values().filter(drawing);
        let one = candidates.next().ok_or(missing)?;
        if candidates.any(|r| r.path != one.path) {
            return Err("SmartArt has ambiguous drawing relationships");
        }
        Ok(&one.path)
    }
    pub fn part(&self, kind: &str) -> Option<&str> {
        self.rels
            .get(&self.main)
            .and_then(|rels| {
                rels.iter()
                    .filter(|(_, r)| r.local && r.kind == kind && self.files.contains_key(&r.path))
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
        match self.files.get(name)? {
            Part::Binary(b) => Some(b.clone()),
            Part::Xml(s) => Some(Arc::<[u8]>::from(s.clone())),
        }
    }
    pub fn xml(&self, path: &str) -> Option<&str> {
        match self.files.get(path)? {
            Part::Xml(s) => Some(s),
            Part::Binary(b) => std::str::from_utf8(b).ok(),
        }
    }
    pub fn tree(&self, kind: &str) -> Option<node::Element<'_>> {
        node::tree(self.xml(self.part(kind)?)?)
    }
    fn parts(&self) -> impl Iterator<Item = &Rel> {
        let mut records = self
            .rels
            .get(&self.main)
            .into_iter()
            .flat_map(|x| x.values())
            .collect::<Vec<_>>();
        records.sort_unstable_by_key(|r| r.order);
        records.into_iter()
    }
    pub fn story_parts(&self) -> impl Iterator<Item = (&str, &str)> {
        self.parts()
            .filter(|r| r.local && self.files.contains_key(&r.path))
            .map(|r| (r.kind.as_str(), r.path.as_str()))
    }
}
pub fn deobfuscate(bytes: &mut [u8], guid: &str) -> Option<()> {
    let raw: String = guid
        .chars()
        .filter(|c| !matches!(c, '{' | '}' | '-'))
        .collect();
    if raw.len() != 32 || !raw.is_ascii() {
        return None;
    }
    let mut key = [0u8; 16];
    for (i, v) in key.iter_mut().rev().enumerate() {
        *v = u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).ok()?
    }
    for (i, byte) in bytes.iter_mut().take(32).enumerate() {
        *byte ^= key[i % 16]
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
    #[test]
    fn xml_part_bytes_share_one_allocation() {
        // A drawing may target an XML member; every blip used to copy it.
        let rels = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
        let doc_rels = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="pic.xml"/></Relationships>"#;
        let zip = crate::formats::zip::original_archive::package(&[
            ("_rels/.rels", rels),
            ("word/document.xml", "<w:document/>"),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/pic.xml", "AAAA"),
        ]);
        let pkg = Package::read(std::io::Cursor::new(zip), &|| false).unwrap();
        let (a, b) = (
            pkg.bytes("word/pic.xml").unwrap(),
            pkg.bytes("word/pic.xml").unwrap(),
        );
        assert_eq!(&*a, b"AAAA");
        assert!(Arc::ptr_eq(&a, &b));
        assert!(pkg.contains_payload(&a));
    }
    #[test]
    fn ends_with_ci_handles_multibyte_utf8_boundaries() {
        assert!(!ends_with_ci("ab∞", ".xml"));
        assert!(!ends_with_ci("abcdef∞", ".rels"));
        assert!(ends_with_ci("word/∞.XML", ".xml"));
        assert!(ends_with_ci("word/∞.ReLs", ".rels"));
        assert!(!ends_with_ci("∞", ".xml"));
    }
}

#[cfg(test)]
#[path = "../../../tests/original/word_opc.rs"]
pub(crate) mod original_word_opc;
