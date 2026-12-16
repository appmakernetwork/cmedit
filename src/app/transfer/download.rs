use super::{Result, Session, err};
use crate::{
    formats::deflate::{PIECE, Zlib},
    transfer::{Kind, MAX_ENTRIES, MAX_NAMES, base, join},
};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const WINDOW: u64 = 512 * 1024;
struct SendFile {
    path: PathBuf,
    name: String,
    kind: Kind,
    meta: fs::Metadata,
}

fn candidate(name: &str, n: usize) -> String {
    if n == 0 {
        return name.into();
    }
    let stem = Path::new(name)
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or(name);
    let suffix = if n == 1 { String::new() } else { n.to_string() };
    format!("{stem}-copy{suffix}{}", &name[stem.len()..])
}
impl Session {
    fn choose(
        &mut self,
        parent: &str,
        name: &str,
        chosen: &mut HashSet<String>,
        serial: usize,
    ) -> Result<String> {
        for n in 0..1000 {
            let name = candidate(name, n);
            let full = join(parent, &name);
            if chosen.contains(&full) {
                continue;
            }
            let mut q = self.packet("file");
            let fid = format!("p{serial}-{n}");
            q.file = fid.clone();
            q.name = full.clone();
            self.send(q)?;
            let r = self.status(&fid)?;
            match r.code() {
                "STARTED" | "OK" if r.size.is_none() => {
                    chosen.insert(full.clone());
                    return Ok(full);
                }
                "STARTED" | "OK" | "EISDIR" => continue,
                _ => return Err(err(format!("Cannot check {name}: {}", r.status))),
            }
        }
        Err(err("No free destination name"))
    }
    fn enumerate(
        &self,
        path: &Path,
        name: &str,
        list: &mut Vec<SendFile>,
        budget: &mut usize,
        depth: usize,
    ) -> Result<()> {
        self.check()?;
        if depth > 64 || list.len() >= MAX_ENTRIES || name.len() > 4096 || name.len() > *budget {
            return Err(err("Folder exceeds transfer limits"));
        }
        *budget -= name.len();
        let meta = if depth == 0 {
            path.metadata()?
        } else {
            path.symlink_metadata()?
        };
        let kind = if meta.is_dir() {
            Kind::Directory
        } else if meta.is_symlink() {
            Kind::Symlink
        } else if meta.is_file() {
            Kind::Regular
        } else {
            return Err(err("Cannot transfer special files"));
        };
        list.push(SendFile {
            path: path.to_owned(),
            name: name.into(),
            kind,
            meta,
        });
        if kind == Kind::Directory {
            for item in path.read_dir()? {
                let entry = item?;
                let name_part = entry.file_name();
                let part = name_part
                    .to_str()
                    .ok_or_else(|| err("File name is not UTF-8"))?;
                if !crate::transfer::safe_name(part) {
                    return Err(err("Invalid file name"));
                }
                self.enumerate(&entry.path(), &join(name, part), list, budget, depth + 1)?;
            }
        }
        Ok(())
    }
    fn chunks(&mut self, fid: &str, bytes: &[u8], end: bool) -> Result<()> {
        if bytes.is_empty() && end {
            let mut m = self.packet("end_data");
            m.file = fid.into();
            return self.send(m);
        }
        let mut chunks = bytes.chunks(4096).peekable();
        while let Some(block) = chunks.next() {
            let mut m = self.packet(if end && chunks.peek().is_none() {
                "end_data"
            } else {
                "data"
            });
            m.file = fid.into();
            m.data = block.to_vec();
            self.send(m)?
        }
        Ok(())
    }
    fn regular(&mut self, mut file: File, item: &SendFile, fid: &str, zip: bool) -> Result<()> {
        let total = item.meta.len();
        if file.metadata()?.len() != total {
            return Err(err("Source changed during transfer"));
        }
        let mut sent = 0u64;
        let mut confirmed = 0;
        let mut z = zip.then(Zlib::default);
        let mut raw = vec![0; PIECE];
        while sent < total {
            self.check()?;
            let n = (total - sent).min(raw.len() as u64) as usize;
            while sent + n as u64 > confirmed + WINDOW {
                let r = self.status(fid)?;
                if r.code() != "PROGRESS" {
                    return Err(err(format!("Transfer stopped: {}", r.status)));
                }
                confirmed = confirmed.max(r.size.unwrap_or_default().min(sent));
            }
            file.read_exact(&mut raw[..n])?;
            sent += n as u64;
            if let Some(z) = z.as_mut() {
                self.chunks(fid, &z.feed(&raw[..n]), false)?
            } else {
                self.chunks(fid, &raw[..n], false)?
            }
        }
        let tail = z.map(Zlib::finish).unwrap_or_default();
        self.chunks(fid, &tail, true)
    }
    pub(super) fn download(&mut self, paths: &[PathBuf], dest: &str) -> Result<String> {
        if paths.is_empty() || paths.len() > MAX_ENTRIES {
            return Err(err("Invalid selection"));
        }
        self.send(self.packet("send"))?;
        self.confirm()?;
        let mut list = Vec::new();
        let mut budget = MAX_NAMES;
        let mut chosen = HashSet::new();
        let mut first = String::new();
        for (i, path) in paths.iter().enumerate() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(base)
                .ok_or_else(|| err("Cannot transfer this name"))?;
            let full = self.choose(dest, name, &mut chosen, i)?;
            if i == 0 {
                first = base(&full).unwrap_or("").to_owned()
            }
            // Follow only a selected top-level link. Its resolved regular
            // target is opened without following a later replacement link.
            let resolved;
            let source = if path.is_symlink() {
                resolved = path.canonicalize()?;
                &resolved
            } else {
                path
            };
            self.enumerate(source, &full, &mut list, &mut budget, 0)?
        }
        let mut skipped = 0;
        let mut failure = None;
        for (i, item) in list.iter().enumerate() {
            self.check()?;
            let fid = format!("f{i}");
            self.note(format!(
                "Downloading {}/{}  {}",
                i + 1,
                list.len(),
                base(&item.name).unwrap_or("")
            ))?;
            // A terminal may create the file as soon as its header is
            // accepted. Open first, keeping the descriptor through delivery.
            let input = if item.kind == Kind::Regular {
                match crate::platform::open_regular(&item.path).and_then(|f| {
                    let m = f.metadata()?;
                    if m.len() != item.meta.len() || m.modified()? != item.meta.modified()? {
                        return Err(err("Source changed during transfer"));
                    }
                    Ok(f)
                }) {
                    Ok(f) => Some(f),
                    Err(e) => {
                        failure.get_or_insert_with(|| {
                            format!("Cannot read {}: {e}", item.path.display())
                        });
                        skipped += 1;
                        continue;
                    }
                }
            } else {
                None
            };
            let mut msg = self.packet("file");
            msg.name = item.name.clone();
            msg.file = fid.clone();
            msg.kind = item.kind;
            msg.modified = item
                .meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .and_then(|d| d.as_nanos().try_into().ok());
            msg.mode = Some(crate::platform::transfer_mode(&item.meta));
            let zip = item.kind == Kind::Regular && item.meta.len() > 4096;
            if item.kind == Kind::Regular {
                msg.size = Some(item.meta.len());
                msg.zipped = zip
            }
            self.send(msg)?;
            match item.kind {
                Kind::Regular => {
                    let reply = self.status(&fid)?;
                    if reply.code() != "STARTED" || reply.size.is_some() {
                        return Err(err(format!(
                            "Destination refused or already exists: {}",
                            reply.status
                        )));
                    }
                    self.regular(input.expect("opened regular file"), item, &fid, zip)?
                }
                Kind::Symlink => {
                    let target = fs::read_link(&item.path)?;
                    let v = target.to_str().ok_or_else(|| err("Invalid symlink"))?;
                    self.chunks(&fid, format!("path:{v}").as_bytes(), true)?
                }
                _ => {}
            }
            loop {
                let r = self.status(&fid)?;
                match r.code() {
                    "PROGRESS" => continue,
                    "OK" if item.kind != Kind::Regular
                        || r.size.is_none_or(|n| n == item.meta.len()) =>
                    {
                        break;
                    }
                    _ => return Err(err(format!("Download failed: {}", r.status))),
                }
            }
        }
        if let Some(reason) = failure {
            return Err(err(format!("{reason}. Skipped {skipped} files")));
        }
        Ok(if paths.len() == 1 {
            format!("Downloaded {first} to {dest}")
        } else {
            format!("Downloaded {} items to {dest}", paths.len())
        })
    }
}
