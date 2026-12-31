//! Interpret a page into the shared display list. Paths live outside the
//! graphics-state stack, PDF clipping survives until Q, and consecutive
//! paints with one clip share a single group. All nesting shares one fuel
//! allowance, including the expanded cost of reused form XObjects.
use super::{Lexer, Pdf, Result, object::Value};
use crate::vector::*;
use std::{collections::HashMap, sync::Arc};
mod fonts;
mod forms;
mod images;
mod reflow;
mod shade;
mod state;
mod text;
use forms::{CacheKey, Cached};
#[cfg(test)]
pub(crate) use images::original_pdf_images;
pub(super) use state::{Frame, Paint, Space, State};
use text::PdfFont;
#[cfg(test)]
pub(crate) use text::{original_intervals, original_pdf_codes};

pub(super) const BLACK: Pixel = [0, 0, 0, 255];
pub(super) const WHITE: Pixel = [255; 4];
const TOO_COMPLEX: &str = "PDF page too complex, truncated";
const MAX_DEPTH: usize = 18;
pub(super) struct Engine<'a> {
    pub file: &'a Pdf,
    stop: &'a dyn Fn() -> bool,
    extracting: bool,
    collecting: Option<std::collections::BTreeSet<char>>,
    incomplete_font: bool,
    metrics_left: usize,
    maps: HashMap<usize, Arc<text::Map>>,
    font_bytes: usize,
    streams: usize,
    tokens: usize,
    commands: usize,
    points: usize,
    letters: usize,
    pixels: usize,
    depth: Vec<usize>,
    notes: Vec<String>,
    fonts: font::Book<'a>,
    font_cache: HashMap<usize, Arc<PdfFont>>,
    glyphs: text::GlyphCache,
    outlines: HashMap<(usize, usize), Arc<Path>>,
    forms: HashMap<CacheKey, Cached>,
    images: HashMap<usize, images::SavedImage>,
    image_uses: usize,
    jpx_skipped: usize,
    annotations: bool,
    retained_pixels: usize,
}
impl Pdf {
    pub fn render(
        &self,
        page: usize,
        fonts: &font::Resolver<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Scene> {
        self.render_with(page, fonts, stop, super::RenderOptions::default())
    }
    pub fn render_with(
        &self,
        page: usize,
        fonts: &font::Resolver<'_>,
        stop: &dyn Fn() -> bool,
        options: super::RenderOptions,
    ) -> Result<Scene> {
        let mut e = Engine::new(self, fonts, stop);
        if !options.bundled_fonts {
            e.fonts = font::Book::provided(fonts);
        }
        e.annotations = options.annotations;
        self.paint_page(page, &mut e, stop, false)
    }
    pub(crate) fn preview(
        &self,
        page: usize,
        fonts: &font::Resolver<'_>,
        stop: &dyn Fn() -> bool,
        thumb: bool,
    ) -> Result<Scene> {
        self.preview_limited(
            page,
            fonts,
            stop,
            thumb,
            if thumb { 40_000 } else { 150_000 },
        )
    }
    pub(crate) fn preview_limited(
        &self,
        page: usize,
        fonts: &font::Resolver<'_>,
        stop: &dyn Fn() -> bool,
        thumb: bool,
        commands: usize,
    ) -> Result<Scene> {
        let mut e = Engine::new(self, fonts, stop);
        e.streams = if thumb { 128 } else { 192 } * 1024 * 1024;
        e.commands = commands;
        e.tokens = if thumb { 3_000_000 } else { 4_000_000 };
        self.paint_page(page, &mut e, stop, true)
    }
    fn paint_page(
        &self,
        page: usize,
        e: &mut Engine<'_>,
        stop: &dyn Fn() -> bool,
        preview: bool,
    ) -> Result<Scene> {
        let page_data = self.pages.get(page).ok_or("No such PDF page")?;
        let visible = page_data
            .size
            .map(page_data.to_scene.inverse().ok_or("Invalid PDF box")?);
        let mut frame = Frame::new(
            self.resolve(&page_data.resources).clone(),
            State::default(),
            visible,
        );
        frame.to_scene = Some(page_data.to_scene);
        let mut args = vec![];
        let mut unverified = false;
        for id in self.contents(page) {
            if stop() {
                return Err("Cancelled");
            }
            match super::stream::content(self, id, &mut e.streams, stop, &mut unverified) {
                Ok(data) => e.interpret(&mut frame, &data, &mut args),
                Err(_) => e.warn("Could not decode PDF content"),
            }
            if e.exhausted() {
                break;
            }
        }
        if unverified {
            e.warn(super::stream::UNVERIFIED);
        }
        frame.unclip(0);
        if e.annotations && !e.exhausted() {
            e.annotations(&mut frame, self.lookup(page_data.id))
        }
        if stop() {
            return Err("Cancelled");
        }
        if e.incomplete_font {
            return Err(fonts::INCOMPLETE);
        }
        if e.exhausted() {
            if preview {
                return Err("This PDF page is too complex for a preview");
            }
            e.warn(TOO_COMPLEX)
        }
        let area = page_data.size;
        let paper = Node::fill(Path::rect(area), WHITE);
        let contents = Node::group(frame.nodes).at(page_data.to_scene);
        let mut sc = Scene::new(area.w, area.h, vec![paper, clip(contents, area)]);
        sc.glyphs = frame
            .glyphs
            .into_iter()
            .filter_map(|g| g.finish(page_data.to_scene))
            .collect();
        if e.jpx_skipped > 0 {
            e.warn(&format!(
                "{} JPEG 2000 image{} not shown",
                e.jpx_skipped,
                if e.jpx_skipped == 1 { "" } else { "s" }
            ));
        }
        sc.missing_fonts = e.fonts.missing;
        sc.warnings = std::mem::take(&mut e.notes);
        Ok(sc)
    }
}
fn clip(n: Node, r: Rect) -> Node {
    Node::new(Kind::Group(Group {
        children: Arc::new([n]),
        clip: Some(Arc::new([Node::fill(Path::rect(r), WHITE)])),
        ..Default::default()
    }))
}
fn nums<const N: usize>(args: &[Value]) -> Option<[f32; N]> {
    let s = args.last_chunk::<N>()?;
    let mut out = [0.; N];
    for (i, v) in s.iter().enumerate() {
        out[i] = v.num()?
    }
    Some(out)
}
impl<'a> Engine<'a> {
    fn new(file: &'a Pdf, fonts: &'a font::Resolver<'a>, stop: &'a dyn Fn() -> bool) -> Self {
        Self {
            file,
            stop,
            extracting: false,
            collecting: None,
            incomplete_font: false,
            metrics_left: 262144,
            maps: HashMap::new(),
            font_bytes: 64 * 1024 * 1024,
            streams: 256 * 1024 * 1024,
            tokens: 8_000_000,
            commands: 240_000,
            points: 2_000_000,
            letters: 200_000,
            pixels: 32 * 1024 * 1024,
            depth: vec![],
            notes: vec![],
            fonts: font::Book::new(fonts),
            font_cache: HashMap::new(),
            glyphs: text::GlyphCache::default(),
            outlines: HashMap::new(),
            forms: HashMap::new(),
            images: HashMap::new(),
            image_uses: 0,
            jpx_skipped: 0,
            annotations: true,
            retained_pixels: 0,
        }
    }
    fn warn(&mut self, msg: &str) {
        if self.notes.len() < 10 && !self.notes.iter().any(|s| s == msg) {
            self.notes.push(msg.to_owned())
        }
    }
    fn exhausted(&self) -> bool {
        self.incomplete_font
            || self.commands == 0
            || self.tokens == 0
            || self.letters == 0
            || self.points == 0
    }
    fn resource<'b>(&'b self, f: &'b Frame, kind: &str, name: &str) -> &'b Value {
        self.file.field(&f.resources, kind).get(name)
    }
    fn interpret(&mut self, f: &mut Frame, data: &[u8], args: &mut Vec<Value>) {
        let mut lex = Lexer::new(data);
        while let Some(token) = lex.next() {
            if self.exhausted() || (self.stop)() {
                break;
            }
            if matches!(
                token.first(),
                Some(b'/' | b'(' | b'<' | b'[' | b'+' | b'-' | b'.' | b'0'..=b'9')
            ) || matches!(token, b"null" | b"true" | b"false")
            {
                if args.len() >= 513 {
                    args.clear()
                }
                if let Some(v) = lex.value(token, &mut self.tokens, 0, false) {
                    args.push(v)
                }
                continue;
            }
            // Lexer::value charges operands and nested values. Only
            // operators need a separate charge here.
            self.tokens -= 1;
            if token == b"BI" {
                self.inline_image(f, &mut lex)
            } else {
                self.operator(f, token, args);
            }
            args.clear();
        }
    }
    fn operator(&mut self, f: &mut Frame, op: &[u8], args: &[Value]) -> Option<()> {
        let key = || args.last().map_or("", Value::name);
        let value = || args.last().and_then(Value::num);
        match op {
            b"BDC" | b"BMC" => {
                let oc = self.resource(f, "Properties", key());
                let hide = f.hidden() > 0 || self.is_hidden(oc);
                if f.marked.len() < 128 {
                    f.marked.push(hide)
                } else {
                    self.commands = 0
                }
            }
            b"EMC" => {
                f.marked.pop();
            }
            _ if f.hidden() > 0 => (),
            _ if self.extracting && !matches!(op, b"q" | b"Q" | b"cm" | b"Do") => {
                self.text_op(f, op, args)?
            }
            b"q" => {
                if f.saved.len() >= 128 {
                    f.overflow += 1;
                    self.warn("PDF graphics state nesting limit");
                } else {
                    f.saved.push((f.gs.clone(), f.clips.len()))
                }
            }
            b"Q" if f.overflow != 0 => f.overflow -= 1,
            b"Q" => {
                if let Some((gs, n)) = f.saved.pop() {
                    f.unclip(n);
                    f.gs = gs
                }
            }
            b"cm" => {
                let m = Matrix::new(nums(args)?);
                if !f.path.0.is_empty()
                    && let Some(inv) = m.inverse()
                {
                    self.points = self.points.saturating_sub(f.path.0.len());
                    f.path = f.path.map(inv);
                    f.pos = inv.map(f.pos);
                    f.start = inv.map(f.start)
                }
                f.gs.m = f.gs.m * m;
            }
            b"w" => f.gs.pen.width = value()?.abs(),
            b"J" => f.gs.set_cap(value()?),
            b"j" => f.gs.set_join(value()?),
            b"M" => f.gs.pen.miter = value()?.max(1.),
            b"d" => {
                let [a, b] = args.last_chunk()?;
                f.gs.dashes(a, b)
            }
            b"gs" => self.graphics_state(f, key()),
            b"g" | b"G" | b"rg" | b"RG" | b"k" | b"K" | b"cs" | b"CS" | b"sc" | b"SC" | b"scn"
            | b"SCN"
                if !f.stencil =>
            {
                self.paint(f, op, args)
            }
            b"m" | b"l" | b"c" | b"v" | b"y" | b"re" | b"h" => {
                self.points = self.points.saturating_sub(1);
                f.path_op(op, args)?;
            }
            b"W" | b"W*" => {
                f.pending = Some(if op == b"W*" {
                    Rule::EvenOdd
                } else {
                    Rule::Nonzero
                })
            }
            b"S" | b"s" | b"F" | b"f" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                if f.pending.is_some() && f.clips.len() >= 32 {
                    self.warn("Excess PDF clipping ignored");
                }
                f.draw_path(op);
                self.commands -= 1;
            }
            b"sh" => self.shade(f, key()),
            b"Do" => {
                let id = self.resource(f, "XObject", key()).id()?;
                let obj = self.file.lookup(id);
                if !self.is_hidden(obj.get("OC")) {
                    match obj.get("Subtype").name() {
                        "Image" if !self.extracting => self.image(f, id),
                        "Form" => self.form(f, id),
                        _ => (),
                    }
                }
            }
            b"d1" => f.stencil = true,
            b"BT" | b"ET" | b"Tf" | b"Tm" | b"Td" | b"TD" | b"T*" | b"Tj" | b"TJ" | b"Tc"
            | b"Tw" | b"Tz" | b"Ts" | b"TL" | b"Tr" | b"'" | b"\"" => self.text_op(f, op, args)?,
            _ => (),
        }
        Some(())
    }
}

#[cfg(test)]
#[path = "../../../tests/original/pdf_render.rs"]
pub(crate) mod original_pdf_render;
