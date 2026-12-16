//! Map the visible text of one EPUB spine member onto formatted paragraphs.
use super::prose::Prose;
use crate::formats::{
    Section,
    rtf::{Align, Run},
    xml::{self, Event::*},
    zip::Result,
};

fn block(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "li"
            | "blockquote"
            | "pre"
            | "section"
            | "article"
            | "aside"
            | "header"
            | "footer"
            | "nav"
            | "figure"
            | "figcaption"
            | "dd"
            | "dt"
            | "dl"
            | "ul"
            | "ol"
            | "table"
            | "tr"
            | "caption"
            | "address"
            | "main"
            | "body"
            | "hgroup"
            | "details"
            | "summary"
            | "center"
    )
}
fn skip(name: &str) -> bool {
    matches!(
        name,
        "head" | "script" | "style" | "svg" | "template" | "noscript" | "rt" | "rp"
    )
}

#[derive(Default)]
struct Html {
    doc: Prose,
    pre: usize,
    quote: usize,
    lists: Vec<(bool, usize)>,
    cells: usize,
    tight: bool,
}
impl Html {
    fn close(&mut self) {
        self.doc.par.left += 3 * self.quote.min(128) as i16;
        self.doc.close(self.tight);
        self.doc.marker.clear();
        self.tight = false;
    }
    fn text(&mut self, text: &str, run: Run) {
        if self.pre > 0 {
            for c in text.chars() {
                if self.doc.body.cut {
                    break;
                }
                self.doc.literal(c, run)
            }
        } else {
            self.doc.collapsed(text, run);
        }
    }
    fn open(&mut self, t: xml::Tag<'_>, run: &mut Run) -> Result<()> {
        let name = t.name;
        if block(name) {
            self.close();
            if let Some(align) = t.attr("align") {
                self.doc.par.align = match align.to_ascii_lowercase().as_str() {
                    "center" => Align::Center,
                    "right" => Align::Right,
                    _ => Align::Left,
                }
            }
        }
        match name {
            "b" | "strong" => run.style.bold = true,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                run.style.bold = true;
                self.doc.par.half_points = match name {
                    "h1" => 36,
                    "h2" => 32,
                    "h3" => 30,
                    _ => 28,
                };
            }
            "i" | "em" | "cite" | "dfn" | "var" => run.style.italic = true,
            "u" | "ins" => run.style.underline = true,
            "s" | "del" | "strike" => run.style.strike = true,
            "br" => self.doc.literal('\n', *run),
            "hr" => {
                self.close();
                self.doc.body.rule();
            }
            "img" => {
                if let Some(alt) = t.attr("alt").filter(|s| !s.trim().is_empty()) {
                    self.doc.literal('[', *run);
                    self.text(alt.trim(), *run);
                    self.doc.literal(']', *run);
                }
            }
            "pre" => self.pre += 1,
            "blockquote" => self.quote += 1,
            "center" => self.doc.par.align = Align::Center,
            "ol" | "ul" => {
                if self.lists.len() >= 128 {
                    return Err("EPUB list depth");
                }
                self.lists.push((name == "ol", 0));
            }
            "li" => {
                self.doc.marker = match self.lists.last_mut() {
                    Some((true, n)) => {
                        *n += 1;
                        format!("{n}. ")
                    }
                    _ => "• ".into(),
                };
                self.tight = true;
                self.doc
                    .par
                    .indent(360 * self.lists.len().max(1) as i32, -360);
            }
            "tr" => {
                self.tight = true;
                self.cells = 0;
            }
            "td" | "th" if self.cells > 0 => self.doc.literal('\t', *run),
            _ => {}
        }
        Ok(())
    }
    fn end(&mut self, name: &str) {
        if block(name) {
            self.close();
        }
        match name {
            "ol" | "ul" => {
                self.lists.pop();
            }
            "pre" => self.pre = self.pre.saturating_sub(1),
            "blockquote" => self.quote = self.quote.saturating_sub(1),
            "td" | "th" => self.cells += 1,
            _ => {}
        }
    }
}
pub(in crate::formats) fn read(input: &str, stop: &dyn Fn() -> bool) -> Result<Option<Section>> {
    let mut book = Html::default();
    let mut stack = vec![];
    let mut run = Run::default();
    let mut skipped = 0usize;
    let mut title = String::new();
    let (mut heading, mut body) = (false, false);
    for (i, ev) in xml::parse(input).enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Reading cancelled");
        }
        if book.doc.body.cut {
            break;
        }
        match ev {
            Start(t) => {
                if t.name == "body" {
                    body = true;
                }
                if !body && t.name == "title" && title.is_empty() {
                    heading = true;
                }
                if skipped > 0 || skip(t.name) || heading {
                    skipped += 1;
                    continue;
                }
                if stack.len() >= 128 {
                    return Err("EPUB markup nested too deeply");
                }
                stack.push(run);
                book.open(t, &mut run)?;
            }
            End(n) => {
                if n == "title" {
                    heading = false;
                }
                if skipped > 0 {
                    skipped -= 1;
                    continue;
                }
                book.end(n);
                run = stack.pop().unwrap_or_default();
            }
            Text(s) if heading && title.len() < 480 => title.extend(s.chars().take(120)),
            Text(s) if skipped == 0 => book.text(&s, run),
            _ => {}
        }
    }
    book.close();
    let mut part = book.doc.body.finish("");
    if part.formatted.as_ref().unwrap().count == 0 {
        return Ok(None);
    }
    let mut title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        title = part
            .body
            .chars_from(crate::buffer::Pos::ZERO)
            .take(60)
            .collect::<String>()
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
    }
    part.title = title.chars().take(60).collect();
    Ok(Some(part))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer::{Buffer, Pos},
        document::Document,
        editor::Editor,
        formats::{Kind, Reader},
        input::{Key, Nav},
        render::{Screen, Style, draw},
    };

    #[test]
    fn heading_sizes_do_not_insert_extra_cell_rows_or_leak_into_body_text() {
        for (i, size) in [36, 32, 30, 28, 28, 28].into_iter().enumerate() {
            let n = i + 1;
            let src = format!("<body><h{n}>Title</h{n}><p>Body</p></body>");
            let mut part = read(&src, &|| false).unwrap().unwrap();
            let flow = part.formatted.as_mut().unwrap();
            assert_eq!(flow.paragraphs()[0].half_points, size);
            assert_eq!(flow.paragraphs()[1].half_points, 0);
            assert_eq!(flow.fit(&part.body, 80, 4).text(), "Title\n\nBody\n");
            assert_eq!(flow.fit(&part.body, 4, 4).text(), "Titl\ne\n\nBody\n");
        }
    }

    fn book() -> Reader {
        let mut parts = vec![];
        for name in ["First", "第二", "End"] {
            let body = (1..=6)
                .map(|i| format!("<p><b>{name}</b> item {i}</p>"))
                .collect::<String>();
            let src = format!(
                "<html><head><title> {name}   title  </title></head><body>{body}</body></html>"
            );
            let part = read(&src, &|| false).unwrap().unwrap();
            assert_eq!(part.title, format!("{name} title"));
            parts.push(part);
        }
        let mut r = Reader::new(Kind::Epub, parts);
        r.listing = Some(Buffer::new("Archive contents"));
        r
    }
    #[test]
    fn continuous_view_preserves_chapter_boundaries_for_search_and_export() {
        let r = book();
        let export = r.export();
        let mut e = Editor::new(11, 50, Default::default());
        e.loaded(Document::reader(r));
        assert_eq!(e.doc().buffer.lines(), 36);
        assert_eq!(e.doc().buffer, export);
        let part = |e: &Editor| e.doc().reader.as_ref().unwrap().current;
        e.update(Key::Char('n'));
        assert_eq!(e.status, "第二 title");
        assert_eq!(part(&e), 1);
        assert_eq!(e.doc().top.line, 12);
        let mut s = Screen::default();
        draw(&e, &mut s);
        assert!(s.line_text(1).starts_with("第二 item 1"));
        assert!(matches!(s.cells[s.cols].style,Style::Rich(style,_) if style.bold));
        e.update(Key::Nav(Nav::Down, Default::default()));
        e.update(Key::Char('p'));
        assert_eq!(e.doc().top.line, 12);
        e.update(Key::Char('['));
        assert_eq!(part(&e), 0);
        e.scroll_to(24);
        assert_eq!(part(&e), 2);
        e.update(Key::Nav(Nav::Up, Default::default()));
        assert_eq!(part(&e), 1);
        let remembered = e.doc().reading_position();
        assert_eq!(
            (remembered.unit, remembered.line, remembered.after),
            (1, 5, 1)
        );
        e.update(Key::Nav(Nav::Home, Default::default()));
        e.doc_mut().set_place(remembered);
        assert_eq!(e.doc().top.line, 23);
        e.search.term = "item 1".into();
        e.find(false, true);
        assert_eq!(part(&e), 2);
        assert_eq!(e.doc().clipboard_text(), "item 1");
        e.find(true, false);
        assert_eq!(part(&e), 1);
        assert_eq!(e.doc().clipboard_text(), "item 1");
        e.update(Key::Alt('t'));
        assert_eq!(e.doc().buffer.text(), "Archive contents");
        e.update(Key::Alt('t'));
        assert_eq!(e.doc().top.line, 12);
        e.doc_mut().select(Pos::new(10, 6), Pos::new(12, 2));
        e.update(Key::Ctrl('c'));
        assert_eq!(e.clipboard, "item 6\n\n第二");
        e.update(Key::Ctrl('a'));
        e.update(Key::Ctrl('c'));
        assert_eq!(e.clipboard, export.text());
        assert_eq!(e.doc().reader.as_ref().unwrap().export(), export);
        assert!(!e.doc().modified());
    }
    #[test]
    fn chapter_text_is_bounded_styled_and_drops_non_body_subtrees() {
        let source = "<html><head><title> Heading </title></head><body><ol><li>one</li><li>two</li></ol><p> <i>word</i> <b>bold</b><script>hidden</script><img alt='photo' src='https://invalid'/></p><pre>  code\n  indent</pre></body></html>";
        let part = read(source, &|| false).unwrap().unwrap();
        assert_eq!(part.title, "Heading");
        assert_eq!(
            part.body.text(),
            "1. one\n2. two\nword bold[photo]\n  code\n  indent"
        );
        assert_eq!(part.spans.len(), 2);
        assert!(read("<div><p/></div>", &|| false).unwrap().is_none());
        assert!(read(source, &|| true).is_err());
    }
}
