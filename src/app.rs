//! IO shell. Interpret effects synchronously between keys, repaint once after
//! draining each available input batch, and restore the terminal on every exit.
mod animation;
mod control;
mod definitions;
#[cfg(test)]
pub(crate) use definitions::original as original_definitions;
mod display;
mod filter;
mod folder;
#[cfg(test)]
pub(crate) use folder::{Thumbs, original_folder_io};
mod follow;
mod fonts;
#[cfg(test)]
pub(crate) use fonts::original_discovery;
mod git;
#[cfg(test)]
pub(crate) use git::original_badge_driver;
mod graphics;
#[cfg(test)]
pub(crate) use graphics::original_graphics_io;
mod highlight;
mod journal;
#[cfg(test)]
pub(crate) use journal::original_journal;
mod lint;
#[cfg(test)]
pub(crate) use lint::original_lint;
mod loader;
#[cfg(test)]
pub(crate) use loader::asynchronous;
mod location;
use loader::Target as Destination;
#[cfg(test)]
pub(crate) use location::original_typeahead;
#[cfg(test)]
#[path = "../tests/original/reload.rs"]
pub(crate) mod original_reload;
#[cfg(test)]
pub(crate) use search::original as original_workspace;
mod pagination;
mod photo;
#[cfg(test)]
pub(crate) use photo::original_photo;
mod picture;
mod poll;
mod preview;
#[cfg(test)]
pub(crate) use preview::{original_quick_load, original_thumb};
mod problems;
mod search;
mod settings;
mod store;
#[cfg(test)]
pub(crate) use store::original_session;
mod terminal;
#[cfg(test)]
pub(crate) use terminal::original_terminal_io;
mod transfer;
mod vector;
#[cfg(test)]
pub(crate) use vector::{original_pdf_view, original_svg_view};
mod walk;
use crate::{
    config::Config,
    editor::{Editor, Effect},
    file::{self, SaveError},
    input::{Decoder, Key},
    platform::{Input, Terminal},
    render::Renderer,
};
pub use settings::read as read_config;
use std::{
    collections::VecDeque,
    env,
    io::{self, Write},
    path::{Path, PathBuf},
};
#[cfg(test)]
pub(crate) use walk::original_picker;

pub fn config_path() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .or_else(|| env::var_os("APPDATA").map(PathBuf::from))
        .map(|dir| dir.join("cmedit-rs/config"))
}

pub fn expand(path: &Path) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("~")
        && let Some(home) = env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    path.into()
}

pub fn load(e: &mut Editor, path: &Path) {
    let path = expand(path);
    let path = match file::canonical(&path) {
        Ok(p) => p,
        Err(err) => {
            e.open_error(format!("{}: {err}", path.display()));
            return;
        }
    };
    if path.is_dir() {
        list(e, crate::browser::Target::Explorer, path, true);
        return;
    }
    if let Some(i) = e.docs.iter().position(|d| d.path.as_ref() == Some(&path)) {
        e.explorer.focused = false;
        e.switch(i);
        return;
    }
    let result = file::open_view(&path, e.config.readonly, e.config.paged);
    match result {
        Ok(mut d) => {
            if d.pager.is_some() || d.reader.is_some() || d.image.is_some() {
                store::load_position(&mut d)
            }
            e.explorer.focused = false;
            e.loaded(d)
        }
        Err(err) => e.open_error(format!("{}: {err}", path.display())),
    }
}

fn list(e: &mut Editor, target: crate::browser::Target, path: PathBuf, reset: bool) {
    match crate::file_ops::listing(&path) {
        Ok(entries) => {
            e.listed(target, path, entries, reset);
            if reset && target == crate::browser::Target::Explorer {
                for action in e.offer_folder() {
                    if let Effect::Folder(path, visit) = action {
                        folder::open(e, path, visit)
                    }
                }
            }
        }
        Err(err) => e.open_error(format!("{}: {err}", path.display())),
    }
}

enum FileEvent {
    Progress(u64, u64),
    Done(Vec<FileResult>, bool),
}
type FileResult = (crate::browser::Operation, io::Result<PathBuf>);

