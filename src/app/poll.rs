//! Detect file changes without letting a delayed read replace a newer edit.
//! Compare the path, revision and disk stamp again when a read completes.
use super::list;
use crate::{
    browser::Target,
    document::{Document, Stamp},
    editor::Editor,
    file,
    jobs::Worker,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};

struct Read {
    path: PathBuf,
    baseline: Option<Stamp>,
    revision: u64,
    result: io::Result<Document>,
}

struct FolderRead {
    id: u64,
    revision: u64,
    dir: PathBuf,
    entries: Vec<crate::folder::Entry>,
}

#[derive(Default)]
pub(super) struct Poll {
    next: Option<Instant>,
    changed: Option<(PathBuf, Option<Stamp>)>,
    ignored: Option<(PathBuf, Stamp)>,
    dirs: BTreeMap<PathBuf, SystemTime>,
    parked: usize,
    dirty: BTreeSet<PathBuf>,
    folders: Worker<FolderRead>,
    reader: Worker<Read>,
}

impl Poll {
    #[cfg(test)]
    pub(super) fn watching(&self, path: &std::path::Path) -> bool {
        self.dirs.contains_key(path)
    }

    #[cfg(test)]
    pub(super) fn reading(&self) -> bool {
        self.reader.running()
    }

    pub fn focus(&mut self) {
        self.next = None
    }

    fn apply_folder(&mut self, e: &mut Editor, read: FolderRead) -> bool {
        if let Some(d) = e.docs.iter_mut().find(|d| d.id == read.id)
            && let Some(f) = &mut d.folder
            && f.dir == read.dir
            && f.revision == read.revision
        {
            // A drag owns an index in this listing from press to release.
            // Even an unchanged listing would reset the captured gesture.
            if f.naming.is_some() || f.search.is_some() || f.drag.is_some() {
                self.dirty.insert(read.dir);
            } else {
                f.install(read.dir, read.entries, crate::folder::Visit::Refresh);
                return true;
            }
        }
        false
    }

    pub fn tick(&mut self, e: &mut Editor) -> bool {
        if let Some(read) = self.folders.receive()
            && self.apply_folder(e, read)
        {
            return true;
        }
        if let Some(read) = self.reader.receive() {
            let d = e.doc();
            if d.path.as_ref() != Some(&read.path)
                || d.stamp != read.baseline
                || d.revision != read.revision
                || d.modified()
                || !e.config.auto_reload
            {
                return false;
            }
            match read.result {
                Ok(new)
                    if new.stamp.is_some() && file::stamp(&read.path).ok() == Some(new.stamp) =>
                {
                    e.doc_mut().reload(new);
                    e.ensure_visible();
                    e.status = "Reloaded from disk — Ctrl+Z restores".into();
                    self.changed = None;
                    return true;
                }
                Err(err) => {
                    if let Ok(Some(stamp)) = file::stamp(&read.path) {
                        self.ignored = Some((read.path, stamp))
                    }
                    e.status = format!("Auto-reload failed: {err} — File > Revert to retry");
                    return true;
                }
                _ => {}
            }
        }
        let now = Instant::now();
        if self.next.is_some_and(|t| now < t) {
            return false;
        }
        self.next = Some(now + Duration::from_secs(1));
        let mut repaint = self.refresh_dirs(e);
        // The active document owns the reload workflow. Only flag
        // background tabs, and rotate a bounded number of stats per tick.
        let n = e.docs.len();
        for _ in 0..n.min(32) {
            self.parked = (self.parked + 1) % n;
            if self.parked == e.active {
                continue;
            }
            let d = &mut e.docs[self.parked];
            if !d.disk_changed
                && let Some(path) = &d.path
                && let Ok(Some(stamp)) = file::stamp(path)
                && Some(stamp) != d.stamp
            {
                d.disk_changed = true;
                repaint = true;
            }
        }
        if let Some(field) = e.naming()
            && !field.creating()
            && !field.busy
            && field
                .path
                .symlink_metadata()
                .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
        {
            let dir = e.doc().folder.as_ref().unwrap().dir.clone();
            e.name_finished(None, true);
            super::folder::open(e, dir, crate::folder::Visit::Refresh);
            e.status = "File is no longer there — nothing was renamed".into();
            return true;
        }
        let Some(path) = &e.doc().path else {
            return repaint;
        };
        let Ok(actual) = file::stamp(path) else {
            return repaint;
        };
        let d = e.doc_mut();
        d.disk_changed = actual.is_some() && actual != d.stamp;
        if actual == d.save_baseline() {
            self.changed = None;
            self.ignored = None;
            return repaint;
        }
        let d = e.doc();
        let path = d.path.as_ref().unwrap();
        let observed = (path.clone(), actual);
        let stable = self.changed.as_ref() == Some(&observed);
        self.changed = Some(observed);
        if d.image.is_some()
            || d.source_document().reader.is_some()
            || d.pager.is_some()
            || d.modified()
            || !e.config.auto_reload
            || actual.is_none()
        {
            if !stable {
                e.status = if actual.is_none() {
                    "File no longer exists on disk"
                } else if d.source_document().reader.is_some() || d.pager.is_some() {
                    "Changed on disk — reopen to reload"
                } else {
                    "File changed on disk — File > Revert to reload"
                }
                .into();
                return true;
            }
            return repaint;
        }
        let stamp = actual.unwrap();
        if self
            .ignored
            .as_ref()
            .is_some_and(|(p, s)| p == path && *s == stamp)
            || self.reader.running()
        {
            return repaint;
        }
        if !stable
            && stamp
                .modified
                .elapsed()
                .map_or(true, |age| age < Duration::from_millis(400))
        {
            self.next = Some(now + Duration::from_millis(300));
            return repaint;
        }
        let path = path.clone();
        let baseline = d.stamp;
        let revision = d.revision;
        let ro = e.config.readonly;
        self.reader.start(move |stop, tx| {
            if !stop.stopped() {
                let result = file::open(&path, ro);
                let _ = tx.send(Read {
                    path,
                    baseline,
                    revision,
                    result,
                });
            }
        });
        repaint
    }

