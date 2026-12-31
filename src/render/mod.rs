//! Pure composition, shared geometry, and differential terminal output.
mod about;
mod folder;
mod folder_menu;
#[cfg(test)]
pub(crate) use folder_menu::original_menu_pixels;
mod glyphs;
mod graphics;
#[cfg(test)]
pub(crate) use graphics::original_wire;
pub mod gui;
mod help;
pub(crate) mod highlight;
mod image;
mod pager;
mod pages;
#[cfg(test)]
pub(crate) use pages::original_page_marks;
mod preview;
mod prose;
#[cfg(test)]
pub(crate) use prose::original_prose_rows;
mod screen;
mod search;
mod settings;
mod strips;
#[cfg(test)]
pub(crate) use strips::original_overlay;
mod table;
mod term_images;
mod terminal;
mod theme;
mod tiles;
pub(crate) mod transport;
mod tree;
use crate::{
    buffer::Pos,
    dialog::Dialog,
    editor::{Editor, Layout, hint_positions},
    width,
};
pub use highlight::Highlight;
pub use screen::{Cell, Screen, Style};

pub(crate) fn terminal_colors(e: &Editor) -> (u32, u32) {
    theme::Theme::resolve(e).terminal_colors()
}

pub fn draw(e: &Editor, s: &mut Screen) {
    draw_cached(e, s, &mut Highlight::default());
}

fn draw_cached(e: &Editor, s: &mut Screen, cache: &mut Highlight) -> Vec<tiles::Tile> {
    let tiles = draw_base(e, s, cache, false);
    if s.rows >= 4 && s.cols >= 8 && e.loading.is_none() && folder_menu::plan(e).is_none() {
        popups(e, s);
    }
    tiles
}
fn draw_base(
    e: &Editor,
    s: &mut Screen,
    cache: &mut Highlight,
    compose_fragments: bool,
) -> Vec<tiles::Tile> {
    let mut pictures = Vec::new();
    let l = e.layout();
    s.reset(l.rows, l.cols);
    s.rep = e.caps.rep;
    s.undercurl = e.caps.undercurl;
    // Hardware scrolling can move resident Kitty placements independently
    // of the strip cache. Only scroll the cell plane when it owns the view.
    s.can_scroll = e.caps.scroll && !e.graphics();
    s.theme = theme::Theme::resolve(e);
    if l.rows < 4 || l.cols < 8 {
        *cache = Highlight::default();
        s.string(0, 0, "Resize terminal", Style::Notice);
        return pictures;
    }
    chrome(e, l, s);
    if let Some((name, frame)) = &e.loading {
        *cache = Highlight::default();
        s.fill(l.rows - 1, 0, l.cols, ' ', Style::Hint);
        s.string(l.rows - 1, 1, "Esc Cancel", Style::HintKey);
        s.fill(l.rows - 2, 0, l.cols, ' ', Style::Status);
        let spinner = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'][frame % 10];
        s.clip(
            l.rows - 2,
            0,
            l.cols,
            &format!(" {spinner} Loading {name}…"),
            Style::Status,
        );
        terminal::draw(e, l, s);
        return pictures;
    }
    if e.panel.visible {
        *cache = Highlight::default();
        search::draw(e, l, s)
    } else if let Some(f) = &e.doc().folder {
        *cache = Highlight::default();
        pictures = tiles::Tiles::plan(e, f, l);
        // A standalone Screen has no compositor for partial images. Keep
        // the cell glyphs there. Terminal and window frames draw fragments
        // instead, with no fallback glyph bleeding through transparent ink.
        if !compose_fragments {
            pictures.retain(|t| t.complete());
        }
        folder::draw(e, l, s, f, &pictures);
    } else if let Some(view) = e.doc().vector.as_ref().filter(|v| v.visible) {
        *cache = Highlight::default();
        if graphics::Placement::active(e).is_none() && pages::strip(e).is_none() {
            if let Some(sheet) = e
                .doc()
                .pages()
                .filter(|p| p.width)
                .and_then(|p| p.sheet.as_ref())
            {
                image::draw_vector(s, l, &sheet.cells, view.mode, true);
                pages::cells(e, s)
            } else if let Some(image) = view.cell_image() {
                image::draw_vector(s, l, image, view.mode, false);
                pages::cells(e, s)
            } else {
                s.clip(
                    l.top,
                    l.left,
                    l.view.width,
                    "Rendering picture…",
                    Style::Notice,
                );
            }
        }
    } else if let Some(img) = &e.doc().image {
        let old = cache.picture.take();
        *cache = Highlight::default();
        if graphics::Placement::active(e).is_none() {
            cache.picture = image::draw_cached(s, l, img, e.doc().photo.as_deref(), old);
            if e.doc().image_drag.is_some() {
                pages::cells(e, s)
            }
        }
    } else if let Some(pg) = &e.doc().pager {
        *cache = Highlight::default();
        pager::draw(e, l, s, pg);
    } else if let Some(t) = &e.doc().table {
        *cache = Highlight::default();
        table::draw(e, l, s, t)
    } else if let Some(view) = e.prose_view() {
        *cache = Highlight::default();
        prose::guides(e, view, s);
    } else {
        draw_text(e, l, s, cache)
    }
    if let Some(bar) = e.vertical_bar(l) {
        s.scrollbar(bar)
    }
    tree::panel(s, e, l);
    if l.top == 2
        && !e.panel.visible
        && let Some(p) = e.doc().picture.as_deref()
    {
        s.fill(1, 0, l.cols, ' ', Style::Menu);
        for (x, name, action) in e.picture_bar() {
            let style = match action {
                crate::picture::Action::Pick(t) if t == p.tool => Style::Selected,
                crate::picture::Action::Swatch([r, g, b, _]) => {
                    let ink = if 299 * r as u32 + 587 * g as u32 + 114 * b as u32 > 128000 {
                        0
                    } else {
                        255
                    };
                    Style::Terminal(crate::vt::Paint {
                        underline: 0,
                        fg: u32::from_be_bytes([1, ink, ink, ink]),
                        bg: u32::from_be_bytes([1, r, g, b]),
                        flags: 0,
                    })
                }
                _ => Style::Menu,
            };
            s.string(1, x, &name, style)
        }
    }
    terminal::draw(e, l, s);
    pictures
}
// Screen::put never accepts a control character. This sentinel
// distinguishes untouched cells from opaque blanks in a popup.
const CLEAR: char = '\x01';
fn popup_sheet(e: &Editor, base: &Screen) -> Screen {
    let mut s = Screen::default();
    s.reset(base.rows, base.cols);
    s.cells.iter_mut().for_each(|c| c.ch = CLEAR);
    s.cursor = base.cursor;
    s.theme = base.theme;
    popups(e, &mut s);
    s
}
fn popups(e: &Editor, s: &mut Screen) {
    let graphics = e.graphical_ui();
    if let Some((name, frame)) = &e.loading {
        if graphics && s.rows >= 7 && s.cols >= 20 {
            let w = (width::cells(name).saturating_add(16))
                .clamp(28, 64)
                .min(s.cols - 2);
            let x = (s.cols - w) / 2;
            let y = (s.rows - 4) / 2;
            let spinner = ['|', '/', '-', '\\'][frame % 4];
            for row in y..y + 3 {
                s.fill(row, x, w, ' ', Style::Panel);
            }
            s.clip(
                y,
                x + 1,
                w - 2,
                &format!(" {spinner} Loading"),
                Style::Focus,
            );
            s.clip(y + 1, x + 2, w - 4, name, Style::Panel);
            s.clip(y + 2, x + 2, w - 4, "Esc Cancel", Style::HintKey);
            s.cursor = None;
        }
        return;
    }
    if let Some(t) = &e.explorer.modal {
        tree::modal(s, t, graphics)
    }
    if let Some(cp) = &e.completion
        && let Some(r) = e.completion_rect(cp)
    {
        for (i, word) in cp.words.iter().enumerate().skip(cp.top).take(r.h) {
            let selected = i == cp.selected;
            let style = if selected { Style::Focus } else { Style::Panel };
            let y = r.y + i - cp.top;
            s.fill(y, r.x, r.w, ' ', style);
            let prefix = s.theme.match_style(selected);
            s.styled(y, r.x + 1, r.w.saturating_sub(2), word, |k| {
                if k < cp.prefix { prefix } else { style }
            });
        }
    }
    if let Some(m) = &e.menu {
        draw_menu(s, m)
    }
    if let Some(p) = &e.picker {
        draw_picker(s, p, graphics)
    }
    if let Some(d) = &e.dialog {
        dialog(e, s, d)
    }
    if let Some(st) = &e.settings {
        settings::draw(s, st, e.issues.tools, &e.issues.versions)
    }
}

