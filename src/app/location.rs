//! Latest-wins inspection for typed paths and breadcrumb menus. Never
//! install a result in a different document or after the field changed.
use crate::{
    editor::Editor,
    folder::{
        Entry, Visit,
        location::{Candidate, Matches, Request, complete},
    },
    jobs::{Cancellation, Worker},
};
use std::{
    fs, io,
    path::PathBuf,
    time::{Duration, Instant},
};

enum Found {
    Matches(Matches),
    Children(PathBuf, Vec<PathBuf>),
    Directory(PathBuf, Vec<Entry>, Visit),
}
#[derive(Default)]
pub(super) struct Driver {
    job: Worker<io::Result<Found>>,
    target: Option<(u64, PathBuf, Option<String>)>,
    typed: Option<(u64, u64, Instant)>,
}
fn inspect(request: Request, stop: &Cancellation) -> io::Result<Found> {
    match request {
        Request::Visit(path) => {
            let path = path.canonicalize()?;
            let (dir, visit) = if path.is_dir() {
                (path, Visit::Push)
            } else {
                (
                    path.parent().unwrap_or(&path).to_owned(),
                    Visit::Select(path),
                )
            };
            let entries = super::folder::listing(&dir, &|| stop.stopped())?;
            Ok(Found::Directory(dir, entries, visit))
        }
        Request::Complete {
            dir,
            fragment,
            hidden,
        } => {
            let mut items = Vec::new();
            for entry in fs::read_dir(dir)?.take(20_000).flatten() {
                if stop.stopped() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if name.chars().any(char::is_control) {
                    continue;
                }
                items.push(Candidate {
                    name,
                    folder: entry
                        .file_type()
                        .is_ok_and(|t| t.is_dir() || t.is_symlink() && entry.path().is_dir()),
                });
            }
            Ok(Found::Matches(complete(items, &fragment, hidden)))
        }
        Request::Children { dir, hidden, keep } => {
            let mut paths = vec![];
            for entry in fs::read_dir(&dir)?.take(20_000).flatten() {
                if stop.stopped() {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                let path = entry.path();
                if !hidden
                    && entry.file_name().to_string_lossy().starts_with('.')
                    && keep.as_ref() != Some(&path)
                {
                    continue;
                }
                if entry
                    .file_type()
                    .is_ok_and(|t| t.is_dir() || t.is_symlink() && path.is_dir())
                {
                    paths.push(path);
                }
            }
            paths.sort_by_cached_key(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase()
            });
            if paths.len() > 500 {
                if let Some(index) = paths
                    .iter()
                    .position(|p| Some(p) == keep.as_ref())
                    .filter(|i| *i >= 500)
                {
                    paths.swap(index, 499);
                }
                paths.truncate(500);
            }
            Ok(Found::Children(dir, paths))
        }
    }
}
impl Driver {
    pub fn running(&self) -> bool {
        self.job.running()
    }
    pub fn start(&mut self, e: &Editor, request: Request) {
        let Some(f) = &e.doc().folder else { return };
        self.target = Some((
            e.doc().id,
            f.dir.clone(),
            f.location.as_ref().map(|p| p.field.text.clone()),
        ));
        self.job.start(move |stop, tx| {
            let result = inspect(request, &stop);
            if !stop.stopped() {
                let _ = tx.send(result);
            }
        });
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let mut repaint = false;
        if let Some(f) = e.doc().folder.as_ref().filter(|f| !f.typeahead.is_empty()) {
            if let Some((id, generation, since)) = &self.typed
                && *id == e.doc().id
                && *generation == f.typed_generation
            {
                if since.elapsed() >= Duration::from_secs(1) {
                    e.doc_mut().folder.as_mut().unwrap().typeahead.clear();
                    self.typed = None;
                    repaint = true;
                }
            } else {
                self.typed = Some((e.doc().id, f.typed_generation, Instant::now()));
            }
        } else {
            self.typed = None;
        }
        let Some((id, dir, typed)) = &self.target else {
            return repaint;
        };
        if *id != e.doc().id
            || !e.doc().folder.as_ref().is_some_and(|f| {
                f.dir == *dir
                    && match typed {
                        Some(s) => f
                            .location
                            .as_ref()
                            .is_some_and(|p| p.pending && p.field.text == *s),
                        None => f.drop_pending,
                    }
            })
        {
            self.job.cancel();
            self.target = None;
            return repaint;
        }
        let Some(result) = self.job.receive() else {
            return repaint;
        };
        self.job.cancel();
        self.target = None;
        match result {
            Ok(Found::Matches(m)) => e.path_candidates(m),
            Ok(Found::Children(dir, paths)) => e.crumb_items(dir, paths),
            Ok(Found::Directory(dir, entries, visit)) => {
                if let Visit::Select(path) = &visit
                    && path
                        .file_name()
                        .is_some_and(|s| s.to_string_lossy().starts_with('.'))
                {
                    e.doc_mut().folder.as_mut().unwrap().hidden = true;
                }
                super::folder::install(e, dir, entries, visit);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                e.path_error("No such file or folder".into())
            }
            Err(err) => e.path_error(err.to_string()),
        }
        true
    }
}
