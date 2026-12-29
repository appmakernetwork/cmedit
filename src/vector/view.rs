//! Device-independent viewport. Retain only the source scene and the most
//! recent cell and pixel surfaces. A zoom changes the crop, never the area
//! allocated for the full document.
use super::{Matrix, Point, Scene};
use crate::formats::image::{Image, Mode};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Zoom {
    Fit,
    Width,
    Actual,
    Relative(f32),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub width: usize,
    pub height: usize,
    pub transform: Matrix,
    pub pixels: bool,
}
impl Target {
    /// Allocate and render only the transmitted pixels. Keep the logical
    /// target unchanged for pointer projection, selection and page caching.
    pub(crate) fn sampled(self, limit: usize) -> Self {
        if !self.pixels {
            return self;
        }
        let (width, height) = crate::formats::image::fit_samples(self.width, self.height, limit);
        if (width, height) == (self.width, self.height) {
            return self;
        }
        Self {
            width,
            height,
            transform: Matrix::scale(
                width as f32 / self.width as f32,
                height as f32 / self.height as f32,
            ) * self.transform,
            ..self
        }
    }
}

impl Scene {
    /// Integer coordinates for viewport navigation. Preserve detail on
    /// tiny SVGs and leave the source transform in its original units.
    pub fn logical_size(&self) -> (usize, usize) {
        const SIDE: usize = 1 << 24;
        let long = self.width.max(self.height) as f64;
        let axis =
            |x: f32| ((x as f64 / long * SIDE as f64).round_ties_even() as usize).clamp(1, SIDE);
        (axis(self.width), axis(self.height))
    }
}

pub struct Surface {
    pub(crate) packed: crate::formats::deflate::Packed,
    pub target: Target,
    pub serial: u64,
    pub epoch: u64,
    pub image: Image,
}
pub struct View {
    pub pages: Option<Box<super::pages::Pages>>,
    pub visible: bool,
    pub compressed: bool,
    pub epoch: u64,
    pub revision: u64,
    pub(crate) reloads: u64,
    pub scene: Option<Arc<Scene>>,
    pub error: Option<&'static str>,
    pub(crate) drawing_warning: Option<&'static str>,
    pub(crate) waiting_fonts: bool,
    pub(crate) scene_bytes: usize,
    pub(crate) preview: bool,
    pub cells: Option<Surface>,
    pub pixels: Option<Surface>,
    pub refused: Option<Target>,
    pub mode: Mode,
    pub zoom: Zoom,
    pub focus: Point,
    pub drag: Option<(usize, usize)>,
}
impl View {
    pub fn svg(compressed: bool) -> Box<Self> {
        Box::new(Self {
            visible: true,
            pages: None,
            compressed,
            epoch: 0,
            revision: 0,
            reloads: 0,
            scene: None,
            error: None,
            drawing_warning: None,
            waiting_fonts: false,
            scene_bytes: 0,
            preview: false,
            cells: None,
            pixels: None,
            refused: None,
            mode: Mode::Auto,
            zoom: Zoom::Fit,
            focus: Point::new(0.5, 0.5),
            drag: None,
        })
    }
    /// A transparent one-pixel source keeps the pre-parse frame well
    /// defined without manufacturing a cache entry or a target size.
    pub fn cell_image(&self) -> Option<&Image> {
        static EMPTY: std::sync::OnceLock<Image> = std::sync::OnceLock::new();
        if let Some(cell) = &self.cells {
            return Some(&cell.image);
        }
        (self.visible && self.pages.is_none() && self.scene.is_none() && self.error.is_none())
            .then(|| EMPTY.get_or_init(|| Image::new(1, 1, "SVG").unwrap()))
    }