/// A clipped line and its character-indexed decorations. Display columns
/// are absolute so tabs have the same width on either side of a clipped
/// edge. The caller provides only the characters needed for this row.
struct TextRow<'a> {
    start: Pos,
    display: usize,
    window: std::ops::Range<usize>,
    tab: usize,
    markers: bool,
    selection: Option<(Pos, Pos)>,
    selected_eol: Option<bool>,
    brackets: Option<(Pos, Pos)>,
    tokens: &'a [crate::syntax::Run],
    spans: &'a [crate::formats::Span],
    base: usize,
    issues: &'a [crate::lint::Diagnostic],
    matches: Vec<std::ops::Range<usize>>,
    links: Vec<crate::link::Span>,
}

impl TextRow<'_> {
    fn draw(
        self,
        s: &mut Screen,
        y: usize,
        left: usize,
        chars: impl Iterator<Item = char>,
    ) -> (usize, bool) {
        let width = self.window.len();
        let (x, finished, protect) = self.expand(s, y, left, chars);
        // The logical slice may start with a continuation or end with a
        // wide head. Never let it consume the gutter or the next column
        // on the physical screen. Keep selection, links and diagnostics.
        if protect && y < s.rows && left < s.cols {
            let begin = y * s.cols + left;
            let row = &mut s.cells[begin..begin + width.min(s.cols - left)];
            let last = row.len().saturating_sub(1);
            for (i, cell) in row.iter_mut().enumerate() {
                if i == 0 && cell.ch == '\0' || i == last && width::char_width(cell.ch) == 2 {
                    cell.ch = ' ';
                    cell.marks = None;
                } else if width::invisible(cell.ch) {
                    cell.ch = '\u{fffd}';
                }
            }
        }
        (x, finished)
    }
    fn expand(
        self,
        s: &mut Screen,
        y: usize,
        left: usize,
        chars: impl Iterator<Item = char>,
    ) -> (usize, bool, bool) {
        let mut protect = false;
        let Self {
            start: Pos {
                line: i,
                col: start,
            },
            display: mut x,
            window,
            tab,
            markers,
            selection,
            selected_eol,
            brackets,
            mut tokens,
            mut spans,
            base,
            issues,
            matches,
            links,
        } = self;
        let (offset, max) = (window.start, window.end);
        let mut active_link = None;
        let mut mark_at = None;
        // Scanned URLs are already ordered. Explicit overlays can be
        // unsorted and overlap, with the first covering span winning.
        let links = if links.windows(2).all(|p| p[0].end <= p[1].start) {
            links
        } else {
            let mut edges: Vec<_> = links.iter().flat_map(|l| [l.start, l.end]).collect();
            edges.sort_unstable();
            edges.dedup();
            edges
                .windows(2)
                .filter_map(|pair| {
                    let (start, end) = (pair[0], pair[1]);
                    let l = links.iter().find(|l| l.start <= start && l.end >= end)?;
                    Some(crate::link::Span {
                        start,
                        end,
                        uri: l.uri.clone(),
                    })
                })
                .collect()
        };
        let mut links = links.into_iter().peekable();
        let mut matches = matches;
        if !matches.is_sorted_by_key(|m| m.start) {
            matches.sort_unstable_by_key(|m| m.start);
        }
        let mut matches = matches.into_iter().peekable();
        let mut finished = true;
        for (j, c) in chars.enumerate() {
            let a = width::advance(tab, x, c);
            if x >= max && a > 0 {
                finished = false;
                break;
            }
            if a == 0 {
                if let Some(col) = mark_at {
                    s.mark(y, col, c);
                }
                continue;
            }
            mark_at = None;
            if x + a <= offset {
                x += a;
                continue;
            }
            let p = Pos::new(i, start + j);
            while tokens.first().is_some_and(|run| run.end <= p.col) {
                tokens = &tokens[1..]
            }
            while spans.first().is_some_and(|run| run.end <= base + p.col) {
                spans = &spans[1..]
            }
            while matches.peek().is_some_and(|span| span.end <= p.col) {
                matches.next();
            }
            let style = if selection.is_some_and(|(a, b)| p >= a && p < b) {
                Style::Selected
            } else if matches.peek().is_some_and(|span| span.start <= p.col) {
                Style::Find
            } else if brackets.is_some_and(|(a, b)| p == a || p == b) {
                Style::Bracket
            } else if let Some(span) = spans.first()
                && span.start <= base + p.col
            {
                Style::Rich(span.style, span.color)
            } else {
                tokens
                    .first()
                    .map_or(Style::Text, |run| s.theme.syntax(run.token))
            };
            // Apply diagnostics last so a selection, find match, bracket
            // or syntax run keeps its own foreground and background.
            let severity = crate::editor::covering(issues, p.col);
            let theme = s.theme;
            let tint = |style| match severity {
                Some(level) => Style::Issue(level, theme.paint(style)),
                None => style,
            };
            let is_selected = style == Style::Selected;
            let style = tint(style);
            let screen_x = left + x.saturating_sub(offset);
            if c == '\t' {
                let len = (x + a).min(max).saturating_sub(x.max(offset));
                s.fill(y, screen_x, len, ' ', style);
                if markers && x >= offset {
                    s.put(
                        y,
                        screen_x,
                        '→',
                        if is_selected {
                            style
                        } else {
                            tint(Style::Marker)
                        },
                    )
                }
            } else if c.is_control() {
                if x >= offset {
                    s.put(y, screen_x, '^', style)
                }
                if x + 1 >= offset && x + 1 < max {
                    s.put(y, left + x + 1 - offset, width::caret(c), style)
                }
            } else if max > offset {
                if x < offset {
                    protect = true;
                    s.put(y, screen_x, ' ', style);
                    if y < s.rows && screen_x < s.cols {
                        s.cells[y * s.cols + screen_x].ch = '\0';
                    }
                } else if x + a > max {
                    protect = true;
                    s.put(y, screen_x, c, style)
                } else if a == 2 {
                    s.wide(y, screen_x, c, style)
                } else if width::combining(c) {
                    s.put(y, screen_x, ' ', style);
                    s.mark(y, screen_x, c)
                } else if c == ' ' && markers {
                    s.put(y, screen_x, '·', style)
                } else {
                    protect |= width::invisible(c);
                    s.put(y, screen_x, c, style)
                }
                if x >= offset {
                    mark_at = Some(screen_x);
                }
            }
            if let Some((to, _)) = active_link
                && p.col >= to
            {
                active_link = None
            }
            if active_link.is_none() {
                while let Some(link) = links.next_if(|u| u.start <= p.col) {
                    if link.end > p.col {
                        active_link = Some((link.end, s.register(link.uri)));
                        break;
                    }
                }
            }
            if let Some((_, index)) = active_link {
                s.link_cells(y, screen_x, (x + a).min(max) - x.max(offset), index)
            }
            x += a;
        }
        if finished && (offset..max).contains(&x) && selected_eol == Some(true) {
            s.put(y, left + x - offset, ' ', Style::Selected);
        }
        (x, finished, protect)
    }
}

