use super::{Screen, Style};
use crate::{
    browser::{Target, Tree},
    editor::{Editor, Layout},
    width,
};

fn rows(s: &mut Screen, tree: &Tree, region: crate::dialog::Rect, focused: bool) {
    let crate::dialog::Rect { x, y, w, h } = region;
    for (j, row) in tree.rows.iter().skip(tree.top).take(h).enumerate() {
        let selected = tree.top + j == tree.selected;
        let style = if focused && selected {
            Style::Focus
        } else if tree.target != Target::Explorer {
            Style::Panel
        } else if row.entry.dir {
            Style::Type
        } else {
            Style::Text
        };
        s.fill(y + j, x, w, ' ', style);
        let indent = 2 * row.depth;
        let icon = if row.parent {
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
        s.clip(y + j, x + indent, w.saturating_sub(indent), &icon, style);
        if let Some(uri) = crate::link::file_uri(&row.entry.path) {
            let id = s.register(uri);
            s.link_cells(
                y + j,
                x + indent,
                width::cells(&icon).min(w.saturating_sub(indent)),
                id,
            )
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
    for y in l.top..l.top + l.view.height {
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
    s.clip(l.top, 1, l.sidebar - 6, &title, Style::Key);
    s.string(l.top, right - 3, "« ✕", Style::Key);
    rows(
        s,
        tree,
        crate::dialog::Rect {
            x: 1,
            y: l.top + 1,
            w: right - 1,
            h: l.view.height - 1,
        },
        e.explorer.focused,
    );
    for (j, row) in tree
        .rows
        .iter()
        .skip(tree.top)
        .take(l.view.height - 1)
        .enumerate()
    {
        if e.docs
            .iter()
            .any(|d| d.from_snapshot && d.path.as_ref() == Some(&row.entry.path))
        {
            s.put(l.top + j + 1, 1, '◆', Style::Key)
        }
    }
    if e.explorer.focused {
        s.cursor = None;
        s.fill(l.rows - 1, 0, l.cols, ' ', Style::Hint);
        s.string(l.rows-1,0," ↑↓ Move  ↵ Open  Ins New  F2 Rename  Del Delete  ^X Cut  ^C Copy  . Hidden  ^B Editor",Style::Key)
    }
}

pub(super) fn modal(s: &mut Screen, t: &Tree) {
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
    );
    s.clip(
        r.y + r.h - 2,
        x,
        w,
        "↑↓ move   → expand   ← up   ↵ open   . hidden   ^L path   Esc cancel",
        Style::Border,
    );
}
