//! Synthetic PDF pages exercise the same object, text, image and drawing
//! paths as the interactive reader. No external renderer or fonts needed.
use cmedit::{
    formats::pdf::{Pdf, read},
    vector::{self, Matrix, Rect, Scene},
};
fn stream(b: &[u8], extra: &str) -> Vec<u8> {
    let mut data = format!("<< /Length {} {extra} >>\nstream\n", b.len()).into_bytes();
    data.extend_from_slice(b);
    data.extend_from_slice(b"\nendstream");
    data
}
fn document(content: &str, res: &str, attrs: &str, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut out=b"%PDF-1.5\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/MediaBox [0 0 200 100]/Kids[3 0 R]>> endobj\n".to_vec();
    out.extend(format!("3 0 obj <</Type/Page/Parent 2 0 R/Contents 4 0 R /Resources <<{res}>> {attrs}>> endobj\n4 0 obj\n").as_bytes());
    out.extend(stream(content.as_bytes(), ""));
    out.extend(b"\nendobj\n");
    for (i, b) in extra.iter().enumerate() {
        out.extend(format!("{} 0 obj\n", 5 + i).as_bytes());
        out.extend(b);
        out.extend(b"\nendobj\n")
    }
    out
}
fn page(bytes: Vec<u8>) -> Scene {
    Pdf::open(bytes)
        .unwrap()
        .render(0, &|_, _, _| None, &|| false)
        .unwrap()
}
fn render(s: &Scene) -> Vec<[u8; 4]> {
    let r = vector::render(
        s,
        s.width as usize,
        s.height as usize,
        Matrix::ID,
        [0; 4],
        &|| false,
    )
    .unwrap();
    assert_eq!(r.skipped, 0);
    assert!(!r.exhausted);
    r.image.pixels
}
#[test]
fn page_tree_crop_rotation_and_order() {
    for (angle, size, x, y) in [
        (0, (190., 90.), 5, 84),
        (90, (90., 190.), 5, 5),
        (180, (190., 90.), 184, 5),
        (270, (90., 190.), 84, 184),
        (-90, (90., 190.), 84, 184),
        (75, (190., 90.), 5, 84),
    ] {
        let s = page(document(
            "1 0 0 rg 10 0 10 10 re f",
            "",
            &format!("/CropBox [10 -20 240 90] /Rotate {angle}"),
            &[],
        ));
        assert_eq!((s.width, s.height), size);
        let pixels = render(&s);
        assert_eq!(pixels[y * s.width as usize + x], [255, 0, 0, 255]);
        assert_eq!(pixels[50 * s.width as usize + 50], [255; 4])
    }
    let bad = Pdf::open(b"%PDF-1.4\n1 0 obj".to_vec());
    assert!(bad.is_err())
}
#[test]
fn object_stream_and_revised_object() {
    let mut data=b"%PDF-1.5\n1 0 obj << /Type /Catalog /Pages 2 0 R >>endobj\n2 0 obj << /Kids [3 0 R] >>endobj\n9 0 obj ".to_vec();
    data.extend(stream(
        b"3 0 << /Type /Page /MediaBox [0 0 99 44] >>",
        "/Type /ObjStm /N 1 /First 4",
    ));
    data.extend(b" endobj\n");
    assert_eq!(
        Pdf::open(data.clone()).unwrap().size(0).unwrap(),
        Rect::new(0., 0., 99., 44.)
    );
    data.extend(b"3 0 obj << /Type /Page /MediaBox [0 0 50 100] >> endobj");
    assert_eq!(Pdf::open(data).unwrap().size(0).unwrap().w, 50.)
}
#[test]
fn clips_form_matrix_and_graphics_stack() {
    let content = "q 0 0 100 100 re W n 0 0 1 rg 0 0 200 100 re f Q q 1 0 0 1 120 20 cm /S Do Q";
    let s = page(document(
        content,
        "/XObject <</S 5 0 R>>",
        "",
        &[stream(
            b"1 0 0 rg 0 0 50 50 re f",
            "/Subtype /Form /Matrix [2 0 0 2 0 0] /BBox[0 0 10 10]",
        )],
    ));
    let px = render(&s);
    assert_eq!(px[5050], [0, 0, 255, 255]);
    assert_eq!(px[5101], [255; 4]);
    assert_eq!(px[70 * 200 + 130], [255, 0, 0, 255]);
    assert_eq!(px[70 * 200 + 141], [255; 4])
}
#[test]
fn adjusted_hairlines_are_inherited_by_forms_and_scoped_by_save_restore() {
    let scene = page(document(
        "0.125 w /S Do q /On gs 1 0 0 1 0 20 cm /S Do /Off gs 1 0 0 1 0 20 cm /S Do Q \
         1 0 0 1 0 60 cm /S Do",
        "/ExtGState <</On <</SA true>> /Off <</SA false>>>> /XObject <</S 5 0 R>>",
        "",
        &[stream(
            b"10 10.5 m 190 10.5 l S",
            "/Subtype /Form /BBox [0 0 200 15]",
        )],
    ));
    let px = render(&scene);
    let shade = |row: usize| px[(99 - row) * 200 + 100][0];
    assert!(shade(10) > 205 && shade(10) < 250);
    assert_eq!(shade(30), 0);
    assert_eq!(shade(50), shade(10));
    assert_eq!(shade(70), shade(10));
}

