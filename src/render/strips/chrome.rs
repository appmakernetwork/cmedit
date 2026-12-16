//! Proportional UI labels inside the same cell boxes used by the mouse.
use super::super::glyphs::Label;
use super::{Cell, Image, Key, Strips, Style, empty};
use crate::{
    dialog::Rect,
    editor::scroll::Axis,
    picture::{
        Pixel,
        font::{Align, Font},
        paint::{Canvas, rounded},
    },
};

fn opaque([r, g, b]: [u8; 3]) -> Pixel {
    [r, g, b, 255]
}

/// The control ends at the right chevron for both states. The text layer
/// underneath remains usable if the host declines a graphics request.
pub(super) fn switch(img: &mut Image, key: Key, col: usize, cells: usize, focus: bool, on: bool) {
    let (fg, bg) = key
        .theme
        .rgb(if focus { Style::Focus } else { Style::Panel });
    let (bright, accent) = key.theme.rgb(Style::Focus);
    let left = col * key.w;
    let right = left + cells * key.w;
    for row in img.pixels.chunks_exact_mut(img.width) {
        row[left..right].fill(opaque(bg));
    }
    let height = (key.h * 3 / 4).max(1).min((right - left) / 2);
    let width = (height * 2).min(4 * key.w);
    let track = Rect {
        x: right - width,
        y: (key.h - height) / 2,
        w: width,
        h: height,
    };
    let (color, dot) = if on {
        if focus { (fg, bg) } else { (accent, bright) }
    } else {
        (
            std::array::from_fn(|i| ((bg[i] as u16 * 55 + fg[i] as u16 * 45) / 100) as u8),
            bg,
        )
    };
    rounded(img, track, height / 2, opaque(color));
    let pad = (height / 7).max(1).min(height.saturating_sub(1) / 2);
    let d = height - 2 * pad;
    let x = if on { right - d - pad } else { track.x + pad };
    rounded(
        img,
        Rect {
            x,
            y: track.y + pad,
            w: d,
            h: d,
        },
        d / 2,
        opaque(dot),
    );
}

/// Paint the whole track together so just the two ends of the thumb
/// are rounded. Its bounds match the cell renderer and mouse hit area.
pub(super) fn scrollbar(key: Key, axis: Axis, start: usize, len: usize) -> Image {
    let (fg, bg) = key.theme.rgb(Style::Scroll);
    let mut img = empty(key.w, key.h);
    // The theme already mutes the thumb. Tint the recessed track slightly
    // while retaining the thumb contrast of the graphical folder view.
    img.pixels.fill(opaque(std::array::from_fn(|i| {
        ((bg[i] as u16 * 92 + fg[i] as u16 * 8 + 50) / 100) as u8
    })));
    let cross = if axis == Axis::Vertical { key.w } else { key.h };
    let pad = (cross / 4).max(1).min(cross.saturating_sub(1) / 2);
    let width = cross - 2 * pad;
    let rect = match axis {
        Axis::Vertical => Rect {
            x: pad,
            y: start,
            w: width,
            h: len,
        },
        Axis::Horizontal => Rect {
            x: start,
            y: pad,
            w: len,
            h: width,
        },
    };
    rounded(&mut img, rect, width.min(len) / 2, opaque(fg));
    img
}

fn text(row: &[Cell]) -> String {
    let mut value = String::with_capacity(row.len());
    for cell in row {
        if cell.ch != '\0' {
            value.push(cell.ch);
            if let Some(marks) = &cell.marks {
                value.push_str(marks)
            }
        }
    }
    value
}

