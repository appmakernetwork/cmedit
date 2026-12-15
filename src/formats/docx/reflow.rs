//! Lightweight Word reading view. Preserve the paragraph-to-page
//! correspondence without loading a style sheet, diagrams or fonts.
use super::node::{self, Element, Ns};
use crate::formats::{
    Section,
    rtf::{Align, Content, Paragraph, Run},
    zip::Result,
};

#[derive(Default)]
struct Word {
    text: Content,
    par: Paragraph,
    bullet: bool,
    heading: bool,
    start: usize,
}

impl Word {
    fn close(&mut self) {
        self.text.close(self.par, Some(self.start));
        self.par = Paragraph::default();
        self.heading = false;
        self.bullet = false;
    }
    fn page(&mut self, table: bool) {
        self.close();
        self.text.page();
        self.par.space_after = !table;
    }
    fn properties(&mut self, p: &Element<'_>, table: bool) {
        if p.flag("pageBreakBefore") == Some(true) {
            self.page(table);
        }
        self.heading = super::style::heading_size(&p.get("pStyle")).is_some();
        self.par.align = match p.get("jc").as_ref() {
            "center" => Align::Center,
            "right" | "end" => Align::Right,
            _ => Align::Left,
        };
        let mut left = 0;
        let mut first = 0;
        if let Some(ind) = p.child("ind") {
            left = ind
                .int("left")
                .or_else(|| ind.int("start"))
                .unwrap_or(0)
                .clamp(0, 20000);
            first = if let Some(n) = ind.int("hanging") {
                -n.clamp(0, 20000)
            } else {
                ind.int("firstLine").unwrap_or(0).clamp(0, 20000)
            };
        }
        if let Some(list) = p.child("numPr") {
            self.bullet = true;
            self.par.space_after = false;
            if left == 0 {
                left = 360 * (1 + list.num("ilvl").unwrap_or(0).clamp(0, 8));
            }
            if first == 0 {
                first = -360;
            }
        }
        self.par.indent(left, first);
    }
    fn put(&mut self, s: &str, run: Run) {
        if s.is_empty() {
            return;
        }
        if self.bullet && !self.text.pending() {
            self.text.text("• ", Run::default());
        }
        self.text.text(s, run);
    }
    fn walk(&mut self, e: &Element<'_>, table: bool, mut run: Run) {
        if self.text.cut || (e.ns == Ns::Markup && e.name == "Fallback") {
            return;
        }
        let mut in_table = table;
        if e.ns == Ns::Word {
            match e.name {
                "del" | "delText" | "moveFrom" | "drawing" | "pict" | "object" | "sdtPr"
                | "sdtEndPr" | "pPr" | "rPr" | "instrText" | "txbxContent" | "sectPr"
                | "rPrChange" | "pPrChange" | "footnoteReference" | "endnoteReference"
                | "commentReference" | "tblPr" | "tcPr" | "trPr" => return,
                "p" => {
                    if !table {
                        self.close();
                        self.start = e.origin;
                        self.par.space_after = true;
                    }
                    if let Some(p) = e.child("pPr") {
                        self.properties(p, table);
                    }
                    run.style.bold = self.heading;
                }
                "tbl" => {
                    self.close();
                    in_table = true;
                }
                "tr" => {
                    self.close();
                    self.start = e.row_origin();
                    let mut cells = 0;
                    for child in &e.children {
                        if child.ns == Ns::Word && child.name == "tc" {
                            if cells > 0 {
                                self.put("\t", Run::default());
                            }
                            cells += 1;
                        }
                        self.walk(child, true, run);
                    }
                    self.close();
                    return;
                }
                "r" => {
                    let pr = e.child("rPr").unwrap_or(e);
                    if pr.flag("vanish") == Some(true) {
                        return;
                    }
                    run = Run::default();
                    run.style.bold = pr
                        .num("sz")
                        .filter(|n| *n > 0)
                        .map_or(self.heading, |n| n >= 28);
                    for a in &pr.children {
                        if a.ns != Ns::Word {
                            continue;
                        }
                        match a.name {
                            "b" | "bCs" => run.style.bold |= a.on(),
                            "i" | "iCs" => run.style.italic = a.on(),
                            "strike" | "dstrike" => run.style.strike = a.on(),
                            "u" => run.style.underline = a.val() != "none",
                            "color" => run.color = Run::rgb(&a.val()),
                            _ => {}
                        }
                    }
                }
                "tab" | "ptab" => self.put("\t", run),
                "br" if e.attr("type") == "page" => self.page(table),
                "br" | "cr" => {
                    self.put("\n", run);
                }
                "noBreakHyphen" => self.put("‑", run),
                "sym" => self.put("•", run),
                _ => {}
            }
        }
        if matches!(e.ns, Ns::Word | Ns::Math) && e.name == "t" {
            self.put(&e.text, run);
        }
        for child in &e.children {
            self.walk(child, in_table, run);
        }
        if e.ns == Ns::Word && e.name == "p" && !table {
            self.close();
        }
    }
}
pub(in crate::formats) fn read(text: &str, stop: &dyn Fn() -> bool) -> Result<Section> {
    let mut book = Word::default();
    node::reflow_body(text, stop, |e| {
        book.walk(&e, false, Run::default());
        Ok(())
    })?;
    book.close();
    Ok(book.text.finish("Document"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn breaks_share_an_origin_and_merged_cells_still_consume_ordinals() {
        let doc = "<w:document><w:body><w:p><w:r><w:t>a</w:t><w:br/><w:t>b</w:t></w:r></w:p>
                   <w:tbl><w:tr><w:tc><w:tcPr><w:vMerge w:val='restart'/></w:tcPr><w:p><w:r><w:t>first</w:t></w:r></w:p></w:tc></w:tr>
                   <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
                   <w:tc><w:p><w:r><w:t>other</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
                   <w:p><w:r><w:t>end</w:t></w:r></w:p></w:body></w:document>";
        let layout = read(doc, &|| false).unwrap().formatted.unwrap();
        let lines: Vec<_> = (0..layout.paragraphs().len())
            .map(|i| layout.origin(i))
            .collect();
        assert_eq!(lines, [0, 0, 1, 3, 4]);
    }
    #[test]
    fn shorthand_applies_to_reflow_only_and_honours_inner_namespaces() {
        let doc = "<w:document xmlns:w='office'><w:body><w:p><w:r><w:t>read</w:t>\
                   <w:t xmlns:w='urn:foreign'>skip</w:t></w:r></w:p></w:body></w:document>";
        assert_eq!(read(doc, &|| false).unwrap().body.text(), "read");
        assert!(node::body(doc, &|| false, |_| Ok(())).is_err());
        assert!(read(&doc.replace("'office'", "'urn:foreign'"), &|| false).is_err());
    }
    #[test]
    fn a_missing_heading_style_does_not_change_the_default() {
        let pkg = super::super::package::Package::default();
        let mut sheet = super::super::style::Sheet::new(&pkg, None, &|_, _, _| None);
        let p = node::tree("<w:pPr><w:pStyle w:val='Heading 1'/></w:pPr>").unwrap();
        let before = sheet.paragraph(None).run.size;
        let heading = sheet.paragraph(Some(&p)).run;
        assert_eq!(heading.size, 16.);
        assert_eq!(sheet.paragraph(None).run.size, before);
        let direct = node::tree("<w:rPr><w:sz w:val='20'/></w:rPr>").unwrap();
        assert_eq!(sheet.run(&heading, Some(&direct)).size, 10.);
    }
}
