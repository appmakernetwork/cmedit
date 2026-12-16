//! Shared details-list columns, sort semantics and constant-time status facts.
use super::{Entry, Folder, Kind, Order};
use crate::dialog::Rect;
pub(crate) fn ellipsize(s: &str, width: usize) -> String {
    use crate::width::take_cells;
    if width == 0 {
        return String::new();
    }
    if take_cells(s, width).len() == s.len() {
        return s.to_owned();
    }
    format!("{}…", take_cells(s, width - 1))
}
pub fn size(n: u64) -> String {
    let (shift, unit) = match n {
        0..1024 => return format!("{n} B"),
        1024..1_048_576 => (10, "KB"),
        1_048_576..1_073_741_824 => (20, "MB"),
        _ => (30, "GB"),
    };
    let v = (n as u128 * 10) >> shift;
    format!("{}.{} {unit}", v / 10, v % 10)
}
pub fn counts((dirs, files): (usize, usize)) -> String {
    format!(
        "{dirs} folder{}, {files} file{}",
        if dirs == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" }
    )
}
impl Entry {
    pub fn label(&self) -> &'static str {
        self.icon.label()
    }
    pub fn date(&self, today: Option<[i32; 5]>) -> String {
        let [y, m, d, h, n] = self.local;
        if y == 0 {
            return String::new();
        }
        if let Some(today) = today {
            if today[..3] == self.local[..3] {
                return format!("{h:02}:{n:02}");
            }
            return format!("{y:04}-{m:02}-{d:02}");
        }
        format!("{y:04}-{m:02}-{d:02} {h:02}:{n:02}")
    }
}
impl Order {
    pub fn next(self) -> Self {
        match self {
            Self::Name => Self::Date,
            Self::Date => Self::Size,
            Self::Size => Self::Type,
            Self::Type => Self::Name,
        }
    }
    pub fn descending(self, reverse: bool) -> bool {
        matches!(self, Self::Date | Self::Size) ^ reverse
    }
    pub fn description(self, reverse: bool) -> String {
        let (name, dir) = match self {
            Self::Name => ("name", ["A to Z", "Z to A"]),
            Self::Date => ("date modified", ["newest first", "oldest first"]),
            Self::Size => ("size", ["largest first", "smallest first"]),
            Self::Type => ("type", ["A to Z", "Z to A"]),
        };
        format!("Sorted by {name}, {}", dir[usize::from(reverse)])
    }
}
/// Each text rectangle includes one trailing padding cell. Leave
/// another cell between rectangles for the following header's click area.
fn column(x: usize, w: usize) -> Rect {
    Rect {
        x,
        y: 3,
        w: w + 1,
        h: 1,
    }
}

pub fn columns(x: usize, w: usize) -> Vec<(Order, Rect)> {
    if w < 6 {
        return Vec::new();
    }
    let mut room = w - 5;
    let mut cols = Vec::with_capacity(4);
    let extra = [(Order::Size, 9), (Order::Date, 10), (Order::Type, 17)];
    let mut count = 0;
    for (_, width) in extra {
        if room < 14 + width + 2 {
            break;
        }
        room -= width + 2;
        count += 1;
    }
    let mut left = x + 4;
    cols.push((Order::Name, column(left, room)));
    left += room + 2;
    for (order, width) in extra.into_iter().take(count) {
        cols.push((order, column(left, width)));
        left += width + 2;
    }
    cols
}

pub(crate) fn header_at(cols: &[(Order, Rect)], x: usize) -> Option<Order> {
    cols.iter()
        .find(|(_, r)| (r.x.saturating_sub(1)..r.x + r.w).contains(&x))
        .map(|(order, _)| *order)
}