fn delete_report(results: &[FileResult]) -> Option<Result<String, String>> {
    use crate::browser::Operation;
    let mut failure = None;
    let mut deleted = 0;
    for (op, result) in results {
        let Operation::Delete(path) = op else {
            return None;
        };
        match result {
            Ok(_) => deleted += 1,
            Err(err) if failure.is_none() => failure = Some((path, err)),
            Err(_) => {}
        }
    }
    let name = |p: &Path| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    };
    if let Some((path, err)) = failure {
        let why = match err.kind() {
            io::ErrorKind::NotFound => "no longer exists".to_owned(),
            io::ErrorKind::PermissionDenied => "permission denied".to_owned(),
            _ => err.to_string(),
        };
        return Some(Err(format!(
            "Deleted {deleted} of {}; could not delete {}: {why}",
            results.len(),
            name(path)
        )));
    }
    match results {
        [] => None,
        [(Operation::Delete(path), _)] => Some(Ok(format!("Deleted {}", name(path)))),
        _ => Some(Ok(format!("Deleted {deleted} items"))),
    }
}
#[derive(Default)]
pub struct Jobs {
    journals: journal::Journals,
    shells: terminal::Shells,
    scans: problems::Scans,
    lint: lint::Lint,
    loader: loader::Loader,
    photo: photo::Driver,
    location: location::Driver,
    vectors: vector::Driver,
    fonts: fonts::Driver,
    picture: crate::jobs::Worker<picture::Result>,
    raster: crate::jobs::Worker<Result<crate::picture::Product, &'static str>>,
    link: crate::jobs::Worker<Result<(), String>>,
    store: store::Store,
    file: crate::jobs::Worker<FileEvent>,
    transfer: transfer::Driver,
    thumbs: folder::Thumbs,
    preview: preview::Driver,
    git: git::Driver,
    highlight: highlight::Driver,
    follow: follow::Follow,
    walk: walk::Walk,
    definitions: crate::jobs::Worker<Vec<crate::picker::Entry>>,
    search: crate::jobs::Worker<search::Event>,
    filter: crate::jobs::Worker<(crate::editor::Filter, Result<String, String>)>,
    save: crate::jobs::Worker<crate::editor::SaveResults>,
}

