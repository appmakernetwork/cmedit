//! A live report is an ordinary read-only document. Clock ticks refresh
//! the text in place. Neither closing a terminal nor jumping to its output
//! discards the document or changes the editor's other tabs.
use super::{Editor, Effect};
use crate::{
    buffer::Buffer,
    dialog::{Dialog, Kind},
    document::{Document, Generated},
    input::Key,
    terminal::{Request, Signal, report},
};

const HINT: &str = "Terminal Activity — live · Enter jump · r rerun · c copy · k interrupt · e CSV";

impl Editor {
    pub(super) fn open_activity(&mut self) -> Vec<Effect> {
        self.terminal.focused = false;
        self.explorer.focused = false;
        self.panel.visible = false;
        if self.terminal.maximized {
            self.terminal.maximized = false;
            self.layout_terminal();
        }
        if let Some(i) = self.docs.iter().position(Document::is_activity) {
            self.switch(i);
        } else {
            let mut doc = Document::default();
            doc.generated = Generated::Activity(Box::default());
            doc.label = Some(format!("{}.md", report::TITLE));
            doc.readonly = true;
            self.install(doc, false);
        }
        self.status = HINT.into();
        vec![Effect::Terminal(Request::Report)]
    }
    /// Rebuild only while visible. No user edit, navigation stop, undo
    /// record or filesystem identity is created by a refresh.
    pub fn refresh_activity(&mut self, unix: u64, zone: i32, fresh: bool) {
        if !self.doc().is_activity() {
            return;
        }
        let report = self.terminal.report(unix, zone);
        let view = self.layout().view;
        let doc = self.doc_mut();
        let Generated::Activity(old) = &doc.generated else {
            return;
        };
        let line = doc.cursor.line;
        let new = old
            .get(line)
            .map_or(line, |k| k.relocate(line, &report.lines));
        let delta = new as isize - line as isize;
        let (buffer, _) = Buffer::from_file(&report.text);
        let count = buffer.lines();
        doc.cursor.line = new;
        doc.cursor = buffer.clamp(doc.cursor);
        doc.anchor = doc.anchor.and_then(|mut p| {
            p.line = p.line.checked_add_signed(delta)?;
            (p.line < count).then(|| buffer.clamp(p))
        });
        let top = doc.top.line.saturating_add_signed(delta);
        doc.top.line =
            top.min(count.saturating_sub(if delta == 0 { 1 } else { view.height.max(1) }));
        doc.buffer = buffer;
        doc.generated = Generated::Activity(report.lines.into_boxed_slice());
        doc.mark_saved();
        doc.revision = doc.revision.wrapping_add(1);
        if view.wrap {
            let at = crate::buffer::Pos::new(doc.top.line, doc.buffer.len(doc.top.line));
            doc.top.segment = doc.top.segment.min(doc.row_at(at, view).segment);
        }
        doc.update_desired(view);
        if fresh && self.status.is_empty() {
            self.status = HINT.into()
        }
    }

    fn open_command_history(&mut self) {
        let index = self
            .docs
            .iter()
            .position(|d| matches!(d.generated, Generated::Commands));
        if let Some(i) = index {
            self.switch(i);
            if self.doc().modified() {
                self.status =
                    "Command history has edits — save or close it before refreshing".into();
                return;
            }
        }
        let (csv, count) = self.terminal.activity_csv();
        let (buffer, _) = Buffer::from_file(&csv);
        let mut doc = Document::new(buffer, Default::default());
        doc.label = Some("terminal-activity.csv".into());
        doc.generated = Generated::Commands;
        if let Err(error) = doc.open_table() {
            self.error(error.into());
            return;
        }
        if let Some(i) = index {
            doc.id = self.docs[i].id;
            doc.revision = self.docs[i].revision.wrapping_add(1);
            self.docs[i] = doc;
            self.ensure_visible();
        } else {
            self.install(doc, false)
        }
        self.status = format!(
            "{count} finished command{} — Save As (Ctrl+Shift+S) keeps the table",
            if count == 1 { "" } else { "s" }
        );
    }

