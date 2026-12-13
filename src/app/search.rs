//! Search open buffer snapshots before walking disk. No worker can mutate
//! editor state or write a match to disk.
use crate::{
    buffer::{Buffer, Pos},
    document::Document,
    editor::Editor,
    file,
    formats::Kind,
    jobs::{Cancellation, Worker},
    search_panel::{
        Hit, Matcher, Query, ResultFile, Version,
        documents::{self, Unit},
    },
    workspace,
};
use std::{
    collections::HashSet,
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::SyncSender,
};

const MAX_BYTES: u64 = 8 * 1024 * 1024;
const PER_FILE: usize = 2000;
const TOTAL: usize = 20_000;
const FILES: usize = 5000;

pub(super) enum Event {
    File(ResultFile),
    Done(bool),
    Error(String),
    Replaced(Vec<Staged>, usize),
}

pub(super) struct Staged {
    path: PathBuf,
    version: Version,
    disk: Option<Document>,
    buffer: Buffer,
    count: usize,
}

pub(super) fn inputs(e: &Editor) -> Vec<(PathBuf, Version, Buffer)> {
    e.docs
        .iter()
        .filter_map(|d| {
            let path = d.path.as_ref()?;
            if d.reader.is_some()
                || d.image.is_some()
                || d.folder.is_some()
                || d.pager.is_some()
                || documents::extension(path)
            {
                return None;
            }
            Some((
                path.clone(),
                Version::Open(d.id, d.revision),
                d.buffer.clone(),
            ))
        })
        .collect()
}

pub(super) fn load_for_search(path: &Path) -> Option<(Buffer, Version)> {
    if documents::extension(path) {
        return None;
    }
    if let Some(ext) = path.extension().and_then(|e| e.to_str())
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "bmp"
                | "webp"
                | "jxl"
                | "zip"
                | "so"
                | "exe"
                | "o"
                | "a"
                | "dll"
                | "woff"
                | "ttf"
                | "gz"
                | "mp3"
                | "mp4"
                | "class"
                | "pyc"
        )
    {
        return None;
    }
    let stamp = file::stamp(path).ok()??;
    if stamp.len > MAX_BYTES {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::with_capacity(stamp.len.min(8192) as usize);
    Read::by_ref(&mut f)
        .take(8192)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.contains(&0)
        || bytes.starts_with(b"PK\x03\x04")
        || bytes[..bytes.len().min(1024)]
            .windows(5)
            .any(|s| s == b"%PDF-")
    {
        return None;
    }
    f.take(MAX_BYTES + 1 - bytes.len() as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let doc = file::decode(&bytes).ok()?;
    Some((doc.buffer, Version::Disk(stamp)))
}

struct Scan {
    stop: Cancellation,
    tx: SyncSender<Event>,
    query: Query,
    matcher: Matcher,
    count: usize,
    files: usize,
    truncated: bool,
}

impl Scan {
    fn record(
        &mut self,
        found: &mut ResultFile,
        line: &str,
        row: usize,
        unit: Option<Unit>,
    ) -> bool {
        if self.stop.stopped() {
            return false;
        }
        if self.query.regex && line.len() > 1_000_000 && line.chars().count() > 1_000_000 {
            return true;
        }
        let room = (PER_FILE - found.count).min(TOTAL - self.count);
        let hits = self
            .matcher
            .matches_checked(line, room + 1, &|| self.stop.stopped());
        if let Some(&(col, len)) = hits.first() {
            let n = hits.len().min(room);
            let offset = col.saturating_sub(60);
            let snippet = line.chars().skip(offset).take(240).collect();
            found.hits.push(Hit {
                unit,
                pos: Pos::new(row, col),
                len,
                count: n,
                snippet,
                offset,
            });
            found.count += n;
            self.count += n;
            if found.count >= PER_FILE || self.count >= TOTAL {
                self.truncated = true;
                return false;
            }
        }
        true
    }
    fn file(&mut self, path: PathBuf, version: Version, buf: Buffer) -> bool {
        let mut found = ResultFile::new(path, version);
        for i in 0..buf.lines() {
            if self.stop.stopped() {
                return false;
            }
            if self.query.regex && buf.len(i) > 1_000_000 {
                continue;
            }
            if !self.record(&mut found, &buf.line(i), i, None) {
                break;
            }
        }
        self.finish(found)
    }

    fn document<'a>(
        &mut self,
        path: PathBuf,
        kind: Kind,
        stamp: Option<crate::document::Stamp>,
        parts: impl IntoIterator<Item = &'a Buffer>,
    ) -> bool {
        let mut found = ResultFile::new(path, Version::Document(kind, stamp));
        let stop = self.stop.clone();
        let result = documents::visit(
            kind,
            parts,
            || stop.stopped(),
            |unit, row, line| self.record(&mut found, line, row, Some(unit)),
        );
        match result {
            Ok(limited) => self.truncated |= limited,
            Err(_) => {
                self.count -= found.count;
                return !self.stop.stopped();
            }
        }
        self.finish(found)
    }

    fn finish(&mut self, found: ResultFile) -> bool {
        if self.stop.stopped() {
            return false;
        }
        if found.count > 0 {
            self.files += 1;
            if self.tx.send(Event::File(found)).is_err() {
                return false;
            }
        }
        if self.files >= FILES || self.count >= TOTAL {
            self.truncated = true;
            return false;
        }
        true
    }
}

