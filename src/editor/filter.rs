//! A filter captures its target and buffer snapshot before it leaves the
//! editor. Never apply a late answer to different text or a different view.
use super::{Editor, Effect};
use crate::{
    buffer::{Buffer, Pos, normalize},
    dialog::{Dialog, Kind},
    document::Edit,
};
use std::{collections::VecDeque, path::PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub struct Filter {
    pub command: String,
    pub cwd: PathBuf,
    pub buffer: Buffer,
    pub start: Pos,
    pub end: Pos,
    pub newline: bool,
    id: u64,
    revision: u64,
}
#[derive(Default)]
pub struct Filters {
    history: VecDeque<String>,
    pub running: bool,
}

impl Editor {
    pub fn can_filter(&self) -> bool {
        let d = self.doc();
        !d.readonly
            && d.table.is_none()
            && d.reader.is_none()
            && d.image.is_none()
            && !d.showing_vector()
            && d.pager.is_none()
    }
    pub(super) fn ask_filter(&mut self) {
        if !self.can_filter() {
            self.status = "Filter works on an editable text document".into();
            return;
        }
        let target = if self.doc().selection().is_some() {
            "selection"
        } else {
            "whole document"
        };
        let last = self.filters.history.front().map_or("", String::as_str);
        self.dialog = Some(
            Dialog::new(
                Kind::Filter,
                "Filter Through Command",
                &format!("Send the {target} to this command and replace it with the output."),
                &["Run", "Cancel"],
            )
            .field("Command:", last),
        )
    }
    pub(super) fn start_filter(&mut self, cmd: &str) -> Vec<Effect> {
        let cmd = cmd.trim();
        if cmd.is_empty() || !self.can_filter() {
            return vec![];
        }
        let d = self.doc();
        let (start, end) = d.selection().unwrap_or_else(|| (Pos::ZERO, d.buffer.end()));
        let task = Filter {
            command: cmd.into(),
            cwd: d
                .path
                .as_ref()
                .and_then(|p| p.parent())
                .map_or_else(|| self.root.clone(), PathBuf::from),
            buffer: d.buffer.clone(),
            start,
            end,
            newline: d.selection().is_none() && d.format.final_newline,
            id: d.id,
            revision: d.text_revision(),
        };
        self.filters.history.retain(|old| old != cmd);
        self.filters.history.truncate(19);
        self.filters.history.push_front(cmd.into());
        self.filters.running = true;
        self.status = format!("Running {}…", crate::width::take_cells(cmd, 60));
        vec![Effect::Filter(task)]
    }
    pub fn filter_done(&mut self, task: Filter, result: Result<String, String>) {
        self.filters.running = false;
        let text = match result {
            Ok(s) => s,
            Err(msg) => {
                self.status = msg;
                return;
            }
        };
        let d = self.doc();
        if d.id == task.id && d.table.is_some() {
            self.status = "The document is not showing text — nothing was replaced".into();
            return;
        }
        if !self.can_filter()
            || d.id != task.id
            || d.text_revision() != task.revision
            || d.buffer != task.buffer
        {
            self.status =
                "The document changed while the command ran — nothing was replaced".into();
            return;
        }
        let text = normalize(&text);
        let old = d.buffer.range(task.start, task.end);
        let out = if old.ends_with('\n') {
            &text
        } else {
            text.strip_suffix('\n').unwrap_or(&text)
        };
        let n = out.lines().count();
        let v = self.layout().view;
        let d = self.doc_mut();
        d.select(task.start, task.end);
        d.insert(out, Edit::Other);
        d.anchor = Some(task.start);
        d.update_desired(v);
        self.ensure_visible();
        self.status = format!(
            "Replaced with {n} line{} of output",
            if n == 1 { "" } else { "s" }
        )
    }
}
