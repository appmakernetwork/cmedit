//! Page navigation, drag-to-zoom and box selection. The same page-to-view
//! matrix drives the raster, mouse hit tests and selection overlays.
use super::{Editor, Effect};
use crate::{
    config::{Config, PageMode},
    document::Document,
    input::{Button, Key, Mouse, Nav},
    vector::{
        Point, Rect,
        pages::{Gesture, Goal, Pages, Region},
        view::{Grid, View, Zoom},
    },
};
impl Pages {
    pub(crate) fn queue_regions(&mut self, pages: Vec<(usize, Rect)>, region: Rect) {
        for (page, r) in pages {
            if !region.intersects(r) {
                continue;
            }
            if let Some(bounds) = self.source.size(page) {
                let mapped = region.map(r.fit(bounds, "none")).intersection(bounds);
                self.pending.push(Region { page, rect: mapped })
            }
        }
    }
}
impl Document {
    pub(super) fn page_warning(&self) -> Option<String> {
        let script = self.reader.as_ref()?.pages.as_ref()?.docx()?.script()?;
        Some(format!(
            "{script} shaping unavailable in pages · Alt+T toggles view"
        ))
    }
    pub fn pages(&self) -> Option<&Pages> {
        self.vector
            .as_ref()?
            .pages
            .as_deref()
            .filter(|_| self.showing_vector())
    }
    pub(super) fn install_pages(&mut self, cfg: &Config, graphics: bool) {
        let Some(r) = self.reader.as_ref() else {
            return;
        };
        let Some(source) = r.pages.clone() else {
            return;
        };
        let restore = self.restore_word.take();
        let mode = if source.name() == "PDF" {
            cfg.pdf_view
        } else {
            match restore {
                Some(Goal::Page(_)) => PageMode::Page,
                Some(Goal::Line(_)) => PageMode::Reflow,
                None => cfg.docx_view,
            }
        };
        let can_auto = mode == PageMode::Auto && source.automatic();
        let visible = mode == PageMode::Page || can_auto && graphics;
        let mut pages = Pages::new(
            source,
            r.current,
            can_auto && !graphics,
            cfg.page_width,
            cfg.page_select,
        );
        pages.automatic = can_auto;
        self.vector = Some(View::page_view(pages, visible, self.revision));
        if let Some(goal @ Goal::Page(_)) = restore {
            self.page_goal(goal);
        } else if visible && self.top.line > 0 {
            self.page_goal(Goal::Line(self.reading_line()))
        }
    }
    pub(crate) fn page_goal(&mut self, goal: Goal) {
        let Some(v) = self.vector.as_mut() else {
            return;
        };
        let Some(p) = v.pages.as_mut() else { return };
        let Some(book) = p.source.docx() else { return };
        let (target, wait) = match goal {
            Goal::Page(n) => (n, n > p.last()),
            Goal::Line(n) => (book.page_for(n), n >= book.line(p.last())),
        };
        p.goal = (wait && book.pending()).then_some(goal);
        if !wait || !book.pending() || matches!(goal, Goal::Page(_)) {
            v.switch_page(target, self.revision)
        }
    }
    pub(crate) fn restart_pages(&mut self, retry: bool) {
        let Some(v) = self.vector.as_mut() else {
            return;
        };
        let Some(p) = v.pages.as_mut() else {
            return;
        };
        let Some(book) = p.source.docx() else {
            return;
        };
        p.retry_prefix = retry.then_some(p.source.count());
        p.goal = Some(p.goal.unwrap_or(Goal::Page(p.index)));
        p.source = std::sync::Arc::new(book.restart(retry));
        if let Some(r) = self.reader.as_mut() {
            r.pages = Some(p.source.clone());
        }
        p.index = 0;
        p.clear();
        p.current_bytes = 0;
        p.sheet = None;
        p.offset = Default::default();
        p.cache.clear();
        p.prefetched = None;
        p.previous_tried = false;
        p.failures.clear();
        self.revision = self.revision.wrapping_add(1);
        v.invalidate(self.revision);
    }
    pub(crate) fn layout_failure(&mut self, msg: &'static str) -> bool {
        let Some(v) = self.vector.as_mut() else {
            return false;
        };
        let Some(p) = v.pages.as_mut() else {
            return false;
        };
        let Some(mut book) = p.source.docx().cloned() else {
            return false;
        };
        v.error = Some(msg);
        book.stop_with(msg);
        p.source = std::sync::Arc::new(book);
        if let Some(r) = self.reader.as_mut() {
            r.pages = Some(p.source.clone());
        }
        if p.automatic {
            p.auto = false;
            p.automatic = false;
            v.visible = false;
        }
        !v.visible
    }
    pub(crate) fn layout_update(&mut self, mut book: crate::formats::docx::Book) {
        let Some(v) = self.vector.as_mut() else {
            return;
        };
        let Some(p) = v.pages.as_mut() else { return };
        let Some(old) = p.source.docx() else { return };
        if !old.pending()
            || old.ready() && p.source.count() > crate::vector::pages::Source::count(&book)
        {
            return;
        }
        if p.retry_prefix.is_some_and(|n| {
            !old.ready() && book.pending() && crate::vector::pages::Source::count(&book) < n
        }) {
            return;
        }
        if p.automatic && book.empty_model() && !self.buffer.is_empty() {
            self.layout_failure("No visible DOCX paragraphs");
            return;
        }
        book.validate(if old.ready() { p.source.count() } else { 0 });
        if (book.refresh_totals() || book.new_fonts(old)) && old.ready() {
            p.clear();
            v.cells = None;
            p.sheet = None;
            p.cache.clear();
            p.prefetched = None;
            p.previous_tried = false;
            p.failures.clear();
            v.epoch = v.epoch.wrapping_add(1);
            v.scene = None;
            v.pixels = None;
        } else if p.width && old.ready() {
            p.sheet = None;
            v.epoch = v.epoch.wrapping_add(1);
        }
        p.source = std::sync::Arc::new(book);
        if let Some(r) = &mut self.reader {
            r.pages = Some(p.source.clone())
        }
        if let Some(goal) = p.goal {
            // Wait at the page the user reached until the requested page
            // is available. Do not jump on every intermediate prefix.
            if !matches!(goal,Goal::Page(n) if n>p.last() && p.source.docx().is_some_and(|b|b.pending()))
            {
                self.page_goal(goal)
            }
        }
    }
}
impl Editor {
    pub(crate) fn park_word_books(&mut self) {
        let mut bytes = 256usize << 20;
        let mut slots = 3;
        for i in self.navigation.others(self.docs.len(), self.active) {
            let d = &mut self.docs[i];
            let Some(b) = d
                .reader
                .as_ref()
                .and_then(|r| r.pages.as_ref())
                .and_then(|p| p.docx())
            else {
                continue;
            };
            let size = b.retained();
            if size == 0 && !b.ready() {
                continue;
            }
            if slots > 0 && size <= bytes {
                slots -= 1;
                bytes -= size;
            } else {
                d.restart_pages(false);
            }
        }
    }
    pub(super) fn auto_pages(&mut self) {
        if self.caps.pixels().is_none() {
            return;
        }
        for doc in &mut self.docs {
            if let Some(v) = doc.vector.as_mut()
                && let Some(p) = v.pages.as_mut()
                && p.auto
            {
                p.auto = false;
                v.visible = true;
                doc.anchor = None;
                if doc.top.line > 0 {
                    doc.page_goal(Goal::Line(doc.reading_line()))
                }
            }
        }
    }
    pub fn finish_box(&mut self, all: bool) {
        let count = self
            .doc_mut()
            .vector
            .as_mut()
            .and_then(|v| v.finish_selection());
        self.status = match count {
            Some(0) => "No text in the box".into(),
            Some(n) if all => format!("Selected page · {n} characters"),
            Some(n) => format!("Selected {n} characters"),
            None => "Waiting for page text…".into(),
        }
    }
    fn turn_page(&mut self, i: usize) {
        let Some(p) = self.doc().pages() else { return };
        if let Some(book) = p.source.docx()
            && book.pending()
            && i > p.last()
        {
            self.doc_mut().page_goal(Goal::Page(i));
            return;
        }
        let next = i.min(p.last());
        if p.index != next {
            self.push_navigation();
            let d = self.doc_mut();
            if d.reader
                .as_ref()
                .is_some_and(|r| r.parts.len() == p_count(d))
            {
                d.set_part(next)
            } else {
                let rev = d.revision;
                d.vector.as_mut().unwrap().switch_page(next, rev)
            }
            self.status = d
                .vector
                .as_ref()
                .and_then(|v| v.error)
                .map(|reason| format!("Could not draw page: {reason}"))
                .unwrap_or_default();
        }
    }
    /// Preserve a live pan and any selected text as the top edge crosses
    /// into a new page. A continuous scroll is one navigation operation.
    fn adjust_strip(&mut self, grid: Grid, from: Point, to: Point, by: f32) {
        let p = self.doc().pages().unwrap();
        let (page, offset) = p.offset.shift(grid, from, to, by).normalized(p, grid);
        self.place_strip(page, offset);
    }

