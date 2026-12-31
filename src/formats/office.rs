//! ZIP-based readers. Content is selected by archive members, never by a
//! filename extension. Unsupported mappings fall back to a read-only listing.
mod formula;
#[cfg(test)]
pub(crate) use formula::original as original_formula;
pub(super) mod odt;
mod prose;
use super::{
    Kind, Reader, Section,
    xml::{self, Event::*},
    zip::{Archive, Result},
};
use crate::{
    buffer::{Buffer, Pos},
    csv::quote,
};
use std::{
    borrow::Cow,
    collections::HashMap,
    io::{Read, Seek},
};

pub fn open<R: Read + Seek>(input: R) -> Result<Reader> {
    read(input, std::path::Path::new("ZIP"), Usage::Editor, &|| false)
}

#[derive(PartialEq, Eq)]
pub(crate) enum Usage {
    Editor,
    SingleView,
    Search,
}

// The directory entries are no longer needed once the listing exists.
// A single wide column can make the padded text tens of MiB even for a
// small ZIP. Release each chunk of the original text as the rope grows.
fn listing<R: Read + Seek>(
    zip: Archive<R>,
    title: &str,
    stop: &dyn Fn() -> bool,
) -> Result<Buffer> {
    let mut text = zip.listing_named(title, stop)?;
    drop(zip);
    if text.ends_with('\n') {
        text.pop();
    }
    Buffer::from_owned(text)
}

fn archive_reader(mut body: Buffer, warning: Option<&str>) -> Reader {
    if let Some(message) = warning {
        body.replace(Pos::ZERO, Pos::ZERO, &format!("⚠ {message}\n\n"));
    }
    Reader::new(
        Kind::Zip,
        vec![Section {
            title: "Archive".into(),
            body,
            spans: Vec::new(),
            formatted: None,
        }],
    )
}

pub(crate) fn read<R: Read + Seek>(
    input: R,
    path: &std::path::Path,
    usage: Usage,
    stop: &dyn Fn() -> bool,
) -> Result<Reader> {
    let archive = Archive::open_checked(input, stop)?;
    let mut zip = if usage == Usage::Search {
        archive
    } else {
        archive.for_view()
    };
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    let result = if let Some(main) = super::docx::main_part(&mut zip) {
        zip.text(&main).and_then(|s| docx(&s, stop)).map(|doc| {
            let source = super::docx::Book::pending_for(&doc.body);
            let mut reader = Reader::new(Kind::Docx, vec![doc]);
            reader.pages = Some(std::sync::Arc::new(source));
            reader
        })
    } else if zip.scan_has("xl/workbook.xml") {
        xlsx(&mut zip, stop)
    } else if zip.scan_has("META-INF/container.xml") {
        epub(&mut zip, stop)
    } else if zip.scan_has("content.xml")
        && (zip.scan_has("META-INF/manifest.xml")
            || zip.scan_has("mimetype")
            || usage == Usage::SingleView
                && path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("odt") || ext.eq_ignore_ascii_case("ods")
                }))
    {
        odf(&mut zip, stop)
    } else {
        return if usage == Usage::Search {
            Err("No readable document")
        } else {
            Ok(archive_reader(listing(zip, &title, stop)?, None))
        };
    };
    if stop() {
        return Err("Reading cancelled");
    }
    match result {
        Ok(mut reader) => {
            if zip.unverified() {
                let warning = super::zip::UNVERIFIED;
                reader.note = Some(
                    reader
                        .load_note()
                        .map_or_else(|| warning.into(), |prior| format!("{warning} · {prior}")),
                );
            }
            // Search, Quick Look and conversion never toggle back to a
            // listing. Avoid materialising a second view for those calls.
            if usage == Usage::Editor {
                reader.listing = Some(listing(zip, &title, stop)?);
            }
            Ok(reader)
        }
        Err(msg) if usage == Usage::Search => Err(msg),
        Err(msg) => Ok(archive_reader(listing(zip, &title, stop)?, Some(msg))),
    }
}

use super::docx::reflow as docx;

use super::zip::member_path as resolve;
pub(super) mod html;

