//! Hermetic DOCX fixtures. No office suite, fonts or archive writer required.
use cmedit_rs::{
    formats::{Kind, docx::Book, inflate::crc32, office},
    vector::{Matrix, Scene, pages::Source, render, selection},
};
use std::io::Cursor;
fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = vec![];
    let mut central = vec![];
    for &(name, xml) in files {
        let data = xml.as_bytes();
        let checksum = crc32(data);
        let size = data.len() as u32;
        let mut info = [0; 26];
        info[0] = 20;
        info[10..14].copy_from_slice(&checksum.to_le_bytes());
        info[14..18].copy_from_slice(&size.to_le_bytes());
        info[18..22].copy_from_slice(&size.to_le_bytes());
        info[22..24].copy_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(b"PK\x01\x02\x14\0");
        central.extend(info);
        central.extend([0; 10]);
        central.extend((bytes.len() as u32).to_le_bytes());
        central.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(b"PK\x03\x04");
        bytes.extend(info);
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend(data)
    }
    let pos = bytes.len() as u32;
    let n = files.len() as u16;
    let len = central.len() as u32;
    bytes.extend(central);
    bytes.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    bytes.extend(n.to_le_bytes());
    bytes.extend(n.to_le_bytes());
    bytes.extend(len.to_le_bytes());
    bytes.extend(pos.to_le_bytes());
    bytes.extend([0; 2]);
    bytes
}
fn docx(contents: &str) -> Vec<u8> {
    zip(&[(
        "word/document.xml",
        &format!("<w:document><w:body>{contents}</w:body></w:document>"),
    )])
}
fn open(bytes: &[u8]) -> Book {
    Book::open(Cursor::new(bytes), &|_, _, _| None, &|| false).unwrap()
}
fn page(book: &Book, i: usize) -> Scene {
    book.render(i, &|_, _, _| None, &|| false).unwrap()
}
fn text(s: &Scene) -> String {
    selection::text_in(&s.glyphs, s.view_box()).0
}
fn para(s: &str) -> String {
    format!("<w:p><w:r><w:t>{s}</w:t></w:r></w:p>")
}
const BR: &str = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
#[test]
fn same_package_target_for_reading_and_pages() {
    let data = zip(&[
        (
            "_rels/.rels",
            r#"<Relationships><Relationship Id="D" Type="a/officeDocument" Target="custom/story.xml"/></Relationships>"#,
        ),
        (
            "[Content_Types].xml",
            r#"<Types><Override PartName="/custom/story.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "custom/story.xml",
            r#"<x:document xmlns:x="http://purl.oclc.org/ooxml/wordprocessingml/main"><x:body><x:p><x:r><x:t>Hello</x:t></x:r><x:del><x:r><x:t>ignored</x:t></x:r></x:del><x:r><x:rPr><x:vanish/></x:rPr><x:t>hidden</x:t></x:r></x:p></x:body></x:document>"#,
        ),
        (
            "word/document.xml",
            "<w:body><w:p><w:t>different</w:t></w:p></w:body>",
        ),
    ]);
    let r = office::open(Cursor::new(&data)).unwrap();
    assert_eq!(r.kind, Kind::Docx);
    assert_eq!(r.body().text(), "Hello");
    assert_eq!(text(&page(&open(&data), 0)), "Hello")
}
#[test]
fn cancel_after_first_checkpoint_and_resume_at_exact_paragraph() {
    let body = (0..29)
        .map(|n| para(&format!("Page number {n}")))
        .collect::<Vec<_>>()
        .join(BR);
    let data = docx(&body);
    let r = office::open(Cursor::new(&data)).unwrap();
    let s = r.pages.as_ref().unwrap().docx().unwrap();
    let mut prefix = None;
    let stop = || false;
    let resolve = |_: &str, _: bool, _: bool| None;
    assert!(
        s.paginate(Cursor::new(&data), &resolve, &stop, |p| {
            prefix = Some(p);
            false
        })
        .is_err()
    );
    let first = prefix.unwrap();
    assert!(first.pending() && first.ready());
    assert_eq!(first.count(), 1);
    assert!(
        first
            .paginate(Cursor::new(&data), &resolve, &|| true, |_| true)
            .is_err()
    );
    let mut done = None;
    first
        .paginate(Cursor::new(&data), &resolve, &stop, |p| {
            done = Some(p);
            true
        })
        .unwrap();
    let whole = done.unwrap();
    assert!(!whole.pending());
    assert_eq!(whole.count(), 29);
    let fresh = open(&data);
    for n in 0..29 {
        assert_eq!(whole.line(n), fresh.line(n));
        assert_eq!(whole.page_for(whole.line(n)), n);
        assert_eq!(text(&page(&whole, n)), format!("Page number {n}"))
    }
    assert!(whole.render(0, &resolve, &|| true).is_err());
}
#[test]
fn resolved_styles_numbering_and_read_only_graphics() {
    let styles = r#"<w:styles><w:style w:styleId="A"><w:basedOn w:val="B"/><w:rPr><w:b/></w:rPr></w:style><w:style w:styleId="B"><w:basedOn w:val="A"/><w:rPr><w:i/></w:rPr></w:style></w:styles>"#;
    let nums = r#"<w:numbering><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="4"/><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%1."/><w:suff w:val="space"/></w:lvl></w:abstractNum><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#;
    let p = r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>item</w:t></w:r></w:p>"#;
    let file = zip(&[
        ("word/document.xml", &format!("<w:body>{p}{p}</w:body>")),
        ("word/styles.xml", styles),
        ("word/numbering.xml", nums),
    ]);
    let s = page(&open(&file), 0);
    assert_eq!(text(&s), "IV. item\nV. item");
    assert!(s.glyphs.iter().all(|g| g.style.bold && g.style.italic));
    let output = render(&s, 306, 396, Matrix::scale(0.5, 0.5), [0; 4], &|| false).unwrap();
    assert!(output.image.pixels.iter().any(|p| p[0] < 120))
}
#[test]
fn malformed_table_and_font_sizes_stay_bounded() {
    let data = docx(
        r#"<w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="10000000000"/></w:tcPr><w:p><w:r><w:rPr><w:sz w:val="0"/></w:rPr><w:t>word</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:sectPr><w:pgSz w:w="0" w:h="0"/></w:sectPr>"#,
    );
    let book = open(&data);
    assert_eq!(book.count(), 1);
    assert!(book.retained() < 1024 * 1024);
    assert_eq!(text(&page(&book, 0)), "word")
}
#[test]
fn complex_script_stays_in_reflow_by_default() {
    for sample in ["שלום", "क्षेत्र", "عربي"] {
        let r = office::open(Cursor::new(docx(&para(sample)))).unwrap();
        assert!(!r.pages.as_ref().unwrap().automatic());
        assert_eq!(r.body().text(), sample)
    }
}
