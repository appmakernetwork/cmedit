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
    #[cfg(test)]
    if let Some(p) = original_session::state("config") {
        return Some(p);
    }
    super::config_path()?.parent().map(Path::to_path_buf)
}
pub fn cache_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(p) = original_session::state("cache") {
        return Some(p);
    }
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
    fs::rename(&tmp.0, path)?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        fs::File::open(parent)?.sync_all()?
    }
    Ok(())
}

pub fn read_limited(path: &Path, max: u64) -> io::Result<String> {
    String::from_utf8(read_bytes(path, max)?)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}
pub(super) fn read_bytes(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let m = path.symlink_metadata()?;
    if !m.is_file() || m.len() > max {
        return Err(io::Error::other("Oversized or non-regular state file"));
    }
    let mut text = Vec::new();
    fs::File::open(path)?.take(max + 1).read_to_end(&mut text)?;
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

pub(super) fn read_session(p: &Path) -> Option<Session> {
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

fn session_label(folder: Option<&Path>, count: usize) -> String {
    let name = folder.map_or_else(
        || "(no folder)".to_owned(),
        |dir| {
            let clean = |s: &std::ffi::OsStr| s.to_string_lossy().replace('&', "");
            dir.file_name()
                .map(clean)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean(dir.as_os_str()))
        },
    );
    let label = format!("{name} ({count} file{})", if count == 1 { "" } else { "s" });
    if crate::width::cells(&label) <= 44 {
        label
    } else {
        format!("…{}", crate::width::suffix(&label, 43))
    }
}

#[derive(Default)]
pub struct Store {
    last: Option<Session>,
    active_id: Option<u64>,
}

// The original format uses Read Int and one-based positions. Split
// only the two leading fields; spaces, colons and tabs can be path data.
fn recent_line(raw: &str) -> Option<(&str, crate::buffer::Pos)> {
    fn index(s: &str) -> Option<usize> {
        let mut s = s.trim();
        while let Some(inner) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            s = inner.trim();
        }
        let negative = s.starts_with('-');
        let s = s.strip_prefix('-').unwrap_or(s).trim_start();
        let (digits, radix) =
            if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                (hex, 16)
            } else if let Some(oct) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
                (oct, 8)
            } else {
                (s, 10)
            };
        if digits.starts_with('+') {
            return None;
        }
        let n = u64::from_str_radix(digits, radix).ok()?;
        Some(if negative {
            0
        } else {
            n.saturating_sub(1).min(isize::MAX as u64) as usize
        })
    }
    let (line, tail) = raw.trim_start().trim_end_matches('\r').split_once(':')?;
    let (col, path) = tail.split_once(':')?;
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    Some((path, crate::buffer::Pos::new(index(line)?, index(col)?)))
}
fn load_recent(e: &mut Editor, recent: &str) {
    for (name, pos) in recent.lines().filter_map(recent_line) {
        if e.recents.len() >= 50 {
            break;
        }
        let path = PathBuf::from(name);
        if !e.recents.contains(&path) {
            e.recent_positions.insert(path.clone(), pos);
            e.recents.push_back(path);
        }
    }
}

fn read_recent(e: &mut Editor, recent: &str) {
    load_recent(e, recent);
    // Early Rust versions stored one absolute path per line. Import
    // these only for a paths-only file, never as malformed positions.
    if e.recents.is_empty() {
        for path in recent
            .lines()
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .take(50)
        {
            if !e.recents.contains(&path) {
                e.recents.push_back(path);
            }
        }
    }
}

fn render_recent(e: &Editor) -> String {
    use std::fmt::Write;
    let mut text = String::new();
    for path in e.recents.iter().take(50) {
        let Some(name) = path.to_str().filter(|s| !s.contains(['\n', '\r', '\0'])) else {
            continue;
        };
        let pos = e
            .docs
            .iter()
            .find(|d| d.path.as_ref() == Some(path))
            .map(|d| d.source_document().cursor)
            .or_else(|| e.recent_positions.get(path).copied())
            .unwrap_or_default();
        let _ = writeln!(
            text,
            "{}:{}:{name}",
            pos.line.saturating_add(1),
            pos.col.saturating_add(1)
        );
    }
    text
}

