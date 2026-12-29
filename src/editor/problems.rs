//! Only the active document needs attached underline spans. Compiler
//! locations remain available across files, with navigation in output order.
use super::{Editor, Effect};
use crate::{
    buffer::Pos,
    input::{Button, Key},
    lint::{Diagnostic, Problem, Severity, Tool},
    width,
};
use std::path::{Path, PathBuf};

struct Pending {
    id: u64,
    revision: u64,
    path: PathBuf,
    items: Vec<Diagnostic>,
}
pub struct Issues {
    pub terminal: Vec<Problem>,
    pub source: Option<(u64, String)>,
    pub index: Option<usize>,
    pub attached: Vec<Diagnostic>,
    current: Option<(u64, u64, Option<PathBuf>)>,
    pub badge: String,
    pub tools: [Option<bool>; 6],
    pub versions: [Option<String>; 6],
    parked: std::collections::VecDeque<Pending>,
}
impl Default for Issues {
    fn default() -> Self {
        Self {
            terminal: vec![],
            source: None,
            index: None,
            attached: vec![],
            current: None,
            badge: String::new(),
            tools: [Some(false); 6],
            versions: Default::default(),
            parked: Default::default(),
        }
    }
}

impl Issues {
    pub(crate) fn park(&mut self, id: u64, revision: u64, path: PathBuf, items: Vec<Diagnostic>) {
        self.parked.retain(|p| p.id != id);
        self.parked.truncate(7);
        self.parked.push_front(Pending {
            id,
            revision,
            path,
            items,
        });
    }
    pub(crate) fn clear_parked(&mut self) {
        self.parked.clear();
    }
    pub fn at_line(&self, line: usize) -> &[Diagnostic] {
        let items = &self.attached;
        let start = items.partition_point(|d| d.pos.line < line);
        let end = items.partition_point(|d| d.pos.line <= line);
        &items[start..end]
    }
    pub fn at(&self, pos: Pos) -> Option<&Diagnostic> {
        self.at_line(pos.line)
            .iter()
            .filter(|d| (d.span.0..d.span.1).contains(&pos.col))
            .min_by_key(|d| (d.severity, d.pos.col))
    }
    fn update_badge(&mut self) {
        if self.attached.is_empty() {
            self.badge.clear();
            return;
        }
        let mut names = vec![];
        for tool in crate::lint::TOOLS.into_iter().chain([Tool::Terminal]) {
            if self.attached.iter().any(|d| d.tool == tool) {
                names.push(tool.name());
            }
        }
        let errors = self
            .attached
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
        // The status zone has only two counts. Keep the full severity
        // on each diagnostic for its underline, gutter and description.
        let warnings = self.attached.len() - errors;
        self.badge = format!("{}: {errors}E {warnings}W  ", names.join("+"));
    }
    pub fn on_path(&self, id: u64, rev: u64, path: Option<&Path>) -> bool {
        self.current
            .as_ref()
            .is_some_and(|(i, r, p)| id == *i && *r == rev && p.as_deref() == path)
    }
}
impl Editor {
    pub fn sync_issues(&mut self) -> bool {
        let d = &self.docs[self.active];
        if let Some(i) = self.issues.parked.iter().position(|item| item.id == d.id)
            && let Some(mut pending) = self.issues.parked.remove(i)
            && self.config.lint
            && pending.revision == d.revision
            && d.path.as_ref() == Some(&pending.path)
        {
            pending.items.retain(|item| {
                item.tool != Tool::Terminal && self.config.lint_tools[item.tool as usize]
            });
            self.attach_issues(pending.items);
            return true;
        }
        if self.issues.on_path(d.id, d.revision, d.path.as_deref()) {
            return false;
        }
        if self.issues.current.is_none()
            && self.issues.attached.is_empty()
            && self.issues.terminal.is_empty()
        {
            return false;
        }
        self.attach_issues(Vec::new());
        true
    }
    pub fn attach_issues(&mut self, mut live: Vec<Diagnostic>) {
        let d = self.doc();
        if d.table.is_none() && d.reader.is_none() && d.image.is_none() && d.pager.is_none() {
            if let Some(path) = d.path.as_ref() {
                live.extend(
                    self.issues
                        .terminal
                        .iter()
                        .filter(|p| &p.path == path)
                        .map(|p| p.diag.clone()),
                );
            }
            for diag in &mut live {
                diag.attach(&d.buffer)
            }
        } else {
            live.clear()
        }
        live.sort_by_key(|d| (d.pos, d.severity));
        self.issues.current = Some((d.id, d.revision, d.path.clone()));
        self.issues.attached = live;
        self.issues.update_badge()
    }
    pub fn terminal_problems(
        &mut self,
        source: (u64, String),
        items: Vec<Problem>,
        manual: bool,
        failed: bool,
    ) {
        if items.is_empty() {
            if !manual && (self.issues.source.as_ref() != Some(&source) || failed) {
                return;
            }
            self.status = "No problems found in terminal output".into()
        } else {
            self.status = crate::lint::summary(&items)
        }
        self.issues.terminal = items;
        self.issues.index = None;
        self.issues.source = Some(source);
        let live = self
            .issues
            .attached
            .iter()
            .filter(|d| d.tool != Tool::Terminal)
            .cloned()
            .collect();
        self.attach_issues(live)
    }
    pub fn next_problem(&mut self, back: bool) -> Vec<Effect> {
        self.sync_issues();
        let p = &mut self.issues;
        if !p.terminal.is_empty() {
            let n = p.terminal.len();
            let index = p.index.map_or(if back { n - 1 } else { 0 }, |i| {
                if back { (i + n - 1) % n } else { (i + 1) % n }
            });
            p.index = Some(index);
            let problem = &p.terminal[index];
            let target = Effect::Problem(problem.path.clone(), problem.diag.pos);
            self.push_navigation();
            return vec![target];
        }
        let pos = self.doc().cursor;
        let ds = &self.issues.attached;
        let target = if back {
            ds.iter().rev().find(|d| d.pos < pos).or(ds.last())
        } else {
            ds.iter().find(|d| d.pos > pos).or(ds.first())
        };
        if let Some(d) = target {
            let pos = d.pos;
            self.push_navigation();
            self.go_problem(pos)
        } else {
            self.status = "No problems".into()
        }
        vec![]
    }
    pub fn go_problem(&mut self, pos: Pos) {
        self.explorer.focused = false;
        self.terminal.focused = false;
        self.panel.visible = false;
        self.doc_mut().leave_rtf();
        self.doc_mut().goto_text(pos);
        self.sync_issues();
        self.status = self
            .issues
            .at(self.doc().cursor)
            .map_or_else(String::new, Diagnostic::describe);
        self.ensure_visible()
    }
    pub(super) fn problem_key(&mut self, key: &Key) -> Option<Vec<Effect>> {
        if let Key::Function(8, m) = key {
            return Some(self.next_problem(m.shift));
        }
        if let Key::Mouse(m) = key
            && m.button == Button::Left
            && m.pressed
            && !m.drag
            && m.y + 2 == self.rows
            && !self.issues.badge.is_empty()
        {
            let right = self.status_bar().2;
            let x = self.cols.saturating_sub(width::cells(&right))
                + right
                    .find(&self.issues.badge)
                    .map_or(0, |i| width::cells(&right[..i]));
            if (x..x + width::cells(&self.issues.badge)).contains(&m.x) {
                return Some(self.next_problem(m.mods.shift));
            }
        }
        None
    }
}
pub fn covering(ds: &[Diagnostic], col: usize) -> Option<Severity> {
    ds.iter()
        .filter(|d| (d.span.0..d.span.1).contains(&col))
        .map(|d| d.severity)
        .min()
}
