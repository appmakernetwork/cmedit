//! Retained native composition. A layer is positioned independently of
//! its content, so scrolling can reuse glyph rasters. Repaint starts by
//! clearing the damaged area, including vacated and translucent regions.
use super::{
    Cell, Highlight, Screen, Style, draw_base,
    graphics::{Icon, Placement, Sprites, Tools},
    pages,
    strips::{self, Role, Strips},
    theme::Theme,
    tiles::{Tile, Tiles},
};
use crate::{
    dialog::Rect,
    editor::Editor,
    formats::image::Image,
    platform::gui::{CELL, LIMIT},
};
use std::sync::Arc;

fn rect(x: usize, y: usize, w: usize, h: usize) -> Rect {
    Rect { x, y, w, h }
}
fn pixels(r: Rect) -> Rect {
    rect(r.x * CELL.0, r.y * CELL.1, r.w * CELL.0, r.h * CELL.1)
}
fn intersection(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let w = (a.x + a.w).min(b.x + b.w).saturating_sub(x);
    let h = (a.y + a.h).min(b.y + b.h).saturating_sub(y);
    (w > 0 && h > 0).then_some(rect(x, y, w, h))
}
// A caret near the top and the line/column readout near the bottom are
// separate damage, not a reason to repaint every row between them.
fn include(damage: &mut Vec<Rect>, bounds: Rect, r: Rect) {
    let Some(mut b) = intersection(bounds, r) else {
        return;
    };
    let mut i = 0;
    while i < damage.len() {
        let a = damage[i];
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        let merged = rect(
            x,
            y,
            (a.x + a.w).max(b.x + b.w) - x,
            (a.y + a.h).max(b.y + b.h) - y,
        );
        if merged.w * merged.h <= a.w * a.h + b.w * b.h {
            damage.swap_remove(i);
            b = merged;
        } else {
            i += 1;
        }
    }
    if damage.len() >= 31 {
        damage.clear();
        b = bounds;
    }
    damage.push(b);
}
#[derive(PartialEq, Eq)]
enum Content {
    Row(strips::Key, Box<[Cell]>),
    Picture(Placement, u64),
    Prose(Box<super::prose::Key>),
    Band,
    Mark(u32),
    Tool(Tools),
    Sprite(Icon),
    Tile(Tile),
}
struct Layer {
    key: Content,
    img: Arc<Image>,
    dest: Rect,
    offset: (usize, usize),
}
impl Layer {
    fn same(&self, other: &Self) -> bool {
        self.dest == other.dest && self.offset == other.offset && Arc::ptr_eq(&self.img, &other.img)
    }
    fn row_change(&self, other: &Self) -> Option<Rect> {
        if self.dest != other.dest || self.offset != other.offset {
            return None;
        }
        let (Content::Row(k, a), Content::Row(l, b)) = (&self.key, &other.key) else {
            return None;
        };
        if a.len() != b.len()
            || (strips::Key {
                caret: l.caret,
                ..*k
            }) != *l
        {
            return None;
        }
        let changed = |i: usize| {
            a[i] != b[i] || k.caret.is_some_and(|c| c.0 == i) || l.caret.is_some_and(|c| c.0 == i)
        };
        let i = (0..a.len()).find(|&i| changed(i))?.saturating_sub(1);
        let end = ((0..a.len()).rfind(|&i| changed(i))? + 2).min(a.len());
        Some(Rect {
            x: self.dest.x + i * k.w,
            w: (end - i) * k.w,
            ..self.dest
        })
    }
    fn blit(&self, surface: &mut Image, clip: Rect) {
        let Some(area) = intersection(self.dest, clip) else {
            return;
        };
        let source = &self.img;
        let sx = self.offset.0 + area.x - self.dest.x;
        let sy = self.offset.1 + area.y - self.dest.y;
        let solid = matches!(self.key, Content::Mark(_));
        if !solid && (sx + area.w > source.width || sy + area.h > source.height) {
            return;
        }
        let opaque = matches!(self.key, Content::Row(..) | Content::Prose(_));
        for row in 0..area.h {
            let dst = (row + area.y) * surface.width + area.x;
            let dst = &mut surface.pixels[dst..dst + area.w];
            let start = (sy + row) * source.width + sx;
            if opaque {
                dst.copy_from_slice(&source.pixels[start..start + area.w]);
                continue;
            }
            for (x, d) in dst.iter_mut().enumerate() {
                let p = source.pixels[if solid { 0 } else { start + x }];
                match p[3] {
                    0 => (),
                    255 => *d = p,
                    a => {
                        let a = a as u32;
                        for i in 0..3 {
                            d[i] = ((p[i] as u32 * a + d[i] as u32 * (255 - a) + 127) / 255) as u8;
                        }
                    }
                }
            }
        }
    }
}

