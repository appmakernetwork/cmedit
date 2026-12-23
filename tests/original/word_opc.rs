//! DocxParseSpec's package, relationship, GUID and part-order cases.
//! The part-order checks use the bounded part index used by the reader.
use super::super::{
    model::Inline,
    original_word_checkpoint::trace_parts,
    original_word_model::{paragraphs, resolve as model},
};
use super::*;
use crate::{formats::zip::original_archive::package as archive, original::Checks};
use std::io::Cursor;
const DOC: &str = "word/document.xml";
const REL: &str = "word/_rels/document.xml.rels";
const ROOT: &str = "_rels/.rels";
const CT: &str = "[Content_Types].xml";
const MIME: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
fn relationship(id: &str, kind: &str, target: &str) -> String {
    format!(
        r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#
    )
}
fn rels(content: &str) -> String {
    format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{content}</Relationships>"#
    )
}
fn body(files: &[(&str, &str)]) -> Option<String> {
    main_part(&mut Archive::open(Cursor::new(archive(files))).unwrap())
}
pub(crate) fn run(t: &mut Checks) {
    paths(t);
    relationships(t);
    types(t);
    keys(t);
    parts(t);
}
fn paths(t: &mut Checks) {
    t.ok(
        10298,
        [
            (DOC, "media/image1.png", "word/media/image1.png"),
            (DOC, "../customXml/item1.xml", "customXml/item1.xml"),
            (DOC, "/word/styles.xml", "word/styles.xml"),
            (DOC, "./a/../b.xml", "word/b.xml"),
            ("", DOC, DOC),
        ]
        .into_iter()
        .all(|(base, target, path)| resolve(base, target).as_deref() == Some(path)),
    );
    t.eq(
        10299,
        ["media/a%20b%C3%A9.png", "media/x.png#frag"].map(|s| resolve(DOC, s)),
        ["word/media/a bé.png", "word/media/x.png"].map(|s| Some(s.to_owned())),
    );
    t.ok(
        10300,
        [
            "../../etc/passwd",
            "../../../x",
            "http://example.com/a.png",
            "file:///etc/passwd",
            r"\\127.0.0.1\share\a.png",
            "//server/share",
            r"C:\x.png",
            r"media\a.png",
            "",
            "%2e%2e/%2e%2e/x",
            "media/%5C..%5Cx",
        ]
        .into_iter()
        .all(|s| resolve(DOC, s).is_none()),
    );
    t.eq(
        10301,
        [DOC, "", "word/charts/chart1.xml"].map(rel_name),
        [REL, ROOT, "word/charts/_rels/chart1.xml.rels"],
    );
}
fn relationships(t: &mut Checks) {
    let external = r#"<Relationship Id="rId2" Type="x/image" Target="http://evil/a.png" TargetMode="External"/>"#;
    let raw = rels(
        &[
            relationship("rId1", "image", "media/image1.png"),
            external.into(),
            relationship("rId3", "image", "media/missing.png"),
            relationship("rId4", "image", "../../../etc/passwd"),
            relationship("rId5", "styles", "styles.xml"),
        ]
        .concat(),
    );
    let zip = archive(&[
        ("word/Media/Image1.PNG", ""),
        (DOC, "<x/>"),
        ("/word/styles.xml", "<x/>"),
        (REL, &raw),
    ]);
    let pkg = Package::read(Cursor::new(zip), &|| false).unwrap();
    let resolved = |id: &str| {
        Some((
            pkg.link(DOC, id)?,
            pkg.rels.get(DOC)?.get(id)?.kind.as_str(),
        ))
    };
    t.eq(
        10302,
        ["rId1", "rId5"].map(resolved),
        [
            Some(("word/Media/Image1.PNG", "image")),
            Some(("/word/styles.xml", "styles")),
        ],
    );
    // Preserve metadata while forbidding external member lookups.
    let rs = &pkg.rels[DOC];
    t.eq(
        10303,
        (
            ["rId2", "rId3", "rId4", "nope"].map(|id| pkg.link(DOC, id)),
            rs.get("rId2").map(|r| r.path.as_str()),
        ),
        ([None; 4], Some("http://evil/a.png")),
    );
    let names: Vec<_> = pkg
        .parts()
        .map(|r| (r.kind.as_str(), r.path.as_str()))
        .filter(|(kind, _)| *kind == "image")
        .map(|(_, path)| (pkg.bytes(path).is_some() || path.starts_with("http://")).then_some(path))
        .collect();
    let want = [
        Some("word/Media/Image1.PNG"),
        Some("http://evil/a.png"),
        None,
        None,
    ];
    t.eq(10304, (names.len(), names == want), (4, true));
    t.ok(
        10305,
        links("not xml", DOC).is_empty() && links("", DOC).is_empty(),
    );
}
fn types(t: &mut Checks) {
    let types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/main2.xml" ContentType="{MIME}"/></Types>"#
    );
    let main = "word/main2.xml";
    let other = "word/other.xml";
    // Compare the effective type of each member from the reader's
    // declarations. A default for XML must not mask the main override.
    let lookup = |path: &str| {
        let ext = path.rsplit_once('.')?.1;
        let mut default = None;
        for tag in content_types(&types) {
            match tag.name {
                "Override"
                    if tag
                        .attr("PartName")
                        .and_then(|s| resolve("", &s))
                        .as_deref()
                        == Some(path) =>
                {
                    return tag.attr("ContentType").map(|s| s.into_owned());
                }
                "Default"
                    if tag
                        .attr("Extension")
                        .is_some_and(|s| s.eq_ignore_ascii_case(ext)) =>
                {
                    default = tag.attr("ContentType").map(|s| s.into_owned());
                }
                _ => (),
            }
        }
        default
    };
    t.eq(
        10306,
        (
            lookup(main),
            lookup(other),
            body(&[(CT, &types), (main, ""), (other, "")]),
        ),
        (
            Some(MIME.to_string()),
            Some("application/xml".to_string()),
            Some(main.to_owned()),
        ),
    );
    let relation = |name| rels(&relationship("r", "officeDocument", name));
    let second = "word/doc2.xml";
    t.eq(
        10307,
        [
            body(&[(second, ""), (DOC, ""), (ROOT, &relation(second))]),
            body(&[
                (main, ""),
                (DOC, ""),
                (
                    CT,
                    &types.replace(
                        r#"<Default Extension="xml" ContentType="application/xml"/>"#,
                        "",
                    ),
                ),
            ]),
            body(&[(DOC, ""), (ROOT, "garbage")]),
            body(&[(DOC, ""), (ROOT, &relation("../../evil.xml"))]),
            body(&[("a.txt", "")]),
        ],
        [Some(second), Some(main), Some(DOC), Some(DOC), None].map(|v| v.map(str::to_owned)),
    );
}
fn keys(t: &mut Checks) {
    let guid = "{12345678-9ABC-DEF0-1122-334455667788}";
    let key = [
        0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0xF0, 0xDE, 0xBC, 0x9A, 0x78, 0x56, 0x34,
        0x12,
    ];
    let xor = |g: &str, mut bytes: Vec<u8>| deobfuscate(&mut bytes, g).map(|_| bytes);
    let apply = |x: Vec<u8>| xor(guid, x);
    t.eq(
        10308,
        [guid, "{1234}", "{ZZ345678-9ABC-DEF0-1122-334455667788}"].map(|g| xor(g, vec![0; 16])),
        [Some(key.to_vec()), None, None],
    );
    let font = (0..100).collect::<Vec<u8>>();
    let clear = apply(font.clone()).unwrap();
    t.ok(
        10309,
        clear[32..] == font[32..]
            && clear[0] == 0x88
            && clear[16] == 16 ^ 0x88
            && clear[31] == 31 ^ 0x12
            && apply(clear.clone()).as_ref() == Some(&font),
    );
    let expected = (0..32)
        .zip(key.into_iter().cycle())
        .map(|(x, k)| x ^ k)
        .chain(32..100)
        .collect::<Vec<_>>();
    t.eq(10310, clear, expected);
    t.eq(
        10311,
        [
            apply(vec![1, 2, 3]),
            apply(vec![0; 20]),
            apply(vec![]),
            xor("x", font),
            xor("{1234-}", vec![1]),
        ],
        [
            Some(vec![1 ^ 0x88, 2 ^ 0x77, 3 ^ 0x66]),
            Some(key.into_iter().cycle().take(20).collect()),
            Some(vec![]),
            None,
            None,
        ],
    );
}
fn pieces(pkg: &Package) -> Vec<String> {
    let (m, _) = model(pkg);
    paragraphs(&m.blocks)
        .iter()
        .map(|p| {
            p.runs
                .iter()
                .filter_map(|r| match &r.content {
                    Inline::Text(s) => Some(s.as_ref()),
                    _ => None,
                })
                .collect()
        })
        .collect()
}
fn parts(t: &mut Checks) {
    let body = "<w:document xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'><w:body><w:p><w:r><w:t xml:space='preserve'>renamed body</w:t></w:r></w:p></w:body></w:document>";
    let main = "word/main.xml";
    let own = "word/_rels/main.xml.rels";
    let root = rels(&relationship("rId1", "officeDocument", main));
    let empty = rels("");
    let filler = (1..=400)
        .map(|i| format!("word/header{i}.xml"))
        .collect::<Vec<_>>();
    let read = |include| {
        let mut files = vec![(ROOT, root.as_str()), (main, body)];
        if include {
            files.push((own, &empty))
        }
        files.extend(filler.iter().map(|n| (n.as_str(), "<w:hdr/>")));
        let bytes = archive(&files);
        if include {
            let zip = Archive::open(Cursor::new(&bytes)).unwrap();
            let by_name = part_order(&zip.entries, None);
            assert_eq!(&by_name[..3], &[ROOT, main, own]);
            assert_eq!(by_name.len(), PARTS);
        }
        trace_parts(bytes)
    };
    let (a, aa) = read(true);
    let (b, bb) = read(false);
    t.eq(
        10312,
        (
            aa.starts_with(&[ROOT.to_owned(), main.into(), own.into()]),
            aa.len(),
        ),
        (true, 256),
    );
    t.ok(
        10313,
        bb.starts_with(&[ROOT.to_owned(), main.into()])
            && aa.starts_with(&[ROOT.to_owned(), main.into(), own.into()]),
    );
    t.eq(
        10314,
        [a, b].map(|p| p.as_ref().ok().map(pieces)),
        [(); 2].map(|_| Some(vec!["renamed body".to_string()])),
    );
    let styles = "word/styles.xml";
    let core = [CT, ROOT, DOC, REL, styles];
    let many = (1..=3000)
        .map(|i| format!("word/x{i}.xml"))
        .collect::<Vec<_>>();
    let files = core
        .into_iter()
        .chain(many.iter().map(String::as_str))
        .map(|n| (n, "<x/>"))
        .collect::<Vec<_>>();
    let picked = trace_parts(archive(&files)).1;
    t.eq(
        10315,
        (
            picked.len(),
            picked.get(..3).is_some_and(|head| head == &core[..3]),
            core.iter().all(|&n| picked.iter().any(|p| p == n)),
            picked
                .iter()
                .filter(|p| !core.contains(&p.as_str()))
                .all(|p| many[..251].contains(p)),
        ),
        (256, true, true, true),
    );
    let style = "<w:styles><w:style w:type='paragraph' w:default='1' w:styleId='N'><w:rPr><w:b/></w:rPr></w:style></w:styles>";
    let link = rels(&relationship("rSstyles", "styles", "styles.xml"));
    let pkg = Package::read(
        Cursor::new(archive(&[
            (DOC, &body.replace("renamed body", "x")),
            ("word/_rels/Document.XML.rels", &link),
            (styles, style),
        ])),
        &|| false,
    )
    .unwrap();
    let m = model(&pkg).0;
    t.ok(10316,pkg.link(DOC,"rSstyles")==Some(styles)&&matches!(paragraphs(&m.blocks).as_slice(),[p] if matches!(&p.runs[..],[r] if r.font.fmt.style.bold)));
    let basic = [DOC, ROOT, styles, CT].map(|n| (n, "<x/>"));
    t.eq(
        10317,
        trace_parts(archive(&basic)).1,
        [CT, ROOT, DOC, styles],
    );
}

// Covers images in nested stories whose relationships are relative to
// their own header or footnote part. Membership is by shared payload.
impl Package {
    pub(in crate::formats::docx) fn contains_payload(&self, data: &Arc<[u8]>) -> bool {
        self.files.values().any(|v| match v {
            Part::Binary(b) => Arc::ptr_eq(b, data),
            Part::Xml(s) => std::ptr::addr_eq(Arc::as_ptr(s), Arc::as_ptr(data)),
        })
    }
}