pub(super) fn start(e: &Editor, query: Query, worker: &mut Worker<Event>) {
    let opened = inputs(e);
    // Skip every open path on disk, including the hidden original behind a
    // reader. Copy only persistent section roots, never layout or page rasters.
    let paths: HashSet<_> = e.docs.iter().filter_map(|d| d.path.clone()).collect();
    // An RTF tab can also show the original markup. Parse a clean copy
    // on the search worker. Never land a hit in unsaved markup.
    let markup: Vec<_> = e
        .docs
        .iter()
        .filter_map(|d| {
            if !query.docs
                || d.reader.is_some()
                || !d.is_rtf()
                || d.modified()
                || d.buffer.bytes() as u64 > documents::MAX_BYTES
            {
                return None;
            }
            Some((d.path.clone()?, d.stamp, d.buffer.clone()))
        })
        .collect();
    let readers: Vec<_> = e
        .docs
        .iter()
        .filter_map(|d| {
            if !query.docs {
                return None;
            }
            let path = d.path.as_ref()?;
            let r = d.reader.as_ref()?;
            if r.kind == Kind::Zip || d.stamp.is_some_and(|s| s.len > documents::MAX_BYTES) {
                return None;
            }
            Some((
                path.clone(),
                r.kind,
                d.stamp,
                r.parts.iter().map(|s| s.body.clone()).collect::<Vec<_>>(),
            ))
        })
        .collect();
    worker.start(move |stop, tx| {
        let matcher = match query.compile() {
            Ok(p) => p,
            Err(msg) => {
                let _ = tx.send(Event::Error(msg.into()));
                return;
            }
        };
        let root = query.root.clone();
        let mut scan = Scan {
            stop: stop.clone(),
            tx,
            query,
            matcher,
            count: 0,
            files: 0,
            truncated: false,
        };
        for (path, version, buf) in opened {
            if stop.stopped() {
                return;
            }
            if scan.query.includes(&path) && !scan.file(path, version, buf) {
                break;
            }
        }
        for (path, kind, stamp, parts) in readers {
            if scan.stop.stopped() || scan.count >= TOTAL || scan.files >= FILES {
                break;
            }
            if scan.query.includes(&path) && !scan.document(path, kind, stamp, &parts) {
                break;
            }
        }
        for (path, stamp, buf) in markup {
            if stop.stopped() || scan.count >= TOTAL || scan.files >= FILES {
                break;
            }
            if scan.query.includes(&path)
                && let Ok(section) = crate::formats::rtf::read(&buf.text())
                && !scan.document(path, Kind::Rtf, stamp, [&section.body])
            {
                break;
            }
        }
        if scan.count < TOTAL && scan.files < FILES {
            workspace::walk(&root, &stop, |path| {
                if paths.contains(&path) || !scan.query.includes(&path) {
                    return true;
                }
                if documents::extension(&path) {
                    if scan.query.docs
                        && let Some((reader, stamp)) =
                            file::search_reader(&path, documents::MAX_BYTES, &stop)
                    {
                        return scan.document(
                            path,
                            reader.kind,
                            Some(stamp),
                            reader.parts.iter().map(|p| &p.body),
                        );
                    }
                    return !stop.stopped();
                }
                let Some((buf, version)) = load_for_search(&path) else {
                    return true;
                };
                scan.file(path, version, buf)
            })
        }
        let _ = scan.tx.send(Event::Done(scan.truncated));
    })
}

