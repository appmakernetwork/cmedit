//! One cancellable queue for displaying the active document. A parse
//! belongs to a tab, revision and reload epoch. A raster also belongs to a
//! specific viewport. Publish the cheap cell fallback before requesting
//! a high resolution overlay.
use crate::{
    editor::Editor,
    formats::{deflate::Packed, image::Mode, svg},
    jobs::{Cancellation, Worker},
    vector::{
        self, Scene,
        pages::Cached,
        strip,
        view::{Surface, Target},
    },
};
use std::{
    io::Read,
    path::{Component, Path},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    doc: u64,
    revision: u64,
    epoch: u64,
    raster: Option<Target>,
    strip: Option<strip::Plan>,
    ahead: Option<usize>,
    fonts: bool,
}
enum Product {
    Scene(Scene, usize),
    Strip(Box<strip::ResultSheet>),
    Ahead(Box<Cached>),
    Surface(vector::Output, Packed),
}
#[derive(Default)]
pub(super) struct Driver {
    active: Option<Request>,
    pagination: super::pagination::Pagination,
    jobs: Worker<Result<Product, &'static str>>,
    serial: u64,
    last_doc: Option<usize>,
}
fn asset(dir: &Path, name: &str, stop: &Cancellation) -> Option<Vec<u8>> {
    if name.len() > 4096 || name.contains([':', '\\', '?', '#']) || stop.stopped() {
        return None;
    }
    let path = Path::new(name);
    if !path
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let file = dir.join(path).canonicalize().ok()?;
    if !file.starts_with(dir) || !file.is_file() {
        return None;
    }
    let input = std::fs::File::open(file).ok()?;
    if input.metadata().ok()?.len() > svg::LIMIT as u64 {
        return None;
    }
    let mut data = vec![];
    crate::file::Checked(input, Some(stop))
        .take(svg::LIMIT as u64 + 1)
        .read_to_end(&mut data)
        .ok()?;
    (data.len() <= svg::LIMIT).then_some(data)
}
fn request(e: &Editor) -> Option<Request> {
    if e.loading.is_some() || e.panel.visible {
        return None;
    }
    let d = e.doc();
    let v = d.vector.as_ref().filter(|v| v.visible)?;
    if d.pages()
        .and_then(|p| p.source.docx())
        .is_some_and(|b| !b.ready())
    {
        return None;
    }
    let mut req = Request {
        doc: d.id,
        revision: d.revision.wrapping_sub(v.reloads),
        epoch: v.epoch,
        raster: None,
        strip: None,
        ahead: None,
        fonts: e.faces.primary.is_some(),
    };
    if d.revision != v.revision || v.waiting_fonts && req.fonts {
        return Some(req);
    }
    if v.error.is_some() && d.pages().is_some() {
        return None;
    }
    if let Some(p) = d.pages().filter(|p| p.width) {
        let plan = p.plan(e.vector_grid(), e.image_protocol().map(|(kind, _, _)| kind));
        if p.sheet.as_ref().is_none_or(|s| s.plan != plan) {
            req.strip = Some(plan);
            return Some(req);
        }
        // Once the visible strip is complete, warm the next page at
        // fit-page scale. It also supplies the next strip with a scene.
        let next = p.index + 1;
        if next <= p.last()
            && p.current_bytes < 64 << 20
            && !p.cache.contains_key(&next)
            && p.prefetched != Some(next)
            && !p.failures.contains_key(&next)
        {
            req.ahead = Some(next);
            return Some(req);
        }
        return None;
    }
    if v.scene.is_none() {
        return v.error.is_none().then_some(req);
    }
    let g = v.geometry(e.vector_grid())?;
    for pixels in [false, true] {
        if pixels && (v.mode != Mode::Auto || e.image_protocol().is_none()) {
            break;
        }
        let t = g.target(pixels);
        let slot = if pixels { &v.pixels } else { &v.cells };
        if slot
            .as_ref()
            .is_none_or(|s| s.target != t || s.epoch != v.epoch || !pixels && v.preview)
            && v.refused != Some(t)
        {
            req.raster = Some(t);
            return Some(req);
        }
    }
    if let Some(p) = d.pages() {
        if p.current_bytes >= 64 << 20 {
            return None;
        }
        for i in [p.index.checked_add(1), p.index.checked_sub(1)]
            .into_iter()
            .flatten()
        {
            if i > p.last()
                || p.cache.contains_key(&i)
                || p.failures.contains_key(&i)
                || p.prefetched == Some(i)
                || i < p.index && p.previous_tried
            {
                continue;
            }
            req.ahead = Some(i);
            return Some(req);
        }
    }
    None
}
impl Driver {
    pub(super) fn notify_on_finish(&mut self, notify: crate::jobs::Notify) {
        self.pagination.notify_on_finish(notify.clone());
        self.jobs.notify_on_finish(notify);
    }
    pub fn running(&self) -> bool {
        self.active.is_some() || self.pagination.running()
    }
    fn start(&mut self, req: Request, e: &Editor, pack: bool) {
        self.active = Some(req);
        let limit = if e
            .image_protocol()
            .is_some_and(|(p, ..)| p == crate::caps::Protocol::Kitty)
        {
            crate::caps::VECTOR_PIXELS
        } else {
            crate::caps::STILL_PIXELS
        };
        let doc = e.doc();
        if let Some(plan) = req.strip {
            let v = doc.vector.as_ref().unwrap();
            let p = v.pages.as_ref().unwrap();
            let mut scenes = std::collections::BTreeMap::new();
            for (i, _) in plan.visible(&*p.source) {
                if i == p.index {
                    if let Some(scene) = &v.scene {
                        scenes.insert(i, (scene.clone(), p.current_bytes));
                    }
                } else if let Some(c) = p.cache.get(&i) {
                    scenes.insert(i, (c.scene.clone(), c.bytes));
                }
            }
            let job = strip::Job {
                plan,
                source: p.source.clone(),
                scenes,
                reuse: p.sheet.as_ref().map_or_else(Vec::new, |s| s.bands.clone()),
            };
            self.jobs.start(move |stop, tx| {
                let mut result = if plan.protocol.is_none() {
                    job.paint_with_desk(&crate::platform::fonts::resolve, &|| stop.stopped(), None)
                } else {
                    job.paint(&crate::platform::fonts::resolve, &|| stop.stopped())
                };
                if pack && let Ok(sheet) = &mut result {
                    // Reused bands carry their previous decision. Bound the
                    // extra bytes independently of the raw tile budget.
                    let mut budget = 4 * 1024 * 1024;
                    if let Some(image) = &sheet.sheet.composite
                        && plan.protocol == Some(crate::caps::Protocol::Kitty)
                    {
                        let packed =
                            Packed::prepare(image.pixels.as_flattened(), true, &|| stop.stopped());
                        sheet.sheet.packed = if packed.len() <= budget {
                            packed
                        } else {
                            Packed::Raw
                        };
                    }
                    for band in &mut sheet.sheet.bands {
                        if stop.stopped() {
                            return;
                        }
                        if matches!(band.packed, Packed::Untried) {
                            band.packed =
                                Packed::prepare(band.image.pixels.as_flattened(), true, &|| {
                                    stop.stopped()
                                });
                        }
                        if band.packed.len() > budget {
                            band.packed = Packed::Raw;
                        }
                        budget -= band.packed.len();
                    }
                }
                if !stop.stopped() {
                    let _ = tx.send(result.map(|s| Product::Strip(Box::new(s))));
                }
            });
        } else if let Some(t) = req.raster {
            let t = t.sampled(limit);
            let scene = doc.vector.as_ref().unwrap().scene.as_ref().unwrap().clone();
            self.jobs.start(move |stop, tx| {
                let result =
                    vector::render(&scene, t.width, t.height, t.transform, [0; 4], &|| {
                        stop.stopped()
                    });
                if !stop.stopped() {
                    let _ = tx.send(result.map(|output| {
                        let packed = Packed::prepare(
                            output.image.pixels.as_flattened(),
                            pack && t.pixels,
                            &|| stop.stopped(),
                        );
                        Product::Surface(output, packed)
                    }));
                }
            })
        } else if let Some(p) = doc.pages() {
            let source = p.source.clone();
            let page = req.ahead.unwrap_or(p.index);
            let grid = e.vector_grid();
            let graphics = e.image_protocol().is_some();
            self.jobs.start(move |stop, tx| {
                let result = source
                    .render(page, &crate::platform::fonts::resolve, &|| stop.stopped())
                    .map(|scene| {
                        let bytes = scene.retained_bytes();
                        if req.ahead.is_none() {
                            return Product::Scene(scene, bytes);
                        }
                        let mut v = vector::view::View::svg(false);
                        let scene = Arc::new(scene);
                        v.scene = Some(scene.clone());
                        let paint = |pixels| {
                            if stop.stopped() || bytes > 80 * 1024 * 1024 {
                                return None;
                            }
                            let target = v.geometry(grid)?.target(pixels);
                            let t = target.sampled(limit);
                            let output = vector::render(
                                &scene,
                                t.width,
                                t.height,
                                t.transform,
                                [0; 4],
                                &|| stop.stopped(),
                            )
                            .ok()?;
                            if output.skipped > 0 || output.exhausted {
                                return None;
                            }
                            Some(Surface {
                                packed: Packed::prepare(
                                    output.image.pixels.as_flattened(),
                                    pack && pixels,
                                    &|| stop.stopped(),
                                ),
                                image: output.image,
                                target,
                                serial: 0,
                                epoch: 0,
                            })
                        };
                        Product::Ahead(Box::new(Cached {
                            scene: scene.clone(),
                            bytes,
                            cells: paint(false),
                            pixels: if graphics { paint(true) } else { None },
                        }))
                    });
                if !stop.stopped() {
                    let _ = tx.send(result);
                }
            })
        } else {
            let buffer = doc.buffer.clone();
            let path = doc.path.clone();
            self.jobs.start(move |stop, tx| {
                let dir = path
                    .as_deref()
                    .and_then(Path::parent)
                    .and_then(|p| p.canonicalize().ok());
                let resolver = |name: &str| asset(dir.as_deref()?, name, &stop);
                let result = if buffer.bytes() > svg::LIMIT {
                    Err("SVG exceeds 16 MiB")
                } else {
                    let cancelled = || stop.stopped();
                    let fonts = crate::platform::fonts::svg(&cancelled);
                    svg::parse_with_text_fonts(
                        &buffer.text(),
                        &resolver,
                        &|name, b, i, letters| {
                            fonts(name, b, i, letters).or_else(|| Some(vector::font::bundled(name)))
                        },
                        &cancelled,
                    )
                };
                if !stop.stopped() {
                    let _ = tx.send(result.map(|scene| {
                        let bytes = scene.retained_bytes();
                        Product::Scene(scene, bytes)
                    }));
                }
            })
        }
    }
    fn accept(&mut self, e: &mut Editor, req: Request, result: Result<Product, &'static str>) {
        let grid = e.vector_grid();
        let v = e.doc_mut().vector.as_mut().unwrap();
        if let Some(i) = req.ahead {
            let p = v.pages.as_mut().unwrap();
            if i > p.index {
                p.prefetched = Some(i);
            } else {
                p.previous_tried = true;
            }
            if let Err(msg) = result {
                p.failures.insert(i, msg);
                return;
            }
            if let Ok(Product::Ahead(mut cached)) = result {
                if req.fonts && cached.scene.missing_fonts {
                    return;
                }
                for surface in [&mut cached.cells, &mut cached.pixels]
                    .into_iter()
                    .flatten()
                {
                    self.serial = self.serial.wrapping_add(1);
                    surface.serial = self.serial;
                }
                // Preserve the preferred forward neighbour if both
                // directions together would evict it from the byte budget.
                if i < p.index
                    && p.cache
                        .values()
                        .fold(cached.bytes, |n, c| n.saturating_add(c.bytes))
                        > 96 << 20
                {
                    return;
                }
                p.cache.insert(i, *cached);
                p.trim();
            }
            return;
        }
        match result {
            Ok(Product::Ahead(_)) => (),
            Ok(Product::Strip(mut result)) => {
                let p = v.pages.as_mut().unwrap();
                self.serial = self.serial.wrapping_add(1);
                result.sheet.serial = self.serial;
                p.sheet = Some(Box::new(result.sheet));
                if let Some((scene, cost)) = result.scenes.remove(&p.index) {
                    v.scene = Some(scene);
                    p.current_bytes = cost;
                }
                p.cache.retain(|&i, _| result.scenes.contains_key(&i));
                for (i, (scene, bytes)) in result.scenes {
                    p.cache.insert(
                        i,
                        Cached {
                            scene,
                            bytes,
                            cells: None,
                            pixels: None,
                        },
                    );
                }
                p.trim();
                if !p.pending.is_empty() {
                    e.finish_box(false)
                } else if result.partial {
                    e.status = "Partial page — rendering limit".into()
                }
            }
            Ok(Product::Scene(scene, bytes)) => {
                v.scene_bytes = bytes;
                v.waiting_fonts =
                    !req.fonts && v.pages.as_ref().is_none_or(|p| p.source.docx().is_none());
                v.drawing_warning = None;
                v.error = None;
                if let Some(p) = &mut v.pages {
                    p.current_bytes = bytes
                }
                let note = scene.warnings.first().cloned();
                v.scene = Some(Arc::new(scene));
                v.pixels = None;
                v.quick_cells(grid, &mut self.serial);
                if v.pages.as_ref().is_some_and(|p| !p.pending.is_empty()) {
                    e.finish_box(false)
                } else if let Some(note) = note {
                    e.status = note
                }
            }
            Ok(Product::Surface(result, packed)) => {
                let warning = result.warning();
                v.drawing_warning = warning;
                self.serial = self.serial.wrapping_add(1);
                let target = req.raster.unwrap();
                let mut s = Surface {
                    packed,
                    target,
                    image: result.image,
                    serial: self.serial,
                    epoch: v.epoch,
                };
                if target.pixels {
                    v.pixels = Some(s)
                } else {
                    v.preview = false;
                    s.image.mode = v.mode;
                    v.cells = Some(s)
                }
                if let Some(note) = warning {
                    e.status = note.into()
                }
            }
            Err(error) => {
                if let Some(target) = req.raster {
                    v.refused = Some(target)
                } else if let Some(p) = v.pages.as_ref().filter(|p| p.source.docx().is_some()) {
                    if p.retry_prefix.is_none() {
                        e.doc_mut().restart_pages(true);
                        e.status = "DOCX · laying out pages…".into();
                        return;
                    }
                    e.doc_mut().layout_failure(error);
                } else {
                    v.visible = false;
                    v.error = Some(error);
                    e.ensure_visible()
                }
                e.status = if e.doc().is_svg() {
                    format!("Cannot show this SVG: {error}")
                } else {
                    format!("Could not draw page: {error}")
                };
            }
        }
    }
    pub fn tick(&mut self, e: &mut Editor, local: bool) -> bool {
        let paginated = self.pagination.tick(e);
        self.vector_tick(e, !local && e.caps.kitty_zlib()) || paginated
    }
    fn vector_tick(&mut self, e: &mut Editor, pack: bool) -> bool {
        if self.last_doc != Some(e.active) {
            e.trim_vector_scenes();
        }
        if let Some(last) = self.last_doc.replace(e.active)
            && last != e.active
            && let Some(view) = e.docs.get_mut(last).and_then(|d| d.vector.as_mut())
        {
            view.pixels = None;
            if let Some(p) = &mut view.pages {
                p.sheet = None;
                p.cache.clear();
                p.prefetched = None;
                p.previous_tried = false;
                p.failures.clear();
            }
        }
        let fonts = e.faces.primary.is_some();
        let d = e.doc_mut();
        if let Some(v) = d.vector.as_mut()
            && v.visible
            && (v.revision != d.revision || v.waiting_fonts && fonts)
        {
            let old = v.cells.take();
            v.invalidate(d.revision);
            if let Some(p) = &mut v.pages {
                p.clear();
                p.sheet = None;
                p.cache.clear();
                p.prefetched = None;
                p.previous_tried = false;
                p.failures.clear();
            }
            v.cells = old;
        }
        let want = request(e);
        if self.active != want {
            if self.active.take().is_some() {
                self.jobs.cancel()
            }
            if let Some(req) = want {
                self.start(req, e, pack)
            }
            return false;
        }
        let Some(req) = want else { return false };
        let result = match self.jobs.receive() {
            Some(res) => res,
            None if self.jobs.running() => return false,
            None => Err("Vector worker stopped"),
        };
        self.active = None;
        self.accept(e, req, result);
        if let Some(next) = request(e) {
            self.start(next, e, pack)
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        editor::Effect,
        file,
        input::{Key, Nav},
        menu::Action,
    };
    use std::time::{Duration, Instant};
    const DOC: &str =
        "<svg width='32' height='20'><rect width='100%' height='100%' fill='red'/></svg>";
    fn doc(s: &str) -> crate::document::Document {
        let mut d = file::decode(s.as_bytes()).unwrap();
        d.path = Some("some.SVG".into());
        d.vector = Some(vector::view::View::svg(false));
        d
    }
    fn settle(driver: &mut Driver, e: &mut Editor) {
        let t = Instant::now();
        while driver.running() || request(e).is_some() {
            driver.tick(e, false);
            std::thread::yield_now();
            assert!(t.elapsed() < Duration::from_secs(5))
        }
    }
    #[test]
    fn svg_source_survives_roundtrips_undo_and_conflicting_commands() {
        let mut e = Editor::new(24, 80, Config::default());
        let mut driver = Driver::default();
        e.loaded(doc(DOC));
        assert!(e.doc().showing_vector());
        settle(&mut driver, &mut e);
        assert!(e.status_right().contains("SVG 32×20"));
        let get_serial = |e: &Editor| {
            e.doc()
                .vector
                .as_ref()
                .unwrap()
                .cells
                .as_ref()
                .unwrap()
                .serial
        };
        let serial = get_serial(&e);
        for k in [
            Key::Char('J'),
            Key::Backspace,
            Key::Paste("oops".into()),
            Key::Ctrl('v'),
            Key::Ctrl('d'),
            Key::Ctrl('r'),
            Key::Nav(Nav::Delete, Default::default()),
        ] {
            assert!(e.update(k).is_empty())
        }
        assert!(e.action(Action::Filter).is_empty());
        assert!(e.dialog.is_none());
        assert_eq!(e.doc().buffer.text(), DOC);
        e.update(Key::Alt('t'));
        assert!(!e.doc().showing_vector());
        e.update(Key::Alt('t'));
        assert!(request(&e).is_none());
        assert_eq!(get_serial(&e), serial);
        e.update(Key::Alt('t'));
        e.update(Key::Ctrl('a'));
        let new = DOC.replace("32", "48");
        e.update(Key::Paste(new.clone()));
        e.update(Key::Alt('t'));
        assert!(e.doc().showing_vector() && e.doc().modified());
        assert_eq!(get_serial(&e), serial);
        driver.tick(&mut e, false);
        e.update(Key::Ctrl('z'));
        settle(&mut driver, &mut e);
        assert!(e.status_right().contains("32×20"));
        assert_ne!(get_serial(&e), serial);
        e.update(Key::Ctrl('y'));
        settle(&mut driver, &mut e);
        assert!(e.status_right().contains("48×20"));
        assert!(matches!(
            e.update(Key::Ctrl('s')).as_slice(),
            [Effect::Save(..)]
        ));
        let mut bytes = vec![];
        file::encode(e.doc(), &mut bytes).unwrap();
        assert_eq!(String::from_utf8(bytes).unwrap().trim_end(), new);
        e.doc_mut().goto_text(crate::buffer::Pos::start(0));
        assert!(!e.doc().showing_vector())
    }
    #[test]
    fn stale_results_and_failed_documents_are_not_retried() {
        let mut cfg = Config::default();
        cfg.set("svg-view", "source").unwrap();
        assert!(cfg.set("svg-view", "invalid").is_err());
        let mut e = Editor::new(24, 80, cfg);
        let mut driver = Driver::default();
        e.loaded(doc("<svg>"));
        assert!(!e.doc().showing_vector());
        e.update(Key::Alt('t'));
        driver.tick(&mut e, false);
        e.doc_mut().reload(doc(DOC));
        settle(&mut driver, &mut e);
        assert!(e.status_right().contains("32×20"));
        e.doc_mut().reload(doc("<svg><g></svg>"));
        settle(&mut driver, &mut e);
        assert!(!e.doc().showing_vector() && e.status.contains("Cannot show"));
        e.update(Key::Alt('t'));
        assert!(!e.doc().showing_vector());
        assert!(request(&e).is_none())
    }
    #[test]
    fn large_svg_uses_a_bounded_worker_raster_and_full_kitty_placement() {
        let mut e = Editor::new(64, 230, Config::default());
        for reply in ["_Gi=31;OK", "_Gi=33;OK", "[6;22;10t"] {
            e.update(Key::Reply(reply.into()));
        }
        e.loaded(doc(DOC));
        settle(&mut Driver::default(), &mut e);
        let surface = e.doc().vector.as_ref().unwrap().pixels.as_ref().unwrap();
        let t = surface.target;
        assert!(t.width * t.height > crate::caps::STILL_PIXELS);
        let image = &surface.image;
        assert!(image.pixels.len() <= crate::caps::STILL_PIXELS);
        assert_eq!(
            image.pixels[image.width * image.height / 2 + 1],
            [255, 0, 0, 255]
        );
        assert_eq!(
            image.pixels[(image.height - 2) * image.width + image.width - 2],
            [255, 0, 0, 255]
        );
        assert!(matches!(surface.packed, Packed::Zlib(_)));
        let header = format!(
            "i=1,q=2,o=z,s={},v={},c={},r={},",
            image.width,
            image.height,
            t.width / 10,
            t.height / 22
        );
        assert!(
            crate::render::Renderer::default()
                .frame(&e)
                .contains(&header)
        );
        assert!(request(&e).is_none());
    }
    #[test]
    fn streaming_the_first_vector_picture_preserves_the_entire_frame_and_stats() {
        for zip in [false, true] {
            let mut e = Editor::new(40, 120, Config::default());
            for reply in ["_Gi=31;OK", "[6;16;8t"] {
                e.update(Key::Reply(reply.into()));
            }
            if zip {
                e.update(Key::Reply("_Gi=33;OK".into()));
            }
            let mut driver = Driver::default();
            e.loaded(doc(DOC));
            settle(&mut driver, &mut e);
            let mut buffered = crate::render::Renderer::default();
            let mut streamed = crate::render::Renderer::default();
            for key in [Key::Unknown, Key::Char('+'), Key::Unknown, Key::Char('0')] {
                e.update(key);
                settle(&mut driver, &mut e);
                let frame = buffered.frame(&e);
                let mut received = vec![];
                let n = streamed.write_frame(&e, &mut received, None).unwrap();
                assert_eq!(n, frame.len());
                assert!(received == frame.as_bytes());
                let (a, b) = (buffered.graphics_stats, streamed.graphics_stats);
                assert_eq!(
                    (a.wire, a.placements, a.mode),
                    (b.wire, b.placements, b.mode)
                );
                assert!(a.wire > 0);
            }
        }
    }

    #[test]
    fn compressed_surface_follows_the_current_raster_only() {
        use crate::formats::inflate;
        let mut e = Editor::new(24, 80, Config::default());
        for reply in ["_Gi=31;OK", "_Gi=33;OK", "[6;16;8t"] {
            e.update(Key::Reply(reply.into()));
        }
        let mut driver = Driver::default();
        e.loaded(doc(DOC));
        let mut previous = 0;
        for key in [Key::Unknown, Key::Char('+'), Key::Char('0')] {
            e.update(key);
            settle(&mut driver, &mut e);
            let (image, packed) = e.overlay_raster().unwrap();
            let Packed::Zlib(bytes) = packed else {
                panic!("missing prepared upload");
            };
            let raw = image.pixels.as_flattened();
            assert_eq!(inflate::zlib(bytes, raw.len()).unwrap(), raw);
            let surface = e.doc().vector.as_ref().unwrap().pixels.as_ref().unwrap();
            assert!(surface.serial > previous);
            previous = surface.serial;
        }
        e.update(Key::Ctrl('n'));
        driver.tick(&mut e, false);
        assert!(e.docs[0].vector.as_ref().unwrap().pixels.is_none());
        assert!(e.overlay_raster().is_none());
    }

    #[test]
    fn references_are_bounded_local_files_only() {
        let root = std::env::temp_dir().join(format!("svg-refs-{}", std::process::id()));
        let inside = root.join("files");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(root.join("out"), b"outside").unwrap();
        std::fs::write(inside.join("local"), b"ok").unwrap();
        let get = |name| asset(&inside, name, &Cancellation::default());
        assert_eq!(get("./local").unwrap(), b"ok");
        for name in [
            "../out",
            "/etc/hosts",
            "file:///other",
            "https://example.org/image.png",
            "local?x",
        ] {
            assert!(get(name).is_none())
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("../out", inside.join("link")).unwrap();
            assert!(get("link").is_none());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
#[path = "../../tests/original/svg_view.rs"]
pub(crate) mod original_svg_view;

#[cfg(test)]
#[path = "../../tests/original/pdf_view.rs"]
pub(crate) mod original_pdf_view;
