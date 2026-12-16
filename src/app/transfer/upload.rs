use super::{Result, Session, err};
use crate::{
    file,
    formats::inflate,
    transfer::{Kind, MAX_ENTRIES, MAX_NAMES, Message, base},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};
#[derive(Default)]
struct Listing {
    records: Vec<Message>,
    skipped: usize,
    first_error: Option<String>,
}

const ZIP_LIMIT: u64 = 8 * 1024 * 1024;

fn free(path: &Path) -> Result<PathBuf> {
    if path.try_exists()? || path.is_symlink() {
        crate::file_ops::available_copy(path)
    } else {
        Ok(path.into())
    }
}
fn below(root: &Path, dir: &Path) -> Result<()> {
    let real = dir.canonicalize()?;
    if dir != real || !real.starts_with(root) || !dir.is_dir() {
        return Err(err("Upload directory changed"));
    }
    Ok(())
}

impl Session {
    fn listing(&mut self, names: &[String]) -> Result<Listing> {
        if names.is_empty() || names.len() > crate::transfer::MAX_UPLOAD_PATHS {
            return Err(err("Bad number of upload paths"));
        }
        let mut m = self.packet("receive");
        m.size = Some(names.len() as u64);
        self.send(m)?;
        for (i, name) in names.iter().enumerate() {
            if name.len() > 4096 || name.contains(char::is_control) {
                return Err(err("Bad upload path"));
            }
            let mut m = self.packet("file");
            m.name = name.clone();
            m.file = i.to_string();
            self.send(m)?
        }
        self.confirm()?;
        let mut listing = Listing::default();
        let mut bytes = 0usize;
        loop {
            let m = self.read()?;
            if m.action == "status" && m.file.is_empty() && m.code() == "OK" {
                break;
            }
            // Include invalid and rejected entries in the listing budget.
            bytes += m.name.len() + m.status.len() + m.parent.len() + m.data.len();
            if listing.records.len() + listing.skipped >= MAX_ENTRIES || bytes > MAX_NAMES {
                return Err(err("Listing exceeds transfer limits"));
            }
            if m.action != "file" {
                if m.action == "status"
                    && let Some(name) = m.file.parse::<usize>().ok().and_then(|i| names.get(i))
                {
                    listing
                        .first_error
                        .get_or_insert_with(|| format!("Cannot list {name}: {}", m.status));
                    listing.skipped += 1;
                    continue;
                }
                return Err(err(format!("Cannot list files: {}", m.status)));
            }
            if !m.data.is_empty()
                || m.status.is_empty()
                || m.status.len() > 256
                || !m.file.parse::<usize>().is_ok_and(|i| i < names.len())
            {
                return Err(err("Invalid file listing"));
            }
            if m.name.len() > 4096 {
                listing.skipped += 1;
                continue;
            }
            listing.records.push(m);
        }
        Ok(listing)
    }
    fn receive_one(
        &mut self,
        source: &Message,
        root: &Path,
        target: &Path,
        idx: usize,
    ) -> Result<()> {
        let parent = target
            .parent()
            .ok_or_else(|| err("Missing destination folder"))?;
        below(root, parent)?;
        let size = source.size.ok_or_else(|| err("Missing file size"))?;
        let name = base(&source.name).unwrap_or("file");
        let zip = size <= ZIP_LIMIT && size > 4096;
        let mut request = self.packet("file");
        let fid = format!("u{idx}");
        request.file = fid.clone();
        request.name = source.name.clone();
        request.zipped = zip;
        self.send(request)?;
        let (mut part, mut file) = file::part(target)?;
        let mut body = Vec::new();
        let mut received = 0u64;
        loop {
            let m = self.read()?;
            if m.file != fid || !matches!(m.action, "data" | "end_data") {
                return Err(err(format!("Upload interrupted: {}", m.status)));
            }
            received = received
                .checked_add(m.data.len() as u64)
                .ok_or_else(|| err("Invalid size"))?;
            if zip {
                if received > ZIP_LIMIT + 1024 * 1024 {
                    return Err(err("Oversized compressed file"));
                }
                body.extend_from_slice(&m.data)
            } else {
                if received > size {
                    return Err(err(format!(
                        "Received more of {name} than the declared size"
                    )));
                }
                file.write_all(&m.data)?
            }
            if m.action == "end_data" {
                break;
            }
        }
        if zip {
            let data = inflate::zlib(&body, size as usize).map_err(err)?;
            received = data.len() as u64;
            file.write_all(&data)?
        }
        if received != size {
            return Err(err(format!(
                "Upload incomplete for {name}: received {received} of {size} bytes"
            )));
        }
        if let Some(stamp) = source
            .modified
            .and_then(|n| UNIX_EPOCH.checked_add(Duration::from_nanos(n)))
        {
            let _ = file.set_modified(stamp);
        }
        crate::platform::upload_mode(&file, source.mode)?;
        file.sync_all()?;
        drop(file);
        self.check()?;
        below(root, parent)?;
        for _ in 0..100 {
            let dest = free(target)?;
            match crate::platform::rename_new(&part.0, &dest) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Ok(()) => {
                    part.0.clear();
                    return Ok(());
                }
                Err(e) => return Err(e),
            }
        }
        Err(err("Cannot reserve a free upload name"))
    }
    pub(super) fn upload(&mut self, names: &[String], here: &Path) -> Result<String> {
        let root = here.canonicalize()?;
        let listing = self.listing(names)?;
        let mut seen = HashSet::new();
        let mut dirs = HashMap::<String, (PathBuf, usize)>::new();
        let mut files = Vec::new();
        let mut skipped = listing.skipped;
        for entry in listing.records {
            self.check()?;
            let Some(name) = base(&entry.name) else {
                skipped += 1;
                continue;
            };
            if !seen.insert(entry.status.clone()) {
                skipped += 1;
                continue;
            }
            let (parent, depth) = if entry.parent.is_empty() {
                (root.clone(), 0)
            } else if let Some((dir, n)) = dirs.get(&entry.parent) {
                (dir.clone(), n + 1)
            } else {
                skipped += 1;
                continue;
            };
            if depth > 64 || parent.as_os_str().len() + name.len() > 4095 {
                skipped += 1;
                continue;
            }
            below(&root, &parent)?;
            let target = parent.join(name);
            match entry.kind {
                Kind::Directory => {
                    let dest = free(&target)?;
                    fs::create_dir(&dest)?;
                    dirs.insert(entry.status, (dest, depth));
                }
                Kind::Regular if entry.size.is_some() => files.push((entry, target)),
                _ => skipped += 1,
            }
        }
        for (i, (entry, target)) in files.iter().enumerate() {
            self.note(format!(
                "Uploading {}/{}  Esc stops after this file",
                i + 1,
                files.len()
            ))?;
            self.receive_one(entry, &root, target, i)?
        }
        let mut msg = format!("Uploaded {} files", files.len());
        if skipped > 0 {
            msg.push_str(&format!(", skipped {skipped}"))
        }
        if let Some(failure) = listing.first_error {
            return Err(err(format!("{msg}. {failure}")));
        }
        Ok(msg)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::mpsc;
    #[test]
    fn rejects_wrong_lengths_or_redirects_and_never_truncates_existing_names() {
        let dir = std::env::temp_dir().join(format!(
            "cmedit-upload-{}",
            crate::platform::control::random(12).unwrap()
        ));
        fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let source = Message {
            size: Some(4),
            name: "/elsewhere/input".into(),
            ..Message::default()
        };
        let target = dir.join("target");
        fs::write(&target, b"original").unwrap();
        let (send, rx) = mpsc::sync_channel(5);
        let (tx, _keep) = mpsc::sync_channel(16);
        let mut session = Session {
            id: "session".into(),
            input: rx,
            output: tx,
            stop: Default::default(),
            buffer: String::new(),
            permitted: true,
        };

        for len in [3, 5, 4] {
            send.send(Message {
                action: "end_data",
                file: "u1".into(),
                data: vec![7; len],
                ..Message::default()
            })
            .unwrap();
            let result = session.receive_one(&source, &dir, &target, 1);
            assert_eq!(result.is_ok(), len == 4);
            assert_eq!(fs::read(&target).unwrap(), b"original");
            assert_eq!(dir.read_dir().unwrap().count(), 1 + usize::from(len == 4));
        }
        assert_eq!(fs::read(dir.join("target-copy")).unwrap(), [7; 4]);
        let link = dir.join("redirect");
        symlink(dir.parent().unwrap(), &link).unwrap();
        assert!(below(&dir, &link).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