fn draw_text(e: &Editor, l: Layout, s: &mut Screen, cache: &mut Highlight) {
    let d = e.doc();
    let v = l.view;
    let rows = e.text_row_count(l);
    let mut extra = Screen::default();
    if rows > v.height {
        extra.cells = std::mem::take(&mut s.extra);
        extra.reset(rows - v.height, s.cols);
        extra.theme = s.theme;
    }
    let mut row = d.top;
    if !v.wrap
        && e.dialog.is_none()
        && e.menu.is_none()
        && e.settings.is_none()
        && e.picker.is_none()
        && e.explorer.modal.is_none()
    {
        s.scroll = Some(screen::Scroll {
            top: l.top,
            height: v.height,
            pos: d.top.line,
            doc: d.id,
            left: d.left,
            width: v.width,
        })
    }
    let mut widest = 0;
    let selection = d.selection();
    let find = e.dialog.as_ref().and_then(|d| d.live_find.as_ref());
    let markers = e.config.whitespace && d.reader.is_none();
    let brackets = if d.reader.is_none() {
        d.buffer.brackets(d.cursor)
    } else {
        None
    };
    let cursor_row = d.row_at(d.cursor, v);
    cache.begin(
        if let Some(r) = &d.reader {
            if r.show_listing || r.kind == crate::formats::Kind::Zip {
                crate::syntax::Lang::Archive
            } else {
                crate::syntax::Lang::Plain
            }
        } else {
            crate::syntax::Lang::path(d.syntax_path())
        },
        &d.buffer,
        row.line,
        rows,
    );
    for j in 0..rows {
        let (s, y) = if j < v.height {
            (&mut *s, l.top + j)
        } else {
            (&mut extra, j - v.height)
        };
        let i = row.line;
        if i >= d.buffer.lines() {
            break;
        }
        let (start, end) = d.row_bounds(row, v);
        let issues = e.issues.at_line(i);
        let offset = d.row_x(row, v);
        if l.gutter > 0 && row.segment == 0 {
            let style = if i == d.cursor.line {
                Style::ActiveNumber
            } else if let Some(level) = issues.iter().map(|d| d.severity).min() {
                Style::GutterIssue(level)
            } else {
                Style::Gutter
            };
            let label = format!("{:>w$} ", i + 1, w = l.gutter - 1);
            s.string(y, l.sidebar, &label, style);
            if d.bookmarks.contains(&crate::document::Place {
                line: i,
                ..d.reading_position()
            }) {
                s.put(y, l.sidebar, '◆', Style::Key)
            }
        }
        let (start, x) = if !v.wrap && d.buffer.simple() {
            (offset.min(end), offset.min(end))
        } else if !v.wrap && offset >= 1024 && end >= 1024 {
            let col = d.column(i, offset, v.tab).saturating_sub(1);
            (col, d.display(Pos::new(i, col), v.tab))
        } else {
            (start, if v.wrap { offset } else { 0 })
        };
        let info = d.formatted_line(i);
        let pad = info.map_or(0, |line| usize::from(line.pad));
        let left = l.left + pad;
        let max = offset + v.width.saturating_sub(pad);
        if info.is_some_and(|line| line.rule) {
            s.fill(y, l.left, v.width, '─', Style::Gutter);
        }
        let links = crate::link::window(&d.buffer, i, start, end.min(start + v.width + 128));
        let matches = find.map_or_else(Vec::new, |p| {
            p.visible_spans(
                &d.buffer,
                i,
                start,
                end.min(start + v.width + offset.saturating_sub(x) + 128),
            )
        });
        // Reuse the resolved logical row independently of the mutable
        // composition surface. Selection, links with frame-local IDs and
        // transient decorations must not end up in the cached cells.
        let reusable = row.segment == 0
            && d.buffer.len(i) <= crate::syntax::LINE_LIMIT
            && d.reader.is_none()
            && rows.saturating_mul(v.width) <= 65536
            && left + v.width <= s.cols
            && y < s.rows
            && selection.is_none_or(|(a, b)| i < a.line || i > b.line)
            && brackets.is_none_or(|(a, b)| i != a.line && i != b.line)
            && issues.is_empty()
            && links.is_empty()
            && matches.is_empty();
        let key = highlight::View {
            theme: s.theme,
            view: v,
            left: offset,
            end,
            markers,
        };
        let begin = y * s.cols + left;
        // Advance the lexer first. A changed source or incoming state
        // invalidates its rendered row, including after an earlier edit.
        if reusable {
            cache.line(&d.buffer, i);
        }
        let (x, finished) =
            if reusable && let Some(hit) = cache.painted(i).filter(|hit| hit.view == key) {
                s.cells[begin..begin + v.width].clone_from_slice(&hit.cells);
                hit.extent
            } else {
                let mut spans = d
                    .reader
                    .as_ref()
                    .filter(|r| !r.show_listing)
                    .map_or(&[][..], |r| r.view().spans.as_slice());
                let base = if let Some(line) = info {
                    line.start as usize
                } else if spans.is_empty() {
                    0
                } else {
                    d.buffer.offset(Pos::start(i))
                };
                spans = &spans[spans.partition_point(|run| run.end <= base + start)..];
                let line = TextRow {
                    start: Pos::new(i, start),
                    display: x,
                    window: offset..max,
                    tab: v.tab,
                    markers,
                    selection,
                    brackets,
                    tokens: cache.line(&d.buffer, i),
                    spans,
                    base,
                    issues,
                    matches,
                    links,
                    selected_eol: (end == d.buffer.len(i) && !info.is_some_and(|line| line.rule))
                        .then(|| selection.is_some_and(|(a, b)| i >= a.line && i < b.line)),
                };
                let extent = line.draw(
                    s,
                    y,
                    left,
                    d.buffer.chars_from(Pos::new(i, start)).take(end - start),
                );
                if reusable {
                    cache.remember_row(i, key, &s.cells[begin..begin + v.width], extent);
                }
                extent
            };
        if !finished && l.hbar {
            // Only the horizontal thumb needs the tail. Bound scanning on a
            // pathological single line and use character count as an estimate.
            widest = widest.max(if end > 8192 {
                end.max(max + 1)
            } else {
                d.display(Pos::new(i, end), v.tab)
            });
        } else {
            widest = widest.max(x)
        }
        if row == cursor_row
            && (d.reader.is_none()
                || (info.is_some() && d.anchor.is_some())
                || d.pdf_text() && d.anchor.is_some() && !d.pdf_all())
        {
            let col = d.display(d.cursor, v.tab);
            if (offset..max).contains(&col) {
                s.cursor = Some((y, left + col - offset));
            }
        }
        let next = d.step_row(row, 1, v);
        if row == next {
            break;
        }
        row = next;
    }
    if rows > v.height {
        s.extra = extra.cells;
    }
    s.overwrite = d.overwrite;
    if l.hbar {
        s.fill(
            l.terminal_top.saturating_sub(1),
            l.left,
            l.body_width(),
            '─',
            Style::Scroll,
        );
        if let Some(bar) = e.horizontal_bar(l, Some(widest)) {
            s.scrollbar(bar)
        }
    }
}

