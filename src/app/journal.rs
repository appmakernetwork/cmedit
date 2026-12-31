//! Prepare snapshots off the UI thread. Only the driver publishes a completed
//! temporary file, after checking the document is still dirty and still owns
//! that journal. Saves, discards and clean shutdown cannot race a late rename.
use super::store::{cache_dir, private_dir};
use crate::{
    dialog::{Dialog, Kind},
    document::{Document, Format},
    editor::Editor,
    file::{self, Pending},
    jobs::{Cancellation, Worker},
    persistence::{Journal, journal_name, picos},
};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

struct Lock {
    path: PathBuf,
    _handle: File,
}
impl Drop for Lock {
    fn drop(&mut self) {
        // Unlink while still holding the handle. A contender that opened
        // this inode earlier verifies the link immediately after locking.
        let _ = fs::remove_file(&self.path);
    }
}
fn lock(path: &Path) -> io::Result<Lock> {
    let sidecar = path.with_extension("lock");
    if sidecar.is_symlink() {
        return Err(io::Error::other("Invalid journal lock"));
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&sidecar)?;
    f.try_lock()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let held = f.metadata()?;
        let named = sidecar.symlink_metadata()?;
        if !held.is_file()
            || held.nlink() != 1
            || held.ino() != named.ino()
            || held.dev() != named.dev()
        {
            return Err(io::Error::other("Stale journal lock"));
        }
    }
    Ok(Lock {
        path: sidecar,
        _handle: f,
    })
}

struct Lease {
    path: PathBuf,
    _lock: Lock,
    saved: Option<(u64, Format)>,
    due: Instant,
    generation: u64,
    source: Option<PathBuf>,
}

pub(super) enum Source {
    Recovery,
    Snapshot(u64),
}

/// Only the text payload of a recovery draft permits damaged UTF-8.
/// A replacement character must never redirect a recovery write target.
pub(super) fn read_journal(path: &Path, budget: &mut u64, source: Source) -> io::Result<Journal> {
    let meta = path.symlink_metadata()?;
    let limit = match source {
        Source::Recovery => *budget,
        Source::Snapshot(max) => max.min(*budget),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err(io::Error::other("Oversized or non-regular journal"));
    }
    *budget -= meta.len();
    // Stop at the exact separator. A 64 KiB header is the parser's limit.
    let mut input = BufReader::new(File::open(path)?);
    let mut header = Vec::new();
    let mut prefix = input.by_ref().take((65536 + 4).min(meta.len()));
    while !header.ends_with(b"\n--\n") {
        if prefix.read_until(b'\n', &mut header)? == 0 {
            return Err(io::Error::other("Missing journal header"));
        }
    }
    let mut journal = std::str::from_utf8(&header)
        .ok()
        .and_then(Journal::parse)
        .ok_or_else(|| io::Error::other("Invalid journal header"))?;
    let size = meta.len() - header.len() as u64;
    journal.buffer = file::journal_body(
        input,
        size,
        limit - header.len() as u64,
        matches!(source, Source::Recovery),
    )?;
    *budget -= (journal.buffer.bytes() as u64).saturating_sub(size);
    Ok(journal)
}

struct Offer {
    lease: Lease,
    data: Journal,
}

struct Prepared {
    id: u64,
    generation: u64,
    revision: (u64, Format),
    result: io::Result<Pending>,
}

#[derive(Default)]
pub(super) struct Journals {
    owned: BTreeMap<u64, Lease>,
    offers: Vec<Offer>,
    writer: Worker<Prepared>,
    serial: u64,
    dir: Option<PathBuf>,
}

pub(super) fn prepare(
    path: &Path,
    data: &Journal,
    stop: Option<&Cancellation>,
) -> io::Result<Pending> {
    let (tmp, mut file) = file::temporary(path)?;
    {
        let mut out = BufWriter::with_capacity(65536, &mut file);
        out.write_all(data.header().as_bytes())?;
        for part in data.buffer.chunks() {
            if stop.is_some_and(Cancellation::stopped) {
                return Err(io::Error::other("Cancelled"));
            }
            out.write_all(part.as_bytes())?;
        }
        out.flush()?;
    }
    file.sync_all()?;
    Ok(tmp)
}

fn delay(bytes: u64) -> Duration {
    const RATE: u64 = 2 * 1024 * 1024;
    // Clamp before multiplying. A 5 MiB write needs 2.5 s, not 2 s.
    Duration::from_micros(bytes.clamp(2 * RATE, 30 * RATE) * 1_000_000 / RATE)
}