#[test]
fn embedded_font_tj_and_tounicode() {
    let data=document("BT /F 20 Tf 10 40 Td 2 Tc 50 Tz [(A) -500 (BA)] TJ ET","/Font <</F 5 0 R>>","",&[
        b"<</Type/Font/Subtype/TrueType/BaseFont/TestSans/FirstChar 65/Widths[700 500]/FontDescriptor 6 0 R/ToUnicode 8 0 R>>".to_vec(),
        b"<</Type/FontDescriptor/Flags 32/FontFile2 7 0 R>>".to_vec(),
        stream(include_bytes!("data/font/simple.ttf"),""),
        stream(b"2 beginbfchar <41> <03B1> <42> <03B2> endbfchar","")
    ]);
    let sc = page(data);
    let glyphs = &sc.glyphs;
    assert_eq!(glyphs.len(), 3);
    assert_eq!(&*glyphs[0].text, "α");
    assert_eq!(&*glyphs[1].text, "β");
    for (glyph, x) in glyphs.iter().zip([10., 23., 29.]) {
        assert!((glyph.bounds.x - x).abs() < 1e-4)
    }
    let pixels = render(&sc);
    assert_eq!(pixels[53 * 200 + 12], [0, 0, 0, 255])
}
#[test]
fn images_indirect_lengths_and_inline_masks() {
    let content = "q 10 0 0 10 10 10 cm /I Do Q q 1 0 0 rg 16 0 0 16 40 10 cm BI /W 8 /H 1 /IM true ID\nA\nEI Q q 1 0 0 rg 32 0 0 16 80 10 cm BI /W 8 /H 1 /IM true ID\nA\nEI Q";
    let data=document(content,"/XObject <</I 5 0 R>>","",&[
        b"<< /Type /XObject /Subtype /Image /Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 6 0 R >>stream\n\xff\0\0\0\0\xff\nendstream".to_vec(),
        b"6".to_vec()]);
    let sc = page(data);
    let px = render(&sc);
    assert_eq!(px[85 * 200 + 11], [255, 0, 0, 255]);
    assert_eq!(px[85 * 200 + 19], [0, 0, 255, 255]);
    // PdfRender interpolates the 2× stencil and keeps the 4× one sharp.
    assert_eq!(px[85 * 200 + 40], [255, 0, 0, 255]);
    assert_eq!(px[85 * 200 + 41], [255, 64, 64, 255]);
    assert_eq!(px[85 * 200 + 43], [255, 191, 191, 255]);
    assert_eq!(px[85 * 200 + 83], [255, 0, 0, 255]);
    assert_eq!(px[85 * 200 + 84], [255; 4])
}
#[test]
fn recursive_forms_and_hostile_repetition_are_bounded() {
    let s = page(document(
        "/F Do",
        "/XObject<</F 5 0 R>>",
        "",
        &[stream(b"/F Do", "/Subtype /Form /BBox[0 0 12 10]")],
    ));
    assert!(s.warnings.iter().any(|n| n.contains("Recursive")));
    for name in ["formbomb10.pdf", "t3bomb.pdf"] {
        let root = std::env::var("REFERENCE").unwrap_or_else(|_| "../cmedit-haskell".into());
        if let Ok(bytes) = std::fs::read(format!("{root}/docs/plans/bench/pdf/hostile/{name}")) {
            let s = page(bytes);
            assert!(!s.warnings.is_empty(), "{name}");
            assert!(s.glyphs.len() <= 200_000);
        }
    }
    assert!(read(b"%PDF-1\ntrailer << /Encrypt 55 0 R >>").is_err());
}
#[test]
fn flate_content_survives_a_stale_stream_length() {
    // Found by examples/format_fuzz.rs: with a wrong /Length the data runs
    // to `endstream`, so the EOL before it followed the Adler-32 trailer.
    let mut z = cmedit::formats::deflate::Zlib::default();
    let mut packed = z.feed(b"BT /F1 12 Tf 10 50 Td (Stale length) Tj ET");
    packed.extend(z.finish());
    let n = packed.len();
    for (length, stale, eol) in [
        ("6 0 R", n - 1, "\n"),
        ("6 0 R", n + 40, "\r\n"),
        ("6 0 R", n - 2, "\r"),
        (&*format!("{}", n - 3), 0, "\n"),
    ] {
        let mut out = b"%PDF-1.5\n1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n2 0 obj <</Type/Pages/MediaBox [0 0 200 100]/Kids[3 0 R]>> endobj\n3 0 obj <</Type/Page/Parent 2 0 R/Contents 4 0 R/Resources <</Font<</F1 5 0 R>>>>>> endobj\n".to_vec();
        out.extend(
            format!("4 0 obj\n<< /Length {length} /Filter /FlateDecode >>\nstream\n").as_bytes(),
        );
        out.extend(&packed);
        out.extend(format!("{eol}endstream\nendobj\n").as_bytes());
        out.extend(b"5 0 obj <</Type/Font/Subtype/Type1/BaseFont/Helvetica>> endobj\n");
        out.extend(format!("6 0 obj {stale} endobj\n").as_bytes());
        assert!(
            text(&out).contains("Stale length"),
            "{length} {stale} {eol:?}"
        );
    }
}
#[test]
fn cancellation_and_truncation() {
    let data = document("1 g 0 0 3 3 re f", "", "", &[]);
    let file = Pdf::open(data.clone()).unwrap();
    assert!(file.render(0, &|_, _, _| None, &|| true).is_err());
    for i in 0..data.len() {
        if let Ok(file) = Pdf::open(data[..i].to_vec()) {
            let _ = file.render(0, &|_, _, _| None, &|| false);
        }
    }
}

