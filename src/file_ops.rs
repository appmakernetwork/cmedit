//! Explorer filesystem work. Directory deletion is deliberately non-recursive.
//! Copies publish from a private temporary file with a no-clobber hard link.
use crate::{
    browser::{Entry, Operation},
    jobs::Cancellation,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub fn listing(path: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(path)?.take(20_000).flatten() {
        let Ok(t) = entry.file_type() else { continue };
        if t.is_dir() || t.is_file() || t.is_symlink() {
            entries.push(Entry {
                path: entry.path(),
                dir: t.is_dir(),
            })
        }
    }
    Ok(entries)
}

fn available_copy(path: &Path) -> io::Result<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..=1000 {
        let suffix = if i == 1 {
            String::new()
        } else {
            format!("-{i}")
        };
        let next = path.with_file_name(format!("{stem}-copy{suffix}{ext}"));
        if !next.try_exists()? && !next.is_symlink() {
            return Ok(next);
        }
    }
    Err(io::Error::other("No free copy name"))
}

pub fn perform(op: &Operation, cancel: &Cancellation) -> io::Result<PathBuf> {
    match op {
        Operation::New(p, folder) => {
            if *folder {
                fs::create_dir(p)?
            } else {
                OpenOptions::new().create_new(true).write(true).open(p)?;
            }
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
            if dest.try_exists()? || dest.is_symlink() {
                return Err(io::Error::other("Destination exists"));
            }
            crate::platform::rename_new(src, dest)?;
            Ok(dest.clone())
        }
        Operation::Duplicate(src) | Operation::Copy(src, _) => {
            if !src.symlink_metadata()?.is_file() {
                return Err(io::Error::other("Only regular files can be copied"));
            }
            let dest = match op {
                Operation::Copy(_, to) => to.clone(),
                _ => available_copy(src)?,
            };
            let mut input = File::open(src)?;
            let original = input.metadata()?;
            let (pending, mut out) = crate::file::temporary(&dest)?;
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                if cancel.stopped() {
                    return Err(io::Error::other("Copy cancelled"));
                }
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
            }
            let current = src.metadata()?;
            if current.modified()? != original.modified()?
                || out.metadata()?.len() != original.len()
            {
                return Err(io::Error::other("Source changed while copying"));
            }
            crate::file::copy_mode(&out, &original)?;
            out.sync_all()?;
            drop(out);
            fs::hard_link(&pending.0, &dest)?;
            Ok(dest)
        }
    }
}
