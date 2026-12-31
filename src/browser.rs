//! Path-anchored tree shared by the modal file browser and the explorer.
//! Only expanded directories are loaded. Refresh replaces a single listing
//! and retains the cached children of surviving subdirectories.
use crate::dialog::Rect;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Explorer,
    Open,
    Folder,
}

/// Explorer tint follows the language of the file. This is separate
/// from the folder view's thumbnail and sort classifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Plain,
    Image,
    Code,
    Markup,
    Data,
    Binary,
}
pub(crate) fn file_kind(path: &Path) -> FileKind {
    use crate::syntax::Lang;
    if crate::folder::Kind::of(path, false) == crate::folder::Kind::Image {
        return FileKind::Image;
    }
    match Lang::path(Some(path)) {
        Lang::Markdown | Lang::Html => FileKind::Markup,
        Lang::Json | Lang::Yaml | Lang::Toml | Lang::Ini | Lang::Csv | Lang::Archive => {
            FileKind::Data
        }
        Lang::Plain if crate::workspace::binary_extension(path) => FileKind::Binary,
        Lang::Plain => FileKind::Plain,
        _ => FileKind::Code,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub dir: bool,
    /// Regular-file size from the directory listing. Zero if unavailable.
    pub bytes: u64,
}

/// Compact label for the right edge of an explorer row. The folder's
/// details view has room for full units and uses its own formatter.
pub fn short_size(bytes: u64) -> String {
    let (shift, suffix) = match bytes {
        0..1024 => return bytes.to_string(),
        1024..1_048_576 => return format!("{}K", bytes >> 10),
        1_048_576..1_073_741_824 => (20, 'M'),
        _ => (30, 'G'),
    };
    let whole = bytes >> shift;
    if whole < 10 {
        let tenth = ((bytes * 10) >> shift) % 10;
        format!("{whole}.{tenth}{suffix}")
    } else {
        format!("{whole}{suffix}")
    }
}

impl Entry {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub entry: Entry,
    pub depth: usize,
    pub expanded: bool,
    pub parent: bool,
}

#[derive(Debug)]
pub struct Tree {
    pub root: PathBuf,
    pub target: Target,
    pub rows: Vec<Node>,
    pub selected: usize,
    pub top: usize,
    pub hidden: bool,
    pub expanded: BTreeSet<PathBuf>,
    listings: BTreeMap<PathBuf, Vec<Entry>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Operation {
    New(PathBuf, bool),
    Rename(PathBuf, PathBuf),
    Delete(PathBuf),
    /// Only after confirming the prompt which explicitly names folder contents.
    DeleteTree(PathBuf),
    Duplicate(PathBuf),
    Copy(PathBuf, PathBuf),
    Move(PathBuf, PathBuf),
    Replace(PathBuf, PathBuf, crate::document::Stamp, bool),
    /// A replacement involving a folder must be explicitly authorised.
    ReplaceTree {
        source: PathBuf,
        dest: PathBuf,
        stamp: crate::document::Stamp,
        moving: bool,
        dest_dir: bool,
    },
}

/// Snapshot the entire set of conflicts before asking. A later arrival
/// must never be covered by an earlier "apply to all" answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub index: usize,
    pub folder: bool,
    pub source_folder: bool,
    pub stamp: Option<crate::document::Stamp>,
    pub contains_source: bool,
    pub unsaved: bool,
}
impl Operation {
    pub(crate) fn transfer(&self) -> Option<(&Path, &Path, bool)> {
        match self {
            Self::ReplaceTree {
                source,
                dest,
                moving,
                ..
            } => Some((source, dest, *moving)),
            Self::Copy(s, d) | Self::Move(s, d) | Self::Replace(s, d, ..) => Some((
                s,
                d,
                matches!(self, Self::Move(..) | Self::Replace(_, _, _, true)),
            )),
            _ => None,
        }
    }
}
impl Tree {
    pub fn new(root: PathBuf, target: Target, entries: Vec<Entry>) -> Self {
        let mut t = Self {
            root: root.clone(),
            target,
            rows: Vec::new(),
            selected: 0,
            top: 0,
            hidden: false,
            expanded: BTreeSet::new(),
            listings: BTreeMap::new(),
        };
        t.merge(root, entries);
        t
    }
    pub fn node(&self) -> Option<&Node> {
        self.rows.get(self.selected)
    }
    pub fn directory(&self) -> PathBuf {
        match self.node() {
            Some(row) if row.entry.dir && !row.parent => row.entry.path.clone(),
            Some(row) if !row.parent => row.entry.path.parent().unwrap_or(&self.root).to_path_buf(),
            _ => self.root.clone(),
        }
    }
    /// Expand the loaded part of a path and request the first missing
    /// directory. Each later listing can resume at the next ancestor.
    pub(crate) fn reveal_path(&mut self, path: &Path) -> Option<PathBuf> {
        let parent = path.parent()?;
        let relative = parent.strip_prefix(&self.root).ok()?;
        let mut current = self.root.clone();
        let mut changed = false;
        for part in relative.components().take(256) {
            current.push(part);
            if !self.expanded.contains(&current) {
                if !self.expand(current.clone()) {
                    return None;
                }
                changed = true;
            }
            if !self.listings.contains_key(&current) {
                return Some(current);
            }
        }
        if changed {
            self.rebuild(Some(path));
        } else {
            self.reveal(path);
        }
        None
    }
    pub fn reveal(&mut self, path: &Path) {
        if let Some(i) = self.rows.iter().position(|row| row.entry.path == path) {
            self.selected = i
        }
    }
    pub(crate) fn retarget(&mut self, update: impl Fn(&mut PathBuf)) {
        update(&mut self.root);
        for node in &mut self.rows {
            update(&mut node.entry.path)
        }
        self.expanded = std::mem::take(&mut self.expanded)
            .into_iter()
            .map(|mut p| {
                update(&mut p);
                p
            })
            .collect();
        self.listings = std::mem::take(&mut self.listings)
            .into_iter()
            .map(|(mut path, mut children)| {
                update(&mut path);
                for child in &mut children {
                    update(&mut child.path)
                }
                (path, children)
            })
            .collect();
    }
    pub fn merge(&mut self, path: PathBuf, mut entries: Vec<Entry>) {
        let old = self.node().map(|n| n.entry.path.clone());
        entries.sort_by_cached_key(|e| (!e.dir, e.name().to_lowercase()));
        let dirs: BTreeSet<_> = entries
            .iter()
            .filter(|e| e.dir)
            .map(|e| e.path.as_path())
            .collect();
        let survives = |p: &Path| {
            p.strip_prefix(&path)
                .ok()
                .and_then(|s| s.components().next())
                .is_none_or(|c| dirs.contains(path.join(c).as_path()))
        };
        self.listings.retain(|p, _| survives(p));
        self.expanded.retain(|p| survives(p));
        self.listings.insert(path, entries);
        self.rebuild(old.as_deref());
    }
    pub fn collapse(&mut self) {
        let Some(row) = self.node() else { return };
        let path = row.entry.path.clone();
        if row.expanded {
            self.expanded.retain(|p| !p.starts_with(&path));
            self.listings.retain(|p, _| !p.starts_with(&path));
            self.rebuild(Some(&path));
        } else if let Some(p) = path.parent() {
            self.reveal(p)
        }
    }
    pub fn expand(&mut self, path: PathBuf) -> bool {
        if self.expanded.len() >= 256
            || self.listings.values().map(Vec::len).sum::<usize>() >= 50_000
        {
            return false;
        }
        self.expanded.insert(path);
        true
    }
    pub fn toggle_hidden(&mut self) {
        let selected = self.node().map(|n| n.entry.path.clone());
        self.hidden = !self.hidden;
        self.rebuild(selected.as_deref());
    }
    fn rebuild(&mut self, selected: Option<&Path>) {
        self.rows.clear();
        if self.target != Target::Explorer
            && let Some(p) = self.root.parent()
        {
            self.rows.push(Node {
                entry: Entry {
                    bytes: 0,
                    path: p.into(),
                    dir: true,
                },
                depth: 0,
                expanded: false,
                parent: true,
            })
        }
        fn append(t: &Tree, rows: &mut Vec<Node>, dir: &Path, depth: usize) {
            let Some(items) = t.listings.get(dir) else {
                return;
            };
            if depth >= 64 {
                return;
            }
            for item in items {
                if rows.len() >= 50_000 {
                    break;
                }
                if !t.hidden
                    && item
                        .path
                        .file_name()
                        .is_some_and(|s| s.as_encoded_bytes().starts_with(b"."))
                {
                    continue;
                }
                let expanded = item.dir && t.expanded.contains(&item.path);
                rows.push(Node {
                    entry: item.clone(),
                    depth,
                    expanded,
                    parent: false,
                });
                if expanded {
                    append(t, rows, &item.path, depth + 1)
                }
            }
        }
        let mut rows = std::mem::take(&mut self.rows);
        append(self, &mut rows, &self.root, 0);
        // A collapsed directory can leave tens of thousands of vacant
        // rows in a sidebar that stays open for the whole session.
        if rows.capacity() > 8192.max(rows.len() * 2) {
            rows.shrink_to_fit();
        }
        self.rows = rows;
        if let Some(path) = selected {
            self.reveal(path)
        }
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.top = self.top.min(self.selected);
    }
    pub fn step(&mut self, delta: isize, h: usize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.rows.len().saturating_sub(1));
        self.scroll(h);
    }
    pub fn scroll(&mut self, h: usize) {
        self.top = self
            .top
            .clamp((self.selected + 1).saturating_sub(h.max(1)), self.selected)
            .min(self.rows.len().saturating_sub(h));
    }
    pub fn type_ahead(&mut self, c: char) {
        let n = self.rows.len();
        for offset in 1..=n {
            let i = (self.selected + offset) % n;
            if self.rows[i]
                .entry
                .name()
                .to_lowercase()
                .starts_with(&c.to_lowercase().to_string())
            {
                self.selected = i;
                break;
            }
        }
    }
    pub fn rect(rows: usize, cols: usize) -> Rect {
        Rect::centered(
            rows,
            cols,
            rows.saturating_sub(2).clamp(6, 32),
            cols.saturating_sub(4).clamp(12, 80),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(path: &str, dir: bool) -> Entry {
        Entry {
            bytes: 0,
            path: path.into(),
            dir,
        }
    }
    #[test]
    fn compact_sizes_truncate_without_overflow() {
        assert_eq!(short_size(1023), "1023");
        assert_eq!(short_size(1024), "1K");
        assert_eq!(short_size((1 << 20) - 1), "1023K");
        assert_eq!(short_size(1 << 20), "1.0M");
        assert_eq!(short_size((10 << 20) - 1), "9.9M");
        assert_eq!(short_size(10 << 20), "10M");
        assert_eq!(short_size(5 << 28), "1.2G");
        assert_eq!(short_size(u64::MAX), "17179869183G");
    }
    #[test]
    fn refresh_keeps_expansion_and_selection() {
        let mut t = Tree::new(
            "/w".into(),
            Target::Explorer,
            vec![entry("/w/file", false), entry("/w/sub", true)],
        );
        assert_eq!(t.node().unwrap().entry.name(), "sub");
        t.expand("/w/sub".into());
        t.merge("/w/sub".into(), vec![entry("/w/sub/x", false)]);
        t.step(1, 10);
        t.merge(
            "/w".into(),
            vec![entry("/w/a", true), entry("/w/sub", true)],
        );
        assert_eq!(t.selected, 2);
        assert_eq!(t.node().unwrap().entry.name(), "x");
        t.merge("/w".into(), vec![entry("/w/a", true)]);
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.listings.len(), 1);
    }

    #[test]
    fn collapsing_a_large_listing_releases_rows_and_keeps_the_parent_selected() {
        let mut t = Tree::new(
            "/w".into(),
            Target::Explorer,
            vec![entry("/w/sub", true), entry("/w/file", false)],
        );
        t.expand("/w/sub".into());
        let files = (0..10_000)
            .map(|i| entry(&format!("/w/sub/{i}"), false))
            .collect();
        t.merge("/w/sub".into(), files);
        assert_eq!(t.rows.len(), 10_002);
        t.collapse();
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.listings.len(), 1);
        assert!(t.rows.capacity() < 8192);
        assert_eq!(t.node().unwrap().entry.name(), "sub");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    Open,
    OpenFolder,
    CloseFolder,
    New,
    Rename,
    Delete,
    Duplicate,
    Copy,
    Cut,
    Paste,
    CopyPath,
    Relative,
    Reload,
}