fn simple(body: &str, name: &str) -> Vec<u8> {
    document(
        body,
        "/Font<</F1 5 0 R>>",
        "",
        &[
            format!("<</Type/Font/Subtype/Type1/BaseFont/{name}/Encoding/WinAnsiEncoding>>")
                .into_bytes(),
        ],
    )
}
fn text(bytes: &[u8]) -> String {
    read(bytes).unwrap().parts[0].body.text().into_owned()
}
#[test]
fn pdf_escapes_hex_and_missing_resources() {
    let bytes = document(
        r"BT /F1 12 Tf 10 40 Td [(one\040) 20 (two)] TJ T* <FEFF00410042> Tj ET",
        "",
        "",
        &[],
    );
    assert_eq!(text(&bytes), "one two AB");
    let scene = page(bytes);
    assert_eq!(
        vector::selection::text_in(&scene.glyphs, scene.view_box()).0,
        "one two\nAB"
    );
    assert_eq!(
        text(&document(
            "BT (A compressed text stream.) Tj ET",
            "",
            "",
            &[]
        )),
        "A compressed text stream."
    );
    assert_eq!(
        text(&simple(
            "BT /F1 12 Tf 1 0 0 1 72 70 Tm <48 65 6C\n6c 6F 2> Tj (!) Tj ET",
            "Helvetica"
        )),
        "Hello !"
    );
}
#[test]
fn reading_view_uses_font_metrics_kerning_encoding_and_emphasis() {
    let run = |s: &str| {
        simple(
            &format!("BT /F1 12 Tf 1 0 0 1 72 70 Tm {s} ET"),
            "Helvetica",
        )
    };
    assert_eq!(
        text(&run("(Hello) Tj 1 0 0 1 110 70 Tm (world) Tj")),
        "Hello world"
    );
    assert_eq!(
        text(&run("[(Hel) -20 (lo) -15 (,) 0 ( there)] TJ")),
        "Hello, there"
    );
    assert_eq!(text(&run(r"(\223q\224\227\351) Tj")), "“q”—é");
    let d = read(&simple(
        "BT /F1 12 Tf 10 20 Td (Heavy) Tj ET",
        "Helvetica-BoldOblique",
    ))
    .unwrap();
    let style = &d.parts[0].spans[0];
    assert!(style.style.bold && style.style.italic);
    assert_eq!((style.start, style.end), (0, 5));
}
#[test]
fn one_code_can_select_a_letter_or_a_base_with_its_combining_marks() {
    let data = document(
        "BT /F 10 Tf 12 70 Td (AB) Tj -4 Ts 2 Tc (C) Tj ET",
        "/Font << /F 5 0 R >>", "", &[
            b"<< /Subtype/Type1 /BaseFont/Helvetica /FirstChar 65 /LastChar 67 /Widths [900 500 600] /ToUnicode 6 0 R >>".to_vec(),
            stream(b"3 beginbfchar <41> <FB03> <42> <00650301> <43> <00780079> endbfchar", ""),
        ]);
    let scene = page(data.clone());
    assert_eq!(
        scene.glyphs.iter().map(|g| &*g.text).collect::<Vec<_>>(),
        ["f", "f", "i", "e\u{301}", "x", "y"]
    );
    assert_eq!(text(&data), "ffie\u{301}xy");
    assert!(scene.glyphs.iter().all(|g| g.baseline == 30.));
    assert_eq!(scene.glyphs[4].bounds, Rect::new(26., 26., 4., 10.));
    for (x, w, want) in [
        (12., 3., "f"),
        (18., 3., "i"),
        (21., 5., "e\u{301}"),
        (30., 4., "y"),
    ] {
        let (got, marks) = vector::selection::text_in(&scene.glyphs, Rect::new(x, 18., w, 20.));
        assert_eq!(got, want);
        assert_eq!(marks.len(), 1);
        assert_eq!((marks[0].x, marks[0].w), (x, w));
    }
}