    pub fn invalidate(&mut self, revision: u64) {
        self.epoch = self.epoch.wrapping_add(1);
        self.revision = revision;
        self.scene = None;
        self.drawing_warning = None;
        self.waiting_fonts = false;
        self.scene_bytes = 0;
        self.preview = false;
        self.cells = None;
        self.pixels = None;
        self.refused = None;
        self.error = None
    }
    /// Offer a bounded cell preview immediately for small drawings.
    /// Never expand a dash pattern, filter, font or image in the UI loop.
    pub(crate) fn quick_cells(&mut self, grid: Grid, serial: &mut u64) {
        use super::{Brush, Kind, Node};
        fn simple(nodes: &[Node], left: &mut usize, depth: u8) -> bool {
            depth < 24
                && nodes.iter().all(|n| {
                    if *left == 0 {
                        return false;
                    }
                    *left -= 1;
                    let path = match &n.op {
                        Kind::Group(g) if g.mask.is_none() && g.filters.is_empty() => {
                            return g.clip.as_ref().is_none_or(|c| simple(c, left, depth + 1))
                                && simple(&g.children, left, depth + 1);
                        }
                        Kind::Fill(path, Brush::Solid(_), _) => path,
                        Kind::Stroke(path, Brush::Solid(_), pen) if pen.dash.is_empty() => path,
                        _ => return false,
                    };
                    if path.0.len() > *left {
                        return false;
                    }
                    *left -= path.0.len();
                    true
                })
        }
        if self.pages.as_ref().is_some_and(|p| p.width) || grid.w == 0 || grid.h == 0 {
            return;
        }
        let Some(scene) = &self.scene else {
            return;
        };
        let Some(g) = self.geometry(grid) else {
            return;
        };
        let target = g.target(false);
        if target.width.saturating_mul(target.height) > 32_768
            || self
                .cells
                .as_ref()
                .is_some_and(|s| s.epoch == self.epoch && s.target == target)
            || !simple(
                &scene.nodes,
                &mut if self.pages.is_some() {
                    100_000
                } else {
                    20_000
                },
                0,
            )
        {
            return;
        }
        let Ok(mut result) = super::render_limited(
            scene,
            target.width,
            target.height,
            target.transform,
            [0; 4],
            &|| false,
            600_000,
        ) else {
            return;
        };
        result.image.mode = self.mode;
        // A document preview may need a full text or image pass.
        self.preview = result.exhausted || self.pages.is_some();
        if !self.preview {
            *serial = serial.wrapping_add(1);
        }
        self.cells = Some(Surface {
            target,
            image: result.image,
            serial: *serial,
            epoch: self.epoch,
            packed: crate::formats::deflate::Packed::Untried,
        });
    }
    pub fn reset(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        self.focus = Point::new(0.5, if zoom == Zoom::Width { 0. } else { 0.5 });
        self.drag = None
    }
    pub fn label(&self) -> String {
        let Some(s) = self.scene.as_ref() else {
            return "SVG loading… ".into();
        };
        let z = match self.zoom {
            Zoom::Fit => "Fit".into(),
            Zoom::Width => "Width".into(),
            Zoom::Actual => "1:1".into(),
            Zoom::Relative(k) => format!("Zoom {:.0}%", k * 100.),
        };
        format!("SVG {:.0}×{:.0}   {z} ", s.width, s.height)
    }
    pub fn geometry(&self, grid: Grid) -> Option<Geometry> {
        let scene = self.scene.as_ref()?;
        let full = Point::new(scene.width, scene.height);
        let viewport = Point::new((grid.w * grid.cw) as f32, (grid.h * grid.ch) as f32);
        let width = viewport.x / full.x;
        let fit = width.min(viewport.y / full.y);
        let scale = match self.zoom {
            Zoom::Fit => fit,
            Zoom::Width => width,
            Zoom::Actual => 1.,
            Zoom::Relative(k) => fit * k,
        }
        .min(fit * 256.);
        if !scale.is_finite() || scale <= 0. {
            return None;
        }
        let size = full * scale;
        let edge = |center: f32, content: f32, screen: f32| {
            if content <= screen {
                (content - screen) * 0.5
            } else {
                (center * content - screen * 0.5).clamp(0., content - screen)
            }
        };
        let left = edge(self.focus.x, size.x, viewport.x);
        let top = edge(self.focus.y, size.y, viewport.y);
        Some(Geometry {
            grid,
            scale,
            fit,
            size,
            left,
            top,
        })
    }
    pub fn zoom_at(&mut self, grid: Grid, k: f32, anchor: Point) {
        let Some(g) = self.geometry(grid) else { return };
        let old = Point::new(
            (g.left + anchor.x) / g.size.x,
            (g.top + anchor.y) / g.size.y,
        );
        let factor = (k * g.scale / g.fit).clamp(1. / 32., 256.);
        self.zoom = if (factor - 1.).abs() < 1e-5 {
            Zoom::Fit
        } else {
            Zoom::Relative(factor)
        };
        let Some(next) = self.geometry(grid) else {
            return;
        };
        let center = grid.center();
        self.focus = Point::new(
            old.x + (center.x - anchor.x) / next.size.x,
            old.y + (center.y - anchor.y) / next.size.y,
        );
        self.pan(grid, 0., 0.)
    }
    pub fn pan(&mut self, grid: Grid, dx: f32, dy: f32) {
        let Some(g) = self.geometry(grid) else { return };
        let c = grid.center();
        let shift = |start: f32, mid: f32, size: f32, delta: f32| {
            if size <= 2. * mid {
                0.5
            } else {
                ((start + delta).clamp(0., size - 2. * mid) + mid) / size
            }
        };
        let mut x = shift(g.left, c.x, g.size.x, dx * grid.cw as f32);
        let mut y = shift(g.top, c.y, g.size.y, dy * grid.ch as f32);
        // Snap a movable SVG axis to the same virtual coordinates at
        // every zoom. Never turn a fixed or centred axis into a crop.
        if self.pages.is_none()
            && let Some(scene) = &self.scene
        {
            let (w, h) = scene.logical_size();
            let quantize = |x: f32, n: usize| (x * n as f32).round_ties_even() / n as f32;
            if g.size.x > 2. * c.x && w > 1 {
                x = quantize(x, w);
            }
            if g.size.y > 2. * c.y && h > 1 {
                y = quantize(y, h);
            }
        }
        self.focus = Point::new(x, y);
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub cw: usize,
    pub ch: usize,
}
impl Grid {
    pub fn center(self) -> Point {
        Point::new(
            (self.w * self.cw) as f32 * 0.5,
            (self.h * self.ch) as f32 * 0.5,
        )
    }
}
pub struct Geometry {
    grid: Grid,
    fit: f32,
    scale: f32,
    size: Point,
    left: f32,
    top: f32,
}
impl Geometry {
    #[cfg(test)]
    pub(crate) fn viewport(&self) -> (Point, Point) {
        (Point::new(self.left, self.top), self.size)
    }

