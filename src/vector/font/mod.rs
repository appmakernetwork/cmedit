//! Bounds-checked font data for documents. Table directories and basic
//! metrics are parsed up front. Glyph paths are decoded only on demand.
mod book;
mod cff;
mod cmap;
pub(crate) mod family;
mod program;
mod subset;
pub mod text;
mod type1;
#[cfg(test)]
pub(crate) const MAX_FACES: usize = book::WORD_FACES;
pub use book::{Book, Resolver, bundled};
pub(crate) use book::{BundledFace, Letters, TextResolver, bundled_face};
mod glyf;
mod gpos;
pub mod hint;
pub mod names;
pub(crate) mod symbols;
use crate::vector::Path;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::{Arc, OnceLock},
};

pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub(crate) const MAX_LABEL_CHARS: usize = 4096;
fn u16_at(s: &[u8], offset: usize) -> Option<usize> {
    let p = s.get(offset..)?.first_chunk::<2>()?;
    Some(u16::from_be_bytes(*p) as usize)
}
fn u32_at(s: &[u8], offset: usize) -> Option<usize> {
    let p = s.get(offset..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*p) as usize)
}
fn signed(s: &[u8], offset: usize) -> Option<f32> {
    u16_at(s, offset).map(|n| n as i16 as f32)
}
pub fn face_count(bytes: &[u8]) -> usize {
    if bytes.starts_with(b"ttcf") {
        u32_at(bytes, 8).unwrap_or(0).min(256)
    } else {
        1
    }
}
type Tables = BTreeMap<[u8; 4], Range<usize>>;
fn directory(data: &[u8], index: usize) -> Option<Tables> {
    if data.len() > MAX_BYTES || index >= face_count(data) {
        return None;
    }
    let base = if data.starts_with(b"ttcf") {
        u32_at(data, 12 + 4 * index)?
    } else {
        0
    };
    table_ranges(data.get(base..)?, data.len())
}
fn table_ranges(dir: &[u8], file_len: usize) -> Option<Tables> {
    if !matches!(
        dir.first_chunk::<4>()?,
        b"\x00\x01\0\0" | b"true" | b"typ1" | b"OTTO"
    ) {
        return None;
    }
    let n = u16_at(dir, 4)?;
    if n > 512 {
        return None;
    }
    let mut tables = BTreeMap::new();
    for i in 0..n {
        let r = dir.get(12 + 16 * i..)?;
        let offset = u32_at(r, 8)?;
        let size = u32_at(r, 12)?;
        let limit = offset.checked_add(size)?;
        if limit <= file_len {
            tables.insert(*r.first_chunk::<4>()?, offset..limit);
        }
    }
    Some(tables)
}
fn names_of(s: &[u8]) -> BTreeMap<usize, String> {
    let mut values = BTreeMap::new();
    let base = u16_at(s, 4).unwrap_or(0);
    for i in 0..u16_at(s, 2).unwrap_or(0).min(2048) {
        let p = 6 + 12 * i;
        let Some(r) = s.get(p..p + 12) else { break };
        let key = u16_at(r, 6).unwrap();
        if !matches!(key, 1 | 2 | 4 | 6 | 16 | 17) {
            continue;
        }
        let platform = u16_at(r, 0).unwrap();
        let english = matches!(u16_at(r, 4), Some(0 | 1033));
        if values.contains_key(&key) && (!english || platform == 1) {
            continue;
        }
        let start = base + u16_at(r, 10).unwrap();
        let len = u16_at(r, 8).unwrap();
        if len == 0 || len > 1024 {
            continue;
        }
        let Some(t) = s.get(start..start + len) else {
            continue;
        };
        let name = match platform {
            0 | 3 => {
                char::decode_utf16(t.as_chunks::<2>().0.iter().copied().map(u16::from_be_bytes))
                    .filter_map(Result::ok)
                    .collect::<String>()
            }
            1 => t.iter().map(|&b| names::mac(b)).collect(),
            _ => continue,
        };
        if !name.is_empty() {
            values.insert(key, name);
        }
    }
    values
}
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub typo: [f32; 3],
    pub win: [f32; 2],
    pub use_typo: bool,
    pub underline: (f32, f32),
    pub strike: (f32, f32),
}
impl Metrics {
    fn read(hhea: &[u8], os: &[u8], post: &[u8], em: f32) -> Self {
        let h = |k| signed(hhea, k).unwrap_or_default() / em;
        let t = |k| signed(os, k).map(|v| v / em);
        let (ascent, descent, line_gap) = if h(4) != 0. || h(6) != 0. {
            (h(4), h(6), h(8))
        } else {
            (
                t(68).unwrap_or(0.8),
                t(70).unwrap_or(-0.2),
                t(72).unwrap_or(0.),
            )
        };
        let typo = [
            t(68).unwrap_or(ascent),
            t(70).unwrap_or(descent),
            t(72).unwrap_or(line_gap),
        ];
        let win = [
            u16_at(os, 74).map_or(ascent, |v| v as f32 / em),
            u16_at(os, 76).map_or(descent, |v| -(v as f32) / em),
        ];
        let use_typo = u16_at(os, 62).unwrap_or(0) & 128 != 0;
        let underline = if let Some(a) = signed(post, 10).filter(|a| *a > 0.) {
            ((signed(post, 8).unwrap_or(0.) - a * 0.5) / em, a / em)
        } else {
            (-0.1, 0.05)
        };
        let strike = if let Some(a) = t(26).filter(|a| *a > 0.) {
            (t(28).unwrap_or(0.) - a * 0.5, a)
        } else {
            (ascent * 0.3, underline.1)
        };
        Self {
            ascent,
            descent,
            line_gap,
            typo,
            win,
            use_typo,
            underline,
            strike,
        }
    }
}
// Embedded resources can already be shared by several documents or
// faces in a collection. A file read for a single face is instead owned
// by that face. Converting it to Arc<[u8]> would copy the whole file.
enum FontBytes {
    Shared(Arc<[u8]>),
    File(Vec<u8>),
}