#[test]
fn composite_glyph_indices_are_not_unicode_and_ascii_labels_can_be_shared() {
    let bytes = document(
        "BT /F 12 Tf 10 50 Td (aa) Tj /C 12 Tf <0041> Tj /F 12 Tf (b) Tj ET",
        "/Font << /F 5 0 R /C 6 0 R >>",
        "",
        &[
            b"<< /Subtype/Type1 /BaseFont/Helvetica >>".to_vec(),
            b"<< /Subtype/Type0 /BaseFont/Indexed /Encoding/Identity-H /DescendantFonts [7 0 R] >>"
                .to_vec(),
            b"<< /Subtype/CIDFontType2 /DW 650 >>".to_vec(),
        ],
    );
    let s = page(bytes.clone());
    assert_eq!(s.glyphs.len(), 3);
    assert!((s.glyphs[0].bounds.w - 6.672).abs() < 0.001);
    assert!(std::sync::Arc::ptr_eq(&s.glyphs[0].text, &s.glyphs[1].text));
    assert_eq!(
        vector::selection::text_in(&s.glyphs, s.view_box()).0,
        "aa b"
    );
    assert_eq!(text(&bytes), "aa b");
}

#[test]
fn cached_form_reuse_charges_every_expanded_character_including_marks() {
    let unicode = format!("1 beginbfchar <41> <0061{}> endbfchar", "0301".repeat(31));
    let text = format!("BT /F 1 Tf 3 Tr 10 10 Td ({}) Tj ET", "A".repeat(1024));
    let scene = page(document(
        &"/X Do ".repeat(12),
        "/XObject <</X 5 0 R>> /Font <</F 6 0 R>>", "", &[
            stream(text.as_bytes(), "/Subtype /Form /BBox [0 0 200 100]"),
            b"<< /Subtype/Type1 /BaseFont/Helvetica /FirstChar 65 /LastChar 65 /Widths [1] /ToUnicode 7 0 R >>".to_vec(),
            stream(unicode.as_bytes(),""),
        ]));
    assert_eq!(scene.glyphs.len(), 6 * 1024);
    assert!(scene.glyphs.iter().all(|g| g.text.chars().count() == 32));
    assert!(scene.warnings.iter().any(|s| s.contains("too complex")));
}