fn chrome(e: &Editor, l: Layout, s: &mut Screen) {
    let d = e.doc();
    s.fill(0, 0, l.cols, ' ', Style::Menu);
    let focused = e.menu.as_ref().and_then(|m| m.bar);
    for (i, x, name) in crate::menu::slots(e.menu_count()) {
        let style = if focused == Some(i) {
            Style::MenuActive
        } else {
            Style::Menu
        };
        if focused == Some(i) {
            s.fill(0, x - 1, name.len() + 2, ' ', style);
        }
        let marker = focused.and_then(|_| {
            name.to_ascii_lowercase()
                .find(crate::menu::ACCELS.as_bytes()[i] as char)
        });
        let underlined = mnemonic_style(s, style);
        s.styled(0, x, name.len(), name, |index| {
            if Some(index) == marker {
                underlined
            } else {
                style
            }
        });
    }
    let status_y = l.rows - 2;
    s.fill(status_y, 0, l.cols, ' ', Style::Status);
    let (left, first, right) = e.status_bar();
    let rx = l.cols.saturating_sub(width::cells(&right));
    s.clip(status_y, 0, rx, &left, Style::Status);
    if let Some(path) = d.path.as_ref()
        && let Some(uri) = crate::link::file_uri(path)
    {
        let n = width::cells(&d.name()).min(rx.saturating_sub(first));
        let id = s.register(uri);
        s.link_cells(status_y, first, n, id)
    }
    let start = width::cells(&left) + 2;
    let room = rx.saturating_sub(start + 2);
    let problem = if e.terminal.focused {
        None
    } else {
        e.issues.at(d.cursor).map(|d| d.describe())
    };
    let link_hint = e
        .hover_url
        .as_ref()
        .map(|url| format!("Ctrl+Click to open {url}"));
    let message = e
        .naming()
        .map(|field| field.status())
        .or(link_hint.as_deref().or(problem.as_deref()))
        .unwrap_or_else(|| e.status_message());
    if room > 1 && width::cells(message) > room {
        let shown = width::take_cells(message, room - 1);
        s.string(status_y, start, shown, Style::Notice);
        s.put(status_y, start + width::cells(shown), '…', Style::Notice);
    } else {
        s.clip(status_y, start, room, message, Style::Notice);
    }
    s.string(status_y, rx, &right, Style::Status);
    for (x, key, label) in hint_positions(e) {
        s.string(l.rows - 1, x, &key, Style::HintKey);
        s.string(l.rows - 1, x + width::cells(&key) + 1, &label, Style::Hint);
    }
}

fn dialog(e: &Editor, s: &mut Screen, d: &Dialog) {
    let r = d.rect(s.rows, s.cols);
    s.panel(r, &d.title);
    s.cursor = None;
    s.overwrite = false;
    if r.w < 5 || r.h < 3 {
        return;
    }
    let mut y = r.y + 1;
    let x = r.x + 2;
    let w = r.w - 4;
    if let crate::dialog::Kind::Help(top) = d.kind {
        help::draw(s, r, d.card(r, top), &e.config.terminal_key.label(false));
    }
    if let Some(frame) = d.about_frame(s.rows) {
        about::draw(s, y, x, w, frame);
        y += crate::dialog::ABOUT_HEIGHT;
    }
    for msg in d.message.lines() {
        if y >= r.y + r.h - 2 {
            break;
        }
        let pad = if matches!(d.kind, crate::dialog::Kind::About(_)) {
            w.saturating_sub(width::cells(msg)) / 2
        } else {
            0
        };
        s.clip(y, x + pad, w - pad, msg, Style::Panel);
        y += 1;
    }
    if !d.fields.is_empty() {
        y += 1
    }
    for (i, field) in d.fields.iter().enumerate() {
        let (line, col) = field.line_col();
        let first = (line + 1).saturating_sub(field.height());
        let label = width::cells(&field.label) + 1;
        let fw = w.saturating_sub(label);
        let fx = x + label;
        let focused = d.focus == i;
        s.clip(y, x, w, &field.label, Style::Panel);
        for (j, text) in field.text.split('\n').enumerate().skip(first).take(3) {
            if y >= r.y + r.h - 1 {
                break;
            }
            let style = if focused { Style::Input } else { Style::Field };
            s.fill(y, fx, fw, ' ', style);
            let mut off = 0;
            if focused && j == line {
                let (o, cx) = width::input_window(text, col, fw);
                off = crate::buffer::byte_at(text, o);
                s.cursor = Some((y, fx + cx));
            }
            s.clip(y, fx, fw, &text[off..], style);
            y += 1;
        }
    }
    for (i, (label, on)) in d.checks.iter().enumerate() {
        let style = if d.focus == d.fields.len() + i {
            Style::Focus
        } else {
            Style::Panel
        };
        s.clip(
            y,
            x,
            w,
            &format!("[{}] {label}", if *on { 'x' } else { ' ' }),
            style,
        );
        y += 1;
    }
    for (i, (choice, control)) in d.choices.iter().zip(d.choice_controls(r)).enumerate() {
        if let Some(section) = choice.section {
            s.clip(control.y - 1, x, w, section, Style::Title);
        }
        let focused = d.focused_choice() == Some(i);
        let style = if focused { Style::Focus } else { Style::Panel };
        s.fill(control.y, x, w, ' ', style);
        s.clip(
            control.y,
            x,
            control.x.saturating_sub(x + 1),
            choice.label,
            style,
        );
        if control.w >= 4 {
            s.put(control.y, control.x, '‹', style);
            s.clip(
                control.y,
                control.x + 2,
                control.w - 4,
                choice.value(),
                style,
            );
            s.put(control.y, control.x + control.w - 1, '›', style);
        }
    }
    if !d.note.is_empty() {
        s.clip(r.y + r.h - 3, x, w, &d.note, Style::Error)
    } else if let Some(i) = d.focused_choice() {
        s.clip(r.y + r.h - 3, x, w, d.choices[i].hint, Style::Dim)
    }
    for (i, (area, label)) in d
        .button_positions(r)
        .into_iter()
        .zip(&d.buttons)
        .enumerate()
    {
        let style = if i + d.buttons_start() == d.focus {
            Style::Focus
        } else {
            Style::Button
        };
        if area.w != 0 {
            let pad = if area.w > 4 { 2 } else { 0 };
            s.fill(area.y, area.x, area.w, ' ', style);
            s.clip(area.y, area.x + pad, area.w - 2 * pad, label, style);
        }
    }
}

