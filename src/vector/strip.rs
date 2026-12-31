//! A fit-width view is a window onto a column of pages. Keep the top
//! page and the offset *within* that page, so work is independent of the
//! number of pages before it and a resize preserves the reading position.
use super::{
    Image, Matrix, Point, Rect, Scene,
    pages::{Pages, Source},
    view::Grid,
};
use crate::caps::Protocol;
use std::{collections::BTreeMap, sync::Arc};
const ROW: usize = 256;
const COL: usize = 1024;
const MAX_PAGES: usize = 16;
// Equal track space per page, with a fractional position within the page.
// Avoid measuring every preceding page in books with mixed page sizes.
const PAGE_UNITS: usize = 1 << 20;
const MAX_SAMPLES: usize = 4 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offset {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}
impl Default for Offset {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 0.,
            zoom: 1.,
        }
    }
}
impl Offset {
    fn width(self, grid: Grid) -> f32 {
        ((grid.w * grid.cw) as f32 * self.zoom).round().max(1.)
    }
    pub fn shift(mut self, grid: Grid, origin: Point, new: Point, by: f32) -> Self {
        let prev = self.width(grid);
        self.zoom = (self.zoom * by).clamp(0.25, 64.);
        let width = self.width(grid);
        self.x = (self.x + origin.x / prev - new.x / width)
            .clamp(0., (1. - (grid.w * grid.cw) as f32 / width).max(0.));
        self.y += origin.y / prev - new.y / width;
        self
    }
    /// Move across page boundaries without adding up the whole document.
    pub fn normalized(self, p: &Pages, grid: Grid) -> (usize, Self) {
        self.normalized_from(p, grid, p.index)
    }
    fn normalized_from(self, p: &Pages, grid: Grid, page: usize) -> (usize, Self) {
        self.normalized_in(p, grid, page, (grid.h * grid.ch) as f32)
    }
    fn normalized_in(mut self, p: &Pages, grid: Grid, mut page: usize, view: f32) -> (usize, Self) {
        let width = self.width(grid);
        let step = |page| height(&*p.source, page, width) + grid.ch as f32;
        let mut y = (self.y * width).round();
        for _ in 0..MAX_PAGES {
            if y < 0. && page > 0 {
                page -= 1;
                y += step(page)
            } else if page < p.last() && y >= step(page) {
                y -= step(page);
                page += 1
            } else {
                break;
            }
        }
        let mut extent = step(page) - grid.ch as f32;
        let mut end = page;
        while end < p.last() && extent < view + y && end - page < MAX_PAGES {
            end += 1;
            extent += step(end)
        }
        if end == p.last() && extent < view + y {
            y = extent - view;
            while y < 0. && page > 0 && end - page < MAX_PAGES - 1 {
                page -= 1;
                y += step(page)
            }
        }
        self.y = y.clamp(0., step(page)) / width;
        (page, self)
    }

    pub(crate) fn scroll_extent(self, p: &Pages, grid: Grid) -> (usize, usize, usize) {
        if p.source.count() == 0 {
            return (0, 0, 0);
        }
        let w = self.width(grid);
        let position = |page: usize, y: f32| {
            let step = height(&*p.source, page, w) + grid.ch as f32;
            let within = (y * w).round().clamp(0., step) / step;
            page.saturating_mul(PAGE_UNITS)
                .saturating_add((within * PAGE_UNITS as f32).round() as usize)
        };
        let total = p.source.count().saturating_mul(PAGE_UNITS);
        let last = p.last();
        let bottom = Self {
            y: height(&*p.source, last, w) / w,
            ..self
        };
        let (end, offset) = bottom.normalized_from(p, grid, last);
        let max = position(end, offset.y).min(total - 1);
        (total - max, total, position(p.index, self.y).min(max))
    }

