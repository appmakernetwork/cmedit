use super::{Screen, Style};
use crate::{
    browser::{FileKind, Target, Tree, file_kind},
    editor::{Editor, Layout},
    icons::Icon,
    width,
};

fn rows(
    s: &mut Screen,
    tree: &Tree,
    region: crate::dialog::Rect,
    focused: bool,
    graphics: bool,
    panel: Option<&Editor>,
) {
    let crate::dialog::Rect { x, y, w, h } = region;
    for (j, row) in tree.rows.iter().skip(tree.top).take(h).enumerate() {
        let selected = tree.top + j == tree.selected;
        let open = panel.and_then(|e| {
            e.docs
                .iter()
                .find(|d| d.path.as_ref() == Some(&row.entry.path))
        });
        let target = panel.and_then(|e| e.doc().folder.as_ref()?.drop_target())
            == Some(crate::folder::DropTarget::Explorer(tree.top + j));
        let cut = panel.is_some_and(|e| e.explorer.is_cut(&row.entry.path));
        let style = if (focused && selected) || target {
            Style::Focus
        } else if cut {
            Style::Gutter
        } else if tree.target != Target::Explorer {
            Style::Panel
        } else if row.entry.dir {
            Style::Type
        } else if open.is_some() {
            Style::Text
        } else {
            match file_kind(&row.entry.path) {
                FileKind::Plain => Style::Text,
                FileKind::Code => Style::String,
                FileKind::Markup => Style::Type,
                FileKind::Data => Style::Number,
                FileKind::Binary => Style::Dim,
                FileKind::Image => Style::Keyword,
            }
        };
        s.fill(y + j, x, w, ' ', style);
        let indent = 2 * row.depth;
        let line = if row.parent {
            "↑ ..".into()
        } else if row.entry.dir {
            format!(
                "{} {}/",
                if row.expanded { '▾' } else { '▸' },
                row.entry.name()
            )
        } else {
            format!("  {}", row.entry.name())
        };
        let at = x + indent;
        // The explorer reserves its last cell for disk status. Clip
        // names, icons and their hyperlinks before the same boundary.
        let panel = tree.target == Target::Explorer;
        let mut available = w.saturating_sub(indent + usize::from(panel));
        if panel && !row.entry.dir && row.entry.bytes >= 1 << 20 {
            let size = crate::browser::short_size(row.entry.bytes);
            if available >= size.len() + 5 {
                let tone = if focused && selected {
                    style
                } else if row.entry.bytes > crate::file::MAX_OPEN {
                    Style::Error
                } else {
                    Style::Dim
                };
                s.string(y + j, at + available - size.len(), &size, tone);
                available -= size.len() + 1;
            }
        }
        s.clip(y + j, at, available, &line, style);
        if graphics && available > 2 {
            let kind = if row.parent {
                Icon::FolderUp
            } else {
                Icon::for_path(&row.entry.path, row.entry.dir)
            };
            // Keep the disclosure arrow immediately left of the two cells
            // occupied by the artwork. Names and pointer targets don't move.
            if row.entry.dir && !row.parent && at > 0 {
                s.put(y + j, at - 1, if row.expanded { '▾' } else { '▸' }, style);
                s.put(y + j, at, ' ', style);
            }
            s.file_icon(y + j, at, kind);
        }
        if let Some(doc) = open {
            if doc.from_snapshot {
                s.put(y + j, 1, '◆', Style::Key);
            }
            if doc.disk_changed {
                let mark = if focused && selected {
                    Style::Focus
                } else {
                    Style::Key
                };
                s.put(y + j, x + w - 1, '◆', mark);
            }
        }
        if let Some(uri) = crate::link::file_uri(&row.entry.path) {
            let id = s.register(uri);
            s.link_cells(y + j, x + indent, width::cells(&line).min(available), id)
        }
    }
}

pub(super) fn panel(s: &mut Screen, e: &Editor, l: Layout) {
    let Some(tree) = &e.explorer.panel else {
        return;
    };
    if l.sidebar == 0 {
        return;
    }
    let right = l.sidebar - 1;
    for y in l.top..l.top + l.body_height() {
        s.put(y, right, '│', Style::Scroll)
    }
    if e.explorer.collapsed || l.sidebar < 6 {
        s.put(l.top, right, '»', Style::Key);
        return;
    }
    let title = tree
        .root
        .file_name()
        .unwrap_or(tree.root.as_os_str())
        .to_string_lossy();
    let graphics = e.graphical_ui();
    if graphics && l.sidebar >= 8 {
        s.clip(l.top, 2, l.sidebar - 7, &title, Style::Key);
        s.file_icon(l.top, 0, Icon::Folder);
    } else {
        s.clip(l.top, 1, l.sidebar - 6, &title, Style::Key);
    }
    s.string(l.top, right - 3, "« ✕", Style::Key);
    rows(
        s,
        tree,
        crate::dialog::Rect {
            x: 1,
            y: l.top + 1,
            w: right - 1,
            h: l.body_height() - 1,
        },
        e.explorer.focused,
        graphics,
        Some(e),
    );
    if e.explorer.focused {
        s.cursor = None;
    }
}

pub(super) fn modal(s: &mut Screen, t: &Tree, graphics: bool) {
    let r = Tree::rect(s.rows, s.cols);
    s.cursor = None;
    if r.h < 5 || r.w < 5 {
        return;
    }
    s.panel(
        r,
        if t.target == Target::Folder {
            "Open Folder"
        } else {
            "Open File"
        },
    );
    let (x, w) = (r.x + 2, r.w - 4);
    s.clip(
        r.y + 1,
        x,
        w,
        width::suffix(&t.root.to_string_lossy(), w),
        Style::Border,
    );
    rows(
        s,
        t,
        crate::dialog::Rect {
            x,
            y: r.y + 2,
            w,
            h: r.h - 4,
        },
        true,
        graphics,
        None,
    );
    s.clip(
        r.y + r.h - 2,
        x,
        w,
        "↑↓ move   → expand   ← up   ↵ open   . hidden   ^L path   Esc cancel",
        Style::Border,
    );
}