#[derive(Default)]
pub struct Renderer {
    screen: Screen,
    previous: Screen,
    pub(crate) highlight: Highlight,
    valid: bool,
    motion: bool,
    refocused: bool,
    pointer: Option<String>,
    cursor_color: Option<[u8; 3]>,
    pixel_requested: bool,
    sprites: graphics::Sprites,
    tools: Option<graphics::Tools>,
    draft: Option<u64>,
    brush: Option<crate::picture::retouch::Live>,
    strips: strips::Strips,
    underlay: Vec<Cell>,
    tiles: tiles::Tiles,
    term_images: term_images::Overlay,
    folder_menu: folder_menu::Popup,
    preview: preview::Overlay,
    pages: pages::Overlay,
    placement: Option<graphics::Placement>,
    pub(crate) graphics_stats: transport::Stats,
    out: String,
}
impl Renderer {
    pub(crate) fn needs_glyphs(&self) -> bool {
        self.strips.missing
    }
    pub fn teardown(&self) -> &'static str {
        if self.strips.active()
            || self.tiles.kitty()
            || self.term_images.kitty()
            || self.folder_menu.kitty()
            || self.preview.kitty()
            || self.pages.active()
            || self.placement.is_some_and(graphics::Placement::kitty)
        {
            graphics::DELETE
        } else {
            ""
        }
    }
    pub fn invalidate(&mut self) {
        self.strips.painter = Default::default();
        self.valid = false
    }
    pub(crate) fn refocus(&mut self) {
        self.invalidate();
        self.refocused = true;
    }
    pub fn frame(&mut self, editor: &Editor) -> &str {
        self.plan(editor, None, false);
        &self.out
    }
    pub(crate) fn write_frame(
        &mut self,
        editor: &Editor,
        out: &mut impl std::io::Write,
        local: Option<&mut dyn transport::Local>,
    ) -> std::io::Result<usize> {
        let bodies = self.plan(editor, local, true);
        let result =
            transport::write_frame(self.out.as_bytes(), bodies, &mut self.graphics_stats, out);
        if let Ok(n) = result {
            self.graphics_stats.wire += (n - self.out.len()) as u64;
        }
        // No subsequent repaint is guaranteed on an idle connection.
        self.release_large_frame();
        result
    }
    fn release_large_frame(&mut self) {
        if self.out.capacity() > 512 * 1024 {
            self.out = String::new();
        }
    }
    fn plan<'a>(
        &mut self,
        editor: &'a Editor,
        local: Option<&mut dyn transport::Local>,
        stream: bool,
    ) -> Vec<transport::Inline<'a>> {
        self.release_large_frame();
        let mut bodies = Vec::new();
        let popup = folder_menu::plan(editor);
        let pictures = draw_base(editor, &mut self.screen, &mut self.highlight, true);
        // Keep the normal cell fallback even with a menu open, but never
        // rasterise the menu into a document row (especially a zoomed one).
        // Retain no document cells here outside a graphical popup.
        let overlay = editor.graphics()
            && popup.is_none()
            && (editor.has_modal() || editor.menu.as_ref().is_some_and(|m| m.open));
        let needed = if overlay { self.screen.cells.len() } else { 0 };
        if screen::oversized(self.underlay.capacity(), needed) {
            self.underlay = Vec::new();
        }
        if overlay {
            self.underlay.clone_from(&self.screen.cells);
        } else {
            self.underlay.clear();
        }
        if popup.is_none()
            && self.screen.rows >= 4
            && self.screen.cols >= 8
            && editor.loading.is_none()
        {
            popups(editor, &mut self.screen);
        }
        // ED 2 can evict terminal images as well as cells. Decide before
        // planning any reuse, including a resize or a late colour reply.
        self.valid &= self.screen.can_diff(&self.previous);
        let look = preview::plan(editor);
        if self.folder_menu.clear(popup) || self.preview.clear(look) {
            self.valid = false;
        }
        let next = graphics::Placement::active(editor);
        let doc = editor.doc();
        crate::picture::retouch::Live::sync(
            &mut self.brush,
            doc.id,
            doc.image
                .as_deref()
                .zip(doc.picture.as_deref())
                .filter(|_| next.is_some()),
        );
        let brush = self.brush.as_ref();
        let tools = graphics::Tools::active(editor, next);
        let reset = !self.valid || self.tools.is_some_and(|t| t.clear(tools));
        let swap = self
            .placement
            .zip(next)
            .filter(|&(old, new)| !reset && new.swap_from(old));
        let changed = reset || next != self.placement && swap.is_none();
        if changed && self.placement.is_some() {
            self.valid = false;
        }
        if self.tiles.clear_required(&pictures) {
            self.valid = false
        } else if self.valid {
            self.tiles
                .prepare(&pictures, &self.screen, &mut self.previous);
        }
        let wiped = !self.valid;
        let panel = self
            .term_images
            .prepare(editor, &mut self.screen, &mut self.previous, wiped);
        self.screen
            .emit(self.valid.then_some(&self.previous), &mut self.out);
        let mut tx = transport::Transport {
            local,
            zlib: editor.caps.kitty_zlib(),
            mode: "sixel",
            stats: self.graphics_stats,
        };
        if let Some((old, new)) = swap {
            const END: &str = "\x1b[?2026l";
            self.out.truncate(self.out.len() - END.len());
            new.swap(Some(old), &mut self.out);
            self.out.push_str(END);
        } else if changed && (self.placement.is_some() || next.is_some()) {
            const END: &str = "\x1b[?2026l";
            self.out.truncate(self.out.len() - END.len());
            if self.placement.is_some_and(graphics::Placement::kitty) {
                self.out.push_str(graphics::DELETE)
            }
            if let (Some(p), Some((img, packed))) = (next, editor.overlay_raster()) {
                let start = self.out.len();
                p.draw(
                    (img, packed),
                    editor,
                    brush,
                    &mut tx,
                    &mut self.out,
                    stream.then_some(&mut bodies),
                );
                tx.record(self.out.len() - start);
            }
            self.out.push_str(END);
        }
        let before_tiles = self.out.len();
        if !pictures.is_empty() || !self.tiles.is_empty() {
            self.out.truncate(self.out.len() - "\x1b[?2026l".len());
            self.tiles.draw(
                editor,
                pictures,
                wiped,
                &mut self.strips,
                &mut tx,
                &mut self.out,
            );
            self.out.push_str("\x1b[?2026l")
        }
        // Either a tile or a cell can overwrite a Sixel popup, including
        // the part extending beyond the final row of tiles.
        if wiped
            || self.folder_menu.sixel()
                && (self.out.len() != before_tiles
                    || popup.is_some_and(|p| self.screen.changed(&self.previous, p.rect)))
        {
            self.folder_menu.invalidate();
        }
        self.preview
            .draw(editor, look, wiped, &mut tx, &mut self.out);
        self.sprites
            .update(editor, next, changed, brush, &mut tx, &mut self.out);
        let draft = editor.doc().picture.as_deref().filter(|p| {
            (p.draft.is_some() || brush.is_some())
                && p.text.as_ref().is_none_or(|f| !f.text.is_empty())
                && next.is_some_and(graphics::Placement::kitty)
        });
        let overlay = draft.map(|p| p.overlay);
        if (changed || self.draft != overlay) && (overlay.is_some() || self.draft.is_some()) {
            self.out.truncate(self.out.len() - "\x1b[?2026l".len());
            if self.draft.is_some() && !changed {
                self.out.push_str("\x1b_Ga=d,d=I,i=99970,q=2\x1b\\")
            }
            if let (Some(placement), Some(img), Some(p)) = (next, &editor.doc().image, draft) {
                placement.preview(img, p, brush, &mut tx, &mut self.out)
            }
            self.draft = overlay;
            self.out.push_str("\x1b[?2026l")
        }
        if changed || self.tools != tools {
            self.out.truncate(self.out.len() - "\x1b[?2026l".len());
            if let Some(t) = tools {
                t.draw(editor, self.tools, changed, &mut tx, &mut self.out)
            } else if self.tools.is_some() && !changed {
                self.out.push_str("\x1b_Ga=d,d=I,q=2,i=99998\x1b\\")
            }
            self.tools = tools;
            self.out.push_str("\x1b[?2026l")
        }
        self.pages.draw(editor, next, wiped, &mut tx, &mut self.out);
        self.strips.render(
            editor,
            &self.screen,
            &self.underlay,
            wiped,
            &mut tx,
            &mut self.out,
        );
        self.folder_menu.draw(
            editor,
            popup,
            &self.screen,
            &mut self.strips,
            &mut tx,
            &mut self.out,
        );
        self.term_images
            .draw(editor, panel, wiped, &mut tx, &mut self.out);
        self.graphics_stats = tx.stats;
        // Reports already queued before the DECRQM reply still have the old
        // units. Only Caps::receive changes the coordinate decoder.
        let edit = editor.picture_mouse_active();
        let pointer = editor
            .doc()
            .picture
            .as_ref()
            .filter(|_| edit)
            .map(|p| p.pointer_shape)
            .filter(|s| *s != "default");
        let pointer = pointer.or_else(|| {
            let p = editor.doc().pages()?;
            let can_pan =
                p.width || editor.doc().vector.as_ref()?.zoom != crate::vector::view::Zoom::Fit;
            if editor.menu.is_some() || editor.dialog.is_some() {
                None
            } else {
                p.pointer(can_pan)
            }
        });
        let pointer = editor
            .table_pointer()
            .or(pointer)
            .or_else(|| editor.surface_pointer());
        let pointer = if editor.loading.is_some() || editor.picture_busy {
            Some("wait")
        } else if editor.hint_hover || editor.hover_url.is_some() {
            Some("pointer")
        } else {
            pointer
        };
        let grid = terminal::visible_grid(editor);
        let pointer = if let Some((tab, left, top)) = grid
            && let Some((x, y)) = editor.terminal.pointer
            && (left..left + tab.vt.cols()).contains(&x)
            && (top..top + tab.vt.rows()).contains(&y)
        {
            tab.vt.pointer()
        } else {
            pointer
        };
        if self.pointer.as_deref() != pointer {
            self.pointer = pointer.map(str::to_owned);
            self.out.push_str("\x1b]22;");
            self.out.push_str(pointer.unwrap_or("default"));
            self.out.push('\x07');
        }
        let cursor = grid
            .filter(|(t, _, _)| editor.terminal.focused && t.exit.is_none())
            .and_then(|(t, _, _)| t.vt.cursor_color())
            .unwrap_or_else(|| self.screen.theme.cursor());
        if self.cursor_color != Some(cursor) {
            use std::fmt::Write;
            let [r, g, b] = cursor;
            let _ = write!(self.out, "\x1b]12;rgb:{r:02x}/{g:02x}/{b:02x}\x07");
            self.cursor_color = Some(cursor);
        }
        let pixels = editor.wants_pixel_mouse();
        // A multiplexer can restore another pane's input modes on focus.
        // Reassert just the modes we own. Enabling focus events again can
        // produce another focus-in, and the keyboard protocol uses a stack.
        let refocused = std::mem::take(&mut self.refocused);
        if refocused {
            self.out.push_str("\x1b[?2004h");
        }
        if pixels != self.pixel_requested || refocused && editor.caps.pixel_mode.is_some() {
            self.pixel_requested = pixels;
            // Kitty and Ghostty keep one coordinate encoding. Resetting
            // 1016 alone falls back to the three-byte X10 payload. Restore
            // SGR cells before querying the new mode, as Cmedit.Ansi does.
            self.out.push_str(if pixels {
                "\x1b[?1016h\x1b[?1016$p"
            } else {
                "\x1b[?1016l\x1b[?1006h\x1b[?1016$p"
            })
        } else if refocused && !editor.caps.reports_pixels() {
            self.out.push_str("\x1b[?1006h");
        }
        let motion = editor.caps.scroll
            || editor.terminal.visible
            || edit
            || (editor.doc().image.is_some()
                || editor.doc().showing_vector()
                || editor.config.folder_git && editor.doc().folder.is_some())
                && editor.caps.pixels().is_some();
        if self.motion != motion || refocused {
            self.motion = motion;
            self.out.push_str(if self.motion {
                "\x1b[?1003h"
            } else {
                "\x1b[?1003l\x1b[?1002h"
            })
        }
        self.placement = next;
        std::mem::swap(&mut self.screen, &mut self.previous);
        // This spare may not be reset again on an idle connection.
        if screen::oversized(self.screen.cells.capacity(), self.previous.cells.len()) {
            self.screen = Screen::default();
        }
        self.valid = true;
        bodies
    }
}

