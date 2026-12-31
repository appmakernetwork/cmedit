//! Background Quick Look and thumbnail loaders. Decode one file at a time,
//! and retain only a few results in the current Quick Look session.
use crate::{
    editor::Editor,
    folder::{
        Entry, Kind,
        details::size,
        preview::{self, Preview, Request},
    },
    formats::{
        docx::Book,
        image::{self, Image, Mode},
        office,
        pdf::Pdf,
        rtf, svg,
    },
    icons::Icon,
    jobs::{Cancellation, Worker},
    picture::{self, Point, font::Font, paint::Canvas},
    platform::{fonts::resolve, open_regular},
    syntax::{self, Lang},
    vector::{self, Rect, Scene},
};
use std::{
    collections::VecDeque,
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};

type Result<T> = std::result::Result<T, &'static str>;
const MIB: usize = 1024 * 1024;
const SIDE: usize = 96;
#[derive(Default)]
pub(super) struct Driver {
    worker: Worker<(Preview, Option<Arc<Pdf>>)>,
    // Lease only the active PDF, never one catalog per cached bitmap.
    pdf: Option<Arc<Pdf>>,
    current: Option<Request>,
    cache: VecDeque<(Request, Arc<Preview>)>,
}
impl Driver {
    pub(super) fn notify_on_finish(&mut self, notify: crate::jobs::Notify) {
        self.worker.notify_on_finish(notify)
    }
    pub fn running(&self) -> bool {
        self.worker.running()
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let next = Request::current(e);
        // Two keys may visit a different file and return to this one in
        // a single frame, resetting the panel but leaving its key unchanged.
        if self.current != next || next.is_some() && !self.running() && preview::shown(e).is_none()
        {
            self.worker.cancel();
            if !self.current.zip(next).is_some_and(|(a, b)| {
                (a.document, a.revision, a.session) == (b.document, b.revision, b.session)
            }) {
                self.cache.clear()
            }
            if !self.current.zip(next).is_some_and(|(a, b)| {
                (a.document, a.revision, a.session, a.index)
                    == (b.document, b.revision, b.session, b.index)
            }) {
                self.pdf = None;
            }
            self.current = next;
            let Some(req) = next else { return false };
            if let Some((_, v)) = self.cache.iter().find(|(k, _)| *k == req) {
                return req.publish(e, v.clone());
            }
            let entry = e.doc().folder.as_ref().unwrap().active().unwrap();
            let path = entry.path.clone();
            let kind = entry.kind;
            let mut pdf = self.pdf.clone();
            self.worker.start(move |stop, send| {
                let opts = Options {
                    pixels: req.pixels,
                    cells: req.cells,
                    page: req.page,
                    thumb: false,
                    stop: &stop,
                };
                let mut answer = opts
                    .load_cached(&path, kind, 64 * MIB, &mut pdf)
                    .unwrap_or_else(|why| Preview {
                        lines: vec![format!("Cannot preview this file: {why}")],
                        ..Default::default()
                    });
                if !stop.stopped() {
                    answer.modified = path
                        .symlink_metadata()
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|span| crate::platform::local_parts(span.as_secs()))
                        .filter(|parts| parts[0] != 0);
                    let _ = send.send((answer, pdf));
                }
            });
        }
        if let Some(req) = next
            && let Some((value, pdf)) = self.worker.receive()
        {
            let value = Arc::new(value);
            if req.publish(e, value.clone()) {
                self.pdf = pdf;
                self.cache.push_front((req, value));
                let mut bytes = 0;
                self.cache.truncate(4);
                self.cache.retain(|(_, v)| {
                    bytes += v.image.as_ref().map_or(0, |img| 4 * img.pixels.len());
                    bytes <= 16 * MIB
                });
                return true;
            }
        }
        false
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn word(ext: &str) -> bool {
    matches!(ext, "docx" | "docm" | "dotx" | "dotm")
}
fn package(ext: &str) -> bool {
    matches!(
        ext,
        "epub"
            | "odt"
            | "ott"
            | "ods"
            | "ots"
            | "odp"
            | "otp"
            | "odg"
            | "otg"
            | "pptx"
            | "ppsx"
            | "potx"
            | "xlsx"
            | "xlsm"
    )
}
pub(super) fn eligible(file: &Entry) -> bool {
    if file.dir() {
        return false;
    }
    let ext = extension(&file.path);
    if file.kind == Kind::Image {
        return file.bytes <= 8 * MIB as u64;
    }
    if file.kind == Kind::Pdf || word(&ext) || package(&ext) {
        return file.bytes <= 32 * MIB as u64;
    }
    matches!(
        ext.as_str(),
        "md" | "txt" | "markdown" | "rst" | "log" | "text" | "adoc"
    ) || matches!(
        file.name.to_ascii_lowercase().as_str(),
        "license" | "readme" | "changelog" | "copying" | "authors"
    )
}

fn blank(width: usize, height: usize) -> Image {
    Image {
        width,
        height,
        mode: Mode::Auto,
        kind: "Thumbnail",
        pixels: vec![[0; 4]; width * height],
        x: 0,
        y: 0,
        zoom: 0,
    }
}
fn mini_lines(lines: &[String]) -> Result<Vec<String>> {
    let rows: Vec<_> = lines
        .iter()
        .take(20)
        .map(|s| s.replace('\t', "    ").chars().take(80).collect::<String>())
        .collect();
    if !rows.iter().any(|t| !t.trim().is_empty()) {
        return Err("Blank text");
    }
    Ok(rows)
}
fn mini_page(lines: &[String], width: usize, height: usize) -> Result<Image> {
    if width < 8 || height < 8 || !image::fits_pixels(4096 * 4096, width, height) {
        return Err("Invalid page dimensions");
    }
    let lines = mini_lines(lines)?;
    let scale = (width as f32 / 72.).min(height as f32 / SIDE as f32);
    let mut img = blank(width, height);
    img.pixels.fill([255; 4]);
    let mut canvas = Canvas::new(&mut img);
    let font = Font::face(false, false);
    for (i, t) in lines.iter().enumerate() {
        let mut x = 4. * scale;
        for c in t.chars() {
            if x >= 66. * scale {
                break;
            }
            font.glyph(
                &mut canvas,
                Point::new(x, (8. + i as f32 * 4.3) * scale),
                c,
                3.8 * scale,
                false,
                [36, 45, 60, 255],
            );
            x += font.advance(None, c, 3.8 * scale, false).1;
        }
    }
    Ok(img)
}
pub(super) fn thumbnail(path: &Path, stop: &Cancellation) -> Option<Image> {
    let opts = Options {
        pixels: (SIDE, SIDE),
        cells: (80, 20),
        page: 0,
        thumb: true,
        stop,
    };
    let data = opts.load(path, Kind::of(path, false)).ok()?;
    Some(center_tile(data.image.as_deref()?, SIDE, SIDE))
}

fn center_tile(img: &Image, w: usize, h: usize) -> Image {
    let mut tile = blank(w, h);
    let cols = w.min(img.width);
    let src_x = img.width.saturating_sub(w) / 2;
    let src_y = img.height.saturating_sub(h) / 2;
    let dst_x = w.saturating_sub(img.width) / 2;
    let dst_y = h.saturating_sub(img.height) / 2;
    for y in 0..h.min(img.height) {
        let offset = (y + src_y) * img.width + src_x;
        let start = (y + dst_y) * w + dst_x;
        tile.pixels[start..start + cols].copy_from_slice(&img.pixels[offset..offset + cols]);
    }
    tile
}
struct Options<'a> {
    pixels: (usize, usize),
    cells: (usize, usize),
    page: usize,
    thumb: bool,
    stop: &'a Cancellation,
}
impl Options<'_> {
    fn fit(&self, w: f32, h: f32) -> (usize, usize) {
        let scale = (self.pixels.0 as f32 / w).min(self.pixels.1 as f32 / h);
        (
            ((w * scale) as usize).clamp(1, self.pixels.0),
            ((h * scale) as usize).clamp(1, self.pixels.1),
        )
    }
    // Keep small raster thumbnails at their native resolution. Vector
    // scenes and the larger Quick Look panel still fill the available box.
    fn raster_fit(&self, (w, h): (usize, usize)) -> (usize, usize) {
        if !self.thumb {
            return self.fit(w as f32, h as f32);
        }
        let bw = self.pixels.0.clamp(1, 4096);
        let bh = self.pixels.1.clamp(1, 4096);
        let scale = (bw as f64 / w.max(1) as f64)
            .min(bh as f64 / h.max(1) as f64)
            .min(1.);
        let side = |v, bound| ((v as f64 * scale).round_ties_even() as usize).clamp(1, bound);
        (side(w, bw), side(h, bh))
    }

    fn scene(&self, scene: &Scene, paper: bool) -> Result<Image> {
        let (w, h) = self.fit(scene.width, scene.height);
        let matrix = scene
            .view_box()
            .fit(Rect::new(0., 0., w as f32, h as f32), "");
        let r = vector::render_limited(
            scene,
            w,
            h,
            matrix,
            if paper { [255; 4] } else { [0; 4] },
            &|| self.stop.stopped(),
            if self.thumb { 25_000_000 } else { 100_000_000 },
        )?;
        if r.exhausted {
            return Err("This page is too complex for a preview");
        }
        Ok(r.image)
    }
    fn picture(&self, path: &Path, data: &[u8]) -> Result<Preview> {
        if !image::recognized(data)
            && (svg::is_path(path)
                || std::str::from_utf8(&data[..data.len().min(1024)]).is_ok_and(svg::sniff))
        {
            let source = svg::decode_checked(data, &|| self.stop.stopped())?;
            let stop = || self.stop.stopped();
            let scene = svg::parse_with_text_fonts(
                &source,
                &|_| None,
                &crate::platform::fonts::document(&stop),
                &stop,
            )?;
            return Ok(Preview::picture(
                self.scene(&scene, false)?,
                format!("SVG · {:.0} × {:.0}", scene.width, scene.height),
            ));
        }
        let stop = || self.stop.stopped();
        let (img, full) = if let Some((w, h)) = image::jpeg_dimensions(data) {
            let target = self.raster_fit((w, h));
            if self.thumb
                && let Some(img) = image::camera_preview(data, target, &stop)
            {
                return self.raster_preview(img, (w, h));
            }
            let den = image::jpeg_preview_scale((w, h), target);
            (image::jpeg_scaled(data, den, &stop)?, (w, h))
        } else if self.thumb
            && let Some(full) = image::png::interlaced_size(data)
            && self.raster_fit(full) == (full.0.div_ceil(8), full.1.div_ceil(8))
        {
            (image::png::first_pass(data, &stop)?, full)
        } else {
            let img = image::read_with(data, &stop)?;
            let full = (img.width, img.height);
            (img, full)
        };
        self.raster_preview(img, full)
    }
    fn raster_preview(&self, img: Image, full: (usize, usize)) -> Result<Preview> {
        let facts = format!("{} · {} × {}", img.kind, full.0, full.1);
        let (w, h) = self.raster_fit(full);
        let out = if img.width == w && img.height == h {
            img
        } else if self.thumb && img.kind != "JPEG" {
            // Match the integer box averages in the raster viewer, including
            // straight-alpha samples in tiny transparent thumbnails.
            let mut out = blank(w, h);
            let source = crate::dialog::Rect {
                x: 0,
                y: 0,
                w: img.width,
                h: img.height,
            };
            for y in 0..h {
                if self.stop.stopped() {
                    return Err("Cancelled");
                }
                for x in 0..w {
                    out.pixels[y * w + x] = img.sample_box(source, x, y, w, h);
                }
            }
            out
        } else {
            picture::scale(&img, w, h, &|| self.stop.stopped())?
        };
        Ok(Preview::picture(out, facts))
    }
    fn directory(&self, path: &Path, icon: Icon) -> Result<Preview> {
        let (mut dirs, mut files, mut total, mut cut) = (0, 0, 0u64, false);
        for (i, item) in fs::read_dir(path)
            .map_err(|_| "Cannot read this folder")?
            .enumerate()
        {
            if self.stop.stopped() {
                return Err("Cancelled");
            }
            if i == 20_000 {
                cut = true;
                break;
            }
            let Some(m) = item.ok().and_then(|f| f.metadata().ok()) else {
                continue;
            };
            if m.is_dir() {
                dirs += 1
            } else if m.is_file() {
                files += 1;
                total = total.saturating_add(m.len());
            }
        }
        let plural = |n| if n == 1 { "" } else { "s" };
        let counts = format!(
            "{dirs} folder{}, {files} file{}{}",
            plural(dirs),
            plural(files),
            if cut { " (at least)" } else { "" }
        );
        let total = size(total);
        self.card(
            icon,
            format!("{counts} · {total}"),
            vec![counts, format!("{total} in the files directly inside")],
        )
    }
    fn card(&self, icon: Icon, facts: String, lines: Vec<String>) -> Result<Preview> {
        let height = self.cells.1.saturating_sub(lines.len() + 1);
        let side = 192
            .min(self.pixels.0)
            .min(height * self.pixels.1 / self.cells.1.max(1));
        let image = if side >= 16 {
            Some(Arc::new(icon.raster(side, side, &|| self.stop.stopped())?))
        } else {
            None
        };
        Ok(Preview {
            card: true,
            facts,
            lines,
            image,
            ..Default::default()
        })
    }
    fn load(&self, path: &Path, kind: Kind) -> Result<Preview> {
        self.load_bounded(path, kind, 64 * MIB)
    }
    fn pdf_page(&self, pdf: &Pdf) -> Result<Preview> {
        let stop = || self.stop.stopped();
        let scene = pdf.display(
            self.page,
            &crate::platform::fonts::document(&stop),
            &stop,
            Some(self.thumb),
        )?;
        let mut answer = Preview::picture(
            self.scene(&scene, true)?,
            format!(
                "PDF · {} page{}",
                pdf.len(),
                if pdf.len() == 1 { "" } else { "s" }
            ),
        );
        #[cfg(test)]
        {
            answer.pdf_source = pdf.source_lease();
        }
        answer.pages = pdf.len();
        Ok(answer)
    }
    fn load_bounded(&self, path: &Path, kind: Kind, max_bytes: usize) -> Result<Preview> {
        self.load_cached(path, kind, max_bytes, &mut None)
    }
    fn load_cached(
        &self,
        path: &Path,
        kind: Kind,
        max_bytes: usize,
        retained: &mut Option<Arc<Pdf>>,
    ) -> Result<Preview> {
        if let Some(pdf) = retained {
            return self.pdf_page(pdf);
        }
        if matches!(kind, Kind::Parent | Kind::Directory) {
            let icon = if kind == Kind::Parent {
                Icon::FolderUp
            } else {
                Icon::Folder
            };
            return self.directory(path, icon);
        }
        let ext = extension(path);
        // Resolve explicitly for folder tiles. The opened target must still
        // pass the nonblocking regular-file check, even on a concurrent swap.
        let resolved;
        let source = if self.thumb && path.is_symlink() {
            resolved = path
                .canonicalize()
                .map_err(|_| "Cannot resolve thumbnail link")?;
            &resolved
        } else {
            path
        };
        let mut input = open_regular(source).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "the file is no longer there",
            std::io::ErrorKind::PermissionDenied => "permission denied",
            _ => "Not a readable regular file",
        })?;
        let cap = max_bytes.min(if self.thumb { 4096 } else { 65536 });
        let mut data = Vec::with_capacity(4096);
        input
            .by_ref()
            .take(cap as u64)
            .read_to_end(&mut data)
            .map_err(|_| "Read failed")?;
        if self.stop.stopped() {
            return Err("Cancelled");
        }
        let pdf = data.starts_with(b"%PDF-") || kind == Kind::Pdf;
        let image = image::recognized(&data)
            || svg::is_path(path)
            || std::str::from_utf8(&data[..data.len().min(1024)]).is_ok_and(svg::sniff);
        if self.thumb && kind == Kind::Image && !image {
            // A misnamed picture keeps its file icon. Only prose files
            // should fall through to the miniature text page.
            return Err("Unknown image type");
        }
        let doc = word(&ext);
        let pkg = package(&ext);
        let rtf = crate::formats::rtf::looks_like(&data);
        if self.thumb && data.starts_with(&[255, 216]) {
            // Large photos can supply an independent EXIF image before the
            // first scan. Never read a full-size photo just to inspect APP1.
            let prefix = max_bytes.min(256 * 1024);
            if image::jpeg_dimensions(&data).is_none() {
                input
                    .by_ref()
                    .take(prefix.saturating_sub(data.len()) as u64)
                    .read_to_end(&mut data)
                    .map_err(|_| "Read failed")?;
            }
            if self.stop.stopped() {
                return Err("Cancelled");
            }
            if let Some(full) = image::jpeg_dimensions(&data)
                && let Some(img) =
                    image::camera_preview(&data, self.raster_fit(full), &|| self.stop.stopped())
            {
                return self.raster_preview(img, full);
            }
        }
        let zip_stream = (doc || pkg) && !(pdf || image || rtf);
        if zip_stream {
            let limit = if self.thumb { 32 * MIB } else { 64 * MIB }.min(max_bytes);
            if input.metadata().is_ok_and(|m| m.len() > limit as u64)
                || input
                    .seek(SeekFrom::End(0))
                    .is_ok_and(|len| len > limit as u64)
            {
                return Err("File exceeds preview size limit");
            }
            data = Vec::new();
            if self.stop.stopped() {
                return Err("Cancelled");
            }
        } else if pdf || image || rtf {
            let limit = if rtf || self.thumb && image {
                8 * MIB
            } else if self.thumb {
                32 * MIB
            } else {
                64 * MIB
            };
            let limit = limit.min(max_bytes);
            if input.metadata().is_ok_and(|m| m.len() > limit as u64) {
                return Err("File exceeds preview size limit");
            }
            input
                .by_ref()
                .take((limit + 1 - data.len()) as u64)
                .read_to_end(&mut data)
                .map_err(|_| "Read failed")?;
            if data.len() > limit {
                return Err("File exceeds preview size limit");
            }
            if self.stop.stopped() {
                return Err("Cancelled");
            }
        }
        if image {
            return self.picture(path, &data);
        }
        if pdf {
            let pdf = Arc::new(Pdf::open_checked(data, &|| self.stop.stopped())?);
            let answer = self.pdf_page(&pdf)?;
            if !self.thumb {
                *retained = Some(pdf);
            }
            return Ok(answer);
        }
        if doc {
            input.rewind().map_err(|_| "Read failed")?;
            let res = Book::preview(
                crate::file::Checked(&mut input, Some(self.stop)),
                &resolve,
                &|| self.stop.stopped(),
            )
            .and_then(|s| {
                let mut facts = String::from("Word document · page 1");
                if s.warnings
                    .iter()
                    .any(|v| v == crate::formats::zip::UNVERIFIED)
                {
                    facts.push_str(" · Unverified ZIP");
                }
                self.scene(&s, true).map(|img| Preview::picture(img, facts))
            });
            match res {
                Ok(preview) => return Ok(preview),
                Err(msg) if self.thumb || self.stop.stopped() => return Err(msg),
                _ => {}
            }
        }
        // OpenDocument text and sheets use the native text preview.
        // Their embedded thumbnail remains useful in the icon grid.
        if pkg && (self.thumb || !matches!(ext.as_str(), "odt" | "ods")) {
            input.rewind().map_err(|_| "Read failed")?;
            if let Ok((member, bytes, title, unverified)) =
                office::embedded_picture(crate::file::Checked(&mut input, Some(self.stop)))
                && let Ok(mut answer) = self.picture(Path::new(&member), &bytes)
            {
                answer.facts = if ext == "epub" {
                    if title.is_empty() {
                        "EPUB cover".into()
                    } else {
                        format!("EPUB · {title}")
                    }
                } else {
                    "Embedded preview".into()
                };
                if unverified {
                    answer.facts.push_str(" · Unverified ZIP");
                }
                return Ok(answer);
            }
        }
        if pkg || doc || rtf {
            if self.thumb || self.stop.stopped() {
                return Err("No embedded thumbnail");
            }
            let (reader, facts, sheet) = if rtf {
                (
                    rtf::read(&String::from_utf8_lossy(&data))?.body,
                    "RTF".to_string(),
                    false,
                )
            } else {
                input.rewind().map_err(|_| "Read failed")?;
                let file = office::read(
                    crate::file::Checked(&mut input, Some(self.stop)),
                    path,
                    office::Usage::SingleView,
                    &|| self.stop.stopped(),
                )?;
                let mut label = file.kind.name().to_string();
                if file
                    .load_note()
                    .is_some_and(|v| v.contains(crate::formats::zip::UNVERIFIED))
                {
                    label.push_str(" · Unverified ZIP");
                }
                (file.body().clone(), label, file.sheet())
            };
            let sample = reader
                .chunks()
                .flat_map(str::bytes)
                .take(65536)
                .collect::<Vec<_>>();
            let lines = preview::lines(&sample).ok_or("Binary document")?;
            return Ok(Preview {
                lines: if sheet {
                    preview::table(&lines, self.cells)
                } else {
                    preview::wrap(&lines, self.cells)
                },
                facts,
                ..Default::default()
            });
        }
        if !self.thumb && matches!(kind, Kind::Audio | Kind::Video | Kind::Archive) {
            let what = match kind {
                Kind::Audio => "Audio",
                Kind::Video => "Video",
                _ => "Archive",
            };
            return self.card(Icon::for_path(path, false), what.into(), vec![what.into()]);
        }
        let Some(lines) = preview::lines(&data) else {
            if self.thumb {
                return Err("Binary file");
            }
            return self.card(
                Icon::for_path(path, false),
                "Binary file".into(),
                vec!["Binary file".into()],
            );
        };
        if self.thumb {
            return Ok(Preview::picture(
                mini_page(&lines, 72, SIDE)?,
                String::new(),
            ));
        }
        let lang = Lang::path(Some(path));
        let mut answer = Preview::default();
        if lang == Lang::Plain {
            answer.lines = preview::wrap(&lines, self.cells)
        } else {
            let mut state = syntax::State::default();
            for line in lines.into_iter().take(self.cells.1) {
                let line = line.replace('\t', "    ");
                let mut runs = Vec::new();
                state = syntax::lex(lang, state, &line, &mut runs);
                answer.lines.push(line);
                answer.runs.push(runs)
            }
        }
        if data.len() >= cap {
            answer.facts = "First 64 KB".into()
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::Visit;
    use crate::input::{Key, Nav};
    #[test]
    fn returning_to_last_completed_selection_within_one_batch_recovers_the_preview() {
        let mut e = Editor::new(28, 100, Default::default());
        let entry = |name: &str| Entry::new(name.into(), false, 80, 0);
        e.folder_ready(
            "/project".into(),
            vec![entry("/project/a.txt"), entry("/project/b.txt")],
            Visit::Open,
        );
        e.update(Key::Nav(Nav::Right, Default::default()));
        e.update(Key::Char(' '));
        let key = Request::current(&e).unwrap();
        let ready = Arc::new(Preview {
            lines: vec!["first".into()],
            ..Default::default()
        });
        let mut driver = Driver {
            current: Some(key),
            ..Default::default()
        };
        driver.cache.push_back((key, ready.clone()));
        assert!(key.publish(&mut e, ready));
        for nav in [Nav::Right, Nav::Left] {
            e.update(Key::Nav(nav, Default::default()));
        }
        assert!(driver.tick(&mut e));
        assert_eq!(preview::shown(&e).unwrap().lines, ["first"]);
        e.update(Key::Esc);
        driver.tick(&mut e);
        assert!(driver.cache.is_empty() && !driver.running());
    }
    #[test]
    fn text_thumbnails_are_selective_and_sheets_obey_cell_limits() {
        for name in [
            "a.pdf", "b.docx", "c.epub", "d.odt", "e.odp", "f.txt", "g.md", "LICENSE",
        ] {
            assert!(eligible(&Entry::new(name.into(), false, 100, 0)), "{name}")
        }
        for name in ["x.hs", "a.zip", "b.exe"] {
            assert!(!eligible(&Entry::new(name.into(), false, 100, 0)), "{name}")
        }
        assert_eq!(
            preview::table(&["a,bbb".into(), "cc,d".into()], (30, 2)),
            ["a   bbb", "cc  d"]
        );
        assert_eq!(preview::table(&["abcdef,x".into()], (4, 1)), ["abcd"]);
        assert!(mini_page(&[" \t ".into()], 72, SIDE).is_err());
    }
    #[test]
    fn constrained_loaders_handle_samples_and_skip_special_files() {
        let temp = std::env::temp_dir().join(format!("cm-preview-{}", std::process::id()));
        fs::create_dir(&temp).unwrap();
        let stop = Default::default();
        let opts = Options {
            pixels: (240, 160),
            cells: (30, 10),
            page: 0,
            thumb: false,
            stop: &stop,
        };
        let path = temp.join("main.rs");
        fs::write(&path, b"fn main(){\n    // cmedit\n}").unwrap();
        let answer = opts.load(&path, Kind::Code).unwrap();
        assert!(answer.runs.iter().any(|r| r.len() > 1));
        fs::write(&path, b"\0binary").unwrap();
        assert!(opts.load(&path, Kind::Code).unwrap().card);
        fs::write(
            &path,
            b"<svg width='72' height='96'><rect width='60' height='70'/></svg>",
        )
        .unwrap();
        assert!(opts.load(&path, Kind::Other).unwrap().image.is_some());
        let doc = temp.join("paper.txt");
        fs::write(&doc, b"README\n\nA short line.\n").unwrap();
        let img = thumbnail(&doc, &stop).unwrap();
        assert_eq!(img.width, SIDE);
        assert_eq!(img.pixels[0][3], 0);
        assert!(
            opts.directory(&temp, Icon::Folder)
                .unwrap()
                .facts
                .contains("2 files")
        );
        #[cfg(unix)]
        {
            let link = temp.join("linked.txt");
            std::os::unix::fs::symlink(&doc, &link).unwrap();
            assert!(open_regular(&link).is_err());
            assert!(open_regular(Path::new("/dev/null")).is_err());
        }
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn zip_and_office_previews_stream_from_file_and_respect_limits() {
        let temp = std::env::temp_dir().join(format!("cm-preview-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&temp);
        fs::create_dir(&temp).unwrap();
        let stop = Default::default();
        let opts = Options {
            pixels: (240, 160),
            cells: (40, 12),
            page: 0,
            thumb: false,
            stop: &stop,
        };
        let odt = temp.join("note.odt");
        let bytes = crate::formats::zip::original_archive::package(&[
            ("mimetype", "application/vnd.oasis.opendocument.text"),
            (
                "content.xml",
                "<office:document-content><office:body><office:text><text:p>Streamed ODT preview</text:p></office:text></office:body></office:document-content>",
            ),
        ]);
        fs::write(&odt, &bytes).unwrap();
        let shown = opts.load(&odt, Kind::Other).unwrap();
        assert_eq!(shown.facts, "ODT");
        assert!(
            shown
                .lines
                .iter()
                .any(|l| l.contains("Streamed ODT preview"))
        );
        // Size cap still enforced on streamed ZIP packages.
        assert_eq!(
            opts.load_bounded(&odt, Kind::Other, bytes.len() - 1).err(),
            Some("File exceeds preview size limit")
        );
        fs::remove_dir_all(temp).unwrap();
    }
}

#[cfg(test)]
#[path = "../../tests/original/thumb.rs"]
pub(crate) mod original_thumb;

#[cfg(test)]
#[path = "../../tests/original/quick_load.rs"]
pub(crate) mod original_quick_load;