mod cover;
pub(crate) use cover::embedded_picture;
#[cfg(test)]
pub(crate) use cover::original_cover;

fn epub<R: Read + Seek>(zip: &mut Archive<R>, stop: &dyn Fn() -> bool) -> Result<Reader> {
    let cover::Package {
        manifest,
        spine,
        title,
        mut truncated,
        ..
    } = cover::package(zip)?;
    let mut parts = Vec::new();
    let (mut bytes, mut chars, mut bad, mut runs, mut lines) = (0, 0, 0, 0, 0);
    for id in spine {
        if stop() {
            return Err("Reading cancelled");
        }
        let Some(path) = manifest.get(&id) else {
            continue;
        };
        if chars >= 16 * 1024 * 1024 || bytes >= 64 * 1024 * 1024 {
            truncated = true;
            break;
        }
        let Ok(data) = zip.text(path) else {
            bad += 1;
            continue;
        };
        bytes += data.len();
        match html::read(&data, stop) {
            Ok(Some(mut part)) => {
                chars += part.body.stream_len();
                runs += part.spans.len();
                lines += part.body.lines();
                if runs > 400_000 || lines > 1_000_000 {
                    truncated = true;
                    break;
                }
                if part.title.is_empty() {
                    part.title = path
                        .rsplit('/')
                        .next()
                        .unwrap_or(path)
                        .chars()
                        .take(60)
                        .collect();
                }
                parts.push(part)
            }
            Ok(None) => {}
            Err(_) => bad += 1,
        }
    }
    if parts.is_empty() {
        return Err("No readable EPUB chapters");
    }
    let mut r = Reader::new(Kind::Epub, parts);
    let mut notes = vec![];
    if truncated || r.note.is_some() {
        notes.push("Truncated — only part of the book is shown".to_string());
    }
    if bad > 0 {
        notes.push(format!(
            "{bad} chapter{} unreadable",
            if bad == 1 { "" } else { "s" }
        ));
    }
    if !title.is_empty() {
        notes.push(title);
    }
    if !notes.is_empty() {
        r.note = Some(notes.join(" · "));
    }
    Ok(r)
}

fn odf<R: Read + Seek>(zip: &mut Archive<R>, stop: &dyn Fn() -> bool) -> Result<Reader> {
    let mime = zip.text("mimetype").unwrap_or_default();
    let content = zip.text("content.xml")?;
    let body = xml::parse(&content).find_map(|ev| match ev {
        Start(t) if matches!(t.qualified, "office:text" | "office:spreadsheet") => Some(t.name),
        _ => None,
    });
    if body == Some("text") || body.is_none() && mime.trim().ends_with(".text") {
        drop(mime);
        Ok(Reader::new(Kind::Odt, vec![odt::read(&content, stop)?]))
    } else if body == Some("spreadsheet") || mime.trim().ends_with(".spreadsheet") {
        drop(mime);
        let grids = ods_grids(&content, stop)?;
        drop(content);
        finish_book(Kind::Ods, grids, stop)
    } else {
        Err("Unsupported OpenDocument type")
    }
}

struct Pending {
    row: u32,
    col: u32,
    at: u32,
    source: std::ops::Range<u32>,
}
impl Pending {
    // The worksheet limits bound coordinates and CSV offsets. Even at
    // the formula count and length limits the source offsets fit in u32.
    fn store(pool: &mut String, source: &str) -> std::ops::Range<u32> {
        const MAX_SOURCE: usize = 32768;
        const { assert!(formula::MAX_CELLS * MAX_SOURCE <= u32::MAX as usize) };
        let start = pool.len() as u32;
        if source.len() <= MAX_SOURCE {
            pool.push_str(source);
        }
        start..pool.len() as u32
    }
    fn source<'a>(&self, grid: &'a Grid) -> &'a str {
        &grid.sources[self.source.start as usize..self.source.end as usize]
    }
}

const SHEET_CELLS: usize = 2_000_000;
const WORKBOOK_CELLS: usize = 4_000_000;