#[test]
fn unicode_form_and_landscape_reflow() {
    let doc = document(
        "/X Do",
        "/XObject<</X 5 0 R>>/Font<</F 6 0 R>>",
        "",
        &[
            stream(
                br"BT /F 12 Tf 2 80 Td (\001rst) Tj ET",
                "/Subtype/Form/BBox[0 0 200 100]",
            ),
            b"<</Subtype/Type1/BaseFont/AAAAAA+Minion/ToUnicode 7 0 R>>".to_vec(),
            stream(b"1 beginbfchar <01><FB01> endbfchar", ""),
        ],
    );
    assert_eq!(text(&doc), "first");
    let doc = document(
        "BT /F 12 Tf 0 1 -1 0 10 10 Tm (Landscape 1) Tj 0 1 -1 0 26 10 Tm (Landscape 2) Tj ET",
        "/Font<</F 5 0 R>>",
        "/Rotate 90",
        &[b"<</Subtype/Type1/BaseFont/Helvetica>>".to_vec()],
    );
    assert_eq!(text(&doc), "Landscape 1 Landscape 2");
    let s = page(doc);
    assert_eq!(
        vector::selection::text_in(&s.glyphs, s.view_box()).0,
        "Landscape 1\nLandscape 2"
    );
}
#[test]
fn visual_lines_columns_and_soft_hyphens() {
    let mut ops = String::new();
    for row in 0..6 {
        for (x, c) in [(2, 'A'), (105, 'B')] {
            ops += &format!("BT /F1 10 Tf {x} {} Td ({c}{row}) Tj ET\n", 90 - row * 14)
        }
    }
    let d = simple(&ops, "Helvetica");
    let s = page(d.clone());
    assert_eq!(
        vector::selection::text_in(&s.glyphs, s.view_box()).0,
        "A0\nA1\nA2\nA3\nA4\nA5\n\nB0\nB1\nB2\nB3\nB4\nB5"
    );
    assert_eq!(text(&d), "A0 A1 A2 A3 A4 A5\n\nB0 B1 B2 B3 B4 B5");
    let d = simple(
        "BT /F1 12 Tf 10 80 Td (one hyphen-) Tj 0 -14 Td (ated) Tj ET",
        "Helvetica",
    );
    assert_eq!(text(&d), "one hyphenated");
}
#[test]
fn rotated_selection_uses_glyph_centres_and_deduplicates_shadows() {
    let s = page(simple(
        "BT /F1 12 Tf 0 1 -1 0 44 10 Tm (Axis) Tj 0 1 -1 0 44.1 10.1 Tm (Axis) Tj ET",
        "Helvetica",
    ));
    let (txt, boxes) = vector::selection::text_in(&s.glyphs, s.view_box());
    assert_eq!(txt, "Axis");
    assert_eq!(boxes.len(), 1);
    let r = s.glyphs[0].bounds;
    assert_eq!(
        vector::selection::text_in(&s.glyphs, Rect::new(r.x, r.y, r.w, r.h * 0.3)).0,
        ""
    );
    assert_eq!(vector::selection::text_in(&s.glyphs, r).0, "A");
}

fn shading(kind: usize, params: &str, data: &[u8]) -> Scene {
    let extra = format!(
        "/ShadingType {kind} /ColorSpace /DeviceGray /BitsPerCoordinate 8 /BitsPerComponent 8 {params}"
    );
    page(document(
        "/M sh",
        "/Shading << /M 5 0 R >>",
        "",
        &[stream(data, &extra)],
    ))
}

