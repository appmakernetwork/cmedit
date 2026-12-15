//! Bounded readers for documents that cannot be opened as plain UTF-8.
pub mod deflate;
pub mod docx;
pub mod image;
pub mod inflate;
pub mod pdf;
pub mod rtf;
pub mod svg;
pub mod xml;
pub mod zip;

use crate::buffer::Buffer;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Emphasis {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}
#[derive(Debug)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub style: Emphasis,
    pub color: Option<[u8; 3]>,
}
#[derive(Debug)]
pub struct Section {
    pub title: String,
    pub body: Buffer,
    pub spans: Vec<Span>,
    pub(crate) formatted: Option<Box<rtf::Formatting>>,
}

impl Section {
    pub fn text(title: &str, text: &str) -> Self {
        Self {
            title: title.into(),
            body: Buffer::new(text.strip_suffix('\n').unwrap_or(text)),
            spans: Vec::new(),
            formatted: None,
        }
    }
}

#[derive(Default)]
struct TextBuilder {
    text: String,
    count: usize,
    spans: Vec<Span>,
}
impl TextBuilder {
    fn push(&mut self, c: char, style: Emphasis) {
        self.tinted(c, style, None)
    }
    fn tinted(&mut self, c: char, style: Emphasis, color: Option<[u8; 3]>) {
        if self.text.len() >= 16 * 1024 * 1024 {
            return;
        }
        if style != Emphasis::default() || color.is_some() {
            if let Some(last) = self.spans.last_mut()
                && last.end == self.count
                && last.style == style
                && last.color == color
            {
                last.end += 1
            } else if self.spans.len() < 200_000 {
                self.spans.push(Span {
                    start: self.count,
                    end: self.count + 1,
                    style,
                    color,
                })
            }
        }
        self.count += 1;
        self.text.push(c)
    }
    fn finish(self, title: &str) -> Section {
        let mut section = Section::text(title, &self.text);
        section.spans = self.spans;
        section
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rtf,
    Docx,
    Odt,
    Epub,
    Xlsx,
    Ods,
    Zip,
    Pdf,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Rtf => "RTF",
            Self::Docx => "DOCX",
            Self::Odt => "ODT",
            Self::Epub => "EPUB",
            Self::Xlsx => "XLSX",
            Self::Ods => "ODS",
            Self::Zip => "ZIP",
            Self::Pdf => "PDF",
        }
    }
    pub fn sheet(self) -> bool {
        matches!(self, Self::Ods | Self::Xlsx)
    }
    pub fn unit(self) -> Option<&'static str> {
        match self {
            Self::Pdf => Some("Page"),
            Self::Epub => Some("Chapter"),
            Self::Xlsx | Self::Ods => Some("Sheet"),
            _ => None,
        }
    }
}

pub struct Reader {
    pub kind: Kind,
    pub parts: Vec<Section>,
    pub current: usize,
    pub listing: Option<Buffer>,
    pub show_listing: bool,
    /// Results computed here, and missing answers left blank.
    pub formula_counts: (usize, usize),
    pub(crate) sheets: Option<Box<crate::csv::Sheets>>,
    pub pages: Option<std::sync::Arc<dyn crate::vector::pages::Source>>,
    pub markup: Option<Box<crate::document::Document>>,
}
impl Reader {
    pub fn new(kind: Kind, parts: Vec<Section>) -> Self {
        Self {
            kind,
            parts,
            current: 0,
            listing: None,
            show_listing: false,
            formula_counts: (0, 0),
            sheets: kind.sheet().then(Box::default),
            pages: None,
            markup: None,
        }
    }
    pub fn formula_note(&self) -> Option<String> {
        match self.formula_counts {
            (0, 0) => None,
            (0, n) => Some(format!("{n} not computed")),
            (n, 0) => Some(format!("{n} formulas computed")),
            (n, m) => Some(format!("{n} formulas computed, {m} not computed")),
        }
    }
    pub fn body(&self) -> &Buffer {
        if self.show_listing
            && let Some(list) = &self.listing
        {
            return list;
        }
        &self.parts[self.current].body
    }
    pub fn sheet(&self) -> bool {
        self.kind.sheet() && !self.show_listing
    }
    pub fn export(&self) -> Buffer {
        if self.show_listing
            || self.sheet()
            || self.parts.len() == 1
                && !self.parts[0].formatted.as_ref().is_some_and(|f| f.spaced())
        {
            return self.body().clone();
        }
        let mut out = String::new();
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                out.push_str(if part.formatted.is_some() {
                    "\n"
                } else {
                    "\n\n"
                })
            }
            if let Some(layout) = &part.formatted {
                layout.export(&part.body, &mut out);
            } else {
                out.extend(part.body.chunks());
            }
        }
        Buffer::new(&out)
    }
}

pub mod office;
