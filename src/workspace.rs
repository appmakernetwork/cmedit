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
pub fn walk(root: &Path, stop: &Cancellation, mut file: impl FnMut(PathBuf) -> bool) {
    let Ok(dir) = fs::read_dir(root) else { return };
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
            if stack.len() < MAX_DEPTH
                && !pruned(&entry.file_name().to_string_lossy())
                && let Ok(dir) = fs::read_dir(entry.path())
            {
                stack.push(dir)
            }
        } else if kind.is_file() {
            files += 1;
            if !file(entry.path()) {
                break;
            }
        }
    }
}

pub fn collect(root: PathBuf, stop: Cancellation, tx: SyncSender<Vec<PathBuf>>) {
    let mut batch = Vec::new();
    walk(&root, &stop, |path| {
        batch.push(path);
        batch.len() < 256 || tx.send(std::mem::take(&mut batch)).is_ok()
    });
    if !batch.is_empty() && !stop.stopped() {
        let _ = tx.send(batch);
    }
}