struct Frame<'a> {
    old: &'a [Layer],
    layers: Vec<Layer>,
    fonts: &'a mut Strips,
}
impl Frame<'_> {
    fn cached(&self, key: &Content) -> Option<Arc<Image>> {
        // The overwhelmingly common case is the same row at the same
        // position. On scrolling, retain only the previous visible rows.
        let same = |l: &&Layer| &l.key == key;
        self.old
            .get(self.layers.len())
            .filter(same)
            .or_else(|| self.old.iter().find(same))
            .or_else(|| self.layers.iter().find(same))
            .map(|l| l.img.clone())
    }
    fn add(
        &mut self,
        key: Content,
        dest: Rect,
        offset: (usize, usize),
        raster: impl FnOnce() -> Image,
    ) {
        let img = self.cached(&key).unwrap_or_else(|| Arc::new(raster()));
        self.layers.push(Layer {
            key,
            dest,
            offset,
            img,
        });
    }
    fn row(&mut self, s: &Screen, y: usize, x: usize, key: strips::Key, dest: Rect, crop: usize) {
        if dest.w == 0 || dest.h == 0 || y >= s.rows || x >= s.cols {
            return;
        }
        let n = (dest.w / key.w).min(s.cols - x);
        if n == 0 {
            return;
        }
        let start = y * s.cols + x;
        let cells = &s.cells[start..start + n];
        let content = Content::Row(key, cells.into());
        let img = self
            .cached(&content)
            .unwrap_or_else(|| Arc::new(self.fonts.raster(key, cells)));
        self.layers.push(Layer {
            key: content,
            img,
            dest: Rect {
                w: n * key.w,
                ..dest
            },
            offset: (0, crop),
        });
    }
    fn cells(&mut self, e: &Editor, s: &Screen, modal: bool) {
        let (cw, ch) = CELL;
        let layout = e.layout();
        let metrics = e
            .strip_metrics()
            .filter(|_| e.loading.is_none() && super::prose::visible(e).is_none());
        let bottom = layout.terminal_top.saturating_sub(usize::from(layout.hbar));
        let caret = |row: usize, x: usize, len: usize| {
            s.cursor
                .filter(|&(y, c)| e.focused && !modal && y == row && (x..x + len).contains(&c))
                .map(|(_, c)| (c - x, s.overwrite))
        };
        for y in 0..s.rows {
            let role = if y == 0 || y + 2 >= s.rows {
                Role::Bar
            } else {
                Role::Text
            };
            let key = strips::Key {
                role,
                theme: s.theme,
                w: cw,
                h: ch,
                caret: caret(y, 0, s.cols),
            };
            if let Some((_, _, tw, th)) = metrics
                && (tw != cw || th != ch || e.doc().scroll_px != 0)
                && y >= layout.top
                && y < bottom
                && layout.left + layout.view.width <= s.cols
            {
                // Sidebar stays fixed, while the line numbers, text and
                // vertical thumb follow the zoomed row geometry.
                let left = layout.sidebar;
                if left != 0 {
                    self.row(
                        s,
                        y,
                        0,
                        strips::Key {
                            caret: caret(y, 0, left),
                            ..key
                        },
                        rect(0, y * ch, left * cw, ch),
                        0,
                    );
                }
                let j = y - layout.top;
                if j >= layout.view.height {
                    continue;
                }
                let scroll = e.doc().scroll_px.min(th - 1);
                let at = layout.top * ch + (j * th).saturating_sub(scroll);
                let crop = scroll.saturating_sub(j * th);
                let visible = (th - crop).min((bottom * ch).saturating_sub(at));
                for (x, n, width) in [
                    (left, layout.gutter, cw),
                    (layout.left, layout.view.width, tw),
                    (s.cols - 1, usize::from(layout.vbar), cw),
                ] {
                    self.row(
                        s,
                        y,
                        x,
                        strips::Key {
                            w: width,
                            h: th,
                            caret: caret(y, x, n),
                            ..key
                        },
                        rect(x * cw, at, n * width, visible),
                        crop,
                    );
                }
            } else {
                self.row(s, y, 0, key, rect(0, y * ch, s.cols * cw, ch), 0);
            }
        }
    }
    fn prose(&mut self, e: &Editor, theme: Theme) {
        let Some(v) = super::prose::visible(e) else {
            if !e.config.prose {
                self.fonts.prose = Default::default();
            }
            return;
        };
        for row in super::prose::plan(e, v, theme) {
            self.fonts.missing |= row.missing;
            let dest = rect(row.x, row.y, row.key.metrics.width, row.visible);
            let key = Content::Prose(Box::new(row.key));
            let img = self.cached(&key).unwrap_or_else(|| {
                let Content::Prose(k) = &key else {
                    unreachable!()
                };
                Arc::new(self.fonts.prose.raster(&e.faces, k))
            });
            self.layers.push(Layer {
                key,
                dest,
                offset: (0, row.crop),
                img,
            });
        }
    }
    fn graphics(&mut self, e: &Editor, brush: Option<&crate::picture::retouch::Live>) {
        let layout = e.layout();
        let left = layout.left * CELL.0;
        let top = layout.top * CELL.1;
        let placement = Placement::active(e);
        let sheet = pages::strip(e);
        if let Some(sheet) = sheet {
            for band in &sheet.bands {
                let r = band.src;
                self.layers.push(Layer {
                    key: Content::Band,
                    img: band.image.clone(),
                    dest: rect(left + band.x, top + band.y, r.w, r.h),
                    offset: (r.x, r.y),
                });
            }
        } else if let (Some(p), Some(image)) = (placement, e.overlay_image()) {
            let edit = e.doc().picture.as_deref();
            let overlay = edit.map_or(0, |pic| pic.overlay);
            self.add(
                Content::Picture(p, overlay),
                p.native_rect(),
                (0, 0),
                || p.raster(image, edit, brush),
            );
            if let Some(pic) = edit {
                for (icon, r, x, y) in Sprites::native(e, p, image, pic) {
                    self.add(Content::Sprite(icon), r, (x, y), || icon.image())
                }
            }
        }
        if sheet.is_some() || placement.is_some() {
            let mut budget = layout.view.width * layout.view.height * CELL.0 * CELL.1 * 4;
            for (id, r) in pages::marks(e) {
                let Some(rest) = budget.checked_sub(r.w.saturating_mul(r.h)) else {
                    break;
                };
                budget = rest;
                self.add(
                    Content::Mark(id),
                    rect(r.x + left, r.y + top, r.w, r.h),
                    (0, 0),
                    || {
                        let mut img = strips::empty(1, 1);
                        img.pixels[0] = pages::ink(id);
                        img
                    },
                );
            }
        }
        if let Some(tool) = Tools::active(e, placement)
            && let Some(r) = e.tools_rect()
            && let Some(p) = e.doc().picture.as_ref()
        {
            self.add(Content::Tool(tool), pixels(r), (0, 0), || {
                p.palette_image(r, CELL.0, CELL.1)
            })
        }
        if let Some(p) = super::preview::plan(e)
            && let Some(img) = crate::folder::preview::shown(e).and_then(|v| v.image.as_ref())
        {
            let b = pixels(p.rect);
            let w = b.w.min(img.width);
            let h = b.h.min(img.height);
            self.layers.push(Layer {
                key: Content::Band,
                img: img.clone(),
                dest: rect(b.x + (b.w - w) / 2, b.y + (b.h - h) / 2, w, h),
                offset: (0, 0),
            });
        }
        if e.doc().folder.is_some() {
            for tile in Tiles::default().plan(e).into_iter().filter(|t| t.visible) {
                self.add(Content::Tile(tile), pixels(tile.rect), (0, 0), || {
                    tile.native(e)
                })
            }
        }
    }
    fn popups(&mut self, e: &Editor, base: &Screen) {
        use super::CLEAR;
        let s = super::popup_sheet(e, base);
        for y in 0..s.rows {
            let row = &s.cells[y * s.cols..(y + 1) * s.cols];
            let mut x = 0;
            while x < s.cols {
                if row[x].ch == CLEAR {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < s.cols && row[x].ch != CLEAR {
                    x += 1
                }
                let caret = s
                    .cursor
                    .filter(|&(cy, cx)| e.focused && cy == y && (start..x).contains(&cx))
                    .map(|(_, cx)| (cx - start, s.overwrite));
                let key = strips::Key {
                    role: Role::Menu,
                    theme: s.theme,
                    w: CELL.0,
                    h: CELL.1,
                    caret,
                };
                self.row(&s, y, start, key, pixels(rect(start, y, x - start, 1)), 0);
            }
        }
    }
}