    pub(super) fn scroll_pages(&mut self, target: usize) {
        let Some(p) = self.doc().pages() else { return };
        if !p.width {
            self.turn_page(target);
            return;
        }
        let (page, offset) = p.offset.scroll_to(p, self.vector_grid(), target);
        self.place_strip(page, offset);
    }

    fn place_strip(&mut self, page: usize, offset: crate::vector::strip::Offset) {
        let d = self.doc_mut();
        let p = d.vector.as_mut().unwrap().pages.as_mut().unwrap();
        p.goal = None;
        if page != p.index {
            let gesture = p.gesture;
            let selection = std::mem::take(&mut p.selection);
            if d.reader
                .as_ref()
                .is_some_and(|r| r.parts.len() == p_count(d))
            {
                d.set_part(page)
            } else {
                d.vector.as_mut().unwrap().switch_page(page, d.revision)
            }
            let p = d.vector.as_mut().unwrap().pages.as_mut().unwrap();
            p.gesture = gesture;
            p.selection = selection
        }
        let p = d.vector.as_mut().unwrap().pages.as_mut().unwrap();
        if p.offset.zoom != offset.zoom {
            p.sheet = None;
        }
        p.offset = offset;
        self.status.clear();
    }
    pub(super) fn page_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let d = self.doc();
        let v = d.vector.as_ref()?;
        let p = v.pages.as_ref()?;
        if matches!(key, Key::Alt('t' | 'T')) {
            if d.reader.as_ref().is_some_and(|r| r.show_listing) {
                let d = self.doc_mut();
                d.reader.as_mut().unwrap().show_listing = false;
                d.set_part(0);
                self.ensure_visible();
                return Some(vec![]);
            }
            let to_text = p
                .source
                .docx()
                .filter(|_| v.visible)
                .map(|book| d.reading_row(book.line(p.index)));
            let from_text = d.reading_line();
            let d = self.doc_mut();
            let v = d.vector.as_mut().unwrap();
            let p = v.pages.as_mut().unwrap();
            p.auto = false;
            p.automatic = false;
            p.clear();
            d.anchor = None;
            v.visible = !v.visible;
            let visible = v.visible;
            if let Some(pos) = to_text {
                d.cursor = pos;
                d.top.line = pos.line;
                d.top.segment = 0;
                d.left = 0;
            } else if visible && p.source.docx().is_some() && p.reflow_at != Some(from_text) {
                d.page_goal(Goal::Line(from_text))
            }
            self.status = if visible {
                d.page_warning().unwrap_or_else(|| "Page view".into())
            } else {
                "Reading view".into()
            };
            self.ensure_visible();
            if to_text.is_some() {
                // The last page may clamp to an earlier top row. An
                // immediate round trip should still return to this page.
                let line = self.doc().reading_line();
                self.doc_mut()
                    .vector
                    .as_mut()
                    .unwrap()
                    .pages
                    .as_mut()
                    .unwrap()
                    .reflow_at = Some(line);
            }
            return Some(vec![]);
        }
        if !v.visible {
            return None;
        }
        let (index, last, width) = (p.reading_page(self.vector_grid()), p.last(), p.width);
        let at_fit = !width && v.zoom == Zoom::Fit;
        let grid = self.vector_grid();
        let next = match key {
            Key::Nav(Nav::Home, _) => Some(0),
            Key::Nav(Nav::End, _) => Some(if p.source.docx().is_some_and(|b| b.pending()) {
                usize::MAX
            } else {
                last
            }),
            Key::Char(']' | 'n') => Some(index + 1),
            Key::Char('[' | 'p') => Some(index.saturating_sub(1)),
            Key::Nav(Nav::PageDown | Nav::PageUp, m) if m.ctrl => return None,
            Key::Nav(Nav::PageDown, _) | Key::Char(' ') if !width => Some(index + 1),
            Key::Nav(Nav::PageUp, _) if !width => Some(index.saturating_sub(1)),
            Key::Nav(Nav::Right | Nav::Down, m) if at_fit && !m.alt => Some(index + 1),
            Key::Nav(Nav::Left | Nav::Up, m) if at_fit && !m.alt => Some(index.saturating_sub(1)),
            Key::Mouse(m) if at_fit && !m.mods.ctrl && m.button == Button::WheelDown => {
                Some(index + 1)
            }
            Key::Mouse(m) if at_fit && !m.mods.ctrl && m.button == Button::WheelUp => {
                Some(index.saturating_sub(1))
            }
            _ => None,
        };
        if let Some(n) = next {
            self.doc_mut()
                .vector
                .as_mut()
                .unwrap()
                .pages
                .as_mut()
                .unwrap()
                .goal = None;
            self.turn_page(n);
            if width {
                let p = self
                    .doc_mut()
                    .vector
                    .as_mut()
                    .unwrap()
                    .pages
                    .as_mut()
                    .unwrap();
                p.offset = Default::default();
                if matches!(key, Key::Nav(Nav::End, _)) {
                    p.offset.y = p.source.size(p.index).map_or(0., |r| r.h / r.w.max(0.01));
                    self.adjust_strip(grid, Point::default(), Point::default(), 1.)
                }
            }
            return Some(vec![]);
        }
        let zoom = |e: &mut Self, k: f32, center: Point| {
            if width {
                e.adjust_strip(grid, center, center, k);
                return;
            }
            let v = e.doc_mut().vector.as_mut().unwrap();
            v.zoom_at(grid, k, center);
            e.status.clear()
        };
        match key {
            Key::Ctrl('f') | Key::Function(3, _) => {
                let d = self.doc_mut();
                d.show_source();
                if let Some(p) = d.vector.as_mut().and_then(|v| v.pages.as_mut()) {
                    p.auto = false
                }
                self.ensure_visible();
                return None;
            }
            Key::Ctrl('a') => {
                let v = self.doc_mut().vector.as_mut().unwrap();
                let p = v.pages.as_mut().unwrap();
                p.clear();
                p.select = true;
                if let Some(area) = p.source.size(index) {
                    p.pending.push(Region {
                        page: index,
                        rect: area,
                    })
                }
                self.finish_box(true)
            }
            Key::Ctrl('c') => {
                if p.selection.text.is_empty() {
                    self.status = "Select text on the page or use Alt+T for reflow".into()
                } else {
                    self.clipboard = p.selection.text.clone();
                    self.status = "Copied".into();
                    return Some(vec![Effect::Copy]);
                }
            }
            Key::Char('s' | 'S') => {
                let p = self
                    .doc_mut()
                    .vector
                    .as_mut()
                    .unwrap()
                    .pages
                    .as_mut()
                    .unwrap();
                p.select = !p.select;
                p.clear();
                self.status = if p.select {
                    "Select · Drag over text to copy"
                } else {
                    "Zoom · Drag over an area to enlarge"
                }
                .into()
            }
            Key::Char('a' | 'A') => {
                let pixels = self.image_protocol().is_some();
                let v = self.doc_mut().vector.as_mut().unwrap();
                v.mode = v.mode.next(pixels);
                self.status = if v.mode == crate::formats::image::Mode::Colour {
                    "Page view: colour (half-block)".into()
                } else {
                    format!("Page view: {}", v.mode.label(pixels))
                };
            }
            Key::Char('w' | 'W') => {
                let v = self.doc_mut().vector.as_mut().unwrap();
                let p = v.pages.as_mut().unwrap();
                p.width = !width;
                p.sheet = None;
                p.offset = Default::default();
                p.trim();
                p.clear();
                v.reset(if width { Zoom::Fit } else { Zoom::Width });
                self.status.clear()
            }
            Key::Char('0' | 'f' | 'F' | '1') | Key::Ctrl('0') | Key::Esc => {
                let v = self.doc_mut().vector.as_mut().unwrap();
                let p = v.pages.as_mut().unwrap();
                p.clear();
                p.offset = Default::default();
                v.reset(if width { Zoom::Width } else { Zoom::Fit });
                self.status.clear();
            }
            Key::Char('+' | '=') | Key::Ctrl('+' | '=') => zoom(self, 1.25, grid.center()),
            Key::Char('-' | '_') | Key::Ctrl('-') => zoom(self, 0.8, grid.center()),
            Key::Mouse(m) if m.y == 0 || m.y + 1 == self.rows || m.x < self.layout().sidebar => {
                return None;
            }
            Key::Mouse(m) => self.page_mouse(*m, grid),
            Key::Nav(Nav::Left | Nav::Right, m) if m.alt => return None,
            Key::Char(' ') | Key::Nav(Nav::PageUp | Nav::PageDown, _) if width => {
                let step = (grid.h.saturating_sub(2).max(1) * grid.ch) as f32;
                let dy = if matches!(key, Key::Nav(Nav::PageUp, _)) {
                    -step
                } else {
                    step
                };
                self.adjust_strip(grid, Point::new(0., dy), Point::default(), 1.)
            }
            Key::Nav(k, _) => {
                let (dx, dy) = match k {
                    Nav::Left => (-1., 0.),
                    Nav::Right => (1., 0.),
                    Nav::Up => (0., if width { -2. } else { -1. }),
                    Nav::Down => (0., if width { 2. } else { 1. }),
                    Nav::PageUp => (0., -9.),
                    Nav::PageDown => (0., 9.),
                    _ => (0., 0.),
                };
                if width {
                    self.adjust_strip(
                        grid,
                        Point::new(dx * grid.cw as f32 * 3., dy * grid.ch as f32),
                        Point::default(),
                        1.,
                    )
                } else {
                    self.doc_mut().vector.as_mut().unwrap().pan(
                        grid,
                        dx * grid.w as f32 / 10.,
                        dy * grid.h as f32 / 10.,
                    )
                }
            }
            Key::Ctrl('s' | 'p' | 'o' | 'q' | 'w' | 'n' | 'b' | 'l' | 'g')
            | Key::CtrlShift('s' | 'p')
            | Key::CtrlTab
            | Key::Alt('.' | ',' | '0'..='9')
            | Key::Function(1 | 10, _) => return None,
            Key::Alt(c) if crate::menu::ACCELS.contains(c.to_ascii_lowercase()) => return None,
            _ => self.status = "Read-only · Alt+T reading view".into(),
        }
        Some(vec![])
    }
    fn page_mouse(&mut self, m: Mouse, grid: Grid) {
        let l = self.layout();
        let x = (m.x.saturating_sub(l.left) as f32 + 0.5) * grid.cw as f32;
        let y = (m.y.saturating_sub(l.top) as f32 + 0.5) * grid.ch as f32;
        let point = Point::new(x, y);
        let v = self.doc_mut().vector.as_mut().unwrap();
        let p = v.pages.as_mut().unwrap();
        p.hover = m.y >= l.top && m.y < l.top + grid.h;
        p.ctrl = m.mods.ctrl;
        if m.button == Button::None {
            if matches!(p.gesture, Gesture::Pan(_)) {
                p.gesture = Gesture::None
            }
            return;
        }
        if m.button == Button::WheelDown || m.button == Button::WheelUp {
            if p.width {
                if m.mods.ctrl {
                    self.adjust_strip(
                        grid,
                        point,
                        point,
                        if m.button == Button::WheelUp {
                            1.25
                        } else {
                            0.8
                        },
                    )
                } else {
                    let dy = grid.ch as f32
                        * if m.button == Button::WheelDown {
                            3.
                        } else {
                            -3.
                        };
                    self.adjust_strip(grid, Point::new(0., dy), Point::default(), 1.)
                }
            } else {
                v.zoom_at(
                    grid,
                    if m.button == Button::WheelUp {
                        1.25
                    } else {
                        0.8
                    },
                    point,
                )
            }
            self.status.clear();
            return;
        }
        if !m.pressed {
            let gesture = std::mem::take(&mut p.gesture);
            if let Gesture::Box(start, _) = gesture {
                let area = Rect::points([start, point]).unwrap_or_default();
                let select = p.select;
                let width = p.width;
                let pages = v.page_rects(grid);
                let Some(&(_, r)) = pages.first() else { return };
                if area.w < 2. && area.h < 2. {
                    if !select {
                        v.pages.as_mut().unwrap().offset = Default::default();
                        v.reset(if width { Zoom::Width } else { Zoom::Fit })
                    }
                    self.status.clear();
                } else if select {
                    let p = v.pages.as_mut().unwrap();
                    let mut region = area;
                    if region.h < grid.ch as f32 {
                        region.y -= grid.ch as f32 * 0.5;
                        region.h = grid.ch as f32
                    }
                    region.w = region.w.max(1.);
                    p.pending.clear();
                    p.queue_regions(pages, region);
                    self.finish_box(false)
                } else {
                    let center = Point::new(area.x + area.w / 2., area.y + area.h / 2.);
                    let mag = (grid.w as f32 * grid.cw as f32 / area.w.max(1.))
                        .min(grid.h as f32 * grid.ch as f32 / area.h.max(1.));
                    if width {
                        self.adjust_strip(grid, center, grid.center(), mag);
                        return;
                    }
                    v.zoom_at(grid, mag, center);
                    v.focus = Point::new((center.x - r.x) / r.w, (center.y - r.y) / r.h);
                    v.pan(grid, 0., 0.);
                    self.status.clear();
                }
            }
            return;
        }
        if !m.drag {
            if (m.mods.ctrl || m.button == Button::Middle) && (p.width || v.zoom != Zoom::Fit) {
                p.gesture = Gesture::Pan(point)
            } else if m.button == Button::Left {
                p.clear();
                p.gesture = Gesture::Box(point, point)
            }
        } else {
            match p.gesture {
                Gesture::Box(a, _) => {
                    p.gesture = Gesture::Box(a, point);
                    if p.select
                        && let Some(area) = Rect::points([a, point])
                        && area.w >= 1.
                        && area.h >= 1.
                        && v.scene.as_ref().is_some_and(|s| s.glyphs.len() <= 8192)
                    {
                        let pages = v.page_rects(grid);
                        let p = v.pages.as_mut().unwrap();
                        p.pending.clear();
                        p.queue_regions(pages, area);
                        v.finish_selection();
                    }
                }
                Gesture::Pan(a) => {
                    p.gesture = Gesture::Pan(point);
                    if p.width {
                        self.adjust_strip(grid, a, point, 1.)
                    } else {
                        v.pan(grid, (a.x - x) / grid.cw as f32, (a.y - y) / grid.ch as f32)
                    }
                }
                _ => (),
            }
        }
    }
}
fn p_count(d: &Document) -> usize {
    d.pages().map_or(0, |p| p.source.count())
}