impl Journals {
    pub fn scan(&mut self, e: &mut Editor) {
        self.scan_in(e, cache_dir().map(|p| p.join("journal")));
    }
    fn scan_in(&mut self, e: &mut Editor, dir: Option<PathBuf>) {
        self.dir = dir;
        if !e.config.journal {
            return;
        }
        let Some(dir) = &self.dir else { return };
        let Ok(entries) = dir.read_dir() else { return };
        let mut budget = 128 * 1024 * 1024;
        let mut deferred = false;
        for entry in entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|s| s == "cmj"))
            .take(512)
        {
            if self.offers.len() >= 50 || budget == 0 {
                break;
            }
            let path = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let Ok(handle) = lock(&path) else { continue };
            let data = match read_journal(&path, &mut budget, Source::Recovery) {
                Ok(data) => data,
                Err(err) => {
                    deferred |= err.kind() == io::ErrorKind::OutOfMemory;
                    continue;
                }
            };
            self.serial += 1;
            let lease = Lease {
                path,
                _lock: handle,
                saved: None,
                due: Instant::now(),
                generation: self.serial,
                source: data.path.clone(),
            };
            self.offers.push(Offer { lease, data });
        }
        if deferred {
            e.status = "Not enough memory to recover a draft — journal kept for later".into();
        }
        if self.offers.is_empty() {
            return;
        }
        let label = self
            .offers
            .iter()
            .take(8)
            .map(|o| {
                let Some(path) = o.data.path.as_deref() else {
                    return "untitled".to_owned();
                };
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                match file::stamp(path) {
                    Ok(None) if o.data.mtime.is_some() => format!("{name} — missing on disk"),
                    Ok(Some(s)) if Some(picos(s.modified)) != o.data.mtime => {
                        format!("{name} — changed on disk")
                    }
                    Err(_) => format!("{name} — cannot verify on disk"),
                    _ => name.into_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        e.snapshots.clear();
        e.dialog = Some(Dialog::new(
            Kind::Recovery,
            "Unsaved Changes Recovered",
            &label,
            &["Recover", "Discard", "Keep for later"],
        ));
    }

    pub fn resolve(&mut self, e: &mut Editor, answer: usize) {
        let mut count = 0;
        for Offer { mut lease, data } in std::mem::take(&mut self.offers) {
            if answer == 1 {
                let _ = fs::remove_file(&lease.path);
                continue;
            }
            if answer != 0 {
                continue;
            }
            let mut index = None;
            if let Some(path) = &data.path
                && !data.readonly
                && !e.config.readonly
                && file::canonical(path).is_ok_and(|p| p == *path)
                && let Ok(disk) = file::stamp(path)
            {
                if !e.docs.iter().any(|d| d.path.as_ref() == Some(path)) {
                    super::load(e, path);
                }
                // Preserve any live edits and specialized views. Recover
                // those drafts separately, without a write-back target.
                index = e.docs.iter().position(|d| {
                    d.path.as_ref() == Some(path)
                        && d.can_journal_text()
                        && !d.source_document().readonly
                        && !d.modified()
                        && d.stamp == disk
                });
            }
            if let Some(i) = index {
                e.switch(i);
            } else {
                e.loaded(Document::default());
                if data.path.is_none()
                    && let Some(id) = lease
                        .path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .and_then(|s| s.strip_prefix("untitled-"))
                        .and_then(|s| s.strip_suffix(".cmj"))
                        .and_then(|s| s.parse().ok())
                {
                    e.adopt_untitled_id(id);
                }
            }
            let d = e.doc_mut();
            d.recover(data);
            lease.source = d.path.clone();
            lease.saved = Some((d.revision, d.format));
            self.owned.insert(d.id, lease);
            e.ensure_visible();
            count += 1;
        }
        e.status = match answer {
            0 => format!(
                "Recovered {count} unsaved file{}",
                if count == 1 { "" } else { "s" }
            ),
            1 => "Discarded unsaved changes".into(),
            _ => "Kept the unsaved changes for later".into(),
        };
    }

    fn acquire(&mut self, d: &Document, now: Instant) -> io::Result<()> {
        let Some(dir) = &self.dir else { return Ok(()) };
        private_dir(dir)?;
        let basename = journal_name(d.path.as_deref(), d.id);
        for i in 0..128 {
            let name = if i == 0 {
                basename.clone()
            } else {
                format!("{}-{i}-{basename}", std::process::id())
            };
            let path = dir.join(name);
            if path.exists() {
                continue;
            }
            let Ok(handle) = lock(&path) else { continue };
            if path.try_exists()? {
                continue;
            }
            self.serial += 1;
            self.owned.insert(
                d.id,
                Lease {
                    path,
                    _lock: handle,
                    saved: None,
                    due: now + Duration::from_secs(2),
                    generation: self.serial,
                    source: d.path.clone(),
                },
            );
            return Ok(());
        }
        Err(io::Error::other("No available journal slot"))
    }

    pub fn tick(&mut self, e: &Editor) -> io::Result<()> {
        let now = Instant::now();
        self.owned.retain(|id, lease| {
            let keep = e.config.journal && e.docs.iter().any(|d| d.id == *id && d.journalable());
            if !keep {
                let _ = fs::remove_file(&lease.path);
            }
            keep
        });
        if !e.config.journal {
            self.writer.cancel();
            return Ok(());
        }
        if let Some(item) = self.writer.receive()
            && let Some(lease) = self.owned.get_mut(&item.id)
            && lease.generation == item.generation
        {
            let temp = item.result?;
            fs::rename(&temp.0, &lease.path)?;
            lease.saved = Some(item.revision);
        }
        for d in &e.docs {
            if !d.journalable() {
                continue;
            }
            if !self.owned.contains_key(&d.id) {
                self.acquire(d, now)?
            }
            let Some(lease) = self.owned.get_mut(&d.id) else {
                continue;
            };
            if lease.source != d.path {
                lease.source = d.path.clone();
                lease.saved = None;
            }
            let revision = (d.revision, d.format);
            if self.writer.running() || lease.saved == Some(revision) || lease.due > now {
                continue;
            }
            // Do not re-arm on every key. After the first two seconds, limit
            // whole-buffer writes for a continuously edited large document.
            lease.due = now + delay(d.source_document().buffer.bytes() as u64);
            let (id, generation, path) = (d.id, lease.generation, lease.path.clone());
            let data = Journal::capture(d);
            self.writer.start(move |stop, tx| {
                let result = prepare(&path, &data, Some(&stop));
                let _ = tx.send(Prepared {
                    id,
                    generation,
                    revision,
                    result,
                });
            });
        }
        Ok(())
    }

    pub fn finish(&mut self, e: &Editor, clean: bool) {
        self.writer.cancel();
        if clean {
            for lease in self.owned.values() {
                let _ = fs::remove_file(&lease.path);
            }
        } else if e.config.journal {
            // HUP or TERM: preserve the edits that have not reached the
            // background timer yet, without touching a real document path.
            for d in &e.docs {
                if !d.journalable() {
                    continue;
                }
                if !self.owned.contains_key(&d.id) {
                    let _ = self.acquire(d, Instant::now());
                }
                if let Some(lease) = self.owned.get(&d.id)
                    && let Ok(tmp) = prepare(&lease.path, &Journal::capture(d), None)
                {
                    let _ = fs::rename(&tmp.0, &lease.path);
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn recovery_validates_the_header_and_counts_the_decoded_bytes() {
    let tmp = crate::original::Scratch::new();
    for bytes in [
        b"cmedit-journal 1\npath: /tmp/a\xff\n--\nbody".as_slice(),
        b"cmedit-journal 1\npath: /tmp/a\x00\n--\nbody",
        b"cmedit-journal 1\npath: relative\n--\nbody",
        b"cmedit-journal 1\n--\nbody\x00",
    ] {
        let path = tmp.file("invalid.cmj", bytes);
        assert!(read_journal(&path, &mut 2048, Source::Recovery).is_err());
    }
    let data = b"cmedit-journal 1\n--\n\xFF\r\n";
    let path = tmp.file("draft.cmj", data);
    let mut budget = data.len() as u64 + 2;
    let draft = read_journal(&path, &mut budget, Source::Recovery).unwrap();
    assert_eq!(draft.buffer.text(), "�\r\n");
    assert_eq!(budget, 0);
    assert!(read_journal(&path, &mut 2048, Source::Snapshot(2048)).is_err());
    assert_eq!(fs::read(path).unwrap(), data);
}

#[cfg(test)]
#[path = "../../tests/original/journal.rs"]
pub(crate) mod original_journal;
