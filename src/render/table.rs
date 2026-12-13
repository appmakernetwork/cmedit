use super::{Screen, Style};
use crate::{
    csv::{Cell, Table, column_name, unquote},
    editor::{Editor, Layout, thumb},
    width,
};

pub(super) fn draw(e: &Editor, l: Layout, s: &mut Screen, t: &Table) {
    let d = e.doc();
    let v = l.view;
    let cols = t.columns(v.width);
    let gutter = t.gutter();
    let header = l.top;
    s.fill(header, l.left, v.width, ' ', Style::Menu);
    for c in &cols {
        let x = l.left + c.x;
        let style = if c.col == t.current.col {
            Style::Focus
        } else {
            Style::Menu
        };
        let name = column_name(c.col);
        s.fill(header, x, c.width, ' ', style);
        s.clip(
            header,
            x + c.width.saturating_sub(name.len()) / 2,
            c.width,
            &name,
            style,
        );
        if c.x + c.width < v.width {
            s.put(header, x + c.width, '│', Style::Border)
        }
    }
    let find = e.dialog.as_ref().and_then(|d| d.live_find.as_ref());
    let (a, b) = t.rect();
    for r in t.visible(v.height, e.config.freeze) {
        let y = header + r.y;
        let num = if r.row == t.current.row {
            Style::ActiveNumber
        } else {
            Style::Gutter
        };
        let text = t.row_text(&d.buffer, r.row);
        s.clip(
            y,
            l.left,
            gutter,
            &format!("{:>w$}", r.row + 1, w = gutter - 1),
            num,
        );
        if let Some(marker) = t.marker(r)
            && gutter <= v.width
        {
            s.put(y + r.height - 1, l.left + gutter - 2, marker, Style::Key)
        }
        for c in &cols {
            let x = l.left + c.x;
            let cell = Cell::new(r.row, c.col);
            let current = cell == t.current;
            let selected = (a.row..=b.row).contains(&r.row) && (a.col..=b.col).contains(&c.col);
            let val = unquote(t.raw(&text, cell));
            let style = if current {
                Style::Focus
            } else if find.is_some_and(|p| p.indices(val.chars(), true).next().is_some()) {
                Style::Find
            } else if selected {
                Style::Selected
            } else if r.row == 0 && e.config.freeze {
                Style::Type
            } else {
                Style::Text
            };
            let edit = if current { t.edit.as_ref() } else { None };
            let (line, col) = edit.map_or((0, 0), |x| x.field.line_col());
            let first = (line + 1).saturating_sub(r.height);
            let mut lines = val.split('\n').skip(first);
            for k in 0..r.height {
                let row = y + k;
                let field = lines.next().unwrap_or("");
                s.fill(row, x, c.width, ' ', style);
                let mut pos = 0;
                if edit.is_some() && k + first == line {
                    let (off, cx) = width::input_window(field, col, c.width);
                    pos = crate::buffer::byte_at(field, off);
                    s.cursor = Some((row, x + cx));
                }
                s.clip(row, x, c.width, &field[pos..], style);
                if c.x + c.width < v.width {
                    s.put(row, x + c.width, '│', Style::Gutter)
                }
            }
        }
    }
    if l.vbar && t.rows() > v.height.saturating_sub(1) {
        let (pos, len) = thumb(v.height, t.rows() + 1, t.top);
        for j in 0..v.height {
            s.put(
                l.top + j,
                l.cols - 1,
                if (pos..pos + len).contains(&j) {
                    '█'
                } else {
                    '│'
                },
                Style::Scroll,
            )
        }
    }
    if l.hbar {
        let y = l.top + v.height;
        let x = l.left + gutter;
        s.fill(y, x, l.cols.saturating_sub(x), '─', Style::Scroll);
        let track = v.width.saturating_sub(gutter);
        let total = (0..t.cols()).map(|i| t.width(i) + 1).sum::<usize>();
        if total > track && track > 0 {
            let offset = (0..t.left).map(|i| t.width(i) + 1).sum::<usize>();
            let (pos, len) = thumb(track, total, offset);
            s.fill(y, x + pos, len, '█', Style::Scroll);
        }
    }
    s.fill(l.rows - 1, 0, l.cols, ' ', Style::Hint);
    let hints = if d.readonly {
        " ↑↓←→ Move  Tab Next  ^C Copy  ^F Find  ^⇧S Save As  A+T Text"
    } else {
        " Enter Edit  Tab Next  A+↑↓ Row  A+S+←→ Col  ^Del DelRow  A+Bksp DelCol  ^S Save  A+T Text"
    };
    s.string(l.rows - 1, 0, hints, Style::Key);
}