fn mnemonic_style(s: &Screen, style: Style) -> Style {
    let mut paint = s.theme.paint(style);
    paint.flags |= crate::vt::UNDERLINE;
    Style::Terminal(paint)
}

fn draw_menu(s: &mut Screen, m: &crate::menu::Menu) {
    s.cursor = None;
    if !m.open {
        return;
    }
    let (r, first) = m.rect(s.rows, s.cols);
    s.panel(r, "");
    if r.w < 5 || r.h < 3 {
        return;
    }
    if first > 0 {
        s.put(r.y, r.x + r.w - 3, '▲', Style::Border)
    }
    if first + r.h - 2 < m.items.len() {
        s.put(r.y + r.h - 1, r.x + r.w - 3, '▼', Style::Border)
    }
    for (i, item) in m.items.iter().enumerate().skip(first).take(r.h - 2) {
        let y = r.y + 1 + i - first;
        if !item.selectable() {
            s.fill(y, r.x + 1, r.w - 2, '─', Style::MenuAccel);
            s.put(y, r.x, '├', Style::Border);
            s.put(y, r.x + r.w - 1, '┤', Style::Border);
            continue;
        }
        let selected = i == m.selected;
        let style = if selected {
            Style::MenuSelected
        } else {
            Style::MenuItem
        };
        s.fill(y, r.x + 1, r.w - 2, ' ', style);
        let w = item.hint_width(r.w);
        let room = r.w - 4 - w - usize::from(w != 0);
        let short = width::cells(&item.label) > room;
        let label = if short {
            width::take_cells(&item.label, room - 1)
        } else {
            &item.label
        };
        let underlined = mnemonic_style(s, style);
        s.styled(y, r.x + 2, room, label, |i| {
            if item.mnemonic.is_some() && i == item.mnemonic_at {
                underlined
            } else {
                style
            }
        });
        if short {
            s.put(y, r.x + 2 + width::cells(label), '…', style);
        }
        if w != 0 {
            s.string(
                y,
                r.x + r.w - 2 - w,
                &item.hint,
                if selected { style } else { Style::MenuAccel },
            );
        }
    }
}

