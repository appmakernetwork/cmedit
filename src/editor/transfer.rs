use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Kind},
    menu::{Action, Item},
    transfer::{self, Task},
};
use std::path::PathBuf;
impl Editor {
    /// Keep the keyboard, footer and menu in agreement when both jobs
    /// are live. A marked group, drag or temporary field owns Esc first.
    pub(super) fn work_escape(&self) -> Option<Effect> {
        if self.terminal.focused || self.explorer.modal.is_some() {
            return None;
        }
        if !self.explorer.focused {
            let f = self.doc().folder.as_ref()?;
            if !f.marks.is_empty()
                || f.drag.is_some()
                || f.look.is_some()
                || f.search.is_some()
                || f.location.is_some()
                || f.naming.is_some()
            {
                return None;
            }
        }
        if self.file_work && !self.file_stopping {
            Some(Effect::CancelFiles)
        } else if self.transfer.active.is_some() && !self.transfer.stopping {
            Some(Effect::CancelTransfer)
        } else {
            None
        }
    }

    pub(super) fn transfer_menu(
        &self,
        items: &mut Vec<Item>,
        paths: Vec<PathBuf>,
        here: PathBuf,
        folder: bool,
    ) {
        if !self.caps.transfer() {
            return;
        }
        if self.transfer.active.is_some() {
            if self.transfer.stopping {
                return;
            }
            items.insert(
                0,
                Item::new(
                    "Cancel Transfer",
                    if self.work_escape() == Some(Effect::CancelTransfer) {
                        "Esc"
                    } else {
                        ""
                    },
                    Action::StopTransfer,
                ),
            );
            return;
        }
        if !paths.is_empty() {
            items.push(Item::new(
                "Download to This Computer…",
                "",
                Action::Download(paths),
            ))
        }
        items.push(Item::new(
            if folder {
                "Upload into Folder…"
            } else {
                "Upload Here…"
            },
            "",
            Action::Upload(here),
        ))
    }
    pub(super) fn transfer_dialog(&mut self, kind: Kind) {
        if !self.caps.transfer() || self.transfer.active.is_some() {
            return;
        }
        self.dialog = Some(match kind {
            Kind::Download(_) => {
                let value = if self.transfer.destination.is_empty() {
                    "~/Downloads/"
                } else {
                    &self.transfer.destination
                };
                Dialog::new(
                    kind,
                    "Download to This Computer",
                    "Choose a folder on the computer running your terminal.",
                    &["Download", "Cancel"],
                )
                .field("Save in:", value)
            }
            Kind::Upload(_) => Dialog::new(
                kind,
                "Upload Here",
                "Paths on this computer. Quote names containing spaces.",
                &["Upload", "Cancel"],
            )
            .field("Paths:", ""),
            _ => return,
        })
    }
    pub(super) fn transfer_submit(&mut self, mut dialog: Dialog) -> Vec<Effect> {
        if !self.caps.transfer() || self.transfer.active.is_some() {
            return vec![];
        }
        let task = match &dialog.kind {
            Kind::Download(paths) => {
                if let Some(dest) = transfer::destination(dialog.value(0)) {
                    self.transfer.destination = dialog.value(0).to_owned();
                    Task::Download(paths.clone(), dest)
                } else {
                    dialog.note = "Enter a folder name".into();
                    self.dialog = Some(dialog);
                    return vec![];
                }
            }
            Kind::Upload(here) => {
                if let Some(paths) = transfer::paths(dialog.value(0)) {
                    Task::Upload(paths, here.clone())
                } else {
                    dialog.note = "Enter paths with balanced quotes".into();
                    self.dialog = Some(dialog);
                    return vec![];
                }
            }
            Kind::DropUpload(paths, here) => Task::Upload(paths.clone(), here.clone()),
            _ => return vec![],
        };
        vec![Effect::Transfer(task)]
    }
    pub fn offer_upload(&mut self, paths: Vec<String>, here: PathBuf) {
        if !self.caps.transfer() || self.transfer.active.is_some() {
            return;
        }
        let n = paths.len();
        let label = format!("Upload {n} item{} here?", if n == 1 { "" } else { "s" });
        let files = paths
            .iter()
            .take(6)
            .map(|s| crate::width::take_cells(s, 66))
            .collect::<Vec<_>>()
            .join("\n");
        self.dialog = Some(Dialog::new(
            Kind::DropUpload(paths, here),
            &label,
            &files,
            &["Upload", "Cancel"],
        ))
    }
}
