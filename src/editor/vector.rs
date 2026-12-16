//! Commands for an immutable view of an editable source. Whitelist global
//! commands here so that a future editing shortcut cannot touch hidden text.
use super::{Editor, Effect};
use crate::{
    formats::{
        deflate::Packed,
        image::{Image, Mode},
    },
    input::{Button, Key, Nav},
    vector::{
        Point,
        view::{Grid, View, Zoom},
    },
};
/// Input is in document order. Higher stamps denote more recent visits.
/// Keep the newest item even when it alone exceeds the inactive budget.
pub(crate) fn keep_scenes(count: usize, bytes: usize, entries: &[(usize, usize)]) -> Vec<bool> {
    let mut order: Vec<_> = (0..entries.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(entries[i].0));
    let mut keep = vec![false; entries.len()];
    let (mut used, mut n) = (0usize, 0usize);
    for i in order {
        if n >= count {
            break;
        }
        let add = used.saturating_add(entries[i].1);
        if n != 0 && add > bytes {
            continue;
        }
        keep[i] = true;
        n += 1;
        used = add;
    }
    keep
}
impl Editor {
    pub(crate) fn trim_vector_scenes(&mut self) {
        let recent: Vec<_> = self
            .navigation
            .others(self.docs.len(), self.active)
            .filter_map(|i| {
                let v = self.docs[i].vector.as_ref()?;
                (v.pages.is_none() && v.scene.is_some()).then_some((i, v.scene_bytes))
            })
            .collect();
        let costs: Vec<_> = recent
            .iter()
            .enumerate()
            .map(|(order, (_, bytes))| (recent.len() - order, *bytes))
            .collect();
        for ((i, _), keep) in recent.into_iter().zip(keep_scenes(2, 96 << 20, &costs)) {
            let v = self.docs[i].vector.as_mut().unwrap();
            v.pixels = None;
            if !keep {
                v.invalidate(v.revision);
            }
        }
    }
    pub fn vector_grid(&self) -> Grid {
        let v = self.layout().view;
        let (cw, ch) = self
            .image_protocol()
            .map_or((8, 16), |(_, cw, ch)| (cw, ch));
        // Sixel has no display-scale command. Shrink a large SVG
        // viewport to an integral number of cells before rendering.
        let (w, h) = if self.doc().showing_vector()
            && self.doc().pages().is_none()
            && self
                .image_protocol()
                .is_some_and(|(p, ..)| p == crate::caps::Protocol::Sixel)
        {
            crate::formats::image::fit_samples(
                v.width,
                v.height,
                crate::caps::STILL_PIXELS / (cw * ch).max(1),
            )
        } else {
            (v.width, v.height)
        };
        Grid { w, h, cw, ch }
    }
    pub(crate) fn overlay_image(&self) -> Option<&Image> {
        self.overlay_raster().map(|(image, _)| image)
    }
    pub(crate) fn overlay_raster(&self) -> Option<(&Image, &Packed)> {
        if let Some(view) = self.doc().vector.as_ref().filter(|v| v.visible) {
            if view.mode != Mode::Auto {
                return None;
            }
            if let Some(p) = view.pages.as_ref().filter(|p| p.width) {
                let sheet = p.sheet.as_ref()?;
                if sheet.plan.grid != self.vector_grid() {
                    return None;
                }
                return Some((sheet.composite.as_ref()?, &sheet.packed));
            }
            let surface = view.pixels.as_ref()?;
            let want = view.geometry(self.vector_grid())?.target(true);
            let replacing_page = view.pages.is_some()
                && view.error.is_none()
                && view.refused != Some(want)
                && surface.epoch == view.epoch;
            return (surface.target == want || replacing_page)
                .then_some((&surface.image, &surface.packed));
        }
        Some((self.doc().image.as_deref()?, &Packed::Untried))
    }
    fn toggle_svg(&mut self) {
        let doc = self.doc_mut();
        let rev = doc.revision;
        if doc.showing_vector() {
            doc.show_source();
            self.status = "SVG source   Alt+T picture".into();
            self.ensure_visible();
            return;
        }
        if doc.buffer.bytes() > crate::formats::svg::LIMIT {
            self.status = "SVG exceeds preview limit".into();
            return;
        }
        let view = doc.vector.get_or_insert_with(|| View::svg(false));
        if rev != view.revision {
            let old = view.cells.take();
            view.invalidate(rev);
            view.cells = old;
        }
        if let Some(error) = view.error {
            self.status = format!("Cannot show this SVG: {error}");
            return;
        }
        view.visible = true;
        self.status.clear();
    }
    pub(super) fn vector_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        if matches!(key, Key::Alt('t' | 'T'))
            && (self.doc().is_svg() || self.doc().showing_vector() && self.doc().pages().is_none())
        {
            self.toggle_svg();
            return Some(vec![]);
        }
        if self.doc().pages().is_some() || !self.doc().showing_vector() {
            return None;
        }
        let l = self.layout();
        let grid = self.vector_grid();
        let pixels = self.image_protocol().is_some();
        let view = self.doc_mut().vector.as_mut()?;
        match key {
            Key::Char('a' | 'A') => {
                view.mode = view.mode.next(pixels);
                if let Some(s) = view.cells.as_mut() {
                    s.image.mode = view.mode
                }
                self.status = format!("Image view: {}", view.mode.label(pixels));
                return Some(vec![]);
            }
            Key::Char('+' | '=') | Key::Ctrl('+' | '=') => view.zoom_at(grid, 1.25, grid.center()),
            Key::Char('-' | '_') | Key::Ctrl('-') => view.zoom_at(grid, 0.8, grid.center()),
            Key::Char('w' | 'W') => view.reset(Zoom::Width),
            Key::Char('f' | 'F' | '0') | Key::Ctrl('0') => view.reset(Zoom::Fit),
            Key::Char('1') => view.reset(Zoom::Actual),
            Key::Mouse(m) if m.y == 0 || m.x < l.sidebar || m.y + 2 >= l.rows => return None,
            Key::Mouse(m) if matches!(m.button, Button::WheelUp | Button::WheelDown) => {
                let center = Point::new(
                    (m.x.saturating_sub(l.left) as f32 + 0.5) * grid.cw as f32,
                    (m.y.saturating_sub(l.top) as f32 + 0.5) * grid.ch as f32,
                );
                view.zoom_at(
                    grid,
                    if m.button == Button::WheelUp {
                        1.25
                    } else {
                        0.8
                    },
                    center,
                )
            }
            Key::Mouse(m) if m.button == Button::Left => {
                if m.pressed {
                    if !m.drag {
                        view.drag = Some((m.x, m.y));
                    } else if m.mods.ctrl
                        && let Some((x, y)) = view.drag.replace((m.x, m.y))
                    {
                        view.pan(grid, x as f32 - m.x as f32, y as f32 - m.y as f32);
                    }
                } else if let Some((x, y)) = view.drag.take()
                    && !m.mods.ctrl
                    && x.abs_diff(m.x) > 1
                    && y.abs_diff(m.y) > 1
                {
                    let center = Point::new(
                        ((x + m.x + 1) as f32 * 0.5 - l.left as f32) * grid.cw as f32,
                        ((y + m.y + 1) as f32 * 0.5 - l.top as f32) * grid.ch as f32,
                    );
                    let by = (grid.w as f32 / (x.abs_diff(m.x) + 1) as f32)
                        .min(grid.h as f32 / (y.abs_diff(m.y) + 1) as f32);
                    let mid = grid.center();
                    view.zoom_at(grid, by, center);
                    view.pan(
                        grid,
                        (center.x - mid.x) / grid.cw as f32,
                        (center.y - mid.y) / grid.ch as f32,
                    );
                }
            }
            Key::Mouse(m) if matches!(m.button, Button::Back | Button::Forward) => return None,
            Key::Mouse(_) => {
                view.drag = None;
                return Some(vec![]);
            }
            Key::Nav(Nav::PageUp | Nav::PageDown, m) if m.ctrl => return None,
            Key::Nav(Nav::Left | Nav::Right, m) if m.alt => return None,
            Key::Nav(Nav::Up, _) => view.pan(grid, 0., -1.),
            Key::Nav(Nav::Down, _) => view.pan(grid, 0., 1.),
            Key::Nav(Nav::Left, _) => view.pan(grid, -2., 0.),
            Key::Nav(Nav::Right, _) => view.pan(grid, 2., 0.),
            Key::Nav(Nav::PageUp, _) => view.pan(grid, 0., -(grid.h as f32)),
            Key::Nav(Nav::PageDown, _) => view.pan(grid, 0., grid.h as f32),
            Key::Nav(Nav::Home, _) => view.focus = Point::default(),
            Key::Nav(Nav::End, _) => view.focus = Point::new(1., 1.),
            Key::Function(1 | 10, _)
            | Key::Ctrl('n' | 'o' | 'p' | 's' | 'w' | 'q' | 'z' | 'y' | 'b')
            | Key::CtrlShift('p' | 's')
            | Key::CtrlTab
            | Key::Alt('.' | ',' | '0'..='9') => return None,
            Key::Alt(c) if crate::menu::ACCELS.contains(c.to_ascii_lowercase()) => return None,
            Key::Esc => view.drag = None,
            _ => {
                self.status = "Alt+T to edit the SVG source".into();
                return Some(vec![]);
            }
        }
        let mut serial = view.cells.as_ref().map_or(0, |s| s.serial);
        view.quick_cells(grid, &mut serial);
        self.status.clear();
        Some(vec![])
    }
}