fn draw_picker(s: &mut Screen, p: &crate::picker::Picker, graphics: bool) {
    let (r, first) = p.rect(s.rows, s.cols);
    s.cursor = None;
    if r.h < 5 || r.w < 6 {
        return;
    }
    if let Some(name) = &p.definition {
        s.panel(r, &format!("Go to Definition — {name}"))
    } else {
        s.panel(r, p.title());
    }
    let x = r.x + 2;
    let w = r.w - 4;
    s.fill(r.y + 1, x, w, ' ', Style::Input);
    let (off, col) = width::input_window(&p.field.text, p.field.cursor, w);
    s.clip(
        r.y + 1,
        x,
        w,
        &p.field.text[crate::buffer::byte_at(&p.field.text, off)..],
        Style::Input,
    );
    s.cursor = Some((r.y + 1, x + col));
    if p.ranked.is_empty() {
        let msg = if p.walking {
            "Scanning…"
        } else if p.command_mode() {
            "No matching commands"
        } else if p.switching {
            "No matching documents"
        } else if p.definition.is_some() {
            "No definitions found"
        } else {
            "No matching files"
        };
        s.clip(r.y + 2, x, w, msg, Style::Panel)
    }
    for (j, &(_, i)) in p.ranked.iter().enumerate().skip(first).take(r.h - 4) {
        let entry = &p.choices()[i];
        let style = if p.selected == j {
            Style::Focus
        } else {
            Style::Panel
        };
        let y = r.y + 2 + j - first;
        s.fill(y, x, w, ' ', style);
        let (x, w) = if graphics && w >= 8 && !p.command_mode() {
            use crate::{icons::Icon, picker::Choice};
            let kind = match &entry.choice {
                Choice::File(path) => Icon::for_path(path, false),
                Choice::Definition(hit) => Icon::for_path(&hit.path, false),
                Choice::Command(_) => Icon::for_path(entry.label.as_ref(), false),
            };
            s.file_icon(y, x, kind);
            (x + 2, w - 2)
        } else {
            (x, w)
        };
        if let crate::picker::Choice::Definition(hit) = &entry.choice
            && p.field.text.trim().is_empty()
            && w >= 24
        {
            let (location, snippet) = entry.label.split_at(hit.location_bytes);
            let path_w = (w * 2 / 5).clamp(16, 44);
            if width::cells(location) > path_w {
                s.put(y, x, '…', style);
                s.clip(
                    y,
                    x + 1,
                    path_w - 1,
                    width::suffix(location, path_w - 1),
                    style,
                );
            } else {
                s.clip(y, x, path_w, location, style);
            }
            s.put(y, x + path_w + 1, '│', style);
            s.clip(
                y,
                x + path_w + 3,
                w - path_w - 3,
                snippet.trim_start(),
                style,
            );
            continue;
        }
        let mut marks = p.positions(i).into_iter().peekable();
        let emph = s.theme.match_style(p.selected == j);
        s.styled(y, x, w, &entry.label, |k| {
            if marks.next_if_eq(&k).is_some() {
                emph
            } else {
                style
            }
        });
    }
    let results = if p.total == 1 {
        "1 result".into()
    } else {
        format!("{} results", p.total)
    };
    let state = if p.switching {
        format!("{} documents", p.total)
    } else if p.command_mode() {
        format!("{} command{}", p.total, if p.total == 1 { "" } else { "s" })
    } else if p.walking {
        format!("{results} · searching…")
    } else if p.truncated {
        format!(
            "{} match{} · partial scan",
            p.total,
            if p.total == 1 { "" } else { "es" }
        )
    } else {
        results
    };
    let what = if p.command_mode() { "run" } else { "open" };
    let status = format!("{state}   ↑↓ move   ↵ {what}   Esc cancel");
    s.clip(r.y + r.h - 2, x, w, &status, Style::Border);
}