    pub(crate) fn scroll_to(mut self, p: &Pages, grid: Grid, target: usize) -> (usize, Self) {
        let page = (target / PAGE_UNITS).min(p.last());
        let w = self.width(grid);
        let step = height(&*p.source, page, w) + grid.ch as f32;
        self.y = ((target % PAGE_UNITS) as f32 * step / PAGE_UNITS as f32).round() / w;
        self.normalized_from(p, grid, page)
    }
}
fn height(source: &dyn Source, page: usize, width: f32) -> f32 {
    let scale = source.size(page).map_or(1., |r| r.h / r.w.max(0.01));
    (scale * width).round().clamp(1., 16_000_000.)
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    pub grid: Grid,
    pub protocol: Option<Protocol>,
    pub offset: Offset,
    pub page: usize,
}
impl Plan {
    pub fn visible(self, source: &dyn Source) -> Vec<(usize, Rect)> {
        self.visible_in(source, (self.grid.h * self.grid.ch) as f32)
    }
    /// Keep the scroll anchor independent of the page used by the
    /// status line and page commands. Prefer the first page on ties.
    pub(crate) fn current(self, source: &dyn Source, limit: f32) -> usize {
        let mut best = (self.page, 0.);
        for (page, r) in self.visible_in(source, limit) {
            let shown = r.bottom().min(limit) - r.y.max(0.);
            if shown > best.1 {
                best = (page, shown);
            }
        }
        best.0
    }
    fn visible_in(self, source: &dyn Source, limit: f32) -> Vec<(usize, Rect)> {
        let mut pages = vec![];
        let width = self.offset.width(self.grid);
        let x = if width < (self.grid.w * self.grid.cw) as f32 {
            ((self.grid.w * self.grid.cw) as f32 - width) * 0.5
        } else {
            -(self.offset.x * width).round()
        };
        let mut y = -(self.offset.y * width).round();
        for page in (self.page..source.count()).take(MAX_PAGES) {
            let h = height(source, page, width);
            if y >= limit {
                break;
            }
            pages.push((page, Rect::new(x, y, width, h)));
            y += h + self.grid.ch as f32;
        }
        pages
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct Key {
    page: usize,
    width: usize,
    x: usize,
    y: usize,
}
#[derive(Clone, Debug)]
pub struct Band {
    pub(crate) packed: crate::formats::deflate::Packed,
    pub key: Key,
    pub image: Arc<Image>,
    pub x: usize,
    pub y: usize,
    pub src: crate::dialog::Rect,
}
pub struct Sheet {
    pub plan: Plan,
    pub bands: Vec<Band>,
    #[cfg(test)]
    pub(crate) rendered: Vec<(Key, usize, usize)>,
    pub cells: Image,
    /// Sixel or a large Kitty viewport that needs a scaled placement.
    pub composite: Option<Image>,
    pub(crate) packed: crate::formats::deflate::Packed,
    pub serial: u64,
}
pub struct Job {
    pub plan: Plan,
    pub source: Arc<dyn Source>,
    pub scenes: BTreeMap<usize, (Arc<Scene>, usize)>,
    pub reuse: Vec<Band>,
}
pub struct ResultSheet {
    pub sheet: Sheet,
    pub scenes: BTreeMap<usize, (Arc<Scene>, usize)>,
    pub partial: bool,
}
pub(crate) const DESK: super::Pixel = [47, 49, 54, 255];
impl Job {
    pub fn paint(
        self,
        fonts: &super::font::Resolver<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<ResultSheet, &'static str> {
        self.paint_with_desk(fonts, stop, Some(DESK))
    }
    pub(crate) fn paint_with_desk(
        self,
        fonts: &super::font::Resolver<'_>,
        stop: &dyn Fn() -> bool,
        desk: Option<super::Pixel>,
    ) -> Result<ResultSheet, &'static str> {
        self.paint_pages(|source, page| source.render(page, fonts, stop), stop, desk)
    }
    pub(crate) fn paint_pages(
        mut self,
        render: impl Fn(&dyn Source, usize) -> Result<Scene, &'static str>,
        stop: &dyn Fn() -> bool,
        desk: Option<super::Pixel>,
    ) -> Result<ResultSheet, &'static str> {
        let plan = self.plan;
        let Grid { w, h, cw, ch } = plan.grid;
        if w == 0 || h == 0 || cw == 0 || ch == 0 || w > MAX_SAMPLES / 2 / h {
            return Err("Page view too large");
        }
        let device = (w.saturating_mul(cw), h.saturating_mul(ch));
        let (width, height) = match plan.protocol {
            None => (w, 2 * h),
            Some(Protocol::Sixel) => device,
            Some(Protocol::Kitty) => {
                crate::formats::image::fit_samples(device.0, device.1, crate::caps::STILL_PIXELS)
            }
        };
        // Kitty's reusable bands are placed at exact device offsets. When
        // the viewport is larger than the upload budget, scale once into
        // one contiguous placement so no seam can open between bands.
        let tiled = plan.protocol == Some(Protocol::Kitty) && (width, height) == device;
        if !crate::formats::image::fits_pixels(MAX_SAMPLES, width, height) {
            return Err("Page view too large");
        }
        let mut surface = super::raster::try_blank(width, height, desk.unwrap_or([0; 4]))?;
        let mut bands = vec![];
        #[cfg(test)]
        let mut rendered = vec![];
        let mut partial = false;
        let mut retained = 0usize;
        let screen = Rect::new(0., 0., width as f32, height as f32);
        let mut samples = 0;
        for (page, r) in plan.visible(&*self.source) {
            if stop() {
                return Err("Cancelled");
            }
            let (scene, bytes) = match self.scenes.get(&page) {
                Some(c) => c.clone(),
                None => {
                    let s = render(self.source.as_ref(), page)?;
                    let cost = s.retained_bytes();
                    (Arc::new(s), cost)
                }
            };
            retained = retained.saturating_add(bytes);
            let mut r = r.map(Matrix::scale(
                width as f32 / device.0 as f32,
                height as f32 / device.1 as f32,
            ));
            if plan.protocol.is_none() {
                // Round at half-block resolution instead of doubling an
                // already rounded device-pixel dimension.
                r.h = super::strip::height(&*self.source, page, r.w * cw as f32 * 2. / ch as f32);
            }
            let clip = r.intersection(screen);
            if clip.h <= 0. || clip.w <= 0. {
                continue;
            }
            if page != plan.page && retained > 96 * 1024 * 1024 {
                partial = true;
                let left = clip.x.round() as usize;
                let right = (clip.right().round() as usize).min(width);
                for y in clip.y.round() as usize..(clip.bottom().round() as usize).min(height) {
                    surface.pixels[y * width + left..y * width + right].fill([238, 238, 236, 255]);
                }
                continue;
            }
            self.scenes.insert(page, (scene.clone(), bytes));
            let offset_x = r.x.round() as i32;
            let offset_y = r.y.round() as i32;
            let x0 = (-offset_x).max(0) as usize;
            let y0 = (-offset_y).max(0) as usize;
            let rw = r.w.round().max(1.) as usize;
            let rh = r.h.round().max(1.) as usize;
            let m = scene
                .view_box()
                .fit(Rect::new(0., 0., rw as f32, rh as f32), "none");
            let whole =
                plan.protocol.is_none() && rw <= width && rh <= 65536 && rw <= 1_200_000 / rh;
            let (bw, bh) = if tiled {
                (COL, ROW)
            } else if whole {
                (rw, rh)
            } else {
                (width, height)
            };
            let (start_x, start_y) = if tiled || whole {
                (x0 / bw * bw, y0 / bh * bh)
            } else {
                (x0, y0)
            };
            let last_x = rw.min(x0 + width.saturating_sub(offset_x.max(0) as usize));
            let last_y = rh.min(y0 + (height.saturating_sub(offset_y.max(0) as usize)));
            for ty in (start_y..last_y).step_by(bh) {
                for tx in (start_x..last_x).step_by(bw) {
                    let tw = bw.min(rw - tx);
                    let th = bh.min(rh - ty);
                    samples += tw * th;
                    if stop() {
                        return Err("Cancelled");
                    }
                    if samples > 12 * 1024 * 1024 {
                        return Err("Page tile limit");
                    }
                    let key = Key {
                        page,
                        width: rw,
                        x: tx,
                        y: ty,
                    };
                    #[cfg(test)]
                    rendered.push((key, tw, th));
                    let (image, packed) =
                        if tiled && let Some(hit) = self.reuse.iter().find(|b| b.key == key) {
                            (hit.image.clone(), hit.packed.clone())
                        } else {
                            let t = Matrix::translate(-(tx as f32), -(ty as f32)) * m;
                            let output = super::render(&scene, tw, th, t, [255; 4], stop)?;
                            partial |= output.exhausted || output.skipped != 0;
                            (Arc::new(output.image), Default::default())
                        };
                    let sx = x0.saturating_sub(tx);
                    let sy = y0.saturating_sub(ty);
                    let x = (tx as i32 + offset_x).max(0) as usize;
                    let y = (ty as i32 + offset_y).max(0) as usize;
                    if x >= width || y >= height || sx >= tw || sy >= th {
                        continue;
                    }
                    let sw = (tw - sx).min(width - x);
                    let sh = (th - sy).min(height - y);
                    for row in 0..sh {
                        surface.pixels[(y + row) * width + x..][..sw]
                            .copy_from_slice(&image.pixels[(row + sy) * tw + sx..][..sw])
                    }
                    if tiled {
                        bands.push(Band {
                            packed,
                            key,
                            image,
                            x,
                            y,
                            src: crate::dialog::Rect {
                                x: sx,
                                y: sy,
                                w: sw,
                                h: sh,
                            },
                        })
                    }
                }
            }
        }
        // Cache a cell-sized copy for terminals without graphics and for
        // menus that have to occlude the pixel layer.
        let (cells, composite) = if plan.protocol.is_some() {
            let mut cells = super::raster::try_blank(w, h * 2, [0; 4])?;
            let source = crate::dialog::Rect {
                x: 0,
                y: 0,
                w: width,
                h: height,
            };
            for y in 0..2 * h {
                if stop() {
                    return Err("Cancelled");
                }
                for x in 0..w {
                    cells.pixels[y * w + x] = surface.sample_box(source, x, y, w, 2 * h)
                }
            }
            (cells, (!tiled).then_some(surface))
        } else {
            (surface, None)
        };
        Ok(ResultSheet {
            sheet: Sheet {
                plan,
                bands,
                #[cfg(test)]
                rendered,
                cells,
                composite,
                packed: Default::default(),
                serial: 0,
            },
            scenes: self.scenes,
            partial,
        })
    }
}
impl Pages {
    pub fn plan(&self, grid: Grid, protocol: Option<Protocol>) -> Plan {
        Plan {
            grid,
            protocol,
            page: self.index,
            offset: self.offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::{Node, PageGlyph, Path, font};
    struct Synthetic;
    impl Source for Synthetic {
        fn count(&self) -> usize {
            2000
        }
        fn size(&self, page: usize) -> Option<Rect> {
            Some(Rect::new(
                0.,
                0.,
                100.,
                if page.is_multiple_of(2) { 200. } else { 60. },
            ))
        }
        fn name(&self) -> &'static str {
            "Test"
        }
        fn render(
            &self,
            i: usize,
            _: &font::Resolver<'_>,
            _: &dyn Fn() -> bool,
        ) -> Result<Scene, &'static str> {
            let r = self.size(i).unwrap();
            let mut s = Scene::new(
                r.w,
                r.h,
                vec![Node::fill(Path::rect(r), [i as u8, 40, 64, 255])],
            );
            s.glyphs = vec![PageGlyph {
                style: Default::default(),
                axis: Point::new(20., 0.),
                baseline: 16.,
                bounds: Rect::new(0., 0., 100., 20.),
                text: format!("Page {}", i + 1).into(),
            }]
            .into();
            Ok(s)
        }
    }
    fn grid() -> Grid {
        Grid {
            w: 100,
            h: 25,
            cw: 8,
            ch: 16,
        }
    }
    fn paint(p: &Pages, protocol: Option<Protocol>, reuse: Vec<Band>) -> ResultSheet {
        Job {
            plan: p.plan(grid(), protocol),
            source: p.source.clone(),
            scenes: BTreeMap::new(),
            reuse,
        }
        .paint(&|_, _, _| None, &|| false)
        .unwrap()
    }
    #[test]
    fn scrollbar_tracks_fractional_pages_and_clamps_to_the_viewport() {
        let mut p = Pages::new(Arc::new(Synthetic), 0, false, true, false);
        let grid = grid();
        let (shown, total, first) = p.offset.scroll_extent(&p, grid);
        assert_eq!(first, 0);
        assert!(shown > 0 && shown < PAGE_UNITS);
        let last = total - shown;
        // The final page is 480 pixels high. Only its last 80 pixels
        // can pass the top of a 400 pixel viewport.
        let (page, offset) = p.offset.scroll_to(&p, grid, last);
        assert_eq!(page, 1999);
        assert_eq!(offset.y, 0.1);
        for (index, pos) in [(0, 0.54), (1, 0.2), (42, 1.99), (719, 0.46), (1999, 0.1)] {
            p.index = index;
            p.offset.y = pos;
            let (visible, span, top) = p.offset.scroll_extent(&p, grid);
            assert_eq!((visible, span), (shown, total));
            let (back, offset) = p.offset.scroll_to(&p, grid, top);
            assert_eq!(back, index);
            assert!((offset.y - pos).abs() < 0.001);
        }
        // A taller window shows the end of the book and part of the
        // preceding page. The final thumb position must reflect that.
        let tall = Grid { h: 64, ..grid };
        let (visible, span, _) = p.offset.scroll_extent(&p, tall);
        let (page, offset) = p.offset.scroll_to(&p, tall, span - visible);
        assert_eq!(page, 1998);
        assert_eq!((offset.y * 800.).round(), 1072.);
    }

