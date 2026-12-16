//! Direct DocxParseSpec checks on the original hand-built packages.
//! The export script captures the package *before* parseDocx, including
//! media members known by name only. All results here come from Rust.
use super::{
    model::*,
    node, number,
    original_word_model::{paragraphs, resolve},
    package::Package,
    parse, reflow,
    style::Sheet,
};
use crate::{formats::zip::Archive, original::Checks, vector::Pixel};
use std::{
    io::Cursor,
    sync::{Arc, LazyLock},
};
/// Observe data consumed before the model is returned. The page model
/// appends endnote blocks to the body and reduces text boxes to paint ops.
#[derive(Default)]
pub(super) struct Trace {
    pub(super) endnotes: Vec<i32>,
    pub(super) end_refs: Vec<(usize, i32, usize)>,
    pub(super) bytes: usize,
    pub(super) fonts: FontTrace,
    pub(super) body_lines: usize,
    pub(super) box_lines: Vec<usize>,
    pub(super) box_widths: Vec<f32>,
    pub(super) box_marks: Vec<[u8; 4]>,
}
/// The reader streams the declarations and resolves embedded resources
/// without retaining a second font table. Observe the descriptors it visits
/// and the links actually selected for decoding, including a program that
/// is listed by name but has no bytes in the reference Package.
#[derive(Debug, PartialEq, Eq)]
struct Description {
    name: String,
    aliases: Vec<String>,
    family: String,
    pitch: String,
    symbol: bool,
}

#[derive(Default)]
pub(super) struct FontTrace {
    descriptions: Vec<Description>,
    pub(super) programs: Vec<(String, bool, bool, String, String)>,
}

impl FontTrace {
    pub(super) fn declaration(&mut self, name: &str, font: &node::Element<'_>) {
        self.descriptions.push(Description {
            name: name.into(),
            aliases: font
                .get("altName")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            family: font.get("family").into_owned(),
            pitch: font.get("pitch").into_owned(),
            symbol: font.get("charset").trim() == "02",
        });
    }
}

