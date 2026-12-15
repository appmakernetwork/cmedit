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
    // Rust resolves the member inside xlsx(). Identify exactly which path
    // it read by placing the member name in that sheet's first cell.
    let sheets = [
        "xl/worksheets/sheet1.xml",
        "xl/worksheets/other.xml",
        "xl/worksheets/sheet2.xml",
    ]
    .map(|path| {
        let row = format!(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>{path}</t></is></c></row>"#);
        (path, row)
    });
    let mut parts = vec![("xl/workbook.xml", BOOK)];
    parts.extend(sheets.iter().map(|(path, xml)| (*path, xml.as_str())));
    parts.push(("xl/_rels/workbook.xml.rels", RELS));
    let b = xlsx(&mut archive(&parts), &|| false).unwrap();
    t.eq(
        1081,
        b.parts.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
        ["Data", "Extra"],
    );
    t.eq(1082, b.parts[0].body.text(), "xl/worksheets/sheet1.xml");
    t.eq(1083, b.parts[1].body.text(), "xl/worksheets/other.xml");
    parts.pop();
    let b = xlsx(&mut archive(&parts), &|| false).unwrap();
    t.eq(1084, b.parts[1].body.text(), "xl/worksheets/sheet2.xml");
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
    odf(t);
    budgets(t);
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
    // The cell renderer exposes no point-size field. Measure the actual
    // vertical space for the run relative to a 12pt (24 half-point) body
    // line. Bold alone must not count as a larger type size.
    let height = |body| {
        let mut s = html(body);
        let fmt = s.formatted.as_mut().unwrap();
        let fitted = fmt.fit(&s.body, 80, 4);
        fitted.lines()
    };
    let title = height("<h1>Title</h1>");
    let body = height("<p>Title</p>");
    t.ok(1117, body > 0 && title * 24 >= body * 28);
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

fn content(style: &str, body: &str) -> String {
    format!(
        "<office:document-content><office:automatic-styles>{style}</office:automatic-styles><office:body>{body}</office:body></office:document-content>"
    )
}
fn odt_xml(style: &str, body: &str) -> String {
    content(style, &format!("<office:text>{body}</office:text>"))
}
fn ods_xml(body: &str) -> String {
    content(
        "",
        &format!("<office:spreadsheet>{body}</office:spreadsheet>"),
    )
}
fn odf(t: &mut Checks) {
    use super::{
        odf_formula, ods, ods_grids,
        odt::{read, twips},
    };
    use crate::formats::rtf::Align;
    let text = odt_xml("", "<text:p>x</text:p>");
    let kind = |files: &[(&str, &str)]| open(Cursor::new(package(files))).unwrap().kind;
    t.eq(
        1400,
        kind(&[
            ("content.xml", &text),
            ("META-INF/manifest.xml", ""),
            ("styles.xml", ""),
        ]),
        Kind::Odt,
    );
    t.eq(1401, kind(&[("content.xml", &text)]), Kind::Zip);
    let detect = |src: &str| {
        super::odf(&mut archive(&[("content.xml", src)]), &|| false)
            .ok()
            .map(|r| r.kind)
    };
    t.eq(1402, detect(&text), Some(Kind::Odt));
    t.eq(1403, detect(&ods_xml("<table:table/>")), Some(Kind::Ods));
    t.eq(1404, detect(&content("", "<office:presentation/>")), None);
    for (i, (s, n)) in [
        ("1in", Some(1440)),
        ("0.5in", Some(720)),
        ("1cm", Some(567)),
        ("12pt", Some(240)),
        ("-0.25in", Some(-360)),
        ("auto", None),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(1405 + i, twips(s), n)
    }
    let styled = |body: &str| read(&odt_xml(STYLES, body), &|| false).unwrap();
    let span = |name: &str| {
        styled(&format!(
            r#"<text:p><text:span text:style-name="{name}">x</text:span></text:p>"#
        ))
    };
    t.ok(1411, span("T1").spans.first().is_some_and(|s| s.style.bold));
    t.ok(
        1412,
        span("T2")
            .spans
            .first()
            .is_some_and(|s| s.style.bold && s.style.italic && s.color == Some([204, 0, 0])),
    );
    // The terminal view stores the >=14pt flag as emphasis. Check the
    // conversion of the declared size as well as the resulting emphasis.
    let pt = super::xml::parse(STYLES).find_map(|e| {
        if let super::xml::Event::Start(t) = e {
            t.attr("font-size").and_then(|s| twips(&s))
        } else {
            None
        }
    });
    t.ok(
        1413,
        span("T3")
            .spans
            .first()
            .is_some_and(|s| s.style.underline && s.style.strike && s.style.bold)
            && pt == Some(280),
    );
    let plain = span("NOPE");
    t.ok(1414, plain.body.text() == "x" && plain.spans.is_empty());
    let p = styled(
        r#"<text:p>a<text:span text:style-name="T1">b<text:span text:style-name="T2">c</text:span>d</text:span>e</text:p>"#,
    );
    t.eq(
        1415,
        p.spans
            .iter()
            .map(|s| (s.start, s.end, s.style.bold, s.style.italic))
            .collect::<Vec<_>>(),
        [(1, 2, true, false), (2, 3, true, true), (3, 4, true, false)],
    );
    let p = styled(r#"<text:p text:style-name="P1">x</text:p>"#);
    t.eq(
        1416,
        p.formatted
            .unwrap()
            .paragraphs()
            .iter()
            .map(|p| (p.align, p.left * 120, p.first * 120))
            .collect::<Vec<_>>(),
        [(Align::Center, 720, -360)],
    );
    let parse = |body: &str| read(&odt_xml("", body), &|| false).unwrap();
    for (id, body, want) in [
        (1417, "<text:p>one</text:p><text:p>two</text:p>", "one\ntwo"),
        (
            1419,
            "<text:p>a</text:p><text:p/><text:p>b</text:p>",
            "a\nb",
        ),
        (1421, "<text:p>a\n   b</text:p>", "a b"),
        (1422, r#"<text:p>a<text:s text:c="4"/>b</text:p>"#, "a    b"),
        (
            1423,
            "<text:p>a<text:tab/>b<text:line-break/>c</text:p>",
            "a\tb\nc",
        ),
        (1424, "<text:p>a &amp; b</text:p>", "a & b"),
        (
            1425,
            "<text:list><text:list-item><text:p>one</text:p></text:list-item><text:list-item><text:p>two</text:p></text:list-item></text:list>",
            "• one\n• two",
        ),
        (
            1427,
            "<table:table><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table>",
            "a\tb",
        ),
        (
            1428,
            "<text:p>keep<text:note><text:note-body><text:p>gone</text:p></text:note-body></text:note></text:p>",
            "keep",
        ),
    ] {
        let s = parse(body);
        t.eq(
            id,
            (&*s.body.text(), s.formatted.unwrap().count),
            (want, if id == 1423 { 1 } else { want.lines().count() }),
        );
    }
    t.ok(
        1418,
        parse(r#"<text:h text:outline-level="1">Title</text:h>"#)
            .spans
            .first()
            .is_some_and(|s| s.style.bold),
    );
    t.ok(
        1420,
        parse("<text:p>a</text:p>").formatted.unwrap().paragraphs()[0].space_after,
    );
    let p = parse("<text:list><text:list-item><text:p>one</text:p></text:list-item></text:list>")
        .formatted
        .unwrap()
        .paragraphs()[0];
    t.ok(1426, p.left > 0 && p.first < 0 && !p.space_after);
    t.ok(
        1429,
        !read(&odt_xml("", ""), &|| false).is_ok_and(|s| !s.body.is_empty()),
    );
    let cell = |value: &str, label: &str| {
        format!(
            r#"<table:table-cell office:value="{value}"><text:p>{label}</text:p></table:table-cell>"#
        )
    };
    let row = |s: &str| format!("<table:table-row>{s}</table:table-row>");
    let table =
        |name: &str, s: &str| format!(r#"<table:table table:name="{name}">{s}</table:table>"#);
    let sheet = |s: &str| ods_xml(&table("S", s));
    let grid = |rows: &str| ods(&sheet(rows), &|| false).unwrap();
    t.eq(
        1430,
        grid(&row(&cell("1234.5", "$1,234.50"))).body().text(),
        "\"$1,234.50\"",
    );
    t.eq(
        1431,
        grid(&row(r#"<table:table-cell office:value="7"/>"#))
            .body()
            .text(),
        "7",
    );
    let names = ods(
        &ods_xml(&(table("Sales", "") + &table("Costs", ""))),
        &|| false,
    )
    .unwrap();
    t.eq(
        1432,
        names
            .parts
            .iter()
            .map(|p| p.title.as_str())
            .collect::<Vec<_>>(),
        ["Sales", "Costs"],
    );
    let a = cell("1", "a");
    let rep = r#"<table:table-cell table:number-columns-repeated="3" office:value="2"><text:p>b</text:p></table:table-cell>"#;
    t.eq(
        1433,
        grid(&row(&format!("{a}{rep}{}", cell("3", "c"))))
            .body()
            .text(),
        "a,b,b,b,c",
    );
    t.eq(
        1434,
        grid(&row(&format!(
            r#"{a}<table:table-cell table:number-columns-repeated="1023"/>"#
        )))
        .body()
        .text(),
        "a",
    );
    t.eq(1435,grid(&(row(&a)+r#"<table:table-row table:number-rows-repeated="1048575"><table:table-cell table:number-columns-repeated="1024"/></table:table-row>"#)).body().lines(),1);
    t.eq(
        1436,
        grid(&format!(
            r#"<table:table-row table:number-rows-repeated="3">{}</table:table-row>"#,
            cell("1", "x")
        ))
        .body()
        .lines(),
        3,
    );
    let pending = |cells: &str| {
        ods_grids(&sheet(&row(cells)), &|| false)
            .unwrap()
            .pop()
            .unwrap()
            .1
    };
    t.ok(1437,pending(r#"<table:table-cell table:formula="of:=SUM([.A1:.B1])" office:value="3"><text:p>3</text:p></table:table-cell>"#).pending.is_empty());
    let sum = r#"<table:table-cell table:formula="of:=SUM([.A1:.B1])"/>"#;
    let g = pending(&format!("{a}{sum}"));
    t.eq(
        1438,
        (
            g.width,
            g.pending
                .iter()
                .map(|p| (p.row, p.col, p.source.as_str()))
                .collect::<Vec<_>>(),
        ),
        (2, vec![(0, 1, "SUM(A1:B1)")]),
    );
    for (i, (src, want)) in [
        ("of:=SUM([.A1:.B9])", "SUM(A1:B9)"),
        ("of:=[Sheet2.A1]*2", "Sheet2!A1*2"),
        ("oooc:=[.A1]+1", "A1+1"),
        ("=[.A1]", "A1"),
        ("", ""),
    ]
    .into_iter()
    .enumerate()
    {
        t.eq(1439 + i, odf_formula(src), want)
    }
    let eval = grid(&row(&format!("{}{}{sum}", cell("7", "7"), cell("6", "6"))));
    t.eq(
        1444,
        (&*eval.body().text(), eval.formula_counts.0),
        ("7,6,13", 1),
    );
}

const STYLES: &str = r##"<style:style style:name="T1" style:family="text"><style:text-properties fo:font-weight="bold"/></style:style><style:style style:name="T2" style:family="text" style:parent-style-name="T1"><style:text-properties fo:font-style="italic" fo:color="#cc0000"/></style:style><style:style style:name="T3" style:family="text"><style:text-properties style:text-underline-style="solid" style:text-line-through-style="solid" fo:font-size="14pt"/></style:style><style:style style:name="P1" style:family="paragraph"><style:paragraph-properties fo:text-align="center" fo:margin-left="0.5in" fo:text-indent="-0.25in"/></style:style>"##;

fn budgets(t: &mut Checks) {
    use super::{Grid, SHEET_CELLS, WORKBOOK_CELLS, worksheet_within};
    let sheet = |n: usize, shared: Option<usize>| {
        let mut xml = String::from("<worksheet><sheetData>");
        for r in 1..=n {
            use std::fmt::Write;
            write!(xml, "<row r=\"{r}\">").unwrap();
            if let Some(ix) = shared {
                write!(xml, "<c r=\"A{r}\" t=\"s\"><v>{ix}</v></c>").unwrap();
            } else {
                write!(xml, "<c r=\"A{r}\"><v>1</v></c><c r=\"B{r}\"><v>2</v></c>").unwrap();
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        xml
    };
    let rows = sheet(20, None);
    let shared = ["x".repeat(12800), "ok".into()];
    let within = |max, src: &str, strings: &[String]| {
        worksheet_within(src, strings, max, &|| false)
            .map(|g| (g.fields, g.rows < src.matches("<row ").count()))
    };
    t.eq(1355, within(100, &rows, &[]), Ok((40, false)));
    t.ok(
        1356,
        within(10, &rows, &[]).is_ok_and(|(n, cut)| n <= 10 && cut),
    );
    t.eq(1357, within(0, &rows, &[]), Ok((0, true)));
    let plain = worksheet(&rows, &[], &|| false).unwrap();
    t.ok(
        1358,
        worksheet_within(&rows, &[], usize::MAX, &|| false)
            .is_ok_and(|g| g.text == plain.text && g.fields == plain.fields),
    );
    t.ok(
        1359,
        (SHEET_CELLS..=4 * SHEET_CELLS).contains(&WORKBOOK_CELLS),
    );
    let cost = |s: &str| {
        let mut g = Grid::default();
        g.new_row(0).unwrap();
        g.cell(0, s).unwrap();
        g.cost
    };
    t.eq(1360, (cost("ok"), cost("")), (1, 1));
    t.eq(1361, cost(&shared[0]), 101);
    t.eq(
        1362,
        within(50, &sheet(40, Some(1)), &shared),
        Ok((40, false)),
    );
    t.ok(
        1363,
        within(1000, &sheet(40, Some(0)), &shared)
            .is_ok_and(|(n, cut)| (9..=10).contains(&n) && cut),
    );
}
