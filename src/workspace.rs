//! Bounded workspace enumeration shared by the file picker and search.
use crate::jobs::Cancellation;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::SyncSender,
};

pub const MAX_FILES: usize = 50_000;
const MAX_ENTRIES: usize = 200_000;
const MAX_DEPTH: usize = 64;

pub fn pruned(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "node_modules"
                | "bower_components"
                | "dist"
                | "dist-newstyle"
                | "dist-build"
                | "dist-test"
                | "build"
                | "target"
                | "__pycache__"
                | "venv"
                | "out"
                | "vendor"
                | "coverage"
        )
}

/// Avoid following directory symlinks. Keep only the stack of open iterators,
/// never an unbounded queue of sibling directories.
pub fn walk(root: &Path, stop: &Cancellation, file: impl FnMut(PathBuf) -> bool) {
    walk_limited(root, stop, file);
}
fn walk_limited(root: &Path, stop: &Cancellation, mut file: impl FnMut(PathBuf) -> bool) -> bool {
    let Ok(dir) = fs::read_dir(root) else {
        return false;
    };
    let mut capped = false;
    let mut stack = vec![dir];
    let mut files = 0;
    let mut remaining = MAX_ENTRIES;
    while !stop.stopped() && files < MAX_FILES && remaining > 0 {
        let Some(top) = stack.last_mut() else { break };
        let Some(entry) = top.next() else {
            stack.pop();
            continue;
        };
        remaining -= 1;
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if pruned(&entry.file_name().to_string_lossy()) {
                continue;
            }
            if stack.len() >= MAX_DEPTH {
                capped = true;
                continue;
            }
            if let Ok(dir) = fs::read_dir(entry.path()) {
                stack.push(dir)
            }
        } else if kind.is_file() {
            files += 1;
            if !file(entry.path()) {
                break;
            }
        }
    }
    capped || files >= MAX_FILES || remaining == 0
}

pub enum Discovery {
    Files(Vec<PathBuf>),
    Done(bool),
}

pub fn collect(root: PathBuf, stop: Cancellation, tx: SyncSender<Discovery>) {
    let mut batch = Vec::new();
    let capped = walk_limited(&root, &stop, |path| {
        batch.push(path);
        batch.len() < 256
            || tx
                .send(Discovery::Files(std::mem::take(&mut batch)))
                .is_ok()
    });
    if !batch.is_empty() && !stop.stopped() {
        let _ = tx.send(Discovery::Files(batch));
    }
    if !stop.stopped() {
        let _ = tx.send(Discovery::Done(capped));
    }
}