#[test]
fn nonlinear_mesh_function_applies_to_the_interpolated_parameter() {
    let free = [0, 0, 0, 0, 0, 200, 0, 255, 0, 0, 100, 0, 1, 200, 100, 255];
    let grid = [0, 0, 0, 200, 0, 255, 0, 100, 0, 200, 100, 255];
    for (ty, extra, data) in [
        (4, "/BitsPerFlag 8", &free[..]),
        (5, "/VerticesPerRow 2", &grid[..]),
    ] {
        for (range, reverse) in [("0 1", false), ("1 0", true)] {
            let scene = shading(
                ty,
                &format!(
                    "{extra} /Decode [0 255 0 255 {range}] /Function << /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 2 >>"
                ),
                data,
            );
            let pixels = render(&scene);
            assert!(scene.warnings.is_empty(), "{:?}", scene.warnings);
            assert!(scene.retained_bytes() >= 256 * 4);
            for x in [0, 24, 49, 99, 100, 160, 199] {
                let t = (x as f32 + 0.5) / 200.;
                let expected = (255. * (if reverse { 1. - t } else { t }).powi(2)).round() as u8;
                for y in [0, 40, 99] {
                    let got = pixels[y * 200 + x];
                    assert!(
                        got[0].abs_diff(expected) <= 1,
                        "{ty} {range} at {x},{y}: {got:?}, expected {expected}"
                    );
                    assert_eq!(got, [got[0], got[0], got[0], 255]);
                }
            }
        }
    }
}

#[test]
fn patch_mesh_reuses_the_edge_and_discards_an_incomplete_final_patch() {
    let params = "/BitsPerFlag 8 /Decode [0 255 0 255 0 1]";
    let boundary = [
        0, 0, 0, 0, 20, 0, 40, 0, 60, 20, 60, 40, 60, 60, 60, 60, 40, 60, 20, 60, 0, 40, 0, 20, 0,
    ];
    let shared = [
        1, 60, 70, 60, 80, 60, 90, 40, 90, 20, 90, 0, 90, 0, 80, 0, 70,
    ];
    let mut data = boundary.to_vec();
    data.extend([0, 0, 255, 255]);
    let single = render(&shading(6, params, &data));
    data.extend(shared);
    data.push(255);
    assert_eq!(render(&shading(6, params, &data)), single);
    data.push(0);
    let pair = render(&shading(6, params, &data));
    for x in 0..60 {
        let expected = (255. * (x as f32 + 0.5) / 60.).round() as u8;
        for y in [0, 30, 59, 60, 70, 89] {
            assert!(
                pair[(99 - y) * 200 + x][0].abs_diff(expected) <= 1,
                "at {x},{y}"
            );
        }
    }
    let mut tensor = boundary.to_vec();
    tensor.extend([20, 20, 20, 40, 40, 40, 40, 20, 0, 0, 255, 255]);
    assert_eq!(render(&shading(7, params, &tensor)), single);
    assert!(
        render(&shading(6, params, &[&shared[..], &[255, 0]].concat()))
            .iter()
            .all(|p| *p == [255; 4])
    );
}

// The same gradients, placements and mask sizes as PdfRenderSpec.
fn placements(content: &str, attrs: &str) -> Scene {
    let big: Vec<_> = (0..200u8)
        .flat_map(|y| (0..200u8).flat_map(move |x| [x, y, 128]))
        .collect();
    page(document(
        content,
        "/XObject << /I 5 0 R /M 6 0 R /F 7 0 R >>",
        attrs,
        &[
            stream(
                &big,
                "/Type /XObject /Subtype /Image /Width 200 /Height 200 /ColorSpace /DeviceRGB /BitsPerComponent 8",
            ),
            stream(
                &vec![15; 20 * 160],
                "/Type /XObject /Subtype /Image /Width 160 /Height 160 /ImageMask true /BitsPerComponent 1",
            ),
            stream(b"/I Do", "/Type /XObject /Subtype /Form /BBox [0 0 1 1]"),
        ],
    ))
}