#[derive(Default)]
struct Grid {
    pending: Vec<Pending>,
    sources: String,
    prior_formulas: usize,
    unanswered: usize,
    width: usize,
    fields: usize,
    text: String,
    rows: usize,
    col: usize,
    cost: usize,
    truncated: bool,
}

impl Grid {
    fn new_row(&mut self, row: usize) -> Result<()> {
        if row >= 1_000_000 {
            return Err("Sheet row limit");
        }
        if self.rows <= row {
            self.cost += row - self.rows;
            if self.cost > SHEET_CELLS {
                return Err("Sheet row limit");
            }
            self.text.extend(std::iter::repeat_n(
                '\n',
                if self.rows == 0 {
                    row
                } else {
                    row + 1 - self.rows
                },
            ));
            self.rows = row + 1;
            self.col = 0;
        }
        Ok(())
    }
    fn cell_cost(&self, index: usize, value: &str) -> usize {
        (index + 1).saturating_sub(self.col) + value.len() / 128
    }
    fn cell(&mut self, index: usize, value: &str) -> Result<()> {
        if index >= crate::csv::MAX_FIELDS || index < self.col || value.len() > 1_000_000 {
            return Err("Invalid sheet cell or column");
        }
        self.fields += index + 1 - self.col;
        self.cost += self.cell_cost(index, value);
        if self.cost > SHEET_CELLS || self.text.len() + value.len() > 32 * 1024 * 1024 {
            return Err("Sheet exceeds cell or text limit");
        }
        let n = index + 1 - self.col - usize::from(self.col == 0);
        let field = quote(value, ',');
        if self.text.len() + field.len() + n > 32 * 1024 * 1024 {
            return Err("Sheet text limit");
        }
        self.text.extend(std::iter::repeat_n(',', n));
        self.text.push_str(&field);
        self.col = index + 1;
        self.width = self.width.max(self.col);
        Ok(())
    }
    fn missing(&mut self, col: usize, source: &str) -> Result<()> {
        if self.rows == 0 {
            return Err("Missing sheet row");
        }
        self.cell(col, "")?;
        self.unanswered += 1;
        // Evaluation takes the first MAX_CELLS pending formulas in
        // workbook order. Later cells still count as unanswered, but
        // will never need their source or a place in the pending list.
        if self.prior_formulas + self.unanswered <= formula::MAX_CELLS {
            self.pending.push(Pending {
                row: (self.rows - 1) as u32,
                col: col as u32,
                at: self.text.len() as u32,
                source: Pending::store(&mut self.sources, source),
            });
        }
        Ok(())
    }
    /// Restore rectangular CSV for the table and export. Keep sparse
    /// sheets sparse when filling them would exceed either cell budget.
    fn pad(&mut self, remaining: &mut usize) {
        let size = self.rows.saturating_mul(self.width);
        let extra = size.saturating_sub(self.fields);
        if self.width <= 1
            || extra == 0
            || extra > *remaining
            || self.cost + extra > SHEET_CELLS
            || self.text.len() + extra > 32 * 1024 * 1024
        {
            return;
        }
        *remaining -= extra;
        let mut padded = String::with_capacity(self.text.len() + extra);
        let mut quoted = false;
        let (mut start, mut fields) = (0, 1usize);
        for (i, c) in self.text.bytes().chain(*b"\n").enumerate() {
            match c {
                b'"' => quoted = !quoted,
                b',' if !quoted => fields += 1,
                b'\n' if !quoted => {
                    padded.push_str(&self.text[start..i]);
                    padded.extend(std::iter::repeat_n(',', self.width.saturating_sub(fields)));
                    if i < self.text.len() {
                        padded.push('\n')
                    }
                    start = i + 1;
                    fields = 1;
                }
                _ => (),
            }
        }
        self.text = padded;
    }
    fn finish(self, name: &str) -> Section {
        Section {
            title: name.into(),
            body: Buffer::new(&self.text),
            spans: vec![],
            formatted: None,
        }
    }
}

const XLSX_COLUMNS: usize = 16_384;

