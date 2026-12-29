//! Spec.hs lightweight Word view. Keep the original placeholder namespace
//! as the first observation and repeat with the standard URI as the second.
//! A check passes only if both succeed. Point sizes survive in page styles.
use super::{main_part, node, package::Package, reflow, style::Sheet};
use crate::{
    formats::{
        rtf::Align,
        zip::{Archive, original_archive::package},
    },
    original::Checks,
};
use std::io::Cursor;

fn matches_document(id: usize, body: &str, ns: &str) -> bool {
    let text = format!(
        r#"<?xml version="1.0"?><w:document xmlns:w="{ns}"><w:body>{body}</w:body></w:document>"#
    );
    let Ok(s) = reflow::read(&text, &|| false) else {
        return false;
    };
    let pars = s.formatted.as_ref().unwrap().paragraphs();
    let content = s.body.text();
    let first = s.spans.first();
    let style = first.map(|span| span.style).unwrap_or_default();
    let color = first.and_then(|span| span.color);
    match id {
        1041 => content == "hello" && pars.len() == 1,
        1042 => content == "ab" && pars.len() == 1,
        1043 => content == "a\nb" && pars.len() == 2,
        1044 => !pars.is_empty() && pars.iter().all(|p| p.space_after),
        1045 => content == "x" && style.bold,
        1046 => content == "x" && !style.bold,
        1047 => style.italic && style.underline && style.strike,
        1048 => content == "x" && !style.underline,
        1049 => content == "x" && color == Some([204, 0, 0]),
        1050 => content == "x" && color.is_none(),
        1051 => {
            content == "ab"
                && style.bold
                && first.is_some_and(|p| (p.start, p.end) == (0, 1))
                && s.spans.len() == 1
        }
        1052 | 1053 => {
            let Some(root) = node::tree(&text) else {
                return false;
            };
            let mut sheet = Sheet::new(&Package::default(), None, &|_, _, _| None);
            let p = sheet.paragraph(root.find("pPr"));
            let run = sheet.run(&p.run, root.find("rPr"));
            !content.is_empty()
                && if id == 1052 {
                    run.size * 2. >= 28.
                } else {
                    run.size * 2. == 20.
                }
        }
        1054 => matches!(pars,[p] if (p.align,p.left*120,p.first*120)==(Align::Center,720,360)),
        1055 => matches!(pars,[p] if p.first*120 == -360),
        1056 => matches!(pars,[p] if p.align==Align::Left),
        1057 => content.starts_with("• "),
        1058 => content == "a\tb" && pars.len() == 1,
        1059 => content == "a\tb\nc" && s.formatted.as_ref().unwrap().count == 1,
        1060 => content == "keep",
        1061 => content == "a",
        1062 => content == "once",
        1063 => {
            matches!(pars,[a,b] if a.page_after&&!b.page_after)
                && content.lines().nth(1) == Some("b")
        }
        1064 => content == "a & b < c",
        _ => unreachable!(),
    }
}

pub(crate) fn run(t: &mut Checks) {
    for (i, body) in WORD.iter().enumerate() {
        let id = 1041 + i;
        t.eq(
            id,
            [
                "x",
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
            ]
            .map(|ns| matches_document(id, body, ns)),
            [true; 2],
        );
    }
    let detect = |files: &[(&str, &str)]| {
        main_part(&mut Archive::open(Cursor::new(package(files))).unwrap())
    };
    t.eq(
        1065,
        detect(&[("[Content_Types].xml", ""), ("word/document.xml", "")]).as_deref(),
        Some("word/document.xml"),
    );
    t.eq(1066, detect(&[("a.txt", ""), ("b/c.txt", "")]), None);
    t.ok(
        1067,
        !reflow::read("<<<not xml &&&", &|| false).is_ok_and(|s| !s.body.text().is_empty()),
    );
    subtree(t);
}

#[rustfmt::skip]
const WORD:[&str;24]=[
    r#"<w:p><w:r><w:t>hello</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:t>b</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p/><w:p><w:r><w:t>b</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>a</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:b w:val="0"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:i/><w:u w:val="single"/><w:strike/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:u w:val="none"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:color w:val="CC0000"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:color w:val="auto"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>a</w:t></w:r><w:r><w:t>b</w:t></w:r></w:p>"#,
    r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>T</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:rPr><w:sz w:val="20"/></w:rPr><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:pPr><w:jc w:val="center"/><w:ind w:left="720" w:firstLine="360"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:p><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
    r#"<w:tbl><w:tblPr><w:jc w:val="center"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#,
    r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
    r#"<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>keep</w:t></w:r><w:r><w:instrText>PAGE</w:instrText></w:r><w:del><w:r><w:delText>gone</w:delText></w:r></w:del><w:r><w:drawing><wp:docPr name="pic"/></w:drawing></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>a</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>SECRET</w:t></w:r></w:p>"#,
    r#"<w:p><mc:AlternateContent><mc:Choice><w:r><w:t>once</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>once</w:t></w:r></mc:Fallback></mc:AlternateContent></w:p>"#,
    r#"<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>b</w:t></w:r></w:p>"#,
    r#"<w:p><w:r><w:t>a &amp; b &lt; c</w:t></w:r></w:p>"#,
];

fn subtree(t: &mut Checks) {
    let xml = node::tree("<si><r><t>a</t></r><t>b</t></si>").unwrap();
    t.eq(1023, xml.words(), "ab");
    let root = node::tree("<root><si><t>a</t></si><z/></root>").unwrap();
    t.eq(
        1024,
        root.children
            .iter()
            .skip(1)
            .map(|e| e.name)
            .collect::<Vec<_>>(),
        ["z"],
    );
}
