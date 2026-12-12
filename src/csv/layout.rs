use super::{Cell, Table};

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
        self.user_heights
            .get(&row)
            .copied()
            .unwrap_or(self.records[row].height.min(3))
            .max(1)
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
            out.push(Column {
                col,
                x,
                width: self.width(col).min(width - x),
            });
            x += self.width(col) + 1;
        }
        out
    }
    pub fn ensure_visible(&mut self, width: usize, height: usize, freeze: bool) {
        self.clamp();
        let Cell { row, col } = self.current;
        let frozen = freeze && height > 2 && self.rows() > 1;
        if row == 0 {
            self.top = 0
        } else {
            let min = usize::from(frozen);
            let reserved = if frozen {
                self.height(0).min(height - 2)
            } else {
                0
            };
            let room = height.saturating_sub(reserved + 1).max(1);
            self.top = self.top.clamp(min, row);
            let mut first = row;
            let mut h = self.height(first);
            while first > self.top && h + self.height(first - 1) <= room {
                first -= 1;
                h += self.height(first);
            }
            self.top = first;
        }
        let room = width.saturating_sub(self.gutter());
        self.left = self.left.min(col);
        let mut start = col;
        let mut w = self.width(start);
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
    }
}
impl Table {
    pub fn line_count(&self, row: usize) -> usize {
        self.records[row].height
    }
}
