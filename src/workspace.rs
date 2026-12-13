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

/// Built-in exclusions apply to path components even for open files.
/// The caller has already folded the case.
pub(crate) fn default_excluded(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".hg"
            | ".svn"
            | "node_modules"
            | "bower_components"
            | "dist"
            | "dist-newstyle"
            | "dist-build"
            | "dist-test"
            | "build"
            | "target"
            | ".stack-work"
            | ".mypy_cache"
            | "__pycache__"
            | ".pytest_cache"
            | ".venv"
            | "venv"
            | ".tox"
            | ".idea"
            | ".vscode"
            | ".next"
            | ".nuxt"
            | "out"
            | "vendor"
            | ".cache"
            | "coverage"
            | ".gradle"
            | ".terraform"
    )
}

pub fn pruned(name: &str) -> bool {
    name.starts_with('.') || default_excluded(&name.to_ascii_lowercase())
}

pub fn binary_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "bmp"
                    | "ico"
                    | "webp"
                    | "jxl"
                    | "tiff"
                    | "heic"
                    | "mp3"
                    | "mp4"
                    | "m4a"
                    | "aac"
                    | "avi"
                    | "mkv"
                    | "mov"
                    | "webm"
                    | "ogg"
                    | "flac"
                    | "wav"
                    | "woff"
                    | "woff2"
                    | "ttf"
                    | "otf"
                    | "eot"
                    | "zip"
                    | "gz"
                    | "tgz"
                    | "xz"
                    | "bz2"
                    | "zst"
                    | "7z"
                    | "rar"
                    | "tar"
                    | "jar"
                    | "war"
                    | "deb"
                    | "rpm"
                    | "dmg"
                    | "iso"
                    | "img"
                    | "so"
                    | "o"
                    | "a"
                    | "dylib"
                    | "dll"
                    | "exe"
                    | "obj"
                    | "class"
                    | "pyc"
                    | "pyo"
                    | "wasm"
                    | "pdf"
                    | "sqlite"
                    | "sqlite3"
                    | "hi"
                    | "rlib"
                    | "docx"
                    | "xlsx"
                    | "epub"
                    | "odt"
                    | "ods"
            )
        })
}

/// Avoid following directory symlinks. Keep only the stack of open iterators,
/// never an unbounded queue of sibling directories.
pub fn walk(root: &Path, stop: &Cancellation, file: impl FnMut(PathBuf) -> bool) {
    walk_filtered(root, stop, pruned, file);
}
pub(crate) fn walk_filtered(
    root: &Path,
    stop: &Cancellation,
    skip: impl Fn(&str) -> bool,
    mut file: impl FnMut(PathBuf) -> bool,
) -> bool {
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
            if skip(&entry.file_name().to_string_lossy()) {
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
    let capped = walk_filtered(&root, &stop, pruned, |path| {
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
