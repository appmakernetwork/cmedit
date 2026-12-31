//! Hermetic DOCX fixtures. No office suite, fonts or archive writer required.
use cmedit::{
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

#[test]
fn padded_archive_view_matches_the_export_across_storage_blocks() {
    use cmedit::formats::zip::Archive;
    let wide = "a".repeat(1024);
    let names: Vec<_> = (0..1200).map(|n| format!("sub/file-{n:04}.txt")).collect();
    let mut files = vec![(wide.as_str(), "")];
    files.extend(names.iter().map(|name| (name.as_str(), "x")));
    let data = zip(&files);
    let expected = Archive::open(Cursor::new(&data)).unwrap().listing();
    assert!(expected.len() > 1024 * 1024);
    let reader = office::open(Cursor::new(&data)).unwrap();
    assert_eq!(reader.kind, Kind::Zip);
    assert_eq!(reader.body().text(), expected.strip_suffix('\n').unwrap());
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
fn contents(s: &Scene) -> &[cmedit::vector::Node] {
    let cmedit::vector::Kind::Group(group) = &s.nodes[0].op else {
        panic!("expected a clipped page")
    };
    &group.children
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
fn repeated_lines_share_only_identical_characters_and_advances() {
    let line = "a".repeat(36);
    let identical = docx(&para(&line).repeat(20));
    // Same first, middle and last glyphs as the first line. A lookup
    // collision must never substitute one source string for another.
    let variants = (0..20)
        .map(|i| {
            let mut row = line.clone();
            row.replace_range(2..3, &char::from(b'A' + i).to_string());
            row
        })
        .collect::<Vec<_>>();
    let varied = docx(&variants.iter().map(|s| para(s)).collect::<String>());
    let duplicates = open(&identical);
    let unique = open(&varied);
    assert_eq!(duplicates.count(), 1);
    assert!(2 * duplicates.retained() < unique.retained());
    assert_eq!(text(&page(&duplicates, 0)), vec![line; 20].join("\n"));
    assert_eq!(text(&page(&unique, 0)), variants.join("\n"));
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
fn page_counts_use_a_placeholder_until_the_last_checkpoint() {
    let fields = r#"<w:p>
        <w:fldSimple w:instr="NUMPAGES"><w:r><w:t>9</w:t></w:r></w:fldSimple>
        <w:r><w:t>/</w:t></w:r>
        <w:fldSimple w:instr="SECTIONPAGES"><w:r><w:t>9</w:t></w:r></w:fldSimple>
    </w:p>"#;
    let data = docx(&format!("{fields}{BR}{}", para("second")));
    let r = office::open(Cursor::new(&data)).unwrap();
    let mut phases = vec![];
    r.pages
        .unwrap()
        .docx()
        .unwrap()
        .paginate(Cursor::new(data), &|_, _, _| None, &|| false, |book| {
            let rendered = page(&book, 0);
            phases.push((book.pending(), book.refresh_totals(), text(&rendered)));
            true
        })
        .unwrap();
    assert_eq!(
        phases,
        [(true, false, "…/…".into()), (false, true, "2/2".into())]
    );
}

#[test]
fn scripts_share_their_line_for_selecting_and_copying() {
    let data = docx(
        r#"<w:p>
      <w:r><w:t>H</w:t></w:r>
      <w:r><w:rPr><w:vertAlign w:val="subscript"/></w:rPr><w:t>2</w:t></w:r>
      <w:r><w:t>O</w:t></w:r>
      <w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:t>+</w:t></w:r>
    </w:p>"#,
    );
    let scene = page(&open(&data), 0);
    let (copy, boxes) = selection::text_in(&scene.glyphs, scene.view_box());
    assert_eq!(copy, "H2O+");
    assert_eq!(boxes.len(), 1);
    let mut band = boxes[0];
    assert!(
        scene
            .glyphs
            .iter()
            .all(|g| g.bounds.h == band.h && g.bounds.y == band.y)
    );
    band.y += band.h * 0.4;
    band.h *= 0.2;
    assert_eq!(selection::text_in(&scene.glyphs, band).0, "H2O+");
}

#[test]
fn tall_inline_shape_does_not_merge_lines_or_hide_double_letters() {
    let data = docx(
        r#"<w:p><w:r><w:t>First</w:t></w:r></w:p>
        <w:p><w:r><w:t>ellipse</w:t><w:drawing>
        <wp:inline><wp:extent cx="1524000" cy="2032000"/><wps:wsp>
        <wps:spPr><a:prstGeom prst="ellipse"/></wps:spPr>
        </wps:wsp></wp:inline></w:drawing><w:t>arrow</w:t></w:r></w:p>
        <w:p><w:r><w:t>Last</w:t></w:r></w:p>"#,
    );
    let scene = page(&open(&data), 0);
    let (copied, boxes) = selection::text_in(&scene.glyphs, scene.view_box());
    assert_eq!(copied, "First\nellipse arrow\nLast");
    assert_eq!(boxes.len(), 3);
    assert!(boxes[1].h >= 160.);
}

#[test]
fn shared_table_edges_choose_width_then_style_then_darker_ink() {
    use cmedit::vector::{Brush, Kind::Stroke};
    let s = page(
        &open(&docx(
            r#"
    <w:tbl>
      <w:tr>
        <w:tc><w:tcPr><w:tcBorders>
          <w:right w:val="double" w:sz="8" w:color="aa0000"/>
          <w:bottom w:val="dotted" w:sz="12" w:color="006600"/>
        </w:tcBorders></w:tcPr><w:p/></w:tc>
        <w:tc><w:tcPr><w:tcBorders>
          <w:left w:val="single" w:sz="8" w:color="000000"/>
          <w:bottom w:val="single" w:sz="8" w:color="444444"/>
        </w:tcBorders></w:tcPr><w:p/></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:tcPr><w:tcBorders>
          <w:top w:val="triple" w:sz="8" w:color="000000"/>
          <w:tl2br w:val="dotDash" w:sz="4" w:color="0000ff"/>
        </w:tcBorders></w:tcPr><w:p/></w:tc>
        <w:tc><w:tcPr><w:tcBorders>
          <w:top w:val="single" w:sz="8" w:color="eeeeee"/>
          <w:bottom w:val="triple" w:sz="9999" w:color="224466"/>
        </w:tcBorders></w:tcPr><w:p/></w:tc>
      </w:tr>
    </w:tbl>"#,
        )),
        0,
    );
    let edges: Vec<_> = contents(&s)
        .iter()
        .filter_map(|node| {
            if let Stroke(path, Brush::Solid(ink), pen) = &node.op {
                assert!(pen.adjust);
                Some((*ink, pen.width, &*pen.dash, path.bounds().unwrap()))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(edges.len(), 8);
    assert_eq!(edges[0].0, [170, 0, 0, 255]);
    assert_eq!(edges[1].0, edges[0].0);
    assert_eq!((edges[0].3.x - edges[1].3.x).abs(), 2.);
    assert_eq!(edges[2].0, [0, 102, 0, 255]);
    assert_eq!(edges[2].2, [1.5, 1.5]);
    assert_eq!(edges[3].2, [1.5, 0.5, 0.5, 0.5]);
    assert!(edges[3].3.w > 0. && edges[3].3.h > 0.);
    assert_eq!(edges[4].0, [68, 68, 68, 255]);
    assert!(
        edges[5..]
            .iter()
            .all(|e| e.0 == [34, 68, 102, 255] && e.1 == 6.)
    );
}

#[test]
fn split_cells_close_at_the_page_edge_and_resume_without_repeating_text() {
    use cmedit::vector::{Kind::Stroke, Rect};
    let lines = (0..120).map(|i| format!("Row{i:03}")).collect::<Vec<_>>();
    let data = docx(&format!(
        r#"
        <w:tbl><w:tblPr><w:tblBorders>
        <w:top w:val="single" w:sz="4"/><w:bottom w:val="single" w:sz="4"/>
        <w:insideH w:val="single" w:sz="4"/><w:left w:val="single" w:sz="4"/>
        <w:right w:val="single" w:sz="4"/>
        </w:tblBorders></w:tblPr>
        <w:tr><w:tc>{}</w:tc></w:tr><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
        lines.iter().map(|s| para(s)).collect::<String>(),
        para("Last")
    ));
    let book = open(&data);
    assert!(book.count() >= 3);
    let mut words = vec![];
    for i in 0..book.count() {
        let s = page(&book, i);
        words.extend(text(&s).split_whitespace().map(str::to_owned));
        let edges = contents(&s)
            .iter()
            .filter_map(|node| {
                let Stroke(path, _, _) = &node.op else {
                    return None;
                };
                Some(path.bounds()?.map(node.m))
            })
            .collect::<Vec<Rect>>();
        let bottom = edges.iter().map(|r| r.bottom()).fold(0., f32::max);
        assert!(bottom < s.height);
        assert!(edges.iter().any(|r| r.w > 0. && r.y == bottom));
        assert_eq!(
            edges
                .iter()
                .filter(|r| r.h > 0. && r.bottom() == bottom)
                .count(),
            2
        );
    }
    assert_eq!(words.pop().as_deref(), Some("Last"));
    assert_eq!(words, lines);
}

#[test]
fn merge_ends_at_a_gap_or_changed_span_and_inherits_the_table_bottom() {
    use cmedit::vector::{Brush, Kind::Stroke};
    let start = r#"<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc></w:tr>"#;
    let continued = |span: &str| {
        format!(
            r#"<w:tr><w:tc><w:tcPr><w:vMerge/>{span}</w:tcPr>{}</w:tc></w:tr>"#,
            para("Visible")
        )
    };
    let table = |rows: &str| {
        page(
            &open(&docx(&format!(
                r#"
        <w:tbl><w:tblPr><w:tblBorders><w:bottom w:val="single" w:color="345678" w:sz="8"/></w:tblBorders></w:tblPr>
        {start}{rows}</w:tbl>"#
            ))),
            0,
        )
    };
    assert!(text(&table(&continued(r#"<w:gridSpan w:val="2"/>"#))).contains("Visible"));
    assert!(text(&table(&format!("<w:tr/>{}", continued("")))).contains("Visible"));
    let merged = table(&continued(""));
    assert!(!text(&merged).contains("Visible"));
    assert_eq!(
        contents(&merged)
            .iter()
            .filter(|n| matches!(n.op, Stroke(_, Brush::Solid([52, 86, 120, 255]), _)))
            .count(),
        1
    );
}

#[test]
fn vertical_table_selection_keeps_the_order_of_closed_cells() {
    let data = docx(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2100"/><w:gridCol w:w="2100"/></w:tblGrid>
      <w:tr><w:trPr><w:trHeight w:val="1000"/></w:trPr>
        <w:tc><w:tcPr><w:vMerge w:val="restart"/><w:textDirection w:val="btLr"/></w:tcPr>
          <w:p><w:r><w:t>Up</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Origin</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr><w:trPr><w:trHeight w:val="1000"/></w:trPr>
        <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
        <w:tc><w:tcPr><w:textDirection w:val="tbRl"/></w:tcPr><w:p><w:r><w:t>Down</w:t></w:r></w:p></w:tc>
      </w:tr></w:tbl>"#,
    );
    let scene = page(&open(&data), 0);
    assert_eq!(text(&scene), "Origin\n\nDown\n\nUp");
    for (word, dir) in [("Down", 1), ("Up", 3)] {
        let r = scene
            .glyphs
            .iter()
            .filter(|g| g.direction() == dir)
            .map(|g| g.bounds)
            .reduce(cmedit::vector::Rect::union)
            .unwrap();
        assert_eq!(selection::text_in(&scene.glyphs, r).0, word);
    }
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
fn inherited_emphasis_toggles_once_per_style_and_direct_formatting_wins() {
    let styles = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Lead"><w:rPr><w:b/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="Default" w:default="1"><w:rPr><w:i/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="Strong"><w:rPr><w:b/></w:rPr></w:style>
        <w:style w:type="character" w:styleId="Link"><w:basedOn w:val="Strong"/><w:rPr><w:b/><w:u/></w:rPr></w:style>
    </w:styles>"#;
    let source = r#"<w:body><w:p><w:pPr><w:pStyle w:val="Lead"/></w:pPr>
        <w:r><w:t>A</w:t></w:r>
        <w:r><w:rPr><w:rStyle w:val="Link"/></w:rPr><w:t>B</w:t></w:r>
        <w:r><w:rPr><w:rStyle w:val="Link"/><w:b/></w:rPr><w:t>C</w:t></w:r>
        <w:r><w:rPr><w:rStyle w:val="Missing"/><w:b w:val="0"/></w:rPr><w:t>D</w:t></w:r>
    </w:p></w:body>"#;
    let data = zip(&[("word/document.xml", source), ("word/styles.xml", styles)]);
    let s = page(&open(&data), 0);
    let actual = s
        .glyphs
        .iter()
        .map(|g| (g.style.bold, g.style.italic, g.style.underline))
        .collect::<Vec<_>>();
    assert_eq!(
        actual,
        [
            (true, true, false),
            (false, false, true),
            (true, false, true),
            (false, true, false)
        ]
    );
}

#[test]
fn hidden_list_numbers_keep_the_level_indent_and_tab() {
    let nums = r#"<w:numbering><w:abstractNum w:abstractNumId="1">
      <w:lvl w:ilvl="0"><w:numFmt w:val="none"/><w:lvlText w:val=""/>
        <w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr>
      </w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#;
    let body = r#"<w:body><w:p><w:r><w:t>X</w:t></w:r></w:p>
      <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Y</w:t></w:r></w:p>
      <w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr><w:ind w:left="1080"/></w:pPr><w:r><w:t>Z</w:t></w:r></w:p>
      </w:body>"#;
    let file = zip(&[("word/document.xml", body), ("word/numbering.xml", nums)]);
    let scene = page(&open(&file), 0);
    assert_eq!(text(&scene), "X\nY\nZ");
    let [x, y, z] = &*scene.glyphs else {
        panic!("unexpected glyphs")
    };
    assert_eq!(y.bounds.x - x.bounds.x, 36.);
    assert_eq!(z.bounds.x - x.bounds.x, 54.);
}

#[test]
fn numbering_styles_and_overrides_resolve_before_pagination() {
    let styles = r#"<w:styles>
      <w:style w:styleId="Base"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>
      <w:style w:styleId="Alias" w:type="numbering"><w:basedOn w:val="Base"/></w:style>
      <w:style w:styleId="Nested"><w:basedOn w:val="Base"/></w:style>
    </w:styles>"#;
    let nums = r#"<w:numbering>
      <w:abstractNum w:abstractNumId="0">
        <w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:suff w:val="space"/></w:lvl>
        <w:lvl w:ilvl="1"><w:pStyle w:val="Nested"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%1.%2)"/><w:suff w:val="space"/></w:lvl>
      </w:abstractNum>
      <w:abstractNum w:abstractNumId="3"><w:numStyleLink w:val="Alias"/></w:abstractNum>
      <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
      <w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="10"/></w:lvlOverride></w:num>
      <w:num w:numId="3"><w:abstractNumId w:val="3"/></w:num>
    </w:numbering>"#;
    let list = |id| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:numId w:val="{id}"/></w:numPr></w:pPr><w:r><w:t>X</w:t></w:r></w:p>"#
        )
    };
    let sub = r#"<w:p><w:pPr><w:pStyle w:val="Nested"/></w:pPr><w:r><w:t>Y</w:t></w:r></w:p>"#;
    let body = format!(
        "<w:body>{}{sub}{sub}{}{sub}{}{}{}</w:body>",
        list(1),
        list(2),
        list(1),
        list(2),
        list(3)
    );
    let file = zip(&[
        ("word/document.xml", &body),
        ("word/styles.xml", styles),
        ("word/numbering.xml", nums),
    ]);
    assert_eq!(
        text(&page(&open(&file), 0)),
        "1. X\n1.a) Y\n1.b) Y\n10. X\n10.a) Y\n11. X\n12. X\n13. X"
    );
}

#[test]
fn decimal_tabs_accept_both_separators_and_positional_tabs_respect_indents() {
    let file = docx(
        r#"
        <w:p><w:pPr><w:tabs><w:tab w:val="decimal" w:pos="2160" w:leader="dot"/></w:tabs></w:pPr>
          <w:r><w:t>Apples</w:t><w:tab/><w:t>1,75</w:t></w:r></w:p>
        <w:p><w:pPr><w:tabs><w:tab w:val="decimal" w:pos="2160"/></w:tabs></w:pPr>
          <w:r><w:tab/><w:t>567.50</w:t></w:r></w:p>
        <w:p><w:pPr><w:ind w:right="360"/></w:pPr>
          <w:r><w:ptab w:alignment="right" w:relativeTo="indent"/><w:t>Z</w:t></w:r></w:p>
        <w:p><w:r><w:ptab w:alignment="center" w:relativeTo="margin"/><w:t>Y</w:t></w:r></w:p>"#,
    );
    let scene = page(&open(&file), 0);
    let at = |s: &str| {
        scene
            .glyphs
            .iter()
            .find(|g| g.text.as_ref() == s)
            .unwrap()
            .bounds
    };
    assert!((at(",").x - 180.).abs() < 0.001);
    assert!((at(".").x - 180.).abs() < 0.001);
    assert!((at("Z").right() - 522.).abs() < 0.001);
    assert!((at("Y").x + 0.5 * at("Y").w - 306.).abs() < 0.001);
    // Leader dots are decoration. Copy the actual decimal point only.
    assert_eq!(
        scene
            .glyphs
            .iter()
            .filter(|g| g.text.as_ref() == ".")
            .count(),
        1
    );
}

#[test]
fn justify_after_last_tab_and_honour_manual_break_compatibility() {
    let source = r#"<w:document><w:body><w:p>
        <w:pPr><w:jc w:val="both"/></w:pPr>
        <w:r><w:t>A B</w:t><w:tab/><w:t>C D</w:t><w:br/><w:t>E F</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let layout = |flag| {
        let settings = format!(
            r#"<w:settings><w:compat><w:doNotExpandShiftReturn w:val="{flag}"/></w:compat></w:settings>"#
        );
        let file = zip(&[
            ("word/document.xml", source),
            ("word/settings.xml", &settings),
        ]);
        page(&open(&file), 0)
    };
    let expanded = layout(0);
    let natural = layout(1);
    let x = |s: &Scene, c: &str| {
        s.glyphs
            .iter()
            .find(|g| g.text.as_ref() == c)
            .unwrap()
            .bounds
            .right()
    };
    for c in ["A", "B", "C", "E", "F"] {
        assert_eq!(x(&expanded, c), x(&natural, c));
    }
    assert!((x(&expanded, "D") - 540.).abs() < 0.001);
    assert!(x(&natural, "D") < 160.);
}

#[test]
fn word_2013_compatibility_can_compress_an_internal_space_to_fit() {
    let body = r#"<w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t>Hello Work</w:t></w:r></w:p>"#;
    let base = page(&open(&docx(body)), 0);
    let line = base.glyphs.last().unwrap().bounds.right() - base.glyphs[0].bounds.x;
    let gap = base
        .glyphs
        .iter()
        .find(|g| g.text.as_ref() == " ")
        .unwrap()
        .bounds
        .w;
    let w = ((line - gap / 8. + 144.) * 20.).round() as u32;
    let source = format!(
        r#"<w:document><w:body>{body}<w:sectPr><w:pgSz w:w="{w}"/></w:sectPr></w:body></w:document>"#
    );
    let same_line = |mode| {
        let settings = format!(
            r#"<w:settings><w:compat><w:compatSetting w:name="compatibilityMode" w:val="{mode}"/></w:compat></w:settings>"#
        );
        let file = zip(&[
            ("word/document.xml", &source),
            ("word/settings.xml", &settings),
        ]);
        let s = page(&open(&file), 0);
        s.glyphs.first().unwrap().bounds.y == s.glyphs.last().unwrap().bounds.y
    };
    assert!(same_line(15));
    assert!(!same_line(14));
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

#[test]
fn drawing_geometry_and_math_share_the_page_with_text() {
    let data = docx(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="635000"/><wps:wsp><wps:spPr><a:prstGeom prst="ellipse"/><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t>Box</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></wp:inline></w:drawing></w:r></w:p>
    <w:p><m:oMath><m:f><m:num><m:r><m:t>x</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath></w:p>"#,
    );
    let s = page(&open(&data), 0);
    assert!(text(&s).contains("Box"));
    let img = render(&s, 300, 240, Matrix::ID, [0; 4], &|| false)
        .unwrap()
        .image;
    assert_eq!(img.pixels[98 * 300 + 139], [255, 0, 0, 255]);
    assert_eq!(img.pixels[72 * 300 + 72], [255; 4]);
    assert!(img.pixels[130 * 300..].iter().any(|c| c[0] < 150))
}

#[test]
fn equations_have_their_own_alignment_and_preserve_inline_text_flow() {
    let run = "<m:r><m:t>x=y</m:t></m:r>";
    let display = |align| {
        format!(
            r#"<w:p><m:oMathPara>
        <m:oMathParaPr><m:jc m:val="{align}"/></m:oMathParaPr>
        <m:oMath>{run}</m:oMath></m:oMathPara></w:p>"#
        )
    };
    let file = docx(&format!(
        r#"{}{}{}
        <w:p><w:r><w:t>L</w:t></w:r><m:oMath>{run}</m:oMath><w:r><w:t>R</w:t></w:r></w:p>"#,
        display("left"),
        display("centerGroup"),
        display("right")
    ));
    let book = open(&file);
    let eq = book.equations(0).collect::<Vec<_>>();
    assert_eq!(eq.len(), 4);
    assert_eq!(eq[0].x, 72.);
    assert!((eq[1].x + eq[1].w / 2. - 306.).abs() < 0.001);
    assert!((eq[2].right() - 540.).abs() < 0.001);
    let s = page(&book, 0);
    assert_eq!(s.glyphs.len(), 2);
    assert!((s.glyphs[0].bounds.right() - eq[3].x).abs() < 0.001);
    assert!((s.glyphs[1].bounds.x - eq[3].right()).abs() < 0.001);
}

#[test]
fn math_relations_are_spaced_and_an_initial_minus_is_unary() {
    let eq = |s: &str| {
        let data = docx(&format!(
            "<w:p><m:oMath><m:r><m:t>{s}</m:t></m:r></m:oMath></w:p>"
        ));
        open(&data).equations(0).next().unwrap().w
    };
    let gap = |c| eq(&format!("a{c}b")) - eq("a") - eq(c) - eq("b");
    assert!(gap("=") > gap("+") && gap("+") > 0.);
    assert!((eq("-a") - eq("-") - eq("a")).abs() < 0.01);
    assert_eq!(eq("x = y + z"), eq("x=y+z"));
}

fn chart_file(xml: &str) -> Vec<u8> {
    zip(&[
        (
            "word/document.xml",
            r#"<w:document><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx="3810000" cy="2286000"/><c:chart r:id="A"/></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships><Relationship Id="A" Type="c/chart" Target="charts/plot.xml"/></Relationships>"#,
        ),
        ("word/charts/plot.xml", xml),
    ])
}

#[test]
fn chart_uses_cached_points_and_ignores_declared_point_count() {
    let data = chart_file(
        r#"<c:chartSpace><c:chart><c:plotArea><c:barChart><c:ser><c:spPr><a:solidFill><a:srgbClr val="118833"/></a:solidFill></c:spPr><c:val><c:numRef><c:f>External.xlsx!A2</c:f><c:numCache><c:ptCount val="1000000000"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>3</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#,
    );
    let s = page(&open(&data), 0);
    let img = render(&s, 400, 270, Matrix::ID, [0; 4], &|| false)
        .unwrap()
        .image;
    assert!(
        img.pixels
            .iter()
            .filter(|c| **c == [17, 136, 51, 255])
            .count()
            > 1500
    )
}

#[test]
fn document_relationship_and_unique_word_override_precede_path_guessing() {
    let body = "<w:body><w:p><w:r><w:t>body</w:t></w:r></w:p></w:body>";
    let other = "<w:body><w:p><w:r><w:t>decoy</w:t></w:r></w:p></w:body>";
    let types = r#"<Types><Override PartName="/story%20part.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml"/></Types>"#;
    let rels = r#"<Relationships><Relationship Id="3" Type="a/officeDocument" TargetMode="External" Target="word/document.xml"/><Relationship Id="2" Type="a/officeDocument" Target="../no"/><Relationship Id="9" Type="a/officeDocument" Target="Story%20part.xml"/></Relationships>"#;
    for meta in [("[Content_Types].xml", types), ("_rels/.rels", rels)] {
        let bytes = zip(&[meta, ("word/document.xml", other), ("story part.xml", body)]);
        assert_eq!(
            office::open(Cursor::new(&bytes)).unwrap().body().text(),
            "body"
        );
        assert_eq!(text(&page(&open(&bytes), 0)), "body")
    }
    let data = zip(&[("package/word/document.xml", body)]);
    assert_eq!(text(&page(&open(&data), 0)), "body");
}

#[test]
fn note_numbers_follow_references_and_unreferenced_notes_stay_hidden() {
    let body = r#"<w:document><w:body><w:p><w:r><w:t>Body</w:t><w:footnoteReference w:id="87"/><w:footnoteReference w:id="0"/><w:endnoteReference w:id="17"/></w:r></w:p></w:body></w:document>"#;
    let rels = r#"<Relationships><Relationship Id="n" Type="word/footnotes" Target="footnotes.xml"/><Relationship Id="e" Type="word/endnotes" Target="endnotes.xml"/></Relationships>"#;
    let foot = r#"<w:footnotes><w:footnote w:id="0"><w:p><w:r><w:footnoteRef/><w:t>Beta</w:t></w:r></w:p></w:footnote><w:footnote w:id="87"><w:p><w:r><w:footnoteRef/><w:t>Alpha</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
    let end = r#"<w:endnotes><w:endnote w:id="1"><w:p><w:r><w:t>Hidden</w:t></w:r></w:p></w:endnote><w:endnote w:id="17"><w:p><w:r><w:endnoteRef/><w:t>Tail</w:t></w:r></w:p></w:endnote></w:endnotes>"#;
    let data = zip(&[
        ("word/document.xml", body),
        ("word/_rels/document.xml.rels", rels),
        ("word/footnotes.xml", foot),
        ("word/endnotes.xml", end),
    ]);
    let scene = page(&open(&data), 0);
    let content = scene.glyphs.iter().map(|g| &*g.text).collect::<String>();
    assert!(
        content.contains("Body12i") && content.contains("iTail"),
        "{content}"
    );
    assert!(
        content.ends_with("1Alpha2Beta") && !content.contains("Hidden"),
        "{content}"
    );
    let alpha = scene
        .glyphs
        .iter()
        .find(|g| &*g.text == "A")
        .unwrap()
        .bounds;
    let beta = scene
        .glyphs
        .iter()
        .find(|g| &*g.text == "B" && g.bounds.y > alpha.y)
        .unwrap()
        .bounds;
    // Adjacent selection bands share a boundary. The notes appear below
    // the body in reference order with neither overlap nor a spurious gap.
    assert!(alpha.y > scene.height * 0.6 && beta.y > alpha.y);
    assert!(
        (beta.y - alpha.bottom()).abs() < 0.001,
        "{alpha:?} {beta:?}"
    );
}

#[test]
fn ordinary_spacing_list_indentation_and_colours_use_the_shared_reader() {
    use cmedit::{
        document::Document,
        editor::Editor,
        input::Key,
        render::{Screen, Style, draw},
    };
    let content = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:color w:val="A06FC1"/></w:rPr><w:t>Book</w:t></w:r></w:p><w:p/><w:p><w:pPr><w:numPr><w:ilvl w:val="1"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p><w:p><w:r><w:t>Final</w:t></w:r></w:p>"#;
    let reader = office::open(Cursor::new(docx(content))).unwrap();
    assert_eq!(reader.body().text(), "Book\n• First\nFinal");
    assert_eq!(reader.export().text(), "Book\n\n• First\nFinal\n");
    let mut e = Editor::new(16, 41, Default::default());
    e.loaded(Document::reader(reader));
    let mut s = Screen::default();
    draw(&e, &mut s);
    assert_eq!(s.line_text(1).trim_end(), "                  Book");
    assert!(s.line_text(2).trim().is_empty());
    assert_eq!(s.line_text(3).trim_end(), "   • First");
    assert_eq!(s.line_text(4).trim_end(), "Final");
    assert!(matches!(s.cells[41+18].style,Style::Rich(style,Some([160,111,193])) if style.bold));
    e.update(Key::Ctrl('a'));
    e.update(Key::Ctrl('c'));
    assert_eq!(e.clipboard, "Book\n\n• First\nFinal\n");
    assert!(!e.doc().modified());
}

#[test]
fn a_long_open_message_keeps_the_graphical_page_count_after_reflow() {
    use cmedit::{
        document::Document,
        editor::Editor,
        input::Key,
        render::{Screen, draw},
    };
    let bytes = docx(&format!("{}{BR}{}", para("First"), para("Second")));
    let mut reader = office::open(Cursor::new(&bytes)).unwrap();
    reader.pages = Some(std::sync::Arc::new(open(&bytes)));
    let mut e = Editor::new(16, 100, Default::default());
    e.loaded(Document::reader(reader));
    assert!(!e.doc().showing_vector());
    e.update(Key::Alt('t'));
    e.status = format!("Opened /{}book.docx", "long-directory/".repeat(10));
    let mut screen = Screen::default();
    draw(&e, &mut screen);
    let status = screen.line_text(14);
    assert!(status.contains("Page 1/2"), "{status}");
    assert!(status.contains("100%") && !status.contains("Ln 1 of"));
}

#[test]
fn reader_places_recover_soft_rows_and_separators_without_saving_display_indices() {
    use cmedit::{
        config::Config,
        document::{Document, Place},
        editor::Editor,
    };
    let bytes = docx(&format!(
        "{}{BR}{}",
        para("Introduction"),
        para(&"abcdef".repeat(200))
    ));
    let view = |cols, place| {
        let mut d = Document::reader(office::open(Cursor::new(&bytes)).unwrap());
        if let Some(p) = place {
            d.set_place(p);
        }
        let mut e = Editor::new(
            9,
            cols,
            Config {
                vertical_bar: false,
                ..Default::default()
            },
        );
        e.loaded(d);
        e
    };
    let mut e = view(24, None);
    for (line, after) in [(1, 1), (2, 2), (8, 0)] {
        e.scroll_to(line);
        let saved = e.doc().reading_position();
        assert_eq!(saved.after, after);
        let parsed = Place::parse(&saved.to_string()).unwrap();
        assert_eq!(saved, parsed);
        let reopened = view(24, Some(parsed));
        assert_eq!(reopened.doc().top.line, line);
        let wider = view(40, Some(parsed));
        let restored = wider.doc().reading_position();
        assert_eq!((restored.line, restored.after), (saved.line, saved.after));
        assert!(restored.col <= saved.col && saved.col - restored.col < 40);
        e.doc_mut().set_place(parsed);
        assert_eq!(e.doc().top.line, line);
    }
    assert_eq!(Place::parse("14"), Place::parse("0:14"));
    for bad in ["0:0:0", "1:0:0:3", "0:0:4:1:8", "1:2:9999999999:0"] {
        assert!(Place::parse(bad).is_none());
    }
}

#[test]
fn reflow_at_a_short_last_page_returns_to_that_page() {
    use cmedit::{
        config::{Config, PageMode},
        document::Document,
        editor::Editor,
        input::{Key, Nav},
    };
    let bytes = docx(
        &(0..8)
            .map(|n| format!("<w:p/>{}", para(&format!("Part {n}"))))
            .collect::<Vec<_>>()
            .join(BR),
    );
    let mut reader = office::open(Cursor::new(&bytes)).unwrap();
    let book = open(&bytes);
    let last = book.count() - 1;
    assert!(last > 0);
    reader.pages = Some(std::sync::Arc::new(book));
    let mut e = Editor::new(
        14,
        72,
        Config {
            docx_view: PageMode::Page,
            ..Default::default()
        },
    );
    e.loaded(Document::reader(reader));
    e.update(Key::Nav(Nav::End, Default::default()));
    assert_eq!(e.doc().pages().unwrap().index, last);
    e.update(Key::Alt('t'));
    assert!(e.doc().pages().is_none());
    assert_eq!(e.doc().buffer.line(e.doc().cursor.line), "Part 7");
    e.update(Key::Alt('t'));
    assert_eq!(e.doc().pages().unwrap().index, last);
    e.update(Key::Alt('t'));
    e.update(Key::Nav(Nav::Home, Default::default()));
    e.update(Key::Alt('t'));
    assert_eq!(e.doc().pages().unwrap().index, 0);
}

#[test]
fn word_combination_chart_preserves_the_line_and_columns_on_separate_scales() {
    let data = chart_file(
        r#"<c:chartSpace><c:chart><c:plotArea>
        <c:barChart><c:barDir val="col"/><c:ser><c:tx><c:v>Temperature</c:v></c:tx>
        <c:spPr><a:solidFill><a:srgbClr val="3040CC"/></a:solidFill></c:spPr>
        <c:val><c:numLit><c:pt idx="0"><c:v>2</c:v></c:pt><c:pt idx="1"><c:v>4</c:v></c:pt></c:numLit></c:val>
        </c:ser><c:axId val="3000000001"/><c:axId val="3000000002"/></c:barChart>
        <c:lineChart><c:ser><c:tx><c:v>Visitors</c:v></c:tx>
        <c:spPr><a:ln w="38100"><a:solidFill><a:srgbClr val="DD2020"/></a:solidFill></a:ln></c:spPr>
        <c:marker><c:symbol val="diamond"/><c:size val="12"/></c:marker>
        <c:val><c:numLit><c:pt idx="0"><c:v>2200</c:v></c:pt><c:pt idx="1"><c:v>300</c:v></c:pt></c:numLit></c:val>
        </c:ser><c:axId val="4000000001"/><c:axId val="4000000002"/></c:lineChart>
        <c:catAx><c:axId val="3000000001"/><c:axPos val="b"/></c:catAx>
        <c:valAx><c:axId val="3000000002"/><c:axPos val="l"/></c:valAx>
        <c:catAx><c:axId val="4000000001"/><c:axPos val="t"/></c:catAx>
        <c:valAx><c:axId val="4000000002"/><c:axPos val="r"/></c:valAx>
        </c:plotArea><c:legend><c:legendPos val="b"/></c:legend></c:chart></c:chartSpace>"#,
    );
    let s = page(&open(&data), 0);
    assert!(text(&s).is_empty(), "chart labels are not body text");
    let img = render(&s, 400, 270, Matrix::ID, [0; 4], &|| false)
        .unwrap()
        .image;
    let count = |color| img.pixels.iter().filter(|p| **p == color).count();
    assert!(
        count([48, 64, 204, 255]) > 2000,
        "missing or rescaled columns"
    );
    assert!(count([221, 32, 32, 255]) > 180, "missing line");
}

#[test]
fn chart_point_limit_is_shared_by_all_plots() {
    let values = (0..2049)
        .map(|i| format!(r#"<c:pt idx="{i}"><c:v>{i}</c:v></c:pt>"#))
        .collect::<String>();
    let plot = format!(
        r#"<c:barChart><c:ser><c:spPr><a:solidFill><a:srgbClr val="118833"/></a:solidFill></c:spPr>
          <c:val><c:numLit>{values}</c:numLit></c:val></c:ser></c:barChart>"#
    );
    let file = chart_file(&format!(
        "<c:chartSpace><c:chart><c:plotArea>{}</c:plotArea></c:chart></c:chartSpace>",
        plot.repeat(16)
    ));
    let s = page(&open(&file), 0);
    assert!(
        s.retained_bytes() < 128 * 1024,
        "an over-budget chart must stay a small placeholder"
    );
}

#[test]
fn word_decoration_patterns_keep_ink_colour_and_selectable_text_independent() {
    use cmedit::vector::{Brush, Join, Kind};
    let scene = page(
        &open(&docx(
            r#"<w:p>
        <w:r><w:rPr><w:u w:val="double" w:color="224466"/></w:rPr><w:t>double</w:t></w:r>
        <w:r><w:rPr><w:u w:val="dotted" w:color="33aa44"/></w:rPr><w:t>dots</w:t></w:r>
        <w:r><w:rPr><w:u w:val="wave" w:color="dd0022"/></w:rPr><w:t>wave</w:t></w:r>
        <w:r><w:rPr><w:u w:val="none" w:color="aa66ff"/></w:rPr><w:t>plain</w:t></w:r>
        <w:r><w:rPr><w:dstrike/><w:strike w:val="0"/><w:color w:val="7711ee"/></w:rPr><w:t>strike</w:t></w:r>
        </w:p>"#,
        )),
        0,
    );
    assert_eq!(text(&scene), "doubledotswaveplainstrike");
    assert!(scene.glyphs[..14].iter().all(|g| g.style.underline));
    assert!(scene.glyphs[14..19].iter().all(|g| !g.style.underline));
    assert!(scene.glyphs[19..].iter().all(|g| g.style.strike));
    let rules = |ink| {
        contents(&scene)
            .iter()
            .filter(|node| {
                node.glyph.is_none()
                    && matches!(&node.op,Kind::Fill(_,Brush::Solid(c),_) if *c==ink)
            })
            .count()
    };
    assert_eq!(rules([34, 68, 102, 255]), 2);
    assert_eq!(rules([119, 17, 238, 255]), 2);
    assert_eq!(rules([170, 102, 255, 255]), 0);
    let mut dots = false;
    let mut wave = false;
    for node in contents(&scene) {
        if let Kind::Stroke(path, Brush::Solid(ink), pen) = &node.op {
            match ink {
                [51, 170, 68, 255] => {
                    dots = true;
                    assert_eq!(&*pen.dash, [pen.width, pen.width]);
                }
                [221, 0, 34, 255] => {
                    wave = true;
                    assert!(path.0.len() > 4 && pen.join == Join::Round);
                }
                _ => {}
            }
        }
    }
    assert!(dots && wave);
}

#[test]
fn page_field_switches_use_the_section_number_and_completed_counts() {
    let page_fields = r#"<w:p><w:r><w:pgNum/><w:t>|</w:t></w:r>
        <w:fldSimple w:instr=" PAGE \* Arabic "><w:r><w:t>0</w:t></w:r></w:fldSimple>
        <w:r><w:t>|</w:t><w:fldChar w:fldCharType="begin"/>
        <w:instrText>PA</w:instrText><w:instrText>GE \* ROMAN</w:instrText>
        <w:fldChar w:fldCharType="end"/><w:t>|</w:t></w:r>
        <w:fldSimple w:instr="page \* alphabetic"><w:r><w:t>z</w:t></w:r></w:fldSimple></w:p>"#;
    let counts = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/><w:instrText> NUMPAGES \* roman </w:instrText>
        <w:fldChar w:fldCharType="separate"/><w:t>8</w:t><w:fldChar w:fldCharType="end"/></w:r></w:p>
        <w:p><w:fldSimple w:instr="SECTIONPAGES \* ALPHABETIC"><w:r><w:t>8</w:t></w:r></w:fldSimple></w:p>"#;
    let section = r#"<w:sectPr><w:pgNumType w:start="4" w:fmt="lowerRoman"/></w:sectPr>"#;
    let bytes = docx(&format!("{page_fields}{counts}{BR}{page_fields}{section}"));
    let book = open(&bytes);
    assert_eq!(book.count(), 2);
    assert_eq!(text(&page(&book, 0)), "iv|4|IV|d\nii\nB");
    assert_eq!(text(&page(&book, 1)), "v|5|V|e");
}

#[test]
fn document_properties_use_internal_relationships_and_fallback_to_cached_results() {
    let body = r#"<w:document><w:body>
        <w:p><w:fldSimple w:instr="TITLE"><w:r><w:t>old title</w:t></w:r></w:fldSimple></w:p>
        <w:p><w:r><w:fldChar w:fldCharType="begin"/><w:instrText>Author</w:instrText>
        <w:fldChar w:fldCharType="separate"/><w:t>old author</w:t><w:fldChar w:fldCharType="end"/></w:r></w:p>
        <w:p><w:fldSimple w:instr="STYLEREF Foo"><w:r><w:t>unresolved</w:t></w:r></w:fldSimple></w:p>
    </w:body></w:document>"#;
    let core = r#"<cp:coreProperties xmlns:d="http://purl.org/dc/elements/1.1/">
        <cp:title>wrong namespace</cp:title><d:title>  Tide &amp; sky </d:title><d:creator>Bea</d:creator>
        </cp:coreProperties>"#;
    for (mode, want) in [
        ("Internal", "Tide & sky\nBea\nunresolved"),
        ("External", "old title\nold author\nunresolved"),
    ] {
        let rels = format!(
            r#"<Relationships><Relationship Id="r1" Type="metadata/core-properties" Target="props/about.xml" TargetMode="{mode}"/></Relationships>"#
        );
        let bytes = zip(&[
            ("word/document.xml", body),
            ("_rels/.rels", &rels),
            ("props/about.xml", core),
        ]);
        assert_eq!(text(&page(&open(&bytes), 0)), want);
    }
    let bytes = zip(&[("word/document.xml", body), ("docProps/core.xml", core)]);
    assert_eq!(text(&page(&open(&bytes), 0)), "Tide & sky\nBea\nunresolved");
}
