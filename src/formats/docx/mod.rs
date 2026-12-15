//! WordprocessingML reader and paginated page source. Reading the text
//! doesn't require loading fonts, pictures or typesetting the document.
mod chart;
mod draw;
mod geometry;
mod layout;
mod lines;
mod math;
mod model;
mod node;
mod number;
mod objects;
mod package;
mod paint;
mod parse;
mod style;
mod table;

use crate::{
    formats::{Emphasis, TextBuilder, zip::Result},
    vector::{Rect, Scene, font::Resolver, pages::Source},
};
pub use package::main_part;
use std::{
    collections::HashMap,
    io::{Read, Seek},
    sync::Arc,
};

fn script(text: &str) -> Option<&'static str> {
    for c in text.chars() {
        match c as u32 {
            0x590..=0x5ff | 0xfb1d..=0xfb4f => return Some("Hebrew"),
            0x600..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff => return Some("Arabic"),
            0x900..=0x109f | 0x1780..=0x17ff | 0x1a20..=0x1aaf | 0xa980..=0xa9df => {
                return Some("complex-script");
            }
            _ => (),
        }
    }
    None
}
pub(super) fn reflow(text: &str) -> Result<super::Section> {
    fn walk(e: &node::Element<'_>, out: &mut TextBuilder, table: bool, mut fmt: Emphasis) {
        use node::Ns;
        if out.count >= 8 * 1024 * 1024 {
            return;
        }
        if e.ns == Ns::Word {
            match e.name {
                "del" | "moveFrom" | "drawing" | "pict" | "object" | "sdtPr" | "pPr" | "rPr"
                | "instrText" => return,
                "tc" if !out.text.ends_with('\n') && !out.text.is_empty() => out.push('\t', fmt),
                "r" => {
                    let pr = e.child("rPr").unwrap_or(e);
                    if pr.flag("vanish") == Some(true) || pr.flag("webHidden") == Some(true) {
                        return;
                    }
                    fmt = Emphasis {
                        bold: pr.flag("b").unwrap_or(false),
                        italic: pr.flag("i").unwrap_or(false),
                        strike: pr.flag("strike").unwrap_or(false),
                        underline: pr.flag("u").unwrap_or(false),
                    }
                }
                "tab" | "ptab" => out.push('\t', fmt),
                "cr" | "br" => out.push('\n', fmt),
                "noBreakHyphen" => out.push('‑', fmt),
                _ => (),
            }
        }
        if matches!(e.ns, Ns::Word | Ns::Math) && e.name == "t" {
            for c in e
                .text
                .chars()
                .take((8 * 1024 * 1024usize).saturating_sub(out.count))
            {
                out.push(c, fmt)
            }
        }
        for c in &e.children {
            walk(c, out, table || e.name == "tbl", fmt)
        }
        if e.ns == Ns::Word && (e.name == "tr" || e.name == "p" && !table) {
            out.push('\n', Emphasis::default())
        }
    }
    let mut out = TextBuilder::default();
    node::body(text, &|| false, |e| {
        walk(&e, &mut out, false, Emphasis::default());
        Ok(())
    })?;
    Ok(out.finish("Document"))
}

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
    pub(super) fn waiting(text: &str) -> Self {
        Self {
            pages: Arc::default(),
            resume: None,
            pending: true,
            totals: false,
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
            book.render(0, resolve, stop)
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
        mut publish: impl FnMut(Self) -> bool,
    ) -> Result<()> {
        let mut work = if let Some(resume) = &self.resume {
            resume.clone()
        } else {
            let pkg = package::Package::read(input, stop)?;
            let model = Arc::new(parse::document(&pkg, resolve, stop)?);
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
        let mut flow = layout::Flow::new(&model, work.cursor, work.fuel, stop);
        loop {
            if stop() {
                return Err("Cancelled");
            }
            let (mut page, done) = flow.page(pages.len())?;
            page.finish();
            work.remaining = work
                .remaining
                .checked_sub(page.cost())
                .ok_or("DOCX display list limit")?;
            pages.push(Arc::new(page));
            if pages.len() == 1 || done || pages.len().is_multiple_of(24) {
                work.fuel = flow.fuel;
                work.cursor = flow.cursor;
                let snapshot = Self {
                    pending: !done,
                    script: self.script,
                    totals: model.totals,
                    pages: pages.clone().into(),
                    resume: (!done).then(|| work.clone()),
                    warnings: warnings.clone(),
                };
                if !publish(snapshot) {
                    return Err("Cancelled");
                }
            }
            if done {
                return Ok(());
            }
            if pages.len() >= 5000 {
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