impl Store {
    pub fn start(&mut self, e: &mut Editor, restore: bool) {
        let Some(config) = config_dir() else { return };
        if let Ok(recent) = read_limited(&config.join("recent"), 1024 * 1024) {
            read_recent(e, &recent);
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
        e.session_choices.clear();
        for (file, session) in sessions(&config) {
            let Some(folder) = session.folder else {
                continue;
            };
            if e.session_choices.iter().any(|(path, _, _)| *path == folder) {
                continue;
            }
            let label = session_label(Some(&folder), session.files.len());
            e.session_choices.push((folder, file, label));
            if e.session_choices.len() == 5 {
                break;
            }
        }
        e.update_session_menu();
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
                d.goto_text(f.cursor);
                d.update_desired(v);
                d.ensure_visible(v);
            }
            if i == session.active.min(session.files.len().saturating_sub(1)) {
                active = Some(e.active)
            }
        }
        if let Some(i) = active {
            e.switch(i)
        }
        changed_files(e, &session);
        e.status = if opened == session.files.len() {
            format!("Session restored{origin}")
        } else {
            format!("Restored {opened} of {} files{origin}", session.files.len())
        };
    }

    // The frequent shape check must not consult any cursor. Only
    // materialize a session on a shape change or an explicit flush.
    fn capture(
        &self,
        e: &Editor,
        exit: bool,
        cursor: impl Fn(&crate::document::Document) -> crate::buffer::Pos,
    ) -> Option<Session> {
        let folder = e.explorer.panel.as_ref().map(|p| &p.root);
        if !exit
            && let Some(last) = &self.last
            && last.folder.as_ref() == folder
            && last.files.iter().map(|f| &f.path).eq(e
                .docs
                .iter()
                .filter_map(|d| d.path.as_ref())
                .take(50))
            && self.active_id == Some(e.doc().id)
        {
            return None;
        }
        let mut session = Session {
            folder: folder.cloned(),
            ..Session::default()
        };
        for (i, d) in e.docs.iter().enumerate() {
            if let Some(path) = &d.path {
                // An untitled active tab has no entry. Keep the nearest
                // preceding named tab, or the first entry if none precedes it.
                if i <= e.active {
                    session.active = session.files.len()
                }
                session.files.push(SessionFile {
                    path: path.clone(),
                    cursor: cursor(d),
                    mtime: d.stamp.map(|s| picos(s.modified)),
                });
                if session.files.len() >= 50 {
                    break;
                }
            }
        }
        Some(session)
    }

    pub fn persist(&mut self, e: &Editor, exit: bool) -> io::Result<()> {
        let Some(config) = config_dir() else {
            return Ok(());
        };
        let Some(mut session) = self.capture(e, exit, |d| d.cursor) else {
            return Ok(());
        };
        session.closed = picos(SystemTime::now());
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
        if exit {
            save_positions(e, &config)?;
            write_snapshots(e, &session)?
        }
        self.active_id = Some(e.doc().id);
        self.last = Some(session);
        if exit {
            let recent = render_recent(e);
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

const SNAPSHOT_LIMIT: usize = 4 * 1024 * 1024;

fn snapshot_dir(session: &Session) -> Option<PathBuf> {
    let key = session
        .folder
        .as_deref()
        .map_or_else(|| "no-folder".into(), path_key);
    Some(cache_dir()?.join("snapshots").join(key))
}

fn write_snapshots(e: &Editor, session: &Session) -> io::Result<()> {
    let Some(dir) = snapshot_dir(session) else {
        return Ok(());
    };
    if !e.config.journal || session.files.is_empty() {
        return Ok(());
    }
    if dir.is_symlink() || dir.parent().is_some_and(Path::is_symlink) {
        return Err(io::Error::other("Snapshot directory is a symlink"));
    }
    private_dir(&dir)?;
    let stamp = dir.join("stamp");
    // A stamp is a commit marker, written only once every copy is ready.
    // A crash anywhere in this operation cannot make old bytes look current.
    if stamp.try_exists()? {
        fs::remove_file(&stamp)?
    }
    for entry in dir.read_dir()?.flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|s| s == "cmj") && entry.file_type()?.is_file() {
            fs::remove_file(p)?
        }
    }
    for d in e.docs.iter().filter(|d| d.path.is_some()).take(50) {
        if d.modified()
            || d.source_document().readonly
            || d.source_document().buffer.bytes() > SNAPSHOT_LIMIT
            || d.stamp.is_none()
        {
            continue;
        }
        let data = crate::persistence::Journal::capture(d);
        let path = dir.join(persistence::journal_name(d.path.as_deref(), d.id));
        let mut bytes = data.header().into_bytes();
        for part in data.buffer.chunks() {
            bytes.extend_from_slice(part.as_bytes());
        }
        atomic(&path, &bytes)?;
    }
    atomic(&stamp, session.closed.to_string().as_bytes())
}

fn changed_files(e: &mut Editor, session: &Session) {
    use crate::{
        dialog::{Dialog, Kind},
        persistence::Journal,
    };
    e.snapshots.clear();
    let dir = snapshot_dir(session).filter(|dir| {
        e.config.journal
            && session.closed > 0
            && read_limited(&dir.join("stamp"), 128)
                .ok()
                .and_then(|s| s.trim().parse().ok())
                == Some(session.closed)
    });
    let mut names = Vec::new();
    let mut budget = 64 * 1024 * 1024;
    for f in &session.files {
        let Some(d) = e.docs.iter().find(|d| d.path.as_ref() == Some(&f.path)) else {
            continue;
        };
        if f.mtime.is_none() || d.stamp.map(|s| picos(s.modified)) == f.mtime || d.modified() {
            continue;
        }
        let name = f.path.file_name().unwrap_or_default().to_string_lossy();
        let copy = dir.as_ref().and_then(|root| {
            if d.source_document().readonly {
                return None;
            }
            let path = root.join(persistence::journal_name(Some(&f.path), 0));
            let s = read_limited(&path, ((SNAPSHOT_LIMIT + 65536) as u64).min(budget)).ok()?;
            budget -= s.len() as u64;
            let journal = Journal::parse(&s)?;
            (journal.path.as_ref() == Some(&f.path) && journal.mtime == f.mtime).then_some(journal)
        });
        if let Some(copy) = copy {
            e.snapshots.push(copy);
            names.push(format!("◆ {name}"))
        } else {
            names.push(format!("◆ {name} — no saved copy from that session"))
        }
    }
    if !names.is_empty() {
        let buttons: &[&str] = if e.snapshots.is_empty() {
            &["OK"]
        } else {
            &["Latest on Disk", "As You Left Them"]
        };
        names.truncate(8);
        e.dialog = Some(Dialog::new(
            Kind::Changed,
            "Files Changed Since This Session",
            &names.join("\n"),
            buttons,
        ));
    }
}