fn column(reference: &str) -> Option<usize> {
    let mut n = 0usize;
    for c in reference.bytes().take_while(u8::is_ascii_alphabetic) {
        n = n * 26 + (c.to_ascii_uppercase() - b'A' + 1) as usize;
        // Distinguish an impossible coordinate from an omitted one even
        // when the letters would otherwise overflow the accumulator.
        if n > XLSX_COLUMNS {
            return Some(XLSX_COLUMNS);
        }
    }
    n.checked_sub(1)
}

fn shared_strings(s: &str) -> Vec<String> {
    let mut result = vec![];
    let mut value = String::new();
    let mut in_text = false;
    for ev in xml::parse(s) {
        match ev {
            Start(t) if t.name == "si" => value.clear(),
            Start(t) if t.name == "t" => in_text = true,
            Text(s) if in_text => value.push_str(&s),
            End("t") => in_text = false,
            End("si") => {
                result.push(std::mem::take(&mut value));
                if result.len() >= 500_000 {
                    break;
                }
            }
            _ => {}
        }
    }
    result
}

#[cfg(test)]
fn worksheet(s: &str, strings: &[String], stop: &dyn Fn() -> bool) -> Result<Grid> {
    worksheet_within(s, strings, SHEET_CELLS, stop)
}

#[cfg(test)]
fn worksheet_within(
    s: &str,
    strings: &[String],
    budget: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Grid> {
    read_sheet(s, strings, budget, 0, stop)
}

fn read_sheet(
    s: &str,
    strings: &[String],
    budget: usize,
    prior_formulas: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Grid> {
    // Charge the part of the sheet limit already unavailable up front.
    // The parser's cell, row and string checks all see the same budget.
    let used = SHEET_CELLS.saturating_sub(budget);
    let mut grid = Grid {
        cost: used,
        prior_formulas,
        ..Grid::default()
    };
    let (mut val, mut formula) = (String::new(), String::new());
    let mut col = 0;
    let mut kind = Cow::Borrowed("");
    let mut field = "";
    let mut inside = false;
    let mut has_formula = false;
    let mut row_start = (0, 0, used);
    for (i, ev) in xml::parse(s).enumerate() {
        if i.is_multiple_of(4096) && stop() {
            return Err("Reading cancelled");
        }
        match ev {
            Start(t) if t.name == "row" => {
                let row = t
                    .attr("r")
                    .and_then(|x| x.parse::<usize>().ok())
                    .map(|n| n.saturating_sub(1))
                    .unwrap_or(grid.rows);
                if row >= 1_000_000 {
                    return Err("Sheet row limit");
                }
                if grid.cost.saturating_add(row.saturating_sub(grid.rows)) >= SHEET_CELLS {
                    grid.truncated = true;
                    break;
                }
                row_start = (grid.text.len(), grid.rows, grid.cost);
                grid.new_row(row)?
            }
            Start(t) if t.name == "c" => {
                let [reference, cell_type] = t.raw_locals(["r", "t"]);
                col = reference
                    .and_then(|x| column(&xml::entities(x)))
                    .unwrap_or(grid.col);
                field = "";
                inside = col < XLSX_COLUMNS;
                if !inside {
                    continue;
                }
                if grid.rows == 0 {
                    grid.new_row(0)?
                }
                kind = cell_type.map(xml::entities).unwrap_or_default();
                val.clear();
                has_formula = false;
                formula.clear()
            }
            Start(t) if inside && matches!(t.name, "v" | "t" | "f") => {
                has_formula |= t.name == "f";
                field = t.name;
            }
            End("v" | "t" | "f") => field = "",
            Text(s) if field == "f" => formula.push_str(&s),
            Text(s) if field == "t" || field == "v" => val.push_str(&s),
            End("c") if inside => {
                inside = false;
                let pending = val.is_empty() && has_formula;
                let value = match kind.as_ref() {
                    _ if pending => "",
                    "s" => val
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| strings.get(i))
                        .map_or(val.as_str(), String::as_str),
                    "b" => {
                        if val == "1" {
                            "TRUE"
                        } else {
                            "FALSE"
                        }
                    }
                    _ => val.as_str(),
                };
                if grid.cost + grid.cell_cost(col, value) > SHEET_CELLS {
                    // Avoid a trailing phantom row where its first cell
                    // (possibly a very large shared string) did not fit.
                    if grid.col == 0 {
                        grid.text.truncate(row_start.0);
                        grid.rows = row_start.1;
                        grid.cost = row_start.2;
                    }
                    grid.truncated = true;
                    break;
                }
                if pending {
                    grid.missing(col, &formula)?;
                } else {
                    grid.cell(col, value)?;
                }
            }
            _ => {}
        }
    }
    grid.cost -= used;
    Ok(grid)
}

fn xlsx<R: Read + Seek>(zip: &mut Archive<R>, stop: &dyn Fn() -> bool) -> Result<Reader> {
    let book = zip.text("xl/workbook.xml")?;
    let mut links = HashMap::new();
    if let Ok(rels) = zip.text("xl/_rels/workbook.xml.rels") {
        for event in xml::parse(&rels) {
            if let Start(t) = event
                && t.name == "Relationship"
                && let (Some(id), Some(target)) = (t.attr("Id"), t.attr("Target"))
                && let Some(path) = resolve("xl/workbook.xml", &target)
            {
                links.insert(id.into_owned(), path);
                if links.len() > 16384 {
                    return Err("Workbook relationship limit");
                }
            }
        }
    }
    let mut plan = Vec::new();
    for ev in xml::parse(&book) {
        if let Start(t) = ev
            && t.name == "sheet"
        {
            let n = plan.len() + 1;
            if n > 256 {
                return Err("Workbook cell or sheet limit");
            }
            let name = t
                .attr("name")
                .map_or_else(|| format!("Sheet{n}"), Cow::into_owned);
            let member = t
                .attr("id")
                .and_then(|id| links.get(id.as_ref()).cloned())
                .unwrap_or_else(|| format!("xl/worksheets/sheet{n}.xml"));
            plan.push((name, member));
        }
    }
    drop(book);
    drop(links);
    if plan.is_empty() {
        return Err("Workbook has no sheets");
    }
    let sst = if zip.has("xl/sharedStrings.xml") {
        shared_strings(&zip.text("xl/sharedStrings.xml")?)
    } else {
        vec![]
    };
    let mut sheets = Vec::with_capacity(plan.len());
    let mut cost = 0;
    let mut prior_formulas = 0;
    for (name, member) in plan {
        if stop() {
            return Err("Reading cancelled");
        }
        let xml = zip.text(&member)?;
        let grid = read_sheet(&xml, &sst, SHEET_CELLS, prior_formulas, stop)?;
        drop(xml);
        prior_formulas += grid.unanswered;
        cost += grid.cost;
        if cost > WORKBOOK_CELLS {
            return Err("Workbook cell or sheet limit");
        }
        sheets.push((name, grid));
    }
    drop(sst);
    finish_book(Kind::Xlsx, sheets, stop)
}

fn finish_book(
    kind: Kind,
    mut sheets: Vec<(String, Grid)>,
    stop: &dyn Fn() -> bool,
) -> Result<Reader> {
    let truncated = sheets.iter().any(|(_, g)| g.truncated);
    let counts = if truncated {
        // A missing row may be a formula dependency.
        (0, sheets.iter().map(|(_, g)| g.unanswered).sum())
    } else {
        formula::resolve(&mut sheets, stop)?
    };
    let mut parts = Vec::with_capacity(sheets.len());
    let mut remaining = WORKBOOK_CELLS.saturating_sub(sheets.iter().map(|(_, g)| g.cost).sum());
    for (name, mut grid) in sheets {
        if stop() {
            return Err("Reading cancelled");
        }
        grid.pad(&mut remaining);
        parts.push(grid.finish(&name))
    }
    let mut reader = Reader::new(kind, parts);
    reader.formula_counts = counts;
    if truncated {
        reader.note = Some("Worksheet truncated at the cell limit".into());
    }
    Ok(reader)
}

// OpenDocument uses bracketed references and a dot in place of '!'.
fn odf_formula(src: &str) -> String {
    let src = src.trim();
    let src = match src.split_once(":=") {
        Some((ns, rest)) if !ns.contains(' ') => rest,
        _ => src.trim_start_matches('='),
    };
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    let mut quoted = false;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c == '"' {
            quoted = !quoted
        }
        if c != '[' || quoted {
            out.push(c);
            continue;
        }
        let Some((reference, after)) = rest.split_once(']') else {
            return String::new();
        };
        rest = after;
        for (i, axis) in reference.split(':').enumerate() {
            if i > 0 {
                out.push(':')
            }
            if let Some((sheet, cell)) = axis.rsplit_once('.') {
                if !sheet.is_empty() {
                    out.push_str(sheet.trim_start_matches('$'));
                    out.push('!');
                }
                out.push_str(cell);
            } else {
                out.push_str(axis)
            }
        }
    }
    out
}

