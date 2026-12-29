//! Explorer filesystem work. Recursive deletion requires a separate confirmation.
//! New copies publish without clobbering. Explicit replacements are staged
//! beside the destination and recheck its stamp before atomic publication.
mod relocate;
use crate::{
    browser::{Entry, Operation},
    jobs::Cancellation,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub fn listing(path: &Path, target: crate::browser::Target) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)?.take(20_000).flatten() {
        let Ok(t) = entry.file_type() else { continue };
        if t.is_dir() || t.is_file() || t.is_symlink() {
            entries.push(Entry {
                path: entry.path(),
                dir: t.is_dir(),
                bytes: if t.is_file() && target == crate::browser::Target::Explorer {
                    entry.metadata().map_or(0, |m| m.len())
                } else {
                    0
                },
            })
        }
    }
    Ok(entries)
}

pub fn available_copy(path: &Path) -> io::Result<PathBuf> {
    copy_name(
        path,
        path.symlink_metadata().is_ok_and(|m| m.is_dir()),
        &Default::default(),
    )
}

pub(crate) fn copy_name(
    path: &Path,
    folder: bool,
    reserved: &std::collections::HashSet<PathBuf>,
) -> io::Result<PathBuf> {
    let stem = if folder {
        path.file_name()
    } else {
        path.file_stem()
    }
    .unwrap_or_default()
    .to_string_lossy();
    let ext = path
        .extension()
        .filter(|_| !folder)
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..=1000 {
        let suffix = if i == 1 { String::new() } else { i.to_string() };
        let next = path.with_file_name(format!("{stem}-copy{suffix}{ext}"));
        if !reserved.contains(&next) && !next.try_exists()? && !next.is_symlink() {
            return Ok(next);
        }
    }
    Err(io::Error::other("No free copy name"))
}

