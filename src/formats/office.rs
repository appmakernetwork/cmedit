//! ZIP-based readers. Content is selected by archive members, never by a
//! filename extension. Unsupported mappings fall back to a read-only listing.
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
    let mut zip = Archive::open(input)?;
    let result = if zip.has("word/document.xml") {
        zip.text("word/document.xml")
            .and_then(|s| docx(&s))
            .map(|doc| Reader::new(Kind::Docx, vec![doc]))
    } else if zip.has("xl/workbook.xml") {
        xlsx(&mut zip)
    } else if zip.has("META-INF/container.xml") {
        epub(&mut zip)
    } else if zip.has("content.xml") && zip.has("mimetype") {
        odf(&mut zip)
    } else {
        return Ok(Reader::new(
            Kind::Zip,
            vec![Section::text("Archive", &zip.listing())],
        ));
    };
    match result {
        Ok(mut reader) => {
            reader.listing = Some(Buffer::from_file(&zip.listing()).0);
            Ok(reader)
        }
        Err(msg) => Ok(Reader::new(
            Kind::Zip,
            vec![Section::text(
                "Archive",
                &format!("⚠ {msg}\n{}", zip.listing()),
            )],
        )),
    }
}

fn docx(text: &str) -> Result<Section> {
    let mut out = TextBuilder::default();
    let mut in_text = false;
    let mut table = 0usize;
    let mut ignored = 0usize;
    let mut style = Emphasis::default();
    let mut body = false;
    for event in xml::parse(text) {
        match event {
            Start(t) if matches!(t.name, "del" | "moveFrom" | "drawing" | "pict" | "object") => {
                ignored += 1
            }
            End("del" | "moveFrom" | "drawing" | "pict" | "object") => {
                ignored = ignored.saturating_sub(1)
            }
            _ if ignored > 0 => continue,
            Start(t) => match t.name {
                "body" => body = true,
                "tbl" => table += 1,
                "tc" if !out.text.ends_with('\n') && !out.text.is_empty() => out.push('\t', style),
                "t" => in_text = true,
                "r" => style = Emphasis::default(),
                "b" | "i" | "u" | "strike" => {
                    let on = !matches!(
                        t.attr("val").as_deref(),
                        Some("0" | "false" | "none" | "off")
                    );
                    match t.name {
                        "b" => style.bold = on,
                        "i" => style.italic = on,
                        "u" => style.underline = on,
                        _ => style.strike = on,
                    }
                }
                "tab" => out.push('\t', style),
                "br" | "cr" => out.push('\n', style),
                _ => {}
            },
            Text(s) if in_text => {
                for c in s.chars() {
                    out.push(c, style)
                }
            }
            End("t") => in_text = false,
            End("tbl") => table = table.saturating_sub(1),
            End("tr") => out.push('\n', Emphasis::default()),
            End("p") if table == 0 => out.push('\n', Emphasis::default()),
            _ => {}
        }
    }
    if !body {
        return Err("DOCX has no document body");
    }
    Ok(out.finish("Document"))
}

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

fn epub<R: Read + Seek>(zip: &mut Archive<R>) -> Result<Reader> {
    let container = zip.text("META-INF/container.xml")?;
    let package = xml::parse(&container)
        .find_map(|ev| match ev {
            Start(t) if t.name == "rootfile" => t.attr("full-path").map(Cow::into_owned),
            _ => None,
        })
        .ok_or("EPUB root package missing")?;
    let source = zip.text(&package)?;
    let mut manifest = HashMap::new();
    let mut spine = vec![];
    for ev in xml::parse(&source) {
        if let Start(t) = ev {
            if t.name == "item"
                && manifest.len() < 16384
                && let (Some(id), Some(href)) = (t.attr("id"), t.attr("href"))
                && let Some(path) = resolve(&package, &href)
            {
                manifest.insert(id.into_owned(), path);
            } else if t.name == "itemref"
                && spine.len() < 512
                && let Some(id) = t.attr("idref")
            {
                spine.push(id.into_owned())
            }
        }
    }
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

fn odf<R: Read + Seek>(zip: &mut Archive<R>) -> Result<Reader> {
    let mime = zip.text("mimetype")?;
    let content = zip.text("content.xml")?;
    if mime.ends_with(".text") {
        Ok(Reader::new(Kind::Odt, vec![markup(&content, true)?]))
    } else if mime.ends_with(".spreadsheet") {
        ods(&content)
    } else {
        Err("Unsupported OpenDocument type")
    }
}

#[derive(Default)]
struct Grid {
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
        self.cost += index + 1 - self.col + value.len() / 128;
        if self.cost > 2_000_000 || self.text.len() + value.len() > 32 * 1024 * 1024 {
            return Err("Sheet exceeds cell or text limit");
        }
        let n = index + 1 - self.col - usize::from(self.col == 0);
        self.text.extend(std::iter::repeat_n(',', n));
        self.text.push_str(&quote(value, ','));
        self.col = index + 1;
        Ok(())
    }
    fn finish(self, name: &str) -> Section {
        Section {
            title: name.into(),
            body: Buffer::new(&self.text),
            spans: vec![],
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

fn worksheet(s: &str, strings: &[String]) -> Result<Grid> {
    let mut grid = Grid::default();
    let (mut val, mut formula) = (String::new(), String::new());
    let mut col = 0;
    let mut kind = Cow::Borrowed("");
    let mut field = "";
    let mut inside = false;
    for ev in xml::parse(s) {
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
                formula.clear()
            }
            Start(t) if inside && matches!(t.name, "v" | "t" | "f") => field = t.name,
            End("v" | "t" | "f") => field = "",
            Text(s) if field == "f" => formula.push_str(&s),
            Text(s) if field == "t" || field == "v" => val.push_str(&s),
            End("c") if inside => {
                let value = if val.is_empty() && !formula.is_empty() {
                    val = format!("={formula}");
                    &val
                } else {
                    match kind.as_ref() {
                        "s" => val
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| strings.get(i))
                            .map_or("", String::as_str),
                        "b" => {
                            if val == "1" {
                                "TRUE"
                            } else {
                                "FALSE"
                            }
                        }
                        _ => val.as_str(),
                    }
                };
                grid.cell(col, value)?;
                inside = false;
            }
            _ => {}
        }
    }
    Ok(grid)
}

