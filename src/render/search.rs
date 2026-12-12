use super::{Screen, Style};
use crate::{
    editor::{Editor, Layout},
    search_panel::Row,
    width,
};

pub fn draw(e: &Editor, l: Layout, s: &mut Screen) {
    let p = &e.panel;
    let x = l.sidebar;
    let w = l.cols.saturating_sub(x);
    let root = e
        .root
        .file_name()
        .unwrap_or(e.root.as_os_str())
        .to_string_lossy();
    s.clip(1, x, w, &format!(" ⌕ SEARCH  {root}"), Style::Key);
    let fields = if p.replace {
        &[0, 1, 2, 3][..]
    } else {
        &[0, 2, 3][..]
    };
    for (j, &i) in fields.iter().enumerate() {
        let y = 2 + j;
        let f = &p.fields[i];
        let label = ["Find", "Replace", "Files", "Excl"][i];
        s.string(y, x + 1, label, Style::Type);
        let fw = w.saturating_sub(if i == 0 {
            28
        } else if i == 1 {
            25
        } else {
            11
        });
        let focused = p.focus == i && p.selected.is_none();
        let style = if focused { Style::Input } else { Style::Text };
        s.fill(y, x + 9, fw, ' ', style);
        let (off, cx) = width::input_window(&f.text, f.cursor, fw);
        if f.text.is_empty() && i >= 2 {
            s.clip(
                y,
                x + 9,
                fw,
                if i == 2 {
                    "include, e.g. *.hs, src/**"
                } else {
                    "exclude, e.g. *.min.js, docs/**"
                },
                Style::Marker,
            );
        } else {
            s.clip(
                y,
                x + 9,
                fw,
                &f.text[crate::buffer::byte_at(&f.text, off)..],
                style,
            )
        }
        if focused && fw > 0 {
            s.cursor = Some((y, x + 9 + cx))
        }
        if i == 0 && w > 30 {
            for (n, (title, active)) in [("[Aa]", p.case), ("[W]", p.word), ("[.*]", p.regex)]
                .into_iter()
                .enumerate()
            {
                s.string(
                    y,
                    l.cols - 16 + n * 5,
                    title,
                    if active { Style::Focus } else { Style::Gutter },
                )
            }
        }
        if i == 1 && w > 25 {
            s.string(y, l.cols - 15, "[Replace All]", Style::Key)
        }
    }
    let header = p.header();
    s.clip(
        header - 1,
        x + 1,
        w.saturating_sub(1),
        &p.summary(&e.root),
        Style::Key,
    );
    s.fill(header, x, w, '─', Style::Scroll);
    for (j, row) in p.rows.iter().skip(p.top).take(p.height(l.rows)).enumerate() {
        let y = header + 1 + j;
        let selected = Some(p.top + j) == p.selected;
        if selected {
            s.fill(y, x, w, ' ', Style::Focus)
        }
        match *row {
            Row::File(i) => {
                let f = &p.files[i];
                let path = f.path.strip_prefix(&e.root).unwrap_or(&f.path);
                let name = format!(
                    " {} {}",
                    if f.collapsed { '▸' } else { '▾' },
                    path.display()
                );
                let style = if selected { Style::Focus } else { Style::Type };
                s.clip(y, x, w.saturating_sub(8), &name, style);
                if let Some(uri) = crate::link::file_uri(&f.path) {
                    let id = s.register(uri);
                    s.link_cells(y, x, width::cells(&name).min(w.saturating_sub(8)), id)
                }
                s.string(
                    y,
                    l.cols.saturating_sub(7),
                    &format!("{:>6}", f.count),
                    style,
                );
            }
            Row::Line(i, k) => {
                let hit = &p.files[i].hits[k];
                let style = if selected { Style::Focus } else { Style::Text };
                s.string(y, x, &format!("{:>5}", hit.pos.line + 1), Style::Gutter);
                s.clip(y, x + 10, w.saturating_sub(10), &hit.snippet, style);
                let start = hit.pos.col - hit.offset;
                let a = crate::buffer::byte_at(&hit.snippet, start);
                let b = crate::buffer::byte_at(&hit.snippet, start + hit.len);
                s.string(
                    y,
                    x + 10 + width::cells(&hit.snippet[..a]),
                    &hit.snippet[a..b],
                    Style::Bracket,
                )
            }
        }
    }
    let status = if p.note.is_empty() {
        " Enter Search   Alt+C Case   Alt+W Word   Alt+X Regex   F11 Next   Esc Close"
    } else {
        &p.note
    };
    s.fill(l.rows - 2, 0, l.cols, ' ', Style::Status);
    s.string(l.rows - 2, 0, status, Style::Status);
}