/// Use the same displayed characters and recorded mnemonic as the
/// cell plane, with an underline positioned after kerning and fitting.
fn menu_run(
    font: &Font,
    canvas: &mut Canvas<'_>,
    rect: Rect,
    row: &[Cell],
    size: f32,
    color: Pixel,
    align: Align,
) {
    let mut pos = 0;
    let marker = row.iter().find_map(|cell| {
        if cell.ch == '\0' {
            return None;
        }
        if matches!(cell.style, Style::Terminal(p) if p.flags & crate::vt::UNDERLINE != 0) {
            return Some(pos);
        }
        pos += 1 + cell.marks.as_ref().map_or(0, |s| s.chars().count());
        None
    });
    let label = text(row);
    let mut index = 0;
    font.positioned(rect, label.trim_end(), size, align, |at, ch, ppem| {
        font.glyph(canvas, at, ch, ppem, false, color);
        if Some(index) == marker {
            let end = at.x + font.advance(None, ch, ppem, false).1;
            let y = (at.y as usize + 1).min((rect.y + rect.h).saturating_sub(1));
            for x in
                (at.x.round() as usize).max(rect.x)..(end.round() as usize).min(rect.x + rect.w)
            {
                canvas.dot(x as i32, y as i32, color, 1.);
            }
        }
        index += 1;
    });
}

impl Strips {
    fn fine(&mut self, bold: bool) -> &Font {
        self.prepared
            .entry(u8::from(bold))
            .or_insert_with(|| Font::fine(bold))
    }

    // Group title cells into a single run. In particular 'W' in Window
    // is much wider than one cell in CMeDit Fine.
    pub(super) fn titles(&mut self, key: Key, row: &[Cell]) -> Image {
        let (cw, ch) = (key.w, key.h);
        let mut img = empty(cw * row.len(), ch);
        let (fg, bg) = key.theme.rgb(Style::Menu);
        img.pixels.fill(opaque(bg));
        let size = (ch as f32 * 0.8).round().min(2. * cw as f32);
        let mut col = 0;
        while col < row.len() {
            if row[col].ch == ' ' {
                col += 1;
                continue;
            }
            let start = col;
            let selected = row[start].style == Style::MenuActive
                || start > 0 && row[start - 1].style == Style::MenuActive;
            while col < row.len() && row[col].ch != ' ' {
                col += 1;
            }
            let x = start.saturating_sub(1) * cw;
            let w = ((col + 1) * cw).min(img.width) - x;
            let rect = Rect {
                x,
                y: 1,
                w,
                h: ch.saturating_sub(2),
            };
            let ink = if selected {
                let (fg, bg) = key.theme.rgb(Style::MenuActive);
                rounded(&mut img, rect, ch / 5, opaque(bg));
                fg
            } else {
                fg
            };
            menu_run(
                self.fine(selected),
                &mut Canvas::new(&mut img),
                rect,
                &row[start..col],
                size,
                opaque(ink),
                Align::Center,
            );
        }
        img
    }

    /// Shape labels as runs, keeping each key, hint and status target in
    /// its original cell box. The cell renderer handles mixed fallback fonts.
    pub(super) fn footer(&mut self, key: Key, row: &[Cell]) -> Option<Image> {
        let status = row
            .iter()
            .any(|c| matches!(c.style, Style::Status | Style::Notice));
        let face = self.fine(false);
        if row
            .iter()
            .any(|c| c.marks.is_some() || c.ch != '\0' && c.ch != ' ' && face.id(c.ch) == 0)
        {
            return None;
        }
        let (cw, ch) = (key.w, key.h);
        let mut img = empty(cw * row.len(), ch);
        let (fg, bg) = key
            .theme
            .rgb(if status { Style::Status } else { Style::Hint });
        img.pixels.fill(opaque(bg));
        if status {
            img.pixels[..img.width].fill(opaque(key.theme.rgb(Style::Gutter).0));
        }
        let size = (ch as f32 * 0.8).round().min(cw as f32 * 2.);
        let mut i = 0;
        while i < row.len() {
            if row[i].ch == ' ' {
                i += 1;
                continue;
            }
            let start = i;
            let style = row[i].style;
            while i < row.len() && row[i].style == style {
                if row[i].ch == ' ' && row.get(i + 1).is_some_and(|c| c.ch == ' ') {
                    break;
                }
                i += 1
            }
            let label = text(&row[start..i]);
            let bold = matches!(style, Style::Key | Style::HintKey);
            let mut area = Rect {
                x: start * cw,
                y: 0,
                w: (i - start) * cw,
                h: ch,
            };
            let color = if bold || style == Style::Notice {
                key.theme.rgb(style).0
            } else {
                fg
            };
            if bold {
                rounded(
                    &mut img,
                    Rect {
                        y: 1,
                        h: ch.saturating_sub(2),
                        ..area
                    },
                    3,
                    opaque(key.theme.rgb(Style::HintKey).1),
                );
                area.x += 1;
                area.w = area.w.saturating_sub(2);
            }
            self.painter.label(
                &mut img,
                area,
                label.trim_end(),
                Label {
                    bold,
                    size,
                    color: opaque(color),
                    align: if bold { Align::Center } else { Align::Left },
                },
            );
        }
        Some(img)
    }