    pub(super) fn activity_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        if *key == Key::Esc && self.doc().selection().is_none() {
            return self.file_key(&Key::Ctrl('w'));
        }
        if *key == Key::Char('e') {
            self.open_command_history();
            return Some(vec![]);
        }
        if !matches!(key, Key::Enter | Key::Char('r' | 'c' | 'k' | 'K')) {
            return None;
        }
        let Generated::Activity(lines) = &self.doc().generated else {
            return None;
        };
        let line = lines
            .get(self.doc().cursor.line)
            .copied()
            .unwrap_or_default();
        Some(self.activity_action(line, key))
    }
    fn activity_action(&mut self, line: report::Line, key: &Key) -> Vec<Effect> {
        let id = line.terminal;
        if id == 0 {
            return vec![];
        }
        let command = self.terminal.report_run(line);
        if *key == Key::Char('c') {
            let Some(r) = command else { return vec![] };
            if r.name.is_empty() {
                self.status = "The command line is not known".into();
                return vec![];
            }
            self.clipboard.clone_from(&r.name);
            self.status = "Copied the command line".into();
            return vec![Effect::Copy];
        }
        if command.is_none() && matches!(key, Key::Enter | Key::Char('r')) {
            return vec![];
        }
        let Some(index) = self.terminal.tabs.iter().position(|t| t.id == id) else {
            self.status = if *key == Key::Enter {
                "That terminal is closed — its output is gone"
            } else {
                "That terminal is closed"
            }
            .into();
            return vec![];
        };
        let t = &self.terminal.tabs[index];
        let number = index + 1;
        match key {
            Key::Enter => {
                let output = command.and_then(|r| r.line);
                self.reveal_terminal(index);
                let t = &mut self.terminal.tabs[index];
                if let Some(line) = output {
                    if line < t.vt.first() {
                        self.status = "That output has left the scrollback".into();
                    } else if t.vt.alternate() {
                        self.status = "Leave the full-screen program to see scrollback".into();
                    } else {
                        t.offset = t.vt.live_top().saturating_sub(line).min(t.vt.max_scroll());
                        t.blocks.jump = None;
                        t.selection = None;
                    }
                } else {
                    self.status =
                        "Without shell integration the start of this command's output is unknown"
                            .into();
                }
            }
            Key::Char('r') => {
                let Some(r) = command else { return vec![] };
                if r.name.is_empty() {
                    self.status = "The command line is not known".into();
                } else if t.exit.is_some() {
                    self.status = format!("Terminal {number}'s shell has exited");
                } else if t.stats.job.is_some()
                    || t.paused
                    || t.blocks.rerunning
                    || t.vt.alternate()
                {
                    self.status = format!("Terminal {number} is running a command");
                } else {
                    let verified =
                        r.trusted && r.line.is_some() && !r.name.contains(char::is_control);
                    let mut bytes = if verified {
                        if !t.empty_prompt() {
                            self.status = "Rerun skipped: the prompt has input".into();
                            return vec![];
                        }
                        r.name.as_bytes().to_vec()
                    } else {
                        self.status = if r.line.is_some() {
                            "Typed, not run: the shell integration did not report this command line — check it, then Enter"
                        } else {
                            "Typed, not run: without shell integration the command line is an estimate — check it, then Enter"
                        }.into();
                        r.name
                            .chars()
                            .filter(|c| !c.is_control())
                            .collect::<String>()
                            .into_bytes()
                    };
                    if verified {
                        bytes.push(b'\r');
                    }
                    if bytes.is_empty() {
                        return vec![];
                    }
                    self.reveal_terminal(index);
                    let t = &mut self.terminal.tabs[index];
                    t.selection = None;
                    t.offset = 0;
                    t.blocks.jump = None;
                    t.blocks.rerunning = verified;
                    return vec![Effect::Terminal(Request::Rerun(id, bytes))];
                }
            }
            Key::Char('k' | 'K') => {
                let Some(job) = &t.stats.job else {
                    self.status = format!("Nothing is running in Terminal {number}");
                    return vec![];
                };
                let name = if job.name.is_empty() {
                    "the running command".to_owned()
                } else {
                    job.name
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(60)
                        .collect()
                };
                if *key == Key::Char('K') {
                    let mut dialog = Dialog::new(
                        Kind::TerminalKill(id, job.id),
                        "Kill Command",
                        &format!(
                            "Kill {name} in Terminal {number} (SIGKILL)?\nIt cannot clean up after itself."
                        ),
                        &["Kill", "Cancel"],
                    );
                    dialog.focus = 1;
                    self.dialog = Some(dialog);
                } else {
                    self.status = format!("Sent SIGINT to {name}");
                    return vec![Effect::Terminal(Request::SignalRun(
                        id,
                        job.id,
                        Signal::Interrupt,
                    ))];
                }
            }
            _ => {}
        }
        vec![]
    }
    fn reveal_terminal(&mut self, index: usize) {
        self.terminal.active = index;
        self.focus_terminal();
        self.layout_terminal();
    }
    pub(super) fn confirm_activity_kill(&mut self, id: u64, run: u64) -> Vec<Effect> {
        if self
            .terminal
            .by_id(id)
            .is_some_and(|t| t.exit.is_none() && t.stats.current() == Some(run))
        {
            vec![Effect::Terminal(Request::SignalRun(id, run, Signal::Kill))]
        } else {
            self.status = "That command has finished".into();
            vec![]
        }
    }
}
