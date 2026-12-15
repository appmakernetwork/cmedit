//! One workspace walker supplies either Ctrl+P or the active folder.
//! Changing owners cancels the old walk and disconnects its result channel.
use crate::{
    editor::Editor,
    jobs::Worker,
    workspace::{self, Discovery},
};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Walk {
    job: Worker<Discovery>,
    #[cfg(test)]
    starts: usize,
    folder: Option<(u64, u64)>,
}

impl Walk {
    pub fn running(&self) -> bool {
        self.job.running()
    }
    pub fn picker(&mut self, root: PathBuf) {
        self.folder = None;
        self.start(root);
    }
    fn start(&mut self, root: PathBuf) {
        #[cfg(test)]
        {
            self.starts += 1;
        }
        self.job
            .start(move |stop, tx| workspace::collect(root, stop, tx));
    }
    pub fn cancel_picker(&mut self) {
        if self.folder.is_none() {
            self.job.cancel()
        }
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let picker = e
            .picker
            .as_ref()
            .is_some_and(|p| p.walking && p.definition.is_none());
        if !picker {
            let next = e
                .doc()
                .folder
                .as_ref()
                .and_then(|f| f.search.as_ref())
                .filter(|s| s.picker.walking)
                .map(|s| (e.doc().id, s.generation));
            if next != self.folder {
                self.job.cancel();
                self.folder = next;
                if next.is_some() {
                    self.start(e.doc().folder.as_ref().unwrap().dir.clone())
                }
            }
            if next.is_none() {
                if self.job.running() {
                    self.job.cancel()
                }
                return false;
            }
            // A moving result must not retarget a drag, context menu,
            // preview or pending file operation. The channel is bounded.
            if e.menu.is_some()
                || e.dialog.is_some()
                || e.file_work
                || e.doc()
                    .folder
                    .as_ref()
                    .is_some_and(|f| f.drag.is_some() || f.look.is_some() || f.naming.is_some())
            {
                return false;
            }
        }
        if !self.running() {
            return false;
        }
        let mut changed = false;
        let mut paths = vec![];
        let mut done = None;
        for _ in 0..8 {
            match self.job.receive() {
                Some(Discovery::Files(batch)) => paths.extend(batch),
                Some(Discovery::Done(capped)) => {
                    done = Some(capped);
                    break;
                }
                None if !self.job.running() => {
                    done = Some(true);
                    break;
                }
                None => break,
            }
        }
        if picker {
            let p = e.picker.as_mut().unwrap();
            if !paths.is_empty() {
                p.add_files(paths);
                changed = !p.command_mode();
            }
            if let Some(capped) = done {
                p.truncated |= capped;
                p.walking = false;
                p.finished = true;
                changed = true;
            }
        } else {
            let f = e.doc_mut().folder.as_mut().unwrap();
            if !paths.is_empty() {
                changed |= f.search_batch(Discovery::Files(paths))
            }
            if let Some(capped) = done {
                changed |= f.search_batch(Discovery::Done(capped))
            }
            if changed {
                e.ensure_visible()
            }
        }
        if done.is_some() {
            self.job.cancel();
            self.folder = None;
        }
        changed
    }
}

#[cfg(test)]
#[path = "../../tests/original/picker.rs"]
pub(crate) mod original_picker;
