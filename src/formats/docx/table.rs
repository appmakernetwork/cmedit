//! Table cells use the same line fitter as body, footnote and header
//! stories. Column widths are resolved once. A vertical merge keeps its
//! content in the origin row and the remaining rows contribute height.
use super::{
    lines::{self, Area, Item, Line},
    model::*,
    *,
};
use crate::vector::{Matrix, Rect};

pub fn story(blocks: &[Block], area: Area<'_>, fuel: &mut usize, cell: bool) -> Result<Line> {
    let mut ops = vec![];
    let mut height = 0.;
    let mut cuts = vec![];
    let mut after = 0f32;
    let mut trailing = 0.;
    for b in blocks {
        let (rows, before, later) = match b {
            Block::Para(p) => (
                lines::paragraph(p, area, fuel)?,
                p.style.before,
                p.style.after,
            ),
            Block::Table(t) => (table(t, area, fuel)?, 0., 0.),
        };
        height += if area.rules.add_spacing {
            after + before
        } else {
            after.max(before)
        };
        after = later;
        for row in rows {
            if row.split && row.slots.len() == 1 && !row.cuts.is_empty() {
                cuts.extend(row.cuts.iter().map(|&(a, b)| (height + a, height + b)));
            } else {
                cuts.push((height, height + row.height));
            }
            if ops.len() + row.ops.len() > 100_000 {
                return Err("DOCX story limit");
            }
            ops.extend(
                row.ops
                    .iter()
                    .map(|it| it.at(Matrix::translate(0., height))),
            );
            height += row.height;
            trailing = row.trailing;
        }
    }
    if cell {
        height += after
    }
    Ok(Line {
        ops,
        height,
        cuts,
        trailing,
        after,
        ..Line::default()
    })
}
pub(super) fn proportional(w: f32, total: f32, sum: f32) -> f32 {
    lines::pt(units::scale(
        lines::grid(w),
        lines::grid(total),
        lines::grid(sum),
    ))
}
fn measure(t: &Table, n: usize) -> Vec<f32> {
    let mut result = vec![0f32; n];
    for cell in t
        .rows
        .iter()
        .flat_map(|r| &r.cells)
        .filter(|c| c.row_span != 0 && c.span == 1 && c.rotate == 0)
    {
        let mut min = 0f32;
        for b in &cell.content {
            let Block::Para(p) = b else {
                continue;
            };
            let mut unit = 0f32;
            for run in &p.runs {
                match &run.content {
                    Inline::Text(s) => {
                        let mut chars = s.chars().peekable();
                        while let Some(c) = chars.next() {
                            if c.is_whitespace() && c != '\u{a0}' {
                                unit = 0.;
                                continue;
                            }
                            unit += lines::pt(run.font.advance(c, chars.peek().copied()));
                            min = min.max(unit);
                            if c == '-' || crate::width::char_width(c) == 2 {
                                unit = 0.;
                            }
                        }
                    }
                    Inline::Object(o) => {
                        min = min.max(o.w);
                        unit = 0.;
                    }
                    _ => unit = 0.,
                }
            }
        }
        result[cell.col] = result[cell.col].max(min + cell.padding[1] + cell.padding[3]);
    }
    result
}
pub(super) fn columns(t: &Table, width: f32) -> Vec<f32> {
    let n = t
        .rows
        .iter()
        .flat_map(|r| r.cells.iter())
        .map(|c| c.col + c.span)
        .max()
        .unwrap_or(1)
        .max(t.grid.len())
        .clamp(1, 63);
    let mut grid = t.grid.clone();
    grid.resize(n, 0.);
    if grid.contains(&0.) {
        for cell in t.rows.iter().flat_map(|r| &r.cells) {
            if cell.span == 1 && grid[cell.col] == 0. && cell.width != 0. {
                grid[cell.col] = if cell.width > 0. {
                    cell.width
                } else {
                    -width * cell.width
                }
            }
        }
        for w in &mut grid {
            if *w == 0. {
                *w = width / n as f32
            }
        }
    }
    // Cache only scalar widths. A resumed table must not keep the
    // shaped units of every cell alive to redo an auto-fit.
    if let Some(cache) = &t.auto {
        let widths = cache.get_or_init(|| measure(t, n));
        for (col, &min) in grid.iter_mut().zip(widths) {
            *col = col.max(min);
        }
    }
    let sum = grid.iter().sum::<f32>().max(1.);
    let total = if t.width > 0. {
        t.width
    } else if t.width < 0. {
        -t.width * width
    } else {
        sum.min((width - t.indent).max(1.))
    };
    let mut x = match t.align {
        Align::Center => ((width - total) * 0.5).max(0.),
        Align::Right => (width - total).max(0.),
        _ => t.indent,
    };
    let mut edges = vec![x];
    for w in grid {
        x += proportional(w, total, sum);
        edges.push(x)
    }
    edges
}
// Grid columns, rather than cell indices, identify neighbours when a
// row starts with gridBefore or contains horizontally merged cells.
fn top_edge(t: &Table, row: usize, cell: &Cell) -> Border {
    let top = cell.borders[0];
    if row == 0 {
        return top;
    }
    let above = &t.rows[row - 1].cells;
    let index = above.partition_point(|c| c.col + c.span <= cell.col);
    match above.get(index) {
        Some(a) if a.col <= cell.col => top.stronger(a.borders[2]),
        _ => top,
    }
}
// If the padding alone would consume a narrow column, give that
// space back to its text. Measure and place from the same insets.
fn padding(cell: &Cell, edges: &[f32]) -> [f32; 4] {
    let [top, right, bottom, left] = cell.padding;
    if left + right >= edges[cell.col + cell.span] - edges[cell.col] {
        [top, 0., bottom, 0.]
    } else {
        cell.padding
    }
}
pub fn table(t: &Table, area: Area<'_>, fuel: &mut usize) -> Result<Vec<Line>> {
    let x = columns(t, area.width);
    let mut contents = vec![];
    let mut heights = vec![];
    let mut bytes = 0usize;
    let mut rules = vec![];
    let last_rule = t
        .rows
        .last()
        .into_iter()
        .flat_map(|r| &r.cells)
        .map(|c| c.borders[2].span())
        .fold(0., f32::max);
    for (i, row) in t.rows.iter().enumerate() {
        let above = row
            .cells
            .iter()
            .filter(|c| c.row_span > 0)
            .map(|c| top_edge(t, i, c).span())
            .fold(0., f32::max);
        rules.push(above);
        let mut cells = vec![];
        let mut height = row.height + if row.exact { 0. } else { above };
        for cell in &row.cells {
            *fuel = fuel.checked_sub(32).ok_or("DOCX table work limit")?;
            let [top, right, bottom, left] = padding(cell, &x);
            let w = (x[cell.col + cell.span] - x[cell.col] - left - right).max(1.);
            let width = if cell.rotate == 0 {
                w
            } else {
                row.height.max(100.)
            };
            let content = if cell.row_span == 0 {
                Line::default()
            } else {
                story(
                    &cell.content,
                    Area {
                        width,
                        obstacles: &[],
                        ..area
                    },
                    fuel,
                    true,
                )?
            };
            // A merge with no neighbouring cells must split at the
            // origin's line boundaries. A tall empty continuation row
            // cannot make progress through that content.
            if (cell.row_span == 1
                || cell.row_span > 1
                    && row.cells.len() == 1
                    && t.rows[i + 1..(i + cell.row_span).min(t.rows.len())]
                        .iter()
                        .all(|r| r.cells.iter().all(|c| c.row_span == 0)))
                && cell.rotate == 0
                && !row.exact
            {
                height = height.max(content.height + top + bottom + above)
            }
            bytes += content.cost();
            if bytes > 48 * 1024 * 1024 {
                return Err("DOCX table display limit");
            }
            cells.push(content);
        }
        heights.push(height.max(1.));
        contents.push(cells);
    }
    // Merge content imposes a minimum on the bottom edge of its final
    // row. Forward propagation handles overlapping spans in linear time.
    let mut y = vec![0f32; heights.len() + 1];
    for (i, row) in t.rows.iter().enumerate() {
        for (cell, line) in row.cells.iter().zip(&contents[i]) {
            if cell.row_span > 1 && cell.rotate == 0 {
                let end = (i + cell.row_span).min(heights.len());
                if !t.rows[end - 1].exact {
                    let [top, _, bottom, _] = padding(cell, &x);
                    y[end] = y[end].max(y[i] + top + line.height + bottom + rules[i]);
                }
            }
        }
        y[i + 1] = y[i + 1].max(y[i] + heights[i]);
        heights[i] = y[i + 1] - y[i];
    }
    let mut rows = vec![];
    for (i, row) in t.rows.iter().enumerate() {
        let mut ops = vec![];
        let mut paint = vec![];
        let mut cuts = vec![];
        let mut inset = rules[i];
        let mut slots = vec![];
        let mut lines = vec![];
        for (j, cell) in row.cells.iter().enumerate() {
            if cell.row_span == 0 {
                continue;
            }
            let [top, right, bottom, left] = padding(cell, &x);
            let top = top + rules[i];
            let h = y[(i + cell.row_span).min(t.rows.len())] - y[i];
            let w = x[cell.col + cell.span] - x[cell.col];
            let r = Rect::new(x[cell.col], 0., w, h);
            if cell.bg[3] != 0 {
                ops.push(Item::fill(r, cell.bg))
            }
            let content = &contents[i][j];
            let shift = match cell.vertical {
                Align::Center => 0.5,
                Align::Right => 1.,
                _ => 0.,
            } * (h - top - bottom - content.height).max(0.);
            let cut = cuts.len();
            let start = paint.len();
            if cell.rotate == 0 {
                inset = inset.max(top);
                for &(a, b) in &content.cuts {
                    let after = if content.cuts.last().is_some_and(|v| v.1 == b) {
                        (content.height - b - bottom).max(0.)
                    } else {
                        0.
                    };
                    cuts.push((top + shift + a, top + shift + b + bottom + after))
                }
            }
            let local = match cell.rotate {
                1 => Matrix::translate(r.right() - right, top) * Matrix(0., 1., -1., 0., 0., 0.),
                -1 => Matrix::translate(r.x + left, h - bottom) * Matrix(0., -1., 1., 0., 0., 0.),
                _ => Matrix::translate(r.x + left, top + shift),
            };
            paint.extend(
                content
                    .ops
                    .iter()
                    .filter(|item| !row.exact || item.m.5 < h)
                    .map(|item| item.at(local)),
            );
            let [tl, tr, br, bl] = r.corners();
            let [_, right, bottom_edge, mut left] = cell.borders;
            if j > 0 {
                left = left.stronger(row.cells[j - 1].borders[1])
            }
            lines::rule(&mut lines, tl, tr, top_edge(t, i, cell));
            lines::rule(&mut lines, tl, bl, left);
            if j + 1 == row.cells.len() {
                lines::rule(&mut lines, tr, br, right);
            }
            let mut fragment_bottom = Border::default();
            if i + cell.row_span == t.rows.len() {
                lines::rule(&mut lines, bl, br, bottom_edge);
            } else {
                fragment_bottom = bottom_edge
            }
            if let Some(d) = &cell.diagonals {
                lines::rule(&mut lines, tl, br, d[0]);
                lines::rule(&mut lines, tr, bl, d[1]);
            }
            slots.push(lines::Slot {
                items: start..paint.len(),
                cuts: cut..cuts.len(),
                row_span: cell.row_span,
                fragment_bottom: (tl.x, tr.x, fragment_bottom),
                inset: top + shift,
                height: top + shift + content.height + bottom,
            });
        }
        for slot in &mut slots {
            slot.items.start += ops.len();
            slot.items.end += ops.len()
        }
        ops.extend(paint);
        ops.extend(lines);
        rows.push(Line {
            ops,
            height: heights[i] + if i + 1 == t.rows.len() { last_rule } else { 0. },
            cuts,
            slots,
            consumed: 0,
            inset,
            header: row.header,
            split: !row.cant_split && !row.exact,
            line: if i > 0 && row.cells.iter().all(|c| c.row_span == 0) {
                rows.last().map_or(row.line, |r: &Line| r.line)
            } else {
                row.line
            },
            ..Line::default()
        });
    }
    Ok(rows)
}