// Reading history stores scalar coordinates and bookmarks only, never text.
// Position and bookmark limits are independent. A "-" position keeps
// bookmarks for a file whose location has aged out of the recent list.
const POSITIONS: usize = 100;
const BOOKMARKS: usize = 256;
pub fn load_position(d: &mut crate::document::Document) {
    let Some(config) = config_dir() else { return };
    let Some(path) = &d.path else { return };
    let Ok(data) = read_limited(&config.join("reading"), 1024 * 1024) else {
        return;
    };
    let key = path_key(path);
    for line in data.lines().take(POSITIONS + BOOKMARKS) {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(key.as_str()) {
            continue;
        }
        let place = fields
            .next()
            .and_then(crate::document::Place::parse)
            .unwrap_or_default();
        d.set_place(place);
        d.bookmarks = fields
            .take(BOOKMARKS)
            .filter_map(crate::document::Place::parse)
            .collect();
        break;
    }
}

fn save_positions(e: &Editor, config: &Path) -> io::Result<()> {
    use crate::document::Place;
    use std::fmt::Write as _;
    let path = config.join("reading");
    let mut keys = std::collections::HashSet::new();
    let mut value = String::new();
    let (mut pos_left, mut marks_left) = (POSITIONS, BOOKMARKS);
    let mut record = |key: &str, pos: Option<Place>, marks: &mut dyn Iterator<Item = Place>| {
        if key.is_empty() || key.len() > 512 || keys.contains(key) {
            return;
        }
        // Keep the existing file format for the common case. A discarded
        // position never consumes a slot on the next read/write cycle.
        let pos = pos.filter(|_| pos_left != 0);
        let mut marks = marks.take(marks_left).peekable();
        if pos.is_none() && marks.peek().is_none() {
            return;
        }
        keys.insert(key.to_owned());
        value.push_str(key);
        if let Some(pos) = pos {
            pos_left -= 1;
            let _ = write!(value, " {pos}");
        } else {
            value.push_str(" -");
        }
        for mark in marks {
            marks_left -= 1;
            let _ = write!(value, " {mark}");
        }
        value.push('\n');
    };
    let open: std::collections::HashSet<_> = e
        .docs
        .iter()
        .filter(|d| d.pager.is_some() || d.reader.is_some() || d.image.is_some())
        .filter_map(|d| {
            let key = path_key(d.path.as_ref()?);
            record(
                &key,
                Some(d.reading_position()),
                &mut d.bookmarks.iter().copied(),
            );
            Some(key)
        })
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    if let Ok(old) = read_limited(&path, 1024 * 1024) {
        for line in old.lines().take(POSITIONS + BOOKMARKS) {
            let mut fields = line.split_whitespace();
            if let Some(key) = fields.next()
                && !open.contains(key)
            {
                let pos = fields.next().and_then(Place::parse);
                record(key, pos, &mut fields.filter_map(Place::parse));
            }
        }
    }
    atomic(&path, value.as_bytes())
}

#[cfg(test)]
#[path = "../../tests/original/session.rs"]
pub(crate) mod original_session;

#[cfg(test)]
mod recent_tests {
    use super::*;
    use crate::{buffer::Pos, config::Config};
    #[test]
    fn paths_only_history_upgrades_without_losing_filename_bytes() {
        let mut e = Editor::new(24, 80, Config::default());
        let path = std::env::current_dir().unwrap().join("old: notes ");
        read_recent(&mut e, &format!("{}\n", path.display()));
        assert_eq!(e.recents.front(), Some(&path));
        e.recent_positions.insert(path.clone(), Pos::new(2, 4));
        let text = render_recent(&e);
        let (name, pos) = recent_line(text.lines().next().unwrap()).unwrap();
        assert_eq!(Path::new(name), path);
        assert_eq!(pos, Pos::new(2, 4));
    }
    #[test]
    fn malformed_recent_lines_do_not_use_the_file_quota() {
        let mut e = Editor::new(24, 80, Config::default());
        read_recent(&mut e, &("junk\n".repeat(100) + "(2):0x10:/dir/a:b\t\n"));
        assert_eq!(e.recent_positions[Path::new("/dir/a:b\t")], Pos::new(1, 15));
    }
}
