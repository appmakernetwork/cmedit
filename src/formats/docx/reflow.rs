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
    line: usize,
    start: usize,
}

impl Word {
    fn close(&mut self) {
        self.text.close(self.par, Some(self.start));
        self.par = Paragraph::default();
        self.heading = false;
        self.bullet = false;
        self.start = self.line;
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
        let name = p.get("pStyle").replace(' ', "").to_ascii_lowercase();
        self.heading = matches!(name.as_str(), "title" | "subtitle") || name.starts_with("heading");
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
        if self.text.cut {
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
                    self.line += 1;
                    self.start = self.line;
                    return;
                }
                "r" => {
                    let pr = e.child("rPr").unwrap_or(e);
                    if pr.flag("vanish") == Some(true) || pr.flag("webHidden") == Some(true) {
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
                    if e.attr("type") != "column" {
                        self.line += 1;
                    }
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
            self.line += 1;
            self.start = self.line;
        }
    }
}
pub(in crate::formats) fn read(text: &str, stop: &dyn Fn() -> bool) -> Result<Section> {
    let mut book = Word::default();
    node::body(text, stop, |e| {
        book.walk(&e, false, Run::default());
        Ok(())
    })?;
    book.close();
    Ok(book.text.finish("Document"))
}