pub fn describe_bytes(n: u64) -> String {
    for (factor, label) in [(1u64 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")] {
        if n >= factor {
            return format!("{:.1} {label}", n as f64 / factor as f64);
        }
    }
    format!("{n} B")
}

fn check(cancel: &Cancellation) -> io::Result<()> {
    if cancel.stopped() {
        Err(io::Error::other("Cancelled"))
    } else {
        Ok(())
    }
}
fn copy_file(
    src: &Path,
    dest: &Path,
    replace: Option<crate::document::Stamp>,
    cancel: &Cancellation,
    progress: &mut impl FnMut(u64, u64),
) -> io::Result<()> {
    let mut input = crate::platform::open_regular(src)?;
    let original = input.metadata()?;
    if !original.is_file() {
        return Err(io::Error::other("Not a regular file"));
    }
    let (mut pending, mut out) = crate::file::part(dest)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut written = 0;
    progress(0, original.len());
    loop {
        check(cancel)?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > original.len() {
            return Err(io::Error::other("Source grew while copying"));
        }
        out.write_all(&buf[..n])?;
        progress(written, original.len())
    }
    let current = src.symlink_metadata()?;
    if !current.is_file()
        || current.modified()? != original.modified()?
        || written != original.len()
        || current.len() != written
    {
        return Err(io::Error::other("Source changed while copying"));
    }
    out.set_modified(original.modified()?)?;
    crate::file::copy_mode(&out, &original)?;
    out.sync_all()?;
    drop(out);
    check(cancel)?;
    if let Some(stamp) = replace {
        if dest.is_symlink() || crate::file::stamp(dest)? != Some(stamp) {
            return Err(io::Error::other("Destination changed while copying"));
        }
        fs::rename(&pending.0, dest)?
    } else {
        crate::platform::rename_new(&pending.0, dest)?
    }
    // The name is free again. Never unlink a later occupant on Drop.
    pending.0.clear();
    Ok(())
}
/// Remove a staging tree, an explicitly replaced item or a confirmed
/// DeleteTree target. Plain Delete still requires an empty directory.
pub fn remove_tree_safe(p: &Path) -> io::Result<()> {
    if p.symlink_metadata()?.is_dir() {
        fs::remove_dir_all(p)
    } else {
        fs::remove_file(p)
    }
}
struct Staging(PathBuf);
impl Drop for Staging {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = remove_tree_safe(&self.0);
        }
    }
}
fn stage_dir(dest: &Path) -> io::Result<Staging> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut builder = builder;
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
        builder
    };
    let mut stage = None;
    for n in 0..100 {
        let temp = crate::file::working_name(dest, "part", n);
        match builder.create(&temp) {
            Ok(()) => {
                stage = Some(Staging(temp));
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    stage.ok_or_else(|| io::Error::other("No free staging name"))
}
fn copy_dir(
    src: &Path,
    dest: &Path,
    cancel: &Cancellation,
    progress: &mut impl FnMut(u64, u64),
    strict: bool,
) -> io::Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::other("Missing destination folder"))?;
    if parent.canonicalize()?.starts_with(src.canonicalize()?) {
        return Err(io::Error::other("Cannot copy a folder inside itself"));
    }
    let mut stage = stage_dir(dest)?;
    let mut first_error = None;
    let mut stack = vec![(src.to_owned(), stage.0.clone(), 0)];
    let mut count = 0;
    while let Some((from, to, depth)) = stack.pop() {
        check(cancel)?;
        if depth >= 64 {
            return Err(io::Error::other("Folder exceeds 64 levels"));
        }
        if from.symlink_metadata()?.is_symlink() {
            return Err(io::Error::other("Source changed while copying"));
        }
        for entry in from.read_dir()? {
            check(cancel)?;
            count += 1;
            if count > 100_000 {
                return Err(io::Error::other("Too many entries in folder"));
            }
            let entry = entry?;
            let path = entry.path();
            let target = to.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                fs::create_dir(&target)?;
                stack.push((path, target, depth + 1))
            } else {
                let result = if kind.is_file() {
                    copy_file(&path, &target, None, cancel, progress)
                } else if kind.is_symlink() {
                    crate::platform::copy_link(&path, &target)
                } else {
                    Err(io::Error::other("Cannot copy: not a regular file"))
                };
                if let Err(err) = result {
                    check(cancel)?;
                    let error = io::Error::new(err.kind(), format!("{}: {err}", path.display()));
                    if strict || err.kind() != io::ErrorKind::PermissionDenied {
                        return Err(error);
                    }
                    first_error.get_or_insert(error);
                }
            }
        }
    }
    check(cancel)?;
    crate::platform::rename_new(&stage.0, dest)?;
    stage.0.clear();
    first_error.map_or(Ok(()), Err)
}
fn is_case_change(src: &Path, dest: &Path, target: &fs::Metadata) -> io::Result<bool> {
    let Some(dir) = src.parent() else {
        return Ok(false);
    };
    let (Some(old), Some(new)) = (
        src.file_name().and_then(|s| s.to_str()),
        dest.file_name().and_then(|s| s.to_str()),
    ) else {
        return Ok(false);
    };
    if Some(dir) != dest.parent()
        || old == new
        || old.to_lowercase() != new.to_lowercase()
        || target.is_symlink()
    {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let here = src.symlink_metadata()?;
        if crate::platform::file_identity(&here) != crate::platform::file_identity(target)
            || (!here.is_dir() && here.nlink() != 1)
        {
            return Ok(false);
        }
    }
    #[cfg(not(unix))]
    if src.canonicalize()? != dest.canonicalize()? {
        return Ok(false);
    }
    for item in dir.read_dir()? {
        if item?.file_name() == new {
            return Ok(false);
        }
    }
    Ok(true)
}
// lstat the directory entry itself, including a dangling link. The final
// no-replace rename also protects against a new arrival after the check.
fn rename_checked(
    src: &Path,
    dest: &Path,
    target: io::Result<fs::Metadata>,
) -> io::Result<PathBuf> {
    match target {
        Ok(other) if is_case_change(src, dest, &other)? => {
            // A single directory entry on a case-insensitive file system.
            // An exact second spelling or a hard link is a real collision.
            if dest.symlink_metadata().is_ok() {
                return fs::rename(src, dest).map(|_| dest.to_owned());
            }
        }
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Destination exists",
            ));
        }
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    crate::platform::rename_new(src, dest)?;
    Ok(dest.to_owned())
}
pub(crate) fn create_new(path: &Path) -> io::Result<File> {
    OpenOptions::new().create_new(true).write(true).open(path)
}
pub fn perform(
    op: &Operation,
    cancel: &Cancellation,
    progress: impl FnMut(u64, u64),
) -> io::Result<PathBuf> {
    let mut leftovers = Vec::new();
    let done = perform_reported(op, cancel, progress, &mut leftovers)?;
    if let Some((path, error)) = leftovers.first() {
        return Err(io::Error::other(format!(
            "Left behind: {} ({error})",
            path.display()
        )));
    }
    Ok(done)
}
pub(crate) fn perform_reported(
    op: &Operation,
    cancel: &Cancellation,
    mut progress: impl FnMut(u64, u64),
    leftovers: &mut relocate::Leftovers,
) -> io::Result<PathBuf> {
    use relocate::{Replacement, relocate};
    check(cancel)?;
    match op {
        Operation::New(p, folder) => {
            if *folder {
                fs::create_dir(p)?
            } else {
                create_new(p)?;
            }
            Ok(p.clone())
        }
        Operation::DeleteTree(p) => {
            if p.file_name().is_none() {
                return Err(io::Error::other("Cannot delete a root directory"));
            }
            remove_tree_safe(p)?;
            Ok(p.clone())
        }
        Operation::Delete(p) => {
            if p.symlink_metadata()?.is_dir() {
                fs::remove_dir(p)?
            } else {
                fs::remove_file(p)?
            }
            Ok(p.clone())
        }
        Operation::Rename(src, dest) | Operation::Move(src, dest) => {
            match rename_checked(src, dest, dest.symlink_metadata()) {
                Err(e)
                    if matches!(op, Operation::Move(..))
                        && e.kind() == io::ErrorKind::CrossesDevices =>
                {
                    relocate(src, dest, true, None, cancel, &mut progress, leftovers)
                }
                result => result,
            }
        }
        Operation::Replace(src, dest, stamp, true) => {
            if !src.symlink_metadata()?.is_file() {
                return Err(io::Error::other("Source changed"));
            }
            relocate(
                src,
                dest,
                true,
                Some(Replacement {
                    stamp: *stamp,
                    folder: false,
                }),
                cancel,
                &mut progress,
                leftovers,
            )
        }
        Operation::ReplaceTree {
            source,
            dest,
            stamp,
            moving,
            dest_dir,
        } => relocate(
            source,
            dest,
            *moving,
            Some(Replacement {
                stamp: *stamp,
                folder: *dest_dir,
            }),
            cancel,
            &mut progress,
            leftovers,
        ),
        Operation::Duplicate(src)
        | Operation::Copy(src, _)
        | Operation::Replace(src, _, _, false) => {
            let (dest, replace) = match op {
                Operation::Copy(_, to) => (to.clone(), None),
                Operation::Replace(_, to, stamp, _) => (to.clone(), Some(*stamp)),
                _ => (available_copy(src)?, None),
            };
            let meta = src.symlink_metadata()?;
            if meta.is_file() {
                copy_file(src, &dest, replace, cancel, &mut progress)?
            } else if replace.is_some() {
                return Err(io::Error::other("Can only replace regular files"));
            } else if meta.is_dir() {
                copy_dir(src, &dest, cancel, &mut progress, false)?
            } else if meta.is_symlink() {
                crate::platform::copy_link(src, &dest)?
            } else {
                return Err(io::Error::other("Cannot copy: not a regular file"));
            }
            Ok(dest)
        }
    }
}

#[cfg(test)]
#[path = "../tests/original/folder_names.rs"]
pub(crate) mod original_folder_names;