/// Recursive hits have no stat data. Split the flexible space between
/// the basename and its relative parent before showing a Type column.
pub(crate) fn search_columns(x: usize, w: usize) -> (Vec<(Order, Rect)>, Option<Rect>) {
    if w < 6 {
        return (Vec::new(), None);
    }
    let mut room = w - 5;
    let kind = if room >= 24 + 19 {
        room -= 19;
        Some(column(x + w - 18, 17))
    } else {
        None
    };
    let name = if room >= 24 { room * 3 / 5 } else { room };
    let mut cols = vec![(Order::Name, column(x + 4, name))];
    if let Some(kind) = kind {
        cols.push((Order::Type, kind));
    }
    let folder = (name < room).then(|| column(x + 6 + name, room - name - 2));
    (cols, folder)
}

#[test]
fn header_targets_share_padding_and_do_not_overlap() {
    for width in 0..256 {
        let cols = columns(3, width);
        for (order, r) in &cols {
            assert_eq!(header_at(&cols, r.x - 1), Some(*order));
            assert_eq!(header_at(&cols, r.x + r.w - 1), Some(*order));
            assert!(r.x + r.w <= 3 + width);
        }
        let (cols, folder) = search_columns(3, width);
        let mut boxes = cols
            .into_iter()
            .map(|(_, r)| r)
            .chain(folder)
            .collect::<Vec<_>>();
        boxes.sort_by_key(|r| r.x);
        assert!(boxes.windows(2).all(|v| v[0].x + v[0].w < v[1].x));
        assert!(boxes.iter().all(|r| r.x + r.w <= 3 + width));
    }
}
impl Folder {
    pub fn clear_marks(&mut self) {
        self.marks.clear();
        self.mark_anchor = None;
        self.range_end = None;
        self.marked_bytes = 0;
        self.marked_dirs = 0;
    }
    pub fn mark_all(&mut self) {
        self.clear_marks();
        for i in 0..self.entries.len() {
            self.mark(i, true)
        }
        self.collapse_single();
    }
    pub(super) fn collapse_single(&mut self) {
        if self.marks.len() < 2 {
            if let Some(&i) = self.marks.first() {
                self.selected = i;
            }
            self.clear_marks();
        }
    }
    pub(super) fn mark(&mut self, i: usize, add: bool) {
        let Some(e) = self.entries.get(i).filter(|e| e.kind != Kind::Parent) else {
            return;
        };
        if add && self.marks.insert(i) {
            self.marked_bytes += e.bytes as u128;
            self.marked_dirs += usize::from(e.dir());
        } else if !add && self.marks.remove(&i) {
            self.marked_bytes = self.marked_bytes.saturating_sub(e.bytes as u128);
            self.marked_dirs = self.marked_dirs.saturating_sub(usize::from(e.dir()));
        }
    }
    pub(crate) fn sort_message(&self) -> String {
        let mut msg = self.order.description(self.reverse);
        if self.dirs_first {
            msg.push_str(" (folders first)");
        }
        msg
    }
    pub fn facts(&self, show_date: bool) -> String {
        let n = self.marks.len();
        if self.searching() {
            if n > 1 {
                return format!("{n} selected · relevance");
            }
            return self.active().map_or_else(
                || "No results".into(),
                |e| format!("{} · relevance", e.label()),
            );
        }
        let d = self.marked_dirs;
        if n > 1 {
            if d == n {
                return format!("{n} folders selected");
            }
            let mut text = format!(
                "{n} selected · {}",
                size(self.marked_bytes.min(u64::MAX as u128) as u64)
            );
            if d > 0 {
                text.push_str(&format!(" + {d} folder{}", if d == 1 { "" } else { "s" }));
            }
            return text;
        }
        let Some(entry) = self.active().filter(|e| e.kind != Kind::Parent) else {
            return format!("{} · {}", counts(self.counts), size(self.total));
        };
        let mut text = entry.label().to_string();
        if !entry.dir() {
            text.push_str(&format!(" · {}", size(entry.bytes)));
        }
        if show_date && entry.local[0] != 0 {
            text.push_str(" · ");
            text.push_str(&entry.date(None));
        }
        text
    }
}
