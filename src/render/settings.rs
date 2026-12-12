use super::{Screen, Style};
use crate::settings::{ROWS, Settings};

pub fn draw(s: &mut Screen, st: &Settings, tools: [Option<bool>; 6]) {
    let g = st.layout(s.rows, s.cols);
    let r = g.area;
    s.cursor = None;
    if r.w < 26 || r.h < 7 {
        s.clip(1, 0, r.w, "Settings   Esc to close", Style::Focus);
        return;
    }
    s.panel(r, "Settings");
    let (x, y, w) = (r.x + 2, r.y + 1, r.w - 4);
    let key = ROWS[st.selected].key;
    let group = match st.selected {
        _ if key.starts_with("lint") => "Linting",
        _ if key.starts_with("terminal-") => "Terminal",
        0..=2 => "Editing",
        3..=8 => "Display",
        _ => "Files",
    };
    s.clip(
        y,
        x,
        w,
        &format!(
            "{group}   {}/{}    ↑↓ Select    ←→ Change    Alt+↓ List",
            st.selected + 1,
            ROWS.len()
        ),
        Style::Border,
    );
    for (i, row) in ROWS.iter().enumerate().skip(g.first).take(g.count) {
        let yy = y + 1 + i - g.first;
        let active = i == st.selected && st.button.is_none();
        let style = if active { Style::Focus } else { Style::Panel };
        s.fill(yy, x - 1, w + 2, ' ', style);
        let description = if let Some(t) = crate::lint::TOOLS.iter().find(|t| t.name() == row.label)
        {
            format!(
                "{} ({})",
                row.label,
                match tools[*t as usize] {
                    Some(true) => "installed",
                    Some(false) => "unavailable",
                    None => "checking",
                }
            )
        } else {
            row.label.to_owned()
        };
        s.clip(yy, x, g.value_x - x - 1, &description, style);
        let v = row.value(&st.draft);
        let label = if row.choices == ["off", "on"] {
            format!("[{}]  {v}", if v == "on" { '✓' } else { ' ' })
        } else {
            format!("‹ {v} ›")
        };
        s.clip(
            yy,
            g.value_x,
            r.x + r.w - g.value_x - 1,
            &label,
            if active { style } else { Style::Hot },
        );
    }
    if st.error.is_empty() {
        s.clip(r.y + r.h - 4, x, w, ROWS[st.selected].help, Style::Border);
    } else {
        s.clip(r.y + r.h - 4, x, w, &st.error, Style::Error);
    }
    let by = r.y + r.h - 2;
    for (i, label) in ["[ Save ]", "[ Cancel ]"].iter().enumerate() {
        s.string(
            by,
            g.buttons + i * 10,
            label,
            if st.button.unwrap_or(0) == i {
                Style::Focus
            } else {
                Style::Border
            },
        )
    }
    if let Some(selected) = st.popup {
        let (a, first) = st.popup_rect(s.rows, s.cols);
        let row = &ROWS[st.selected];
        s.panel(a, row.label);
        for (i, value) in row.choices.iter().enumerate().skip(first).take(a.h - 2) {
            let style = if i == selected {
                Style::Focus
            } else {
                Style::Panel
            };
            s.fill(a.y + 1 + i - first, a.x + 1, a.w - 2, ' ', style);
            s.clip(a.y + 1 + i - first, a.x + 2, a.w - 3, value, style);
        }
    }
}
