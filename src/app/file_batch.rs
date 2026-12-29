//! Batch decisions and publication live at the IO boundary. Observe the
//! destination before starting a job and recheck its stamp on replacement.
use super::{Editor, Jobs, apply, folder};
use crate::browser::Operation;
use std::{
    io,
    path::{Path, PathBuf},
};
pub(super) enum FileEvent {
    Progress(Progress),
    Done(Vec<FileResult>, bool, Report),
}
#[derive(Default)]
pub(super) struct Report {
    dest: PathBuf,
    skipped: usize,
    leftovers: Vec<(PathBuf, String)>,
}
pub(super) struct Progress {
    moving: bool,
    index: usize,
    count: usize,
    done: u64,
    total: u64,
}
fn name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
}
impl Report {
    fn message(&self, results: &[FileResult], cancelled: bool) -> Option<Result<String, String>> {
        let (source, _, moving) = results.first()?.0.transfer()?;
        let (verb, action) = if moving {
            ("Moved", "move")
        } else {
            ("Copied", "copy")
        };
        let total = results.len();
        let done = results.iter().filter(|(_, r)| r.is_ok()).count();
        let failed = total - done;
        let mut msg = if cancelled {
            format!("Cancelled: {} {done} of {total}", verb.to_lowercase())
        } else if let Some((op, err)) = results
            .iter()
            .find_map(|(op, r)| r.as_ref().err().map(|err| (op, err)))
        {
            let extra = if failed > 1 {
                format!(" (+{} more)", failed - 1)
            } else {
                String::new()
            };
            format!(
                "{verb} {done} of {total}; could not {action} {}: {err}{extra}",
                name(op.transfer()?.0)
            )
        } else {
            let what = if done == 1 {
                format!("“{}”", name(source))
            } else {
                format!("{done} items")
            };
            format!("{verb} {what} to “{}”", name(&self.dest))
        };
        if self.skipped > 0 {
            msg.push_str(&format!("; skipped {}", self.skipped));
        }
        if let Some((p, why)) = self.leftovers.first() {
            msg.push_str(&format!("; left behind: {} ({why})", p.display()));
            if self.leftovers.len() > 1 {
                msg.push_str(&format!(" (+{} more)", self.leftovers.len() - 1));
            }
        }
        Some(if cancelled || failed > 0 || !self.leftovers.is_empty() {
            Err(msg)
        } else {
            Ok(msg)
        })
    }
}

type FileResult = (crate::browser::Operation, io::Result<PathBuf>);

pub(super) fn delete_report(results: &[FileResult]) -> Option<Result<String, String>> {
    use crate::browser::Operation;
    let mut failure = None;
    let mut deleted = 0;
    for (op, result) in results {
        let (Operation::Delete(path) | Operation::DeleteTree(path)) = op else {
            return None;
        };
        match result {
            Ok(_) => deleted += 1,
            Err(err) if failure.is_none() => failure = Some((path, err)),
            Err(_) => {}
        }
    }
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    if let Some((path, err)) = failure {
        let why = match err.kind() {
            io::ErrorKind::NotFound => "no longer exists".to_owned(),
            io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
            _ => err.to_string(),
        };
        return Some(Err(format!(
            "Deleted {deleted} of {}; could not delete {}: {why}",
            results.len(),
            name(path)
        )));
    }
    match results {
        [] => None,
        [(Operation::Delete(path) | Operation::DeleteTree(path), _)] => {
            Some(Ok(format!("Deleted {}", name(path))))
        }
        _ => Some(Ok(format!("Deleted {deleted} items"))),
    }
}

fn open_docs<'a>(e: &'a Editor, path: &'a Path) -> impl Iterator<Item = u64> + 'a {
    e.docs
        .iter()
        .filter(move |d| d.path.as_deref() == Some(path))
        .map(|d| d.id)
}