    pub fn target(&self, pixels: bool) -> Target {
        let Grid { w, h, cw, ch } = self.grid;
        let (nx, ny) = if pixels { (cw, ch) } else { (1, 2) };
        // Gfx.gfxFit rounds the physical dimensions to the nearest
        // terminal cell. Map the entire visible crop to that rectangle,
        // including its last row and column when the dimensions round down.
        let cols = ((self.size.x / cw as f32).round_ties_even() as usize).clamp(1, w);
        let rows = ((self.size.y / ch as f32).round_ties_even() as usize).clamp(1, h);
        let visible_w = self.size.x.min((w * cw) as f32);
        let visible_h = self.size.y.min((h * ch) as f32);
        Target {
            width: cols * nx,
            height: rows * ny,
            pixels,
            transform: Matrix::scale(
                (cols * nx) as f32 / visible_w,
                (rows * ny) as f32 / visible_h,
            ) * Matrix::translate(-self.left.max(0.), -self.top.max(0.))
                * Matrix::scale(self.scale, self.scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_uses_nearest_cell_and_the_full_source_rectangle() {
        let grid = Grid {
            w: 119,
            h: 37,
            cw: 8,
            ch: 16,
        };
        let mut v = View::svg(false);
        v.scene = Some(Arc::new(Scene::new(612., 792., vec![])));
        let g = v.geometry(grid).unwrap();
        for (pixels, w, h) in [(true, 456, 592), (false, 57, 74)] {
            let t = g.target(pixels);
            assert_eq!((t.width, t.height), (w, h));
            let edge = t.transform.map(Point::new(612., 792.));
            assert!((edge - Point::new(w as f32, h as f32)).length() < 0.001);
        }
    }
    #[test]
    fn zoom_changes_crop_keeps_anchor_and_work_bounded() {
        let grid = Grid {
            w: 80,
            h: 25,
            cw: 8,
            ch: 16,
        };
        let mut v = View::svg(false);
        v.scene = Some(Arc::new(Scene::new(64., 40., vec![])));
        let anchor = Point::new(290., 120.);
        let before = v
            .geometry(grid)
            .unwrap()
            .target(true)
            .transform
            .inverse()
            .unwrap()
            .map(anchor);
        for _ in 0..32 {
            v.zoom_at(grid, 1.25, anchor)
        }
        let after = v.geometry(grid).unwrap().target(true);
        assert_eq!((after.width, after.height), (640, 400));
        assert_eq!(v.zoom, Zoom::Relative(256.));
        assert!((before - after.transform.inverse().unwrap().map(anchor)).length() < 1e-3);
        v.pan(grid, 1e6, 1e6);
        let g = v.geometry(grid).unwrap();
        assert_eq!(g.top, g.size.y - 400.);
        assert_eq!(g.left, g.size.x - 640.);
        assert_eq!(g.target(false).height, 50);
    }
}
