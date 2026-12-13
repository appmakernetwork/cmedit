//! Check only the latest active shell's request. A slow directory read
//! cannot overwrite a later navigation, document change, or field edit.
use crate::{
    editor::Editor,
    folder::{Entry, Visit},
    jobs::Worker,
};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Follow {
    active: Option<(u64, u64, PathBuf)>,
    worker: Worker<Option<(PathBuf, Vec<Entry>)>>,
}
impl Follow {
    pub fn running(&self) -> bool {
        self.worker.running()
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let tab = e.terminal.tab().filter(|t| t.exit.is_none()).map(|t| t.id);
        let enabled = e.following();
        if let Some(f) = e.doc_mut().folder.as_mut()
            && f.pending_dir
                .as_ref()
                .is_some_and(|(id, _)| !enabled || Some(*id) != tab)
        {
            f.pending_dir = None;
        }
        let next = e
            .doc()
            .folder
            .as_ref()
            .and_then(|f| f.pending_dir.as_ref())
            .filter(|_| e.can_follow())
            .map(|(id, path)| (e.doc().id, *id, path.clone()));
        if next != self.active {
            self.worker.cancel();
            self.active = next;
            if let Some((_, _, path)) = &self.active {
                let original = path.clone();
                self.worker.start(move |stop, tx| {
                    let found = original.canonicalize().ok().and_then(|path| {
                        let entries = super::folder::listing(&path, &|| stop.stopped()).ok()?;
                        Some((path, entries))
                    });
                    if !stop.stopped() {
                        let _ = tx.send(found);
                    }
                });
            }
        }
        let Some(answer) = self.worker.receive() else {
            return false;
        };
        self.active = None;
        self.worker.cancel();
        let f = e.doc_mut().folder.as_mut().unwrap();
        f.pending_dir = None;
        let Some((path, entries)) = answer else {
            return false;
        };
        if path == f.dir {
            return false;
        }
        let focus = e.explorer.focused;
        super::folder::install(e, path, entries, Visit::Follow);
        e.explorer.focused = focus;
        true
    }
}
