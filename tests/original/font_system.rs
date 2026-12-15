//! FontSpec's synthetic installation lists. Inject a filename lookup at
//! the last step of the real resolver, in place of opening system fonts.
use super::{Index, family_name, family_stem, insert, match_in, resolve_with, roots_for, sort};
use crate::original::Checks;
use std::path::{Path, PathBuf};
struct Files(Index);
impl Files {
    fn of(names: &[&str]) -> Self {
        let mut index = Index::new();
        for n in names {
            insert(&mut index, PathBuf::from(n));
        }
        sort(&mut index);
        Self(index)
    }
    fn best(&self, family: &str, bold: bool, italic: bool) -> String {
        resolve_with(family, bold, italic, |name, b, i| {
            match_in(&self.0, name, b, i, |p| Some(p.to_owned()))
        })
        .map(|p| stem(&p))
        .unwrap_or_default()
    }
    fn regular(&self, family: &str) -> String {
        self.best(family, false, false)
    }
    fn bold(&self, family: &str) -> String {
        self.best(family, true, false)
    }
    fn attempts(&self, family: &str) -> Vec<String> {
        let mut names = vec![];
        resolve_with(family, false, false, |name, b, i| {
            match_in(&self.0, name, b, i, |p| {
                let f = stem(p);
                if !names.contains(&f) {
                    names.push(f);
                }
                None::<()>
            })
        });
        names
    }
}
fn stem(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}
fn parsed(s: &str) -> (String, bool, bool) {
    let mut bold = false;
    let mut italic = false;
    let family = family_name(s);
    (
        family_stem(&family, &mut bold, &mut italic).into(),
        bold,
        italic,
    )
}
fn names(t: &mut Checks) {
    let linux = Files::of(&[
        "NimbusSans-Regular.otf",
        "NimbusSans-Bold.otf",
        "NimbusSans-BoldItalic.otf",
        "NimbusRoman-Regular.otf",
        "NimbusRoman-Italic.otf",
        "NimbusMonoPS-Regular.otf",
        "StandardSymbolsPS.otf",
        "D050000L.otf",
        "P052-Roman.otf",
        "C059-Bold.otf",
        "NimbusSans-BoldItalic.t1",
        "NimbusSans-BoldItalic.afm",
        "LiberationSans-Regular.ttf",
        "LiberationSerif-Italic.ttf",
        "LiberationMono-Bold.ttf",
        "DejaVuSans.ttf",
        "DejaVuSans-Bold.ttf",
        "DejaVuSerif.ttf",
        "DejaVuSansMono.ttf",
        "NotoSerifDisplay-Bold.ttf",
        "6x13.pcf.gz",
    ]);
    let windows = Files::of(&[
        "arial.ttf",
        "arialbd.ttf",
        "ariali.ttf",
        "times.ttf",
        "timesbi.ttf",
        "cour.ttf",
        "symbol.ttf",
        "calibri.ttf",
        "verdana.ttf",
    ]);
    t.eq(
        4375,
        [
            "ABCDEF+TimesNewRomanPS-BoldItalicMT",
            "ArialMT",
            "Helvetica-Oblique",
            "Arial,Bold",
            "Nimbus Roman",
        ]
        .map(parsed),
        [
            ("timesnewroman".into(), true, true),
            ("arial".into(), false, false),
            ("helvetica".into(), false, true),
            ("arial".into(), true, false),
            ("nimbusroman".into(), false, false),
        ],
    );
    t.eq(
        4376,
        [
            "Helvetica-BoldOblique",
            "Helvetica",
            "Times-Italic",
            "Courier",
            "Symbol",
            "ZapfDingbats",
        ]
        .map(|f| linux.regular(f)),
        [
            "NimbusSans-BoldItalic.otf",
            "NimbusSans-Regular.otf",
            "NimbusRoman-Italic.otf",
            "NimbusMonoPS-Regular.otf",
            "StandardSymbolsPS.otf",
            "D050000L.otf",
        ],
    );
    let tried = linux.attempts("Helvetica-BoldOblique");
    t.ok(
        4377,
        tried
            .iter()
            .take(2)
            .map(String::as_str)
            .eq(["NimbusSans-BoldItalic.otf", "NimbusSans-BoldItalic.t1"])
            && !tried
                .iter()
                .any(|s| s.ends_with(".afm") || s.ends_with(".gz")),
    );
    t.eq(
        4378,
        ["ArialMT", "TimesNewRomanPS-ItalicMT", "CourierNewPS-BoldMT"].map(|f| linux.regular(f)),
        [
            "LiberationSans-Regular.ttf",
            "LiberationSerif-Italic.ttf",
            "LiberationMono-Bold.ttf",
        ],
    );
    t.eq(
        4379,
        [
            linux.bold("Helvetica"),
            linux.regular("Palatino-Bold"),
            linux.regular("NewCenturySchlbk-Roman"),
        ],
        ["NimbusSans-Bold.otf", "P052-Roman.otf", "C059-Bold.otf"],
    );
    t.eq(
        4380,
        [
            linux.regular("sans-serif"),
            linux.regular("serif"),
            linux.regular("monospace"),
            linux.bold("DejaVu Sans"),
            linux.bold("Noto Serif Display"),
        ],
        [
            "DejaVuSans.ttf",
            "DejaVuSerif.ttf",
            "DejaVuSansMono.ttf",
            "DejaVuSans-Bold.ttf",
            "NotoSerifDisplay-Bold.ttf",
        ],
    );
    t.eq(
        4382,
        [
            windows.regular("Helvetica"),
            windows.bold("Arial"),
            windows.regular("Times-BoldItalic"),
            windows.regular("Courier"),
            windows.regular("Symbol"),
            windows.regular("Calibri"),
        ],
        [
            "arial.ttf",
            "arialbd.ttf",
            "timesbi.ttf",
            "cour.ttf",
            "symbol.ttf",
            "calibri.ttf",
        ],
    );
    t.ok(4383, Files::of(&[]).attempts("Helvetica").is_empty());
    let dirs = roots_for(false, |s| (s == "HOME").then(|| "/home/u".into()));
    let windows = |vars: &[(&str, &str)]| {
        roots_for(true, |k| {
            vars.iter()
                .find(|v| v.0 == k)
                .map(|v| v.1.into())
                .or_else(|| (k == "HOME").then(|| "C:/Users/u".into()))
        })
    };
    t.eq(
        4384,
        [
            [
                "/usr/share/fonts",
                "/home/u/.local/share/fonts",
                "/home/u/Library/Fonts",
            ]
            .iter()
            .all(|p| dirs.contains(&PathBuf::from(*p))),
            windows(&[])
                == [
                    PathBuf::from("C:/Windows/Fonts"),
                    PathBuf::from("C:/Users/u/AppData/Local/Microsoft/Windows/Fonts"),
                ],
            windows(&[("WINDIR", "D:/WIN/"), ("LOCALAPPDATA", "E:/Local")])
                == [
                    PathBuf::from("D:/WIN/Fonts"),
                    PathBuf::from("E:/Local/Microsoft/Windows/Fonts"),
                ],
            windows(&[("SystemRoot", "F:/Windows")])
                .first()
                .is_some_and(|p| p == Path::new("F:/Windows/Fonts")),
        ],
        [true; 4],
    );
    // Use actual PDF descriptor flags. The test resolver returns no
    // fallback beyond the files the reference supplied.
    let request = |base: &str, flags: u32| {
        use crate::formats::pdf::{
            Pdf,
            original_pdf::{pdf, stream},
        };
        let body=pdf(vec![
            (1,b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),(2,b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
            (3,b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 60 60] /Resources << /Font << /F 5 0 R >> >> /Contents 4 0 R >>".to_vec()),
            (4,stream("","BT /F 12 Tf 1 0 0 1 10 10 Tm (X) Tj ET")),
            (5,format!("<< /Type /Font /Subtype /TrueType /BaseFont /{base} /FontDescriptor << /Flags {flags} >> >>").into_bytes())]);
        let asked = std::cell::RefCell::new(Vec::new());
        Pdf::open(body)
            .unwrap()
            .render(
                0,
                &|name, b, i| {
                    asked.borrow_mut().push(linux.best(name, b, i));
                    None
                },
                &|| false,
            )
            .unwrap();
        asked.into_inner().into_iter().next().unwrap_or_default()
    };
    t.eq(
        4381,
        [
            request("ABCDEF+Weird", 1),
            request("Weird", 2),
            request("Weird", 0),
        ],
        ["DejaVuSansMono.ttf", "DejaVuSerif.ttf", "DejaVuSans.ttf"],
    );
}
fn classes(t: &mut Checks) {
    let system = [
        "DejaVuSans.ttf",
        "DejaVuSerif.ttf",
        "DejaVuMathTeXGyre.ttf",
        "NotoSansMath-Regular.ttf",
        "NotoSansSymbols2-Regular.ttf",
        "NotoSansSymbols-Regular.ttf",
        "opens___.ttf",
        "Symbola_hint.ttf",
        "FreeSerif.ttf",
        "DroidSansFallbackFull.ttf",
        "HanaMinA.ttf",
        "LiberationSans-Regular.ttf",
        "LiberationSerif-Regular.ttf",
        "NotoSansCJK-Regular.ttc",
        "NotoSansCJK-Bold.ttc",
        "NotoSerifCJK-Regular.ttc",
        "stix/STIXTwoMath-Regular.otf",
        "lm-math/latinmodern-math.otf",
        "StandardSymbolsPS.otf",
        "D050000L.otf",
    ];
    let omit = |skip: &[&str]| {
        Files::of(
            &system
                .iter()
                .copied()
                .filter(|s| !skip.iter().any(|k| s.contains(k)))
                .collect::<Vec<_>>(),
        )
    };
    let linux = omit(&[]);
    let win = Files::of(&[
        "arial.ttf",
        "times.ttf",
        "cambria.ttc",
        "wingding.ttf",
        "WINGDNG2.TTF",
        "seguisym.ttf",
        "msgothic.ttc",
        "msmincho.ttc",
        "YuGothR.ttc",
        "simsun.ttc",
        "msyh.ttc",
        "msyhbd.ttc",
        "malgun.ttf",
        "batang.ttc",
        "mingliu.ttc",
        "msjh.ttc",
    ]);
    // The resolver does not expose a class enum. Observe which class
    // of face it selects when every fallback is present.
    let families = [
        "Cambria Math",
        "STIX Two Math",
        "Wingdings",
        "Wingdings 3",
        "Webdings",
        "MS Gothic",
        "ＭＳ 明朝",
        "游ゴシック",
        "SimSun",
        "Microsoft YaHei",
        "Malgun Gothic",
        "PMingLiU",
        "Noto Sans CJK JP",
        "Cambria",
        "Symbol",
    ];
    let probes = Files::of(&[
        "STIXTwoMath-Regular.otf",
        "NotoSansSymbols2-Regular.ttf",
        "NotoSansCJK-Regular.ttc",
        "NotoSerifCJK-Regular.ttc",
        "Cambria.ttf",
        "StandardSymbolsPS.otf",
    ]);
    let math = "STIXTwoMath-Regular.otf";
    let symbol = "NotoSansSymbols2-Regular.ttf";
    let sans = "NotoSansCJK-Regular.ttc";
    let serif = "NotoSerifCJK-Regular.ttc";
    t.eq(
        4318,
        families.map(|s| probes.regular(s)),
        [
            math,
            math,
            symbol,
            symbol,
            symbol,
            sans,
            serif,
            sans,
            serif,
            sans,
            sans,
            serif,
            sans,
            "Cambria.ttf",
            "StandardSymbolsPS.otf",
        ],
    );
    let m = "Cambria Math";
    t.eq(
        4319,
        [
            linux.regular(m),
            omit(&["stix"]).regular(m),
            omit(&["stix", "lm-math"]).regular(m),
            omit(&["stix", "lm-math", "Math"]).regular(m),
            win.regular(m),
        ],
        [
            math,
            "latinmodern-math.otf",
            "DejaVuMathTeXGyre.ttf",
            "DejaVuSerif.ttf",
            "cambria.ttc",
        ],
    );
    t.eq(
        4320,
        [
            win.regular("Wingdings"),
            win.regular("Wingdings 2"),
            win.regular("Wingdings 3"),
            linux.regular("Wingdings"),
            omit(&["Symbols2"]).regular("Webdings"),
        ],
        [
            "wingding.ttf",
            "WINGDNG2.TTF",
            "seguisym.ttf",
            symbol,
            "Symbola_hint.ttf",
        ],
    );
    let alt = omit(&["CJK"]);
    t.eq(
        4321,
        [
            linux.regular("MS Gothic"),
            linux.bold("MS Gothic"),
            linux.regular("ＭＳ 明朝"),
            linux.bold("SimSun"),
            omit(&["CJK", "Droid", "Hana"]).regular("MS Gothic"),
            alt.regular("Microsoft YaHei"),
            alt.regular("ＭＳ 明朝"),
            alt.regular("SimSun"),
            win.bold("SimSun"),
            win.regular("ＭＳ ゴシック"),
            win.regular("MS Gothic"),
            win.regular("宋体"),
            win.bold("微软雅黑"),
            win.regular("맑은 고딕"),
            win.regular("바탕"),
            win.regular("新細明體"),
            win.regular("Noto Sans CJK TC"),
        ],
        [
            sans,
            "NotoSansCJK-Bold.ttc",
            serif,
            serif,
            "DejaVuSans.ttf",
            "DroidSansFallbackFull.ttf",
            "HanaMinA.ttf",
            "HanaMinA.ttf",
            "simsun.ttc",
            "YuGothR.ttc",
            "msgothic.ttc",
            "simsun.ttc",
            "msyhbd.ttc",
            "malgun.ttf",
            "batang.ttc",
            "mingliu.ttc",
            "msjh.ttc",
        ],
    );
    let limited = Files::of(&["LiberationSans-Regular.ttf", sans, "DejaVuSans.ttf"]);
    // Rust requests a preferred family by putting it first in the family
    // list. Test the CJK override separately from the ordinary fallback.
    t.eq(
        4322,
        [
            limited.regular("Calibri") == "DejaVuSans.ttf",
            limited.regular("Noto Sans CJK, Calibri") == sans,
            [
                "Helvetica",
                "Cambria Math",
                "Wingdings",
                "MS Mincho",
                "serif",
                "Nope",
            ]
            .iter()
            .all(|name| limited.attempts(name) == limited.attempts(&parsed(name).0)),
        ],
        [true; 3],
    );
}
pub(crate) fn run(t: &mut Checks) {
    names(t);
    classes(t);
    svg_queries(t);
    word_fallback(t);
}

/// A private catalogue rooted in a scratch directory, using the same
/// publication and file reader as the process-wide font resolver.
#[derive(Default)]
pub(crate) struct Catalogue(std::sync::OnceLock<Index>);
impl Catalogue {
    pub(crate) fn resolve(
        &self,
        roots: impl FnOnce() -> Vec<PathBuf>,
        family: &str,
        b: bool,
        i: bool,
    ) -> Option<std::sync::Arc<super::Face>> {
        let files = super::catalog(&self.0, roots);
        resolve_with(family, b, i, |f, b, i| {
            match_in(files, f, b, i, super::read)
        })
    }
    pub(crate) fn names(&self) -> Vec<String> {
        self.0
            .get()
            .into_iter()
            .flat_map(|s| s.values().flatten())
            .map(|p| stem(p))
            .collect()
    }
}

fn svg_queries(t: &mut Checks) {
    let files = Files::of(&[
        "FooSans-BoldItalic.ttf",
        "DejaVuSerif-BoldItalic.ttf",
        "DejaVuSansMono.ttf",
        "DejaVuSans.ttf",
    ]);
    t.eq(
        4847,
        files.best("Foo Sans, serif", true, true),
        "FooSans-BoldItalic.ttf",
    );
    t.eq(4848, files.regular("monospace"), "DejaVuSansMono.ttf");
    t.ok(4849, super::Cache::default().entries.is_empty());
    let dir = crate::original::Scratch::new();
    let bad = dir.file("bad.ttf", "bad font");
    t.ok(4862, super::read(&bad).is_none());
}

fn word_fallback(t: &mut Checks) {
    use crate::formats::{docx::Book, zip::original_archive::package};
    use std::{cell::RefCell, io::Cursor};
    let fonts = Files::of(&[
        "/f/LiberationSans-Regular.ttf",
        "/f/LiberationSans-Bold.ttf",
        "/f/NotoSansCJK-Regular.ttc",
        "/f/NotoSansCJK-Bold.ttc",
        "/f/DejaVuSans.ttf",
    ]);
    // Collect the real requests for a CJK run, with an installed Latin
    // face that cannot draw it. Include requests made while painting.
    let query = |family: &str, bold: bool| {
        let weight = if bold { "<w:b/>" } else { "" };
        let xml = format!(
            r#"<w:document><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="{family}"/>{weight}</w:rPr><w:t>中</w:t></w:r></w:p></w:body></w:document>"#
        );
        let data = package(&[("word/document.xml", &xml)]);
        let calls = RefCell::new(vec![]);
        let supply = |name: &str, b, i| {
            let best = fonts.best(name, b, i);
            let face = (!best.is_empty()).then(|| crate::vector::font::bundled(name));
            calls.borrow_mut().push((name.to_string(), b, best));
            face
        };
        let book = Book::open(Cursor::new(data), &supply, &|| false).unwrap();
        book.render_page(0, &supply, &|| false, None).unwrap();
        calls.into_inner()
    };
    // Exclude the independent paragraph/default-font lookups before
    // Word processes the run. They can also match DejaVu Sans.
    let control = query("Control", false);
    let run = |family, bold| {
        let mut requests = query(family, bold);
        let common = requests
            .iter()
            .zip(&control)
            .take_while(|(a, b)| a == b)
            .count();
        requests.drain(..common);
        requests
    };
    let latin = run("Liberation Sans", false);
    let bold = run("Liberation Sans", true);
    let cjk = run("Noto Sans CJK SC", false);
    let chosen = |calls: &[(String, bool, String)]| {
        calls.iter().find(|r| !r.2.is_empty()).map(|r| r.2.clone())
    };
    t.ok(5113, latin.iter().any(|r| r.0.is_empty()));
    t.eq(
        5114,
        chosen(&latin).as_deref(),
        Some("NotoSansCJK-Regular.ttc"),
    );
    t.ok(
        5115,
        bold.iter().any(|r| r.1 && r.2 == "NotoSansCJK-Bold.ttc"),
    );
    t.ok(
        5116,
        cjk.iter().any(|r| family_name(&r.0) == "notosanscjksc"),
    );
    t.ok(
        5117,
        latin.iter().any(|r| {
            fonts
                .attempts(&r.0)
                .iter()
                .any(|n| n == "LiberationSans-Regular.ttf")
        }),
    );
}
