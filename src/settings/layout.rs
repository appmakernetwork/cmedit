//! Settings scrolls over physical lines, but only choices and buttons take
//! focus. A linter's availability note stays with its row while scrolling.
use super::{ROWS, Settings};
use crate::{dialog::Rect, lint, width};
use std::sync::LazyLock;

#[derive(Clone, Copy)]
pub(crate) enum Line {
    Gap,
    Header(&'static str),
    Choice(usize),
    Note(usize, lint::Tool),
    Buttons,
}

struct Sheet {
    lines: Vec<Line>,
    positions: [usize; ROWS.len()],
    control_end: usize,
}

static SHEET: LazyLock<Sheet> = LazyLock::new(|| {
    let mut lines = vec![];
    let mut positions = [0; ROWS.len()];
    let (mut label, mut value) = (0, 0);
    for (i, row) in ROWS.iter().enumerate() {
        if let Some(section) = row.section() {
            if i > 0 {
                lines.push(Line::Gap);
            }
            lines.push(Line::Header(section));
        }
        positions[i] = lines.len();
        lines.push(Line::Choice(i));
        if let Some(tool) = lint::TOOLS.into_iter().find(|t| t.name() == row.label) {
            lines.push(Line::Note(i, tool));
        }
        label = label.max(width::cells(row.label));
        for j in 0..row.choices.len() {
            value = value.max(width::cells(row.display(j)));
        }
    }
    lines.extend([Line::Gap, Line::Buttons]);
    // Two-cell indent, a three-cell gap, and the four cells in ‹ ... ›.
    Sheet {
        lines,
        positions,
        control_end: 2 + label + 3 + value + 4,
    }
});

pub struct Geometry {
    pub area: Rect,
    pub(crate) visible: &'static [Line],
    pub(crate) above: bool,
    pub(crate) below: bool,
    pub(crate) help: Option<usize>,
    pub(crate) buttons: [Rect; 2],
    first: usize,
}

impl Settings {
    pub fn layout(&self, rows: usize, cols: usize) -> Geometry {
        let sheet = &*SHEET;
        let focus = if self.button.is_some() {
            sheet.lines.len() - 1
        } else {
            sheet.positions[self.selected]
        };
        let end = focus + usize::from(matches!(sheet.lines.get(focus + 1), Some(Line::Note(..))));
        // Leave the host's menu and the modal shortcut bar visible. Keep a
        // little of the document on either side for live preview when possible.
        let area = Rect::centered(
            rows,
            cols,
            (sheet.lines.len() + 3).min(rows.saturating_sub(2)),
            cols.saturating_sub(20)
                .clamp(57, 85)
                .min(cols.saturating_sub(2)),
        );
        let help = (area.h >= 7).then(|| area.y + area.h - 2);
        let count = area.h.saturating_sub(2 + usize::from(help.is_some()));
        let first = (end + 1)
            .saturating_sub(count)
            .min(focus)
            .min(sheet.lines.len() - count);
        let visible = &sheet.lines[first..first + count];
        let width = area.w.saturating_sub(4).min(19);
        let left = area.x + (area.w - width) / 2;
        let save = width.saturating_sub(3) / 2;
        let y = area.y + sheet.lines.len() - first;
        let buttons = [
            Rect {
                x: left,
                y,
                w: save,
                h: 1,
            },
            Rect {
                x: left + save + 1,
                y,
                w: width.saturating_sub(save + 1),
                h: 1,
            },
        ];
        Geometry {
            area,
            visible,
            above: first > 0,
            below: first + count < sheet.lines.len(),
            help,
            buttons,
            first,
        }
    }
}

impl Geometry {
    pub(crate) fn usable(&self) -> bool {
        self.area.w >= 16 && !self.visible.is_empty()
    }
    pub(crate) fn hit(&self, x: usize, y: usize) -> Option<Line> {
        if !self.usable() || x <= self.area.x || x + 1 >= self.area.x + self.area.w {
            return None;
        }
        self.visible.get(y.checked_sub(self.area.y + 1)?).copied()
    }
    pub fn control(&self, st: &Settings, index: usize) -> Option<Rect> {
        let i = SHEET.positions[index].checked_sub(self.first)?;
        if !self.usable() || i >= self.visible.len() {
            return None;
        }
        let end = self.area.x + SHEET.control_end.min(self.area.w - 4) + 1;
        let w = (width::cells(ROWS[index].shown(&st.draft)) + 4).min(end - self.area.x - 6);
        Some(Rect {
            x: end + 1 - w,
            y: self.area.y + 1 + i,
            h: 1,
            w,
        })
    }
    pub fn dropdown(&self, st: &Settings, index: usize) -> Option<(Rect, usize)> {
        let r = &ROWS[st.selected];
        if st.button.is_some() || r.toggle() {
            return None;
        }
        let control = self.control(st, st.selected)?;
        let row = control.y - self.area.y - 1;
        let below = self.visible.len() - row - 1;
        let n = 8.min(r.choices.len()).min(row.max(below));
        if n == 0 {
            return None;
        }
        let y = if below >= n {
            control.y + 1
        } else {
            control.y - n
        };
        let first = index.saturating_sub(n / 2).min(r.choices.len() - n);
        Some((
            Rect {
                x: self.area.x + 1,
                y,
                w: self.area.w - 2,
                h: n,
            },
            first,
        ))
    }
    pub(crate) fn page(&self, selected: usize, down: bool) -> usize {
        let current = SHEET.positions[selected];
        let delta = self.visible.len().saturating_sub(1).max(1);
        if down {
            SHEET
                .positions
                .partition_point(|&y| y < current + delta)
                .min(ROWS.len() - 1)
        } else {
            SHEET
                .positions
                .partition_point(|&y| y <= current.saturating_sub(delta))
                .saturating_sub(1)
        }
    }
}