    pub(super) fn dropdown(&mut self, key: Key, row: &[Cell], hint: usize) -> Image {
        let (cw, ch) = (key.w, key.h);
        let width = row.len() * cw;
        let mut img = empty(width, ch);
        let (fg, bg) = key.theme.rgb(Style::MenuItem);
        img.pixels.fill(opaque(bg));
        let edge = opaque(key.theme.rgb(Style::Gutter).0);
        if row[0].ch == '├' {
            let y = ch / 2;
            let pad = (cw / 3).max(1);
            let fine = std::array::from_fn(|i| ((bg[i] as u16 * 4 + fg[i] as u16) / 5) as u8);
            let line = &mut img.pixels[y * width..(y + 1) * width];
            line[cw..width - cw].fill(opaque(fine));
            for line in img.pixels.chunks_exact_mut(width) {
                line[pad] = edge;
                line[width - pad - 1] = edge;
            }
            return img;
        }
        let first = row[0].ch == '┌';
        let last = row[0].ch == '└';
        let start = if first { ch / 2 } else { 0 };
        let end = if last { ch / 2 + 1 } else { ch };
        let outer = (cw / 3).min(width / 2);
        for y in start..end {
            let line = &mut img.pixels[y * width..(y + 1) * width];
            line[outer] = edge;
            line[width - 1 - outer] = edge;
            if (first || last) && y == ch / 2 {
                line[outer..width - outer].fill(edge);
            }
        }
        let size = (ch as f32 * 0.8).round().min(2. * cw as f32);
        if first || last {
            let marker = row[row.len() - 3].ch;
            if matches!(marker, '▲' | '▼') {
                let b = Rect {
                    x: width - 4 * cw,
                    y: 0,
                    w: 3 * cw,
                    h: ch,
                };
                rounded(&mut img, b, 0, opaque(bg));
                self.fine(false).centered(
                    &mut Canvas::new(&mut img),
                    b,
                    &marker.to_string(),
                    size,
                    edge,
                );
            }
            return img;
        }
        let selected = row[1].style == Style::MenuSelected;
        let (ink, hint_ink) = if selected {
            let (fg, bg) = key.theme.rgb(Style::MenuSelected);
            rounded(
                &mut img,
                Rect {
                    x: cw,
                    y: 1,
                    w: width - 2 * cw,
                    h: ch.saturating_sub(2),
                },
                ch / 5,
                opaque(bg),
            );
            (fg, fg)
        } else {
            (fg, key.theme.rgb(Style::MenuAccel).0)
        };
        let end = row.len() - 2;
        let split = if hint + 4 < row.len() {
            end - hint
        } else {
            end
        };
        // A filename may need a system fallback face or a combining
        // mark. Keep the graphical frame and selection, using our
        // mixed-font cell masks just for the inner band in that case.
        let supported = {
            let fine = self.fine(false);
            row[2..end]
                .iter()
                .all(|c| c.marks.is_none() && (matches!(c.ch, ' ' | '\0') || fine.id(c.ch) != 0))
        };
        if !supported {
            let inner = self.raster(
                Key {
                    role: super::Role::Menu,
                    ..key
                },
                &row[2..end],
            );
            for y in 1..ch.saturating_sub(1) {
                let dst = y * width + 2 * cw;
                let src = y * inner.width;
                img.pixels[dst..dst + inner.width]
                    .copy_from_slice(&inner.pixels[src..src + inner.width]);
            }
            return img;
        }
        let margin = cw + cw / 2;
        let col = split * cw;
        let mut canvas = Canvas::new(&mut img);
        menu_run(
            self.fine(false),
            &mut canvas,
            Rect {
                x: margin,
                y: 0,
                w: col.saturating_sub(margin),
                h: ch,
            },
            &row[2..split],
            size,
            opaque(ink),
            Align::Left,
        );
        if split < end {
            self.fine(false).aligned(
                &mut canvas,
                Rect {
                    x: col,
                    y: 0,
                    w: width - margin - col,
                    h: ch,
                },
                &text(&row[split..end]),
                size * 0.93,
                opaque(hint_ink),
                Align::Right,
            );
        }
        img
    }
}

