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

use crate::buffer::{Buffer, Builder, normalize};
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
    prefix: Builder,
    flushed: usize,
    count: usize,
    spans: Vec<Span>,
}
impl TextBuilder {
    fn bytes(&self) -> usize {
        self.flushed + self.text.len()
    }

    // The editable buffer owns completed paragraphs. Keep character
    // offsets global and charge the original byte count before CR folding.
    fn paragraph_end(&mut self) {
        if self.text.len() >= 64 * 1024 && !self.text.ends_with('\r') {
            self.prefix.push(&normalize(&self.text));
            self.flushed += self.text.len();
            self.text.clear();
        }
        self.push('\n', Emphasis::default());
    }

    fn push(&mut self, c: char, style: Emphasis) {
        self.tinted(c, style, None)
    }
    fn tinted(&mut self, c: char, style: Emphasis, color: Option<[u8; 3]>) {
        if self.bytes() >= 16 * 1024 * 1024 {
            return;
        }
        self.mark(1, style, color);
        self.text.push(c)
    }
    fn run(&mut self, text: &str, style: Emphasis, color: Option<[u8; 3]>) {
        if self.bytes() + text.len() > 16 * 1024 * 1024 {
            for c in text.chars() {
                self.tinted(c, style, color);
            }
        } else if !text.is_empty() {
            self.mark(text.chars().count(), style, color);
            self.text.push_str(text);
        }
    }
    fn mark(&mut self, n: usize, style: Emphasis, color: Option<[u8; 3]>) {
        if style != Emphasis::default() || color.is_some() {
            if let Some(last) = self.spans.last_mut()
                && last.end == self.count
                && last.style == style
                && last.color == color
            {
                last.end += n
            } else if self.spans.len() < 200_000 {
                self.spans.push(Span {
                    start: self.count,
                    end: self.count + n,
                    style,
                    color,
                })
            }
        }
        self.count += n;
    }
    fn finish(mut self, title: &str) -> Section {
        if self.flushed == 0 {
            let mut section = Section::text(title, &self.text);
            section.spans = self.spans;
            return section;
        }
        let tail = self.text.strip_suffix('\n').unwrap_or(&self.text);
        self.prefix.push(&normalize(tail));
        Section {
            body: self.prefix.into_buffer(),
            title: title.into(),
            spans: self.spans,
            formatted: None,
        }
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

#[derive(Default, Clone, Copy)]
pub(crate) struct ChapterStart {
    pub row: usize,
    pub offset: usize,
}
struct Chapters {
    starts: Box<[ChapterStart]>,
    view: Section,
}
pub struct Reader {
    pub kind: Kind,
    pub parts: Vec<Section>,
    pub current: usize,
    pub listing: Option<Buffer>,
    pub show_listing: bool,
    /// Results computed here, and missing answers left blank.
    pub formula_counts: (usize, usize),
    pub(crate) note: Option<String>,
    chapters: Option<Box<Chapters>>,
    pub(crate) sheets: Option<Box<crate::csv::Sheets>>,
    pub pages: Option<std::sync::Arc<dyn crate::vector::pages::Source>>,
    pub markup: Option<Box<crate::document::Document>>,
}
impl Reader {
    pub fn new(kind: Kind, parts: Vec<Section>) -> Self {
        let note = parts
            .iter()
            .any(|p| p.formatted.as_ref().is_some_and(|f| f.truncated))
            .then(|| "Truncated — only part of the document is shown".into());
        Self {
            note,
            chapters: None,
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
    pub fn load_note(&self) -> Option<String> {
        self.note.clone().or_else(|| self.formula_note())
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
        &self.view().body
    }
    /// Only the editor needs a single continuous book. Search still
    /// addresses an occurrence within its original spine member. Keep
    /// those buffers shared and own just one set of styles and layout.
    pub(crate) fn join_chapters(&mut self) {
        if self.kind != Kind::Epub
            || self.parts.len() < 2
            || self.parts.iter().any(|p| p.formatted.is_none())
        {
            return;
        }
        let mut starts = Vec::with_capacity(self.parts.len());
        let mut spans = Vec::new();
        let mut pos = ChapterStart::default();
        for part in &mut self.parts {
            starts.push(pos);
            for mut span in std::mem::take(&mut part.spans) {
                span.start += pos.offset;
                span.end += pos.offset;
                spans.push(span);
            }
            pos.row += part.body.lines();
            pos.offset += part.body.stream_len() + 1;
        }
        let view = Section {
            body: Buffer::sections(self.parts.iter().map(|p| &p.body)),
            spans,
            formatted: Some(Box::new(rtf::Formatting::chapters(&mut self.parts))),
            title: String::new(),
        };
        self.chapters = Some(Box::new(Chapters {
            starts: starts.into_boxed_slice(),
            view,
        }));
    }
    pub(crate) fn continuous(&self) -> bool {
        self.chapters.is_some() && !self.show_listing
    }
    pub(crate) fn start(&self, index: usize) -> ChapterStart {
        self.chapters
            .as_ref()
            .filter(|_| !self.show_listing)
            .map_or_else(ChapterStart::default, |c| c.starts[index])
    }
    pub(crate) fn locate(&self, offset: usize) -> (usize, usize) {
        if let Some(chapters) = &self.chapters
            && !self.show_listing
        {
            let i = chapters
                .starts
                .partition_point(|s| s.offset <= offset)
                .saturating_sub(1);
            (i, offset - chapters.starts[i].offset)
        } else {
            (self.current, offset)
        }
    }
    pub(crate) fn view(&self) -> &Section {
        self.chapters
            .as_ref()
            .map_or_else(|| &self.parts[self.current], |book| &book.view)
    }
    pub(crate) fn view_mut(&mut self) -> &mut Section {
        if let Some(book) = &mut self.chapters {
            &mut book.view
        } else {
            &mut self.parts[self.current]
        }
    }
    pub fn sheet(&self) -> bool {
        self.kind.sheet() && !self.show_listing
    }
    /// The PDF text stream already includes the last page separator.
    /// File writers must not add their usual LF on top of it.
    pub(crate) fn export_terminated(&self) -> bool {
        self.kind == Kind::Pdf && !self.show_listing
    }
    fn direct_export(&self) -> bool {
        !self.export_terminated()
            && (self.show_listing
                || self.sheet()
                || (self.parts.len() == 1 || self.continuous())
                    && !self.view().formatted.as_ref().is_some_and(|f| f.spaced()))
    }
    pub fn export(&self) -> Buffer {
        if self.direct_export() {
            return self.body().clone();
        }
        let mut out = Builder::default();
        let Ok(()) = self.visit_export(|s| {
            out.push(s);
            Ok::<_, std::convert::Infallible>(())
        });
        out.into_buffer()
    }

    /// One stream of already normalized text for the editor and the CLI.
    /// A failed write stops at that chunk, even in the middle of a chapter.
    pub(crate) fn visit_export<E>(
        &self,
        mut emit: impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        if self.direct_export() {
            return self.body().chunks().try_for_each(emit);
        }
        let parts = if self.continuous() {
            std::slice::from_ref(self.view())
        } else {
            &self.parts
        };
        for (i, part) in parts.iter().enumerate() {
            if self.export_terminated() {
                part.body.chunks().try_for_each(&mut emit)?;
                emit("\n\n")?;
                continue;
            }
            if i > 0 {
                emit(if part.formatted.is_some() {
                    "\n"
                } else {
                    "\n\n"
                })?;
            }
            if let Some(layout) = &part.formatted
                && layout.spaced()
            {
                layout.export(&part.body, &mut emit)?;
            } else {
                part.body.chunks().try_for_each(&mut emit)?;
            }
        }
        Ok(())
    }
}

pub mod office;
