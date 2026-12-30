//! Save All captures cheap immutable roots. A completed write updates only
//! the saved baseline, never replaces a newer live buffer or cell edit.
use super::{After, Editor, Effect};
use crate::{
    buffer::Buffer,
    document::{Format, Stamp},
};
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub struct SaveTask {
    pub id: u64,
    pub path: PathBuf,
    pub baseline: Option<Stamp>,
    pub format: Format,
    pub buffer: Buffer,
    spelling: Option<crate::csv::Spelling>,
}

impl SaveTask {
    /// A confirmed workspace rewrite has no owning tab. Never acknowledge
    /// it as a save of a subsequently opened document with the same path.
    pub(crate) fn closed(path: PathBuf, stamp: Stamp, format: Format, buffer: Buffer) -> Self {
        Self {
            id: 0,
            path,
            baseline: Some(stamp),
            format,
            buffer,
            spelling: None,
        }
    }
}

pub type SaveResults = Vec<(SaveTask, Result<Stamp, String>)>;

impl Editor {
    pub fn save_all(&mut self, quit: bool) -> Vec<Effect> {
        if self.saving.is_some() {
            self.status = "Save All still running".into();
            return vec![];
        }
        let mut tasks = Vec::new();
        for d in &mut self.docs {
            if !d.batch_dirty() {
                continue;
            }
            d.fixup(&self.config);
            let source = d.source_document();
            tasks.push(SaveTask {
                id: d.id,
                path: d.path.clone().unwrap(),
                baseline: d.save_baseline(),
                format: source.format,
                buffer: source.buffer.clone(),
                spelling: d.table.as_ref().and_then(|t| t.save_spelling(&d.buffer)),
            });
        }
        if tasks.is_empty() {
            if quit {
                self.after = After::Quit(0);
                return self.resume();
            }
            self.status = "No named files with unsaved changes".into();
            return vec![];
        }
        self.status = format!("Saving {} files…", tasks.len());
        self.saving = Some(quit);
        vec![Effect::Batch(tasks)]
    }

    pub fn batch_done(&mut self, results: SaveResults) -> Vec<Effect> {
        let quit = self.saving.take() == Some(true);
        let workspace = results.first().is_some_and(|(task, _)| task.id == 0);
        let total = results.len();
        let (mut saved, mut newer, mut error) = (0, false, None);
        for (task, result) in results {
            match result {
                Ok(stamp) => {
                    saved += 1;
                    if task.id == 0 {
                        continue;
                    }
                    if let Some(d) = self
                        .docs
                        .iter_mut()
                        .find(|d| d.id == task.id && d.path.as_ref() == Some(&task.path))
                    {
                        d.change_source(|source| {
                            source.saved_snapshot(task.buffer, task.format, stamp, task.spelling)
                        });
                        newer |= d.modified();
                    }
                }
                Err(msg) => {
                    if error.is_none() {
                        error = Some(format!("{}: {msg}", task.path.display()))
                    }
                }
            }
        }
        self.status = format!("Saved {saved} file{}", if saved == 1 { "" } else { "s" });
        if let Some(err) = error {
            let message = if workspace {
                format!("Saved {saved} of {total} closed files. {err}")
            } else {
                format!("Save failed: {err}")
            };
            if workspace {
                self.notify(message.as_str())
            }
            self.report_error("Save failed", message);
            return vec![];
        }
        if workspace && self.docs.iter().any(|d| d.modified()) {
            self.status.push_str(" — Open edits are still unsaved");
        }
        if workspace {
            self.notify(format!("Replace All finished: {}", self.status))
        }
        if newer {
            self.status.push_str(" — Newer edits are still unsaved")
        }
        if quit && !newer {
            self.after = After::Quit(0);
            return self.resume();
        }
        if saved > 0 {
            self.rerun_saved()
        } else {
            vec![]
        }
    }
}