fn retained_images(scene: &Scene) -> Vec<&cmedit::formats::image::Image> {
    use cmedit::{
        formats::image::Image,
        vector::{Kind, Node},
    };
    fn collect<'a>(items: &'a [Node], out: &mut Vec<&'a Image>) {
        for n in items {
            match &n.op {
                Kind::Image(pic, _) => out.push(pic),
                Kind::Group(g) => {
                    collect(&g.children, out);
                    if let Some(clip) = &g.clip {
                        collect(clip, out)
                    }
                }
                _ => (),
            }
        }
    }
    let mut out = vec![];
    collect(&scene.nodes, &mut out);
    out
}
#[test]
fn pdf_limits_placed_images_and_masks_without_discarding_zoom_detail() {
    let scene = placements(
        "q 9 0 0 4.5 0 0 cm /I Do Q q 200 0 0 100 0 0 cm /I Do Q q 9 0 0 9 0 0 cm /M Do Q",
        "",
    );
    let saved = retained_images(&scene);
    assert_eq!(
        saved
            .iter()
            .map(|i| (i.width, i.height))
            .collect::<Vec<_>>(),
        [(75, 38), (200, 200), (75, 75)]
    );
    let small = placements("q 0.96 0 0 0.96 0 0 cm /I Do Q", "");
    let img = retained_images(&small)[0];
    assert_eq!((img.width, img.height), (8, 8));
    assert_eq!(img.pixels[0], [12, 12, 128, 255]);
    let rotated = placements("q 0 -4.5 9 0 0 0 cm /I Do Q", "/UserUnit 2");
    let img = retained_images(&rotated)[0];
    assert_eq!((img.width, img.height), (75, 150));
}
#[test]
fn larger_placements_refine_the_cache_including_inside_forms() {
    for name in ["I", "F"] {
        let s = placements(
            &format!(
                "q 9 0 0 9 0 0 cm /{name} Do Q q 18 0 0 18 0 0 cm /{name} Do Q q 9 0 0 9 45 50 cm /{name} Do Q"
            ),
            "",
        );
        let saved = retained_images(&s);
        assert_eq!(
            saved.iter().map(|i| i.width).collect::<Vec<_>>(),
            [75, 150, 150]
        );
        assert!(std::ptr::eq(saved[1], saved[2]));
        assert_eq!(saved[0].pixels[0][2], 128);
    }
}

#[test]
fn sampled_function_uses_its_domain_for_shading_and_pattern_paints() {
    let res = "/Shading << /S 5 0 R >> /Pattern << /P 6 0 R >>";
    let objects=[
        b"<</ShadingType 1 /ColorSpace /DeviceRGB /Domain [0 1 0 1] /Matrix [100 0 0 50 20 20] /Function 7 0 R>>".to_vec(),
        b"<</PatternType 2 /Shading 5 0 R>>".to_vec(),
        stream(b"{ 2 copy mul 3 1 roll }","/FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1]"),
    ];
    let direct = render(&page(document("/S sh", res, "", &objects)));
    let painted = render(&page(document(
        "2 0 0 2 0 0 cm /Pattern cs /P scn 0 0 100 50 re f",
        res,
        "",
        &objects,
    )));
    assert_eq!(direct, painted);
    for x in [0, 19, 120, 199] {
        assert_eq!(direct[55 * 200 + x], [255; 4])
    }
    let center = direct[55 * 200 + 69];
    assert!(
        center[0].abs_diff(63) <= 3 && center[1].abs_diff(126) <= 3 && center[2].abs_diff(125) <= 3,
        "{center:?}"
    );
}

#[test]
fn invalid_pdf_dash_patterns_are_solid() {
    let stroke = |pattern: &str| {
        render(&page(document(
            &format!("{pattern} 0 d 2 w 20 20 m 180 20 l S"),
            "",
            "",
            &[],
        )))
    };
    let solid = stroke("[]");
    assert_eq!(stroke("[5 -1]"), solid);
    assert_eq!(stroke("[0 0]"), solid);
    assert_ne!(stroke("[5 1]"), solid);
}

