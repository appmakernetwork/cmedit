//! Page navigation, drag-to-zoom and box selection. The same page-to-view
//! matrix drives the raster, mouse hit tests and selection overlays.
use super::{Editor, Effect};
use crate::{
    config::{Config, PageMode},
    document::Document,
    input::{Button, Key, Mouse, Nav},
    vector::{
        Point, Rect,
        pages::{Gesture, Pages, Region},
        view::{Grid, View, Zoom},
    },
};
impl Document {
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
        let mode = if source.name() == "PDF" {
            cfg.pdf_view
        } else {
            cfg.docx_view
        };
        let can_auto = mode == PageMode::Auto && source.automatic();
        let visible = mode == PageMode::Page || can_auto && graphics;
        let pages = Pages::new(
            source,
            r.current,
            can_auto && !graphics,
            cfg.page_width,
            cfg.page_select,
        );
        self.vector = Some(View::page_view(pages, visible, self.revision))
    }
}
impl Editor {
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
                doc.anchor = None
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
            Some(0) => "No text selected".into(),
            Some(n) if all => format!("Selected page · {n} characters"),
            Some(n) => format!("Selected {n} characters"),
            None => "Waiting for page text…".into(),
        }
    }
    fn turn_page(&mut self, i: usize) {
        let Some(p) = self.doc().pages() else { return };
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
            self.status.clear()
        }
    }
    pub(super) fn page_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        let d = self.doc();
        let v = d.vector.as_ref()?;
        let p = v.pages.as_ref()?;
        if matches!(key, Key::Alt('t' | 'T')) {
            let d = self.doc_mut();
            let v = d.vector.as_mut().unwrap();
            let p = v.pages.as_mut().unwrap();
            p.auto = false;
            p.clear();
            d.anchor = None;
            v.visible = !v.visible;
            self.status = if v.visible {
                "Page view"
            } else {
                "Reading view"
            }
            .into();
            self.ensure_visible();
            return Some(vec![]);
        }
        if !v.visible {
            return None;
        }
        let (index, last, width) = (p.index, p.last(), p.width);
        let at_fit = !width && v.zoom == Zoom::Fit;
        let grid = self.vector_grid();
        let next = match key {
            Key::Nav(Nav::Home, _) => Some(0),
            Key::Nav(Nav::End, _) => Some(last),
            Key::Char(']') => Some(index + 1),
            Key::Char('[') => Some(index.saturating_sub(1)),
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
            self.turn_page(n);
            return Some(vec![]);
        }
        let zoom = |e: &mut Self, k: f32, center: Point| {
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
                    self.status = "Select text on the page first".into()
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
            Key::Char('w' | 'W') => {
                let v = self.doc_mut().vector.as_mut().unwrap();
                let p = v.pages.as_mut().unwrap();
                p.width = !width;
                p.clear();
                v.reset(if width { Zoom::Fit } else { Zoom::Width });
                self.status.clear()
            }
            Key::Char('0' | 'f' | 'F' | '1') | Key::Ctrl('0') | Key::Esc => {
                let v = self.doc_mut().vector.as_mut().unwrap();
                v.pages.as_mut().unwrap().clear();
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
            Key::Nav(k, _) => {
                let (dx, dy) = match k {
                    Nav::Left => (-1., 0.),
                    Nav::Right => (1., 0.),
                    Nav::Up => (0., -1.),
                    Nav::Down => (0., 1.),
                    Nav::PageUp => (0., -9.),
                    Nav::PageDown => (0., 9.),
                    _ => (0., 0.),
                };
                self.doc_mut().vector.as_mut().unwrap().pan(
                    grid,
                    dx * grid.w as f32 / 10.,
                    dy * grid.h as f32 / 10.,
                )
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
            if p.width && !m.mods.ctrl {
                v.pan(
                    grid,
                    0.,
                    if m.button == Button::WheelDown {
                        3.
                    } else {
                        -3.
                    },
                )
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
                let Some(r) = v.page_rect(grid) else { return };
                if area.w < 2. && area.h < 2. {
                    if !select {
                        let width = v.pages.as_ref().unwrap().width;
                        v.reset(if width { Zoom::Width } else { Zoom::Fit })
                    }
                    self.status.clear();
                } else if select {
                    let p = v.pages.as_mut().unwrap();
                    let Some(bounds) = p.source.size(p.index) else {
                        return;
                    };
                    let mut region = area;
                    if region.h < grid.ch as f32 {
                        region.y -= grid.ch as f32 * 0.5;
                        region.h = grid.ch as f32
                    }
                    region.w = region.w.max(1.);
                    let mapped = region.map(r.fit(bounds, "none")).intersection(bounds);
                    p.pending.push(Region {
                        page: p.index,
                        rect: mapped,
                    });
                    self.finish_box(false)
                } else {
                    let center = Point::new(area.x + area.w / 2., area.y + area.h / 2.);
                    let mag = (grid.w as f32 * grid.cw as f32 / area.w.max(1.))
                        .min(grid.h as f32 * grid.ch as f32 / area.h.max(1.));
                    v.zoom_at(grid, mag, center);
                    v.focus = Point::new((center.x - r.x) / r.w, (center.y - r.y) / r.h);
                    v.pan(grid, 0., 0.);
                    self.status.clear();
                }
            }
            return;
        }
        if l.vbar && m.x + 1 == l.cols {
            let target = m.y.saturating_sub(l.top) * p.source.count() / grid.h.max(1);
            self.turn_page(target);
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
                Gesture::Box(a, _) => p.gesture = Gesture::Box(a, point),
                Gesture::Pan(a) => {
                    p.gesture = Gesture::Pan(point);
                    v.pan(grid, (a.x - x) / grid.cw as f32, (a.y - y) / grid.ch as f32)
                }
                _ => (),
            }
        }
    }
}
fn p_count(d: &Document) -> usize {
    d.pages().map_or(0, |p| p.source.count())
}
