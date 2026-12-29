//! Terminal problem scans run away from the UI. Never open or stat an
//! unbounded number of paths in response to child output.
use crate::{
    editor::Editor,
    jobs::Worker,
    lint::{self, Problem},
    terminal::Tab,
};
use std::{collections::HashMap, path::PathBuf};

struct Report {
    source: (u64, String),
    manual: bool,
    failed: bool,
    items: Vec<Problem>,
    unresolved: bool,
}
#[derive(Default)]
pub(super) struct Scans(Worker<Report>);
impl Scans {
    pub fn running(&self) -> bool {
        self.0.running()
    }
    pub fn start(&mut self, t: &mut Tab, manual: bool) {
        t.blocks.reported = t.blocks.finished;
        let output = if manual {
            t.selected()
                .or_else(|| t.last_output(10_000))
                .unwrap_or_else(|| t.vt.all_text())
        } else {
            t.last_output(10_000).unwrap_or_default()
        };
        let block = t.blocks.completed();
        let failed = block.and_then(|b| b.exit).is_some_and(|n| n != 0);
        let source = (t.id, block.map(|b| b.command.clone()).unwrap_or_default());
        let cwd = t.cwd.clone();
        self.0.start(move |stop, tx| {
            let mut items = lint::parse_errors(&output);
            if !failed
                && !manual
                && !items.iter().any(|p| {
                    let s = p.diag.message.to_ascii_lowercase();
                    ["error", "warning", "exception"]
                        .iter()
                        .any(|w| s.contains(w))
                })
            {
                items.clear()
            }
            let had_paths = !items.is_empty();
            let mut paths = HashMap::<PathBuf, Option<PathBuf>>::new();
            items.retain_mut(|p| {
                if stop.stopped() {
                    return false;
                }
                if paths.len() >= 100 && !paths.contains_key(&p.path) {
                    return false;
                }
                let found = paths.entry(p.path.clone()).or_insert_with(|| {
                    crate::terminal::alternatives(&p.path).find_map(|candidate| {
                        let full = if candidate.starts_with("~") {
                            super::expand(candidate)
                        } else {
                            cwd.join(candidate)
                        };
                        full.canonicalize().ok().filter(|p| p.is_file())
                    })
                });
                if let Some(path) = found {
                    p.path = path.clone();
                    true
                } else {
                    false
                }
            });
            if !stop.stopped() {
                let _ = tx.send(Report {
                    source,
                    manual,
                    failed,
                    unresolved: had_paths && items.is_empty(),
                    items,
                });
            }
        });
    }
    pub fn pump(&mut self, e: &mut Editor) -> bool {
        for t in &mut e.terminal.tabs {
            if t.blocks.reported != t.blocks.finished {
                self.start(t, false)
            }
        }
        if let Some(r) = self.0.receive()
            && e.terminal.by_id(r.source.0).is_some()
        {
            e.terminal_problems(r.source, r.items, r.manual, r.failed);
            if r.manual && r.unresolved {
                e.status = "The diagnostics name no file found on disk".into();
            }
            return true;
        }
        false
    }
}
pub fn open_url(url: String, worker: &mut Worker<Result<(), String>>) {
    if !matches!(
        crate::terminal::Link::parse(&url),
        Some(crate::terminal::Link::Url(_))
    ) {
        return;
    }
    worker.start(move |stop, tx| {
        use std::{
            process::Command,
            time::{Duration, Instant},
        };
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let mut cmd = Command::new(program);
        cmd.arg(url);
        let output = crate::platform::process::capture(
            &mut cmd,
            &[],
            Instant::now() + Duration::from_secs(10),
            65536,
            &stop,
        );
        let result = match output {
            Ok(out) if out.status.success() => Ok(()),
            Ok(_) => Err("Could not open URL".into()),
            Err(err) => Err(err.to_string()),
        };
        let _ = tx.send(result);
    })
}
