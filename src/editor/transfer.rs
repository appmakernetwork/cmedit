use super::{Editor, Effect};
use crate::{
    dialog::{Dialog, Kind},
    menu::{Action, Item},
    transfer::{self, Task},
};
use std::path::PathBuf;
impl Editor {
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
            items.insert(
                0,
                Item::new(
                    "Cancel Transfer",
                    if self.file_work { "" } else { "Esc" },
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
                    self.transfer.destination = dest.clone();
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