    #[test]
    fn a_scrollbar_drag_can_cross_thousands_of_pages_without_losing_zoom() {
        use crate::{
            editor::Editor,
            input::{Button, Key, Mouse},
            vector::view::View,
        };
        let mut e = Editor::new(24, 80, Default::default());
        let mut p = Pages::new(Arc::new(Synthetic), 0, false, true, false);
        p.offset.zoom = 2.;
        p.offset.x = 0.2;
        e.doc_mut().vector = Some(View::page_view(p, true, 0));
        let l = e.layout();
        let mouse = |x, y, drag| {
            Key::Mouse(Mouse {
                x,
                y,
                drag,
                pressed: true,
                button: Button::Left,
                mods: Default::default(),
                clicks: 1,
            })
        };
        e.update(mouse(l.cols - 1, l.top, false));
        e.update(mouse(0, l.rows - 1, true));
        let p = e.doc().pages().unwrap();
        assert_eq!(p.index, 1999);
        assert!(p.offset.y > 0.);
        assert_eq!((p.offset.zoom, p.offset.x), (2., 0.2));
        e.update(mouse(2, 0, true));
        let p = e.doc().pages().unwrap();
        assert_eq!((p.index, p.offset.y), (0, 0.));
        assert!(e.menu.is_none());
    }