impl std::ops::Deref for FontBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Shared(bytes) => bytes,
            Self::File(bytes) => bytes,
        }
    }
}

pub struct Face {
    program: Option<Box<program::Program>>,
    data: FontBytes,
    tables: Tables,
    maps: Vec<cmap::Map>,
    post: Vec<Range<usize>>,
    by_name: OnceLock<HashMap<String, usize>>,
    gpos: OnceLock<gpos::Pairs>,
    pub count: usize,
    pub units: f32,
    pub metrics: Metrics,
    pub family: String,
    pub style: String,
    pub full_name: String,
    pub ps_name: String,
    pub bold: bool,
    pub italic: bool,
    pub fixed: bool,
    pub weight: usize,
    hmetrics: usize,
    long_loca: bool,
}
fn post_strings(post: &[u8]) -> Vec<Range<usize>> {
    let mut strings = vec![];
    if u32_at(post, 0) == Some(0x20000) {
        let mut p = 34 + 2 * u16_at(post, 32).unwrap_or(0);
        while let Some(&n) = post.get(p) {
            let end = p + 1 + n as usize;
            if end > post.len() || strings.len() >= 65536 {
                break;
            }
            strings.push(p + 1..end);
            p = end;
        }
    }
    strings
}
impl Face {
    /// A face table may be deliberately empty, for instance during
    /// measurement before any fonts have been acquired.
    pub(crate) fn missing() -> Arc<Self> {
        static MISSING: OnceLock<Arc<Face>> = OnceLock::new();
        MISSING
            .get_or_init(|| {
                Arc::new(Self {
                    program: None,
                    data: FontBytes::Shared(Arc::default()),
                    tables: Tables::new(),
                    maps: vec![],
                    post: vec![],
                    by_name: OnceLock::new(),
                    gpos: OnceLock::new(),
                    count: 0,
                    units: 1000.,
                    metrics: Metrics::read(&[], &[], &[], 1000.),
                    family: String::new(),
                    style: String::new(),
                    full_name: String::new(),
                    ps_name: String::new(),
                    bold: false,
                    italic: false,
                    fixed: false,
                    weight: 400,
                    hmetrics: 0,
                    long_loca: false,
                })
            })
            .clone()
    }
    pub fn parse(data: Arc<[u8]>, index: usize) -> Option<Self> {
        Self::parse_bytes(FontBytes::Shared(data), index)
    }
    pub(crate) fn from_file_bytes(data: Vec<u8>) -> Option<Self> {
        Self::parse_bytes(FontBytes::File(data), 0)
    }
    fn parse_bytes(data: FontBytes, index: usize) -> Option<Self> {
        if data.len() > MAX_BYTES {
            return None;
        }
        if index == 0 && data.starts_with(&[1, 0]) {
            let program = cff::parse(&data)?;
            return Self::bare(data, program);
        }
        if index == 0 && (data.starts_with(b"%!") || data.starts_with(&[128, 1])) {
            let p = type1::parse(&data, None)?;
            return Self::bare(data, p);
        }
        let tables = directory(&data, index)?;
        let program = if tables.contains_key(b"glyf") && tables.contains_key(b"loca") {
            None
        } else {
            Some(Box::new(cff::parse(&data[tables.get(b"CFF ")?.clone()])?))
        };
        Self::sfnt(data, tables, program)
    }
    fn sfnt(
        data: FontBytes,
        tables: Tables,
        program: Option<Box<program::Program>>,
    ) -> Option<Self> {
        let table = |k| tables.get(k).map_or(&[][..], |r| &data[r.clone()]);
        let count = u16_at(table(b"maxp"), 4)?;
        if count == 0 {
            return None;
        }
        let (head, os, hhea, post) = (
            table(b"head"),
            table(b"OS/2"),
            table(b"hhea"),
            table(b"post"),
        );
        let units = u16_at(head, 18)
            .filter(|v| (16..=16384).contains(v))
            .unwrap_or(1000) as f32;
        let hmetrics = u16_at(hhea, 34).unwrap_or_default().min(count);
        let long_loca = u16_at(head, 50).unwrap_or(0) != 0;
        let maps = cmap::read(table(b"cmap"));
        let mut names = names_of(table(b"name"));
        let family = names
            .remove(&16)
            .or_else(|| names.remove(&1))
            .unwrap_or_default();
        let style = names
            .remove(&17)
            .or_else(|| names.remove(&2))
            .unwrap_or_default();
        let full_name = names.remove(&4).unwrap_or_default();
        let ps_name = names.remove(&6).unwrap_or_default();
        let mac = u16_at(head, 44).unwrap_or(0);
        let selection = u16_at(os, 62).unwrap_or(0);
        let weight = u16_at(os, 4).filter(|v| (1..=1000).contains(v));
        let lower = style.to_ascii_lowercase();
        let bold = mac & 1 != 0
            || selection & 32 != 0
            || weight.is_some_and(|w| w >= 600)
            || lower.contains("bold");
        let italic = mac & 2 != 0
            || selection & 1 != 0
            || lower.contains("italic")
            || lower.contains("oblique");
        let fixed = u32_at(post, 12).unwrap_or(0) != 0;
        let weight = weight.unwrap_or(if bold { 700 } else { 400 });
        let metrics = Metrics::read(hhea, os, post, units);
        let post = post_strings(post);
        Some(Self {
            data,
            program,
            tables,
            maps,
            post,
            by_name: OnceLock::new(),
            gpos: OnceLock::new(),
            count,
            units,
            metrics,
            family,
            style,
            full_name,
            ps_name,
            bold,
            italic,
            fixed,
            weight,
            hmetrics,
            long_loca,
        })
    }
    pub fn type1(data: Arc<[u8]>, lengths: Option<(usize, usize)>) -> Option<Self> {
        let p = type1::parse(&data, lengths)?;
        Self::bare(FontBytes::Shared(data), p)
    }
    fn bare(data: FontBytes, p: program::Program) -> Option<Self> {
        let bold = ["bold", "black", "heavy", "demi"]
            .iter()
            .any(|s| p.style.to_ascii_lowercase().contains(s));
        let units = p
            .dictionaries
            .first()?
            .matrix
            .0
            .abs()
            .recip()
            .clamp(16., 16384.);
        // Round off the small reciprocal error of a 0.001 font matrix.
        let em = p.dictionaries[0].matrix.3.abs().recip();
        let em = if !em.is_finite() || !(16.0..=16384.0).contains(&em) {
            units
        } else if (em - em.round()).abs() < 0.001 {
            em.round()
        } else {
            em
        };
        let mut metrics = Metrics::read(&[], &[], &[], em);
        if let Some([_, lo, _, hi]) = p.bbox {
            if hi > 0. && hi <= 16. * em {
                metrics.ascent = hi / em;
            }
            if lo < 0. && lo >= -16. * em {
                metrics.descent = lo / em;
            }
            metrics.win = [metrics.ascent, metrics.descent];
            metrics.typo = [metrics.ascent, metrics.descent, 0.];
        }
        let pos = p.underline_pos.map_or(-0.1, |v| v / em);
        let thick = p.underline_thickness.map_or(0.05, |v| v / em);
        if pos.abs() <= 2. && thick > 0. && thick <= 2. {
            metrics.underline = (pos, thick);
        }
        metrics.strike = (metrics.ascent * 0.3, metrics.underline.1);
        Some(Self {
            count: p.glyphs.len(),
            units,
            metrics,
            family: p.family.clone(),
            style: p.style.clone(),
            full_name: p.full_name.clone(),
            ps_name: p.ps_name.clone(),
            bold,
            italic: p.italic || p.angle != 0.,
            fixed: p.fixed,
            weight: if bold { 700 } else { 400 },
            data,
            program: Some(Box::new(p)),
            tables: Tables::new(),
            maps: vec![],
            post: vec![],
            by_name: OnceLock::new(),
            gpos: OnceLock::new(),
            hmetrics: 0,
            long_loca: false,
        })
    }
    pub fn is_cid(&self) -> bool {
        self.program.as_ref().is_some_and(|p| p.cid.is_some())
    }
    pub fn is_type1(&self) -> bool {
        self.program.as_ref().is_some_and(|p| p.type1)
    }
    pub fn builtin(&self, code: u8) -> Option<usize> {
        self.program.as_ref()?.builtin.get(&code).copied()
    }
    pub fn cid(&self, cid: usize) -> Option<usize> {
        if let Some(ids) = self.program.as_ref().and_then(|p| p.cid.as_ref()) {
            return ids.glyph(cid);
        }
        (cid < self.count).then_some(cid)
    }
    fn program_data(&self) -> &[u8] {
        if self.tables.is_empty() {
            &self.data
        } else {
            self.table(b"CFF ")
        }
    }
    pub fn bytes(&self) -> usize {
        self.data.len()
    }
    pub fn table(&self, k: &[u8; 4]) -> &[u8] {
        self.tables
            .get(k)
            .map_or(&[][..], |r| &self.data[r.clone()])
    }
    pub(crate) fn omitted(&self, gid: usize) -> bool {
        matches!(self.program.as_deref().map(|p| &p.glyphs),
            Some(program::Pool::Selected(_, ids)) if !ids.contains_key(&gid))
    }
    // The PDF engine needs to distinguish missing characters from real
    // glyphs whose outlines were omitted by a page-local subset.
    pub(crate) fn pdf_glyph(&self, c: char) -> Option<usize> {
        let data = self.table(b"cmap");
        self.maps
            .iter()
            .find_map(|m| m.glyph(data, c).filter(|&g| g < self.count))
            .or_else(|| {
                if self.program.is_some() && !self.is_cid() {
                    names::aliases(c).find_map(|s| self.named(&s))
                } else {
                    None
                }
            })
    }
    pub fn glyph(&self, c: char) -> Option<usize> {
        self.pdf_glyph(c).filter(|&gid| !self.omitted(gid))
    }
    pub fn code(&self, platform: usize, encoding: usize, code: usize) -> Option<usize> {
        let s = self.table(b"cmap");
        self.maps.iter().find_map(|m| {
            m.get(s, platform, encoding, code)
                .filter(|&i| i < self.count)
        })
    }
    pub fn name(&self, gid: usize) -> Option<&str> {
        if gid >= self.count {
            return None;
        }
        if let Some(p) = &self.program
            && let Some(n) = p.names.get(gid)
            && !n.is_empty()
        {
            return Some(n);
        }
        let post = self.table(b"post");
        let index = match u32_at(post, 0)? {
            0x10000 => gid,
            0x20000 if gid < u16_at(post, 32)? => u16_at(post, 34 + 2 * gid)?,
            0x25000 => gid.checked_add_signed(*post.get(34 + gid)? as i8 as isize)?,
            _ => return None,
        };
        if index < 258 {
            return names::name(names::Encoding::MacGlyphs, index);
        }
        std::str::from_utf8(post.get(self.post.get(index - 258)?.clone())?).ok()
    }
    pub fn named(&self, key: &str) -> Option<usize> {
        self.by_name
            .get_or_init(|| {
                let mut out = HashMap::new();
                for i in 0..self.count {
                    if let Some(s) = self.name(i) {
                        out.entry(s.to_owned()).or_insert(i);
                    }
                }
                out
            })
            .get(key)
            .copied()
    }
    pub fn advance(&self, gid: usize) -> f32 {
        if gid >= self.count {
            return 0.;
        }
        if self.hmetrics == 0 {
            return self.program_width(gid).unwrap_or(0.);
        }
        u16_at(self.table(b"hmtx"), 4 * gid.min(self.hmetrics - 1)).unwrap_or(0) as f32 / self.units
    }
    pub fn pair_adjustment(&self, left: usize, right: usize) -> f32 {
        let table = self.table(b"GPOS");
        let k = self
            .gpos
            .get_or_init(|| gpos::Pairs::read(table))
            .adjustment(table, left, right);
        if k == 0 {
            self.kern(left, right)
        } else {
            k as f32 / self.units
        }
    }
    pub fn kern(&self, left: usize, right: usize) -> f32 {
        cmap::pair(self.table(b"kern"), left, right).unwrap_or_default() as f32 / self.units
    }
    pub fn program_width(&self, gid: usize) -> Option<f32> {
        Some(
            self.program
                .as_ref()?
                .outline(self.program_data(), gid, true)
                .1,
        )
    }
    pub fn path(&self, gid: usize) -> Path {
        if let Some(p) = &self.program {
            return p.outline(self.program_data(), gid, false).0;
        }
        glyf::Outline::read(self, gid).map_or_else(Path::default, |o| o.path(self.units))
    }
}

#[cfg(test)]
#[path = "../../../tests/original/fonts.rs"]
pub(crate) mod original_fonts;

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn both_font_sources_keep_their_original_allocation() {
        for input in [
            include_bytes!("../../../tests/data/font/simple.ttf").as_slice(),
            include_bytes!("../../../tests/data/font/collection.ttc"),
            include_bytes!("../../../tests/data/font/example.pfb"),
            include_bytes!("../../../tests/data/font/example.cff"),
        ] {
            let file = input.to_vec();
            let address = file.as_ptr();
            let owned = Face::from_file_bytes(file).unwrap();
            assert_eq!(owned.data.as_ptr(), address);
            let shared = Arc::<[u8]>::from(input);
            let embedded = Face::parse(shared.clone(), 0).unwrap();
            assert_eq!(embedded.data.as_ptr(), shared.as_ptr());
            assert_eq!(owned.count, embedded.count);
            assert_eq!(owned.family, embedded.family);
            assert_eq!(owned.bytes(), input.len());
        }
    }
}