fn xlsx<R: Read + Seek>(zip: &mut Archive<R>) -> Result<Reader> {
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
            let grid = worksheet(&zip.text(&member)?, &sst)?;
            cost += grid.cost;
            if cost > 4_000_000 || n > 256 {
                return Err("Workbook cell or sheet limit");
            }
            sheets.push(grid.finish(&name))
        }
    }
    if sheets.is_empty() {
        return Err("Workbook has no sheets");
    }
    Ok(Reader::new(Kind::Xlsx, sheets))
}

fn ods(data: &str) -> Result<Reader> {
    let mut sheets = Vec::new();
    let mut grid = Grid::default();
    let mut title = String::new();
    let (mut in_cell, mut in_p) = (false, false);
    let mut value = String::new();
    let mut raw = Cow::Borrowed("");
    let mut repeat = 1;
    let mut rows = 1;
    let mut row_start = 0;
    let mut cost = 0;
    for ev in xml::parse(data) {
        match ev {
            Start(t) if t.name == "table" => {
                title = t.attr("name").unwrap_or_default().into_owned()
            }
            Start(t) if t.name == "table-row" => {
                rows = t
                    .attr("number-rows-repeated")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 100000);
                grid.new_row(grid.rows)?;
                row_start = grid.text.len();
            }
            Start(t) if matches!(t.name, "table-cell" | "covered-table-cell") => {
                repeat = t
                    .attr("number-columns-repeated")
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 4096);
                raw = t
                    .attr("value")
                    .or_else(|| t.attr("date-value"))
                    .or_else(|| t.attr("boolean-value"))
                    .unwrap_or_default();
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
            End("table-cell" | "covered-table-cell") => {
                let s = if value.is_empty() {
                    raw.as_ref()
                } else {
                    &value
                };
                for _ in 0..repeat {
                    grid.cell(grid.col, s)?
                }
                in_cell = false;
            }
            End("table-row") if rows > 1 => {
                let body = grid
                    .text
                    .get(row_start..)
                    .ok_or("Invalid ODS row")?
                    .to_string();
                if !body.trim_matches(',').is_empty() {
                    let n = rows - 1;
                    grid.cost += n * (grid.col + body.len() / 128);
                    if grid.cost > 2_000_000
                        || (body.len() + 1).saturating_mul(n)
                            > 32 * 1024 * 1024 - grid.text.len().min(32 * 1024 * 1024)
                    {
                        return Err("ODS repetition limit");
                    }
                    for _ in 0..n {
                        grid.new_row(grid.rows)?;
                        grid.text.push_str(&body)
                    }
                }
            }
            End("table") => {
                cost += grid.cost;
                if cost > 4_000_000 || sheets.len() >= 256 {
                    return Err("Workbook cell or sheet limit");
                }
                sheets.push(std::mem::take(&mut grid).finish(&title));
            }
            _ => {}
        }
    }
    if sheets.is_empty() {
        return Err("No readable OpenDocument sheets");
    }
    Ok(Reader::new(Kind::Ods, sheets))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn docx_run_spacing_and_tables() {
        let d=docx("<w:body><w:p><w:r><w:b/><w:t>Hello</w:t></w:r><w:r><w:t> world</w:t></w:r></w:p><tbl><tr><tc><p><t>A</t></p></tc><tc><p><t>B</t></p></tc></tr></tbl></w:body>").unwrap();
        assert_eq!(d.body.text(), "Hello world\nA\tB");
        assert_eq!(d.spans[0].end, 5);
    }
    #[test]
    fn sheet_gaps_cached_values_and_formulas() {
        let xml = r#"<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1"><f>1+1</f><v>2</v></c></row><row r="3"><c r="B3"><f>SUM(C1:C2)</f></c></row>"#;
        let grid = worksheet(xml, &["a,b".into()]).unwrap();
        assert_eq!(grid.text, "\"a,b\",,2\n\n,=SUM(C1:C2)");
        assert!(worksheet("<row r='99999999'/>", &[]).is_err());
    }
    #[test]
    fn ods_repeated_cells() {
        let data = "<table name='A'><table-row><table-cell number-columns-repeated='2'><p>hello</p></table-cell><table-cell value='2'/></table-row></table>";
        assert_eq!(ods(data).unwrap().parts[0].body.text(), "hello,hello,2");
    }
}
