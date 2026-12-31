use super::{
    cmap::{Intervals, Map, widths},
    *,
};
use crate::vector::font::{
    Face,
    names::{self, Encoding},
};

fn named_encoding(enc_name: &str) -> Option<Encoding> {
    match enc_name {
        "MacRomanEncoding" => Some(Encoding::MacRoman),
        "MacExpertEncoding" => Some(Encoding::Expert),
        "WinAnsiEncoding" => Some(Encoding::WinAnsi),
        "StandardEncoding" => Some(Encoding::Standard),
        _ => None,
    }
}

#[derive(Default)]
pub(in crate::formats::pdf) struct PdfFont {
    pub style: crate::formats::Emphasis,
    pub id: usize,
    pub face: Option<Arc<Face>>,
    pub type3: Option<(Matrix, Value, Value)>,
    pub vertical: bool,
    enc: Option<Encoding>,
    names: HashMap<u8, Arc<str>>,
    map: Option<Arc<Map>>,
    unicode: Arc<Map>,
    cid_to_gid: Option<Vec<u8>>,
    widths: Intervals<[f32; 3]>,
    v_widths: Intervals<[f32; 3]>,
    default: Option<f32>,
    v_default: [f32; 2],
    symbolic: bool,
    substitute: bool,
    truetype: bool,
}
// One bounded cache per engine, shared by all pages in a text pass.
// Font IDs are also the keys of the engine's immutable font cache.
#[derive(Default)]
pub(in crate::formats::pdf::engine) struct GlyphCache(Vec<Option<(usize, Glyph)>>);
#[derive(Clone)]
pub(super) struct Glyph {
    pub gid: Option<usize>,
    pub text: Arc<str>,
    pub scale: f32,
    pub advance: f32,
    pub offset: Point,
    pub code: u32,
    pub n: usize,
}
impl Engine<'_> {
    fn cmap(&mut self, v: &Value) -> Arc<Map> {
        let Some(id) = v.id() else {
            return Arc::default();
        };
        if let Some(hit) = self.maps.get(&id) {
            return hit.clone();
        }
        if self.metrics_left == 0 || self.maps.len() >= 512 {
            return Arc::default();
        }
        let map = self
            .file
            .stream(id, &mut self.streams)
            .ok()
            .map_or_else(Map::default, |data| Map::read(&data));
        let map = if map.len() > self.metrics_left {
            self.metrics_left = 0;
            Arc::default()
        } else {
            self.metrics_left -= map.len();
            Arc::new(map)
        };
        self.maps.insert(id, map.clone());
        map
    }

    pub(in crate::formats::pdf::engine) fn font(&mut self, spec: &Value) -> Option<Arc<PdfFont>> {
        let file = self.file;
        let Value::Dict(dict) = file.resolve(spec) else {
            return None;
        };
        let id = Arc::as_ptr(dict) as usize;
        if let Some(f) = self.font_cache.get(&id) {
            return Some(f.clone());
        }
        if self.font_cache.len() >= 256 {
            self.warn("PDF font limit");
            return None;
        }
        let main = file.resolve(spec);
        let kind = main.get("Subtype").name();
        let cid = kind == "Type0";
        let d = if cid {
            file.resolve(file.field(main, "DescendantFonts").at(0))
        } else {
            main
        };
        let name = match d.get("BaseFont").name() {
            "" => main.get("BaseFont").name(),
            name => name,
        };
        let descr = file.field(d, "FontDescriptor");
        let flags = file.field(descr, "Flags").int().unwrap_or(0);
        let symbolic = flags & 4 != 0;
        let mut substitute = false;
        let type3 = if kind == "Type3" {
            Some((
                file.field(main, "FontMatrix").matrix(),
                file.field(main, "CharProcs").clone(),
                file.field(main, "Resources").clone(),
            ))
        } else {
            None
        };
        let tt = matches!(d.get("Subtype").name(), "TrueType" | "CIDFontType2");
        let mut face = None;
        let family_name = name.to_ascii_lowercase();
        let style = crate::formats::Emphasis {
            bold: flags & 262144 != 0
                || family_name.contains("bold")
                || family_name.contains("black")
                || descr.get("FontWeight").int().is_some_and(|v| v >= 600),
            italic: flags & 64 != 0
                || family_name.contains("italic")
                || family_name.contains("oblique")
                || descr.get("ItalicAngle").num().is_some_and(|v| v != 0.),
            ..Default::default()
        };
        if !self.extracting && type3.is_none() {
            for key in ["FontFile2", "FontFile3", "FontFile"] {
                if let Some(ref_id) = descr.get(key).id()
                    && let Ok(data) = file.stream(ref_id, &mut self.streams)
                    && data.len() <= crate::vector::font::MAX_BYTES
                    && data.len() <= self.font_bytes
                {
                    self.font_bytes -= data.len();
                    let bytes: Arc<[u8]> = Arc::from(data.as_ref());
                    let lens = file.lookup(ref_id);
                    let lengths = file
                        .field(lens, "Length1")
                        .int()
                        .zip(file.field(lens, "Length2").int());
                    face = Face::parse(bytes.clone(), 0)
                        .or_else(|| {
                            if key == "FontFile" {
                                Face::type1(bytes, lengths)
                            } else {
                                None
                            }
                        })
                        .map(Arc::new);
                    if face.is_some() {
                        break;
                    }
                }
            }
            if face.is_none() {
                let generic = if flags & 1 != 0 {
                    "monospace"
                } else if flags & 2 != 0 {
                    "serif"
                } else {
                    "sans-serif"
                };
                let request;
                let family = if name.is_empty() || name.len() > 496 {
                    generic
                } else if flags & 3 != 0 {
                    request = format!("{name}, {generic}");
                    &request
                } else {
                    name
                };
                let italic = flags & 64 != 0
                    || file
                        .field(descr, "ItalicAngle")
                        .num()
                        .is_some_and(|a| a != 0.);
                let bold = flags & 262144 != 0
                    || file
                        .field(descr, "FontWeight")
                        .int()
                        .is_some_and(|a| a >= 600);
                let key = self.fonts.select(family, bold, italic);
                if self.fonts.get(key).count == 0 {
                    let label: String = family
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(128)
                        .collect();
                    self.warn(&format!("No substitute for {label}. Text omitted"));
                } else {
                    face = Some(self.fonts.shared(key));
                    substitute = true;
                }
            }
        }
        let enc_obj = file.field(main, "Encoding");
        let enc_name = match enc_obj.name() {
            "" => enc_obj.get("BaseEncoding").name(),
            s => s,
        };
        let enc = match named_encoding(enc_name) {
            explicit @ Some(_) => explicit,
            _ if name.contains("Symbol") => Some(Encoding::Symbol),
            _ if name.to_ascii_lowercase().contains("dingbat") => Some(Encoding::Dingbats),
            _ if tt => Some(Encoding::WinAnsi),
            _ if !substitute && !self.extracting => None,
            _ => Some(Encoding::Standard),
        };
        let mut names = HashMap::new();
        let mut index = 0;
        for v in file.field(enc_obj, "Differences").array().iter().take(4096) {
            if let Some(i) = v.int() {
                index = i
            } else if let Value::Name(n) = v
                && index < 256
            {
                names.insert(index as u8, n.clone());
                index += 1
            }
        }
        let mut horizontal = Intervals::default();
        let mut vertical = Intervals::default();
        let mut default = None;
        let mut v_default = [0.88, -1.];
        if cid && self.metrics_left > 0 {
            horizontal = widths(file.field(d, "W").array(), false);
            vertical = widths(file.field(d, "W2").array(), true);
            default = Some(file.field(d, "DW").num().unwrap_or(1000.) * 0.001);
            if let Some([y, h]) = file.field(d, "DW2").nums() {
                v_default = [y * 0.001, h * 0.001]
            }
        } else {
            let first = file.field(d, "FirstChar").int().unwrap_or(0);
            let scale = type3.as_ref().map_or(0.001, |t| t.0.0);
            for (i, v) in file.field(d, "Widths").array().iter().take(256).enumerate() {
                let c = first.saturating_add(i) as u32;
                horizontal.insert(c, c, [file.resolve(v).num().unwrap_or(0.) * scale, 0., 0.]);
                default = Some(descr.get("MissingWidth").num().unwrap_or(0.) * scale)
            }
        }
        // A standard plain face may omit Widths. Keep its advertised
        // advances when the host substitutes a different outline font.
        let standard = substitute
            && matches!(
                family_name.as_str(),
                "helvetica" | "times-roman" | "courier"
            );
        if (self.extracting || standard) && !cid && type3.is_none() && horizontal.len() == 0 {
            for c in 32..=126 {
                horizontal.insert(
                    c,
                    c,
                    [super::metrics::for_name(&family_name, c as usize), 0., 0.],
                );
            }
        }
        if horizontal.len() + vertical.len() > self.metrics_left {
            self.metrics_left = 0;
            return None;
        }
        self.metrics_left -= horizontal.len() + vertical.len();
        let unicode = self.cmap(main.get("ToUnicode"));
        let map = cid.then(|| self.cmap(main.get("Encoding")));
        let cid_to_gid = d
            .get("CIDToGIDMap")
            .id()
            .filter(|_| !self.extracting)
            .and_then(|r| file.stream(r, &mut self.streams).ok())
            .map(|b| b[..b.len().min(131072)].to_vec());
        let font = Arc::new(PdfFont {
            id,
            style,
            face,
            type3,
            vertical: enc_name.ends_with("-V") || map.as_ref().is_some_and(|m| m.vertical),
            enc,
            names,
            map,
            unicode,
            cid_to_gid,
            widths: horizontal,
            v_widths: vertical,
            default,
            v_default,
            symbolic,
            substitute,
            truetype: tt,
        });
        self.font_cache.insert(id, font.clone());
        Some(font)
    }
}
impl PdfFont {
    pub fn name(&self, c: u32) -> Option<&str> {
        let k = u8::try_from(c).ok()?;
        self.names
            .get(&k)
            .map(AsRef::as_ref)
            .or_else(|| self.enc.and_then(|v| names::name(v, k as usize)))
            .or_else(|| {
                let f = self.face.as_ref()?;
                f.name(f.builtin(k)?)
            })
    }
    #[inline]
    pub(super) fn decode(&self, s: &[u8], cache: &mut GlyphCache) -> Glyph {
        let (code, n) = self.map.as_ref().map_or((s[0] as u32, 1), |m| m.take(s));
        if cache.0.is_empty() {
            cache.0.resize(256, None);
        }
        let slot = &mut cache.0[((self.id >> 4) ^ code as usize) & 255];
        if let Some((font, g)) = slot
            && *font == self.id
            && g.code == code
            && g.n == n
        {
            return g.clone();
        }
        let glyph = self.glyph(code, n);
        if glyph.text.len() <= 128 {
            *slot = Some((self.id, glyph.clone()));
        }
        glyph
    }
    fn glyph(&self, code: u32, n: usize) -> Glyph {
        let cid = self.map.as_ref().map_or(code, |m| m.cid(code));
        let text = self.unicode.text(code);
        let name = if self.map.is_none() {
            self.name(code)
        } else {
            None
        };
        let ch = name
            .and_then(names::unicode)
            .or_else(|| text.as_deref()?.chars().next())
            .or_else(|| {
                if code <= 255 && self.map.is_none() {
                    Some(crate::formats::rtf::ansi(code as u8))
                } else {
                    char::from_u32(code)
                }
            });
        let unmapped_cid = self.map.is_some() && text.is_none();
        let text = if let Some(s) = text {
            PageGlyph::label(&s)
        } else {
            PageGlyph::label(ch.unwrap_or('�').encode_utf8(&mut [0; 4]))
        };
        let gid = self
            .face
            .as_ref()
            .and_then(|f| {
                let by_name = || name.and_then(|k| f.named(k));
                let by_char = || ch.and_then(|c| f.pdf_glyph(c));
                let symbol = || {
                    [0, 0xf000, 0xf100, 0xf200]
                        .into_iter()
                        .find_map(|base| f.code(3, 0, code as usize + base))
                        .or_else(|| f.code(1, 0, code as usize))
                };
                if self.map.is_some() {
                    if self.substitute {
                        return text.chars().next().and_then(|c| f.pdf_glyph(c));
                    }
                    if let Some(gids) = &self.cid_to_gid {
                        let pos = (cid as usize).checked_mul(2)?;
                        return Some(
                            u16::from_be_bytes(*gids.get(pos..)?.first_chunk::<2>()?) as usize
                        );
                    }
                    return f.cid(cid as usize);
                }
                if self.substitute {
                    return by_name().or_else(by_char);
                }
                if self.truetype {
                    let normal = || ch.and_then(|c| f.code(3, 1, c as usize)).or_else(by_char);
                    let first = if self.symbolic {
                        symbol().or_else(normal)
                    } else {
                        normal().or_else(symbol)
                    };
                    first
                        .or_else(|| f.code(3, 1, code as usize))
                        .or_else(by_name)
                        .or(Some(code as usize))
                } else {
                    by_name().or_else(|| f.builtin(code as u8)).or_else(by_char)
                }
            })
            .filter(|&i| i > 0 && self.face.as_ref().is_some_and(|f| i < f.count));
        let advance = gid
            .and_then(|gid| self.face.as_ref().map(|f| f.advance(gid)))
            .unwrap_or(0.5);
        let width = self
            .widths
            .get(cid)
            .map(|v| v[0])
            .or(self.default)
            .unwrap_or(advance);
        let scale = if self.substitute && advance > 0. && width > 0. {
            (width / advance).clamp(0.25, 4.)
        } else {
            1.
        };
        let (offset, advance) = if self.vertical {
            let &[h, x, y] = self.v_widths.get(cid).unwrap_or(&[
                self.v_default[1],
                width * 0.5,
                self.v_default[0],
            ]);
            (Point::new(-x, -y), h)
        } else {
            (Point::default(), width)
        };
        Glyph {
            gid,
            // A CID without a Unicode map identifies a drawn glyph.
            // Copying its numeric index as a codepoint corrupts text.
            text: if unmapped_cid { Arc::default() } else { text },
            advance,
            scale,
            offset,
            code,
            n,
        }
    }
}

#[cfg(test)]
#[path = "../../../../../tests/original/pdf_codes.rs"]
pub(crate) mod original_pdf_codes;

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn cached_glyphs_are_scoped_to_font_code_and_code_length() {
        let mut cache = GlyphCache::default();
        // Different dictionaries sharing the same direct-mapped slot.
        let plain = PdfFont {
            id: 16,
            ..Default::default()
        };
        let mapped = PdfFont {
            id: 16 + 4096,
            map: Some(Arc::new(Map::read(
                b"2 begincodespacerange <41> <41> <0000> <00ff> endcodespacerange",
            ))),
            unicode: Arc::new(Map::read(b"1 beginbfchar <41> <03b1> endbfchar")),
            ..Default::default()
        };
        for _ in 0..3 {
            assert_eq!(&*plain.decode(b"A", &mut cache).text, "A");
            let glyph = mapped.decode(b"\0A", &mut cache);
            assert_eq!((&*glyph.text, glyph.n), ("α", 2));
            let glyph = mapped.decode(b"A", &mut cache);
            assert_eq!((&*glyph.text, glyph.n), ("α", 1));
        }
    }
}
