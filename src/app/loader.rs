//! Large text, table indexes and expensive decoders leave the input loop.
//! Requests are processed in order, and cancelling drops the result channel
//! as well as the queue. A stale job can never install a document.
use crate::{buffer::Pos, document::Document, editor::Editor, file, jobs::Worker};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Target {
    File(usize),
    Match(Pos, usize),
    Document(crate::search_panel::documents::Destination),
    Problem(Pos),
    Revert(u64),
    Pipe,
}
struct Loaded {
    doc: Document,
    warning: Option<&'static str>,
}
#[derive(Default)]
pub(super) struct Loader {
    worker: Worker<io::Result<Loaded>>,
    queue: VecDeque<(PathBuf, Target)>,
    active: Option<(PathBuf, Target, Instant)>,
    select_first: bool,
}
pub(crate) fn asynchronous(path: &Path) -> bool {
    let Ok(m) = path.metadata() else { return false };
    if !m.is_file() {
        return false;
    }
    if m.len() > 2 * 1024 * 1024 || crate::formats::svg::is_path(path) && m.len() > 64 * 1024 {
        return true;
    }
    if m.len() < 2 {
        return false;
    }
    let mut buf = [0u8; 1024];
    let Ok(n) = fs::File::open(path).and_then(|mut f| f.read(&mut buf)) else {
        return false;
    };
    let head = &buf[..n];
    if head.starts_with(&[255, 216, 255]) && m.len() <= 65536 {
        // Inspect all scan markers before admitting a small single-scan
        // baseline to the input loop. A tiny progressive file can still
        // require repeated full-image passes.
        let mut bytes = Vec::with_capacity(m.len() as usize);
        if fs::File::open(path)
            .and_then(|f| f.take(65537).read_to_end(&mut bytes))
            .is_err()
            || bytes.len() != m.len() as usize
        {
            return true;
        }
        return !crate::formats::image::jpeg_cost_hint(&bytes).is_some_and(|(pixels, scans)| {
            pixels <= 256 * 1024 && scans == 1 && !bytes.windows(2).any(|m| m == [255, 194])
        });
    }
    // Even a tiny ZIP may contain an expensive workbook.
    if crate::formats::zip::magic(head) || crate::formats::image::expensive(head) {
        return true;
    }
    m.len() > 65536
        && (crate::formats::image::recognized(head)
            || head.starts_with(b"PK")
            || head.windows(5).any(|s| s == b"%PDF-")
            || crate::formats::rtf::looks_like(head))
}

fn arrived(e: &mut Editor, path: &Path, target: Target) {
    if e.doc().path.as_deref() != Some(path) {
        return;
    }
    // A directory argument also opens the explorer. A later graphics
    // reply must not displace a file explicitly requested alongside it.
    e.explorer.offer = None;
    if !matches!(target, Target::File(0) | Target::Document(_)) {
        e.doc_mut().show_source()
    }
    if matches!(
        target,
        Target::File(1..) | Target::Match(..) | Target::Problem(_)
    ) {
        // Explicit source locations address the markup, not its preview.
        e.doc_mut().leave_rtf();
    }
    match target {
        Target::File(0) | Target::Revert(_) | Target::Pipe => return,
        Target::File(n) => e.doc_mut().goto_text(Pos::start(n - 1)),
        Target::Document(hit) => e.document_match(hit),
        Target::Match(pos, len) => {
            let d = e.doc_mut();
            d.goto_text(pos);
            if d.table.is_none() && d.pager.is_none() {
                d.select(pos, Pos::new(pos.line, pos.col.saturating_add(len)))
            }
        }
        Target::Problem(pos) => e.go_problem(pos),
    }
    e.ensure_visible()
}
pub(super) fn spin(e: &mut Editor, frame: &mut Instant, now: Instant) -> bool {
    if let Some((_, n)) = &mut e.loading
        && now.duration_since(*frame) >= Duration::from_millis(100)
    {
        *frame = now;
        *n = (*n + 1) % 10;
        return true;
    }
    false
}

