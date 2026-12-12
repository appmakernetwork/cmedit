use super::{Screen, Style};
use crate::{
    editor::{Editor, Layout, thumb},
    pager::Pager,
    width,
};

pub(super) fn draw(e: &Editor, l: Layout, s: &mut Screen, p: &Pager) {
    let d = e.doc();
    let v = l.view;
    for j in 0..v.height {
        let i = d.top.line + j;
        let Some(text) = p.get(i) else { break };
        let y = l.top + j;
        let marked = d
            .anchor
            .is_some_and(|a| (a.line.min(d.cursor.line)..=a.line.max(d.cursor.line)).contains(&i));
        let style = if marked {
            Style::Selected
        } else if d.cursor.line == i {
            Style::Type
        } else {
            Style::Text
        };
        if l.gutter > 0 {
            s.clip(
                y,
                l.sidebar,
                l.gutter,
                &format!("{:>w$} ", i + 1, w = l.gutter - 1),
                Style::Gutter,
            );
            if d.bookmarks.contains(&crate::document::Place {
                line: i,
                ..d.reading_position()
            }) {
                s.put(y, l.sidebar, '◆', Style::Key)
            }
        }
        let mut x = 0;
        for c in text.chars() {
            if x >= d.left + v.width {
                break;
            }
            let n = width::advance(v.tab, x, c);
            if x >= d.left && x + n <= d.left + v.width {
                let col = l.left + x - d.left;
                if c == '\t' {
                    s.fill(y, col, n, ' ', style)
                } else if c.is_control() {
                    s.put(y, col, '^', style);
                    s.put(y, col + 1, width::caret(c), style)
                } else if n == 2 {
                    s.wide(y, col, c, style)
                } else if n == 0 {
                    if col > l.left {
                        s.mark(y, col - 1, c)
                    }
                } else {
                    s.put(y, col, c, style)
                }
            }
            x += n;
        }
    }
    if l.vbar && p.total > v.height {
        let (start, len) = thumb(v.height, p.total, d.top.line);
        for j in 0..v.height {
            s.put(
                l.top + j,
                l.cols - 1,
                if (start..start + len).contains(&j) {
                    '█'
                } else {
                    '│'
                },
                Style::Scroll,
            )
        }
    }
    if l.hbar {
        s.fill(l.top + v.height, l.left, v.width, '─', Style::Scroll)
    }
    s.fill(l.rows - 1, 0, l.cols, ' ', Style::Hint);
    s.string(
        l.rows - 1,
        0,
        " ↑↓ Move  PgUp/PgDn Page  ^G Go to Line  F2 Bookmark  ^C Copy  ^Q Quit",
        Style::Key,
    )
}
