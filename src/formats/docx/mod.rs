//! WordprocessingML reader and paginated page source. Reading the text
//! doesn't require loading fonts, pictures or typesetting the document.
mod chart;
#[cfg(test)]
pub(crate) use chart::original_word_chart;
mod draw;
mod fonts;
mod geometry;
#[cfg(test)]
pub(crate) use geometry::original_word_presets;
mod layout;
#[cfg(test)]
#[path = "../../../tests/original/word_art.rs"]
mod original_word_art;
#[cfg(test)]
pub(crate) use layout::{original_docx_fixture, original_word_checkpoint, original_word_layout};
mod lines;
#[cfg(test)]
pub(crate) use lines::original_word_shape;
mod math;
#[cfg(test)]
pub(crate) use math::original_word_math;
mod model;
mod node;
#[cfg(test)]
pub(crate) use node::original_xml_ns;
mod notes;
mod number;
mod objects;
mod package;
#[cfg(test)]
pub(crate) use package::original_word_opc;
mod paint;
mod parse;
mod reflow;
mod style;
mod table;
mod units;
mod vml;

use crate::{
    formats::{Emphasis, zip::Result},
    vector::{Rect, Scene, font::Resolver, pages::Source},
};
pub use package::main_part;
use std::{
    collections::HashMap,
    io::{Read, Seek},
    sync::Arc,
};

const PAGES: usize = 5000;

fn script(text: &str) -> Option<&'static str> {
    if text.is_ascii() {
        return None;
    }
    for c in text.chars() {
        match c as u32 {
            0x590..=0x5ff | 0xfb1d..=0xfb4f => return Some("Hebrew"),
            0x600..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff => return Some("Arabic"),
            0x900..=0x97f | 0xa8e0..=0xa8ff => return Some("Devanagari"),
            0xe00..=0xe7f => return Some("Thai"),
            0xf00..=0xfff => return Some("Tibetan"),
            0x1000..=0x109f | 0xa9e0..=0xa9ff | 0xaa60..=0xaa7f => return Some("Myanmar"),
            0x1780..=0x17ff | 0x19e0..=0x19ff => return Some("Khmer"),
            0x980..=0xdff | 0xe80..=0xeff | 0x1a20..=0x1aaf | 0xa980..=0xa9df => {
                return Some("complex-script");
            }
            _ => (),
        }
    }
    None
}
pub(super) use reflow::read as reflow;