pub fn apply(e: &mut Editor, effects: Vec<Effect>, jobs: &mut Jobs) -> bool {
    let mut pending = VecDeque::from(effects);
    while let Some(effect) = pending.pop_front() {
        match effect {
            Effect::PictureOut(path) => {
                if let Err(err) = picture::start(e, path, &mut jobs.picture) {
                    e.error(format!("Picture: {err}"))
                }
            }
            Effect::Raster(work) => {
                if let Some(plan) = e.raster_plan(work) {
                    jobs.raster.start(move |stop, tx| {
                        let result = plan.run(|| stop.stopped());
                        if !stop.stopped() {
                            let _ = tx.send(result);
                        }
                    })
                } else {
                    e.cancel_raster()
                }
            }
            Effect::CancelPicture => {
                jobs.raster.cancel();
                e.cancel_raster();
                jobs.picture.cancel();
                e.picture_busy = false;
                e.error("Cancelled".into())
            }
            Effect::DropOffer(paths, dir) => {
                if paths.iter().all(|p| !Path::new(p).exists()) {
                    e.offer_upload(paths, dir)
                }
            }
            Effect::Transfer(task) => jobs.transfer.start(e, task),
            Effect::CancelTransfer => jobs.transfer.cancel(),
            Effect::Quit if jobs.transfer.busy() => {
                e.dialog = Some(crate::dialog::Dialog::new(
                    crate::dialog::Kind::TerminalQuit,
                    "File transfer in progress",
                    if e.file_work {
                        "Quitting stops both the transfer and the move or copy."
                    } else {
                        "Quitting stops it before it finishes."
                    },
                    &["Stop and Quit", "Cancel"],
                ))
            }
            Effect::Quit if e.file_work => {
                e.dialog = Some(crate::dialog::Dialog::new(
                    crate::dialog::Kind::TerminalQuit,
                    "Copying Files",
                    "Quitting stops the move or copy in progress.",
                    &["Stop and Quit", "Cancel"],
                ))
            }
            Effect::Quit if jobs.shells.busy() => {
                e.dialog = Some(crate::dialog::Dialog::new(
                    crate::dialog::Kind::TerminalQuit,
                    "Running Commands",
                    "A terminal is running a command. Quit anyway?",
                    &["Quit", "Cancel"],
                ));
            }
            Effect::Quit | Effect::QuitConfirmed => return true,
            Effect::Terminal(req) => jobs.shells.apply(e, req),
            Effect::Problem(path, pos) => jobs.loader.open(e, path, Destination::Problem(pos)),
            Effect::OpenLink(url) => problems::open_url(url, &mut jobs.link),
            Effect::ScanErrors => {
                if let Some(t) = e.terminal.tab_mut() {
                    jobs.scans.start(t, true)
                }
            }
            Effect::Filter(task) => jobs.filter.start(move |stop, tx| {
                let result = filter::run(&task, &stop);
                if !stop.stopped() {
                    let _ = tx.send((task, result));
                }
            }),
            Effect::SaveSettings => {
                if let Some(st) = &e.settings {
                    let result = settings::write(&st.draft)
                        .map_err(|e| format!("Could not save settings: {e}"));
                    e.settings_saved(result)
                }
            }
            Effect::Search(q) => search::start(e, q, &mut jobs.search),
            Effect::Stage(which) => search::replace(e, which, &mut jobs.search),
            Effect::DocumentMatch(path, hit) => {
                jobs.loader.open(e, path, Destination::Document(hit))
            }
            Effect::Jump(path, pos, len) => jobs.loader.open(e, path, Destination::Match(pos, len)),
            Effect::CancelLoad => jobs.loader.cancel(e),
            Effect::Recover(i) => jobs.journals.resolve(e, i),
            Effect::Restore(path) => {
                if let Some(session) = store::read_session(&path) {
                    jobs.store.restore(e, session)
                } else {
                    e.error("Session is no longer available".into())
                }
            }
            Effect::Walk(root) => jobs.walk.picker(root),
            Effect::CancelWalk => {
                jobs.walk.cancel_picker();
                jobs.definitions.cancel()
            }
            Effect::Definitions(name, root) => {
                definitions::start(e, name, root, &mut jobs.definitions)
            }
            Effect::DefinitionJump(path, pos, len, version) => {
                if definitions::current(e, &path, version) {
                    pending.push_back(Effect::Jump(path, pos, len))
                } else {
                    e.status = "Definition changed — press F12 to search again".into()
                }
            }
            Effect::List(target, path, reset) => list(e, target, path, reset),
            Effect::CloseFolder => {
                e.explorer = Default::default();
                e.panel.root = None;
                e.root = env::current_dir().unwrap_or_else(|_| ".".into());
                e.ensure_visible()
            }
            Effect::Folder(path, visit) => folder::open(e, path, visit),
            Effect::Inspect(request) => jobs.location.start(e, request),
            Effect::FileOp(op) => pending.push_front(Effect::FileBatch(vec![op])),
            Effect::KeepBoth(mut ops, i, path) => match crate::file_ops::available_copy(&path) {
                Ok(dest) => {
                    if let crate::browser::Operation::Copy(_, p)
                    | crate::browser::Operation::Move(_, p) = &mut ops[i]
                    {
                        *p = dest
                    }
                    pending.push_front(Effect::FileBatch(ops))
                }
                Err(err) => e.error(err.to_string()),
            },
            Effect::CancelFiles => {
                jobs.file.request_stop();
                e.status = "Cancelling…".into()
            }
            Effect::FileBatch(ops) => {
                if jobs.file.running() {
                    if e.naming().is_some_and(|n| n.busy) {
                        e.name_finished(Some("A file operation is already running"), false);
                    }
                    e.status = "A file operation is already running".into();
                    continue;
                }
                use crate::browser::Operation::{Copy, Move};
                let collision = ops.iter().enumerate().find_map(|(i, op)| {
                    if let Copy(p, d) | Move(p, d) = op
                        && (d.exists() || d.is_symlink())
                    {
                        let can_replace = !d.is_symlink()
                            && p.is_file()
                            && !p.is_symlink()
                            && !e.docs.iter().any(|open| open.path.as_ref() == Some(d));
                        let stamp = if can_replace {
                            file::stamp(d).ok().flatten()
                        } else {
                            None
                        };
                        Some((
                            i,
                            d.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned(),
                            stamp,
                        ))
                    } else {
                        None
                    }
                });
                if let Some((i, name, stamp)) = collision {
                    let buttons: &[&str] = if stamp.is_some() {
                        &["Keep Both", "Replace", "Cancel"]
                    } else {
                        &["Keep Both", "Cancel"]
                    };
                    e.dialog = Some(crate::dialog::Dialog::new(
                        crate::dialog::Kind::FileClash(ops, i, stamp),
                        "File already exists",
                        &format!("{name} already exists in the destination."),
                        buttons,
                    ));
                    continue;
                }
                e.status = "Working…".into();
                e.file_work = true;
                jobs.file.start(move |stop, tx| {
                    let mut last = None::<std::time::Instant>;
                    let mut results = vec![];
                    for op in ops {
                        if stop.stopped() {
                            break;
                        }
                        let result = crate::file_ops::perform(&op, &stop, |done, total| {
                            if total > 1024 * 1024
                                && last.is_none_or(|then| then.elapsed().as_millis() >= 75)
                            {
                                let _ = tx.try_send(FileEvent::Progress(done, total));
                                last = Some(std::time::Instant::now())
                            }
                        });
                        results.push((op, result));
                    }
                    let _ = tx.send(FileEvent::Done(results, stop.stopped()));
                });
            }
            Effect::Open(path) => jobs.loader.open(e, path, Destination::File(0)),
            Effect::Reload(path) if e.doc().image.is_some() && e.doc().stamp.is_some() => {
                let id = e.doc().id;
                jobs.loader.open(e, path, Destination::Revert(id));
            }
            Effect::Reload(_)
                if e.doc().pager.is_some()
                    || e.doc().reader.is_some()
                    || e.doc().image.is_some() =>
            {
                e.error("Paged view is read-only".into())
            }
            Effect::Reload(path) => match file::open(&path, e.config.readonly) {
                Ok(d) if d.stamp.is_some() => {
                    e.doc_mut().reload(d);
                    e.ensure_visible();
                    e.status = "Reloaded from disk".into()
                }
                Ok(_) => e.error("File no longer exists".into()),
                Err(err) => e.error(format!("Reload failed: {err}")),
            },
            Effect::Batch(tasks) => jobs.save.start(move |stop, tx| {
                let mut results = Vec::new();
                for task in tasks {
                    if stop.stopped() {
                        return;
                    }
                    let d = crate::document::Document::new(task.buffer.clone(), task.format);
                    let result =
                        file::save(&d, &task.path, task.baseline).map_err(|err| match err {
                            SaveError::Conflict(_) => "Changed on disk, use Save to review".into(),
                            SaveError::Io(err) => err.to_string(),
                        });
                    results.push((task, result));
                }
                let _ = tx.send(results);
            }),
            Effect::Save(_, _) if e.doc().image.is_some() || e.doc().pager.is_some() => {
                e.error("Cannot export this view as text".into())
            }
            Effect::Save(path, expected) => {
                let path = match file::canonical(&expand(&path)) {
                    Ok(p) => p,
                    Err(err) => {
                        e.error(format!("Save failed: {err}"));
                        continue;
                    }
                };
                if e.docs
                    .iter()
                    .enumerate()
                    .any(|(i, d)| i != e.active && d.path.as_ref() == Some(&path))
                {
                    e.error("Already open in another document".into());
                    continue;
                }
                if e.doc().source_document().readonly && e.doc().path.as_ref() == Some(&path) {
                    e.error("Choose a different path for this read-only file".into());
                    continue;
                }
                if let Some(r) = &e.doc().source_document().reader {
                    let export = crate::document::Document::new(r.export(), Default::default());
                    match file::save(&export, &path, expected) {
                        Ok(stamp) => e.status = format!("Exported {} bytes", stamp.len),
                        Err(SaveError::Conflict(stamp)) => e.conflict(path, stamp),
                        Err(SaveError::Io(err)) => e.error(format!("Export failed: {err}")),
                    }
                    continue;
                }
                match file::save(e.doc(), &path, expected) {
                    Ok(stamp) => {
                        jobs.git.invalidate();
                        jobs.lint.saved = Some(e.doc().id);
                        pending.extend(e.saved(path, stamp))
                    }
                    Err(SaveError::Conflict(stamp)) => e.conflict(path, stamp),
                    Err(SaveError::Io(err)) => e.error(format!("Save failed: {err}")),
                }
            }
            Effect::Copy => crate::platform::copy(&e.clipboard, !e.caps.windowed()),
            Effect::PasteMenu(target) => {
                // Probe only on an explicit right-click. Choosing Paste
                // reads the current clipboard again, just like Ctrl+V.
                let available = !crate::platform::paste()
                    .as_deref()
                    .unwrap_or(&e.clipboard)
                    .is_empty();
                e.paste_menu_ready(target, available);
            }
            Effect::Paste => {
                if let Some(text) = crate::platform::paste() {
                    e.clipboard = text
                }
                if e.clipboard.is_empty() {
                    e.status = "Clipboard is empty".into()
                } else {
                    pending.extend(e.update(Key::Paste(e.clipboard.clone())))
                }
            }
        }
    }
    false
}

