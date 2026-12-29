//! Directory documents share one geometry for the renderer, pointer, icon
//! placements and keyboard paging. Navigation retains paths, never listings.
pub mod details;
pub mod git;
pub(crate) mod header;
mod label;
pub mod location;
pub mod naming;
pub mod preview;
pub mod search;
use crate::{dialog::Rect, editor::Layout, formats::image::Image, icons::Icon};
use std::{
    cmp::Ordering,
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Visit {
    Open,
    Startup,
    Push,
    Follow,
    Back,
    Forward,
    Refresh,
    Select(PathBuf),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    View,
    Open,
    Parent,
    Back,
    Forward,
    Refresh,
    New(bool),
    Rename,
    Delete,
    Copy(bool),
    Paste,
    PasteInto,
    Duplicate,
    Path(bool),
    Terminal,
    Follow,
    Search,
    Details,
    Layout(bool),
    DirsFirst,
    Hidden,
    Sort(Order),
    Reverse,
    Zoom(i8),
    Location,
    Look,
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    #[default]
    Name,
    Size,
    Date,
    Type,
}
impl Order {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Date => "Date Modified",
            Self::Size => "Size",
            Self::Type => "Type",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Kind {
    Parent,
    Directory,
    Image,
    Text,
    Code,
    Pdf,
    Archive,
    Audio,
    Video,
    Other,
}
impl Kind {
    pub fn of(path: &Path, dir: bool) -> Self {
        if dir {
            return Self::Directory;
        }
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        match ext.as_str() {
            "png" | "bmp" | "jpeg" | "jpg" | "gif" | "pnm" | "ppm" | "pgm" | "pbm" | "webp"
            | "jxl" | "svg" | "svgz" => Self::Image,
            "pdf" => Self::Pdf,
            "txt" | "md" | "rst" | "csv" | "tsv" | "rtf" | "docx" | "odt" | "epub" => Self::Text,
            "rs" | "c" | "h" | "cpp" | "js" | "ts" | "json" | "py" | "hs" | "java" | "sh"
            | "html" | "css" | "toml" => Self::Code,
            "tar" | "gz" | "rar" | "zip" | "xz" | "7z" => Self::Archive,
            "opus" | "mp3" | "wav" | "flac" => Self::Audio,
            "mov" | "mp4" | "mkv" | "avi" => Self::Video,
            _ => Self::Other,
        }
    }
}
#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub icon: Icon,
    pub bytes: u64,
    pub mtime: u64,
    pub local: [i32; 5],
    pub thumb: Option<Arc<Image>>,
    pub attempted: bool,
    /// Recursive filename hits have no stat data or direct-child badge.
    pub search_hit: bool,
}
impl Entry {
    pub fn new(path: PathBuf, dir: bool, bytes: u64, mtime: u64) -> Self {
        Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            kind: Kind::of(&path, dir),
            icon: Icon::for_path(&path, dir),
            path,
            bytes,
            mtime,
            local: [0; 5],
            thumb: None,
            attempted: false,
            search_hit: false,
        }
    }
    pub fn dir(&self) -> bool {
        matches!(self.kind, Kind::Directory | Kind::Parent)
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub cols: usize,
    pub rows: usize,
    pub iw: usize,
    pub ih: usize,
    pub details: bool,
    bottom: usize,
}

/// The track is in terminal cells. The viewport and scroll offsets count
/// complete tile rows, including a partially filled final row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollBar {
    pub rect: Rect,
    pub start: usize,
    pub len: usize,
    pub total: usize,
    pub grid: Grid,
}