pub struct Surface {
    brush: Option<crate::picture::retouch::Live>,
    base: Screen,
    canvas: Image,
    theme: Theme,
    layers: Vec<Layer>,
    fonts: Strips,
    pub(crate) highlight: Highlight,
}
impl Default for Surface {
    fn default() -> Self {
        Self {
            base: Screen::default(),
            brush: None,
            canvas: strips::empty(0, 0),
            theme: Theme::default(),
            layers: Vec::new(),
            fonts: Strips::default(),
            highlight: Highlight::default(),
        }
    }
}
impl Surface {
    pub(crate) fn needs_glyphs(&self) -> bool {
        self.fonts.missing
    }
    pub fn image(&self) -> &Image {
        &self.canvas
    }
    pub fn frame(&mut self, e: &Editor, size: (usize, usize), expose: bool) -> Vec<Rect> {
        let (w, h) = (size.0.clamp(1, LIMIT.0), size.1.clamp(1, LIMIT.1));
        let all = rect(0, 0, w, h);
        let resized = self.fonts.sync(e) || (self.canvas.width, self.canvas.height) != (w, h);
        if resized {
            self.canvas = strips::empty(w, h);
            self.layers.clear();
        }
        draw_base(e, &mut self.base, &mut self.highlight);
        let popup = e.loading.is_none()
            && e.rows >= 4
            && e.cols >= 8
            && (e.menu.is_some()
                || e.dialog.is_some()
                || e.settings.is_some()
                || e.completion.is_some()
                || e.picker.is_some()
                || e.explorer.modal.is_some());
        let mut frame = Frame {
            old: &self.layers,
            layers: Vec::with_capacity(e.rows + 8),
            fonts: &mut self.fonts,
        };
        frame.cells(e, &self.base, popup && e.completion.is_none());
        if e.rows >= 4 && e.cols >= 8 && e.loading.is_none() {
            frame.prose(e, self.base.theme);
            let doc = e.doc();
            crate::picture::retouch::Live::sync(
                &mut self.brush,
                doc.id,
                doc.image.as_deref().zip(doc.picture.as_deref()),
            );
            frame.graphics(e, self.brush.as_ref());
        }
        if popup {
            frame.popups(e, &self.base);
        }
        let mut damage = Vec::new();
        if resized || self.theme != self.base.theme {
            damage.push(all);
        } else {
            for i in 0..self.layers.len().max(frame.layers.len()) {
                let (before, after) = (self.layers.get(i), frame.layers.get(i));
                if before.zip(after).is_some_and(|(a, b)| a.same(b)) {
                    continue;
                }
                if let Some(part) = before.zip(after).and_then(|(a, b)| a.row_change(b)) {
                    include(&mut damage, all, part);
                    continue;
                }
                if let Some(l) = before {
                    include(&mut damage, all, l.dest)
                }
                if let Some(l) = after {
                    include(&mut damage, all, l.dest)
                }
            }
        }
        self.theme = self.base.theme;
        self.layers = frame.layers;
        for &area in &damage {
            let [r, g, b] = self.theme.rgb(Style::Text).1;
            for y in area.y..area.y + area.h {
                let start = y * w + area.x;
                self.canvas.pixels[start..start + area.w].fill([r, g, b, 255]);
            }
            for l in &self.layers {
                l.blit(&mut self.canvas, area);
            }
        }
        if expose { vec![all] } else { damage }
    }
}
