use super::{Screen, Style};
use crate::{
    editor::{Editor, Layout},
    folder::{
        Folder, Kind, Order,
        details::{columns, size},
    },
    width,
};
pub(super) fn draw(e: &Editor, l: Layout, s: &mut Screen, f: &Folder) {
    let g = f.grid(l, e.caps.cell_size());
    let x = l.left;
    let w = l.view.width;
    s.fill(1, x, w, ' ', Style::Menu);
    s.clip(1, x, w, " [‹][›]  ", Style::Hot);
    for (cx, name, _) in f.crumbs(l) {
        s.clip(
            1,
            cx,
            (x + w).saturating_sub(cx),
            &format!("{name} › "),
            Style::Menu,
        )
    }
    if w > 20 {
        s.string(1, x + w - 11, " Search / ", Style::Input)
    }
    if l.view.height < 2 {
        return;
    }
    if f.look.is_some() {
        return super::preview::draw(e, l, s, f);
    }
    let (dirs, files) = f.counts;
    let mut counts = format!(
        " {dirs} folder{}, {files} file{}   {}   {} {}",
        if dirs == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" },
        size(f.total),
        f.order.label(),
        if f.order.descending(f.reverse) {
            "↓"
        } else {
            "↑"
        }
    );
    if !f.typeahead.is_empty() {
        counts = format!(" Go to: {}", f.typeahead)
    }
    s.clip(2, x, w, &counts, Style::ActiveNumber);
    let cols = if f.details { columns(x, w) } else { vec![] };
    if f.details {
        s.fill(3, x, w, ' ', Style::Menu);
        for (order, r) in &cols {
            let arrow = if *order != f.order {
                ""
            } else if f.order.descending(f.reverse) {
                " ↓"
            } else {
                " ↑"
            };
            s.clip(
                3,
                r.x,
                r.w,
                &format!("{}{arrow}", order.label()),
                Style::Hot,
            )
        }
    }
    for i in f.top * g.cols..((f.top + g.rows) * g.cols).min(f.entries.len()) {
        let Some(r) = g.rect(f.top, i) else { continue };
        let file = &f.entries[i];
        let badge = f.git.badge(file).filter(|_| e.config.folder_git);
        let selected = i == f.selected
            || f.marks.contains(&i)
            || f.drag.is_some_and(|(_, target, _)| target == Some(i));
        let style = if selected {
            if e.explorer.focused {
                Style::Selected
            } else {
                Style::Focus
            }
        } else if badge.is_some_and(|b| b.state == crate::folder::git::State::Ignored) {
            Style::Gutter
        } else if file.dir() {
            Style::Type
        } else {
            Style::Text
        };
        let last = l.top + l.view.height;
        if selected {
            for y in r.y..(r.y + r.h).min(last) {
                s.fill(y, r.x, r.w.saturating_sub(1), ' ', style)
            }
        }
        if r.y >= last {
            continue;
        }
        let icon = r.y + usize::from(!g.details);
        if icon < last && (e.caps.pixels().is_none() || g.icon(r).is_none()) {
            let mark = match file.kind {
                Kind::Parent => '↑',
                Kind::Directory => '▣',
                Kind::Image => '◆',
                Kind::Text => '▤',
                _ => '◇',
            };
            s.put(icon, r.x + if g.details { 1 } else { r.w / 2 }, mark, style)
        }
        if let Some(badge) = badge.filter(|b| b.letter() != ' ')
            && (g.details || e.caps.pixels().is_none() || g.icon(r).is_none())
        {
            let (x, y) = if g.details {
                (r.x + 3, r.y)
            } else {
                (r.x, (r.y + r.h - 2).min(last - 1))
            };
            if x < r.x + r.w {
                s.put(y, x, badge.letter(), super::tiles::badge_style(badge))
            }
        }
        if g.details {
            for (field, col) in &cols {
                let value = match field {
                    Order::Name => file.name.clone(),
                    Order::Date if file.kind == Kind::Parent => String::new(),
                    Order::Date => file.date(Some(f.today)),
                    Order::Size if file.dir() => String::new(),
                    Order::Size => size(file.bytes),
                    Order::Type => file.label().into(),
                };
                s.clip(r.y, col.x, col.w.saturating_sub(1), &value, style)
            }
        } else if super::tiles::label_rect(e, r).is_none()
            || i >= f.top * g.cols + 128
            || g.icon(r).is_none()
        {
            let name = width::take_cells(&file.name, r.w.saturating_sub(1));
            let x = r.x + (r.w.saturating_sub(width::cells(name))) / 2;
            s.string((r.y + r.h - 2).min(last - 1), x, name, style)
        }
    }
    s.cursor = None;
    if let Some(field) = &f.naming
        && let Some(r) = f.name_rect(g)
        && r.x < s.cols
        && r.y < l.terminal_top
    {
        let w = r.w.min(s.cols - r.x);
        let (start, at) = width::input_window(&field.text, field.cursor, w);
        let text = &field.text[crate::buffer::byte_at(&field.text, start)..];
        s.fill(r.y, r.x, w, ' ', Style::Panel);
        s.clip(r.y, r.x, w, text, Style::Panel);
        let (a, b) = field.selection();
        let offset = |index: usize| {
            width::cells(&text[..crate::buffer::byte_at(text, index.saturating_sub(start))]).min(w)
        };
        let i = r.y * s.cols + r.x;
        for cell in &mut s.cells[i + offset(a)..i + offset(b)] {
            cell.style = Style::Selected;
        }
        if !field.busy {
            s.cursor = Some((r.y, r.x + at.min(w.saturating_sub(1))))
        }
    }
    if let Some(p) = &f.location {
        let field = &p.field;
        let width = w.saturating_sub(2).max(1);
        let (start, at) = width::input_window(&field.text, field.cursor, width);
        let text = &field.text[crate::buffer::byte_at(&field.text, start)..];
        s.fill(1, x, w, ' ', Style::Input);
        s.clip(
            1,
            x + 1,
            width,
            text,
            if field.pristine {
                Style::Selected
            } else {
                Style::Input
            },
        );
        s.cursor = Some((1, (x + 1 + at).min(l.cols - 1)));
        s.fill(2, x, w, ' ', Style::Panel);
        s.clip(2, x + 1, width, &p.note, Style::Notice);
        for (i, v) in p
            .matches
            .values
            .iter()
            .enumerate()
            .skip(p.first(l))
            .take(p.rows(l))
        {
            let y = 2 + i - p.first(l);
            let style = if Some(i) == p.selected {
                Style::Focus
            } else {
                Style::Panel
            };
            s.fill(y, x, w, ' ', style);
            s.clip(y, x + 1, width, &v.label(), style);
        }
    }
}
