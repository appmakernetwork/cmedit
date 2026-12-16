//! Matrices and equation arrays have independent column widths. An
//! alignment marker identifies an ink position, not a printed ampersand.
use super::{Composer, E, MathBox, Style, quant};
const COLUMNS: usize = 64;
const ROWS: usize = 256;
fn gap(pr: Option<&E<'_>>, name: &str, rule: &str, default: f32) -> f32 {
    if let Some(pr) = pr
        && let Some(n) = pr.num(name)
        && matches!(pr.num(rule), Some(3 | 4))
    {
        return (n as f32 / 20.).clamp(0., 1584.);
    }
    default
}
impl Composer<'_, '_> {
    pub(super) fn array(&mut self, e: &E<'_>, style: Style, depth: usize) -> MathBox {
        let matrix = e.name == "m";
        let em = style.em(self.base.size);
        let pr = e.child(if matrix { "mPr" } else { "eqArrPr" });
        let column_gap = gap(pr, "cGp", "cGpRule", 0.8 * em);
        let row_gap = gap(
            pr,
            "rSp",
            "rSpRule",
            if matrix { 0.25 * em } else { 0.35 * em },
        );
        let mut align = [0.5; COLUMNS];
        let mut col = 0;
        if let Some(mcs) = pr.and_then(|p| p.child("mcs")) {
            for decl in mcs.all("mc").take(COLUMNS) {
                let Some(spec) = decl.child("mcPr") else {
                    continue;
                };
                let count = spec.num("count").unwrap_or(1).max(1) as usize;
                let to = (col + count).min(COLUMNS);
                align[col..to].fill(match spec.get("mcJc").as_ref() {
                    "left" => 0.,
                    "right" => 1.,
                    _ => 0.5,
                });
                col = to;
                if col == COLUMNS {
                    break;
                }
            }
        }
        let mut widths = [0f32; COLUMNS];
        let mut rows = vec![];
        let mut axis = 0f32;
        let key = match e.name {
            "m" => "mr",
            "eqArr" => "e",
            _ => "oMath",
        };
        for row in e.all(key).take(ROWS + 1) {
            if rows.len() == ROWS {
                self.sheet.warn("matrix rows capped");
                break;
            }
            if self.left == 0 {
                break;
            }
            let mut cells = vec![];
            if matrix {
                for (i, n) in row.all("e").take(COLUMNS + 1).enumerate() {
                    if i == COLUMNS {
                        self.sheet.warn("matrix columns capped");
                        break;
                    }
                    let b = self.run(n, style.cell(), depth + 1);
                    widths[i] = widths[i].max(b.width);
                    cells.push(b);
                }
            } else {
                let b = self.run(row, style, depth + 1);
                widths[0] = widths[0].max(b.width);
                axis = axis.max(b.alignment.unwrap_or(0.));
                cells.push(b);
            }
            rows.push(cells);
        }
        let mut out = MathBox::default();
        let mut y = 0.;
        for row in rows {
            let a = row.iter().map(|b| b.above).fold(em * 0.70, f32::max);
            let d = row.iter().map(|b| b.below).fold(em * 0.25, f32::max);
            y += a;
            let mut x = 0.;
            for (i, cell) in row.into_iter().enumerate() {
                let offset = if !matrix && let Some(at) = cell.alignment {
                    axis - at
                } else {
                    (widths[i] - cell.width) * align[i]
                };
                out.add(cell, x + offset, y);
                x += widths[i] + column_gap;
            }
            out.below = out.below.max(y + d);
            y += d + row_gap;
        }
        out.alignment = None;
        let offset = -out.height() * 0.5 - quant(em * self.axis_ratio);
        out.shift(offset)
    }
}
