use super::{Screen, Style};
use crate::{
    settings::{Line, ROWS, Settings},
    width,
};

pub fn draw(
    s: &mut Screen,
    st: &Settings,
    tools: [Option<bool>; 6],
    versions: &[Option<String>; 6],
) {
    let g = st.layout(s.rows, s.cols);
    let r = g.area;
    s.cursor = None;
    if !g.usable() {
        s.clip(1, 0, s.cols, "Settings   Esc to close", Style::Focus);
        return;
    }
    s.panel(r, "Settings");
    let (x, w) = (r.x + 2, r.w - 4);
    if g.above {
        s.put(r.y, r.x + r.w - 2, '▲', Style::Dim);
    }
    if g.below {
        s.put(r.y + r.h - 1, r.x + r.w - 2, '▼', Style::Dim);
    }
    for (j, line) in g.visible.iter().enumerate() {
        let y = r.y + 1 + j;
        match *line {
            Line::Header(title) => s.clip(y, x, w, title, Style::Title),
            Line::Gap => (),
            Line::Choice(i) => {
                let Some(control) = g.control(st, i) else {
                    continue;
                };
                let row = &ROWS[i];
                let focus = i == st.selected && st.button.is_none();
                let style = if focus { Style::Focus } else { Style::Panel };
                s.fill(y, x, w, ' ', style);
                s.clip(y, x + 2, control.x - x - 3, row.label, style);
                let start = if row.toggle() {
                    Style::Switch {
                        focus,
                        on: row.current(&st.draft) != 0,
                    }
                } else {
                    style
                };
                s.put(y, control.x, '‹', start);
                s.clip(y, control.x + 2, control.w - 4, row.shown(&st.draft), style);
                s.put(y, control.x + control.w - 1, '›', style);
            }
            Line::Note(i, tool) => {
                let note = match tools[tool as usize] {
                    None => "Checking availability…".into(),
                    Some(true) => format!(
                        "✓ installed — {}",
                        versions[tool as usize]
                            .as_deref()
                            .unwrap_or("version unchecked")
                    ),
                    Some(false) => format!("✗ not installed — {}", ROWS[i].help),
                };
                s.clip(y, x + 4, w - 4, &note, Style::Dim);
            }
            Line::Buttons => {
                for (i, (rect, label)) in g.buttons.iter().zip(["Save", "Cancel"]).enumerate() {
                    let style = if st.button == Some(i) {
                        Style::Focus
                    } else {
                        Style::Button
                    };
                    s.fill(y, rect.x, rect.w, ' ', style);
                    let pad = rect.w.saturating_sub(width::cells(label)) / 2;
                    s.clip(y, rect.x + pad, rect.w - pad, label, style);
                }
            }
        }
    }
    if let Some(y) = g.help {
        if !st.error.is_empty() {
            s.clip(y, x, w, &st.error, Style::Error);
        } else if st.button.is_none() {
            s.clip(y, x, w, ROWS[st.selected].help, Style::Dim);
        }
    } else if !st.error.is_empty() {
        s.clip(r.y + r.h - 1, x, w, &st.error, Style::Error);
    }
    if let Some(selected) = st.popup
        && let Some((a, first)) = g.dropdown(st, selected)
    {
        let row = &ROWS[st.selected];
        let current = row.current(&st.draft);
        for j in 0..a.h {
            let i = first + j;
            let y = a.y + j;
            let style = if i == selected {
                Style::Focus
            } else {
                Style::Field
            };
            s.fill(y, a.x, a.w, ' ', style);
            if i == current {
                s.put(y, a.x + 1, '•', style);
            }
            s.clip(y, a.x + 3, a.w - 5, row.display(i), style);
            if j == 0 && first > 0 {
                s.put(y, a.x + a.w - 2, '▲', style);
            } else if j + 1 == a.h && i + 1 < row.choices.len() {
                s.put(y, a.x + a.w - 2, '▼', style);
            }
        }
    }
}
