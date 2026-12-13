//! Folder listings and thumbnail jobs. Decoding is sequential and only
//! visible files are requested. A generation belongs to one folder visit.
use crate::{
    editor::Editor,
    folder::{Entry, Kind, Visit},
    formats::image::{self, Image, Mode},
    jobs::Worker,
};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

pub(super) fn listing(dir: &Path, stop: &dyn Fn() -> bool) -> io::Result<Vec<Entry>> {
    let mut list = vec![];
    for item in fs::read_dir(dir)?.take(20_000).flatten() {
        if stop() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let Ok(m) = item.metadata() else { continue };
        if !m.is_file() && !m.is_dir() && !m.is_symlink() {
            continue;
        }
        let time = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let mut entry = Entry::new(
            item.path(),
            m.is_dir(),
            if m.is_file() { m.len() } else { 0 },
            time,
        );
        entry.local = crate::platform::local_parts(time);
        list.push(entry)
    }
    Ok(list)
}
pub fn open(e: &mut Editor, path: PathBuf, mut visit: Visit) {
    let path = super::expand(&path);
    let path = match path.canonicalize() {
        Ok(p) => p,
        Err(err) => {
            e.status = format!("{}: {err}", path.display());
            return;
        }
    };
    let dir = if path.is_dir() {
        path
    } else {
        visit = Visit::Select(path.clone());
        path.parent().unwrap_or(&path).to_owned()
    };
    match listing(&dir, &|| false) {
        Err(err) => e.error(format!("{}: {err}", dir.display())),
        Ok(entries) => install(e, dir, entries, visit),
    }
}
pub(super) fn install(e: &mut Editor, dir: PathBuf, entries: Vec<Entry>, visit: Visit) {
    if let Some(tree) = e.explorer.panel.as_mut()
        && dir.starts_with(&tree.root)
    {
        if dir != tree.root {
            tree.expand(dir.clone());
        }
        tree.merge(
            dir.clone(),
            entries
                .iter()
                .map(|t| crate::browser::Entry {
                    path: t.path.clone(),
                    dir: t.dir(),
                })
                .collect(),
        )
    }
    e.folder_ready(dir, entries, visit);
    if let Some(f) = e.doc_mut().folder.as_mut() {
        f.today = crate::platform::local_parts(
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
    }
}
pub fn preview(e: &mut Editor, path: PathBuf) {
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    let text = if path.is_dir() {
        fs::read_dir(&path).map(|items| {
            items
                .take(20)
                .flatten()
                .map(|s| s.file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\n")
        })
    } else if path.is_file() {
        let mut bytes = vec![];
        fs::File::open(&path)
            .and_then(|f| f.take(8192).read_to_end(&mut bytes))
            .map(|_| {
                if bytes.contains(&0) {
                    format!("{} bytes", fs::metadata(&path).map_or(0, |m| m.len()))
                } else {
                    String::from_utf8_lossy(&bytes)
                        .lines()
                        .take(24)
                        .map(|l| crate::width::take_cells(l, 90))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            })
    } else {
        return;
    };
    e.dialog = Some(crate::dialog::Dialog::new(
        crate::dialog::Kind::Message,
        &format!("Quick Look — {title}"),
        &text.unwrap_or_else(|err| err.to_string()),
        &["Close"],
    ))
}
fn thumbnail(path: &Path, stop: &crate::jobs::Cancellation) -> Option<Image> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = vec![];
    fs::File::open(path)
        .ok()?
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    let side = 96;
    if crate::formats::svg::is_path(path) {
        use crate::{
            formats::svg,
            vector::{self, Rect},
        };
        let source = svg::decode(&bytes).ok()?;
        let scene = svg::parse_with_fonts(
            &source,
            &|_| None,
            &crate::platform::fonts::resolve,
            &|| stop.stopped(),
        )
        .ok()?;
        let dest = Rect::new(0., 0., side as f32, side as f32);
        let m = scene.view_box().fit(dest, "");
        return vector::render(&scene, side, side, m, [0; 4], &|| stop.stopped())
            .ok()
            .map(|r| r.image);
    }
    let img = image::read(&bytes).ok()?;
    let ratio = img.width.max(img.height);
    let (w, h) = (
        (img.width * side / ratio).max(1),
        (img.height * side / ratio).max(1),
    );
    let mut pixels = vec![[0; 4]; side * side];
    for (y, row) in pixels
        .chunks_mut(side)
        .skip((side - h) / 2)
        .take(h)
        .enumerate()
    {
        for (x, pixel) in row.iter_mut().skip((side - w) / 2).take(w).enumerate() {
            *pixel = img.pixels[(y * img.height / h) * img.width + x * img.width / w]
        }
    }
    Some(Image {
        width: side,
        height: side,
        pixels,
        mode: Mode::Auto,
        kind: "Thumbnail",
        x: 0,
        y: 0,
        zoom: 0,
    })
}
#[derive(Default)]
pub struct Thumbs {
    visible: Option<(u64, u64, usize, usize)>,
    worker: Worker<(usize, Option<Image>)>,
}
impl Thumbs {
    pub fn running(&self) -> bool {
        self.worker.running()
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let Some(grid) = e.grid() else {
            if self.visible.take().is_some() {
                self.worker.cancel()
            }
            return false;
        };
        let id = e.doc().id;
        let f = e.doc_mut().folder.as_mut().unwrap();
        let lo = f.top * grid.cols;
        let hi = (lo + grid.rows * grid.cols)
            .min(f.entries.len())
            .min(lo + 128);
        let key = Some((id, f.revision, lo, hi));
        if self.visible != key {
            self.worker.cancel();
            self.visible = key;
            for (i, entry) in f.entries.iter_mut().enumerate() {
                if !(lo..hi).contains(&i) && entry.thumb.take().is_some() {
                    entry.attempted = false
                }
            }
            let jobs: Vec<_> = (lo..hi)
                .filter(|&i| {
                    let file = &f.entries[i];
                    file.kind == Kind::Image && file.bytes <= 8 * 1024 * 1024 && !file.attempted
                })
                .map(|i| (i, f.entries[i].path.clone()))
                .collect();
            if !jobs.is_empty() {
                self.worker.start(move |stop, tx| {
                    for (i, path) in jobs {
                        if stop.stopped() || tx.send((i, thumbnail(&path, &stop))).is_err() {
                            break;
                        }
                    }
                })
            }
        }
        let mut refresh = false;
        for _ in 0..16 {
            let Some((i, picture)) = self.worker.receive() else {
                break;
            };
            if let Some(entry) = f.entries.get_mut(i) {
                entry.attempted = true;
                refresh |= picture.is_some();
                entry.thumb = picture.map(Arc::new)
            }
        }
        refresh
    }
}
