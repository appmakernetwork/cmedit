//! Spec.hs spreadsheet import, workbook relationships and sheet navigation.
use super::{Archive, Kind, Reader, Section, open, shared_strings, worksheet, xlsx};
use crate::{
    csv::Cell,
    document::Document,
    editor::Editor,
    formats::zip::original_archive::package,
    input::Key,
    original::{
        Checks,
        editor::{editor, keys},
    },
    width,
};
use std::io::Cursor;

fn archive(files: &[(&str, &str)]) -> Archive<Cursor<Vec<u8>>> {
    Archive::open(Cursor::new(package(files))).unwrap()
}
fn reading(kind: Kind, parts: Vec<Section>) -> Editor {
    let mut e = editor("");
    let mut d = Document::reader(Reader::new(kind, parts));
    d.path = Some("test.bin".into());
    e.loaded(d);
    e
}
fn book(e: &Editor) -> &Reader {
    e.doc().reader.as_ref().unwrap()
}
fn at(e: &Editor, row: usize, col: usize) -> String {
    let d = e.doc();
    d.table
        .as_ref()
        .unwrap()
        .value(&d.buffer, Cell::new(row, col))
}
pub(crate) fn run(t: &mut Checks) {
    let shared = ["Region", "Sales", "North"].map(String::from);
    let expected = [
        "3.5",
        "North",
        "hi",
        "TRUE,FALSE",
        "42",
        "1,,3",
        "1\n\n3",
        "1,2\n3,",
        "1",
        "1,2",
    ];
    for (i, (body, want)) in ROWS.iter().zip(expected).enumerate() {
        let xml = format!("<worksheet><sheetData>{body}</sheetData></worksheet>");
        let actual = worksheet(&xml, &shared, &|| false).map(|mut grid| {
            grid.pad(&mut 4_000_000);
            grid.text
        });
        t.eq(1071 + i, actual.as_deref(), Ok(want));
    }
    const BOOK: &str = r#"<workbook><sheets><sheet name="Data" r:id="rId1"/><sheet name="Extra" r:id="rId2"/></sheets></workbook>"#;
    const RELS: &str = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/other.xml"/></Relationships>"#;
    let mut parts = vec![
        ("xl/workbook.xml", BOOK),
        ("xl/worksheets/sheet1.xml", ROWS[0]),
        ("xl/worksheets/other.xml", ROWS[2]),
        ("xl/worksheets/sheet2.xml", ROWS[4]),
        ("xl/_rels/workbook.xml.rels", RELS),
    ];
    let b = xlsx(&mut archive(&parts), &|| false).unwrap();
    t.eq(
        1081,
        b.parts.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
        ["Data", "Extra"],
    );
    t.eq(1082, b.parts[0].body.text(), "3.5");
    t.eq(1083, b.parts[1].body.text(), "hi");
    parts.pop();
    let b = xlsx(&mut archive(&parts), &|| false).unwrap();
    t.eq(1084, b.parts[1].body.text(), "42");
    t.eq(
        1085,
        shared_strings("<sst><si><t>a</t></si><si><r><t>b</t></r><r><t>c</t></r></si></sst>"),
        ["a", "bc"],
    );
    t.eq(
        1086,
        open(Cursor::new(package(&parts))).unwrap().kind,
        Kind::Xlsx,
    );
    t.ok(
        1087,
        open(Cursor::new(package(&[("a.txt", "")]))).unwrap().kind != Kind::Xlsx,
    );
    let mut e = reading(
        Kind::Xlsx,
        vec![Section::text("One", "a"), Section::text("Two", "b")],
    );
    t.eq(1088, book(&e).parts.len(), 2);
    t.eq(1089, book(&e).view().title.as_str(), "One");
    keys(&mut e, [Key::Char(']')]);
    t.eq(1090, book(&e).current, 1);
    t.eq(1091, at(&e, 0, 0), "b");
    keys(&mut e, [Key::Char('[')]);
    t.eq(1092, book(&e).current, 0);
    t.eq(1093, at(&e, 0, 0), "a");
    e.doc_mut().set_part(99);
    t.eq(1094, book(&e).current, 1);
    // The Rust API is unsigned. Exercise the lower bound via five previous-sheet actions.
    keys(&mut e, (0..5).map(|_| Key::Char('[')));
    t.eq(1095, book(&e).current, 0);
    let status = e.status_right();
    t.ok(1096, status.contains("Sheet 1/2"));
    t.ok(1097, status.contains("One"));
    let wide = reading(Kind::Xlsx, vec![Section::text("売上", "x")]).status_right();
    t.ok(1098, wide.contains("Sheet 1/1") && !wide.contains('売'));
    t.eq(1099, width::cells(&wide), wide.chars().count());
    epub(t);
}

#[rustfmt::skip]
const ROWS:[&str;10]=[
   r#"<row r="1"><c r="A1"><v>3.5</v></c></row>"#,
   r#"<row r="1"><c r="A1" t="s"><v>2</v></c></row>"#,
   r#"<row r="1"><c r="A1" t="inlineStr"><is><t>hi</t></is></c></row>"#,
   r#"<row r="1"><c r="A1" t="b"><v>1</v></c><c r="B1" t="b"><v>0</v></c></row>"#,
   r#"<row r="1"><c r="A1"><f>SUM(B1:B9)</f><v>42</v></c></row>"#,
   r#"<row r="1"><c r="A1"><v>1</v></c><c r="C1"><v>3</v></c></row>"#,
   r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="3"><c r="A3"><v>3</v></c></row>"#,
   r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row><row r="2"><c r="A2"><v>3</v></c></row>"#,
   r#"<row r="1"><c r="A1"><v>1</v></c><c r="ZZZ1"><v>x</v></c></row>"#,
   r#"<row r="1"><c r="A1"><v>1</v></c><c><v>2</v></c></row>"#,
];

