//! Original filename and pixel checks on the actual bundled designs.
use super::Checks;
use crate::{formats::svg, icons::Icon, width::char_width};
use std::path::Path;

// Preserve the reference order even if a new icon is added to the port.
macro_rules! originals {
    ($($icon:ident),* $(,)?) => {
        &[$((Icon::$icon,include_bytes!(concat!("../../assets/icons/",stringify!($icon),".svg")).as_slice())),*]
    }
}
const DESIGNS: &[(Icon, &[u8])] = originals!(
    Folder,
    FolderUp,
    File,
    Text,
    Markdown,
    Code,
    Haskell,
    Python,
    JavaScript,
    TypeScript,
    C,
    Rust,
    Go,
    Shell,
    Html,
    Xml,
    Css,
    Sql,
    Json,
    Config,
    Build,
    License,
    Log,
    Csv,
    Spreadsheet,
    Document,
    Presentation,
    Pdf,
    Book,
    Image,
    Vector,
    Archive,
    Binary,
    Font,
    Audio,
    Video
);
const NAMES: &[(&str, bool, Icon)] = &[
    ("src", true, Icon::Folder),
    ("foo.pdf", true, Icon::Folder),
    (".git", true, Icon::Folder),
    ("..", true, Icon::FolderUp),
    ("/a/b/..", true, Icon::FolderUp),
    ("src/Cmedit/Icons.hs", false, Icon::Haskell),
    ("cmedit.cabal", false, Icon::Haskell),
    ("REPORT.PDF", false, Icon::Pdf),
    ("Photo.JpEg", false, Icon::Image),
    ("a.png", false, Icon::Image),
    ("a.jxl", false, Icon::Image),
    ("logo.svg", false, Icon::Vector),
    ("logo.svgz", false, Icon::Vector),
    ("data.csv", false, Icon::Csv),
    ("data.tsv", false, Icon::Csv),
    ("book.xlsx", false, Icon::Spreadsheet),
    ("book.ods", false, Icon::Spreadsheet),
    ("letter.docx", false, Icon::Document),
    ("letter.odt", false, Icon::Document),
    ("letter.rtf", false, Icon::Document),
    ("novel.epub", false, Icon::Book),
    ("deck.pptx", false, Icon::Presentation),
    ("a.zip", false, Icon::Archive),
    ("a.tar.gz", false, Icon::Archive),
    ("a.jar", false, Icon::Archive),
    ("README.md", false, Icon::Markdown),
    ("README", false, Icon::Text),
    ("notes.txt", false, Icon::Text),
    ("x.py", false, Icon::Python),
    ("x.mjs", false, Icon::JavaScript),
    ("x.tsx", false, Icon::TypeScript),
    ("x.c", false, Icon::C),
    ("x.hpp", false, Icon::C),
    ("main.rs", false, Icon::Rust),
    ("main.go", false, Icon::Go),
    ("build.sh", false, Icon::Shell),
    (".bashrc", false, Icon::Shell),
    ("index.html", false, Icon::Html),
    ("pom.xml", false, Icon::Xml),
    ("site.scss", false, Icon::Css),
    ("q.sql", false, Icon::Sql),
    ("package.json", false, Icon::Json),
    ("ci.yml", false, Icon::Config),
    ("Cargo.toml", false, Icon::Config),
    (".gitignore", false, Icon::Config),
    (".env", false, Icon::Config),
    (".editorconfig", false, Icon::Config),
    ("Cargo.lock", false, Icon::Config),
    ("Main.java", false, Icon::Code),
    ("Makefile", false, Icon::Build),
    ("makefile", false, Icon::Build),
    ("GNUmakefile", false, Icon::Build),
    ("Makefile.am", false, Icon::Build),
    ("Dockerfile", false, Icon::Build),
    ("Dockerfile.dev", false, Icon::Build),
    ("CMakeLists.txt", false, Icon::Build),
    ("LICENSE", false, Icon::License),
    ("LICENCE.md", false, Icon::License),
    ("COPYING", false, Icon::License),
    ("app.log", false, Icon::Log),
    ("app.log.1", false, Icon::Log),
    ("x.woff2", false, Icon::Font),
    ("x.flac", false, Icon::Audio),
    ("x.mkv", false, Icon::Video),
    ("x.exe", false, Icon::Binary),
    ("libfoo.so", false, Icon::Binary),
    ("somefile", false, Icon::File),
    ("x.qqq", false, Icon::File),
    ("x.", false, Icon::File),
    ("src/", true, Icon::Folder),
];

pub(super) fn run(t: &mut Checks) {
    assert_eq!(DESIGNS.len(), 36);
    assert_eq!(NAMES.len(), 70);
    t.ok(8401, DESIGNS.iter().all(|(_, svg)| !svg.is_empty()));
    t.ok(
        8402,
        DESIGNS
            .iter()
            .all(|(_, svg)| !svg.windows(5).any(|tag| tag == b"<text")),
    );
    t.ok(8439, Icon::ALL.iter().all(|kind| !kind.label().is_empty()));
    t.eq(8440, Icon::for_name("..", true), Icon::FolderUp);
    for (i, &(icon, bytes)) in DESIGNS.iter().enumerate() {
        t.ok(8403 + i, svg::parse(bytes).is_ok());
        for (j, (w, h)) in [(48, 48), (96, 64), (32, 32)].into_iter().enumerate() {
            let result = icon.raster(w, h, &|| false);
            t.ok(
                8441 + i * 3 + j,
                result.is_ok_and(|p| {
                    let opaque = p.pixels.iter().filter(|c| c[3] >= 128).count();
                    (p.width, p.height) == (w, h)
                        && (15 * w * h..=90 * w * h).contains(&(100 * opaque))
                }),
            );
        }
    }
    let folder = Icon::Folder.raster(96, 64, &|| false).unwrap();
    let ink = |x: usize| {
        folder
            .pixels
            .as_chunks::<96>()
            .0
            .iter()
            .any(|r| r[x][3] >= 128)
    };
    t.ok(8549, !(0..=12).chain(83..=95).any(ink));
    t.ok(8550, (40..=55).any(ink));
    t.ok(
        8551,
        Icon::Pdf.raster(40, 100, &|| false).is_ok_and(|p| {
            (p.width, p.height) == (40, 100) && p.pixels[..40 * 25].iter().all(|c| c[3] < 128)
        }),
    );
    t.ok(8552, Icon::File.raster(0, 10, &|| false).is_err());
    // The renderer takes unsigned sizes. Exercise the wrapped -1 boundary.
    t.ok(8553, Icon::File.raster(10, usize::MAX, &|| false).is_err());
    t.ok(8554, Icon::File.raster(100000, 100000, &|| false).is_err());
    for (i, &(name, dir, icon)) in NAMES.iter().enumerate() {
        t.eq(8555 + i, Icon::for_path(Path::new(name), dir), icon);
    }
    t.ok(8625, Icon::ALL.iter().all(|k| char_width(k.cell().0) == 1));
    t.ok(8626, Icon::Folder.cell().0 != Icon::Text.cell().0)
}
