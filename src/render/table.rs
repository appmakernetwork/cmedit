use super::{Screen, Style};
use crate::{
    csv::{Cell, Table, column_name},
    editor::{Editor, Layout, scroll::Axis},
    width,
};

// Skip whole glyphs at a panned left edge. If the edge bisects a
// double-width glyph, leave its other half blank. Combining marks stay
// attached to their original head, even when that head is off screen.
fn skip_cells(text: &str, skip: usize) -> (usize, &str) {
    if skip == 0 {
        return (0, text);
    }
    let mut pos = 0;
    for (i, c) in text.char_indices() {
        let n = width::ui_width(pos, c);
        if pos >= skip && n != 0 {
            return (pos - skip, &text[i..]);
        }
        pos += n;
    }
    (0, "")
}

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
        let pad = t.width(c.col).saturating_sub(name.len()) / 2;
        let label = name.get(c.skip.saturating_sub(pad)..).unwrap_or("");
        let dx = pad.saturating_sub(c.skip);
        s.clip(header, x + dx, c.width.saturating_sub(dx), label, style);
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
        let text = t.row_view(&d.buffer, r.row);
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
            let edit = if current { t.edit.as_ref() } else { None };
            let val = if let Some(edit) = edit {
                std::borrow::Cow::Borrowed(edit.field.text.as_str())
            } else {
                text.text(c.col, t.width(c.col), r.height)
            };
            let style = if current {
                Style::Focus
            } else if find.is_some_and(|p| text.contains(c.col, p)) {
                Style::Find
            } else if selected {
                Style::Selected
            } else if r.row == 0 && e.config.freeze {
                Style::Type
            } else {
                Style::Text
            };
            let (line, col) = edit.map_or((0, 0), |x| x.field.line_col());
            let first = (line + 1).saturating_sub(r.height);
            let mut lines = val.split('\n').skip(first);
            for k in 0..r.height {
                let row = y + k;
                let field = lines.next().unwrap_or("");
                s.fill(row, x, c.width, ' ', style);
                let size = t.width(c.col);
                let mut clipped;
                let field = if edit.is_some() && k + first == line {
                    let (off, cx) = width::input_window(field, col, c.width + c.skip);
                    if (c.skip..c.skip + c.width).contains(&cx) {
                        s.cursor = Some((row, x + cx - c.skip));
                    }
                    &field[crate::buffer::byte_at(field, off)..]
                } else if width::take_cells(field, size).len() < field.len() {
                    clipped = width::take_cells(field, size.saturating_sub(1)).to_owned();
                    clipped.push('…');
                    &clipped
                } else {
                    field
                };
                let (gap, visible) = skip_cells(field, c.skip);
                let w = c.width.saturating_sub(gap);
                let visible = width::take_cells(visible, w);
                if visible.contains('\t') {
                    s.clip(row, x + gap, w, &visible.replace('\t', " "), style);
                } else {
                    s.clip(row, x + gap, w, visible, style);
                }
                if c.x + c.width < v.width {
                    s.put(row, x + c.width, '│', Style::Gutter)
                }
            }
        }
    }
    if let Some(bar) = e.table_bar(l, Axis::Vertical) {
        let (pos, len) = bar.thumb();
        for j in 0..bar.rect.h {
            s.put(
                bar.rect.y + j,
                bar.rect.x,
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
        s.fill(y, x, v.width.saturating_sub(gutter), '─', Style::Scroll);
        if let Some(bar) = e.table_bar(l, Axis::Horizontal) {
            let (pos, len) = bar.thumb();
            s.fill(y, x + pos, len, '█', Style::Scroll);
        }
    }
}