fn bytes(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/docx")
            .join(name),
    )
    .unwrap()
}
fn fixture(name: &str) -> Package {
    static DATA: LazyLock<Vec<u8>> = LazyLock::new(|| bytes("packages.zip"));
    let mut zip = Archive::open(Cursor::new(DATA.as_slice())).unwrap();
    Package::read(Cursor::new(zip.member(name).unwrap()), &|| false).unwrap()
}
fn parse_unit(name: &str) -> super::Result<Model> {
    parse::document(&fixture(name), &|_, _, _| None, &|| false)
}
fn doc(name: &str) -> Model {
    parse_unit(name).unwrap_or_else(|e| panic!("{name}: {e}"))
}
fn body(m: &Model) -> &[Block] {
    &m.blocks[..m.endnotes.unwrap_or(m.blocks.len())]
}
fn pars(m: &Model) -> Vec<&Paragraph> {
    body(m)
        .iter()
        .filter_map(|b| match b {
            Block::Para(p) => Some(p.as_ref()),
            _ => None,
        })
        .collect()
}
fn texts(p: &Paragraph) -> impl Iterator<Item = &str> {
    p.runs.iter().filter_map(|r| match &r.content {
        Inline::Text(s) => Some(s.as_ref()),
        _ => None,
    })
}
fn text(p: &Paragraph) -> String {
    p.runs
        .iter()
        .map(|r| match &r.content {
            Inline::Text(s) | Inline::Field(_, s) => s.as_ref(),
            Inline::Break(_) => "\n",
            Inline::Tab(_) => "\t",
            _ => "",
        })
        .collect()
}
fn ords(m: &Model) -> Vec<usize> {
    paragraphs(body(m)).iter().map(|p| p.line).collect()
}
fn near(color: Pixel, want: [u8; 3]) -> bool {
    color[..3]
        .iter()
        .zip(want)
        .all(|(&a, b)| a.abs_diff(b) <= 1)
}
pub(crate) fn run(t: &mut Checks) {
    styles(t);
    numbering(t);
    runs(t);
    tables(t);
    sections(t);
    fields(t);
    notes(t);
    objects(t);
    budget(t);
    ordinals(t);
    settings(t);
    corpus::run(t);
}
fn styles(t: &mut Checks) {
    let pkg = fixture("styles");
    let m = resolve(&pkg).0;
    let ps = pars(&m);
    let formats = ps
        .iter()
        .flat_map(|p| p.runs.iter().map(|r| &r.font.fmt))
        .collect::<Vec<_>>();
    let [plain, base, em, direct, cycle, unknown] = formats[..] else {
        panic!("style fixture should produce six runs")
    };
    let [p0, p1, _, p3] = ps[..] else {
        panic!("style fixture should produce four paragraphs")
    };
    let a = &p0.style;
    let b = &p1.style;
    t.ok(
        10318,
        plain.size == 11.
            && &*plain.family == "Minor Serif"
            && a.after == 8.
            && matches!(a.leading, Leading::Auto(259)),
    );
    t.eq(
        10319,
        (b.indent, b.align, b.after),
        ([18., 5., -36.], Align::Center, 8.),
    );
    t.eq(
        10320,
        (
            base.style.bold,
            base.size,
            base.family.as_ref(),
            near(base.color, [0x25, 0x40, 0x62]),
        ),
        (true, 14., "Major Sans", true),
    );
    t.ok(
        10321,
        em.style.italic
            && !em.style.bold
            && em.size == 14.
            && direct.style.bold
            && direct.size == 20.
            && direct.style.italic,
    );
    t.eq(
        10322,
        (
            cycle.size,
            cycle.style.italic,
            m.warnings.iter().any(|s| s.contains("style inheritance")),
        ),
        (15., true, true),
    );
    t.eq(10323, unknown.size, 11.);
    t.ok(10324, a.key == p3.style.key && b.key != a.key);
    let sheet = Sheet::new(&pkg, None, &|_, _, _| None);
    t.ok(
        10325,
        sheet
            .theme
            .get("accent2")
            .is_some_and(|c| near(c, [0x63, 0x25, 0x23])),
    );
    let (east, _) = resolve(&fixture("east-asian"));
    // The source tests the resolved rfEastAsia property. This particular
    // paragraph only contains ASCII, so its Asian slot need not be loaded.
    t.eq(
        10326,
        (
            pars(&east)[0].runs[0].font.fmt.family.as_ref(),
            pars(&east)[0].runs[0]
                .font
                .fmt
                .slots
                .as_ref()
                .and_then(|s| s.east.as_deref())
                == Some("Major Mincho"),
        ),
        ("Times New Roman", true),
    );
    let m = doc("plain");
    let r = &pars(&m)[0].runs[0].font.fmt;
    t.eq(10327, (!r.family.is_empty(), r.size), (true, 10.));
    let pkg = fixture("run-props");
    let m = resolve(&pkg).0;
    let r = &pars(&m)[0].runs[0].font.fmt;
    // With one background in the display model, probe the shading
    // separately by applying the same rPr without its highlight.
    let mut xml = node::tree(pkg.xml(&pkg.main).unwrap()).unwrap();
    let mut shade = Format::default();
    let pr = xml.children.iter_mut().find(|n| n.name == "body").unwrap();
    let pr = &mut pr.children[0].children[0].children[0];
    pr.children.retain(|n| n.name != "highlight");
    sheet.theme.character(&mut shade, pr);
    t.eq(
        10328,
        (
            r.style.underline && r.underline == Underline::Double,
            r.underline_color.is_some_and(|c| near(c, [0, 255, 0])),
            near(r.bg, [255, 255, 0]),
            near(shade.bg, [128; 3]),
            r.small && r.double_strike,
            r.spacing,
            r.shift,
            r.scale,
            r.kern,
            r.script,
            r.color == BLACK,
        ),
        (true, true, true, true, true, 2., 3., 1.5, 14., 1, true),
    );
    let m = doc("par-props");
    let p = &pars(&m)[0].style;
    let tabs = |p: &ParagraphStyle| p.tabs.iter().map(|t| (t.x, t.leader)).collect::<Vec<_>>();
    t.eq(
        10329,
        (
            p.before,
            matches!(p.leading, Leading::Exact(15.)),
            tabs(p),
            p.borders[0].style == BorderStyle::Single,
            p.borders[0].width,
            p.borders[2].style != BorderStyle::Single,
            p.borders[2].width,
            near(p.bg, [0xdd; 3]),
            p.keep_next && p.contextual && !p.widow,
        ),
        (
            14.,
            true,
            vec![(50., None), (450., Some('.'))],
            true,
            1.,
            true,
            6.,
            true,
            true,
        ),
    );
    t.eq(
        10330,
        tabs(&pars(&doc("clear-tab"))[0].style),
        [(72., None)],
    );
}
fn numbering(t: &mut Checks) {
    let m = doc("numbering");
    let p = pars(&m);
    // The page model emits list text at the head of the run stream
    // with a space in the same run or an explicit following tab.
    let labels = p
        .iter()
        .map(|p| {
            if p.runs.len() > 1 {
                texts(p).next().map(|s| s.trim_end_matches(' '))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    t.eq(
        10331,
        labels,
        [
            Some("1."),
            Some("1.a)"),
            Some("1.b)"),
            Some("2."),
            Some("2.a)"),
            Some("3"),
            Some("\u{f0b7}"),
            Some("10."),
            Some("11."),
            Some("(A)"),
            Some("(B)"),
            None,
            None,
            None,
        ],
    );
    let x = &p[0].style;
    t.eq(
        10332,
        (
            x.indent[0],
            x.indent[2],
            x.tabs.iter().map(|t| t.x).collect::<Vec<_>>(),
        ),
        (36., -18., vec![36.]),
    );
    t.ok(
        10333,
        p[1].runs[0].font.fmt.style.bold
            && texts(p[1]).next().is_some_and(|s| s.ends_with(' '))
            && p[1].style.level == Some(1)
            && matches!(&p[0].runs[1].content, Inline::Tab(None)),
    );
    t.eq(10334, p[6].runs[0].font.fmt.family.as_ref(), "Symbol");
    t.eq(10335, pars(&doc("num-cycle")).len(), 1);
    t.eq(
        10336,
        [
            number::format(1994, "upperRoman"),
            number::format(28, "lowerLetter"),
        ],
        ["MCMXCIV", "bb"],
    );
}

fn runs(t: &mut Checks) {
    let pkg = fixture("hidden");
    let m = resolve(&pkg).0;
    let ps = pars(&m);
    let light = reflow::read(pkg.xml(&pkg.main).unwrap(), &|| false).unwrap();
    let expected = "keep insertedlinkwebsdttag";
    t.eq(
        10337,
        ps.iter().map(|p| text(p)).collect::<Vec<_>>(),
        [expected, ""],
    );
    assert_eq!(light.body.text(), expected);
    t.eq(10338, ps[0].runs.len(), 1);
    t.eq(10339, ords(&m), [0, 1]);
    let long = doc("long");
    let p = pars(&long)[0];
    t.eq(
        10340,
        (
            texts(p).map(str::len).collect::<Vec<_>>(),
            text(p) == "a".repeat(5000),
        ),
        (vec![2048, 2048, 904], true),
    );
    let m = doc("combining");
    let p = pars(&m)[0];
    let comb = format!(
        "{}e\u{301}\u{301}\u{301}{}",
        "a".repeat(2046),
        "b".repeat(10)
    );
    let parts = texts(p).collect::<Vec<_>>();
    t.eq(
        10341,
        (
            parts.concat() == comb,
            parts.len(),
            parts[0].chars().count(),
            parts.iter().all(|s| {
                s.chars()
                    .next()
                    .is_some_and(|c| !('\u{300}'..='\u{36f}').contains(&c))
            }),
        ),
        (true, 2, 2046, true),
    );
    let m = doc("specials");
    let p = pars(&m)[0];
    let seq = p
        .runs
        .iter()
        .map(|r| match &r.content {
            Inline::Text(s) if s.as_ref() == "\u{f0e8}" => format!("{} {s}", r.font.fmt.family),
            Inline::Text(s) => s.to_string(),
            Inline::Tab(None) => "tab".into(),
            Inline::Break(Break::ClearLeft) => "Line clear left".into(),
            Inline::Break(Break::ClearRight) => "Line clear right".into(),
            Inline::Break(Break::ClearAll) => "Line clear all".into(),
            Inline::Break(kind) => format!("{kind:?}"),
            Inline::Tab(Some(t)) => format!("{:?} {} {:?}", t.align, t.indent, t.leader),
            _ => "other".into(),
        })
        .collect::<Vec<_>>();
    t.eq(
        10342,
        seq,
        [
            "a",
            "tab",
            "b",
            "Line",
            "Page",
            "Column",
            "Line clear all",
            "Line",
            "\u{2011}\u{ad}",
            "Wingdings \u{f0e8}",
            "Right false Some('.')",
        ],
    );
    let m = doc("shared");
    let ps = pars(&m);
    let (a, b) = (ps[0], ps[1]);
    let (ra, rb) = (&a.runs[0].font, &b.runs[0].font);
    t.eq(
        10343,
        (
            std::ptr::eq(&a.style, &b.style),
            Arc::ptr_eq(ra, rb),
            Arc::ptr_eq(&ra.fmt.family, &a.mark.fmt.family),
        ),
        (true, true, true),
    );
}

fn depth(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            Block::Table(table) => {
                1 + table
                    .rows
                    .iter()
                    .flat_map(|r| &r.cells)
                    .map(|c| depth(&c.content))
                    .max()
                    .unwrap_or(0)
            }
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}
fn tables(t: &mut Checks) {
    let m = doc("table");
    let [Block::Table(a), Block::Para(_)] = body(&m) else {
        panic!("expected a table and a paragraph")
    };
    t.eq(
        10344,
        (&a.grid[..], a.width, a.align),
        (&[50., 100., 150.][..], -1., Align::Center),
    );
    let rows = &a.rows;
    let cells = |i: usize| &rows[i].cells;
    let grid = rows
        .iter()
        .map(|r| r.cells.iter().map(|c| (c.col, c.span)).collect::<Vec<_>>())
        .collect::<Vec<_>>();
    t.eq(
        10345,
        grid,
        vec![
            vec![(0, 2), (2, 1)],
            vec![(0, 1), (1, 1), (2, 1)],
            vec![(0, 1), (1, 1), (2, 1)],
            vec![(1, 2)],
        ],
    );
    let spans = |i| cells(i).iter().map(|c| c.row_span).collect::<Vec<_>>();
    t.eq(
        10346,
        (spans(1), spans(2), cells(2)[0].content.is_empty()),
        (vec![2, 1, 1], vec![0, 1, 1], true),
    );
    t.eq(10347, cells(2)[2].content.len(), 1);
    t.ok(
        10348,
        rows.iter().map(|r| r.header).eq([true, true, true, false])
            && rows[1].cant_split
            && rows[1].exact
            && rows[1].height == 20.,
    );
    let (h, a, b, c, d) = (
        &cells(0)[0],
        &cells(1)[0],
        &cells(1)[1],
        &cells(2)[2],
        &cells(3)[0],
    );
    let edge = |c: &Cell, i: usize, kind| c.borders[i].width > 0. && c.borders[i].style == kind;
    t.eq(
        10349,
        [
            edge(h, 0, BorderStyle::Single),
            edge(h, 2, BorderStyle::Dotted),
            edge(b, 3, BorderStyle::Dashed),
            edge(c, 0, BorderStyle::Double),
            edge(c, 1, BorderStyle::Single),
            edge(d, 2, BorderStyle::Single),
        ],
        [true; 6],
    );
    let bold = |c: &Cell| {
        paragraphs(&c.content)
            .iter()
            .flat_map(|p| &p.runs)
            .map(|r| r.font.fmt.style.bold)
            .collect::<Vec<_>>()
    };
    t.eq(
        10350,
        (
            bold(h),
            bold(b),
            near(h.bg, [0, 255, 0]),
            near(a.bg, [255, 0, 0]),
            h.padding[3],
            h.padding[1],
        ),
        (vec![true], vec![false], true, true, 2.5, 5.4),
    );
    let v = &cells(2)[1];
    t.eq(10351, (v.rotate, v.vertical), (-1, Align::Center));
    t.ok(10352, ords(&m).is_sorted());
    let nested = doc("nested");
    t.eq(
        10353,
        (
            depth(body(&nested)),
            paragraphs(body(&nested))
                .iter()
                .any(|p| text(p).contains("deep")),
        ),
        (8, true),
    );
    let wide = doc("wide");
    t.ok(10354,matches!(body(&wide),[Block::Table(a)] if a.grid.len()==63 && a.rows.first().is_some_and(|r|r.cells.len()==63)));
}
fn counts(m: &Model) -> Vec<(usize, usize)> {
    let mut start = 0;
    m.sections
        .iter()
        .map(|s| {
            let len = s.end.saturating_sub(start);
            let at = start;
            start = s.end;
            (at, len)
        })
        .collect()
}
fn non_body(blocks: &[Block]) -> bool {
    // In the unsigned line representation the -1 sentinel is usize::MAX.
    paragraphs(blocks).iter().all(|p| p.line == usize::MAX)
}
fn sections(t: &mut Checks) {
    let m = doc("sections");
    t.eq(10355, counts(&m), [(0, 2), (2, 2), (4, 1)]);
    let [a, b, c] = &m.sections[..] else {
        panic!("expected three sections")
    };
    t.eq(
        10356,
        (a.w, a.margins),
        (11906. / 20., [72., 50., 72., 75.]),
    );
    t.ok(
        10357,
        a.cols.len() == 2
            && a.separator
            && a.pitch == 18.
            && a.number == Some(5)
            && a.format == "lowerRoman"
            && a.first,
    );
    t.ok(
        10358,
        [a.start, b.start, c.start] == [Start::Next, Start::Even, Start::Continuous],
    );
    let mut sanitized = b.clone();
    parse::geometry(&mut sanitized, false, None);
    t.eq(
        10359,
        (b.w, b.h, sanitized == *b, c.w),
        (7.2, 1584., true, 792.),
    );
    let story = |key: &str| {
        m.stories
            .get(key)
            .map(|v| paragraphs(v).into_iter().map(text).collect::<String>())
    };
    t.eq(
        10360,
        [
            &a.header[0],
            &a.header[1],
            &a.footer[0],
            &b.header[0],
            &b.header[2],
            &b.header[1],
            &c.header[0],
            &a.header[2],
        ]
        .map(|s| story(s)),
        [
            Some("H1"),
            Some("H2"),
            Some("F1"),
            Some("H1"),
            Some("H3"),
            Some("H2"),
            Some("H3"),
            None,
        ]
        .map(|s| s.map(str::to_owned)),
    );
    t.eq(10361, m.stories.len(), 4);
    t.ok(10362, m.stories.values().all(|s| non_body(s)));
    let trailing = doc("trailing");
    t.eq(
        10363,
        (counts(&trailing), ords(&trailing)),
        (vec![(0, 1), (1, 1)], vec![0, 0]),
    );
    t.eq(
        10364,
        parse_unit("empty").map(|m| (counts(&m), ords(&m))),
        Ok((vec![(0, 0)], vec![])),
    );
}
fn fields(t: &mut Checks) {
    let pkg = fixture("fields");
    let doc_fields = resolve(&pkg).0;
    let p = pars(&doc_fields);
    let values = p.iter().map(|p| text(p)).collect::<Vec<_>>();
    let fields = p[0]
        .runs
        .iter()
        .filter_map(|r| match &r.content {
            Inline::Field(f, s) => Some((f.kind, f.format, s.as_ref())),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(
        10365,
        (fields, values[0].as_str()),
        (
            vec![
                (FieldKind::Page, FieldFormat::LowerRoman, "3"),
                (FieldKind::Pages, FieldFormat::Inherit, "9"),
                (FieldKind::SectionPages, FieldFormat::Inherit, ""),
            ],
            "Page 3 of 9 ",
        ),
    );
    t.eq(10366, values[1].as_str(), "click2020-01-01");
    t.eq(
        10367,
        (
            values[2].as_str(),
            pkg.title.as_deref(),
            pkg.author.as_deref(),
        ),
        ("New TitleAnn", Some("New Title"), Some("Ann")),
    );
    t.eq(10368, values[3].as_str(), "outer result");
    t.eq(10369, &values[4..7], ["toc1", "toc2", "toc3 after"]);
    t.ok(
        10370,
        p[7].runs
            .iter()
            .filter_map(|r| match r.content {
                Inline::Field(f, _) => Some(f.kind),
                _ => None,
            })
            .eq([FieldKind::Page]),
    );
    t.eq(
        10371,
        parse_unit("deep").map(|m| pars(&m).into_iter().map(text).collect::<Vec<_>>()),
        Ok(vec![String::new(), "after".to_string()]),
    );
    t.eq(10372, pars(&doc("unclosed")).len(), 2);
}

fn refs(blocks: &[Block]) -> Vec<i32> {
    paragraphs(blocks)
        .iter()
        .flat_map(|p| &p.runs)
        .filter_map(|r| match &r.content {
            Inline::Note(n) => Some(*n),
            _ => None,
        })
        .collect()
}
fn notes(t: &mut Checks) {
    let m = doc("notes");
    // Internally +/- (XML id + 1) distinguishes both kinds of note,
    // including the legal id zero. At the boundary compare XML ids.
    let mut foot = m.notes.keys().map(|&id| id - 1).collect::<Vec<_>>();
    let mut end = m
        .trace
        .endnotes
        .iter()
        .map(|id| -id - 1)
        .collect::<Vec<_>>();
    foot.sort();
    end.sort();
    t.eq(10373, (foot, end), (vec![1, 2], vec![5, 6, 7]));
    t.eq(
        10374,
        refs(body(&m))
            .into_iter()
            .filter(|&n| n > 0)
            .map(|n| n - 1)
            .collect::<Vec<_>>(),
        [1],
    );
    let none = |s: &Vec<Block>| refs(s).is_empty();
    let has_mark = m
        .notes
        .values()
        .flat_map(|s| paragraphs(s))
        .flat_map(|p| &p.runs)
        .any(|r| r.font.fmt.note_mark && matches!(&r.content,Inline::Text(s) if s.as_ref()=="1"));
    t.eq(
        10375,
        (
            m.notes.values().all(none),
            m.stories.values().all(none),
            has_mark,
        ),
        (true, true, true),
    );
    let mut sections = vec![vec![]; m.sections.len()];
    let mut numbers = vec![];
    let mut refs = pars(&m).into_iter().flat_map(|p| {
        p.runs.iter().enumerate().filter_map(|(i, r)| {
            if !matches!(r.content, Inline::Note(n) if n<0) {
                return None;
            }
            Some(p.runs.get(i + 1).and_then(|s| match &s.content {
                Inline::Text(s) => Some(s.as_ref()),
                _ => None,
            }))
        })
    });
    for &(section, key, n) in &m.trace.end_refs {
        let id = -key - 1;
        let following = refs.next().flatten();
        numbers.push((id, n, if n == 0 { following } else { None }));
        if !sections[section].contains(&(id, n)) {
            sections[section].push((id, n))
        }
    }
    t.eq(
        10376,
        (numbers, sections),
        (
            vec![
                (6, 1, None),
                (7, 0, Some("*")),
                (5, 2, None),
                (5, 2, None),
                (6, 4, None),
            ],
            vec![vec![(6, 1), (7, 0), (5, 2)], vec![(6, 4)]],
        ),
    );
    t.ok(10377, m.notes.values().all(|s| non_body(s)));
}
fn items(p: &Paragraph) -> Vec<&Object> {
    p.runs
        .iter()
        .filter_map(|r| match &r.content {
            Inline::Object(o) => Some(o.as_ref()),
            _ => None,
        })
        .collect()
}
fn objects(t: &mut Checks) {
    let pkg = fixture("objects");
    let m = resolve(&pkg).0;
    let ps = pars(&m);
    let pictures = items(ps[0]);
    let bytes = pkg.bytes("word/media/image1.png").unwrap();
    let internal =
        |o: &Object| matches!(&o.graphic, Graphic::Image{data,..} if Arc::ptr_eq(&bytes,data));
    t.ok(
        10378,
        pictures
            .first()
            .is_some_and(|o| internal(o) && o.w == 72. && o.h == 36. && o.float.is_none()),
    );
    t.ok(
        10379,
        pictures.len() == 3
            && pictures
                .iter()
                .all(|o| !matches!(o.graphic, Graphic::Image { .. }) || internal(o)),
    );
    let floats = items(ps[1])
        .into_iter()
        .filter_map(|o| Some((o, o.float?)))
        .collect::<Vec<_>>();
    // Rust stores the anchor on the inline object. Inspect the wrap it
    // actually kept, including any simplification before pagination.
    let anchor = floats.first().map(|(o, f)| {
        (
            f.behind,
            match f.wrap {
                Wrap::None => "none",
                Wrap::TopBottom => "topBottom",
                Wrap::Square => "square",
                Wrap::Tight => "tight",
            },
            f.horizontal.absolute,
            f.horizontal.offset,
            !f.vertical.absolute && !f.vertical.paragraph,
            f.vertical.align,
            f.distance[3],
            o.w,
        )
    });
    t.eq(
        10380,
        (floats.len(), anchor),
        (
            1,
            Some((true, "tight", true, 72., true, Align::Center, 9., 144.)),
        ),
    );
    let math = |p: &Paragraph| {
        items(p)
            .into_iter()
            .filter_map(|o| match &o.graphic {
                Graphic::Equation(a) => Some(a.is_some()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    t.eq(10381, [math(ps[1]), math(ps[2])], [vec![false], vec![true]]);
    t.ok(10382, m.warnings.iter().any(|w| w.contains("tight")));
    let boxes = parse_unit("boxes");
    t.eq(10383, boxes.as_ref().map(ords), Ok(vec![0]));
    t.eq(
        10384,
        boxes.map(|m| {
            !m.trace.box_lines.is_empty() && m.trace.box_lines.iter().all(|&n| n == usize::MAX)
        }),
        Ok(true),
    );
}
fn budget(t: &mut Checks) {
    use super::original_word_model::objects;
    let counts = |m: &Model| {
        let objects = objects(m);
        (
            objects
                .iter()
                .filter(|o| matches!(o.graphic, Graphic::Chart(_)))
                .count(),
            objects
                .iter()
                .filter(|o| matches!(o.graphic, Graphic::Placeholder))
                .count(),
        )
    };
    let small = doc("charts");
    t.eq(10385, counts(&small), (50, 0));
    let charts = objects(&small)
        .into_iter()
        .filter_map(|o| match &o.graphic {
            Graphic::Chart(chart) => Some(chart),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.ok(
        10386,
        !charts.is_empty() && charts.windows(2).all(|p| Arc::ptr_eq(p[0], p[1])),
    );
    let points = parse_unit("points");
    t.eq(
        10387,
        points.map(|m| {
            (
                counts(&m),
                m.warnings.iter().any(|w| w.contains("chart points")),
            )
        }),
        Ok(((49, 71), true)),
    );
    t.eq(10388, counts(&doc("oversized")), (0, 3));
    let art = doc("smartart");
    let drawings = objects(&art)
        .into_iter()
        .filter_map(|o| match &o.graphic {
            Graphic::Shape(nodes) => Some(nodes),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(10389, drawings.len(), 30);
    t.ok(
        10390,
        !drawings.is_empty() && drawings.windows(2).all(|p| Arc::ptr_eq(p[0], p[1])),
    );
}

fn origins(xml: &str) -> super::Result<Vec<usize>> {
    let s = reflow::read(xml, &|| false)?;
    let f = s.formatted.unwrap();
    Ok((0..f.paragraphs().len()).map(|i| f.origin(i)).collect())
}
fn ordinals(t: &mut Checks) {
    let m = doc("unknown");
    t.eq(
        10391,
        (
            pars(&m).into_iter().map(text).collect::<Vec<_>>(),
            ords(&m),
            m.trace.body_lines,
        ),
        (
            vec![
                "a".into(),
                "fb1".into(),
                "fb2".into(),
                "fb3".into(),
                "b".into(),
            ],
            vec![0, 2, 2, 2, 3],
            4,
        ),
    );
    let m = doc("choice");
    t.ok(
        10392,
        paragraphs(body(&m))
            .into_iter()
            .map(text)
            .eq(["a", "c1", "c2", "b"])
            && ords(&m) == [0, 1, 2, 3]
            && m.trace.body_lines == 4,
    );
    let m = doc("controls");
    t.ok(
        10393,
        pars(&m)
            .into_iter()
            .map(text)
            .eq(["in sdt", "in custom", "end"])
            && ords(&m) == [0, 1, 2],
    );
    let pkg = fixture("indexed");
    let m = resolve(&pkg).0;
    let xml = pkg.xml(&pkg.main).unwrap();
    let index = origins(xml).unwrap();
    let s = reflow::read(xml, &|| false).unwrap();
    t.eq(
        10394,
        (
            &index[..],
            s.formatted.unwrap().count,
            index.iter().all(|v| ords(&m).contains(v)),
        ),
        (&[0, 2, 5][..], 3, true),
    );
}
fn package(files: &[(&str, &str)]) -> super::Result<Package> {
    Package::read(
        Cursor::new(crate::formats::zip::original_archive::package(files)),
        &|| false,
    )
}
fn settings(t: &mut Checks) {
    use super::{layout::Flow, paint};
    use crate::vector::{Brush, Kind};
    let pkg = fixture("settings");
    let m = resolve(&pkg).0;
    let settings = pkg.tree("settings").unwrap();
    let compat = settings.child("compat").unwrap();
    // The page model reduces compatibility settings to layout decisions.
    // Drive a final page break and two numbered pages with this settings part.
    let with = |runs: &str| {
        let body =
            format!("<w:document><w:body><w:p><w:r>{runs}</w:r></w:p></w:body></w:document>");
        let settings = pkg.xml(pkg.part("settings").unwrap()).unwrap();
        resolve(
            &package(&[
                ("word/document.xml", &body),
                ("word/settings.xml", settings),
            ])
            .unwrap(),
        )
        .0
    };
    let split = with("<w:t>x</w:t><w:br w:type='page'/>");
    let first = |m: &Model| {
        Flow::new(m, Default::default(), 48 << 20, &|| false)
            .page(0)
            .unwrap()
    };
    t.eq(
        10395,
        (
            m.rules.tab,
            m.even,
            !first(&split).1,
            compat.flag("ulTrailSpace"),
            compat
                .all("compatSetting")
                .find(|e| e.attr("name") == "compatibilityMode")
                .and_then(|e| e.n()),
            !m.rules.shrink_spaces,
            compat.flag("noColumnBalance").unwrap_or(false),
        ),
        (18., true, true, Some(true), Some(14), true, false),
    );
    let marks =
        with("<w:footnoteReference w:id='1'/><w:br w:type='page'/><w:footnoteReference w:id='2'/>");
    let foot = settings.child("footnotePr").unwrap();
    t.eq(
        10396,
        (
            texts(pars(&marks)[0]).collect::<Vec<_>>(),
            foot.get("numFmt").as_ref(),
            foot.get("numRestart").as_ref(),
            settings.child("endnotePr").unwrap().get("pos").as_ref(),
        ),
        (vec!["*", "*"], "chicago", "eachPage", "sectEnd"),
    );
    let page = first(&m).0;
    let scene = paint::scene(&page, None, &|_, _, _| None, &|| false, None).unwrap();
    let paper = scene
        .nodes
        .first()
        .and_then(|n| match &n.op {
            Kind::Group(g) => g.children.first(),
            _ => Some(n),
        })
        .and_then(|n| match &n.op {
            Kind::Fill(_, Brush::Solid(color), _) => Some(*color),
            _ => None,
        });
    t.eq(10397, paper, Some([255, 255, 0, 255]));
    t.eq(
        10398,
        m.trace.fonts.descriptions,
        vec![
            Description {
                name: "Calibri".into(),
                aliases: vec!["Carlito".into(), "Body".into()],
                family: "swiss".into(),
                pitch: "variable".into(),
                symbol: false,
            },
            Description {
                name: "Symbol".into(),
                aliases: vec![],
                family: "roman".into(),
                pitch: String::new(),
                symbol: true,
            },
        ],
    );
    t.eq(
        10399,
        m.trace.fonts.programs,
        vec![(
            "Calibri".to_string(),
            false,
            false,
            "word/fonts/font1.odttf".to_string(),
            "{12345678-9ABC-DEF0-1122-334455667788}".to_string(),
        )],
    );
    t.ok(
        10400,
        m.trace.bytes > 0 && m.trace.bytes == resolve(&pkg).0.trace.bytes,
    );
    let empty = parse::document(&Package::default(), &|_, _, _| None, &|| false);
    t.eq(
        10401,
        empty.map(|m| {
            (
                ords(&m).is_empty(),
                !m.warnings.is_empty(),
                m.sections.len(),
            )
        }),
        Ok((true, true, 1)),
    );
    let garbage = package(&[("word/document.xml", "\0\x01\x02garbage<<<")])
        .and_then(|p| parse::document(&p, &|_, _, _| None, &|| false));
    t.eq(10402, garbage.map(|m| m.sections.len()), Ok(1));
    let st = r#"<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="24"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="N"><w:rPr><w:b/></w:rPr></w:style></w:styles>"#;
    let styled = package(&[
        ("word/styles.xml", st),
        (
            "word/document.xml",
            "<w:document><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>",
        ),
    ])
    .unwrap();
    t.eq(10403, pars(&resolve(&styled).0)[0].mark.fmt.size, 12.);
}

#[path = "word_corpus.rs"]
pub(super) mod corpus;

#[test]
fn only_share_chart_geometry_at_the_same_size() {
    let pkg = fixture("charts");
    let mut sheet = Sheet::new(&pkg, None, &|_, _, _| None);
    let font = sheet.font(Format::default());
    let mut cache = super::objects::Charts::new();
    let mut get = |w, h| {
        let src = format!(
            r#"<w:drawing><wp:inline><wp:extent cx="{w}" cy="{h}"/><c:chart r:id="ch"/></wp:inline></w:drawing>"#
        );
        let placed = super::objects::parse(
            &node::tree(&src).unwrap(),
            &pkg.main,
            &pkg,
            &mut cache,
            &mut sheet,
            &font,
        );
        let Graphic::Chart(c) = placed.graphic else {
            panic!("expected a chart")
        };
        c
    };
    let first = get(914400, 914400);
    assert!(Arc::ptr_eq(&first, &get(914400, 914400)));
    assert!(!Arc::ptr_eq(&first, &get(1828800, 914400)));
    assert!(!Arc::ptr_eq(&first, &get(914400, 1828800)));
    let weak = Arc::downgrade(&first);
    drop(first);
    assert!(weak.upgrade().is_none());
    assert!(!get(914400, 914400).nodes.is_empty());
}
#[test]
fn root_slash_keeps_member_spelling_without_shadowing_exact_name() {
    let links =
        "<Relationships><Relationship Id='s' Type='styles' Target='styles.xml'/></Relationships>";
    let p = package(&[
        ("word/document.xml", "<w:document/>"),
        ("word/styles.xml", "<styles/>"),
        ("/word/styles.xml", "<other/>"),
        ("word/_rels/document.xml.rels", links),
    ])
    .unwrap();
    assert_eq!(p.link(&p.main, "s"), Some("word/styles.xml"));
    assert_eq!(p.tree("styles").unwrap().name, "styles");
    let p=package(&[
        ("_rels/.rels","<Relationships><Relationship Id='r' Type='officeDocument' Target='/word/main.xml'/></Relationships>"),
        ("/word/main.xml","<w:document/>"),
        ("/word/styles.xml","<styles/>"),
        ("/word/_rels/main.xml.rels",links)
    ]).unwrap();
    assert_eq!(p.main, "/word/main.xml");
    assert_eq!(p.link(&p.main, "s"), Some("/word/styles.xml"));
}