#[test]
fn page_and_body_clips_fit_the_layer_budget_at_zoom() {
    let scene = page(document(
        "q 10.1 5 180 90 re W* n 0 g 0 0 200 100 re f Q 1 0 0 rg 95 1 10 2 re f",
        "",
        "",
        &[],
    ));
    for scale in [5, 7] {
        let w = 200 * scale;
        let s = scale as f32;
        let out = vector::render(&scene, w, 100 * scale, Matrix::scale(s, s), [0; 4], &|| {
            false
        })
        .unwrap();
        assert_eq!(out.skipped, 0);
        assert!(!out.exhausted);
        let row = &out.image.pixels[50 * scale * w..];
        assert_eq!(row[100 * scale], [0, 0, 0, 255]);
        assert_eq!(row[10 * scale - 1], [255; 4]);
        assert!(row[10 * scale][0].abs_diff(if scale == 5 { 128 } else { 179 }) <= 1);
        assert_eq!(row[48 * scale * w + 100 * scale], [255, 0, 0, 255]);
    }
}

#[test]
fn packed_pdf_scans_match_rgba_at_zoom_in_a_clip_and_on_reuse() {
    use cmedit::{
        formats::deflate::Zlib,
        vector::{Kind, Node, ScanImage},
    };
    fn packed<'a>(nodes: &'a [Node], out: &mut Vec<&'a ScanImage>) {
        for node in nodes {
            match &node.op {
                Kind::Scan(im, _) => out.push(im),
                Kind::Group(g) => packed(&g.children, out),
                _ => (),
            }
        }
    }
    for (space, n) in [("DeviceGray", 1), ("DeviceRGB", 3)] {
        let raw: Vec<_> = (0..(515 * 513 * n))
            .map(|i| ((i * 119) ^ (i / 7)) as u8)
            .collect();
        let mut enc = Zlib::default();
        let mut data = enc.feed(&raw);
        data.extend(enc.finish());
        let make = |bytes: &[u8], opts: &str| {
            page(document(
                "q 70 0 0 70 3 2 cm /I Do Q q 66 0 0 66 86 5 cm /I Do Q",
                "/XObject <</I 5 0 R>>",
                "",
                &[stream(
                    bytes,
                    &format!(
                        "/Type/XObject/Subtype/Image/Width 515/Height 513/ColorSpace/{space}/BitsPerComponent 8 {opts}"
                    ),
                )],
            ))
        };
        let control = make(&raw, "");
        let scan = make(&data, "/Filter /FlateDecode");
        assert!(scan.warnings.is_empty());
        let mut saved = vec![];
        packed(&scan.nodes, &mut saved);
        assert_eq!(saved.len(), 2);
        assert!(std::ptr::eq(saved[0], saved[1]));
        assert!(scan.retained_bytes() < control.retained_bytes());
        for transform in [
            Matrix::ID,
            Matrix(9.51, 0., 0., 9.7, -204.4, -108.75),
            Matrix(0., -10., 10., 0., -50., 555.),
            Matrix(1.4, 0.32, -0.1, 1.38, 8., -5.3),
        ] {
            let paint = |s: &Scene| {
                let out = vector::render(s, 200, 100, transform, [0; 4], &|| false).unwrap();
                assert!(!out.exhausted && out.skipped == 0);
                out.image.pixels
            };
            assert_eq!(paint(&scan), paint(&control));
        }
        // A colour key must be applied before averaging. Partial streams
        // retain their existing warning and zero-padding semantics.
        let key = if n == 1 {
            "[0 30]"
        } else {
            "[0 30 0 55 10 50]"
        };
        let keyed = make(&data, &format!("/Filter/FlateDecode /Mask {key}"));
        assert_eq!(retained_images(&keyed).len(), 2);
        assert_eq!(render(&keyed), render(&make(&raw, &format!("/Mask {key}"))));
        let mut corrupt = data.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        let broken = make(&corrupt, "/Filter/FlateDecode");
        assert!(!broken.warnings.is_empty());
        let mut invalid = vec![];
        packed(&broken.nodes, &mut invalid);
        assert!(invalid.is_empty());
        let short = make(&[120, 156, 3, 0, 0, 0, 0, 1], "/Filter/Fl");
        assert!(
            short
                .warnings
                .iter()
                .any(|w| w.contains("Truncated PDF image"))
        );
    }
}
