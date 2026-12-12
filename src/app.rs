//! IO shell. Interpret effects synchronously between keys, repaint once after
//! draining each available input batch, and restore the terminal on every exit.
mod control;
mod definitions;
mod filter;
mod journal;
mod lint;
mod poll;
mod problems;
mod search;
mod settings;
mod store;
mod terminal;
use crate::{
    buffer::Pos,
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
            e.error(format!("{}: {err}", path.display()));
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
        Err(err) => e.error(format!("{}: {err}", path.display())),
    }
}

fn list(e: &mut Editor, target: crate::browser::Target, path: PathBuf, reset: bool) {
    match crate::file_ops::listing(&path) {
        Ok(entries) => e.listed(target, path, entries, reset),
        Err(err) => e.error(format!("{}: {err}", path.display())),
    }
}

#[derive(Default)]
pub struct Jobs {
    journals: journal::Journals,
    shells: terminal::Shells,
    scans: problems::Scans,
    lint: lint::Lint,
    link: crate::jobs::Worker<Result<(), String>>,
    store: store::Store,
    file: crate::jobs::Worker<(crate::browser::Operation, io::Result<PathBuf>)>,
    walk: crate::jobs::Worker<Vec<PathBuf>>,
    definitions: crate::jobs::Worker<Vec<crate::picker::Entry>>,
    search: crate::jobs::Worker<search::Event>,
    filter: crate::jobs::Worker<(crate::editor::Filter, Result<String, String>)>,
    save: crate::jobs::Worker<crate::editor::SaveResults>,
}

