//! ZIP-based readers. Content is selected by archive members, never by a
//! filename extension. Unsupported mappings fall back to a read-only listing.
mod formula;
use super::{
    Emphasis, Kind, Reader, Section, TextBuilder,
    xml::{self, Event::*},
    zip::{Archive, Result},
};
use crate::{buffer::Buffer, csv::quote};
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

pub(crate) fn read<R: Read + Seek>(
    input: R,
    path: &std::path::Path,
    usage: Usage,
    stop: &dyn Fn() -> bool,
) -> Result<Reader> {
    let mut zip = Archive::open_checked(input, stop)?;
    let title = path.file_name().unwrap_or_default().to_string_lossy();
    let result = if let Some(main) = super::docx::main_part(&mut zip) {
        zip.text(&main).and_then(|s| docx(&s, stop)).map(|doc| {
            let source = super::docx::Book::waiting(&doc.body.text());
            let mut reader = Reader::new(Kind::Docx, vec![doc]);
            reader.pages = Some(std::sync::Arc::new(source));
            reader
        })
    } else if zip.has("xl/workbook.xml") {
        xlsx(&mut zip, stop)
    } else if zip.has("META-INF/container.xml") {
        epub(&mut zip)
    } else if zip.has("content.xml") {
        odf(&mut zip, stop)
    } else {
        return if usage == Usage::Search {
            Err("No readable document")
        } else {
            let listing = zip.listing_named(&title, stop)?;
            Ok(Reader::new(
                Kind::Zip,
                vec![Section::text("Archive", &listing)],
            ))
        };
    };
    if stop() {
        return Err("Reading cancelled");
    }
    match result {
        Ok(mut reader) => {
            // Search, Quick Look and conversion never toggle back to a
            // listing. Avoid materialising a second view for those calls.
            if usage == Usage::Editor {
                reader.listing = Some(Buffer::from_file(&zip.listing_named(&title, stop)?).0);
            }
            Ok(reader)
        }
        Err(msg) if usage == Usage::Search => Err(msg),
        Err(msg) => {
            let listing = zip.listing_named(&title, stop)?;
            Ok(Reader::new(
                Kind::Zip,
                vec![Section::text("Archive", &format!("⚠ {msg}\n\n{listing}"))],
            ))
        }
    }
}

use super::docx::reflow as docx;

