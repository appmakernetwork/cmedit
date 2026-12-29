//! Stage a complete tree before any destructive change. Only a fresh,
//! ordinary copy can publish readable siblings after a failed leaf.
use super::{Cancellation, check, copy_dir, copy_file, remove_tree_safe, stage_dir};
use crate::{document::Stamp, file, platform::rename_new};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) type Leftovers = Vec<(PathBuf, String)>;

fn verify(path: &Path, expected: Stamp, folder: bool) -> io::Result<()> {
    let metadata = path.symlink_metadata()?;
    if metadata.is_dir() != folder
        || !(metadata.is_file() || metadata.is_dir())
        || metadata.len() != expected.len
        || metadata.modified()? != expected.modified
    {
        return Err(io::Error::other("Destination changed before replacement"));
    }
    Ok(())
}

/// Set aside only the observed destination, then rename without clobbering.
/// A raced-in destination is never unlinked, even during rollback.
fn swap(
    src: &Path,
    dest: &Path,
    expected: Stamp,
    folder: bool,
    leftovers: &mut Leftovers,
) -> io::Result<()> {
    verify(dest, expected, folder)?;
    for i in 0..100 {
        let saved = file::working_name(dest, "old", i);
        match rename_new(dest, &saved) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
            Ok(()) => {}
        }
        if let Err(e) = verify(&saved, expected, folder).and_then(|_| rename_new(src, dest)) {
            if let Err(restore) = rename_new(&saved, dest) {
                return Err(io::Error::other(format!(
                    "{e}. Previous item left at {}: {restore}",
                    saved.display()
                )));
            }
            return Err(e);
        }
        if let Err(e) = remove_tree_safe(&saved) {
            leftovers.push((saved, format!("could not delete the replaced item: {e}")));
        }
        return Ok(());
    }
    Err(io::Error::other("No free set-aside name"))
}

struct Entry {
    path: PathBuf,
    meta: fs::Metadata,
}
impl Entry {
    fn verify(&self) -> io::Result<()> {
        let now = self.path.symlink_metadata()?;
        #[cfg(unix)]
        let different = {
            use std::os::unix::fs::MetadataExt;
            self.meta.dev() != now.dev() || self.meta.ino() != now.ino()
        };
        #[cfg(not(unix))]
        let different = false;
        if different
            || self.meta.file_type() != now.file_type()
            || now.len() != self.meta.len()
            || now.modified()? != self.meta.modified()?
        {
            return Err(io::Error::other(format!(
                "{} changed during move",
                self.path.display()
            )));
        }
        Ok(())
    }
}
// Record only names we actually intend to move. Never recursively delete
// an entire source directory after a cross-device copy. New arrivals stay.
fn inventory(src: &Path, cancel: &Cancellation) -> io::Result<Vec<Entry>> {
    let mut out = vec![];
    let mut stack = vec![(src.to_path_buf(), 0)];
    while let Some((path, depth)) = stack.pop() {
        check(cancel)?;
        let meta = path.symlink_metadata()?;
        if meta.is_dir() {
            if depth >= 64 {
                return Err(io::Error::other("Folder exceeds 64 levels"));
            }
            for item in path.read_dir()? {
                check(cancel)?;
                if out.len() + stack.len() >= 100_000 {
                    return Err(io::Error::other("Too many entries in folder"));
                }
                stack.push((item?.path(), depth + 1));
            }
        }
        out.push(Entry { path, meta });
    }
    Ok(out)
}
fn retire(entries: Vec<Entry>) -> io::Result<()> {
    for entry in &entries {
        entry.verify()?;
    }
    for entry in entries.into_iter().rev() {
        if entry.meta.is_dir() {
            fs::remove_dir(&entry.path)?;
        } else {
            entry.verify()?;
            fs::remove_file(&entry.path)?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Replacement {
    pub(super) stamp: Stamp,
    pub(super) folder: bool,
}

/// Move across volumes or replace a folder. Stage and validate the entire
/// copy before setting anything aside. The caller reports cleanup errors
/// independently of whether the new destination was published.
pub(super) fn relocate(
    src: &Path,
    dest: &Path,
    moving: bool,
    replacement: Option<Replacement>,
    cancel: &Cancellation,
    progress: &mut impl FnMut(u64, u64),
    leftovers: &mut Leftovers,
) -> io::Result<PathBuf> {
    let meta = src.symlink_metadata()?;
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::other("Missing destination folder"))?
        .canonicalize()?;
    if meta.is_dir() && parent.starts_with(src.canonicalize()?) {
        return Err(io::Error::other("Cannot place a folder inside itself"));
    }
    if let Some(target) = replacement {
        verify(dest, target.stamp, target.folder)?;
        if meta.is_symlink() || src.canonicalize()?.starts_with(dest.canonicalize()?) {
            return Err(io::Error::other(
                "Cannot replace an item with itself or its contents",
            ));
        }
        if moving {
            check(cancel)?;
            let result = if !target.folder && meta.is_file() {
                fs::rename(src, dest)
            } else {
                swap(src, dest, target.stamp, target.folder, leftovers)
            };
            match result {
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                result => return result.map(|_| dest.to_owned()),
            }
        }
    }
    let entries = if moving {
        inventory(src, cancel)?
    } else {
        vec![]
    };
    let workspace = stage_dir(dest)?;
    let ready = workspace.0.join("ready");
    if meta.is_file() {
        copy_file(src, &ready, None, cancel, progress)?;
    } else if meta.is_dir() {
        copy_dir(src, &ready, cancel, progress, true)?;
    } else if meta.is_symlink() {
        crate::platform::copy_link(src, &ready)?;
    } else {
        return Err(io::Error::other("Cannot move: not a regular file"));
    }
    for entry in &entries {
        check(cancel)?;
        entry.verify()?;
    }
    check(cancel)?;
    if let Some(target) = replacement {
        swap(&ready, dest, target.stamp, target.folder, leftovers)?;
    } else {
        rename_new(&ready, dest)?;
    }
    if moving && let Err(e) = retire(entries) {
        leftovers.push((
            src.to_owned(),
            format!("could not remove the original after copying: {e}"),
        ));
    }
    Ok(dest.to_owned())
}