#[derive(Clone)]
struct Resume {
    model: Arc<model::Model>,
    cursor: layout::Position,
    fuel: usize,
    remaining: usize,
}
#[derive(Clone)]
pub struct Book {
    pages: Arc<[Arc<layout::Page>]>,
    resume: Option<Resume>,
    pending: bool,
    script: Option<&'static str>,
    totals: bool,
    fallback: bool,
    pub warnings: Arc<[String]>,
}
/// Measurements of typeset text, including decorative tab leaders.
/// Selection and clipboard operations use the source glyphs on `Scene`.
#[derive(Clone, Copy)]
pub struct Placement {
    pub ch: char,
    pub font_box: Rect,
    pub line_box: Rect,
    pub axis: crate::vector::Point,
    pub size: f32,
}
impl Book {
    pub(super) fn pending_for(body: &crate::buffer::Buffer) -> Self {
        Self {
            script: body.chunks().find_map(script),
            ..Self::waiting("")
        }
    }
    fn waiting(text: &str) -> Self {
        Self {
            pages: Arc::default(),
            resume: None,
            pending: true,
            totals: false,
            fallback: false,
            script: script(text),
            warnings: Arc::default(),
        }
    }
    pub fn script(&self) -> Option<&'static str> {
        self.script
    }
    pub fn pending(&self) -> bool {
        self.pending
    }
    pub fn ready(&self) -> bool {
        !self.pages.is_empty()
    }
    pub(crate) fn new_fonts(&self, prior: &Self) -> bool {
        prior.fallback && !self.fallback
    }
    pub(crate) fn empty_model(&self) -> bool {
        self.pages.is_empty()
            && self
                .resume
                .as_ref()
                .is_some_and(|r| r.model.blocks.is_empty())
    }
    pub(crate) fn stop_with(&mut self, msg: &str) {
        self.pending = false;
        self.resume = None;
        if self.warnings.len() < 32 && !self.warnings.iter().any(|s| s == msg) {
            let mut w = self.warnings.to_vec();
            w.push(msg.chars().take(512).collect());
            self.warnings = w.into();
        }
    }
    pub(crate) fn validate(&mut self, known: usize) {
        let from = known.saturating_sub(1).min(self.pages.len());
        if let Some(n) = self.pages[from..]
            .windows(2)
            .position(|p| !p[1].start.follows(p[0].start))
        {
            self.pages = self.pages[..from + n + 1].into();
            self.stop_with("DOCX pagination made no progress");
        } else if self.pages.len() >= PAGES {
            self.pages = self.pages[..PAGES].into();
            self.stop_with("Only the first 5000 pages are laid out");
        }
    }
    pub(crate) fn restart(&self, keep_model: bool) -> Self {
        let mut b = Self::waiting("");
        b.script = self.script;
        if keep_model && let Some(work) = &self.resume {
            b.fallback = self.fallback;
            b.resume = Some(Resume {
                model: work.model.clone(),
                cursor: Default::default(),
                fuel: 48 << 20,
                remaining: 96 << 20,
            });
        }
        b
    }
    pub fn refresh_totals(&self) -> bool {
        self.totals && !self.pending
    }
    pub fn line(&self, index: usize) -> usize {
        self.pages.get(index).map_or(0, |p| p.line)
    }
    /// Top-level equation rectangles in page coordinates. These objects
    /// paint paths and symbols outside the selectable paragraph text.
    pub fn equations(&self, index: usize) -> impl Iterator<Item = Rect> + '_ {
        self.pages
            .get(index)
            .into_iter()
            .flat_map(|page| page.items.iter())
            .filter_map(|item| {
                if let lines::Op::Object(o) = &item.op
                    && matches!(o.graphic, model::Graphic::Equation(_))
                {
                    Some(Rect::new(0., 0., o.w, o.h).map(item.m))
                } else {
                    None
                }
            })
    }
    pub fn page_for(&self, line: usize) -> usize {
        let i = self.pages.partition_point(|p| p.line < line);
        if self.pages.get(i).is_some_and(|p| p.line == line) {
            i
        } else {
            i.saturating_sub(1)
        }
    }
    pub fn retained(&self) -> usize {
        self.pages.iter().map(|p| p.cost()).sum()
    }
    pub(crate) fn preview<R: Read + Seek>(
        input: R,
        resolve: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Scene> {
        let mut first = None;
        let result = Self::waiting("").paginate(input, resolve, stop, |book| {
            first = Some(book);
            false
        });
        if let Some(book) = first {
            let mut scene = book.render(0, resolve, stop)?;
            scene.warnings.extend(book.warnings.iter().cloned());
            Ok(scene)
        } else {
            result?;
            Err("No Word document pages")
        }
    }
    pub fn open<R: Read + Seek>(
        input: R,
        resolve: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let mut done = None;
        Self::waiting("").paginate(input, resolve, stop, |book| {
            done = Some(book);
            true
        })?;
        done.ok_or("DOCX pagination stopped")
    }
    /// Each callback receives an immutable prefix and a resumable
    /// checkpoint. The last prefix can discard the entire parsed model.
    pub fn paginate<R: Read + Seek>(
        &self,
        input: R,
        resolve: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
        publish: impl FnMut(Self) -> bool,
    ) -> Result<()> {
        self.paginate_with(input, resolve, stop, PAGES, publish)
    }
    fn paginate_with<R: Read + Seek>(
        &self,
        input: R,
        resolve: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
        limit: usize,
        mut publish: impl FnMut(Self) -> bool,
    ) -> Result<()> {
        let fallback = std::cell::Cell::new(self.fallback);
        let mut work = if let Some(resume) = &self.resume {
            resume.clone()
        } else {
            let pkg = package::Package::read(input, stop)?;
            if pkg.main.is_empty() {
                return Err("Missing DOCX document part");
            }
            if pkg.xml(&pkg.main).is_none() {
                return Err("DOCX body could not be decoded");
            }
            // Supply the bundled faces at the reader boundary. A caller
            // measuring against an empty face table gets Word's half-em
            // placeholder metrics instead of an arbitrary installed font.
            let fonts = |name: &str, b, i| {
                resolve(name, b, i).or_else(|| {
                    fallback.set(true);
                    Some(crate::vector::font::bundled(name))
                })
            };
            let model = Arc::new(parse::document(&pkg, &fonts, stop)?);
            if model.blocks.is_empty() {
                return Err("No visible DOCX paragraphs");
            }
            Resume {
                model,
                cursor: Default::default(),
                fuel: 48 * 1024 * 1024,
                remaining: 96 * 1024 * 1024,
            }
        };
        let model = work.model.clone();
        let warnings: Arc<[String]> = model.warnings.clone().into();
        let mut pages = self.pages.to_vec();
        let mut flow = layout::Flow::new(&model, work.cursor.clone(), work.fuel, stop);
        loop {
            if stop() {
                return Err("Cancelled");
            }
            let (mut page, done) = flow.page(pages.len())?;
            // An endnote-only page has no body paragraph of its own.
            // Keep published anchors monotonic for page_for's binary search.
            let previous = pages.last().map_or(0, |p| p.line);
            page.line = if page.line == usize::MAX {
                previous
            } else {
                page.line.max(previous)
            };
            page.finish();
            work.remaining = work
                .remaining
                .checked_sub(page.cost())
                .ok_or("DOCX display list limit")?;
            pages.push(Arc::new(page));
            let capped = limit == PAGES && pages.len() >= PAGES;
            if pages.len() == 1 || done || capped || pages.len().is_multiple_of(24) {
                work.fuel = flow.fuel;
                work.cursor = flow.cursor.clone();
                let mut snapshot = Self {
                    fallback: fallback.get(),
                    pending: !done,
                    script: self.script,
                    totals: model.totals,
                    pages: pages.clone().into(),
                    resume: (!done).then(|| work.clone()),
                    warnings: warnings.clone(),
                };
                if capped {
                    snapshot.stop_with("Only the first 5000 pages are laid out");
                }
                if !publish(snapshot) {
                    return Err("Cancelled");
                }
            }
            if done || capped {
                return Ok(());
            }
            if pages.len() >= limit {
                return Err("DOCX page limit");
            }
        }
    }
    /// Record layout during drawing without retaining a second glyph list
    /// in the editor. The callback is used by the reference comparison.
    pub fn render_page(
        &self,
        page: usize,
        fonts: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
        record: Option<&mut dyn FnMut(Placement)>,
    ) -> Result<Scene> {
        let p = self.pages.get(page).ok_or("DOCX page not ready")?;
        let counts = self.refresh_totals().then(|| {
            (
                self.count(),
                self.pages.iter().filter(|x| x.section == p.section).count(),
            )
        });
        paint::scene(p, counts, fonts, stop, record)
    }
}
impl Source for Book {
    fn count(&self) -> usize {
        self.pages.len().max(1)
    }
    fn size(&self, page: usize) -> Option<Rect> {
        let p = self.pages.get(page)?;
        Some(Rect::new(0., 0., p.width, p.height))
    }
    fn render(&self, page: usize, fonts: &Resolver<'_>, stop: &dyn Fn() -> bool) -> Result<Scene> {
        self.render_page(page, fonts, stop, None)
    }
    fn name(&self) -> &'static str {
        "DOCX"
    }
    fn automatic(&self) -> bool {
        self.script.is_none()
    }
    fn docx(&self) -> Option<&Book> {
        Some(self)
    }
}

#[cfg(test)]
#[path = "../../../tests/original/word.rs"]
pub(crate) mod original_word;

#[cfg(test)]
#[path = "../../../tests/original/symbol_fonts.rs"]
pub(crate) mod original_symbol_fonts;

#[cfg(test)]
#[path = "../../../tests/original/word_model.rs"]
pub(crate) mod original_word_model;

#[cfg(test)]
#[path = "../../../tests/original/word_parse.rs"]
pub(crate) mod original_word_parse;

#[cfg(test)]
#[path = "../../../tests/original/word_draw.rs"]
pub(crate) mod original_word_draw;
