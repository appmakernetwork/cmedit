//! Stable addresses in the same logical sections used by the readers.
//! Lines and character positions are independent of the window's wrapping.
//! A workbook cell is one unit, even when it contains embedded line breaks.
use crate::{
    buffer::{Buffer, Pos},
    csv::{self, Cell},
    document::Stamp,
    formats::Kind,
};
use std::path::Path;

pub(crate) const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UNITS: usize = 200_000;
const MAX_CHARS: usize = 16 * 1024 * 1024;

pub(crate) fn extension(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "pdf" | "docx" | "odt" | "rtf" | "epub" | "xlsx" | "ods"
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit {
    pub part: usize,
    pub cell: Option<Cell>,
}

impl Unit {
    pub fn label(self, kind: Kind, line: usize) -> String {
        match (kind, self.cell) {
            (_, Some(cell)) => cell.name(),
            (Kind::Pdf, _) => format!("p.{}", self.part + 1),
            (Kind::Epub, _) => format!("ch.{}", self.part + 1),
            _ => format!("¶{}", line + 1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Destination {
    pub kind: Kind,
    pub stamp: Option<Stamp>,
    pub unit: Unit,
    pub pos: Pos,
    pub len: usize,
}

/// Yield one paragraph or decoded cell at a time. Only the short snippets
/// and addresses that actually matched survive the reader. Return whether
/// the extraction limit interrupted the scan.
pub(crate) fn visit<'a>(
    kind: Kind,
    parts: impl IntoIterator<Item = &'a Buffer>,
    stop: impl Fn() -> bool,
    mut emit: impl FnMut(Unit, usize, &str) -> bool,
) -> Result<bool, &'static str> {
    let mut count = 0;
    let mut chars = 0;
    let mut limited = false;
    for (part, b) in parts.into_iter().enumerate() {
        if stop() {
            break;
        }
        let mut done = false;
        let mut line = |cell: Option<Cell>, row: usize, text: &str| {
            if cell.is_none() && text.trim().is_empty() {
                return true;
            }
            let n = text.chars().count();
            if count >= MAX_UNITS || n > MAX_CHARS - chars {
                limited = true;
                done = true;
                return false;
            }
            chars = (chars + n + 1).min(MAX_CHARS);
            count += 1;
            let flat;
            let value = if text.contains(['\n', '\r']) {
                flat = text.replace(['\n', '\r'], " ");
                &flat
            } else {
                text
            };
            done = !emit(Unit { part, cell }, row, value);
            !done
        };
        if kind.sheet() {
            csv::visit_cells(b, &stop, |cell, text| line(Some(cell), cell.row, text))?;
        } else {
            for row in 0..b.lines() {
                if stop() || !line(None, row, &b.line(row)) {
                    break;
                }
            }
        }
        if done {
            break;
        }
    }
    Ok(limited)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_survive_blank_paragraphs_and_newlines_inside_cells() {
        let paragraphs = Buffer::new("\nneedle\n\nneedle");
        let mut labels = Vec::new();
        visit(
            Kind::Docx,
            [&paragraphs],
            || false,
            |unit, line, text| {
                assert_eq!(text, "needle");
                labels.push(unit.label(Kind::Docx, line));
                true
            },
        )
        .unwrap();
        assert_eq!(labels, ["¶2", "¶4"]);
        let first = Buffer::new("\"a,b\",x,\"one\nline\"\n,,needle");
        let second = Buffer::new("needle,\"d\"\"e\"");
        let mut items = Vec::new();
        visit(
            Kind::Xlsx,
            [&first, &second],
            || false,
            |unit, line, text| {
                items.push(format!(
                    "{} {} {text}",
                    unit.part + 1,
                    unit.label(Kind::Xlsx, line)
                ));
                true
            },
        )
        .unwrap();
        assert_eq!(
            items,
            [
                "1 A1 a,b",
                "1 B1 x",
                "1 C1 one line",
                "1 C2 needle",
                "2 A1 needle",
                "2 B1 d\"e"
            ]
        );
    }

    #[test]
    fn early_stop_never_walks_the_rest_of_a_sheet_or_next_section() {
        let sheet = Buffer::new("one,two,three\nfour,five");
        let mut seen = 0;
        visit(
            Kind::Ods,
            [&sheet, &sheet],
            || false,
            |_, _, _| {
                seen += 1;
                false
            },
        )
        .unwrap();
        assert_eq!(seen, 1);
        for path in [
            "a.pdf", "b.RTF", "a.DOCX", "a.XLSX", "a.odt", "a.ods", "a.EPUB",
        ] {
            assert!(extension(Path::new(path)));
        }
        for path in ["a.txt", "q.zip", "foo.docx.bak", "file", ".pdf"] {
            assert!(!extension(Path::new(path)));
        }
    }
}
