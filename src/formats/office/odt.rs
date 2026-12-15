//! OpenDocument text. Only the automatic styles in content.xml participate
//! in the reading view. Character styles inherit from the enclosing span.
use super::prose::Prose;
use crate::formats::{
    Section,
    rtf::{Align, Paragraph, Run},
    xml::{self, Event::*, Tag},
    zip::Result,
};
use std::{borrow::Cow, collections::HashMap};

#[derive(Clone, Copy, Default)]
struct Font {
    run: Run,
    large: bool,
}
impl Font {
    fn visible(mut self) -> Run {
        self.run.style.bold |= self.large;
        self.run
    }
}

#[derive(Default)]
struct Style<'a> {
    parent: Option<Cow<'a, str>>,
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    color: Option<Option<[u8; 3]>>,
    large: Option<bool>,
    align: Option<Align>,
    left: Option<i32>,
    first: Option<i32>,
}
type Styles<'a> = HashMap<Cow<'a, str>, Style<'a>>;

pub(super) fn twips(value: &str) -> Option<i32> {
    let v = value.trim();
    let end = v
        .bytes()
        .take_while(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
        .count();
    let scale = match v[end..].trim().to_ascii_lowercase().as_str() {
        "in" | "\"" => 1440.0,
        "cm" => 566.929,
        "mm" => 56.6929,
        "pc" => 240.0,
        "px" => 15.0,
        _ => 20.0,
    };
    let n = v[..end].parse::<f64>().ok()?;
    Some((n * scale).round_ties_even().clamp(-20000., 20000.) as i32)
}

impl Style<'_> {
    fn props(&mut self, tag: Tag<'_>) {
        for (key, value) in tag.attributes().take(128) {
            let v = &*value;
            match xml::local(key) {
                "font-weight" => self.bold = Some(!matches!(v, "normal" | "inherit")),
                "font-style" => self.italic = Some(!matches!(v, "normal" | "inherit")),
                "text-underline-style" => self.underline = Some(v != "none"),
                "text-line-through-style" => self.strike = Some(v != "none"),
                "color" => self.color = Some(Run::rgb(v.trim().trim_start_matches('#'))),
                "font-size" if !v.trim().ends_with('%') => {
                    if let Some(t) = twips(v) {
                        self.large = Some(t >= 280);
                    }
                }
                "text-align" => {
                    self.align = Some(match v.to_ascii_lowercase().as_str() {
                        "center" => Align::Center,
                        "right" | "end" => Align::Right,
                        _ => Align::Left,
                    })
                }
                "margin-left" => self.left = twips(v).or(self.left),
                "text-indent" => self.first = twips(v).or(self.first),
                _ => {}
            }
        }
    }
}

fn styles<'a>(xml: &'a str, stop: &dyn Fn() -> bool) -> Result<Styles<'a>> {
    let mut map = Styles::new();
    let mut style = None;
    for (i, ev) in xml::parse(xml).enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Reading cancelled");
        }
        match ev {
            Start(t) if t.name == "body" => break,
            Start(t) if t.name == "style" => {
                style = None;
                if let Some(name) = t.attr("name").filter(|v| v.len() <= 512 && !v.is_empty()) {
                    if map.len() >= 16384 {
                        return Err("Too many OpenDocument styles");
                    }
                    let parent = t.attr("parent-style-name").filter(|v| v.len() <= 512);
                    let entry = map.entry(name).or_default();
                    *entry = Style {
                        parent,
                        ..Default::default()
                    };
                    style = Some(entry);
                }
            }
            Start(t) if matches!(t.name, "text-properties" | "paragraph-properties") => {
                if let Some(ref mut s) = style {
                    s.props(t);
                }
            }
            End("style") => style = None,
            _ => {}
        }
    }
    Ok(map)
}

fn resolve(
    styles: &Styles<'_>,
    t: Tag<'_>,
    mut font: Font,
    mut par: Option<&mut Paragraph>,
) -> Font {
    let Some(name) = t.attr("style-name").filter(|v| v.len() <= 512) else {
        return font;
    };
    // Resolve properties from the inside out. The first explicit value
    // wins. Each lookup is bounded, even on cyclic parent relationships.
    let mut props = Style::default();
    let mut current = styles.get(name.as_ref());
    for _ in 0..=16 {
        let Some(s) = current else { break };
        props.bold = props.bold.or(s.bold);
        props.italic = props.italic.or(s.italic);
        props.underline = props.underline.or(s.underline);
        props.strike = props.strike.or(s.strike);
        props.large = props.large.or(s.large);
        props.color = props.color.or(s.color);
        props.align = props.align.or(s.align);
        props.left = props.left.or(s.left);
        props.first = props.first.or(s.first);
        current = s.parent.as_deref().and_then(|p| styles.get(p));
    }
    let style = &mut font.run.style;
    style.bold = props.bold.unwrap_or(style.bold);
    style.italic = props.italic.unwrap_or(style.italic);
    style.underline = props.underline.unwrap_or(style.underline);
    style.strike = props.strike.unwrap_or(style.strike);
    font.large = props.large.unwrap_or(font.large);
    font.run.color = props.color.unwrap_or(font.run.color);
    if let Some(p) = &mut par {
        p.align = props.align.unwrap_or(p.align);
        p.indent(
            props.left.unwrap_or(i32::from(p.left) * 120),
            props.first.unwrap_or(i32::from(p.first) * 120),
        );
    }
    font
}