    fn refresh_dirs(&mut self, e: &mut Editor) -> bool {
        let open: BTreeSet<_> = e
            .docs
            .iter()
            .filter_map(|d| d.folder.as_ref().map(|f| &f.dir))
            .collect();
        let mut watch = open.clone();
        if let Some(t) = e.explorer.panel.as_ref() {
            watch.insert(&t.root);
            watch.extend(t.expanded.iter());
        }
        self.dirs.retain(|p, _| watch.contains(p));
        self.dirty.retain(|p| open.contains(p));
        let mut dirty = Vec::new();
        for dir in watch {
            if let Ok(m) = dir.metadata().and_then(|m| m.modified()) {
                let old = self.dirs.insert(dir.to_owned(), m);
                if old != Some(m) {
                    if old.is_some() && open.contains(dir) {
                        self.dirty.insert(dir.clone());
                    }
                    if e.explorer
                        .panel
                        .as_ref()
                        .is_some_and(|t| t.root == *dir || t.expanded.contains(dir))
                    {
                        dirty.push(dir.clone());
                    }
                }
            }
        }
        // Keep parked directories in the watch set, but defer expensive
        // listing work until visible and discard any superseded result.
        let doc = e.doc();
        if let Some(f) = doc.folder.as_ref()
            && f.naming.is_none()
            && f.search.is_none()
            && f.drag.is_none()
            && !self.folders.running()
            && self.dirty.remove(&f.dir)
        {
            let (id, revision, dir) = (doc.id, f.revision, f.dir.clone());
            self.folders.start(move |stop, tx| {
                if let Ok(entries) = super::folder::listing(&dir, &|| stop.stopped())
                    && !stop.stopped()
                {
                    let _ = tx.send(FolderRead {
                        id,
                        revision,
                        dir,
                        entries,
                    });
                }
            });
        }
        let redraw = !dirty.is_empty();
        for p in dirty {
            if e.explorer
                .panel
                .as_ref()
                .is_some_and(|t| t.root == p || t.expanded.contains(&p))
            {
                list(e, Target::Explorer, p, false)
            }
        }
        let h = e.layout().body_height().saturating_sub(1);
        if let Some(t) = e.explorer.panel.as_mut() {
            t.scroll(h)
        }
        redraw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::{Entry, FileDrag, Visit};

    #[test]
    fn a_directory_read_finishing_during_a_drag_defers_the_refresh() {
        let mut editor = Editor::new(35, 120, Default::default());
        let dir = PathBuf::from("/project");
        let label = Entry::new(dir.join("label.svg"), false, 10, 0);
        editor.folder_ready(dir.clone(), vec![label], Visit::Open);
        let mut poll = Poll::default();
        let doc = editor.doc_mut();
        let folder = doc.folder.as_mut().unwrap();
        let revision = folder.revision;
        let read = FolderRead {
            id: doc.id,
            revision,
            dir: dir.clone(),
            entries: vec![],
        };
        folder.drag = Some(FileDrag {
            pressed: 1,
            from: (44, 10),
            at: None,
            copy: false,
            collapse: false,
            target: None,
        });
        // A listing started before the press cannot replace the entries
        // under a moving pointer. Request a fresh one after release.
        assert!(!poll.apply_folder(&mut editor, read));
        poll.refresh_dirs(&mut editor);
        let folder = editor.doc().folder.as_ref().unwrap();
        assert!(folder.drag.is_some());
        assert_eq!(folder.revision, revision);
        assert_eq!(folder.entries[1].path, dir.join("label.svg"));
        assert!(poll.dirty.contains(&dir));
        editor.doc_mut().folder.as_mut().unwrap().drag = None;
        let read = FolderRead {
            id: editor.doc().id,
            revision,
            dir,
            entries: vec![],
        };
        assert!(poll.apply_folder(&mut editor, read));
        assert!(editor.doc().folder.as_ref().unwrap().revision > revision);
    }
}