impl Grid {
    pub fn new(l: Layout, cell: (usize, usize), zoom: usize, details: bool) -> Self {
        let w = l.view.width;
        let (cw, ch) = cell;
        let px: usize = [48, 64, 96, 128, 192][zoom.min(4)];
        let iw = if details {
            2
        } else {
            px.div_ceil(cw.max(1)).max(2)
        };
        let ih = if details { 1 } else { px.div_ceil(ch.max(1)) };
        let cols = if details {
            1
        } else {
            (w / (iw + 2).max(12)).max(1)
        };
        let h = if details { 1 } else { ih + 3 };
        let header = 2 + usize::from(details);
        Self {
            x: l.left,
            y: l.top + header,
            w: (w / cols).max(1),
            h,
            cols,
            rows: (l.view.height.saturating_sub(header) / h).max(1),
            iw,
            ih,
            details,
            bottom: l.top + l.view.height,
        }
    }
    pub fn rect(self, top: usize, i: usize) -> Option<Rect> {
        let row = (i / self.cols).checked_sub(top)?;
        (row < self.rows).then_some(Rect {
            x: self.x + i % self.cols * self.w,
            y: self.y + row * self.h,
            w: self.w,
            h: self.h,
        })
    }
    pub(crate) fn label_y(self, tile: Rect) -> usize {
        (tile.y + tile.h.saturating_sub(2)).min(self.bottom.saturating_sub(1))
    }
    pub fn icon(self, r: Rect) -> Option<Rect> {
        if self.iw + usize::from(self.details) > r.w {
            return None;
        }
        // A one-row viewport can be shorter than the selected zoom.
        // Retain at least the name/rename row below a graphical icon.
        if !self.details && r.y + 1 + self.ih > self.label_y(r) {
            return None;
        }
        let x = r.x + if self.details { 1 } else { (r.w - self.iw) / 2 };
        Some(Rect {
            x,
            y: r.y + usize::from(!self.details),
            w: self.iw,
            h: self.ih,
        })
    }
    pub fn at(self, top: usize, n: usize, x: usize, y: usize) -> Option<usize> {
        if y >= self.bottom {
            return None;
        }
        let c = x.checked_sub(self.x)? / self.w;
        let r = y.checked_sub(self.y)? / self.h;
        let i = (r + top) * self.cols + c;
        (c < self.cols && r < self.rows && i < n).then_some(i)
    }
    pub(crate) fn max_top(self, count: usize) -> usize {
        count.div_ceil(self.cols).saturating_sub(self.rows)
    }
}
pub(crate) const MAX_ENTRIES: usize = 20_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    Tile(usize),
    Crumb(usize),
    Explorer(usize),
}
#[derive(Clone, Copy, Debug)]
pub struct FileDrag {
    pub pressed: usize,
    pub from: (usize, usize),
    pub at: Option<(usize, usize)>,
    pub copy: bool,
    pub collapse: bool,
    pub target: Option<DropTarget>,
}
#[derive(Debug)]
pub struct Folder {
    pub truncated: bool,
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    pub order: Order,
    pub home: Option<PathBuf>,
    pub dirs_first: bool,
    pub today: [i32; 5],
    marked_dirs: usize,
    marked_bytes: u128,
    pub reverse: bool,
    pub selected: usize,
    pub top: usize,
    pub marks: BTreeSet<usize>,
    mark_anchor: Option<usize>,
    /// The current contiguous selection, if any. After a reorder, marks
    /// still follow their paths but need no longer be contiguous.
    range_end: Option<usize>,
    pub hidden: bool,
    pub zoom: usize,
    pub details: bool,
    pub typeahead: String,
    pub typed_generation: u64,
    pub matched: bool,
    pub location: Option<location::Location>,
    pub search: Option<Box<search::Search>>,
    pub session: u64,
    pub look: Option<preview::Look>,
    pub naming: Option<naming::Naming>,
    pub git: git::Marks,
    pub pending_dir: Option<(u64, PathBuf)>,
    pub(crate) pending_select: Option<PathBuf>,
    followed: bool,
    pub drop_pending: bool,
    pub back: VecDeque<(PathBuf, PathBuf)>,
    pub forward: VecDeque<(PathBuf, PathBuf)>,
    pub empty_menu: bool,
    pub drag: Option<FileDrag>,
    pub total: u64,
    pub counts: (usize, usize),
    pub revision: u64,
}
fn child_toward(dir: &Path, target: &Path) -> Option<PathBuf> {
    let path = target.strip_prefix(dir).ok()?;
    Some(dir.join(path.iter().next()?))
}
fn remember(h: &mut VecDeque<(PathBuf, PathBuf)>, item: (PathBuf, PathBuf)) {
    if let Some(last) = h.front_mut()
        && last.0 == item.0
    {
        last.1 = item.1;
        return;
    }
    h.truncate(99);
    h.push_front(item)
}
impl Folder {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            entries: vec![],
            truncated: false,
            order: Order::Name,
            home: None,
            dirs_first: true,
            today: [0; 5],
            marked_dirs: 0,
            marked_bytes: 0,
            reverse: false,
            selected: 0,
            top: 0,
            marks: BTreeSet::new(),
            mark_anchor: None,
            range_end: None,
            hidden: false,
            zoom: 2,
            details: false,
            typeahead: String::new(),
            typed_generation: 0,
            matched: true,
            location: None,
            search: None,
            session: 0,
            look: None,
            naming: None,
            git: Default::default(),
            pending_dir: None,
            pending_select: None,
            followed: false,
            drop_pending: false,
            back: VecDeque::new(),
            forward: VecDeque::new(),
            empty_menu: false,
            drag: None,
            total: 0,
            counts: (0, 0),
            revision: 0,
        }
    }
    pub fn grid(&self, l: Layout, cell: Option<(usize, usize)>) -> Grid {
        Grid::new(l, cell.unwrap_or((8, 16)), self.zoom, self.details)
    }
    pub fn active(&self) -> Option<&Entry> {
        self.entries.get(self.selected)
    }
    pub fn active_path(&self) -> PathBuf {
        self.active()
            .map_or_else(|| self.dir.clone(), |t| t.path.clone())
    }
    pub fn drop_target(&self) -> Option<DropTarget> {
        self.drag?.target
    }
    pub(crate) fn accepts_drop(&self, path: &Path, copy: bool) -> bool {
        let mut can_move = false;
        for i in self
            .marks
            .iter()
            .copied()
            .chain(self.marks.is_empty().then_some(self.selected))
        {
            let Some(src) = self.entries.get(i) else {
                return false;
            };
            if path.starts_with(&src.path) {
                return false;
            }
            can_move |= src.path.parent() != Some(path);
        }
        copy || can_move
    }
    pub fn paths(&self) -> Vec<PathBuf> {
        if self.naming.as_ref().is_some_and(naming::Naming::creating) {
            return Vec::new();
        }
        if self.marks.is_empty() {
            self.active()
                .filter(|t| t.kind != Kind::Parent)
                .map(|t| vec![t.path.clone()])
                .unwrap_or_default()
        } else {
            let mut distinct = BTreeSet::new();
            self.marks
                .iter()
                .filter_map(|&i| self.entries.get(i))
                .filter(|t| distinct.insert(&t.path))
                .map(|t| t.path.clone())
                .collect()
        }
    }
    pub fn reveal(&mut self, path: &Path) {
        let index = self.entries.iter().position(|t| t.path == path);
        if let Some(s) = &mut self.search {
            // File operations can reveal their result before a restarted
            // recursive walk has reached its parent.
            s.restore =
                (index.is_none() && s.picker.walking && !s.picker.field.text.trim().is_empty())
                    .then(|| path.to_owned());
        }
        self.selected = index.unwrap_or_default()
    }
    pub fn install(&mut self, dir: PathBuf, mut entries: Vec<Entry>, visit: Visit) {
        let preview = self.dir == dir && visit == Visit::Refresh && self.look.is_some();
        let query = if self.dir == dir && visit == Visit::Refresh {
            self.search.as_ref().map(|s| {
                (
                    s.picker.field.clone(),
                    s.focused,
                    self.active()
                        .filter(|e| e.search_hit)
                        .map(|e| e.path.clone()),
                )
            })
        } else {
            None
        };
        // Keep the visible ranked hits and their path-anchored selection
        // until the new generation has results to replace them.
        let hits = if query.is_some() && self.searching() {
            Some((
                self.selected,
                self.top,
                self.marked_paths(),
                self.anchor_path(),
                std::mem::take(&mut self.entries),
            ))
        } else {
            None
        };
        self.close_search();
        if self.dir != dir || visit != Visit::Refresh {
            self.end_name();
        }
        let previous = (self.dir.clone(), self.active_path());
        let selected = match visit {
            Visit::Back => {
                remember(&mut self.forward, previous);
                self.back.pop_front().map(|r| r.1)
            }
            Visit::Forward => {
                remember(&mut self.back, previous);
                self.forward.pop_front().map(|r| r.1)
            }
            Visit::Refresh => Some(previous.1),
            Visit::Follow => {
                if self.dir != dir {
                    if !self.followed {
                        remember(&mut self.back, previous)
                    }
                    self.forward.clear();
                }
                None
            }
            Visit::Push | Visit::Select(_) => {
                let target = if let Visit::Select(ref p) = visit {
                    Some(p.clone())
                } else {
                    // A breadcrumb can skip several directory levels.
                    // Reveal the child on the old path in the new view.
                    child_toward(&dir, &self.dir)
                };
                if self.dir != dir {
                    remember(&mut self.back, previous);
                    self.forward.clear()
                }
                target
            }
            Visit::Open | Visit::Startup => None,
        };
        if visit != Visit::Refresh {
            self.followed = visit == Visit::Follow;
            self.pending_dir = None;
        }
        if self.dir != dir {
            self.git = Default::default();
            self.top = 0
        }
        self.dir = dir;
        self.truncated = entries.len() > MAX_ENTRIES;
        if self.truncated {
            entries.sort_unstable_by(|a, b| natural(&a.name, &b.name));
            entries.truncate(MAX_ENTRIES);
        }
        if !self.hidden {
            entries.retain(|e| !e.name.starts_with('.'))
        }
        let ndirs = entries.iter().filter(|e| e.dir()).count();
        self.counts = (ndirs, entries.len() - ndirs);
        self.total = entries.iter().map(|e| e.bytes).fold(0, u64::saturating_add);
        if let Some(parent) = self.dir.parent() {
            let mut entry = Entry::new(parent.into(), true, 0, 0);
            entry.kind = Kind::Parent;
            entry.icon = Icon::FolderUp;
            entry.name = "..".into();
            entries.push(entry)
        }
        let anchor = self.anchor_path();
        let marks = if visit == Visit::Refresh {
            self.marked_paths()
        } else {
            BTreeSet::new()
        };
        if let Some(field) = &self.naming {
            if field.creating() {
                entries.push(field.placeholder())
            } else if !entries.iter().any(|e| e.path == field.path) {
                self.naming = None
            }
        }
        self.clear_marks();
        self.entries = entries;
        self.selected = 0;
        self.sort();
        self.selected = 0;
        if let Some(p) = selected {
            self.reveal(&p)
        }
        self.restore_marks(&marks, anchor.as_deref());
        self.location = None;
        self.drop_pending = false;
        self.typeahead.clear();
        self.drag = None;
        self.revision += 1;
        if let Some((field, focus, restore)) = query {
            self.resume_search(field, focus, restore);
            if let Some((selected, top, marks, anchor, hits)) = hits {
                self.entries = hits;
                self.selected = selected;
                self.top = top;
                self.restore_marks(&marks, anchor.as_deref());
            }
        }
        self.look = (preview && self.active().is_some()).then(Default::default);
    }
    fn marked_paths(&self) -> BTreeSet<PathBuf> {
        self.marks
            .iter()
            .filter_map(|&i| self.entries.get(i).map(|e| e.path.clone()))
            .collect()
    }
    fn anchor_path(&self) -> Option<PathBuf> {
        self.mark_anchor
            .and_then(|i| self.entries.get(i))
            .map(|e| e.path.clone())
    }
    fn restore_marks(&mut self, marks: &BTreeSet<PathBuf>, anchor: Option<&Path>) {
        if !marks.is_empty() {
            for i in 0..self.entries.len() {
                if marks.contains(&self.entries[i].path) {
                    self.mark(i, true);
                }
                if Some(self.entries[i].path.as_path()) == anchor {
                    self.mark_anchor = Some(i);
                }
            }
            self.collapse_single();
        }
    }
    pub fn sort(&mut self) {
        if self.searching() {
            return;
        }
        let path = self.active_path();
        let marks = self.marked_paths();
        let anchor = self.anchor_path();
        self.clear_marks();
        self.entries.sort_by(|a, b| {
            let group = |e: &Entry| match e.kind {
                Kind::Parent => 0,
                Kind::Directory if self.dirs_first => 1,
                _ => 2,
            };
            let order = match self.order {
                Order::Name => Ordering::Equal,
                Order::Date => a.mtime.cmp(&b.mtime),
                Order::Size => a.bytes.cmp(&b.bytes),
                Order::Type => a.label().cmp(b.label()).then_with(|| {
                    let ext = |e: &Entry| {
                        // A new item's internal path ends in a NUL sentinel.
                        // Its displayed name has the extension it will keep.
                        Path::new(&e.name)
                            .extension()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_ascii_lowercase()
                    };
                    ext(a).cmp(&ext(b))
                }),
            }
            .then_with(|| natural(&a.name, &b.name));
            group(a)
                .cmp(&group(b))
                .then(if self.order.descending(self.reverse) {
                    order.reverse()
                } else {
                    order
                })
        });
        if let Some(field) = self.naming.as_mut().filter(|f| f.creating()) {
            field.index = self.entries.iter().position(|e| e.path == field.path);
        }
        self.reveal(&path);
        self.restore_marks(&marks, anchor.as_deref());
        self.revision += 1;
    }
    pub fn ensure(&mut self, g: Grid) {
        let row = self.selected / g.cols;
        self.top = self
            .top
            .min(row)
            .max((row + 1).saturating_sub(g.rows))
            .min(g.max_top(self.entries.len()));
    }
    pub(crate) fn scroll_by(&mut self, g: Grid, delta: isize) {
        self.scroll_to(g, self.top.saturating_add_signed(delta));
    }
    pub(crate) fn scroll_to(&mut self, g: Grid, top: usize) {
        self.top = top.min(g.max_top(self.entries.len()));
        // A rename and a file drag belong to their original entry. Ordinary
        // scrolling keeps the active entry in view, preserving its column
        // and the independent set of marked files.
        if self.naming.is_some() || self.drag.is_some() || self.entries.is_empty() {
            return;
        }
        let row = (self.selected / g.cols).clamp(self.top, self.top + g.rows - 1);
        let selected = (row * g.cols + self.selected % g.cols).min(self.entries.len() - 1);
        if self.selected != selected {
            self.cancel_reveal();
            self.selected = selected;
            if self.look.is_some() {
                self.open_look();
            }
        }
    }
    pub fn type_name(&mut self, ch: char, g: Grid) {
        self.cancel_reveal();
        if self.typeahead.chars().count() >= 64 {
            self.typeahead.remove(0);
        }
        self.typeahead.push(ch);
        self.typed_generation = self.typed_generation.wrapping_add(1);
        self.clear_marks();
        let term = self.typeahead.to_lowercase();
        let first = term.chars().next().unwrap();
        // Repeating a letter cycles the names that start with it.
        // Extending a prefix tests the current entry before moving on.
        let cycle = term.chars().all(|c| c == first);
        let prefix = if cycle {
            &term[..first.len_utf8()]
        } else {
            term.as_str()
        };
        let n = self.entries.len();
        let found = (0..n)
            .map(|j| (self.selected + j + usize::from(cycle)) % n)
            .find(|&i| {
                let entry = &self.entries[i];
                entry.kind != Kind::Parent && entry.name.to_lowercase().starts_with(prefix)
            });
        self.matched = found.is_some();
        if let Some(i) = found {
            if i != self.selected && self.look.is_some() {
                self.look = Some(Default::default());
            }
            self.selected = i;
            self.ensure(g);
        }
    }
    pub fn type_note(&self) -> String {
        format!(
            "Go to: {}{}",
            self.typeahead,
            if self.matched {
                ""
            } else {
                " (no name starts with that)"
            }
        )
    }
    pub fn select(&mut self, i: usize, shift: bool, ctrl: bool) {
        if i >= self.entries.len() {
            return;
        }
        self.cancel_reveal();
        if shift {
            let anchor = self
                .mark_anchor
                .unwrap_or(self.selected)
                .min(self.entries.len() - 1);
            let (lo, hi) = (anchor.min(i), anchor.max(i));
            if let Some(end) = self.range_end {
                // Moving one key in a large range updates just the edge.
                for j in end.min(i)..=end.max(i) {
                    self.mark(j, (lo..=hi).contains(&j));
                }
            } else {
                self.clear_marks();
                for j in lo..=hi {
                    self.mark(j, true);
                }
            }
            self.mark_anchor = Some(anchor);
            self.range_end = Some(i);
        } else if ctrl {
            if self.entries[i].kind == Kind::Parent && !self.marks.is_empty() {
                return;
            }
            if self.marks.is_empty() && self.selected != i {
                self.mark(self.selected, true);
            }
            self.mark(i, !self.marks.contains(&i));
            self.mark_anchor = Some(i);
            self.range_end = None;
        } else {
            self.clear_marks();
        }
        self.selected = i;
        self.collapse_single();
    }
}

pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    while !x.is_empty() && !y.is_empty() {
        let order = if x[0].is_ascii_digit() && y[0].is_ascii_digit() {
            let n = x.iter().take_while(|b| b.is_ascii_digit()).count();
            let m = y.iter().take_while(|b| b.is_ascii_digit()).count();
            let trim = |s: &[u8]| s.iter().take_while(|&&b| b == b'0').count();
            let (l, r) = (&x[trim(&x[..n])..n], &y[trim(&y[..m])..m]);
            x = &x[n..];
            y = &y[m..];
            l.len().cmp(&r.len()).then_with(|| l.cmp(r))
        } else {
            let ord = x[0].to_ascii_lowercase().cmp(&y[0].to_ascii_lowercase());
            x = &x[1..];
            y = &y[1..];
            ord
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
#[path = "../tests/original/dir_sort.rs"]
pub(crate) mod original_dir_sort;