pub fn apply(e: &mut Editor, effects: Vec<Effect>, jobs: &mut Jobs) -> bool {
    let mut pending = VecDeque::from(effects);
    while let Some(effect) = pending.pop_front() {
        match effect {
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
            Effect::Problem(path, pos) => problems::jump(e, path, pos),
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
            Effect::Jump(path, pos, len) => {
                load(e, &path);
                if e.doc().path.as_ref() == Some(&path) {
                    let d = e.doc_mut();
                    d.goto_text(pos);
                    if d.table.is_none() {
                        d.select(pos, Pos::new(pos.line, pos.col + len))
                    }
                    e.ensure_visible();
                }
            }
            Effect::Recover(i) => jobs.journals.resolve(e, i),
            Effect::Restore(path) => {
                if let Some(session) = store::read_session(&path) {
                    jobs.store.restore(e, session)
                } else {
                    e.error("Session is no longer available".into())
                }
            }
            Effect::Walk(root) => jobs
                .walk
                .start(move |stop, tx| crate::workspace::collect(root, stop, tx)),
            Effect::CancelWalk => {
                jobs.walk.cancel();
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
                e.root = env::current_dir().unwrap_or_else(|_| ".".into());
                e.ensure_visible()
            }
            Effect::FileOp(op) => {
                if jobs.file.running() {
                    e.status = "A file operation is already running".into();
                    continue;
                }
                e.status = "Working…".into();
                jobs.file.start(move |stop, tx| {
                    let result = crate::file_ops::perform(&op, &stop);
                    let _ = tx.send((op, result));
                });
            }
            Effect::Open(path) => load(e, &path),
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
                if e.doc().readonly && e.doc().path.as_ref() == Some(&path) {
                    e.error("Choose a different path for this read-only file".into());
                    continue;
                }
                if let Some(r) = &e.doc().reader {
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
                        jobs.lint.saved = Some(e.doc().id);
                        pending.extend(e.saved(path, stamp))
                    }
                    Err(SaveError::Conflict(stamp)) => e.conflict(path, stamp),
                    Err(SaveError::Io(err)) => e.error(format!("Save failed: {err}")),
                }
            }
            Effect::Copy => crate::platform::copy(&e.clipboard),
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

pub fn run(config: Config, paths: &[(PathBuf, usize)], stats: bool) -> io::Result<()> {
    let mut jobs = Jobs::default();
    let mut polling = poll::Poll::default();
    let restore = config.restore && paths.is_empty();
    let mut e = Editor::new(24, 80, config);
    e.root = env::current_dir()?;
    jobs.store.start(&mut e, restore);
    for (path, line) in paths {
        load(&mut e, path);
        if *line > 0 {
            e.doc_mut().goto_text(Pos::start(line - 1))
        }
    }
    if paths.len() > 1 {
        e.switch(0)
    }
    jobs.journals.scan(&mut e);
    let mut term = Terminal::enter()?;
    let _ = jobs.store.persist(&e, false);
    let mut clean = false;
    let (rows, cols) = term.size();
    e.resize(rows, cols);
    let mut decoder = Decoder::default();
    let mut renderer = Renderer::default();
    let mut data = [0u8; 32768];
    let mut repaint = true;
    let mut last_turn: Option<std::time::Instant> = None;
    let mut last_click: Option<(usize, usize, std::time::Instant, u8)> = None;
    let mut frames = 0u64;
    let mut bytes = 0u64;
    let mut output = io::stdout().lock();
    'driver: loop {
        if repaint {
            e.sync_issues();
            let height = e.layout().view.height;
            let doc = e.doc_mut();
            if let (Some(pg), Some(path)) = (&mut doc.pager, &doc.path)
                && !pg.contains(doc.top.line, height)
                && let Err(err) = pg.fill(path, doc.top.line, height)
            {
                e.error(format!("Page read failed: {err}"))
            }
            let frame = renderer.frame(&e).as_bytes();
            output.write_all(frame)?;
            output.flush()?;
            frames += 1;
            bytes += frame.len() as u64;
            repaint = false;
        }
        let mut timeout = if jobs.shells.pending() && e.saving.is_none() {
            1
        } else if decoder.waiting() {
            25
        } else if jobs.walk.running()
            || jobs.definitions.running()
            || jobs.file.running()
            || jobs.filter.running()
            || jobs.scans.running()
            || jobs.lint.running()
            || jobs.save.running()
            || jobs.search.running()
        {
            10
        } else {
            100
        };
        // Keep batches finite even with a writer continuously feeding input.
        for _ in 0..16 {
            let events = match crate::platform::pty::wait(
                &mut term,
                &mut data,
                timeout,
                jobs.shells.streams(),
            )? {
                Input::Child => break,
                Input::Eof => break 'driver,
                Input::Timeout if timeout > 0 && decoder.waiting() => decoder.feed(&[], true),
                Input::Timeout => break,
                Input::Bytes(n) => decoder.feed(&data[..n], false),
            };
            for mut key in events {
                if let Key::Mouse(m) = &key
                    && matches!(
                        m.button,
                        crate::input::Button::WheelUp | crate::input::Button::WheelDown
                    )
                    && e.doc().reader.as_ref().is_some_and(|r| r.thumbnail)
                {
                    if last_turn.is_some_and(|t| t.elapsed().as_millis() < 120) {
                        continue;
                    }
                    last_turn = Some(std::time::Instant::now());
                }
                if let Key::Mouse(m) = &mut key
                    && m.pressed
                    && !m.drag
                    && m.button == crate::input::Button::Left
                {
                    let now = std::time::Instant::now();
                    if let Some((x, y, then, n)) = last_click
                        && (x, y) == (m.x, m.y)
                        && now.duration_since(then).as_millis() <= 400
                    {
                        m.clicks = n % 3 + 1;
                    }
                    last_click = Some((m.x, m.y, now, m.clicks));
                }
                if key == Key::Focus(true) {
                    renderer.invalidate();
                    polling.focus();
                }
                let effects = e.update(key);
                if apply(&mut e, effects, &mut jobs) {
                    clean = true;
                    break 'driver;
                }
                repaint = true;
            }
            timeout = 0;
        }
        if repaint {
            let _ = jobs.store.persist(&e, false);
        }
        repaint |= jobs.shells.pump(&mut e);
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
                jobs.lint.saved = Some(e.doc().id)
            }
            let effects = e.batch_done(result);
            if apply(&mut e, effects, &mut jobs) {
                clean = true;
                break 'driver;
            }
            repaint = true;
        }
        if e.saving.is_none() {
            repaint |= polling.tick(&mut e);
        }
        if let Some((op, result)) = jobs.file.receive() {
            match result {
                Ok(path) => {
                    let effects = e.file_op_done(op, path.clone());
                    apply(&mut e, effects, &mut jobs);
                    if let Some(t) = &mut e.explorer.panel {
                        t.reveal(&path);
                    }
                }
                Err(err) => e.error(format!("File operation failed: {err}")),
            }
            repaint = true
        }
        if jobs.definitions.running() {
            for _ in 0..8 {
                let Some(entries) = jobs.definitions.receive() else {
                    break;
                };
                if let Some(p) = e.picker.as_mut() {
                    p.add_definitions(entries);
                    repaint = true;
                }
            }
            if !jobs.definitions.running()
                && let Some(p) = e.picker.as_mut()
                && p.definition.is_some()
            {
                p.walking = false;
                repaint = true
            }
        }
        if jobs.walk.running() {
            for _ in 0..8 {
                let Some(paths) = jobs.walk.receive() else {
                    break;
                };
                if let Some(p) = e.picker.as_mut() {
                    p.add_files(paths);
                    repaint = true;
                }
            }
            if !jobs.walk.running()
                && let Some(p) = e.picker.as_mut()
            {
                p.walking = false;
                repaint = true;
            }
        }
        repaint |= jobs.lint.tick(&mut e);
        let (rows, cols) = term.size();
        if (rows, cols) != (e.rows, e.cols) {
            e.resize(rows, cols);
            repaint = true;
        }
    }
    drop(jobs.shells);
    jobs.journals.finish(&e, clean);
    let _ = jobs.store.persist(&e, true);
    let _ = output.write_all(renderer.teardown().as_bytes());
    drop(output);
    drop(term);
    if stats {
        eprintln!("CMeDit Rust: {frames} frames, {bytes} terminal bytes")
    }
    Ok(())
}
