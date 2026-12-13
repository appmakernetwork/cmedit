//! Shared details-list columns, sort semantics and constant-time status facts.
use super::{Entry, Folder, Kind, Order};
use crate::dialog::Rect;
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
        match self.kind {
            Kind::Parent => "Parent",
            Kind::Directory => "Folder",
            Kind::Image => "Image",
            Kind::Pdf => "PDF",
            Kind::Archive => "Archive",
            Kind::Code => "Source code",
            Kind::Audio => "Audio",
            Kind::Video => "Video",
            Kind::Text | Kind::Other => {
                let ext = self.path.extension().and_then(|p| p.to_str()).unwrap_or("");
                match ext.to_ascii_lowercase().as_str() {
                    "md" | "markdown" | "mdx" | "mdown" | "mkd" => "Markdown",
                    "docx" | "odt" | "rtf" => "Document",
                    "epub" => "E-book",
                    "csv" | "tsv" | "ods" | "xlsx" => "Spreadsheet",
                    "txt" | "log" | "rst" => "Text file",
                    _ => "File",
                }
            }
        }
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
/// Column coordinates are used by both drawing and mouse sorting.
pub fn columns(x: usize, w: usize) -> Vec<(Order, Rect)> {
    let mut extra = 0;
    let mut cols = vec![];
    for (order, width) in [(Order::Type, 16), (Order::Date, 16), (Order::Size, 12)] {
        let min_name = match order {
            Order::Type => 48,
            Order::Date => 29,
            _ => 12,
        };
        if w >= extra + width + min_name {
            extra += width;
            cols.push((
                order,
                Rect {
                    x: x + w - extra,
                    y: 3,
                    w: width,
                    h: 1,
                },
            ));
        }
    }
    cols.push((
        Order::Name,
        Rect {
            x: x + 4,
            y: 3,
            w: w.saturating_sub(extra + 4),
            h: 1,
        },
    ));
    cols.reverse();
    cols
}
impl Folder {
    pub fn clear_marks(&mut self) {
        self.marks.clear();
        self.marked_bytes = 0;
        self.marked_dirs = 0;
    }
    pub fn mark_all(&mut self) {
        self.clear_marks();
        for i in 0..self.entries.len() {
            self.mark(i, true)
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