impl Loader {
    pub fn paths(&mut self, e: &mut Editor, paths: &[(PathBuf, usize)]) {
        self.select_first = paths.len() > 1;
        self.queue.extend(paths.iter().map(|(p, n)| {
            let source = if crate::platform::inherited_pipe(p) {
                Target::Pipe
            } else {
                Target::File(*n)
            };
            (p.clone(), source)
        }));
        self.start(e)
    }
    pub fn open(&mut self, e: &mut Editor, path: PathBuf, target: Target) {
        self.queue.push_back((path, target));
        if self.active.is_none() {
            self.start(e)
        }
    }
    fn start(&mut self, e: &mut Editor) {
        while let Some((path, target)) = self.queue.pop_front() {
            let path = super::expand(&path);
            let path = match if matches!(target, Target::Pipe) {
                Ok(path.clone())
            } else {
                file::canonical(&path)
            } {
                Ok(p) => p,
                Err(err) => {
                    e.open_error(format!("{}: {err}", path.display()));
                    continue;
                }
            };
            if matches!(target, Target::Problem(_)) && !path.is_file() {
                e.status = format!("File not found: {}", path.display());
                continue;
            }
            if !matches!(target, Target::Revert(_) | Target::Pipe)
                && (e.docs.iter().any(|d| d.path.as_ref() == Some(&path)) || !asynchronous(&path))
            {
                super::load(e, &path);
                arrived(e, &path, target);
                continue;
            }
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let (ro, paged) = (e.config.readonly, e.config.paged);
            e.loading = Some((name, 0));
            self.active = Some((path.clone(), target, Instant::now()));
            self.worker.start(move |stop, tx| {
                let opened = if matches!(target, Target::Pipe) {
                    file::read_pipe(&path, &stop)
                } else {
                    file::open_checked(&path, ro, paged, Some(&stop))
                };
                let result = opened.and_then(|mut doc| {
                    if stop.stopped() {
                        return Err(io::Error::other("Cancelled"));
                    }
                    let mut warning = None;
                    if doc.pager.is_some() || doc.reader.is_some() || doc.image.is_some() {
                        if !matches!(target, Target::Revert(_) | Target::Pipe) {
                            super::store::load_position(&mut doc);
                        }
                    } else if let Some(sep) = crate::csv::delimiter(&path) {
                        match crate::csv::Table::build_checked(&doc.buffer, sep, || stop.stopped())
                        {
                            Ok(t) => doc.table = Some(t),
                            Err(err) => warning = Some(err),
                        }
                    }
                    Ok(Loaded { doc, warning })
                });
                if stop.stopped() {
                    drop(result);
                } else {
                    let opened = result.is_ok();
                    if tx.send(result).is_ok() && opened {
                        return;
                    }
                }
                // A cancelled or failed decode never gets a tab close.
                // The worker may still own a partial buffer when Escape
                // repaints the editor, so release pages after dropping it.
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                crate::platform::process::release_unused_pages();
            });
            return;
        }
        if std::mem::take(&mut self.select_first) {
            if e.docs.iter().any(|d| d.path.is_some()) {
                e.explorer.offer = None;
                e.explorer.focused = false;
            }
            e.switch(0)
        }
    }
    pub fn cancel(&mut self, e: &mut Editor) {
        // Dropping the receiver can discard a complete document even
        // before the worker marks its task done. Test no progress flag
        // here. If a partial result is still in flight, its owner will
        // also reclaim after it stops.
        self.worker.cancel();
        self.active = None;
        self.queue.clear();
        self.select_first = false;
        e.loading = None;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        crate::platform::process::release_unused_pages();
        e.status = "Open cancelled".into()
    }
    pub fn tick(&mut self, e: &mut Editor) -> bool {
        let Some((path, target, frame)) = self.active.as_mut() else {
            return false;
        };
        let Some(result) = self.worker.receive() else {
            if !self.worker.running() {
                self.cancel(e);
                e.error("File reader stopped".into());
                return true;
            }
            return spin(e, frame, Instant::now());
        };
        e.loading = None;
        match result {
            Ok(loaded)
                if matches!(target, Target::Pipe)
                    || file::stamp(path).ok() == Some(loaded.doc.stamp) =>
            {
                e.explorer.focused &= loaded.doc.image.is_some();
                if !matches!(target, Target::Pipe) {
                    let verb = if loaded.doc.pager.is_some() {
                        "indexing"
                    } else if loaded.doc.reader.is_some() {
                        "reading"
                    } else {
                        "loading"
                    };
                    e.notify(format!("Finished {verb} {}", loaded.doc.name()));
                }
                if let Target::Revert(id) = *target {
                    if e.doc().is_word() {
                        e.word_reloaded(loaded.doc, id);
                    } else {
                        e.image_reloaded(loaded.doc, id);
                    }
                } else {
                    e.install(loaded.doc, false);
                    arrived(e, path, *target);
                }
                if let Some(warning) = loaded.warning {
                    e.status = format!("{warning} — opened as text")
                }
            }
            Ok(stale) => {
                drop(stale);
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                crate::platform::process::release_unused_pages();
                e.error("File changed while opening".into())
            }
            Err(err) => e.open_error(format!("{}: {err}", path.display())),
        }
        self.active = None;
        self.start(e);
        true
    }
}