fn html(body: &str) -> Section {
    super::html::read(
        &format!("<html><head><title>T</title></head><body>{body}</body></html>"),
        &|| false,
    )
    .unwrap()
    .unwrap()
}
fn epub(t: &mut Checks) {
    use super::{cover, resolve};
    const CONTAINER: &str = "META-INF/container.xml";
    const OPF: &str = concat!(
        r#"<package><metadata><dc:title>A Book</dc:title></metadata><manifest>"#,
        r#"<item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>"#,
        r#"<item id="c2" href="sub/ch%202.xhtml" media-type="application/xhtml+xml"/>"#,
        r#"<item id="css" href="s.css" media-type="text/css"/>"#,
        r#"</manifest><spine><itemref idref="c2"/><itemref idref="c1"/>"#,
        r#"<itemref idref="css"/><itemref idref="gone"/></spine></package>"#
    );
    let files = [
        (
            CONTAINER,
            r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
        ),
        ("OEBPS/content.opf", OPF),
        ("OEBPS/sub/ch 2.xhtml", "<p>x</p>"),
        ("OEBPS/ch1.xhtml", "<p>y</p>"),
    ];
    let pkg = cover::package(&mut archive(&files));
    t.ok(1100, pkg.is_ok());
    t.ok(
        1101,
        cover::package(&mut archive(&[(CONTAINER, "<container/>")])).is_err(),
    );
    t.eq(
        1102,
        open(Cursor::new(package(&files))).unwrap().kind,
        Kind::Epub,
    );
    let pkg = pkg.unwrap();
    t.eq(
        1103,
        pkg.spine
            .iter()
            .map(|id| pkg.manifest[id].as_str())
            .collect::<Vec<_>>(),
        ["OEBPS/sub/ch 2.xhtml", "OEBPS/ch1.xhtml"],
    );
    t.eq(1104, pkg.title, "A Book");
    for (id, base, href, path) in [
        (
            1105,
            "OEBPS/content.opf",
            "text/ch1.xhtml",
            "OEBPS/text/ch1.xhtml",
        ),
        (1106, "content.opf", "ch1.xhtml", "ch1.xhtml"),
        (1107, "a/content.opf", "b%20c.xhtml", "a/b c.xhtml"),
        (1108, "a/content.opf", "b.xhtml#part2", "a/b.xhtml"),
        (1109, "a/b/content.opf", "../c.xhtml", "a/c.xhtml"),
        (1110, "a/content.opf", "/x/y.xhtml", "x/y.xhtml"),
    ] {
        t.eq(id, resolve(base, href).as_deref(), Some(path))
    }
    t.eq(1111, html("<p>x</p>").title, "T");
    for (id, body, want) in [
        (1112, "<p>one</p><p>two</p>", "one\ntwo"),
        (1113, "<p>\n   one    two\n</p>", "one two "),
        (1114, "<p><em>a</em> <em>b</em></p>", "a b"),
        (1115, "<pre>  a   b</pre>", "  a   b"),
        (
            1118,
            "<ul><li>a</li></ul><ol><li>x</li><li>y</li></ol>",
            "• a\n1. x\n2. y",
        ),
        (1121, "<table><tr><td>a</td><td>b</td></tr></table>", "a\tb"),
        (
            1122,
            "<p>keep</p><script>var x=1</script><style>p{}</style>",
            "keep",
        ),
        (1123, r#"<p><img src="x.png" alt="a cat"/></p>"#, "[a cat]"),
        (1124, "<p>a<br/>b</p>", "a\nb"),
        (1126, "<p>a <b>b</p> c</b>", "a b\nc"),
    ] {
        let s = html(body);
        let count = if id == 1124 { 1 } else { want.lines().count() };
        t.eq(
            id,
            (&*s.body.text(), s.formatted.unwrap().count),
            (want, count),
        );
    }
    let s = html("<p><b>a<i>b</i>c</b></p>");
    t.eq(
        1116,
        s.spans
            .iter()
            .map(|r| (r.start, r.end, r.style.bold, r.style.italic))
            .collect::<Vec<_>>(),
        [(0, 1, true, false), (1, 2, true, true), (2, 3, true, false)],
    );
    // 1117 requires a point size. HTML only exposes emphasis in Rust.
    let s = html("<p>p</p><ul><li>a</li><li>b</li></ul>");
    t.eq(
        1119,
        s.formatted
            .unwrap()
            .paragraphs()
            .iter()
            .map(|p| p.space_after)
            .collect::<Vec<_>>(),
        [true, false, false],
    );
    t.ok(
        1120,
        html("<blockquote><p>quoted</p></blockquote>")
            .formatted
            .unwrap()
            .paragraphs()[0]
            .left
            > 0,
    );
    t.eq(
        1125,
        html("<div><div></div><p>only</p><div/></div>")
            .formatted
            .unwrap()
            .count,
        1,
    );
    t.ok(
        1127,
        super::html::read("<html><body><div/><span/></body></html>", &|| false)
            .unwrap()
            .is_none(),
    );
}