fn resolve(base: &str, target: &str) -> Option<String> {
    let mut parts = if target.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').collect::<Vec<_>>()
    };
    parts.pop();
    let path = target.split('#').next()?;
    if path.contains("://") || path.contains('\\') {
        return None;
    }
    for segment in path.split('/') {
        match segment {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/").replace("%20", " "))
}

fn markup(text: &str, odt: bool) -> Result<Section> {
    let mut output = TextBuilder::default();
    let mut ignore = 0usize;
    let mut paragraph = 0usize;
    let mut attrs = Emphasis::default();
    let mut style_stack = Vec::new();
    let mut pending = false;
    for event in xml::parse(text) {
        match event {
            Start(t)
                if matches!(
                    t.name,
                    "script" | "style" | "head" | "automatic-styles" | "tracked-changes"
                ) =>
            {
                ignore += 1
            }
            End("script" | "style" | "head" | "automatic-styles" | "tracked-changes") => {
                ignore = ignore.saturating_sub(1)
            }
            _ if ignore > 0 => continue,
            Start(t) => {
                style_stack.push(attrs);
                match t.name {
                    "p" | "h" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "pre" => {
                        paragraph += 1;
                        if t.name.starts_with('h') {
                            attrs.bold = true
                        }
                    }
                    "strong" | "b" => attrs.bold = true,
                    "em" | "i" => attrs.italic = true,
                    "u" => attrs.underline = true,
                    "br" | "line-break" => {
                        output.push('\n', attrs);
                        pending = false
                    }
                    "tab" => output.push('\t', attrs),
                    "s" if odt => {
                        let n = t
                            .attr("c")
                            .and_then(|v| v.parse::<usize>().ok())
                            .unwrap_or(1)
                            .min(1024);
                        for _ in 0..n {
                            output.push(' ', attrs)
                        }
                    }
                    _ => {}
                }
                if style_stack.len() > 128 {
                    return Err("Markup nested too deeply");
                }
            }
            End(name) => {
                if matches!(
                    name,
                    "p" | "h"
                        | "h1"
                        | "h2"
                        | "h3"
                        | "h4"
                        | "h5"
                        | "h6"
                        | "li"
                        | "pre"
                        | "tr"
                        | "div"
                ) {
                    if name != "div" && name != "tr" {
                        paragraph = paragraph.saturating_sub(1)
                    }
                    if !output.text.is_empty() && !output.text.ends_with('\n') {
                        output.push('\n', Emphasis::default())
                    }
                    pending = false
                }
                attrs = style_stack.pop().unwrap_or_default()
            }
            Text(text) if paragraph > 0 || !odt => {
                for c in text.chars() {
                    if !odt && c.is_whitespace() {
                        pending = true;
                        continue;
                    }
                    if pending && !output.text.ends_with('\n') && !output.text.is_empty() {
                        output.push(' ', attrs)
                    }
                    pending = false;
                    output.push(c, attrs);
                }
            }
            _ => {}
        }
    }
    if output.text.is_empty() {
        return Err("No readable document text");
    }
    Ok(output.finish("Document"))
}

mod cover;
pub(crate) use cover::embedded_picture;

fn epub<R: Read + Seek>(zip: &mut Archive<R>) -> Result<Reader> {
    let cover::Package {
        manifest, spine, ..
    } = cover::package(zip)?;
    let mut parts = vec![];
    let mut bytes = 0;
    for id in spine {
        let Some(path) = manifest.get(&id) else {
            continue;
        };
        let Ok(data) = zip.text(path) else { continue };
        bytes += data.len();
        if bytes > 32 * 1024 * 1024 {
            break;
        }
        if let Ok(mut part) = markup(&data, false) {
            part.title = path.clone();
            parts.push(part)
        }
    }
    if parts.is_empty() {
        return Err("No readable EPUB chapters");
    }
    Ok(Reader::new(Kind::Epub, parts))
}

fn odf<R: Read + Seek>(zip: &mut Archive<R>, stop: &dyn Fn() -> bool) -> Result<Reader> {
    let mime = zip.text("mimetype").unwrap_or_default();
    let content = zip.text("content.xml")?;
    let body = xml::parse(&content).find_map(|ev| match ev {
        Start(t) if matches!(t.qualified, "office:text" | "office:spreadsheet") => Some(t.name),
        _ => None,
    });
    if body == Some("text") || body.is_none() && mime.trim().ends_with(".text") {
        Ok(Reader::new(Kind::Odt, vec![markup(&content, true)?]))
    } else if body == Some("spreadsheet") || mime.trim().ends_with(".spreadsheet") {
        ods(&content, stop)
    } else {
        Err("Unsupported OpenDocument type")
    }
}

struct Pending {
    row: usize,
    col: usize,
    at: usize,
    source: String,
}

#[derive(Default)]
struct Grid {
    pending: Vec<Pending>,
    unanswered: usize,
    width: usize,
    fields: usize,
    text: String,
    rows: usize,
    col: usize,
    cost: usize,
}

impl Grid {
    fn new_row(&mut self, row: usize) -> Result<()> {
        if row >= 1_000_000 {
            return Err("Sheet row limit");
        }
        if self.rows <= row {
            self.cost += row - self.rows;
            if self.cost > 2_000_000 {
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
    fn cell(&mut self, index: usize, value: &str) -> Result<()> {
        if index >= 4096 || index < self.col || value.len() > 1_000_000 {
            return Err("Invalid sheet cell or column");
        }
        self.fields += index + 1 - self.col;
        self.cost += index + 1 - self.col + value.len() / 128;
        if self.cost > 2_000_000 || self.text.len() + value.len() > 32 * 1024 * 1024 {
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
        if self.unanswered <= formula::MAX_CELLS {
            self.pending.push(Pending {
                row: self.rows - 1,
                col,
                at: self.text.len(),
                source: if source.len() <= 32768 {
                    source.into()
                } else {
                    String::new()
                },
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
            || self.cost + extra > 2_000_000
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

fn column(reference: &str) -> Option<usize> {
    let mut n = 0usize;
    for c in reference.bytes().take_while(u8::is_ascii_alphabetic) {
        n = n
            .checked_mul(26)?
            .checked_add((c.to_ascii_uppercase() - b'A' + 1) as usize)?;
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

fn worksheet(s: &str, strings: &[String], stop: &dyn Fn() -> bool) -> Result<Grid> {
    let mut grid = Grid::default();
    let (mut val, mut formula) = (String::new(), String::new());
    let mut col = 0;
    let mut kind = Cow::Borrowed("");
    let mut field = "";
    let mut inside = false;
    let mut has_formula = false;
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
                grid.new_row(row)?
            }
            Start(t) if t.name == "c" => {
                inside = true;
                if grid.rows == 0 {
                    grid.new_row(0)?
                }
                col = t.attr("r").and_then(|x| column(&x)).unwrap_or(grid.col);
                kind = t.attr("t").unwrap_or_default();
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
                if val.is_empty() && has_formula {
                    grid.missing(col, &formula)?;
                    continue;
                }
                let value = match kind.as_ref() {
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
                grid.cell(col, value)?;
            }
            _ => {}
        }
    }
    Ok(grid)
}

fn xlsx<R: Read + Seek>(zip: &mut Archive<R>, stop: &dyn Fn() -> bool) -> Result<Reader> {
    let book = zip.text("xl/workbook.xml")?;
    let rels = zip.text("xl/_rels/workbook.xml.rels").unwrap_or_default();
    let mut links = HashMap::new();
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
    let sst = if zip.has("xl/sharedStrings.xml") {
        shared_strings(&zip.text("xl/sharedStrings.xml")?)
    } else {
        vec![]
    };
    let mut sheets = Vec::new();
    let mut cost = 0;
    for ev in xml::parse(&book) {
        if let Start(t) = ev
            && t.name == "sheet"
        {
            let n = sheets.len() + 1;
            let name = t
                .attr("name")
                .map_or_else(|| format!("Sheet{n}"), Cow::into_owned);
            let member = t
                .attr("id")
                .and_then(|id| links.get(id.as_ref()).cloned())
                .unwrap_or_else(|| format!("xl/worksheets/sheet{n}.xml"));
            if stop() {
                return Err("Reading cancelled");
            }
            let grid = worksheet(&zip.text(&member)?, &sst, stop)?;
            cost += grid.cost;
            if cost > 4_000_000 || n > 256 {
                return Err("Workbook cell or sheet limit");
            }
            sheets.push((name, grid))
        }
    }
    if sheets.is_empty() {
        return Err("Workbook has no sheets");
    }
    finish_book(Kind::Xlsx, sheets, stop)
}

fn finish_book(
    kind: Kind,
    mut sheets: Vec<(String, Grid)>,
    stop: &dyn Fn() -> bool,
) -> Result<Reader> {
    let counts = formula::resolve(&mut sheets, stop)?;
    let mut parts = Vec::with_capacity(sheets.len());
    let mut remaining = 4_000_000usize.saturating_sub(sheets.iter().map(|(_, g)| g.cost).sum());
    for (name, mut grid) in sheets {
        if stop() {
            return Err("Reading cancelled");
        }
        grid.pad(&mut remaining);
        parts.push(grid.finish(&name))
    }
    let mut reader = Reader::new(kind, parts);
    reader.formula_counts = counts;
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

fn ods(data: &str, stop: &dyn Fn() -> bool) -> Result<Reader> {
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
                repeat = t
                    .attr("number-columns-repeated")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                raw = [
                    "string-value",
                    "date-value",
                    "time-value",
                    "boolean-value",
                    "value",
                ]
                .iter()
                .find_map(|key| t.attr(key))
                .unwrap_or_default();
                formula = t
                    .attr("formula")
                    .map_or_else(String::new, |src| odf_formula(&src));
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
                    if grid.cost > 2_000_000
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
                if cost > 4_000_000 || sheets.len() >= 256 {
                    return Err("Workbook cell or sheet limit");
                }
                sheets.push((std::mem::take(&mut title), std::mem::take(&mut grid)));
            }
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err("No readable OpenDocument sheets");
    }
    finish_book(Kind::Ods, sheets, stop)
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
}
