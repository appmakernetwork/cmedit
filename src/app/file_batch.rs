//! Batch decisions and publication live at the IO boundary. Observe the
//! destination before starting a job and recheck its stamp on replacement.
use super::{Editor, Jobs, apply, file, folder};
use crate::{browser::Operation, document::Stamp};
use std::{
    io,
    path::{Path, PathBuf},
};
pub(super) enum FileEvent {
    Progress(u64, u64),
    Done(Vec<FileResult>, bool),
}
type FileResult = (crate::browser::Operation, io::Result<PathBuf>);

pub(super) fn delete_report(results: &[FileResult]) -> Option<Result<String, String>> {
    use crate::browser::Operation;
    let mut failure = None;
    let mut deleted = 0;
    for (op, result) in results {
        let Operation::Delete(path) = op else {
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
        [(Operation::Delete(path), _)] => Some(Ok(format!("Deleted {}", name(path)))),
        _ => Some(Ok(format!("Deleted {deleted} items"))),
    }
}

fn open_docs<'a>(e: &'a Editor, path: &'a Path) -> impl Iterator<Item = u64> + 'a {
    e.docs
        .iter()
        .filter(move |d| d.path.as_deref() == Some(path))
        .map(|d| d.id)
}

fn collisions<'a>(
    e: &'a Editor,
    ops: &'a [Operation],
) -> impl Iterator<Item = (usize, String, Option<Stamp>)> + 'a {
    use crate::browser::Operation::{Copy, Move};
    ops.iter().enumerate().filter_map(|(i, op)| {
        if let Copy(p, d) | Move(p, d) = op
            && (d.exists() || d.is_symlink())
        {
            let can_replace = !d.is_symlink()
                && p.is_file()
                && !p.is_symlink()
                && open_docs(e, d).next().is_none();
            let stamp = if can_replace {
                file::stamp(d).ok().flatten()
            } else {
                None
            };
            Some((
                i,
                d.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                stamp,
            ))
        } else {
            None
        }
    })
}
pub(super) fn keep_both(
    mut ops: Vec<Operation>,
    i: usize,
    path: &Path,
) -> io::Result<Vec<Operation>> {
    let dest = crate::file_ops::available_copy(path)?;
    if let Operation::Copy(_, p) | Operation::Move(_, p) = &mut ops[i] {
        *p = dest;
    }
    Ok(ops)
}
fn prepare(e: &mut Editor, ops: Vec<Operation>) -> Option<Vec<Operation>> {
    let collision = collisions(e, &ops).next();
    if let Some((i, name, stamp)) = collision {
        let buttons: &[&str] = if stamp.is_some() {
            &["Keep Both", "Replace", "Cancel"]
        } else {
            &["Keep Both", "Cancel"]
        };
        e.dialog = Some(crate::dialog::Dialog::new(
            crate::dialog::Kind::FileClash(ops, i, stamp),
            "File already exists",
            &format!("{name} already exists in the destination."),
            buttons,
        ));
        return None;
    }

    Some(ops)
}
fn execute(
    ops: Vec<Operation>,
    stop: &crate::jobs::Cancellation,
    mut progress: impl FnMut(u64, u64),
) -> Vec<FileResult> {
    let mut results = vec![];
    for op in ops {
        if stop.stopped() {
            break;
        }
        let result = crate::file_ops::perform(&op, stop, &mut progress);
        results.push((op, result));
    }
    results
}
pub(super) fn start(e: &mut Editor, jobs: &mut Jobs, ops: Vec<Operation>) {
    if jobs.file.running() {
        if e.naming().is_some_and(|n| n.busy) {
            e.name_finished(Some("A file operation is already running"), false);
        }
        e.status = "A file operation is already running".into();
        return;
    }

    let Some(ops) = prepare(e, ops) else {
        return;
    };
    e.status = "Working…".into();
    e.file_work = true;
    jobs.file.start(move |stop, tx| {
        let mut last = None::<std::time::Instant>;
        let results = execute(ops, &stop, |done, total| {
            if total > 1024 * 1024 && last.is_none_or(|then| then.elapsed().as_millis() >= 75) {
                let _ = tx.try_send(FileEvent::Progress(done, total));
                last = Some(std::time::Instant::now())
            }
        });
        let _ = tx.send(FileEvent::Done(results, stop.stopped()));
    });
}
pub(super) fn tick(e: &mut Editor, jobs: &mut Jobs) -> bool {
    let Some(event) = jobs.file.receive() else {
        return false;
    };
    if let FileEvent::Progress(done, total) = event {
        e.status = format!(
            "Copying {} of {}   Esc to cancel",
            crate::file_ops::describe_bytes(done),
            crate::file_ops::describe_bytes(total)
        );
        return true;
    }
    if let FileEvent::Done(results, cancelled) = event {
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
                Operation::Delete(_) => "Deleted",
                Operation::Rename(..) => "Renamed",
                _ => "Created",
            };
            match result {
                Ok(path) => {
                    done += 1;
                    if matches!(op, Operation::Move(..))
                        && e.explorer.clip.as_ref().is_some_and(|(_, cut)| *cut)
                    {
                        e.explorer.clip = None;
                        e.explorer.files.clear()
                    }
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
        if cancelled {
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