fn skip(name: &str) -> bool {
    matches!(
        name,
        "automatic-styles"
            | "styles"
            | "font-face-decls"
            | "scripts"
            | "forms"
            | "note"
            | "annotation"
            | "tracked-changes"
            | "sequence-decls"
            | "user-field-decls"
            | "variable-decls"
            | "binary-data"
            | "object"
            | "image"
    )
}
pub(in crate::formats) fn read(input: &str, stop: &dyn Fn() -> bool) -> Result<Section> {
    let styles = styles(input, stop)?;
    let mut doc = Prose::default();
    let mut skipped = 0usize;
    let mut font = Font::default();
    let mut spans = Vec::new();
    let mut lists = 0usize;
    let mut item = None;
    let mut tables = Vec::new();
    for (i, event) in xml::parse(input).enumerate() {
        if i.is_multiple_of(1024) && stop() {
            return Err("Reading cancelled");
        }
        if doc.body.cut {
            break;
        }
        let tight = lists > 0 || !tables.is_empty();
        match event {
            Start(t) if skipped > 0 || skip(t.name) => skipped += 1,
            End(_) if skipped > 0 => skipped -= 1,
            _ if skipped > 0 => {}
            Text(s) => doc.collapsed(&s, font.visible()),
            Start(t) => match t.name {
                "p" | "h" => {
                    if tables.is_empty() {
                        doc.close(tight);
                        if let Some(p) = item {
                            doc.par = p;
                        }
                    }
                    font = resolve(&styles, t, Font::default(), Some(&mut doc.par));
                    if t.name == "h" {
                        font.large = true;
                    }
                }
                "span" | "a" => {
                    if spans.len() >= 128 {
                        return Err("OpenDocument span depth");
                    }
                    spans.push(font);
                    if t.name == "span" {
                        font = resolve(&styles, t, font, None);
                    }
                }
                "tab" => doc.literal('\t', font.visible()),
                "line-break" => doc.literal('\n', font.visible()),
                "s" => {
                    let count = t
                        .attr("c")
                        .and_then(|n| n.parse::<i32>().ok())
                        .unwrap_or(1)
                        .clamp(1, 200);
                    for _ in 0..count {
                        doc.literal(' ', font.visible());
                    }
                }
                "list" => {
                    doc.close(tight);
                    lists += 1;
                }
                "list-item" => {
                    doc.close(tight);
                    doc.marker = "• ".into();
                    let mut p = Paragraph::default();
                    p.indent(360 * lists.clamp(1, 128) as i32, -360);
                    item = Some(p);
                }
                "table" => {
                    if tables.len() >= 128 {
                        return Err("OpenDocument table depth");
                    }
                    tables.push(0usize);
                }
                "table-row" => {
                    doc.close(tight);
                    if let Some(c) = tables.last_mut() {
                        *c = 0;
                    }
                }
                "table-cell" if tables.last().is_some_and(|n| *n > 0) => {
                    doc.literal('\t', font.visible())
                }
                _ => {}
            },
            End(name) => match name {
                "span" | "a" => font = spans.pop().unwrap_or_default(),
                "p" | "h" if tables.is_empty() => doc.close(tight),
                "list" => {
                    doc.close(tight);
                    lists = lists.saturating_sub(1);
                }
                "list-item" => {
                    doc.close(tight);
                    item = None;
                    doc.marker.clear();
                }
                "table-cell" => {
                    if let Some(n) = tables.last_mut() {
                        *n += 1;
                    }
                }
                "table-row" => doc.close(tight),
                "table" => {
                    tables.pop();
                }
                _ => {}
            },
        }
    }
    doc.close(lists > 0 || !tables.is_empty());
    let part = doc.body.finish("Document");
    if part.body.is_empty() {
        Err("No readable OpenDocument text")
    } else {
        Ok(part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_styles_bounded_inheritance_and_length_units() {
        for (s, n) in [
            ("1in", 1440),
            (".5in", 720),
            ("-0.25in", -360),
            ("1cm", 567),
            ("10mm", 567),
            ("12pt", 240),
            ("1pc", 240),
            ("2px", 30),
            ("999999", 20000),
        ] {
            assert_eq!(twips(s), Some(n));
        }
        assert_eq!(twips("auto"), None);
        let data = r##"<office:automatic-styles><style:style style:name="bold" style:parent-style-name="red"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="red" style:parent-style-name="bold"><style:text-properties fo:color="#F00000"/></style:style></office:automatic-styles><office:body><office:text><text:p>one <text:span text:style-name="red">word</text:span> two</text:p></office:text></office:body>"##;
        let d = read(data, &|| false).unwrap();
        assert_eq!(d.body.text(), "one word two");
        assert_eq!(d.spans.len(), 1);
        assert_eq!((d.spans[0].start, d.spans[0].end), (4, 8));
        assert!(d.spans[0].style.bold);
        assert_eq!(d.spans[0].color, Some([240, 0, 0]));
        assert!(read(data, &|| true).is_err());
    }
    #[test]
    fn skip_non_body_data_and_bound_space_expansion() {
        let d=read(r#"<office:text><text:p>First   word<text:s text:c="10000000"/>last<text:note>n</text:note></text:p><office:annotation><text:p>annotation</text:p></office:annotation><table:table><table:table-row><table:table-cell><text:p>x</text:p></table:table-cell><table:table-cell><text:p>y</text:p></table:table-cell></table:table-row></table:table></office:text>"#,&||false).unwrap();
        assert_eq!(
            d.body.text(),
            format!("First word{}last\nx\ty", " ".repeat(200))
        );
        assert!(read("<office:text><text:p/></office:text>", &|| false).is_err());
    }
}
