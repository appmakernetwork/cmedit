//! Directory documents share one geometry for the renderer, pointer, icon
//! placements and keyboard paging. Navigation retains paths, never listings.
use crate::{dialog::Rect, editor::Layout, formats::image::Image, width};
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
    Search,
    Details,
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
            "png" | "bmp" | "jpeg" | "jpg" | "gif" | "pnm" | "ppm" | "pgm" | "pbm" | "svg"
            | "svgz" => Self::Image,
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
    pub thumb: Option<Arc<Image>>,
    pub attempted: bool,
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
            thumb: None,
            attempted: false,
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
    pub reverse: bool,
    pub selected: usize,
    pub top: usize,
    pub marks: BTreeSet<usize>,
    pub hidden: bool,
    pub zoom: usize,
    pub details: bool,
    pub typeahead: String,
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
            reverse: false,
            selected: 0,
            top: 0,
            marks: BTreeSet::new(),
            hidden: false,
            zoom: 1,
            details: false,
            typeahead: String::new(),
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
        self.selected = self
            .entries
            .iter()
            .position(|t| t.path == path)
            .unwrap_or_default()
    }
    pub fn install(&mut self, dir: PathBuf, mut entries: Vec<Entry>, visit: Visit) {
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
            Visit::Push | Visit::Select(_) => {
                let target = if let Visit::Select(p) = visit {
                    Some(p)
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
        if self.dir != dir {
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
        self.entries = entries;
        self.selected = 0;
        self.sort();
        self.selected = 0;
        if let Some(p) = selected {
            self.reveal(&p)
        }
        self.typeahead.clear();
        self.drag = None;
        self.revision += 1;
    }
    pub fn sort(&mut self) {
        let path = self.active_path();
        self.marks.clear();
        self.entries.sort_by(|a, b| {
            let group = |e: &Entry| match e.kind {
                Kind::Parent => 0,
                Kind::Directory => 1,
                _ => 2,
            };
            let order = match self.order {
                Order::Name => Ordering::Equal,
                Order::Date => b.mtime.cmp(&a.mtime),
                Order::Size => b.bytes.cmp(&a.bytes),
                Order::Type => a.path.extension().cmp(&b.path.extension()),
            }
            .then_with(|| natural(&a.name, &b.name));
            group(a)
                .cmp(&group(b))
                .then(if self.reverse { order.reverse() } else { order })
        });
        self.reveal(&path);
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
    pub fn select(&mut self, i: usize, shift: bool, ctrl: bool) {
        if i >= self.entries.len() {
            return;
        }
        if shift {
            self.marks.extend(
                (self.selected.min(i)..=self.selected.max(i))
                    .filter(|&j| self.entries[j].kind != Kind::Parent),
            )
        } else if ctrl {
            if self.marks.is_empty()
                && self.selected != i
                && self.active().is_some_and(|e| e.kind != Kind::Parent)
            {
                self.marks.insert(self.selected);
            }
            if self.entries[i].kind != Kind::Parent && !self.marks.remove(&i) {
                self.marks.insert(i);
            }
        } else {
            self.marks.clear()
        }
        self.selected = i
    }
    pub fn crumbs(&self, l: Layout) -> Vec<(usize, String, PathBuf)> {
        let mut n = l.view.width.saturating_sub(25);
        let mut items = vec![];
        for path in self.dir.ancestors() {
            let label = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let w = width::cells(&label) + 3;
            if w > n && !items.is_empty() {
                break;
            }
            n = n.saturating_sub(w);
            items.push((label, path.into()));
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
