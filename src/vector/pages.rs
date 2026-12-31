//! Read-only paginated sources share one viewport, caching and selection
//! model. The document reader continues to own reflow, search and export.
use super::{
    Point, Rect, Scene,
    font::Resolver,
    view::{Grid, Surface, View, Zoom},
};
use std::{collections::BTreeMap, sync::Arc};

pub trait Source: Send + Sync {
    fn count(&self) -> usize;
    fn size(&self, page: usize) -> Option<Rect>;
    fn render(
        &self,
        page: usize,
        fonts: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Scene, &'static str>;
    fn name(&self) -> &'static str;
    fn pdf(&self) -> Option<&crate::formats::pdf::Pdf> {
        None
    }
    fn docx(&self) -> Option<&crate::formats::docx::Book> {
        None
    }
    fn automatic(&self) -> bool {
        true
    }
}
impl Source for crate::formats::pdf::Pdf {
    fn count(&self) -> usize {
        self.len()
    }
    fn size(&self, page: usize) -> Option<Rect> {
        self.size(page)
    }
    fn render(
        &self,
        page: usize,
        fonts: &Resolver<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Scene, &'static str> {
        self.render(page, fonts, stop)
    }
    fn name(&self) -> &'static str {
        "PDF"
    }
    fn pdf(&self) -> Option<&Self> {
        Some(self)
    }
}

