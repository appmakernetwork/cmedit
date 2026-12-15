use super::{Screen, Style};
use crate::{
    editor::{Editor, Layout},
    folder::{
        Folder, Kind, Order,
        details::{columns, size},
    },
    width,
};
pub(super) fn draw(
    e: &Editor,
    l: Layout,
    s: &mut Screen,
    f: &Folder,
    tiles: &[super::tiles::Tile],
) {
    let mut placed = tiles.iter().filter(|t| t.visible()).peekable();
    let g = f.grid(l, e.caps.cell_size());
    let x = l.left;
    let w = l.view.width;
    let hd = f.header(l);
    s.fill(l.top, x, w, ' ', Style::Menu);
    if let Some(r) = hd.nav {
        let button = |enabled| if enabled { Style::Menu } else { Style::MenuDim };
        let (back, forward) = e.folder_history();
        s.string(r.y, r.x, "[‹]", button(back));
        s.string(r.y, r.x + 3, "[›]", button(forward));
    }
    if f.location.is_none() {
        let crumbs = f.crumbs(l);
        let open = e
            .menu
            .as_ref()
            .and_then(|menu| menu.items.first())
            .and_then(|item| {
                if let crate::menu::Action::Subfolder(p) = &item.action {
                    p.parent()
                } else {
                    None
                }
            });
        let drop = e
            .terminal
            .pointer
            .filter(|&(_, y)| y == l.top && matches!(f.drag, Some((_, Some(_), _))))
            .map(|(x, _)| hd.hit(x, &crumbs));
        for (i, (cx, name, path)) in crumbs.iter().enumerate() {
            let last = i + 1 == crumbs.len();
            let style = if drop == Some(crate::folder::header::Hit::Crumb(i)) {
                Style::Find
            } else if last {
                Style::MenuStrong
            } else {
                Style::Menu
            };
            s.clip(l.top, *cx, (x + w).saturating_sub(*cx), name, style);
            let sep = *cx + width::cells(name);
            s.clip(
                l.top,
                sep,
                (x + w).saturating_sub(sep),
                if last { " ›" } else { " › " },
                if open == Some(path.as_path()) {
                    Style::Focus
                } else {
                    Style::MenuDim
                },
            );
        }
    }
    let mut query_cursor = None;
    if let Some(r) = hd.search {
        let focus = f.search_focused();
        let style = if focus { Style::Input } else { Style::Panel };
        s.fill(r.y, r.x, r.w, ' ', style);
        if let Some(search) = &f.search
            && (focus || !search.picker.field.text.is_empty())
        {
            let field = &search.picker.field;
            let prompt = if r.w > 2 { "/ " } else { "" };
            let available = r.w.saturating_sub(prompt.len() + 1).max(1);
            let (start, at) = width::input_window(&field.text, field.cursor, available);
            s.clip(r.y, r.x, r.w, prompt, style);
            let left = r.x + prompt.len();
            s.clip(
                r.y,
                left,
                available,
                &field.text[crate::buffer::byte_at(&field.text, start)..],
                style,
            );
            if focus && !e.explorer.focused && left + at < r.x + r.w {
                query_cursor = Some((r.y, left + at))
            }
        } else {
            s.clip(r.y, r.x, r.w, "/ Search…", Style::Panel);
        }
    }
    if let Some(r) = hd.zoom {
        let style = |enabled| {
            if enabled && !f.details {
                Style::Menu
            } else {
                Style::MenuDim
            }
        };
        s.string(r.y, r.x, "[-]", style(f.zoom > 0));
        s.string(r.y, r.x + 3, "[+]", style(f.zoom < 4));
    }
    if let Some(p) = &f.location
        && hd.path.w > 0
    {
        let r = hd.path;
        let field = &p.field;
        let (start, at) = width::input_window(&field.text, field.cursor, r.w);
        let text = &field.text[crate::buffer::byte_at(&field.text, start)..];
        s.fill(r.y, r.x, r.w, ' ', Style::Input);
        s.clip(
            r.y,
            r.x,
            r.w,
            text,
            if field.pristine {
                Style::Selected
            } else {
                Style::Input
            },
        );
        query_cursor = Some((r.y, r.x + at.min(r.w - 1)));
    }
    s.cursor = query_cursor;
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
    if let Some(search) = &f.search {
        let picker = &search.picker;
        let scan = if picker.walking {
            " · scanning…"
        } else if picker.truncated {
            " · partial scan"
        } else {
            ""
        };
        if f.searching() {
            let path = f
                .active()
                .and_then(|file| file.path.strip_prefix(&f.dir).ok())
                .map(|p| p.to_string_lossy())
                .unwrap_or_default();
            let suffix = if picker.total == 1 { "" } else { "es" };
            counts = format!(" {} match{suffix} · relevance{scan}   {path}", picker.total);
        } else {
            counts = format!(" Search this folder and subfolders{scan}")
        }
    }
    if !f.typeahead.is_empty() {
        counts = format!(" {}", f.type_note())
    }
    if let Some((badge, _)) = e.folder_tip()
        && super::folder_menu::Plan::tip(e).is_none()
    {
        counts = format!(" {}   {}", badge.summary(), badge.explanation());
    }
    s.clip(2, x, w, &counts, Style::ActiveNumber);
    let cols = if f.details { columns(x, w) } else { vec![] };
    let folder_column = x + (w / 2).max(16).min(w);
    if f.details {
        s.fill(3, x, w, ' ', Style::Menu);
        if f.searching() {
            s.clip(3, x + 4, w.saturating_sub(4), "Name", Style::Hot);
            s.clip(
                3,
                folder_column,
                x + w - folder_column,
                "Folder",
                Style::Hot,
            );
        }
        for (order, r) in cols.iter().filter(|_| !f.searching()) {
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
                s.fill(y, r.x, r.w, ' ', style)
            }
        }
        if r.y >= last {
            continue;
        }
        // A picture is allowed to replace the underlying cells only when
        // this exact box will actually be visible. This also covers clipped
        // rows, modal occlusion, unrenderable names and the tile budget.
        let mut picture = false;
        let mut label = false;
        while let Some(t) = placed.next_if(|t| t.index == i) {
            if t.label {
                label = true;
            } else {
                picture = true;
            }
        }
        if !picture {
            let (glyph, rgb) = file.icon.cell();
            let icon_row = r.y + usize::from(!g.details);
            let [red, green, blue] =
                if badge.is_some_and(|b| b.state == crate::folder::git::State::Ignored) {
                    s.theme.rgb(Style::Gutter).0
                } else {
                    rgb
                };
            let color = u32::from_be_bytes([1, red, green, blue]);
            if g.details {
                if r.w > 1 {
                    s.put(
                        r.y,
                        r.x + 1,
                        glyph,
                        if selected {
                            style
                        } else {
                            Style::Terminal(crate::vt::Paint {
                                fg: color,
                                ..Default::default()
                            })
                        },
                    );
                }
            } else if icon_row < g.label_y(r) {
                let room = g.label_y(r) - icon_row;
                let w = (g.iw * 2 / 3).max(1).min(r.w);
                let h = (g.ih * 2 / 3).max(1).min(room);
                let left = r.x + (r.w - w) / 2;
                let top = icon_row + (g.ih.min(room) - h) / 2;
                let paint = Style::Terminal(crate::vt::Paint {
                    fg: 16,
                    bg: color,
                    flags: crate::vt::BOLD,
                });
                for row in top..top + h {
                    s.fill(row, left, w, ' ', paint);
                }
                s.put(top + h / 2, left + w / 2, glyph, paint);
            }
        }
        if let Some(badge) = badge.filter(|b| b.letter() != ' ')
            && (g.details || !picture)
        {
            let (x, y) = if g.details {
                (r.x + 3, r.y)
            } else {
                (r.x, g.label_y(r))
            };
            if x < r.x + r.w {
                s.put(y, x, badge.letter(), super::tiles::badge_style(badge))
            }
        }
        if g.details && file.search_hit {
            let parent = file
                .path
                .parent()
                .and_then(|dir| dir.strip_prefix(&f.dir).ok())
                .map(|p| p.to_string_lossy())
                .unwrap_or_default();
            let name = if parent.is_empty() {
                "."
            } else {
                parent.as_ref()
            };
            s.clip(
                r.y,
                x + 4,
                folder_column.saturating_sub(x + 5),
                &file.name,
                style,
            );
            let room = x + w - folder_column;
            s.clip(r.y, folder_column, room, width::suffix(name, room), style);
        } else if g.details {
            for (field, col) in &cols {
                let value = match field {
                    Order::Name => {
                        crate::folder::details::ellipsize(&file.name, col.w.saturating_sub(1))
                    }
                    Order::Date if file.kind == Kind::Parent => String::new(),
                    Order::Date => file.date(Some(f.today)),
                    Order::Size if file.dir() => String::new(),
                    Order::Size => size(file.bytes),
                    Order::Type => file.label().into(),
                };
                s.clip(r.y, col.x, col.w.saturating_sub(1), &value, style)
            }
        } else if !label && (f.naming.is_none() || i != f.selected) {
            let room = r.w.saturating_sub(1);
            for (j, name) in file.cell_labels(&f.dir, room).iter().enumerate() {
                let y = g.label_y(r) + j;
                if y < last && !name.is_empty() {
                    let x = r.x + (r.w.saturating_sub(width::cells(name))) / 2;
                    s.clip(y, x, room, name, style);
                }
            }
        }
    }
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
        s.fill(2, x, w, ' ', Style::Panel);
        let note = if p.note.is_empty() {
            "Tab completes · Enter goes there · Esc cancels"
        } else {
            &p.note
        };
        s.clip(2, x + 1, w.saturating_sub(1), note, Style::Notice);
        if let Some(r) = p.popup(l) {
            let first = p.first(l);
            for (j, v) in p.matches.values.iter().skip(first).take(r.h).enumerate() {
                let style = if Some(first + j) == p.selected {
                    Style::Focus
                } else {
                    Style::Panel
                };
                s.fill(r.y + j, r.x, r.w, ' ', style);
                s.clip(r.y + j, r.x + 1, r.w.saturating_sub(2), &v.label(), style);
            }
        }
    }
}
