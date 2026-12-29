//! QuickLookSpec manifest and package choices. Resolve the literal hrefs
//! with the production parsers, including the rejected external resources.
use super::{chapter_image, embedded_picture, manifest};
use crate::{formats::zip::original_archive::package, original::Checks};
use std::io::Cursor;

pub(crate) fn run(t: &mut Checks) {
    let cover = |base: &str, items: &str, meta: &str| {
        let xml = format!(
            "<package><metadata>{meta}</metadata><manifest>{items}</manifest><spine/></package>"
        );
        manifest(&format!("{base}book.opf"), &xml).unwrap().cover
    };
    let named = r#"<item id="cover" href="img/other.png" media-type="image/png"/>"#;
    let preferred =
        r#"<item id="a" href="img/c.jpg" media-type="image/jpeg" properties="cover-image"/>"#;
    t.eq(
        8870,
        cover("OEBPS/", &format!("{preferred}{named}"), "").as_deref(),
        Some("OEBPS/img/c.jpg"),
    );
    t.eq(8871,cover("",r#"<item id="pic1" href="p1.png" media-type="image/png"/><item id="x" href="x.png" media-type="image/png"/>"#,r#"<meta name="cover" content="x"/>"#).as_deref(),Some("x.png"));
    t.eq(8872,cover("o/",r#"<item id="a" href="ch1.xhtml" media-type="application/xhtml+xml"/><item id="b" href="Cover.JPG" media-type=""/>"#,"").as_deref(),Some("o/Cover.JPG"));
    t.eq(
        8873,
        cover(
            "",
            r#"<item id="cover" href="cover.xhtml" media-type="application/xhtml+xml"/>"#,
            "",
        ),
        None,
    );
    t.eq(8874,(
        chapter_image("OEBPS/text/ch1.xhtml",r#"<html><img src="data:image/png;base64,xx"/><img src="http://x/y.png"/><img src="../img/a.png"/></html>"#).as_deref(),
        chapter_image("ch.xhtml",r#"<svg><image href="c.jpg"/></svg>"#).as_deref(),
        chapter_image("ch.xhtml","<p>no pictures</p>")),
        (Some("OEBPS/img/a.png"),Some("c.jpg"),None));
    let choose = |names: &[&str]| {
        let data = package(&names.iter().map(|&n| (n, "picture")).collect::<Vec<_>>());
        embedded_picture(Cursor::new(data)).ok().map(|v| v.0)
    };
    let odf = "Thumbnails/thumbnail.png";
    let doc = "docProps/thumbnail.jpeg";
    let caps = "THUMBNAILS/THUMBNAIL.PNG";
    t.eq(
        8875,
        (
            choose(&["content.xml", odf]).as_deref(),
            choose(&[doc, "word/document.xml"]).as_deref(),
            choose(&["docProps/thumbnail.wmf"]),
            choose(&[caps]).as_deref(),
        ),
        (Some(odf), Some(doc), None, Some(caps)),
    );
}
