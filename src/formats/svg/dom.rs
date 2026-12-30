//! An index arena keeps references and CSS ancestry independent of the
//! expansion order of use/symbol and paint servers.
mod attrs;
use super::css;
use crate::formats::{
    inflate,
    xml::{self, Event},
};
use attrs::{Fields, Short};
use std::{borrow::Cow, collections::HashMap, rc::Rc};

pub const LIMIT: usize = 16 * 1024 * 1024;

pub fn decompress(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    decompress_checked(bytes, &|| false)
}
fn decompress_checked(bytes: &[u8], stop: &dyn Fn() -> bool) -> Result<Vec<u8>, &'static str> {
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
    let out = inflate::raw_checked(data, LIMIT, stop)?;
    // Some producers omit both checksums (including CMeDit's fixtures).
    if footer != [0; 8]
        && (inflate::crc32_checked(&out, stop)?.to_le_bytes() != footer[..4]
            || (out.len() as u32).to_le_bytes() != footer[4..])
    {
        return Err("SVG gzip checksum mismatch");
    }
    Ok(out)
}
fn little_endian(data: &[u8]) -> Option<bool> {
    match data {
        [255, 254, ..] | [b'<', 0, ..] => Some(true),
        [254, 255, ..] | [0, b'<', ..] => Some(false),
        _ => None,
    }
}
pub(crate) fn encoded(data: &[u8]) -> bool {
    data.starts_with(&[31, 139]) || little_endian(data).is_some()
}
pub fn decode(data: &[u8]) -> Result<Cow<'_, str>, &'static str> {
    decode_checked(data, &|| false)
}
pub(crate) fn decode_checked<'a>(
    data: &'a [u8],
    stop: &dyn Fn() -> bool,
) -> Result<Cow<'a, str>, &'static str> {
    if data.len() > LIMIT {
        return Err("SVG exceeds 16 MiB");
    }
    if stop() {
        return Err("Cancelled");
    }
    let data = if data.starts_with(&[31, 139]) {
        let bytes = decompress_checked(data, stop)?;
        if bytes.starts_with(&[31, 139]) {
            return Err("Nested gzip");
        }
        Cow::Owned(bytes)
    } else {
        Cow::Borrowed(data)
    };
    if let Some(le) = little_endian(&data) {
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
        let mut text = String::with_capacity(data.len() / 2);
        for (i, c) in char::decode_utf16(seq).enumerate() {
            if i % 16384 == 0 && stop() {
                return Err("Cancelled");
            }
            text.push(c.map_err(|_| "Invalid UTF-16 SVG")?);
        }
        return Ok(Cow::Owned(text));
    }
    // Reuse the inflated bytes as the source. A second full-sized copy
    // can otherwise be the peak allocation when opening a large SVGZ.
    match data {
        Cow::Owned(v) => String::from_utf8(v)
            .map(Cow::Owned)
            .map_err(|_| "Invalid UTF-8 SVG"),
        Cow::Borrowed(v) => std::str::from_utf8(v)
            .map(Cow::Borrowed)
            .map_err(|_| "Invalid UTF-8 SVG"),
    }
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
// This arena lives only while compiling the display list. Ordinary
// tag names and attributes point into the decoded source. Escapes,
// internal entities and the CSS cascade can still own replacements.
#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub(super) enum Attribute<'a> {
    // A name is at most 256 bytes and document size is capped at
    // 16 MiB. Keep the end of the key and start of the value relative
    // to a single borrowed token, including any spaces, = and quotes.
    Raw(&'a str, u16, u32),
    // One allocation holds both parts of a generated attribute.
    Resolved(Box<str>, u32),
}
impl Attribute<'_> {
    pub(super) fn resolved(k: &str, v: &str) -> Self {
        let mut pair = String::with_capacity(k.len() + v.len());
        pair.push_str(k);
        pair.push_str(v);
        Self::Resolved(pair.into_boxed_str(), k.len() as u32)
    }
    #[inline]
    fn named(&self, name: &str) -> bool {
        let (raw, n) = match self {
            Self::Raw(span, k, _) => (span.as_bytes(), *k as usize),
            Self::Resolved(data, k) => (data.as_bytes(), *k as usize),
        };
        name.len() == n && name.as_bytes() == &raw[..n]
    }
    #[inline]
    pub(super) fn pair(&self) -> (&str, &str) {
        match self {
            Self::Raw(token, k, v) => (&token[..*k as usize], &token[*v as usize..]),
            Self::Resolved(data, split) => data.split_at(*split as usize),
        }
    }
}

