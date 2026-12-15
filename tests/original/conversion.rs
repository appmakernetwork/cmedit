//! Spec.hs command-line conversion with real files and the original sheet
//! relationships. The Haskell ZIP builder omits checksums. Each pair of
//! results is [original CRC=0, valid CRC] so both paths remain visible.
use super::{Checks, Scratch};
use crate::{
    file::{Conversion, convert},
    formats::zip::original_archive::{package, zero_crc},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn output(c: &Conversion) -> String {
    let mut s = c.text.text().into_owned();
    if c.final_newline {
        s.push('\n')
    }
    s
}
fn pair(tmp: &Scratch, name: &str, parts: &[(&str, &str)]) -> [PathBuf; 2] {
    [
        tmp.file(name, zero_crc(parts)),
        tmp.file(&format!("valid-{name}"), package(parts)),
    ]
}
fn pages(p: &Path) -> usize {
    convert(p, 1).map_or(0, |c| output(&c).matches("page").count())
}
pub(super) fn run(t: &mut Checks) {
    let tmp = Scratch::new();
    let r = convert(
        &tmp.file(
            "cmedit-conv.rtf",
            r"{\rtf1\ansi Hello \b there\b0 .\par Second.\par}",
        ),
        1,
    )
    .unwrap();
    t.eq(1445, output(&r), "Hello there.\nSecond.\n");
    t.ok(
        1446,
        r.description
            .as_ref()
            .is_some_and(|s| s.contains("RTF document")),
    );
    let sheet = |label: &str| {
        format!(
            r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{label}</t></is></c><c r="B1"><v>1</v></c></row></sheetData></worksheet>"#
        )
    };
    let sheets = pair(
        &tmp,
        "cmedit-conv.xlsx",
        &[
            (
                "xl/workbook.xml",
                r#"<workbook xmlns:r="x"><sheets><sheet name="One" r:id="rId1"/><sheet name="Two" r:id="rId2"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="rId1" Target="worksheets/a.xml"/><Relationship Id="rId2" Target="worksheets/b.xml"/></Relationships>"#,
            ),
            ("xl/worksheets/a.xml", &sheet("first")),
            ("xl/worksheets/b.xml", &sheet("second")),
        ],
    );
    for (id, n, want) in [
        (1447, 1, "first,1"),
        (1449, 2, "second,1"),
        (1450, 9, "second,1"),
    ] {
        let c = sheets.each_ref().map(|p| convert(p, n).unwrap());
        t.eq(id, c.each_ref().map(|r| output(r) == want), [true; 2]);
        if n == 1 {
            t.eq(
                1448,
                c.map(|r| {
                    r.description
                        .is_some_and(|s| s.contains("sheet 1") && s.contains("--sheet"))
                }),
                [true; 2],
            )
        }
    }
    let book = |name: &str, n: usize, chapter: &str| {
        pair(
            &tmp,
            name,
            &[
                (
                    "META-INF/container.xml",
                    r#"<container><rootfiles><rootfile full-path="book.opf"/></rootfiles></container>"#,
                ),
                (
                    "book.opf",
                    &format!(
                        r#"<package><manifest><item id="c" href="c.xhtml" media-type="application/xhtml+xml"/></manifest><spine>{}</spine></package>"#,
                        r#"<itemref idref="c"/>"#.repeat(n)
                    ),
                ),
                ("c.xhtml", chapter),
            ],
        )
    };
    let big = book(
        "cmedit-conv-spine.epub",
        5000,
        &format!(
            "<html><body><p>page</p><!--{}--></body></html>",
            ".".repeat(1_000_000)
        ),
    );
    let then = Instant::now();
    let counts = big.each_ref().map(|p| pages(p));
    let elapsed = then.elapsed();
    t.eq(
        1451,
        counts.map(|n| (1..=64 * 1024 * 1024 / 1_000_000 + 2).contains(&n)),
        [true; 2],
    );
    t.ok(1452, elapsed < Duration::from_secs(30));
    let small = book(
        "cmedit-conv-short.epub",
        12,
        "<html><body><p>page</p></body></html>",
    );
    t.eq(1453, small.each_ref().map(|p| pages(p)), [12; 2]);
    let z = convert(
        &tmp.file("cmedit-conv.zip", zero_crc(&[("readme.txt", "hi")])),
        1,
    )
    .unwrap();
    t.eq(
        1454,
        (
            output(&z).contains("readme.txt"),
            z.description.is_some_and(|s| s.contains("archive listing")),
        ),
        (true, true),
    );
    t.eq(
        1455,
        output(&convert(&tmp.file("cmedit-conv.txt", "one\ntwo\n"), 1).unwrap()),
        "one\ntwo\n",
    );
    let mut red = include_bytes!("../fixtures/images/rgb.bmp")[..54].to_vec();
    for (at, n) in [(2, 58u32), (18, 1), (22, 1), (34, 4)] {
        red[at..at + 4].copy_from_slice(&n.to_le_bytes())
    }
    red.extend([0, 0, 255, 0]);
    for (id, p, msg) in [
        (1456, tmp.file("cmedit-conv.bmp", red), "image"),
        (
            1457,
            tmp.0.join("cmedit-conv-does-not-exist.pdf"),
            "no such file",
        ),
        (1458, tmp.0.clone(), "directory"),
    ] {
        t.ok(
            id,
            convert(&p, 1).is_err_and(|e| e.to_string().contains(msg)),
        );
    }
}