fn update_with_menu_stat(
    e: &mut Editor,
    key: Key,
    stat: impl FnOnce(&Path) -> io::Result<Option<crate::document::Stamp>>,
) -> Vec<Effect> {
    let file_open = e.file_menu_open();
    let effects = e.update(key);
    if !file_open
        && e.file_menu_open()
        && let Some(path) = &e.doc().path
        && let Ok(stamp) = stat(path)
    {
        e.menu_stamp(stamp);
    }
    effects
}

pub fn run(config: Config, paths: &[(PathBuf, usize)], stats: bool) -> io::Result<()> {
    run_display(config, paths, stats, false)
}

pub fn run_display(
    mut config: Config,
    paths: &[(PathBuf, usize)],
    stats: bool,
    native: bool,
) -> io::Result<()> {
    use display::{Batch, Display};
    let mut display = Display::open(native)?;
    if native {
        config.graphics = true;
    }
    let mut jobs = Jobs::default();
    let mut polling = poll::Poll::default();
    let mut animation = animation::Timer::default();
    let mut graphics = graphics::Transfers::default();
    let mut blink = std::time::Instant::now();
    let mut typing = None;
    let restore = config.restore && paths.is_empty();
    let mut e = Editor::new(24, 80, config);
    if native {
        e.caps = crate::caps::Caps::window(crate::platform::gui::CELL);
        display.resize(&mut e);
    }
    e.root = env::current_dir()?;
    e.home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    jobs.store.start(&mut e, restore);
    jobs.loader.paths(&mut e, paths);
    jobs.journals.scan(&mut e);
    if e.loading.is_none() {
        let _ = jobs.store.persist(&e, false);
    }
    let mut clean = false;
    if !display.resize(&mut e) {
        e.ensure_visible();
    }
    let mut reader = display::Reader::default();
    let mut data = [0u8; 32768];
    let mut repaint = true;
    let mut last_turn: Option<std::time::Instant> = None;
    let mut last_click: Option<(usize, usize, std::time::Instant, u8)> = None;
    let mut frames = 0u64;
    let mut bytes = 0u64;
    let mut output: Box<dyn Write> = if native {
        Box::new(io::sink())
    } else {
        Box::new(io::stdout().lock())
    };
    let mut registered = native;
    'driver: loop {
        graphics.expire();
        if !registered && (e.doc().vector.is_some() || e.doc().folder.is_some() || e.graphics()) {
            registered = true;
            if let Display::Tty(term, _) = &mut display
                && let Some(notify) = term.notifier()
            {
                jobs.vectors.notify_on_finish(notify.clone());
                jobs.preview.notify_on_finish(notify.clone());
                jobs.fonts.notify_on_finish(notify);
            }
        }
        // A full-size JPEG result can resume a deferred save, copy or
        // edit. Let an already-received cancellation reach that view first.
        if !reader.pending_escape() {
            let (photo_changed, effects) = jobs.photo.tick(&mut e);
            repaint |= photo_changed;
            if !effects.is_empty() && apply(&mut e, effects, &mut jobs) {
                clean = true;
                break;
            }
        }
        repaint |= jobs.vectors.tick(&mut e, graphics.ready());
        repaint |= jobs.fonts.tick(&mut e, display.needs_glyphs());
        repaint |= display.pending();
        if repaint {
            let mut focus = Vec::new();
            e.sync_terminal_focus(&mut focus);
            if !focus.is_empty() {
                apply(&mut e, focus, &mut jobs);
            }
            e.sync_issues();
            let height = e.layout().view.height;
            let doc = e.doc_mut();
            if let (Some(pg), Some(path)) = (&mut doc.pager, &doc.path)
                && !pg.contains(doc.top.line, height)
                && let Err(err) = pg.fill(path, doc.top.line, height)
            {
                e.error(format!("Page read failed: {err}"))
            }
            bytes += display.frame(&e, &mut output, graphics.local())? as u64;
            frames += 1;
            repaint = false;
        }
        if jobs.highlight.tick(display.highlighting()) {
            repaint = true;
            continue;
        }
        let mut timeout = if jobs.transfer.fast()
            || e.loading.is_some()
            || jobs.shells.pending() && e.saving.is_none()
        {
            1
        } else if jobs.walk.running()
            || jobs.definitions.running()
            || jobs.file.running()
            || jobs.transfer.busy()
            || jobs.thumbs.running()
            || jobs.preview.running()
            || jobs.git.running()
            || jobs.highlight.running()
            || jobs.follow.running()
            || jobs.location.running()
            || jobs.filter.running()
            || jobs.scans.running()
            || jobs.lint.running()
            || jobs.photo.running()
            || jobs.picture.running()
            || jobs.raster.running()
            || jobs.vectors.running()
            || jobs.fonts.running()
            || jobs.save.running()
            || jobs.search.running()
        {
            10
        } else {
            100
        };
        timeout = timeout.min(animation.wait(&e)).min(jobs.shells.wait());
        // Keep batches finite even with a writer continuously feeding input.
        for _ in 0..16 {
            if jobs.transfer.backpressure() {
                break;
            }
            let events = match display.read(
                &mut reader,
                &mut data,
                timeout,
                &jobs.shells,
                jobs.transfer.busy(),
            )? {
                Batch::Idle => break,
                Batch::End => break 'driver,
                Batch::Refresh => {
                    display.resize(&mut e);
                    repaint = true;
                    timeout = 0;
                    continue;
                }
                Batch::Keys(events) => events,
            };
            for mut key in events {
                if let Key::Reply(reply) = &key
                    && !native
                    && reply.starts_with("_G")
                {
                    graphics.reply(reply, &mut output)?;
                }
                if let Key::Reply(s) = &key
                    && s.starts_with("]5113;")
                {
                    jobs.transfer.reply(s);
                    continue;
                }
                if let Key::Mouse(m) | Key::CellMouse(m) = &key
                    && matches!(
                        m.button,
                        crate::input::Button::WheelUp | crate::input::Button::WheelDown
                    )
                    && !m.mods.ctrl
                    && e.doc().pages().is_some_and(|p| !p.width)
                    && e.doc()
                        .vector
                        .as_ref()
                        .is_some_and(|v| v.zoom == crate::vector::view::Zoom::Fit)
                {
                    if last_turn.is_some_and(|t| t.elapsed().as_millis() < 120) {
                        continue;
                    }
                    last_turn = Some(std::time::Instant::now());
                }
                let cell = e.pixel_to_cell(&key);
                if let Key::Mouse(m) | Key::CellMouse(m) = &mut key
                    && m.pressed
                    && !m.drag
                    && m.button == crate::input::Button::Left
                {
                    let spot = cell.unwrap_or((m.x, m.y));
                    let now = std::time::Instant::now();
                    if let Some((x, y, then, n)) = last_click
                        && (x, y) == spot
                        && now.duration_since(then).as_millis() <= 400
                    {
                        m.clicks = n % 3 + 1;
                    }
                    last_click = Some((spot.0, spot.1, now, m.clicks));
                }
                if key == Key::Focus(true) {
                    if !native {
                        Terminal::query_colors(&mut output)?;
                        output.write_all(b"\x1b[16t\x1b[14t")?;
                    }
                    display.refocus();
                    polling.focus();
                }
                let effects = update_with_menu_stat(&mut e, key, file::stamp);
                if apply(&mut e, effects, &mut jobs) {
                    clean = true;
                    break 'driver;
                }
                repaint = true;
            }
            timeout = 0;
        }
        // Keep the busy surface in place until a possible cancellation
        // is decoded. Short frame timers can fire before the Escape delay.
        if !reader.pending_escape() {
            repaint |= jobs.loader.tick(&mut e);
        }
        if repaint && e.loading.is_none() {
            let _ = jobs.store.persist(&e, false);
        }
        repaint |= jobs.shells.pump(&mut e);
        repaint |= jobs.transfer.pump(&mut e, &mut output)?;
        if jobs.transfer.backpressure() {
            std::thread::yield_now()
        }
        repaint |= jobs.scans.pump(&mut e);
        if let Some(Err(msg)) = jobs.link.receive() {
            e.status = msg;
            repaint = true
        }
        if let Err(err) = jobs.journals.tick(&e) {
            let msg = format!("Journal error: {err}");
            if e.status != msg {
                e.status = msg;
                repaint = true;
            }
        }
        for _ in 0..64 {
            let Some(msg) = jobs.search.receive() else {
                break;
            };
            search::receive(&mut e, msg);
            repaint |= e.panel.visible || !e.panel.running;
        }
        if let Some((task, result)) = jobs.filter.receive() {
            e.filter_done(task, result);
            repaint = true
        }
        if let Some(result) = jobs.save.receive() {
            if result.iter().any(|(t, r)| r.is_ok() && t.id == e.doc().id) {
                jobs.git.invalidate();
                jobs.lint.saved = Some(e.doc().id)
            }
            let effects = e.batch_done(result);
            if apply(&mut e, effects, &mut jobs) {
                clean = true;
                break 'driver;
            }
            repaint = true;
        }
        if let Some(result) = reader.cancellable(&mut jobs.raster) {
            let effects = e.raster_done(result);
            if apply(&mut e, effects, &mut jobs) {
                clean = true;
                break 'driver;
            }
            repaint = true
        }
        if let Some(result) = reader.cancellable(&mut jobs.picture) {
            let effects = picture::finish(&mut e, result);
            if apply(&mut e, effects, &mut jobs) {
                clean = true;
                break 'driver;
            }
            repaint = true;
        }
        if !e.picture_busy && e.saving.is_none() && e.loading.is_none() {
            repaint |= polling.tick(&mut e);
        }
        let event = jobs.file.receive();
        if let Some(FileEvent::Progress(done, total)) = event {
            e.status = format!(
                "Copying {} of {}   Esc to cancel",
                crate::file_ops::describe_bytes(done),
                crate::file_ops::describe_bytes(total)
            );
            repaint = true
        }
        if let Some(FileEvent::Done(results, cancelled)) = event {
            e.file_work = false;
            jobs.file.cancel();
            let mut refresh = vec![];
            let mut last = None;
            let mut error = None;
            let deletion = delete_report(&results);
            let mut done = 0;
            let mut verb = "Updated";
            for (op, result) in results {
                use crate::browser::Operation;
                verb = match op {
                    Operation::Move(..) => "Moved",
                    Operation::Copy(..) | Operation::Duplicate(_) => "Copied",
                    Operation::Delete(_) => "Deleted",
                    Operation::Rename(..) => "Renamed",
                    _ => "Created",
                };
                match result {
                    Ok(path) => {
                        done += 1;
                        if matches!(op, Operation::Move(..))
                            && e.explorer.clip.as_ref().is_some_and(|(_, cut)| *cut)
                        {
                            e.explorer.clip = None;
                            e.explorer.files.clear()
                        }
                        for effect in e.file_op_done(op, path.clone()) {
                            if !refresh.contains(&effect) {
                                refresh.push(effect)
                            }
                        }
                        last = Some(path)
                    }
                    Err(err) => error = Some(err),
                }
            }
            let naming = e.naming().is_some_and(|n| n.busy);
            let mut name_status = None;
            if naming {
                let gone = error
                    .as_ref()
                    .is_some_and(|err| err.kind() == io::ErrorKind::NotFound);
                let refusal = error.as_ref().map(|err| match err.kind() {
                    io::ErrorKind::AlreadyExists => "That name is taken".to_string(),
                    io::ErrorKind::NotFound => {
                        "File is no longer there — nothing was renamed".to_string()
                    }
                    _ => format!("Could not change name: {err}"),
                });
                e.name_finished(refusal.as_deref(), gone);
                name_status = refusal.or_else(|| {
                    last.as_ref().map(|path| {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        if verb == "Renamed" {
                            format!("Renamed to {name}")
                        } else {
                            format!("Created {name}")
                        }
                    })
                });
            }
            apply(&mut e, refresh, &mut jobs);
            if let Some(path) = &last
                && let Some(t) = &mut e.explorer.panel
            {
                t.reveal(path)
            }
            if let Some(f) = e.doc().folder.as_ref()
                && (!naming || f.naming.is_none())
            {
                let dir = f.dir.clone();
                let focused = e.explorer.focused;
                folder::open(&mut e, dir, crate::folder::Visit::Refresh);
                e.explorer.focused = focused;
                if let Some(path) = &last
                    && let Some(f) = e.doc_mut().folder.as_mut()
                    && path.exists()
                {
                    f.reveal(path);
                    e.ensure_visible()
                }
            }
            if cancelled {
                e.status = "Cancelled".into()
            } else if let Some(note) = name_status {
                e.status = note;
            } else if let Some(report) = deletion {
                match report {
                    Ok(message) => e.status = message,
                    Err(message) => e.error(message),
                }
            } else if let Some(err) = error {
                e.error(format!("File operation failed: {err}"))
            } else if e.doc().folder.is_some() {
                e.status = format!("{verb} {done} item(s)")
            }
            repaint = true;
        }
        repaint |= jobs.location.tick(&mut e);
        repaint |= jobs.follow.tick(&mut e);
        repaint |= jobs.thumbs.tick(&mut e);
        repaint |= jobs.preview.tick(&mut e);
        repaint |= jobs.git.tick(&mut e);
        repaint |= definitions::tick(&mut e, &mut jobs.definitions);
        repaint |= jobs.walk.tick(&mut e);
        if e.loading.is_none() {
            repaint |= jobs.lint.tick(&mut e);
        }
        repaint |= tick_picture_caret(&mut e, &mut typing, &mut blink, std::time::Instant::now);
        if display.resize(&mut e) {
            // Terminal font zoom can change both the grid and the cell
            // metrics. Some PTYs only propagate rows and columns. Ask for
            // a fresh measurement without blocking the fallback frame.
            if !native && e.caps.has_graphics() {
                output.write_all(b"\x1b[16t\x1b[14t")?;
                display.invalidate();
            }
            repaint = true;
        }
        repaint |= animation.tick(&mut e);
    }
    jobs.transfer.shutdown(&mut output);
    drop(jobs.file);
    drop(jobs.shells);
    jobs.journals.finish(&e, clean);
    let _ = jobs.store.persist(&e, true);
    display.finish(&mut output);
    drop(output);
    let gfx = display.graphics_stats();
    drop(graphics);
    drop(display);
    if stats {
        let unit = if native { "window RGBA" } else { "terminal" };
        eprintln!(
            "CMeDit Rust: {frames} frames, {bytes} {unit} bytes, JPEG decoder ran {} background jobs ({} cancelled)",
            jobs.photo.started, jobs.photo.cancelled
        );
        if gfx.placements > 0 {
            eprintln!(
                "CMeDit Rust: {} graphics placements, {} wire bytes, last transport {}",
                gfx.placements, gfx.wire, gfx.mode
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../tests/original/picture_output.rs"]
pub(crate) mod original_picture_output;

#[cfg(test)]
#[path = "../tests/original/couple_io.rs"]
pub(crate) mod original_couple_io;

/// A changed draft or focus transition supersedes an outstanding blink.
pub(crate) fn tick_picture_caret(
    e: &mut Editor,
    typing: &mut Option<(u64, u64)>,
    blink: &mut std::time::Instant,
    clock: impl FnOnce() -> std::time::Instant,
) -> bool {
    let caret = e
        .doc()
        .picture
        .as_ref()
        .filter(|p| p.text.is_some() && e.focused && e.dialog.is_none() && e.menu.is_none())
        .map(|p| (e.doc().id, p.overlay));
    if caret.is_none() && typing.is_none() {
        return false;
    }
    let now = clock();
    if caret != *typing {
        *typing = caret;
        *blink = now;
        e.caret_visible = e.focused
    } else if typing.is_some()
        && now.duration_since(*blink) >= std::time::Duration::from_millis(520)
    {
        e.caret_visible = !e.caret_visible;
        *blink = now;
        return true;
    }
    false
}
