//! Scan open snapshots before walking the workspace. As with quick-open,
//! replacing the request cancels the old walk and disconnects its sender.
use super::search;
use crate::{
    buffer::{Buffer, Pos},
    definition::{Language, MAX_LINE, MAX_RESULTS},
    editor::Editor,
    jobs::{Cancellation, Worker},
    picker::{Choice, Entry},
    search_panel::Version,
    workspace,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::mpsc::SyncSender,
};

#[cfg(test)]
#[path = "../../tests/original/definitions.rs"]
pub(crate) mod original;

pub(super) fn tick(e: &mut Editor, worker: &mut Worker<Vec<Entry>>) -> bool {
    let mut repaint = false;
    if worker.running() && e.picker.as_ref().is_none_or(|p| p.definition.is_none()) {
        worker.cancel();
    }
    if worker.running() {
        for _ in 0..8 {
            let Some(entries) = worker.receive() else {
                break;
            };
            if let Some(p) = e.picker.as_mut() {
                p.add_definitions(entries);
                repaint = true;
            }
        }
        if !worker.running()
            && let Some(p) = e.picker.as_mut()
            && p.definition.is_some()
        {
            p.walking = false;
            repaint = true
        }
    }
    repaint
}

struct Scan {
    name: String,
    root: PathBuf,
    stop: Cancellation,
    tx: SyncSender<Vec<Entry>>,
    total: usize,
}
impl Scan {
    fn file(&mut self, path: &Path, buf: Buffer, version: Version, lang: Language) -> bool {
        let mut results = Vec::new();
        let label = path
            .strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy();
        let len = self.name.chars().count();
        let complete = buf.visit_lines(
            MAX_LINE,
            || self.stop.stopped(),
            |i, line| {
                if let Some(line) = line
                    && let Some(col) = lang.find(&self.name, line)
                {
                    let location = format!("{label}:{}", i + 1);
                    let excerpt: String = line
                        .trim_matches(crate::width::break_space)
                        .chars()
                        .take(160)
                        .map(|c| if c == '\t' { ' ' } else { c })
                        .collect();
                    results.push(Entry {
                        label: format!("{location}  {excerpt}"),
                        choice: Choice::Definition(Box::new(crate::picker::Definition {
                            path: path.into(),
                            pos: Pos::new(i, col),
                            len,
                            location_bytes: location.len(),
                            version,
                        })),
                    });
                    self.total += 1;
                    if self.total == MAX_RESULTS {
                        return false;
                    }
                    if results.len() == 32 && self.tx.send(std::mem::take(&mut results)).is_err() {
                        return false;
                    }
                }
                true
            },
        );
        !self.stop.stopped() && (results.is_empty() || self.tx.send(results).is_ok()) && complete
    }
}

pub(super) fn start(e: &Editor, name: String, root: PathBuf, worker: &mut Worker<Vec<Entry>>) {
    let opened = search::inputs(e);
    worker.start(move |stop, tx| {
        let mut scan = Scan {
            name,
            root: root.clone(),
            stop: stop.clone(),
            tx,
            total: 0,
        };
        let mut seen = HashSet::new();
        for (p, version, buf) in opened {
            if stop.stopped() {
                return;
            }
            if let Some(lang) = Language::from_path(&p)
                && !scan.file(&p, buf, version, lang)
            {
                return;
            }
            seen.insert(p);
        }
        workspace::walk(&root, &stop, |p| {
            if seen.contains(&p) {
                return true;
            }
            let Some(lang) = Language::from_path(&p) else {
                return true;
            };
            let Some((buf, version)) = search::load_for_search(&p) else {
                return true;
            };
            scan.file(&p, buf, version, lang)
        });
    })
}
pub(super) fn current(e: &Editor, path: &Path, version: Version) -> bool {
    let open = e.docs.iter().find(|d| d.path.as_deref() == Some(path));
    match version {
        Version::Document(..) => false,
        Version::Open(id, revision) => open.is_some_and(|d| d.id == id && d.revision == revision),
        Version::Disk(stamp) => {
            open.is_none() && crate::file::stamp(path).ok().flatten() == Some(stamp)
        }
    }
}