#[test]
fn large_sixel_uses_bounded_writes_with_identical_palette_and_pixels() {
    #[derive(Default)]
    struct Sink {
        largest: usize,
        bytes: Vec<u8>,
    }
    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.largest = self.largest.max(b.len());
            let n = b.len().min(231);
            self.bytes.extend_from_slice(&b[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut e = Editor::new(42, 103, Default::default());
    e.caps.receive("[?62;4;22c");
    e.caps.receive("[6;16;8t");
    let mut img = strips::empty(1301, 861);
    for (i, p) in img.pixels.iter_mut().enumerate() {
        *p = (i as u32).wrapping_mul(0x9e3779b9).to_le_bytes();
    }
    e.doc_mut().load_frames(vec![(img, 0)]);
    let (mut buffered, mut streamed) = (Renderer::default(), Renderer::default());
    for key in [crate::input::Key::Unknown, crate::input::Key::Char('+')] {
        e.update(key);
        let frame = buffered.frame(&e);
        assert!(frame.contains("\x1bP0;1;0q") && frame.len() > 256 * 1024);
        let mut out = Sink::default();
        let sent = streamed.write_frame(&e, &mut out, None).unwrap();
        assert!(out.largest <= 128 * 1024);
        assert!(out.bytes == frame.as_bytes());
        assert_eq!(sent, frame.len());
        assert!(streamed.out.len() < 16384);
        let (a, b) = (buffered.graphics_stats, streamed.graphics_stats);
        assert_eq!(
            (a.wire, a.placements, a.mode),
            (b.wire, b.placements, b.mode)
        );
    }
}

#[test]
fn streaming_gif_preserves_all_frame_boundaries_and_placement_commands() {
    for native in [false, true] {
        for zlib in [false, true] {
            let mut e = Editor::new(24, 80, Default::default());
            e.caps.receive("_Gi=31;OK");
            e.caps.receive("[6;16;8t");
            if native {
                e.caps.receive("P>|kitty(0.39.1)");
            }
            if zlib {
                e.caps.receive("_Gi=33;OK");
            }
            let frames = (1..=4)
                .map(|i| {
                    let mut frame = strips::empty(657, 355);
                    for (j, pixel) in frame.pixels.iter_mut().enumerate() {
                        *pixel = [i, (j % 657 / 16) as u8, (j / 657) as u8, 255];
                    }
                    (frame, 50 * u32::from(i))
                })
                .collect();
            e.doc_mut().load_frames(frames);
            let (mut buffered, mut streamed) = (Renderer::default(), Renderer::default());
            let frame = buffered.frame(&e);
            assert_eq!(
                frame.matches("\x1b_Ga=f,i=1,").count(),
                if native { 3 } else { 0 }
            );
            assert_eq!(
                frame.matches("\x1b_Ga=t,").count(),
                if native { 0 } else { 4 }
            );
            assert_eq!(frame.contains("o=z,"), zlib);
            let mut received = Vec::new();
            let n = streamed.write_frame(&e, &mut received, None).unwrap();
            assert_eq!(n, frame.len());
            assert!(received == frame.as_bytes());
            assert!(streamed.out.len() < 16384);
            let (a, b) = (buffered.graphics_stats, streamed.graphics_stats);
            assert_eq!(
                (a.wire, a.placements, a.mode),
                (b.wire, b.placements, b.mode)
            );
        }
    }
}

#[test]
fn resampled_kitty_frames_stream_with_identical_pixels_headers_and_stats() {
    use crate::input::Key;
    for zlib in [false, true] {
        let mut e = Editor::new(30, 80, Default::default());
        e.caps.receive("_Gi=31;OK");
        e.caps.receive("[6;16;8t");
        if zlib {
            e.caps.receive("_Gi=33;OK");
        }
        let mut image = strips::empty(1001, 673);
        for (i, pixel) in image.pixels.iter_mut().enumerate() {
            *pixel = [(i / 1001) as u8, (i % 1001 / 32) as u8, 80, 255];
        }
        e.doc_mut().load_frames(vec![(image, 0)]);
        let (mut buffered, mut streamed) = (Renderer::default(), Renderer::default());
        for key in [Key::Unknown, Key::Char('+'), Key::Char('0')] {
            e.update(key);
            let frame = buffered.frame(&e);
            assert!(frame.contains("\x1b_Ga=T,"));
            assert_eq!(frame.contains("o=z,"), zlib);
            let mut received = Vec::new();
            let n = streamed.write_frame(&e, &mut received, None).unwrap();
            assert_eq!(n, frame.len());
            assert!(received == frame.as_bytes());
            assert!(streamed.out.len() < 16 * 1024);
            let (a, b) = (buffered.graphics_stats, streamed.graphics_stats);
            assert_eq!(
                (a.wire, a.placements, a.mode),
                (b.wire, b.placements, b.mode)
            );
        }
    }
}

#[test]
fn closing_a_graphical_dialog_releases_its_large_underlay() {
    let mut editor = Editor::new(80, 200, crate::config::Config::default());
    editor.caps = crate::caps::Caps::window((8, 16));
    editor.config.graphics = true;
    let mut renderer = Renderer::default();
    editor.open_find(false);
    renderer.frame(&editor);
    assert_eq!(renderer.underlay.len(), 80 * 200);
    editor.update(crate::input::Key::Esc);
    renderer.frame(&editor);
    assert_eq!(renderer.underlay.capacity(), 0);
    assert_eq!(renderer.previous.cells.len(), 80 * 200);
}

#[test]
fn one_smaller_frame_releases_both_large_grids_and_the_popup_copy() {
    let mut editor = Editor::new(120, 300, crate::config::Config::default());
    let mut renderer = Renderer::default();
    renderer.frame(&editor);
    renderer.frame(&editor);
    renderer.underlay.clone_from(&renderer.previous.cells);
    let big = renderer.previous.cells.capacity();
    assert!(big >= 120 * 300);
    editor.resize(115, 290);
    renderer.frame(&editor);
    assert_eq!(renderer.previous.cells.capacity(), big);
    assert_eq!(renderer.screen.cells.capacity(), big);
    editor.resize(24, 80);
    renderer.frame(&editor);
    assert_eq!(renderer.previous.cells.len(), 24 * 80);
    assert!(renderer.previous.cells.capacity() < big);
    assert!(renderer.screen.cells.capacity() < big);
    assert!(renderer.underlay.capacity() < big);
    let mut reference = Screen::default();
    draw(&editor, &mut reference);
    assert_eq!(renderer.previous.cells, reference.cells);
    renderer.frame(&editor);
    assert_eq!(renderer.previous.cells, reference.cells);
}

#[cfg(test)]
#[path = "../../tests/original/cards.rs"]
pub(crate) mod original_cards;

#[cfg(test)]
#[path = "../../tests/original/frames.rs"]
pub(crate) mod original_frames;

#[cfg(test)]
#[path = "../../tests/original/row_oracle.rs"]
pub(crate) mod original_row_oracle;

#[cfg(test)]
#[path = "../../tests/original/render_cache.rs"]
pub(crate) mod original_render_cache;