pub(super) fn replace(e: &Editor, which: Option<usize>, worker: &mut Worker<Event>) {
    let q = e.panel.query(&e.root);
    let repl = e.panel.fields[1].text.clone();
    let opened = inputs(e);
    let skipped = if which.is_none() {
        e.panel.skipped_documents()
    } else {
        0
    };
    let files = e
        .panel
        .replaceable_files(which)
        .map(|f| (f.path.clone(), f.version))
        .collect::<Vec<_>>();
    worker.start(move |stop, tx| {
        let prepare = || -> Result<Vec<Staged>, String> {
            if files.is_empty() || files.len() > 50 {
                return Err("No eligible text files to replace".into());
            }
            let p = q.compile()?;
            let mut results = Vec::new();
            let mut bytes = 0;
            for (path, version) in files {
                if stop.stopped() {
                    return Err("Cancelled".into());
                }
                if matches!(version, Version::Document(..)) || documents::extension(&path) {
                    return Err("Cannot replace in a document".into());
                }
                let mut disk = None;
                let buf = if let Some((_, v, b)) = opened.iter().find(|(p, _, _)| p == &path) {
                    if *v != version {
                        return Err("Document changed — run a fresh search".into());
                    }
                    b.clone()
                } else {
                    if file::stamp(&path).ok().flatten().map(Version::Disk) != Some(version) {
                        return Err("File changed — run a fresh search".into());
                    }
                    let d = file::open_checked(&path, false, true, Some(&stop))
                        .map_err(|err| err.to_string())?;
                    if d.readonly
                        || d.reader.is_some()
                        || d.pager.is_some()
                        || d.image.is_some()
                        || d.stamp.map(Version::Disk) != Some(version)
                    {
                        return Err("File changed or read-only — run a fresh search".into());
                    }
                    let b = d.buffer.clone();
                    disk = Some(d);
                    b
                };
                let (count, buffer) = p.replace_checked(&buf, &repl, &|| stop.stopped())?;
                if count == 0 {
                    continue;
                }
                bytes += buffer.bytes() + buf.bytes();
                if bytes > 128 * 1024 * 1024 {
                    return Err("Too much data to stage — narrow the search".into());
                }
                results.push(Staged {
                    path,
                    version,
                    disk,
                    buffer,
                    count,
                })
            }
            Ok(results)
        };
        let _ = tx.send(match prepare() {
            Ok(v) => Event::Replaced(v, skipped),
            Err(msg) => Event::Error(msg),
        });
    });
}

pub(super) fn receive(e: &mut Editor, event: Event) {
    match event {
        Event::File(f) => e.panel.add(f),
        Event::Done(truncated) => {
            e.panel.running = false;
            e.panel.truncated = truncated;
        }
        Event::Error(s) => {
            e.panel.running = false;
            e.panel.note = s;
            e.panel.snapshot = None;
        }
        Event::Replaced(plans, skipped) => {
            e.panel.running = false;
            if !e.panel.fresh(&e.root) {
                e.panel.note = "Search changed — nothing replaced".into();
                return;
            }
            let valid = plans.iter().all(|plan| {
                let d = e.docs.iter().find(|d| d.path.as_ref() == Some(&plan.path));
                if e.config.readonly || documents::extension(&plan.path) {
                    return false;
                }
                match plan.version {
                    Version::Document(..) => false,
                    Version::Open(id, revision) => d.is_some_and(|d| {
                        d.id == id
                            && d.revision == revision
                            && !d.readonly
                            && d.reader.is_none()
                            && d.image.is_none()
                            && d.pager.is_none()
                    }),
                    Version::Disk(s) => {
                        d.is_none() && file::stamp(&plan.path).ok() == Some(Some(s))
                    }
                }
            });
            if !valid {
                e.panel.note = "Files changed — run a fresh search".into();
                e.panel.snapshot = None;
                return;
            }
            let count: usize = plans.iter().map(|p| p.count).sum();
            let n = plans.len();
            let original = e.active;
            for mut plan in plans {
                if let Some(d) = plan.disk.take() {
                    e.loaded(d)
                }
                if let Some(d) = e
                    .docs
                    .iter_mut()
                    .find(|d| d.path.as_ref() == Some(&plan.path))
                {
                    d.install_edit(plan.buffer)
                }
            }
            e.switch(original);
            e.ensure_visible();
            e.panel.visible = false;
            e.panel.snapshot = None;
            let note = crate::search_panel::skip_note(skipped);
            e.status =
                format!("Replaced {count} occurrences in {n} files{note} — review, then Ctrl+S")
        }
    }
}