pub struct Cached {
    pub scene: Arc<Scene>,
    pub cells: Option<Surface>,
    pub pixels: Option<Surface>,
    pub bytes: usize,
}
#[derive(Default)]
pub struct Selection {
    pub text: String,
    pub boxes: Vec<(usize, Rect)>,
}
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    #[default]
    None,
    Pan(Point),
    Box(Point, Point),
    Scrollbar(usize),
}
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub page: usize,
    pub rect: Rect,
}
#[derive(Clone, Copy)]
pub enum Goal {
    Page(usize),
    Line(usize),
}
pub struct Pages {
    pub(crate) automatic: bool,
    pub(crate) retry_prefix: Option<usize>,
    pub goal: Option<Goal>,
    pub reflow_at: Option<usize>,
    pub source: Arc<dyn Source>,
    pub index: usize,
    pub auto: bool,
    pub width: bool,
    pub offset: super::strip::Offset,
    pub sheet: Option<Box<super::strip::Sheet>>,
    pub prefetched: Option<usize>,
    pub(crate) previous_tried: bool,
    pub(crate) failures: BTreeMap<usize, &'static str>,
    pub select: bool,
    pub gesture: Gesture,
    pub hover: bool,
    pub ctrl: bool,
    pub selection: Selection,
    pub pending: Vec<Region>,
    pub cache: BTreeMap<usize, Cached>,
    pub current_bytes: usize,
    pub version: u64,
}
impl Pages {
    pub fn new(
        source: Arc<dyn Source>,
        index: usize,
        auto: bool,
        width: bool,
        select: bool,
    ) -> Self {
        Self {
            goal: None,
            retry_prefix: None,
            automatic: auto,
            reflow_at: None,
            source,
            index,
            auto,
            width,
            offset: Default::default(),
            sheet: None,
            prefetched: None,
            previous_tried: false,
            failures: Default::default(),
            select,
            gesture: Gesture::None,
            hover: false,
            ctrl: false,
            selection: Selection::default(),
            pending: vec![],
            cache: BTreeMap::new(),
            current_bytes: 0,
            version: 0,
        }
    }
    pub(crate) fn reading_page(&self, grid: Grid) -> usize {
        if self.width {
            self.plan(grid, None)
                .current(&*self.source, (grid.h * grid.ch) as f32)
        } else {
            self.index
        }
    }
    pub fn last(&self) -> usize {
        self.source.count().saturating_sub(1)
    }
    pub fn pointer(&self, pannable: bool) -> Option<&'static str> {
        if matches!(self.gesture, Gesture::Pan(_)) {
            return Some("grabbing");
        }
        self.hover.then_some(if self.ctrl && pannable {
            "grab"
        } else if self.select {
            "text"
        } else {
            "crosshair"
        })
    }
    pub fn clear(&mut self) {
        self.selection = Selection::default();
        self.gesture = Gesture::None;
        self.pending.clear();
        self.version = self.version.wrapping_add(1)
    }
    pub fn trim(&mut self) {
        let current = self.index;
        let mut budget = 96 * 1024 * 1024usize;
        self.cache.retain(|&i, item| {
            let cost = item.bytes.saturating_add(
                [&item.cells, &item.pixels]
                    .into_iter()
                    .flatten()
                    .map(|s| s.image.pixels.len() * 4 + s.packed.len())
                    .sum::<usize>(),
            );
            if cost > budget || i.abs_diff(current) > if self.width && i > current { 15 } else { 1 }
            {
                return false;
            }
            budget -= cost;
            true
        });
    }
}
impl View {
    pub fn page_view(pages: Pages, visible: bool, revision: u64) -> Box<Self> {
        let mut v = Self::svg(false);
        v.visible = visible;
        v.revision = revision;
        if pages.width {
            v.reset(Zoom::Width)
        }
        v.pages = Some(Box::new(pages));
        v
    }
    pub fn switch_page(&mut self, next: usize, revision: u64) {
        let Some(p) = self.pages.as_mut() else { return };
        self.revision = revision;
        let next = next.min(p.last());
        if next == p.index {
            return;
        }
        let incoming = p.cache.remove(&next);
        let failure = p.failures.remove(&next);
        p.failures.retain(|i, _| i.abs_diff(next) <= 1);
        if let Some(scene) = self.scene.take()
            && p.current_bytes <= 80 * 1024 * 1024
        {
            p.cache.insert(
                p.index,
                Cached {
                    scene,
                    cells: self.cells.take(),
                    pixels: self.pixels.take(),
                    bytes: p.current_bytes,
                },
            );
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.error = failure;
        self.preview = false;
        self.drawing_warning = None;
        self.refused = None;
        self.cells = None;
        self.pixels = None;
        p.index = next;
        p.offset = Default::default();
        p.prefetched = None;
        p.previous_tried = false;
        p.current_bytes = 0;
        p.clear();
        p.trim();
        if let Some(cached) = incoming {
            p.current_bytes = cached.bytes;
            self.scene = Some(cached.scene);
            self.cells = cached.cells;
            self.pixels = cached.pixels;
            for surface in [&mut self.cells, &mut self.pixels].into_iter().flatten() {
                surface.epoch = self.epoch
            }
        }
        let zoom = if p.width { Zoom::Width } else { Zoom::Fit };
        self.reset(zoom)
    }
    pub fn label_page(&self, pixels: bool, grid: Grid) -> String {
        let Some(p) = self.pages.as_ref() else {
            return self.label();
        };
        let fit = if p.width { "Width " } else { "" };
        let drag = if p.select { "Select" } else { "Zoom" };
        let percent = if p.width {
            p.offset.zoom * 100.
        } else {
            match self.zoom {
                Zoom::Relative(k) => 100. * k,
                _ => 100.,
            }
        };
        let suffix = if p.source.docx().is_some_and(|book| book.pending()) {
            "…"
        } else {
            ""
        };
        let extra = if !pixels { " thumbnail" } else { "" };
        format!(
            "Page {}/{}{suffix} · {fit}{percent:.0}%   {drag}   {}{extra} {}",
            p.reading_page(grid) + 1,
            p.source.count(),
            p.source.name(),
            self.drawing_warning.unwrap_or_default()
        )
    }
    pub fn page_rects(&self, grid: Grid) -> Vec<(usize, Rect)> {
        let Some(p) = &self.pages else { return vec![] };
        if p.width {
            return p.plan(grid, None).visible(&*p.source);
        }
        self.page_rect(grid)
            .map(|r| (p.index, r))
            .into_iter()
            .collect()
    }
    pub fn page_rect(&self, grid: Grid) -> Option<Rect> {
        let target = self.geometry(grid)?.target(true);
        let left = grid.cw * ((grid.w - target.width / grid.cw) / 2);
        let top = grid.ch * ((grid.h - target.height / grid.ch) / 2);
        let mut r = self.scene.as_ref()?.view_box().map(target.transform);
        r.x += left as f32;
        r.y += top as f32;
        Some(r)
    }
    pub fn finish_selection(&mut self) -> Option<usize> {
        let p = self.pages.as_mut()?;
        if p.pending.is_empty() {
            return None;
        }
        let mut sel = Selection::default();
        for region in &p.pending {
            let scene = if region.page == p.index {
                self.scene.as_ref()?
            } else {
                &p.cache.get(&region.page)?.scene
            };
            let (text, rects) = super::selection::text_in(&scene.glyphs, region.rect);
            if !sel.text.is_empty() && !text.is_empty() {
                sel.text.push('\n')
            }
            sel.text += &text;
            sel.boxes
                .extend(rects.into_iter().map(|r| (region.page, r)))
        }
        let n = sel.text.chars().count();
        p.pending.clear();
        p.selection = sel;
        p.version = p.version.wrapping_add(1);
        Some(n)
    }
}
