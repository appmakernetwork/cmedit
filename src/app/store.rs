//! Per-workspace sessions and input history. All private state lives under
//! cmedit-rs so a development build cannot disturb the Haskell user's session.
use crate::{
    editor::Editor,
    file,
    persistence::{self, Session, SessionFile, path_key, picos},
};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub fn config_dir() -> Option<PathBuf> {
    super::config_path()?.parent().map(Path::to_path_buf)
}
pub fn cache_dir() -> Option<PathBuf> {
    env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .or_else(|| env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .map(|dir| dir.join("cmedit-rs"))
}

pub fn private_dir(path: &Path) -> io::Result<()> {
    let mut dir = fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(path)
}

pub fn atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    private_dir(
        path.parent()
            .ok_or_else(|| io::Error::other("Missing parent"))?,
    )?;
    let (tmp, mut file) = file::temporary(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp.0, path)
}

pub fn read_limited(path: &Path, max: u64) -> io::Result<String> {
    let m = path.symlink_metadata()?;
    if !m.is_file() || m.len() > max {
        return Err(io::Error::other("Oversized or non-regular state file"));
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(max + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > max {
        return Err(io::Error::other("State file grew"));
    }
    Ok(text)
}

fn session_path(config: &Path, workspace: Option<&Path>) -> PathBuf {
    match workspace {
        Some(p) => config
            .join("sessions")
            .join(format!("{}.session", path_key(p))),
        None => config.join("session"),
    }
}

fn read_session(p: &Path) -> Option<Session> {
    Session::parse(&read_limited(p, 1024 * 1024).ok()?)
}

pub fn sessions(config: &Path) -> Vec<(PathBuf, Session)> {
    let mut all = Vec::new();
    let path = config.join("session");
    if let Some(s) = read_session(&path) {
        all.push((path, s))
    }
    if let Ok(entries) = config.join("sessions").read_dir() {
        for entry in entries.take(256).flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|s| s == "session")
                && let Some(s) = read_session(&path)
            {
                all.push((path, s));
            }
        }
    }
    all.sort_by_key(|(_, s)| std::cmp::Reverse(s.closed));
    all
}

#[derive(Default)]
pub struct Store {
    last: Option<Session>,
}

impl Store {
    pub fn start(&mut self, e: &mut Editor, restore: bool) {
        let Some(config) = config_dir() else { return };
        if let Ok(recent) = read_limited(&config.join("recent"), 1024 * 1024) {
            for line in recent.lines().take(50) {
                let p = PathBuf::from(line);
                if p.is_absolute() && !e.recents.contains(&p) {
                    e.recents.push_back(p)
                }
            }
        }
        if let Ok(history) = read_limited(&config.join("history"), 1024 * 1024) {
            for line in history.lines().take(100) {
                if let Some((kind, quoted)) = line.split_once(' ')
                    && let Some(text) = persistence::unquote(quoted)
                {
                    match kind {
                        "f" => e.search.find_history.push_back(text),
                        "r" => e.search.replace_history.push_back(text),
                        _ => {}
                    }
                }
            }
        }
        if !restore {
            return;
        }
        let here = session_path(&config, Some(&e.root));
        let found =
            read_session(&here).or_else(|| sessions(&config).into_iter().next().map(|(_, s)| s));
        let Some(session) = found else {
            e.status = "No previous session to restore".into();
            return;
        };
        self.restore(e, session);
    }

    pub fn restore(&mut self, e: &mut Editor, session: Session) {
        let mut origin = String::new();
        if let Some(folder) = &session.folder
            && folder.is_dir()
        {
            if *folder != e.root {
                let path = env::var_os("HOME")
                    .and_then(|h| folder.strip_prefix(h).ok())
                    .map(|p| Path::new("~").join(p))
                    .unwrap_or_else(|| folder.clone());
                origin = format!(" from {}", path.display());
            }
            super::load(e, folder)
        }
        let mut active = None;
        let mut opened = 0;
        for (i, f) in session.files.iter().enumerate() {
            if !f.path.is_file() {
                continue;
            }
            let was_open = e.docs.iter().any(|d| d.path.as_ref() == Some(&f.path));
            super::load(e, &f.path);
            if e.doc().path.as_ref() != Some(&f.path) {
                continue;
            }
            opened += 1;
            if !was_open {
                let v = e.layout().view;
                let d = e.doc_mut();
                d.move_to(f.cursor, false);
                d.update_desired(v);
                d.ensure_visible(v);
            }
            if i == session.active {
                active = Some(e.active)
            }
        }
        if let Some(i) = active {
            e.switch(i)
        }
        e.status = if opened == session.files.len() {
            format!("Session restored{origin}")
        } else {
            format!("Restored {opened} of {} files{origin}", session.files.len())
        };
    }

    pub fn persist(&mut self, e: &Editor, exit: bool) -> io::Result<()> {
        let Some(config) = config_dir() else {
            return Ok(());
        };
        let folder = e.explorer.panel.as_ref().map(|p| &p.root);
        if !exit
            && let Some(last) = &self.last
            && last.folder.as_ref() == folder
            && last.files.iter().map(|f| &f.path).eq(e
                .docs
                .iter()
                .filter_map(|d| d.path.as_ref())
                .take(50))
            && e.doc().path.as_ref() == last.files.get(last.active).map(|f| &f.path)
        {
            return Ok(());
        }
        let mut session = Session {
            folder: folder.cloned(),
            closed: picos(SystemTime::now()),
            ..Session::default()
        };
        for (i, d) in e.docs.iter().enumerate() {
            if let Some(path) = &d.path {
                if i == e.active {
                    session.active = session.files.len()
                }
                session.files.push(SessionFile {
                    path: path.clone(),
                    cursor: d.cursor,
                    mtime: d.stamp.map(|s| picos(s.modified)),
                });
                if session.files.len() >= 50 {
                    break;
                }
            }
        }
        if !session.files.is_empty() || session.folder.is_some() {
            let path = session_path(&config, session.folder.as_deref());
            atomic(&path, session.encode().as_bytes())?;
            if session.folder.is_some()
                && self
                    .last
                    .as_ref()
                    .is_none_or(|s| s.folder != session.folder)
            {
                for (p, _) in sessions(&config)
                    .into_iter()
                    .filter(|(_, s)| s.folder.is_some())
                    .skip(50)
                {
                    let _ = fs::remove_file(p);
                }
            }
        }
        self.last = Some(session);
        if exit {
            let recent = e
                .recents
                .iter()
                .filter_map(|p| p.to_str())
                .filter(|s| !s.contains(['\n', '\r']))
                .take(50)
                .collect::<Vec<_>>()
                .join("\n");
            if !recent.is_empty() {
                atomic(&config.join("recent"), recent.as_bytes())?
            }
            let mut history = String::new();
            for (key, terms) in [
                ("f", &e.search.find_history),
                ("r", &e.search.replace_history),
            ] {
                for term in terms.iter().take(50) {
                    if history.len() + term.len() > 512 * 1024 {
                        break;
                    }
                    history.push_str(&format!("{key} {}\n", persistence::quote(term)));
                }
            }
            if !history.is_empty() {
                atomic(&config.join("history"), history.as_bytes())?
            }
        }
        Ok(())
    }
}
