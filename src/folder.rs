//! Directory documents share one geometry for the renderer, pointer, icon
//! placements and keyboard paging. Navigation retains paths, never listings.
pub mod details;
pub mod git;
mod label;
pub mod location;
pub mod naming;
pub mod preview;
pub mod search;
use crate::{
    dialog::Rect,
    editor::Layout,
    formats::image::{Image, Mode},
    width,
};
use std::{
    cmp::Ordering,
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Visit {
    Open,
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
    pub fn icon(self, r: Rect) -> Option<Rect> {
        if self.iw + 2 > r.w {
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
        let c = x.checked_sub(self.x)? / self.w;
        let r = y.checked_sub(self.y)? / self.h;
        let i = (r + top) * self.cols + c;
        (c < self.cols && r < self.rows && i < n).then_some(i)
    }
}
#[derive(Debug)]
pub struct Folder {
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
    followed: bool,
    pub drop_pending: bool,
    pub back: VecDeque<(PathBuf, PathBuf)>,
    pub forward: VecDeque<(PathBuf, PathBuf)>,
    pub empty_menu: bool,
    pub drag: Option<(usize, Option<usize>, bool)>,
    pub total: u64,
    pub counts: (usize, usize),
    pub revision: u64,
}
fn remember(h: &mut VecDeque<(PathBuf, PathBuf)>, item: (PathBuf, PathBuf)) {
    h.truncate(99);
    h.push_front(item)
}
impl Folder {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            entries: vec![],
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
            hidden: false,
            zoom: 1,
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
            self.marks
                .iter()
                .filter_map(|&i| self.entries.get(i))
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
                } else if self.dir.parent() == Some(&dir) {
                    Some(self.dir.clone())
                } else {
                    None
                };
                if self.dir != dir {
                    remember(&mut self.back, previous);
                    self.forward.clear()
                }
                target
            }
            Visit::Open => None,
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
        if !self.hidden {
            entries.retain(|e| !e.name.starts_with('.'))
        }
        let ndirs = entries.iter().filter(|e| e.dir()).count();
        self.counts = (ndirs, entries.len() - ndirs);
        self.total = entries.iter().map(|e| e.bytes).fold(0, u64::saturating_add);
        if let Some(parent) = self.dir.parent() {
            let mut entry = Entry::new(parent.into(), true, 0, 0);
            entry.kind = Kind::Parent;
            entry.name = "..".into();
            entries.push(entry)
        }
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
        self.restore_marks(&marks);
        self.selected = 0;
        if let Some(p) = selected {
            self.reveal(&p)
        }
        self.location = None;
        self.drop_pending = false;
        self.typeahead.clear();
        self.drag = None;
        self.revision += 1;
        if let Some((field, focus, restore)) = query {
            self.resume_search(field, focus, restore)
        }
    }
    fn marked_paths(&self) -> BTreeSet<PathBuf> {
        self.marks
            .iter()
            .filter_map(|&i| self.entries.get(i).map(|e| e.path.clone()))
            .collect()
    }
    fn restore_marks(&mut self, marks: &BTreeSet<PathBuf>) {
        if !marks.is_empty() {
            for i in 0..self.entries.len() {
                if marks.contains(&self.entries[i].path) {
                    self.mark(i, true);
                }
            }
        }
    }
    pub fn sort(&mut self) {
        if self.searching() {
            return;
        }
        self.look = None;
        let path = self.active_path();
        let marks = self.marked_paths();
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
                        e.path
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
        self.reveal(&path);
        self.restore_marks(&marks);
        self.revision += 1;
    }
    pub fn ensure(&mut self, g: Grid) {
        let row = self.selected / g.cols;
        self.top = self
            .top
            .min(row)
            .max((row + 1).saturating_sub(g.rows))
            .min(self.entries.len().div_ceil(g.cols).saturating_sub(g.rows));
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
            for j in self.selected.min(i)..=self.selected.max(i) {
                self.mark(j, true);
            }
        } else if ctrl {
            if self.marks.is_empty() && self.selected != i {
                self.mark(self.selected, true);
            }
            self.mark(i, !self.marks.contains(&i));
        } else {
            self.clear_marks();
        }
        self.selected = i
    }
    pub fn crumbs(&self, l: Layout) -> Vec<(usize, String, PathBuf)> {
        let mut n = l
            .view
            .width
            .saturating_sub(14 + self.search_field(l).map_or(11, |r| r.w));
        let mut items = vec![];
        for path in self.dir.ancestors() {
            let home = self.home.as_deref() == Some(path);
            let label = if home {
                "~".to_owned()
            } else {
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            };
            let w = width::cells(&label) + 3;
            if w > n && !items.is_empty() {
                break;
            }
            n = n.saturating_sub(w);
            items.push((label, path.into()));
            if home {
                break;
            }
        }
        let mut x = l.left + 10;
        items
            .into_iter()
            .rev()
            .map(|(label, path)| {
                let start = x;
                x += width::cells(&label) + 3;
                (start, label, path)
            })
            .collect()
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

// Draw small original pictograms at a fixed device size, independent of
// the physical pixel grid and its aspect ratio.
pub(crate) fn icon(kind: Kind) -> Image {
    let mut img = Image {
        pixels: vec![[0; 4]; 4096],
        width: 64,
        height: 64,
        kind: "Icon",
        mode: Mode::Auto,
        x: 0,
        y: 0,
        zoom: 0,
    };
    let accent = match kind {
        Kind::Pdf => [213, 67, 79, 255],
        Kind::Image => [28, 155, 108, 255],
        Kind::Code => [111, 86, 217, 255],
        Kind::Audio | Kind::Video => [199, 85, 180, 255],
        Kind::Archive => [173, 103, 32, 255],
        _ => [53, 125, 213, 255],
    };
    for y in 0i32..64 {
        for x in 0i32..64 {
            let p = &mut img.pixels[(y * 64 + x) as usize];
            if kind == Kind::Directory || kind == Kind::Parent {
                if (5..59).contains(&x)
                    && ((17..52).contains(&y) || (10..17).contains(&y) && x < 17 + y)
                {
                    *p = [211, 141, 42, 255]
                }
                if (4..60).contains(&x) && (22..54).contains(&y) {
                    *p = if y < 26 {
                        [255, 224, 134, 255]
                    } else {
                        [255, 193, 75, 255]
                    }
                }
                if kind == Kind::Parent
                    && ((28..36).contains(&x) && (32..49).contains(&y)
                        || (26..40).contains(&y) && (32 - x).abs() <= y - 26)
                {
                    *p = [116, 70, 14, 255]
                }
            } else if (12..52).contains(&x) && (5..59).contains(&y) && x - y < 33 {
                *p = if x >= 38 && y < 19 {
                    [160, 184, 205, 255]
                } else {
                    [232, 240, 250, 255]
                };
                if (18..46).contains(&x)
                    && ((24..27).contains(&y)
                        || (31..34).contains(&y)
                        || (38..41).contains(&y) && x < 39)
                {
                    *p = accent
                }
                if (46..55).contains(&y) && (16..48).contains(&x) {
                    *p = accent
                }
            }
        }
    }
    img
}