// Box-drawing glyphs have side bearings and line spacing. Draw UI rules
// to the edge of the cell, leaving actual document characters to the font.
pub(super) fn rule(img: &mut Image, key: Key, col: usize, cell: &Cell, horizontal: bool) -> bool {
    if !matches!(cell.style, Style::Border | Style::Scroll) {
        return false;
    }
    let (w, h) = (key.w, key.h);
    let (cx, cy) = (w / 2, h / 2);
    let (fg, bg) = key.theme.rgb(cell.style);
    let thick = if cell.ch == '█' { (w / 2).max(2) } else { 1 };
    let v0 = (w - thick.min(w)) / 2;
    let h0 = (h - thick.min(h)) / 2;
    if !matches!(cell.ch, '│' | '─' | '┌' | '┐' | '└' | '┘' | '█' | '━') {
        return false;
    }
    for y in 0..h {
        let start = y * img.width + col * w;
        let line = &mut img.pixels[start..start + w];
        line.fill(opaque(bg));
        let mut span = |a: usize, b: usize| line[a..b].fill(opaque(fg));
        match cell.ch {
            '█' if horizontal => {
                if (h0..h0 + thick).contains(&y) {
                    span(0, w)
                }
            }
            '█' => span(v0, (v0 + thick).min(w)),
            '│' => span(cx, cx + 1),
            '─' if y == cy => span(0, w),
            '━' if y.abs_diff(cy) <= 1 => span(0, w),
            '┌' | '└' if y == cy => span(cx, w),
            '┐' | '┘' if y == cy => span(0, cx + 1),
            '┌' | '┐' if y > cy => span(cx, cx + 1),
            '└' | '┘' if y < cy => span(cx, cx + 1),
            _ => (),
        }
    }
    true
}

