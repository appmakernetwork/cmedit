//! IO shell. Interpret effects synchronously between keys, repaint once after
//! draining each available input batch, and restore the terminal on every exit.
use crate::{
    buffer::Pos,
    config::Config,
    editor::{Editor, Effect},
    file::{self, SaveError},
    input::{Decoder, Key},
    platform::{Input, Terminal},
    render::Renderer,
};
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
    if let Some(i) = e.docs.iter().position(|d| d.path.as_ref() == Some(&path)) {
        e.switch(i);
        return;
    }
    match file::open(&path, e.config.readonly) {
        Ok(d) => e.loaded(d),
        Err(err) => e.error(format!("{}: {err}", path.display())),
    }
}

pub fn apply(e: &mut Editor, effects: Vec<Effect>) -> bool {
    let mut pending = VecDeque::from(effects);
    while let Some(effect) = pending.pop_front() {
        match effect {
            Effect::Quit => return true,
            Effect::Open(path) => load(e, &path),
            Effect::Reload(path) => match file::open(&path, e.config.readonly) {
                Ok(d) if d.stamp.is_some() => {
                    e.doc_mut().reload(d);
                    e.ensure_visible();
                    e.status = "Reloaded from disk".into()
                }
                Ok(_) => e.error("File no longer exists".into()),
                Err(err) => e.error(format!("Reload failed: {err}")),
            },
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
                match file::save(e.doc(), &path, expected) {
                    Ok(stamp) => pending.extend(e.saved(path, stamp)),
                    Err(SaveError::Conflict(stamp)) => e.conflict(path, stamp),
                    Err(SaveError::Io(err)) => e.error(format!("Save failed: {err}")),
                }
            }
            Effect::Copy => {}
            Effect::Paste => {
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
    let mut e = Editor::new(24, 80, config);
    for (path, line) in paths {
        load(&mut e, path);
        if *line > 0 {
            e.doc_mut().move_to(Pos::start(line - 1), false)
        }
    }
    if paths.len() > 1 {
        e.switch(0)
    }
    let mut term = Terminal::enter()?;
    let (rows, cols) = term.size();
    e.resize(rows, cols);
    let mut decoder = Decoder::default();
    let mut renderer = Renderer::default();
    let mut data = [0u8; 32768];
    let mut repaint = true;
    let mut last_click: Option<(usize, usize, std::time::Instant, u8)> = None;
    let mut frames = 0u64;
    let mut bytes = 0u64;
    let mut output = io::stdout().lock();
    'driver: loop {
        if repaint {
            let frame = renderer.frame(&e).as_bytes();
            output.write_all(frame)?;
            output.flush()?;
            frames += 1;
            bytes += frame.len() as u64;
            repaint = false;
        }
        let mut timeout = if decoder.waiting() { 25 } else { 100 };
        // Keep batches finite even with a writer continuously feeding input.
        for _ in 0..16 {
            let events = match term.read(&mut data, timeout)? {
                Input::Eof => break 'driver,
                Input::Timeout if timeout > 0 && decoder.waiting() => decoder.feed(&[], true),
                Input::Timeout => break,
                Input::Bytes(n) => decoder.feed(&data[..n], false),
            };
            for mut key in events {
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
                }
                let effects = e.update(key);
                if apply(&mut e, effects) {
                    break 'driver;
                }
                repaint = true;
            }
            timeout = 0;
        }
        let (rows, cols) = term.size();
        if (rows, cols) != (e.rows, e.cols) {
            e.resize(rows, cols);
            repaint = true;
        }
    }
    drop(output);
    drop(term);
    if stats {
        eprintln!("CMeDit Rust: {frames} frames, {bytes} terminal bytes")
    }
    Ok(())
}
