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
    collections::BTreeMap,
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

#[derive(Default)]
pub(super) struct Poll {
    next: Option<Instant>,
    changed: Option<(PathBuf, Option<Stamp>)>,
    ignored: Option<(PathBuf, Stamp)>,
    dirs: BTreeMap<PathBuf, SystemTime>,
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

    pub fn tick(&mut self, e: &mut Editor) -> bool {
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
        let repaint = self.refresh_dirs(e);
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
        if actual == d.stamp {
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
        let Some(t) = e.explorer.panel.as_ref() else {
            self.dirs.clear();
            return false;
        };
        let mut dirty = Vec::new();
        self.dirs
            .retain(|p, _| p == &t.root || t.expanded.contains(p));
        for dir in std::iter::once(&t.root).chain(&t.expanded) {
            if let Ok(m) = dir.metadata().and_then(|m| m.modified())
                && self.dirs.insert(dir.clone(), m) != Some(m)
            {
                dirty.push(dir.clone())
            }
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