fn collisions(e: &Editor, ops: &[Operation]) -> impl Iterator<Item = crate::browser::Clash> {
    use crate::browser::{Clash, Operation::*};
    let sources: std::collections::BTreeSet<_> = ops
        .iter()
        .filter_map(|op| op.transfer().map(|t| t.0))
        .collect();
    ops.iter().enumerate().filter_map(move |(index, op)| {
        let (Copy(p, d) | Move(p, d)) = op else {
            return None;
        };
        let meta = d.symlink_metadata().ok()?;
        let contains_source = sources
            .range(d.as_path()..)
            .next()
            .is_some_and(|s| s.starts_with(d));
        let unsaved = e
            .docs
            .iter()
            .any(|doc| doc.path.as_ref().is_some_and(|p| p.starts_with(d)) && doc.modified());
        let source = p.symlink_metadata().ok();
        let open = open_docs(e, d).next().is_some()
            || (meta.is_dir()
                && e.docs.iter().any(|doc| {
                    doc.path.as_ref().is_some_and(|path| path.starts_with(d))
                        || doc.folder.as_ref().is_some_and(|f| f.dir.starts_with(d))
                }));
        let can_replace = !contains_source
            && !open
            && (meta.is_file() || meta.is_dir())
            && source.as_ref().is_some_and(|m| m.is_file() || m.is_dir());
        let stamp = meta
            .modified()
            .ok()
            .filter(|_| can_replace)
            .map(|modified| crate::document::Stamp {
                modified,
                len: meta.len(),
            });
        Some(Clash {
            index,
            folder: meta.is_dir(),
            source_folder: source.is_some_and(|m| m.is_dir()),
            stamp,
            contains_source,
            unsaved,
        })
    })
}
/// Metadata belongs to the driver. Never leave missing clipboard entries
/// as runnable steps, or give two steps the same output name.
fn plan(e: &mut Editor, mut ops: Vec<Operation>) -> io::Result<Vec<Operation>> {
    use crate::browser::Operation::*;
    let mut reserved = std::collections::HashSet::new();
    let mut missing = None;
    ops.retain(|op| {
        if let Copy(p, _) | Move(p, _) | Duplicate(p) = op
            && p.symlink_metadata()
                .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
        {
            missing.get_or_insert_with(|| p.clone());
            e.file_skipped += 1;
            return false;
        }
        true
    });
    if let Some(p) = missing {
        e.status = format!("Skipped missing source {}", p.display());
    }
    // Reserve requested names before finding any alternatives.
    let mut change = vec![];
    for (i, op) in ops.iter().enumerate() {
        if let Some((_, dest, _)) = op.transfer()
            && !reserved.insert(dest.to_owned())
        {
            change.push(i);
        }
    }
    for i in change {
        if let Copy(p, d) | Move(p, d) = &mut ops[i] {
            *d = crate::file_ops::copy_name(d, p.is_dir(), &reserved)?;
            reserved.insert(d.clone());
        }
    }
    Ok(ops)
}
pub(super) fn keep_both(mut ops: Vec<Operation>, indices: &[usize]) -> io::Result<Vec<Operation>> {
    let mut reserved = ops
        .iter()
        .filter_map(|op| op.transfer().map(|t| t.1.to_owned()))
        .collect();
    for &i in indices {
        if let Operation::Copy(p, d) | Operation::Move(p, d) = &mut ops[i] {
            *d = crate::file_ops::copy_name(d, p.is_dir(), &reserved)?;
            reserved.insert(d.clone());
        }
    }
    Ok(ops)
}
fn prepare(e: &mut Editor, ops: Vec<Operation>) -> Option<Vec<Operation>> {
    let ops = match plan(e, ops) {
        Ok(ops) => ops,
        Err(err) => {
            e.error(err.to_string());
            return None;
        }
    };
    let clashes = collisions(e, &ops).collect::<Vec<_>>();
    if let Some(c) = clashes.first() {
        let (src, dest, _) = ops[c.index].transfer()?;
        let name = dest.file_name().unwrap_or_default().to_string_lossy();
        let kind = if c.folder { "folder" } else { "file" };
        let mut msg = format!("A {kind} named “{name}” already exists in the destination.");
        if c.unsaved {
            msg.push_str(" It is open with unsaved changes.");
        } else if c.contains_source {
            msg.push_str(" It contains an item being moved or copied.");
        } else if c.folder {
            msg.push_str(if src.is_dir() {
                " Replacing a folder removes everything in it. Folders are not merged."
            } else {
                " Replacing a folder puts this file in its place and removes everything in it."
            });
        } else if c.stamp.is_none() {
            msg.push_str(" This item cannot be replaced while open or linked.");
        }
        let buttons: &[&str] = if c.stamp.is_some() {
            &["Keep Both", "Replace", "Skip", "Cancel"]
        } else {
            &["Keep Both", "Skip", "Cancel"]
        };
        let multiple = clashes.len() > 1;
        if !c.folder && clashes.iter().any(|c| c.folder && c.stamp.is_some()) {
            msg.push_str(
                " Applying Replace to all will also remove entire folders and their contents.",
            );
        }
        let mut dialog = crate::dialog::Dialog::new(
            crate::dialog::Kind::FileClash(ops, clashes),
            "File already exists",
            &msg,
            buttons,
        );
        if multiple {
            dialog = dialog.check("Do the same for the other clashes", false);
            dialog.focus = dialog.buttons_start();
        }
        e.dialog = Some(dialog);
        return None;
    }
    Some(ops)
}
fn execute(
    ops: Vec<Operation>,
    stop: &crate::jobs::Cancellation,
    leftovers: &mut Vec<(PathBuf, String)>,
    mut progress: impl FnMut(Progress),
) -> Vec<FileResult> {
    let mut results = vec![];
    let count = ops.len();
    for (index, op) in ops.into_iter().enumerate() {
        // perform checks cancellation before touching the filesystem. Record
        // unstarted items too so a cancellation retains the original count.
        let moving = op.transfer().is_some_and(|v| v.2);
        let result = crate::file_ops::perform_reported(
            &op,
            stop,
            |done, total| {
                progress(Progress {
                    moving,
                    index,
                    count,
                    done,
                    total,
                })
            },
            leftovers,
        );
        results.push((op, result));
    }
    results
}
pub(super) fn start(e: &mut Editor, jobs: &mut Jobs, ops: Vec<Operation>) {
    if jobs.file.running() {
        if e.naming().is_some_and(|n| n.busy) {
            e.name_finished(Some("A file operation is still running"), false);
        }
        e.status = "A file operation is still running".into();
        return;
    }

    let all_skipped = ops.is_empty();
    let Some(ops) = prepare(e, ops) else {
        return;
    };
    let skipped = std::mem::take(&mut e.file_skipped);
    if ops.is_empty() {
        if all_skipped {
            e.status = format!("Skipped {skipped} items");
        }
        return;
    }
    let dest = ops
        .first()
        .and_then(|op| op.transfer()?.1.parent())
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let mut report = Report {
        dest,
        skipped,
        ..Default::default()
    };
    if let Some((clip, true)) = &e.explorer.clip
        && ops
            .iter()
            .find_map(Operation::transfer)
            .is_some_and(|(s, _, moving)| {
                moving && (s == clip || e.explorer.files.iter().any(|p| p == s))
            })
    {
        e.explorer.clip = None;
        e.explorer.files.clear();
    }
    e.file_stopping = false;
    e.status = "Working…".into();
    e.file_work = true;
    jobs.file.start(move |stop, tx| {
        let mut last = None::<std::time::Instant>;
        let results = execute(ops, &stop, &mut report.leftovers, |progress| {
            if progress.total > 1024 * 1024
                && last.is_none_or(|then| then.elapsed().as_millis() >= 75)
            {
                let _ = tx.try_send(FileEvent::Progress(progress));
                last = Some(std::time::Instant::now())
            }
        });
        let _ = tx.send(FileEvent::Done(results, stop.stopped(), report));
    });
}
pub(super) fn tick(e: &mut Editor, jobs: &mut Jobs) -> bool {
    let Some(event) = jobs.file.receive() else {
        return false;
    };
    if let FileEvent::Progress(Progress {
        moving,
        index,
        count,
        done,
        total,
    }) = event
    {
        if e.file_stopping {
            return true;
        }
        e.status = format!(
            "{} {} of {count} item{} · {} of {} — Esc to cancel",
            if moving { "Moving" } else { "Copying" },
            index + 1,
            if count == 1 { "" } else { "s" },
            crate::file_ops::describe_bytes(done),
            crate::file_ops::describe_bytes(total)
        );
        return true;
    }
    if let FileEvent::Done(results, cancelled, report) = event {
        let summary = report.message(&results, cancelled);
        e.file_stopping = false;
        e.file_work = false;
        jobs.file.cancel();
        let mut refresh = vec![];
        let mut last = None;
        let mut error = None;
        let deletion = delete_report(&results);
        let mut done = 0;
        let mut verb = "Updated";
        for (op, result) in results {
            use crate::browser::Operation;
            verb = match op {
                Operation::Move(..) => "Moved",
                Operation::Copy(..) | Operation::Duplicate(_) => "Copied",
                Operation::Delete(_) | Operation::DeleteTree(_) => "Deleted",
                Operation::Rename(..) => "Renamed",
                _ => "Created",
            };
            match result {
                Ok(path) => {
                    done += 1;
                    for effect in e.file_op_done(op, path.clone()) {
                        if !refresh.contains(&effect) {
                            refresh.push(effect)
                        }
                    }
                    last = Some(path)
                }
                Err(err) => error = Some(err),
            }
        }
        let naming = e.naming().is_some_and(|n| n.busy);
        let mut name_status = None;
        if naming {
            let gone = error
                .as_ref()
                .is_some_and(|err| err.kind() == io::ErrorKind::NotFound);
            let refusal = error.as_ref().map(|err| match err.kind() {
                io::ErrorKind::AlreadyExists => "That name is taken".to_string(),
                io::ErrorKind::NotFound => {
                    "File is no longer there — nothing was renamed".to_string()
                }
                _ => format!("Could not change name: {err}"),
            });
            e.name_finished(refusal.as_deref(), gone);
            name_status = refusal.or_else(|| {
                last.as_ref().map(|path| {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    if verb == "Renamed" {
                        format!("Renamed to {name}")
                    } else {
                        format!("Created {name}")
                    }
                })
            });
        }
        apply(e, refresh, jobs);
        if let Some(path) = &last
            && let Some(t) = &mut e.explorer.panel
        {
            t.reveal(path)
        }
        if let Some(f) = e.doc().folder.as_ref()
            && (!naming || f.naming.is_none())
        {
            let dir = f.dir.clone();
            let focused = e.explorer.focused;
            folder::open(e, dir, crate::folder::Visit::Refresh);
            e.explorer.focused = focused;
            if let Some(path) = &last
                && let Some(f) = e.doc_mut().folder.as_mut()
                && path.exists()
            {
                f.reveal(path);
                e.ensure_visible()
            }
        }
        if let Some(summary) = summary {
            match summary {
                Ok(note) => e.status = note,
                Err(note) => {
                    if (e.doc().folder.is_some() || e.explorer.focused)
                        && e.dialog.is_none()
                        && !e.terminal.focused
                        && e.explorer.modal.is_none()
                    {
                        e.dialog = Some(crate::dialog::Dialog::new(
                            crate::dialog::Kind::Message,
                            "File operation",
                            &note,
                            &["OK"],
                        ));
                    }
                    e.status = note;
                }
            }
        } else if cancelled {
            e.status = "Cancelled".into()
        } else if let Some(note) = name_status {
            e.status = note;
        } else if let Some(report) = deletion {
            match report {
                Ok(message) => e.status = message,
                Err(message) => e.error(message),
            }
        } else if let Some(err) = error {
            e.error(format!("File operation failed: {err}"))
        } else if e.doc().folder.is_some() {
            e.status = format!("{verb} {done} item(s)")
        }
    }

    true
}

#[cfg(test)]
#[path = "../../tests/original/file_plan.rs"]
pub(crate) mod original_file_plan;