impl Strips {
    // A file name is one measured label. If it contains styled match
    // positions, combining marks or fallback glyphs, preserve each cell.
    pub(super) fn file_name(
        &mut self,
        img: &mut Image,
        key: Key,
        row: &[Cell],
        start: usize,
        dir: bool,
    ) -> usize {
        let end = row
            .iter()
            .enumerate()
            .skip(start)
            .find(|(_, c)| {
                matches!(c.style, Style::Border | Style::Scroll) || c.ch == super::super::CLEAR
            })
            .map_or(row.len(), |(i, _)| i);
        let cells = &row[start..end];
        let Some(first) = cells.first() else {
            return start;
        };
        let count = cells.iter().take_while(|c| c.style == first.style).count();
        if count == 0
            || cells[count..].iter().any(|c| c.ch != ' ')
            || cells[..count].iter().any(|c| c.marks.is_some())
            || key.caret.is_some_and(|c| (start..end).contains(&c.column))
        {
            return start;
        }
        let name = text(&cells[..count]);
        let name = name.trim_end();
        let font = self.fine(dir);
        if name.is_empty() || name.chars().any(|c| font.id(c) == 0) {
            return start;
        }
        let (fg, bg) = key.theme.rgb(first.style);
        let left = start * key.w;
        let width = count * key.w;
        for y in 0..key.h {
            let i = y * img.width + left;
            img.pixels[i..i + width].fill(opaque(bg));
        }
        let pad = (key.w / 4).min(width / 2);
        let size = (key.h as f32 * 0.8).round().min(2. * key.w as f32);
        let area = Rect {
            x: left + pad,
            y: 0,
            w: width - 2 * pad,
            h: key.h,
        };
        self.painter.label(
            img,
            area,
            name,
            Label {
                size,
                bold: dir,
                color: opaque(fg),
                align: Align::Left,
            },
        );
        start + count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{Screen, strips::Role, theme::Theme};

    #[test]
    fn window_title_keeps_the_whole_w_in_its_hit_area() {
        let mut screen = Screen::default();
        screen.reset(1, 14);
        screen.fill(0, 0, 14, ' ', Style::Menu);
        screen.string(0, 4, "Window", Style::Menu);
        screen.put(0, 4, 'W', Style::Hot);
        let mut fonts = Strips::default();
        for (w, h) in [(8, 16), (9, 20), (10, 22), (12, 24), (16, 32)] {
            let key = Key {
                role: Role::Title,
                theme: Theme::Midnight,
                w,
                h,
                caret: None,
            };
            let actual = fonts.raster(key, &screen.cells);
            let (fg, bg) = key.theme.rgb(Style::Menu);
            let mut expected = empty(actual.width, h);
            expected.pixels.fill(opaque(bg));
            // A Fine 'W' at the UI point size needs more than one cell.
            let size = (h as f32 * 0.8).round();
            let font = Font::fine(false);
            assert!(font.advance(None, 'W', size, true).1 > w as f32);
            // Centre the entire run on an unbounded side margin. The
            // title renderer must keep exactly that ink, including edges.
            font.centered(
                &mut Canvas::new(&mut expected),
                Rect {
                    x: 0,
                    y: 1,
                    w: 14 * w,
                    h: h - 2,
                },
                "Window",
                size,
                opaque(fg),
            );
            assert_eq!(actual.pixels, expected.pixels);
            for line in actual.pixels.chunks_exact(actual.width) {
                assert!(
                    line[..3 * w]
                        .iter()
                        .chain(&line[11 * w..])
                        .all(|&p| p == opaque(bg))
                );
            }
        }
    }

    #[test]
    fn graphical_file_rows_and_rules_use_their_entire_cell_box() {
        let mut s = Screen::default();
        s.reset(1, 16);
        s.string(0, 0, "▸  Wide", Style::Type);
        s.file_icon(0, 1, crate::icons::Icon::Folder);
        s.put(0, 15, '│', Style::Scroll);
        let key = Key {
            role: Role::Bar,
            theme: Theme::Midnight,
            w: 10,
            h: 22,
            caret: None,
        };
        let mut strips = Strips::default();
        let image = strips.raster(key, &s.cells);
        let (fg, _) = key.theme.rgb(Style::Scroll);
        let mut amber = 0;
        for line in image.pixels.chunks_exact(image.width) {
            assert_eq!(line[155], opaque(fg));
            amber += line[10..30]
                .iter()
                .filter(|p| p[0] > 200 && p[1] > 130 && p[2] < 115)
                .count();
        }
        assert!(amber > 50);
        // Painting over either cell of the icon must remove it.
        s.put(0, 2, 'x', Style::Panel);
        assert!(s.cells[1].icon.is_none());
    }
}
