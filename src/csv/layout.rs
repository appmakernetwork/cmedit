use super::{Cell, Table};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Resize {
    Row(usize),
    Column(usize),
}
impl Resize {
    pub fn pointer(self) -> &'static str {
        match self {
            Self::Row(_) => "row-resize",
            Self::Column(_) => "col-resize",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VisibleRow {
    pub row: usize,
    pub y: usize,
    pub height: usize,
}
#[derive(Clone, Copy, Debug)]
pub struct Column {
    pub col: usize,
    pub x: usize,
    pub skip: usize,
    pub width: usize,
}

impl Table {
    pub fn gutter(&self) -> usize {
        self.rows().ilog10() as usize + 3
    }
    pub fn width(&self, col: usize) -> usize {
        self.user_widths
            .get(&col)
            .copied()
            .unwrap_or(self.widths[col])
    }
    pub fn height(&self, row: usize) -> usize {
        let lines = self.line_count(row).max(1);
        let auto = lines.min(3);
        self.user_heights
            .get(&row)
            .copied()
            .unwrap_or(auto)
            .clamp(auto, lines)
    }
    pub(crate) fn marker(&self, r: VisibleRow) -> Option<char> {
        let lines = self.line_count(r.row);
        (r.height >= 2 && lines > 3).then(|| {
            if self.height(r.row) < lines {
                '+'
            } else {
                '−'
            }
        })
    }
    pub(crate) fn resize_at(
        &self,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
        freeze: bool,
    ) -> Option<Resize> {
        if x >= width || y >= height {
            return None;
        }
        if y == 0 {
            return self
                .columns(width)
                .into_iter()
                .find(|c| c.x + c.width == x)
                .map(|c| Resize::Column(c.col));
        }
        if (self.gutter() - 2..self.gutter()).contains(&x) {
            return self
                .visible(height, freeze)
                .into_iter()
                .find(|r| r.y + r.height == y + 1 && self.marker(*r).is_some())
                .map(|r| Resize::Row(r.row));
        }
        None
    }
    pub fn visible(&self, height: usize, freeze: bool) -> Vec<VisibleRow> {
        let mut result = Vec::new();
        let mut y = 1;
        let frozen = usize::from(freeze && height > 2 && self.rows() > 1);
        for row in (0..frozen).chain(self.top.max(frozen)..self.rows()) {
            if y >= height {
                break;
            }
            let h = self
                .height(row)
                .min(height - y - usize::from(frozen == 1 && row == 0));
            result.push(VisibleRow { row, y, height: h });
            y += h;
        }
        result
    }
    pub fn columns(&self, width: usize) -> Vec<Column> {
        let mut x = self.gutter();
        let mut out = Vec::new();
        for col in self.left..self.cols() {
            if x >= width {
                break;
            }
            let full = self.width(col);
            let skip = if col == self.left {
                self.x_off.min(full)
            } else {
                0
            };
            out.push(Column {
                col,
                x,
                skip,
                width: (full - skip).min(width - x),
            });
            x += full - skip + 1;
        }
        out
    }

    /// Horizontal coordinates include the separator after each column.
    pub fn horizontal_extent(&self) -> (usize, usize) {
        let mut total = 0;
        let mut offset = 0;
        for col in 0..self.cols() {
            let w = self.width(col);
            if col == self.left {
                offset = total + self.x_off.min(w);
            }
            total += w + 1;
        }
        (total, offset)
    }

    pub fn pan_to(&mut self, mut offset: usize) {
        for col in 0..self.cols() {
            let width = self.width(col);
            if offset <= width {
                self.left = col;
                self.x_off = offset;
                return;
            }
            offset -= width + 1;
        }
        self.left = self.cols() - 1;
        self.x_off = 0;
    }

    /// First scrollable row and remaining height after the column labels
    /// and any frozen header. At least one data line stays reachable.
    fn body(&self, height: usize, freeze: bool) -> (usize, usize) {
        let frozen = freeze && height > 2 && self.rows() > 1;
        let reserved = if frozen {
            self.height(0).min(height - 2)
        } else {
            0
        };
        (
            usize::from(frozen),
            height.saturating_sub(reserved + 1).max(1),
        )
    }

    fn first_for(&self, row: usize, floor: usize, room: usize) -> usize {
        let mut first = row;
        let mut h = self.height(first);
        while first > floor && h + self.height(first - 1) <= room {
            first -= 1;
            h += self.height(first);
        }
        first
    }

    /// The final screenful determines the last legal top row, including
    /// partially visible tall records. Only inspect a screenful of rows.
    pub(crate) fn vertical_extent(&self, height: usize, freeze: bool) -> (usize, usize) {
        let (first, room) = self.body(height, freeze);
        (
            first,
            self.rows() - self.first_for(self.rows() - 1, first, room),
        )
    }
    pub fn ensure_visible(&mut self, width: usize, height: usize, freeze: bool) {
        self.clamp();
        let Cell { row, col } = self.current;
        let (min, height) = self.body(height, freeze);
        if row >= min {
            self.top = self.first_for(row, self.top.clamp(min, row), height);
        }
        let room = width.saturating_sub(self.gutter());
        // Retain a partial leading column while the active cell is fully
        // visible. Navigation back into a clipped cell snaps to its start.
        if self.x_off > 0 && col > self.left {
            let mut used = self.width(self.left) + 1 - self.x_off;
            for i in self.left + 1..=col {
                used += self.width(i) + 1;
                if used > room {
                    break;
                }
            }
            if used <= room {
                return;
            }
        }
        self.x_off = 0;
        self.left = self.left.min(col);
        let mut start = col;
        let mut w = self.width(start) + 1;
        while start > self.left && w + self.width(start - 1) < room {
            start -= 1;
            w += self.width(start) + 1;
        }
        self.left = start;
    }
    pub fn clamp(&mut self) {
        self.current.row = self.current.row.min(self.rows() - 1);
        self.current.col = self.current.col.min(self.cols() - 1);
        self.top = self.top.min(self.rows() - 1);
        self.left = self.left.min(self.cols() - 1);
        self.x_off = self.x_off.min(self.width(self.left));
    }
}
impl Table {
    pub fn line_count(&self, row: usize) -> usize {
        self.records[row].height()
    }
}
