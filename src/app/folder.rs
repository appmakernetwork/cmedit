//! Folder listings and thumbnail jobs. Decoding is sequential and only
//! visible files are requested. A generation belongs to one folder visit.
use crate::{
    editor::Editor,
    folder::{Entry, Visit},
    formats::image::Image,
    jobs::Worker,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::UNIX_EPOCH,
};

pub(super) fn listing(dir: &Path, stop: &dyn Fn() -> bool) -> io::Result<Vec<Entry>> {
    let mut list = vec![];
    for item in fs::read_dir(dir)?
        .take(crate::folder::MAX_ENTRIES + 1)
        .flatten()
    {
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
    let mut requested = super::expand(&path);
    let mut skipped = false;
    loop {
        let path = match requested.canonicalize() {
            Ok(p) => p,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let message = format!("{} no longer exists", requested.display());
                if let Some(next) = e.missing_folder(&requested, &visit) {
                    requested = next;
                    skipped = true;
                    continue;
                }
                if visit == Visit::Push && e.doc().folder.is_some() {
                    // A folder can disappear between displaying its tile
                    // and opening it. Keep the attempted location visible
                    // with no stale entries. Back still returns to the source.
                    e.folder_ready(requested, Vec::new(), visit);
                }
                e.status = message;
                return;
            }
            Err(err) => {
                e.status = format!("{}: {err}", requested.display());
                return;
            }
        };
        let dir = if path.is_dir() {
            path
        } else {
            visit = Visit::Select(path.clone());
            path.parent().unwrap_or(&path).to_owned()
        };
        let revision = e.doc().folder.as_ref().map(|f| f.revision);
        match listing(&dir, &|| false) {
            Err(err) => e.error(format!("{}: {err}", dir.display())),
            Ok(entries) => {
                if let Some(generation) = revision.filter(|_| visit == Visit::Refresh) {
                    install_refresh(e, dir, entries, generation);
                } else {
                    install(e, dir, entries, visit);
                }
                if skipped {
                    e.status = "Skipped a folder that no longer exists".into();
                }
            }
        }
        return;
    }
}

/// Check the listing before updating either the folder or the explorer
/// cache. A fresh synchronous listing invalidates all earlier requests.
fn install_refresh(e: &mut Editor, dir: PathBuf, entries: Vec<Entry>, generation: u64) {
    let Some(folder) = e.doc().folder.as_ref().filter(|f| f.dir == dir) else {
        return;
    };
    if generation < folder.revision {
        return;
    }
    install(e, dir, entries, Visit::Refresh);
}
pub(super) fn selection(e: &Editor) -> Option<PathBuf> {
    Some(e.explorer.panel.as_ref()?.node()?.entry.path.clone())
}
pub(super) fn install(e: &mut Editor, dir: PathBuf, entries: Vec<Entry>, visit: Visit) {
    let selected = selection(e);
    install_at(e, dir, entries, visit, selected);
}
pub(super) fn install_at(
    e: &mut Editor,
    dir: PathBuf,
    entries: Vec<Entry>,
    visit: Visit,
    requested: Option<PathBuf>,
) {
    let current = selection(e);
    let moved = current != requested;
    let focused = e.explorer.focused;
    if let Some(tree) = e.explorer.panel.as_mut()
        && dir.starts_with(&tree.root)
    {
        let mut parent = tree.root.clone();
        for part in dir.strip_prefix(&tree.root).unwrap().components().take(256) {
            parent.push(part);
            if tree.expanded.contains(&parent) {
                continue;
            }
            if !tree.expand(parent.clone()) {
                break;
            }
            if parent != dir
                && let Ok(children) =
                    crate::file_ops::listing(&parent, crate::browser::Target::Explorer)
            {
                tree.merge(parent.clone(), children);
            }
        }
        tree.merge(
            dir.clone(),
            entries
                .iter()
                .take(crate::folder::MAX_ENTRIES)
                .map(|t| crate::browser::Entry {
                    path: t.path.clone(),
                    dir: t.dir(),
                    bytes: t.bytes,
                })
                .collect(),
        )
    }
    e.folder_ready(dir, entries, visit);
    if moved {
        if let (Some(path), Some(tree)) = (current, e.explorer.panel.as_mut()) {
            tree.reveal(&path);
        }
        e.explorer.focused = focused;
    }
    if let Some(f) = e.doc_mut().folder.as_mut() {
        f.today = crate::platform::local_parts(
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
    }
}
#[derive(Default)]
pub struct Thumbs {
    visible: Option<(u64, u64, usize, usize)>,
    failures: std::collections::VecDeque<usize>,
    worker: Worker<(usize, Option<Image>)>,
}
impl Thumbs {
    pub fn running(&self) -> bool {
        self.worker.running()
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let Some(grid) = e.grid().filter(|g| {
            !g.details
                && e.caps.pixels().is_some()
                && e.doc().folder.as_ref().is_some_and(|f| f.look.is_none())
        }) else {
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
            // A normal scroll evicts at most the previous viewport.
            // Reordering or revisiting a directory may move thumbnails.
            let (start, end) = self
                .visible
                .filter(|&(doc, rev, _, _)| doc == id && rev == f.revision)
                .map_or((0, f.entries.len()), |(_, _, a, b)| (a, b));
            let new_listing = self
                .visible
                .is_none_or(|(doc, rev, _, _)| doc != id || rev != f.revision);
            if new_listing {
                self.failures.clear();
            }
            self.visible = key;
            for (i, entry) in f.entries.iter_mut().enumerate().take(end).skip(start) {
                if new_listing && entry.thumb.is_none() {
                    entry.attempted = false;
                }
                if !(lo..hi).contains(&i) && entry.thumb.take().is_some() {
                    entry.attempted = false
                }
            }
            let jobs: Vec<_> = (lo..hi)
                .filter(|&i| {
                    let file = &f.entries[i];
                    !file.attempted && super::preview::eligible(file)
                })
                .map(|i| (i, f.entries[i].path.clone()))
                .collect();
            if !jobs.is_empty() {
                self.worker.start(move |stop, tx| {
                    for (i, path) in jobs {
                        if stop.stopped()
                            || tx
                                .send((i, super::preview::thumbnail(&path, &stop)))
                                .is_err()
                        {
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
                entry.thumb = picture.map(Arc::new);
                if entry.thumb.is_none() {
                    if self.failures.len() == 4096
                        && let Some(old) = self.failures.pop_front()
                        && let Some(file) = f.entries.get_mut(old)
                        && file.thumb.is_none()
                    {
                        file.attempted = false;
                    }
                    self.failures.push_back(i);
                }
            }
        }
        refresh
    }
}

#[cfg(test)]
#[path = "../../tests/original/folder_io.rs"]
pub(crate) mod original_folder_io;