    #[test]
    fn page_offsets_clamp_without_scanning_far_away_pages() {
        let mut p = Pages::new(Arc::new(Synthetic), 0, false, true, false);
        let grid = grid();
        let shift = |p: &Pages, n| {
            p.offset
                .shift(grid, Point::new(0., n), Point::default(), 1.)
                .normalized(p, grid)
        };
        assert_eq!(shift(&p, -100.), (0, Offset::default()));
        (p.index, p.offset) = shift(&p, 1632.);
        assert_eq!(p.index, 1);
        assert_eq!(p.offset.y, 0.02);
        assert_eq!(shift(&p, -32.).0, 0);
        p.index = 1999;
        assert_eq!(shift(&p, 900.).1.y, 0.1);
        let zoom = p.offset.shift(grid, grid.center(), grid.center(), 2.);
        assert_eq!(zoom.x, 0.25);
        let v = zoom.shift(grid, grid.center(), grid.center(), 0.5);
        assert!((v.y - p.offset.y).abs() < 1e-5);
        assert_eq!(v.x, 0.);
    }
    #[test]
    fn scrolling_reuses_bands_and_cells_and_sixel_agree_across_page_gap() {
        let mut p = Pages::new(Arc::new(Synthetic), 99, false, true, false);
        let first = paint(&p, Some(Protocol::Kitty), vec![]);
        p.offset.y = 0.24;
        let moved = paint(&p, Some(Protocol::Kitty), first.sheet.bands.clone());
        assert!(Arc::ptr_eq(
            &first.sheet.bands[0].image,
            &moved.sheet.bands[0].image
        ));
        assert_eq!(moved.scenes.len(), 2);
        let sixel = paint(&p, Some(Protocol::Sixel), vec![]);
        let cells = paint(&p, None, vec![]);
        assert_eq!(moved.sheet.cells.pixels, cells.sheet.cells.pixels);
        assert_eq!(sixel.sheet.cells.pixels, cells.sheet.cells.pixels);
        let rows = &cells.sheet.cells.pixels;
        assert_eq!(rows[35 * 100][0], 99);
        assert_eq!(rows[36 * 100][0], 47);
        assert_eq!(rows[38 * 100][0], 100);
        let mut v = super::super::view::View::page_view(p, true, 0);
        let p = v.pages.as_mut().unwrap();
        for (page, (scene, bytes)) in moved.scenes {
            if page == 99 {
                v.scene = Some(scene)
            } else {
                p.cache.insert(
                    page,
                    super::super::pages::Cached {
                        scene,
                        bytes,
                        pixels: None,
                        cells: None,
                    },
                );
            }
            p.pending.push(super::super::pages::Region {
                page,
                rect: p.source.size(page).unwrap(),
            })
        }
        assert!(v.finish_selection().is_some());
        assert_eq!(
            v.pages.as_ref().unwrap().selection.text,
            "Page 100\nPage 101"
        );
        v.switch_page(110, 1);
        assert!(v.pages.as_ref().unwrap().cache.is_empty());
    }
    #[test]
    fn large_kitty_sheet_scales_the_raster_and_keeps_page_coordinates() {
        let p = Pages::new(Arc::new(Synthetic), 99, false, true, false);
        let grid = Grid {
            w: 380,
            h: 95,
            cw: 10,
            ch: 22,
        };
        let sheet = Job {
            plan: p.plan(grid, Some(Protocol::Kitty)),
            source: p.source.clone(),
            scenes: BTreeMap::new(),
            reuse: vec![],
        }
        .paint(&|_, _, _| None, &|| false)
        .unwrap()
        .sheet;
        let first = sheet.plan.visible(&*p.source)[0].1;
        assert_eq!((first.w, first.h), (3800., 2280.));
        assert_eq!(sheet.cells.pixels.len(), 380 * 190);
        assert!(sheet.bands.is_empty());
        let image = sheet.composite.unwrap();
        assert!(image.pixels.len() <= crate::caps::STILL_PIXELS);
        assert!(image.width < 3800 && image.height < 2090);
        let color = [99, 40, 64, 255];
        assert_eq!(
            image.pixels[image.width * (image.height - 1) + image.width / 2],
            color
        );
        assert_eq!(sheet.cells.pixels[189 * 380 + 200], color);
    }
    #[test]
    fn deep_zoom_only_allocates_visible_tiles_and_cancellation_prevents_work() {
        let mut p = Pages::new(Arc::new(Synthetic), 0, false, true, false);
        p.offset.zoom = 64.;
        p.offset.y = 0.75;
        p.offset.x = 0.5;
        let sheet = paint(&p, Some(Protocol::Kitty), vec![]).sheet;
        assert!(sheet.bands.len() <= 6);
        assert_eq!(sheet.cells.pixels.len(), 5000);
        let job = Job {
            plan: sheet.plan,
            source: p.source.clone(),
            scenes: BTreeMap::new(),
            reuse: vec![],
        };
        assert_eq!(
            job.paint(&|_, _, _| None, &|| true).err(),
            Some("Cancelled")
        );
    }
}

#[cfg(test)]
#[path = "../../tests/original/page_geometry.rs"]
pub(crate) mod original_page_geometry;
