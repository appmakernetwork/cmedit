//! Draw sanitized terminal cells through the ordinary frame diff. Never pass
//! the child's raw terminal stream to the host, even on the alternate screen.
use super::{Screen, Style};
use crate::{
    editor::{Editor, Layout, thumb},
    terminal::Action,
    vt, width,
};
/// Grid origin shared by the pointer hint and graphics placement.
pub(super) fn visible_grid(e: &Editor) -> Option<(&crate::terminal::Tab, usize, usize)> {
    if !e.terminal.visible
        || e.menu.is_some()
        || e.dialog.is_some()
        || e.picker.is_some()
        || e.settings.is_some()
        || e.loading.is_some()
        || e.explorer.modal.is_some()
        || e.completion.is_some()
        || e.panel.visible
        || e.cols < 8
    {
        return None;
    }
    let height = e.terminal.rows(e.rows, e.config.terminal_height);
    if height < 2 {
        return None;
    }
    let tab = e.terminal.tab()?;
    Some((tab, tab.blocks.gutter(), e.rows - 1 - height))
}
pub(super) fn draw(e: &Editor, l: Layout, s: &mut Screen) {
    let p = &e.terminal;
    let y = l.terminal_top;
    if y >= l.rows - 2 {
        return;
    }
    let Some(t) = p.tab() else { return };
    let mut left = 0;
    let mut right = l.cols;
    s.fill(y, 0, l.cols, ' ', Style::Menu);
    for (x, label, action) in p.header(l.cols, e.config.terminal_key) {
        let style = match action {
            Action::Select(i) => {
                left = left.max(x + width::cells(&label));
                if p.active == i {
                    Style::Focus
                } else {
                    Style::Menu
                }
            }
            _ => {
                right = right.min(x);
                Style::Hot
            }
        };
        s.string(y, x, &label, style)
    }
    let badge = if let Some(code) = t.exit {
        format!(" [exited {code}]  Enter to restart")
    } else if let Some(run) = &t.job {
        format!(
            " ● {}   {}   {}",
            width::take_cells(&run.name, 28),
            run.duration(),
            run.memory()
        )
    } else if t.paused {
        " ⏸ Paused".into()
    } else if t.offset > 0 {
        format!(" ↑ {} lines", t.offset)
    } else {
        format!(" {}", t.cwd.display())
    };
    s.clip(y, left, right.saturating_sub(left), &badge, Style::Menu);
    let gutter = t.blocks.gutter();
    let v = &t.vt;
    let h = v.rows().min(l.rows - 3 - y);
    let max = v.max_scroll();
    let (a, b) = thumb(h, max + h, max.saturating_sub(t.offset));
    for row in 0..h {
        let screen_y = y + 1 + row;
        let pos = t.top() + row;
        if gutter != 0
            && !v.alternate()
            && let Some(b) = t.blocks.rows.iter().find(|b| b.prompt == pos)
        {
            s.put(
                screen_y,
                0,
                b.badge(),
                if b.exit.is_some_and(|x| x != 0) {
                    Style::Error
                } else {
                    Style::Key
                },
            );
        }
        let line = v.view(t.offset, row);
        for (x, g) in line.iter().take(l.cols - 1).enumerate() {
            if g.ch == '\0' {
                continue;
            }
            let mut paint = g.paint;
            if v.modes.reverse {
                paint.flags ^= vt::REVERSE
            }
            if g.link().is_some() {
                paint.flags |= vt::UNDERLINE
            }
            let selected = t
                .selection
                .is_some_and(|(a, b)| a <= (pos, x + usize::from(g.wide())) && (pos, x) <= b);
            let style = if selected {
                Style::Selected
            } else {
                Style::Terminal(paint)
            };
            if g.wide() {
                s.wide(screen_y, x + gutter, g.ch, style)
            } else {
                s.put(screen_y, x + gutter, g.ch, style)
            }
            for c in g.marks().chars() {
                s.mark(screen_y, x + gutter, c)
            }
        }
        if max > 0 {
            let style = if (a..a + b).contains(&row) {
                Style::Focus
            } else {
                Style::Menu
            };
            s.put(screen_y, l.cols - 1, ' ', style)
        }
    }
    if visible_grid(e).is_none() || e.caps.pixels().is_none() {
        super::term_images::blocks(t, (gutter, y + 1), s);
    }
    if p.focused {
        s.shape = Some(v.shape.min(6));
        s.cursor = v
            .cursor()
            .filter(|(row, x)| *row < h && *x < l.cols - 1 && t.offset == 0 && t.exit.is_none())
            .map(|(row, x)| (y + 1 + row, x + gutter))
    }
}

pub(super) fn activity(e: &Editor, l: Layout, s: &mut Screen, selected: usize) {
    let w = l.cols.saturating_sub(l.sidebar);
    let Some(t) = e.terminal.tab() else {
        s.clip(1, l.sidebar, w, " Terminal Activity", Style::Focus);
        s.clip(
            2,
            l.sidebar,
            w,
            " No open terminals. Press Enter to open one or Esc to return.",
            Style::Text,
        );
        return;
    };
    s.clip(1,l.sidebar,w," Terminal Activity    Enter shell    k interrupt    K terminate    c copy    e export    Esc close",Style::Focus);
    s.clip(
        2,
        l.sidebar,
        w,
        " Recent commands     UTC       Duration   Result   Peak memory",
        Style::ActiveNumber,
    );
    let n = l.view.height.saturating_sub(2);
    let start = selected.saturating_sub(n.saturating_sub(1));
    for (i, r) in t.runs().enumerate().skip(start).take(n) {
        let y = 3 + i - start;
        let style = if i == selected && !e.terminal.focused {
            Style::Selected
        } else {
            Style::Text
        };
        let line = format!(
            " {} #{}  {}  {:>9}  {:<8} {:>11}   {}",
            if t.job.as_ref().is_some_and(|j| j.id == r.id) {
                '●'
            } else {
                ' '
            },
            r.id,
            r.clock(),
            r.duration(),
            r.result,
            r.memory(),
            r.name
        );
        s.fill(y, l.sidebar, w, ' ', style);
        s.clip(y, l.sidebar, w, &line, style)
    }
    s.cursor = None
}
