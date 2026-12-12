use super::{Screen, Style};
use crate::{
    editor::{Editor, Layout},
    folder::{Folder, Kind},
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
    let (dirs, files) = f.counts;
    let mut counts = format!(
        " {dirs} folder{}, {files} file{}   {}   {} {}",
        if dirs == 1 { "" } else { "s" },
        if files == 1 { "" } else { "s" },
        size(f.total),
        f.order.label(),
        if f.reverse { "↓" } else { "↑" }
    );
    if !f.typeahead.is_empty() {
        counts.push_str(&format!("    Find: {}", f.typeahead))
    }
    s.clip(2, x, w, &counts, Style::ActiveNumber);
    if f.details {
        s.clip(
            3,
            x,
            w,
            "    Name                                Size             Type",
            Style::Hot,
        )
    }
    for i in f.top * g.cols..((f.top + g.rows) * g.cols).min(f.entries.len()) {
        let Some(r) = g.rect(f.top, i) else { continue };
        let file = &f.entries[i];
        let selected = i == f.selected
            || f.marks.contains(&i)
            || f.drag.is_some_and(|(_, target, _)| target == Some(i));
        let style = if selected {
            if e.explorer.focused {
                Style::Selected
            } else {
                Style::Focus
            }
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
        if g.details {
            s.clip(
                r.y,
                r.x + 4,
                r.w.saturating_sub(26).max(8),
                &file.name,
                style,
            );
            if r.w >= 40 {
                let value = if file.dir() {
                    "Folder".into()
                } else {
                    size(file.bytes)
                };
                s.string(r.y, r.x + r.w - 21, &value, style)
            }
        } else {
            let name = width::take_cells(&file.name, r.w.saturating_sub(1));
            let x = r.x + (r.w.saturating_sub(width::cells(name))) / 2;
            s.string((r.y + r.h - 2).min(last - 1), x, name, style)
        }
    }
    s.cursor = None
}
fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.1} GiB", bytes as f64 / 1073741824.)
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / 1048576.)
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}
