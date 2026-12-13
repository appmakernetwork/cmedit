use super::{Screen, Style};
use crate::{
    dialog::{
        Rect,
        help::{Card, LEFT, RIGHT},
    },
    width,
};

pub(super) fn draw(s: &mut Screen, r: Rect, card: Card, terminal: &str) {
    let x = r.x + 2;
    let w = r.w - 4;
    for (col, rows) in [LEFT, RIGHT].into_iter().enumerate() {
        let (start, x, width, key_width) = match (card.two_columns, col) {
            (true, 0) => (0, x, 31, 10),
            (true, _) => (0, x + 35, 36, 13),
            (false, _) => (col * LEFT.len(), x, w, 13),
        };
        let last = (col == 1).then_some((terminal, "Terminal"));
        for (i, (key, action)) in rows.iter().copied().chain(last).enumerate() {
            let row = i + start;
            if !(card.top..card.top + card.height).contains(&row) {
                continue;
            }
            let y = r.y + 1 + row - card.top;
            if key.is_empty() {
                s.clip(y, x, width, action, Style::Hot);
                let off = width::cells(action) + 1;
                s.fill(y, x + off, width.saturating_sub(off), '─', Style::Border);
            } else {
                let indent = usize::from(width > 30);
                let gap = if width > 30 { 2 } else { 1 };
                let start = indent + key_width.max(width::cells(key)) + gap;
                s.clip(y, x + indent, width - indent, key, Style::Border);
                s.clip(
                    y,
                    x + start,
                    width.saturating_sub(start),
                    action,
                    Style::Panel,
                );
            }
        }
    }
    if card.height > card.lines {
        let msg = "Full guide: the Manual button, or Help ▸ Manual";
        let pad = w.saturating_sub(width::cells(msg)) / 2;
        s.clip(r.y + card.height, x + pad, w - pad, msg, Style::Panel);
    } else if card.height < card.lines && r.w >= 47 {
        s.clip(r.y, r.x + r.w - 15, 13, " PgUp / PgDn ", Style::Border);
    }
}