#[cfg(test)]
fn ods(data: &str, stop: &dyn Fn() -> bool) -> Result<Reader> {
    finish_book(Kind::Ods, ods_grids(data, stop)?, stop)
}

fn ods_grids(data: &str, stop: &dyn Fn() -> bool) -> Result<Vec<(String, Grid)>> {
    let mut sheets = Vec::new();
    let mut grid = Grid::default();
    let mut title = String::new();
    let (mut in_cell, mut in_p) = (false, false);
    let mut value = String::new();
    let mut raw = Cow::Borrowed("");
    let mut formula = String::new();
    let mut repeat = 1;
    let mut rows = 1;
    let mut row_start = None;
    let (mut row, mut col) = (0usize, 0usize);
    let mut cost = 0;
    for (i, ev) in xml::parse(data).enumerate() {
        if i.is_multiple_of(4096) && stop() {
            return Err("Reading cancelled");
        }
        match ev {
            Start(t) if t.name == "table" => {
                title = t.attr("name").unwrap_or_default().into_owned();
                row = 0;
            }
            Start(t) if t.name == "table-row" => {
                rows = t
                    .attr("number-rows-repeated")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                row_start = None;
                col = 0;
            }
            Start(t) if matches!(t.name, "table-cell" | "covered-table-cell") => {
                let [columns, string, date, time, boolean, number, expression] = t.raw_locals([
                    "number-columns-repeated",
                    "string-value",
                    "date-value",
                    "time-value",
                    "boolean-value",
                    "value",
                    "formula",
                ]);
                repeat = columns
                    .and_then(|s| xml::entities(s).parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                raw = string
                    .or(date)
                    .or(time)
                    .or(boolean)
                    .or(number)
                    .map(xml::entities)
                    .unwrap_or_default();
                formula =
                    expression.map_or_else(String::new, |src| odf_formula(&xml::entities(src)));
                value.clear();
                in_cell = true;
            }
            Start(t) if in_cell && t.name == "p" => {
                if !value.is_empty() {
                    value.push('\n')
                }
                in_p = true
            }
            Text(text) if in_p => value.push_str(&text),
            End("p") => in_p = false,
            End("table-cell" | "covered-table-cell") if in_cell => {
                let s = if value.is_empty() {
                    raw.as_ref()
                } else {
                    &value
                };
                // Keep internal gaps in the original coordinates, but do not
                // materialise the trailing empty columns or rows of an ODS.
                if !s.is_empty() || !formula.is_empty() {
                    if row_start.is_none() {
                        grid.new_row(row)?;
                        row_start = Some(grid.text.len());
                    }
                    if col.saturating_add(repeat) > crate::csv::MAX_FIELDS {
                        return Err("ODS column limit");
                    }
                    for offset in 0..repeat {
                        // Shifting relative references would require a
                        // rewrite. Only the original formula is eligible.
                        if s.is_empty() && offset == 0 {
                            grid.missing(col, &formula)?;
                        } else {
                            grid.cell(col + offset, s)?
                        }
                    }
                }
                col = col.saturating_add(repeat);
                in_cell = false;
            }
            End("table-row") => {
                if rows > 1
                    && let Some(start) = row_start
                {
                    let body = grid.text.get(start..).ok_or("Invalid ODS row")?.to_string();
                    let n = rows - 1;
                    let row_cost = grid.col + body.len() / 128;
                    grid.cost = grid.cost.saturating_add(n.saturating_mul(row_cost));
                    if grid.cost > SHEET_CELLS
                        || row.saturating_add(rows) > 1_000_000
                        || (body.len() + 1).saturating_mul(n)
                            > (32usize * 1024 * 1024).saturating_sub(grid.text.len())
                    {
                        return Err("ODS repetition limit");
                    }
                    grid.fields += grid.col * n;
                    for j in 0..n {
                        if j.is_multiple_of(4096) && stop() {
                            return Err("Reading cancelled");
                        }
                        grid.new_row(grid.rows)?;
                        grid.text.push_str(&body);
                    }
                }
                row = row.saturating_add(rows);
            }
            End("table") => {
                cost += grid.cost;
                if cost > WORKBOOK_CELLS || sheets.len() >= 256 {
                    return Err("Workbook cell or sheet limit");
                }
                let prior = grid.prior_formulas + grid.unanswered;
                sheets.push((std::mem::take(&mut title), std::mem::take(&mut grid)));
                grid.prior_formulas = prior;
            }
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err("No readable OpenDocument sheets");
    }
    Ok(sheets)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docx_run_spacing_and_tables() {
        let d=docx("<w:body><w:p><w:r><w:b/><w:t>Hello</w:t></w:r><w:r><w:t> world</w:t></w:r></w:p><tbl><tr><tc><p><t>A</t></p></tc><tc><p><t>B</t></p></tc></tr></tbl></w:body>",&||false).unwrap();
        assert_eq!(d.body.text(), "Hello world\nA\tB");
        assert_eq!(d.spans[0].end, 5);
    }
    #[test]
    fn sheet_gaps_cached_values_and_formulas() {
        let xml = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><f>1+1</f><v>2</v></c></row><row r="3"><c r="B3"><f>SUM(C1:C2)</f></c></row>"#;
        let grid = worksheet(xml, &["a,b".into()], &|| false).unwrap();
        assert_eq!(grid.text, "\"a,b\",,2\n\n,");
        let book = finish_book(Kind::Xlsx, vec![("Sheet".into(), grid)], &|| false).unwrap();
        assert_eq!(book.formula_counts, (1, 0));
        assert_eq!(book.body().text(), "\"a,b\",,2\n,,\n,2,");
        assert!(worksheet("<row r='99999999'/>", &[], &|| false).is_err());
    }
    #[test]
    fn formula_sources_preserve_utf8_and_stop_at_the_workbook_budget() {
        let long = "1".repeat(32769);
        let input = format!(
            r#"<row><c><f>LEN("猫")</f></c><c><f>{long}</f></c>
               <c><f>2+3</f></c><c><f>9*9</f></c><c><f>7</f><v>7</v></c></row>"#
        );
        let g = read_sheet(&input, &[], SHEET_CELLS, formula::MAX_CELLS - 3, &|| false).unwrap();
        assert_eq!(g.unanswered, 4);
        assert_eq!(g.sources, "LEN(\"猫\")2+3");
        assert_eq!(
            g.pending.iter().map(|f| f.source(&g)).collect::<Vec<_>>(),
            ["LEN(\"猫\")", "", "2+3"]
        );
        let mut book = [("S".into(), g)];
        assert_eq!(formula::resolve(&mut book, &|| false), Ok((2, 2)));
        let g = &book[0].1;
        assert_eq!(g.text, "1,,5,,7");
        assert_eq!((g.pending.capacity(), g.sources.capacity()), (0, 0));
    }

    #[test]
    fn ods_sheets_share_the_pending_formula_limit() {
        let cell = "<table-cell formula='of:=2+2'/>";
        let row = format!("<table-row>{}</table-row>", cell.repeat(1000));
        let input = format!(
            "<table>{}</table><table><table-row>{cell}</table-row></table>",
            row.repeat(formula::MAX_CELLS / 1000)
        );
        let sheets = ods_grids(&input, &|| false).unwrap();
        assert_eq!(sheets[0].1.pending.len(), formula::MAX_CELLS);
        let second = &sheets[1].1;
        assert_eq!(second.unanswered, 1);
        assert!(second.pending.is_empty() && second.sources.is_empty());
    }
    #[test]
    fn impossible_columns_do_not_displace_the_next_implicit_cell() {
        let xml = "<row><c><v>A</v></c><c r='XFE1'><v>X</v></c>
                   <c r='ZZZZZZZZZZZZZZZZZZZZZ1'><f>1</f></c><c><v>B</v></c></row>";
        let grid = worksheet(xml, &[], &|| false).unwrap();
        assert_eq!(grid.text, "A,B");
        assert_eq!(column("XFD1"), Some(16383));
        // A valid coordinate above the local materialisation budget must
        // still return an explicit error, never a silent partial sheet.
        assert!(worksheet("<row><c r='XFD1'><v>x</v></c></row>", &[], &|| false).is_err());
    }
    #[test]
    fn cached_and_shared_cells_are_never_invented() {
        let xml = r#"<row><c><f>1+1</f><v>999</v></c><c><f>A1+2</f><v/></c><c><f t="shared"/></c><c t="b"><f>TRUE()</f></c><c><f>IF(1,3,TODAY())</f></c></row>"#;
        let grid = worksheet(xml, &[], &|| false).unwrap();
        let r = finish_book(Kind::Xlsx, vec![("Calc".into(), grid)], &|| false).unwrap();
        assert_eq!(r.body().text(), "999,1001,,TRUE,");
        assert_eq!(r.formula_counts, (2, 2));
    }
    #[test]
    fn ods_cached_display_text_cross_sheet_and_sparse_repeats() {
        let xml = r#"<table name="One"><table-row><table-cell value="2"/><table-cell formula="of:=[.A1]+1" value="100"><p>display</p></table-cell>
            <table-cell formula="of:=SUM([.A1:.B1];['Other Sheet'.A1])" number-columns-repeated="2"/>
            <table-cell number-columns-repeated="16384"/></table-row>
            <table-row number-rows-repeated="2"><table-cell/></table-row>
            <table-row><table-cell formula="oooc:=[.C1]*2"/></table-row>
            <table-row number-rows-repeated="1048576"><table-cell number-columns-repeated="16384"/></table-row></table>
            <table name="Other Sheet"><table-row><table-cell value="40"/></table-row></table>"#;
        let r = ods(xml, &|| false).unwrap();
        assert_eq!(r.body().text(), "2,display,42,\n,,,\n,,,\n84,,,");
        assert_eq!(r.formula_counts, (2, 0));
        assert_eq!(
            odf_formula("of:=CONCAT(\"[.A1]\";[.B2])"),
            "CONCAT(\"[.A1]\";B2)"
        );
        assert!(ods("<table><table-row number-rows-repeated='999999999999999'><table-cell value='1'/></table-row></table>",&||false).is_err());
    }
    #[test]
    fn ods_repeated_cells() {
        let data = "<table name='A'><table-row><table-cell number-columns-repeated='2'><p>hello</p></table-cell><table-cell value='2'/></table-row></table>";
        assert_eq!(
            ods(data, &|| false).unwrap().parts[0].body.text(),
            "hello,hello,2"
        );
    }

    #[test]
    fn sheet_attributes_prefer_exact_names_then_the_first_prefix() {
        let xml = "<row><c x:r='A1' r='&#66;1' x:t='s' t='&#98;'><v>1</v></c></row>";
        assert_eq!(worksheet(xml, &[], &|| false).unwrap().text, ",TRUE");
        let xml = "<table><table-row><table-cell x:value='10' x:date-value='date'
                   x:string-value='a&amp;b' y:string-value='late' number-columns-repeated='&#50;'/>
                   <table-cell x:formula='of:=6&#42;7'/></table-row></table>";
        assert_eq!(ods(xml, &|| false).unwrap().body().text(), "a&b,a&b,42");
    }
}

#[cfg(test)]
#[path = "../../tests/original/office.rs"]
pub(crate) mod original_office;