// Most presentation attributes are absent. A first-byte mask can
// reject them cheaply. Always check the full name on a possible hit.
fn bit(k: &str) -> u32 {
    1 << (k.as_bytes().first().copied().unwrap_or(0) & 31)
}

// A repeated CSS rule generally adds presentation fields without
// replacing any raw attributes. Share one immutable list of additions.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(super) struct Additions {
    attrs: Box<[Attribute<'static>]>,
    initials: u32,
    pub cost: usize,
}
impl Additions {
    pub fn new(attrs: Vec<Attribute<'static>>, cost: usize) -> Self {
        let initials = attrs.iter().fold(0, |mask, attr| mask | bit(attr.pair().0));
        Self {
            attrs: attrs.into_boxed_slice(),
            initials,
            cost,
        }
    }
}

#[derive(Default, Debug)]
pub(super) struct Element<'a> {
    pub tag: &'a str,
    attrs: Fields<'a>,
    additions: Option<Rc<Additions>>,
    initials: u32,
    pub children: Vec<usize>,
    parent: Option<std::num::NonZeroU32>,
    pub position: u32,
}
impl<'a> Element<'a> {
    pub(super) fn parent(&self) -> Option<usize> {
        self.parent.map(|i| i.get() as usize - 1)
    }
    pub(super) fn text(&self) -> &str {
        if let Fields::Text(v) = &self.attrs {
            v
        } else {
            ""
        }
    }
    pub(super) fn attr_count(&self) -> usize {
        self.attrs.len()
    }
    #[inline]
    pub(super) fn properties<'s>(&'s self, mut add: impl FnMut(&'s str, &'s str)) {
        self.attrs.each(&mut add);
        if let Some(css) = &self.additions {
            for attr in &css.attrs {
                let (k, v) = attr.pair();
                add(k, v);
            }
        }
    }
    #[inline]
    pub fn attr(&self, k: &str) -> Option<&str> {
        if self.initials & bit(k) == 0 {
            return None;
        }
        if let Some(css) = &self.additions
            && css.initials & bit(k) != 0
            && let Some(attr) = css.attrs.iter().find(|a| a.named(k))
        {
            return Some(attr.pair().1);
        }
        self.attrs.get(k)
    }
    pub(super) fn merge(&mut self, css: Rc<Additions>) {
        let changes = &css.attrs;
        if self.attrs.len() + changes.len() <= 128
            && (css.initials & self.initials == 0
                || changes.iter().all(|a| self.attrs.get(a.pair().0).is_none()))
        {
            self.initials |= css.initials;
            self.additions = Some(css);
            return;
        }
        // Preserve duplicate attributes and the 128-field limit on
        // replacement, including the order of the original declarations.
        let mut attrs = std::mem::take(&mut self.attrs).expand();
        attrs.reserve_exact(changes.len().min(128 - attrs.len()));
        for attr in changes {
            let k = attr.pair().0;
            if let Some(current) = attrs.iter_mut().find(|a| a.named(k)) {
                *current = attr.clone();
            } else if attrs.len() < 128 {
                self.initials |= bit(k);
                attrs.push(attr.clone());
            }
        }
        self.attrs = Fields::Full(attrs.into_boxed_slice());
    }
    #[inline]
    pub fn get(&self, k: &str) -> &str {
        self.attr(k).unwrap_or("")
    }
    pub fn href(&self) -> &str {
        self.attr("href").unwrap_or_else(|| self.get("xlink:href"))
    }
}
// Older Illustrator files put style strings in a DOCTYPE internal
// subset. Only accept literal values. Never expand a second level,
// process markup from an entity or read an external DTD.
pub(super) struct Literals<'a> {
    map: HashMap<&'a str, &'a str>,
    room: usize,
}
impl<'a> Literals<'a> {
    pub(super) fn new(source: &'a str) -> Self {
        let mut map = HashMap::new();
        let head = &source[..source.floor_char_boundary((512 * 1024).min(source.len()))];
        if let Some((_, doctype)) = head.split_once("<!DOCTYPE")
            && let Some((body, _)) = doctype.split_once("]>")
        {
            for part in body.split("<!ENTITY").skip(1).take(256) {
                let Some((key, rest)) = part.trim_start().split_once(char::is_whitespace) else {
                    continue;
                };
                let value = rest.trim_start();
                let Some(q @ ('\'' | '"')) = value.chars().next() else {
                    continue;
                };
                if let Some((text, _)) = value[1..].split_once(q)
                    && key.len() <= 64
                    && !key.starts_with('%')
                    && !text.contains(['<', '&'])
                    && text.len() <= 65536
                {
                    map.insert(key, text);
                }
            }
        }
        Self {
            map,
            room: 4 * 1024 * 1024,
        }
    }
    pub(super) fn expand(&mut self, v: Cow<'a, str>) -> String {
        if self.room == 0 || self.map.is_empty() || !v.contains('&') {
            return v.into_owned();
        }
        let mut left = self.room.min(65536);
        let mut parts = v.split('&');
        let mut out = String::from(parts.next().unwrap());
        for part in parts {
            if let Some((name, tail)) = part.split_once(';')
                && let Some(&text) = self.map.get(name)
                && text.len() <= left
            {
                left -= text.len();
                self.room -= text.len();
                out.push_str(text);
                out.push_str(tail);
            } else {
                out.push('&');
                out.push_str(part)
            }
        }
        out
    }
}
pub(super) struct Tree<'a> {
    pub nodes: Vec<Element<'a>>,
    pub ids: HashMap<Cow<'a, str>, usize>,
}
impl<'a> Tree<'a> {
    pub fn get(&self, i: usize) -> &Element<'a> {
        &self.nodes[i]
    }
    pub fn by_id(&self, name: &str) -> Option<usize> {
        self.ids.get(name.trim().strip_prefix('#')?).copied()
    }
    pub fn read(source: &'a str, stop: &dyn Fn() -> bool) -> Result<Self, &'static str> {
        let mut tree = Self {
            nodes: vec![],
            ids: HashMap::new(),
        };
        // A frame with no element still checks the exact closing
        // name, but cannot contribute descendants to the scene.
        let mut stack = Vec::<(Option<usize>, u32, &str)>::new();
        let mut ignored = 0;
        let mut rules = String::new();
        let mut prefix = "";
        let mut left = 1_000_000usize;
        let mut literals = Literals::new(source);
        for event in xml::qualified(source) {
            let mut qualified = "";
            if tree.nodes.len() + ignored >= 300_000 {
                return Err("Too many SVG elements");
            }
            if stop() {
                return Err("Cancelled");
            }
            let mut node = match event {
                Event::Start(tag) => {
                    qualified = tag.qualified;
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
                    // Inkscape's editor viewport is metadata. Do not
                    // report it as foreignObject, or allow metadata,
                    // script or embedded HTML to install styles or IDs.
                    if matches!(stack.last(), Some((None, _, _)))
                        || (!foreign && tag.name == "metadata")
                        || (foreign && qualified == "sodipodi:namedview")
                    {
                        if let Some((Some(_), n, _)) = stack.last_mut() {
                            *n += 1;
                        }
                        ignored += 1;
                        stack.push((None, 0, qualified));
                        continue;
                    }
                    let mut tiny = Short::new(tag.attribute_source());
                    let mut attrs = vec![];
                    let mut initials = 0;
                    let mut identifier = None;
                    for (k, raw, token) in tag.attribute_spans() {
                        if k == "xmlns"
                            || k.len() > 256
                            || k.contains(':') && !matches!(k, "xlink:href" | "xml:space")
                        {
                            continue;
                        }
                        left = left.checked_sub(1).ok_or("Too many SVG attributes")?;
                        if attrs.len() >= 128 {
                            return Err("Too many attributes on SVG element");
                        }
                        let v = xml::entities(raw);
                        let value = if !literals.map.is_empty() && v.contains('&') {
                            Cow::Owned(literals.expand(v))
                        } else {
                            v
                        };
                        initials |= bit(k);
                        if k == "id" {
                            identifier =
                                (!value.is_empty() && value.len() < 4096).then(|| value.clone());
                        }
                        if let Cow::Borrowed(v) = value
                            && let Some(fields) = &mut tiny
                            && fields.push(token, k.len(), token.len() - v.len())
                        {
                            continue;
                        }
                        if let Some(fields) = tiny.take() {
                            attrs = fields.expand();
                        }
                        attrs.push(match value {
                            Cow::Borrowed(v) => Attribute::Raw(
                                token,
                                k.len() as u16,
                                (token.len() - v.len()) as u32,
                            ),
                            Cow::Owned(v) => Attribute::resolved(k, &v),
                        })
                    }
                    if let Some(key) = identifier {
                        tree.ids.entry(key).or_insert(tree.nodes.len());
                    }
                    Element {
                        tag: if foreign { "foreignObject" } else { tag.name },
                        attrs: match tiny {
                            Some(s) => Fields::Short(s),
                            None => Fields::Full(attrs.into_boxed_slice()),
                        },
                        initials,
                        ..Default::default()
                    }
                }
                Event::Text(text) => {
                    let Some(&(Some(i), _, _)) = stack.last() else {
                        continue;
                    };
                    match tree.get(i).tag {
                        "style" => {
                            rules.push_str(&literals.expand(text));
                            rules.push('\n');
                            continue;
                        }
                        "tspan" | "text" | "textPath" | "a" => Element {
                            attrs: Fields::Text(literals.expand(text).into_boxed_str()),
                            ..Default::default()
                        },
                        _ => continue,
                    }
                }
                Event::End(name) => {
                    let (_, _, opening) = stack.pop().ok_or("Unexpected SVG close tag")?;
                    if opening != name {
                        return Err("Mismatched SVG close tag");
                    }
                    if stack.is_empty() {
                        break;
                    }
                    continue;
                }
            };
            let id = tree.nodes.len();
            if let Some((Some(p), num, _)) = stack.last_mut() {
                if !node.tag.is_empty() {
                    *num += 1
                }
                node.position = *num;
                node.parent = std::num::NonZeroU32::new(*p as u32 + 1);
                tree.nodes[*p].children.push(id);
            }
            if !node.tag.is_empty() {
                let parent = (!matches!(node.tag, "script" | "foreignObject")).then_some(id);
                stack.push((parent, 0, qualified));
            }
            if id >= 8192 && tree.nodes.capacity() == id {
                // Avoid nearly doubling the whole arena close to the
                // element limit. Growth remains geometric.
                tree.nodes.reserve_exact((id / 4).min(300_000 - id));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::svg;
    #[test]
    fn svgz_reuses_its_member_and_preserves_utf16_validation_and_cancellation() {
        fn gzip(src: &[u8]) -> Vec<u8> {
            let mut packet = vec![31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 1];
            let n = u16::try_from(src.len()).unwrap();
            packet.extend(n.to_le_bytes());
            packet.extend((!n).to_le_bytes());
            packet.extend(src);
            packet.extend(inflate::crc32(src).to_le_bytes());
            packet.extend(u32::from(n).to_le_bytes());
            packet
        }
        let text = "<svg>✓🦀</svg>";
        let packet = gzip(text.as_bytes());
        assert!(matches!(decode(text.as_bytes()), Ok(Cow::Borrowed(s)) if s==text));
        assert!(matches!(decode(&packet), Ok(Cow::Owned(s)) if s==text));
        let le: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<_> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for data in [&le, &be] {
            assert!(encoded(data));
            assert_eq!(decode(&gzip(data)).unwrap(), text);
            assert_eq!(
                decode(&data[0..data.len() - 1]),
                Err("Truncated UTF-16 SVG")
            );
        }
        assert_eq!(decode(&gzip(&packet)), Err("Nested gzip"));
        assert_eq!(decode(&gzip(&[0xff])), Err("Invalid UTF-8 SVG"));
        let mut corrupt = packet.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        assert_eq!(decode(&corrupt), Err("SVG gzip checksum mismatch"));
        let once = std::cell::Cell::new(false);
        assert!(
            decode_checked(&packet, &|| once.replace(true))
                .unwrap_err()
                .contains("ancel")
        );
    }

    #[test]
    fn compact_attributes_keep_unicode_quoted_spaces_and_inline_cascades() {
        let source = format!(
            r#"<svg><g><rect id = 'été' width = "{}8" title = 'a > b' disabled fill = "yellow" style="fill:red;fill:blue" /></g></svg>"#,
            " ".repeat(70000)
        );
        let tree = Tree::read(&source, &|| false).unwrap();
        let item = tree.get(tree.by_id("#été").unwrap());
        assert_eq!(item.parent(), Some(1));
        assert_eq!(item.get("title"), "a > b");
        assert_eq!(item.get("width").len(), 70001);
        assert_eq!(item.attr("disabled"), Some(""));
        assert_eq!(item.get("fill"), "blue");
    }
    #[test]
    fn plain_attributes_borrow_the_input_and_css_owns_only_its_changes() {
        let tree = Tree::read(
            r#"<svg><style>rect {fill:purple;opacity:0.4}</style>
            <rect id="été" width="8" title="a &amp; b" fill="red" y="1" y="2"/></svg>"#,
            &|| false,
        )
        .unwrap();
        let r = tree.get(tree.by_id("#été").unwrap());
        let Fields::Full(attrs) = &r.attrs else {
            panic!("expected expanded attributes")
        };
        assert!(matches!(
            attrs.iter().find(|a| a.named("width")),
            Some(Attribute::Raw(..))
        ));
        assert!(matches!(
            attrs.iter().find(|a| a.named("title")),
            Some(Attribute::Resolved(..))
        ));
        assert_eq!(r.get("title"), "a & b");
        assert_eq!(
            (r.get("fill"), r.get("opacity"), r.get("y")),
            ("purple", "0.4", "2")
        );
        assert_eq!(r.attr("v"), None);
    }

    #[test]
    fn short_and_expanded_fields_preserve_names_and_values_at_the_boundary() {
        for padding in [0, 60, 180, 210, 256, 300] {
            for seventh in ["", " title='x y'"] {
                let src = format!(
                    "<svg><rect id='example' clé = '🟩' bare width=\"9\" x='5' y='{}8'{seventh}/></svg>",
                    " ".repeat(padding)
                );
                let tree = Tree::read(&src, &|| false).unwrap();
                let e = tree.get(tree.by_id("#example").unwrap());
                assert_eq!(e.get("clé"), "🟩");
                assert_eq!(e.attr("bare"), Some(""));
                assert_eq!(e.get("y").len(), padding + 1);
                assert_eq!(e.attr("title"), (!seventh.is_empty()).then_some("x y"));
                if padding == 0 {
                    assert_eq!(matches!(e.attrs, Fields::Short(_)), seventh.is_empty());
                }
                if padding >= 256 {
                    assert!(matches!(e.attrs, Fields::Full(_)));
                }
            }
        }
    }

    #[test]
    fn repeated_styles_share_only_equivalent_computed_fields() {
        for sheet in ["", "<style>rect{opacity:0.8}</style>"] {
            let src = format!(
                "<svg>{sheet}<rect style='fill:#33a' x='1'/><rect style='fill:#33a' x='2'/><rect style='fill:#aa3' x='3'/></svg>"
            );
            let tree = Tree::read(&src, &|| false).unwrap();
            let nodes: Vec<_> = tree.nodes.iter().filter(|e| e.tag == "rect").collect();
            let fields = |i: usize| nodes[i].additions.as_ref().unwrap();
            assert!(Rc::ptr_eq(fields(0), fields(1)));
            assert!(!Rc::ptr_eq(fields(1), fields(2)));
            assert_eq!(nodes[0].get("fill"), "#33a");
            assert_eq!(nodes[1].get("x"), "2");
            assert_eq!(nodes[2].get("fill"), "#aa3");
            assert_eq!(
                nodes[0].get("opacity"),
                if sheet.is_empty() { "" } else { "0.8" }
            );
        }
    }
    #[test]
    fn inert_editor_metadata_keeps_positions_but_cannot_supply_styles_or_ids() {
        let source = r##"<svg xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd">
        <sodipodi:namedview><style>rect {fill:red}</style><image id="hidden" href="x.png"/></sodipodi:namedview>
        <metadata><rect id="unused"/><style>rect {fill:green}</style></metadata>
        <rect id="target" width="5" height="5" fill="blue"/><use href="#hidden"/></svg>"##;
        let tree = Tree::read(source, &|| false).unwrap();
        assert!(tree.by_id("#hidden").is_none() && tree.by_id("#unused").is_none());
        let r = tree.get(tree.by_id("#target").unwrap());
        assert_eq!(r.position, 3);
        assert_eq!(r.get("fill"), "blue");
        let scene = svg::parse_with(source, &|_| panic!("metadata requested an image"), &|| {
            false
        })
        .unwrap();
        assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
        assert!(Tree::read("<svg><metadata><a></b></metadata></svg>", &|| false).is_err());
    }
    #[test]
    fn real_foreign_content_and_scripts_still_warn_without_styling_siblings() {
        let s = "<svg><foreignObject><style>rect{fill:yellow}</style></foreignObject><script><rect id='bad'/></script><rect id='a' width='2' height='2' fill='red'/></svg>";
        let t = Tree::read(s, &|| false).unwrap();
        assert!(t.by_id("#bad").is_none());
        assert_eq!(t.get(t.by_id("#a").unwrap()).get("fill"), "red");
        let scene = svg::parse(s.as_bytes()).unwrap();
        for word in ["script", "foreignObject"] {
            assert!(scene.warnings.iter().any(|w| w.contains(word)));
        }
    }
}
