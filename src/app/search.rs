//! Search open buffer snapshots before walking disk. No worker can mutate
//! editor state or write a match to disk.
use crate::{
    buffer::{Buffer, Pos},
    document::Document,
    editor::Editor,
    file,
    jobs::{Cancellation, Worker},
    search_panel::{Hit, Matcher, Query, ResultFile, Version},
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
    Replaced(Vec<Staged>),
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
            Some((
                d.path.clone()?,
                Version::Open(d.id, d.revision),
                d.buffer.clone(),
            ))
        })
        .collect()
}

pub(super) fn load_for_search(path: &Path) -> Option<(Buffer, Version)> {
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
                | "pdf"
                | "xlsx"
                | "docx"
                | "epub"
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
    if bytes.contains(&0) {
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
    fn file(&mut self, path: PathBuf, version: Version, buf: Buffer) -> bool {
        let mut found = ResultFile {
            path,
            version,
            hits: vec![],
            collapsed: false,
            count: 0,
        };
        for i in 0..buf.lines() {
            if self.stop.stopped() {
                return false;
            }
            if buf.len(i) > 1_000_000 && self.query.regex {
                continue;
            }
            let line = buf.line(i);
            let room = (PER_FILE - found.count).min(TOTAL - self.count);
            let hits = self.matcher.matches(&line, room + 1);
            if hits.is_empty() {
                continue;
            }
            if hits.len() > room {
                self.truncated = true
            }
            let n = hits.len().min(room);
            if n == 0 {
                break;
            }
            let (col, len) = hits[0];
            let offset = col.saturating_sub(60);
            let snippet = line.chars().skip(offset).take(240).collect();
            found.hits.push(Hit {
                pos: Pos::new(i, col),
                len,
                count: n,
                snippet,
                offset,
            });
            found.count += n;
            self.count += n;
            if found.count >= PER_FILE || self.count >= TOTAL {
                self.truncated = true;
                break;
            }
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
        let mut paths = HashSet::new();
        for (path, version, buf) in opened {
            if stop.stopped() {
                return;
            }
            paths.insert(path.clone());
            if scan.query.includes(&path) && !scan.file(path, version, buf) {
                break;
            }
        }
        if scan.count < TOTAL && scan.files < FILES {
            workspace::walk(&root, &stop, |path| {
                if paths.contains(&path) || !scan.query.includes(&path) {
                    return true;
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
    let files = e
        .panel
        .files
        .iter()
        .enumerate()
        .filter(|(i, _)| which.is_none_or(|v| *i == v))
        .map(|(_, f)| (f.path.clone(), f.version))
        .collect::<Vec<_>>();
    worker.start(move |stop, tx| {
        let prepare = || -> Result<Vec<Staged>, String> {
            let p = q.compile()?;
            let mut results = Vec::new();
            let mut bytes = 0;
            for (path, version) in files {
                if stop.stopped() {
                    return Err("Cancelled".into());
                }
                let mut disk = None;
                let buf = if let Some((_, v, b)) = opened.iter().find(|(p, _, _)| p == &path) {
                    if *v != version {
                        return Err("Document changed — run a fresh search".into());
                    }
                    b.clone()
                } else {
                    let d = file::open(&path, false).map_err(|err| err.to_string())?;
                    if d.readonly || d.stamp.map(Version::Disk) != Some(version) {
                        return Err("File changed or read-only — run a fresh search".into());
                    }
                    let b = d.buffer.clone();
                    disk = Some(d);
                    b
                };
                let (count, buffer) = p.replace(&buf, &repl)?;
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
            Ok(v) => Event::Replaced(v),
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
        Event::Replaced(plans) => {
            e.panel.running = false;
            if !e.panel.fresh(&e.root) {
                e.panel.note = "Search changed — nothing replaced".into();
                return;
            }
            let valid = plans.iter().all(|plan| {
                let d = e.docs.iter().find(|d| d.path.as_ref() == Some(&plan.path));
                match plan.version {
                    Version::Open(id, revision) => {
                        d.is_some_and(|d| d.id == id && d.revision == revision && !d.readonly)
                    }
                    Version::Disk(s) => {
                        !e.config.readonly
                            && d.is_none()
                            && file::stamp(&plan.path).ok() == Some(Some(s))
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
            e.status = format!("Replaced {count} occurrences in {n} files — review, then Ctrl+S")
        }
    }
}
