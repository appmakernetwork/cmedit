//! DocLayoutSpec. These are hand-built resolved models, as in the
//! original. A fixed 1000-unit test face gives every character a 5 pt
//! advance at 10 pt, with an 8 pt ascent and a 2 pt descent. The actual
//! no-system-font behaviour is checked separately by TextShapeSpec.
use super::super::original_word_shape::shape_font::mock;
use super::*;
use crate::{original::Checks, vector::font::Face};
use lines::{TextRole, grid, pt};
use std::{ops::Range, sync::OnceLock};
const FUEL: usize = 48 << 20;
const POINT: i64 = 1280;

#[derive(Default)]
pub(super) struct Layers {
    pub(super) header: Range<usize>,
    pub(super) footer: Range<usize>,
    pub(super) body: Range<usize>,
    pub(super) notes: Range<usize>,
    pub(super) index: usize,
    pub(super) number: usize,
    pub(super) top: f32,
    pub(super) bottom: f32,
    pub(super) header_height: f32,
    pub(super) footer_height: f32,
}
struct Placed {
    page: Page,
    start: Position,
    layers: Layers,
    last: bool,
}
impl Placed {
    fn body(&self) -> &[Item] {
        &self.page.items[self.layers.body.clone()]
    }
    fn notes(&self) -> &[Item] {
        &self.page.items[self.layers.notes.clone()]
    }
    fn text(&self) -> Vec<String> {
        line_text(self.body())
    }
    fn lines(&self) -> Vec<LineInfo> {
        rows(self.body())
    }
}
fn typeset(m: &Model, from: Position, index: usize, limit: usize, max: usize) -> Vec<Placed> {
    let mut flow = Flow::new(m, from, FUEL, &|| false);
    let mut pages = vec![];
    for i in index..index + max {
        let start = flow.cursor.clone();
        let Ok((page, last)) = flow.page_with_limit(i, limit) else {
            break;
        };
        pages.push(Placed {
            page,
            start,
            layers: std::mem::take(&mut flow.trace),
            last,
        });
        if last {
            break;
        }
    }
    pages
}
fn pages(m: &Model) -> Vec<Placed> {
    typeset(m, Default::default(), 0, LINES, PAGES)
}
fn first(m: &Model) -> Placed {
    typeset(m, Default::default(), 0, LINES, 1)
        .pop()
        .expect("first layout page")
}
fn one(m: &Model) -> Placed {
    let mut ps = typeset(m, Default::default(), 0, LINES, 2);
    assert_eq!(ps.len(), 1, "fixture should fit on one page");
    ps.pop().unwrap()
}
fn advances(ps: &[Placed]) -> bool {
    ps.last().is_some_and(|p| p.last)
        && ps.windows(2).all(|w| {
            let (a, b) = (&w[0], &w[1]);
            b.layers.index == a.layers.index + 1
                && (if a.start.blank {
                    !b.start.blank
                } else {
                    b.start.progressed_from(&a.start)
                })
        })
}
fn format() -> Format {
    Format {
        size: 10.,
        ..Default::default()
    }
}
fn fixed() -> Arc<Face> {
    static FACE: OnceLock<Arc<Face>> = OnceLock::new();
    FACE.get_or_init(|| mock("Half-em", &[])).clone()
}
fn font_for(fmt: Format) -> Arc<Font> {
    Arc::new(Font { face: fixed(), fmt })
}
fn style() -> ParagraphStyle {
    ParagraphStyle {
        run: format(),
        ..Default::default()
    }
}
fn text(s: impl AsRef<str>) -> Inline {
    Inline::Text(s.as_ref().into())
}
fn field(kind: FieldKind, cached: &str) -> Inline {
    Inline::Field(
        Field {
            kind,
            format: FieldFormat::Inherit,
        },
        cached.into(),
    )
}
fn para(style: ParagraphStyle, content: Vec<Inline>) -> Block {
    let mark = font_for(style.run.clone());
    let runs = content
        .into_iter()
        .map(|content| Run {
            font: mark.clone(),
            content,
        })
        .collect();
    Block::Para(Box::new(Paragraph {
        style: Arc::new(style),
        mark,
        runs,
        line: 0,
    }))
}
fn par(content: Vec<Inline>) -> Block {
    para(style(), content)
}
fn txt(s: impl AsRef<str>) -> Block {
    par(vec![text(s)])
}
fn words(n: usize) -> String {
    (0..n)
        .map(|i| format!("w{i:03}"))
        .collect::<Vec<_>>()
        .join(" ")
}
fn fill(s: &str, n: usize) -> Vec<Block> {
    (0..n).map(|_| txt(s)).collect()
}
fn number(blocks: &mut [Block], i: &mut usize) {
    for b in blocks {
        match b {
            Block::Para(p) => {
                p.line = *i;
                *i += 1
            }
            Block::Table(table) => {
                for row in &mut table.rows {
                    row.line = *i;
                    for c in &mut row.cells {
                        number(&mut c.content, i)
                    }
                }
            }
        }
    }
}
fn sections(parts: Vec<(Section, Vec<Block>)>) -> Model {
    let mut m = Model {
        rules: LineRules {
            tab: 36.,
            shrink_spaces: true,
            add_spacing: false,
            keep_manual_breaks: false,
            split_page_break: false,
        },
        note_separator: 10.,
        ..Default::default()
    };
    for (mut s, blocks) in parts {
        m.blocks.extend(blocks);
        s.end = m.blocks.len();
        m.sections.push(s);
    }
    number(&mut m.blocks, &mut 0);
    m
}
fn within(s: Section, blocks: Vec<Block>) -> Model {
    sections(vec![(s, blocks)])
}
fn doc(blocks: Vec<Block>) -> Model {
    within(Section::default(), blocks)
}
fn glyph_rows(m: &Model) -> Vec<Vec<String>> {
    pages(m).iter().map(Placed::text).collect()
}
fn counts(m: &Model) -> Vec<usize> {
    pages(m).iter().map(|p| p.lines().len()).collect()
}
fn line_text(items: &[Item]) -> Vec<String> {
    rows(items).into_iter().map(|r| r.text).collect()
}
#[derive(Debug, Default)]
struct LineInfo {
    top: i64,
    bottom: i64,
    baseline: i64,
    x: i64,
    end: i64,
    text: String,
    glyphs: Vec<(i64, char)>,
}
fn rows(items: &[Item]) -> Vec<LineInfo> {
    let mut rows = std::collections::BTreeMap::new();
    for it in items {
        let Op::Text(_, glyphs, TextRole::Body(band) | TextRole::Field(band, _)) = &it.op else {
            continue;
        };
        let mut x = grid(it.m.4);
        let top = grid(it.m.5 - band.baseline);
        let row = rows.entry(top).or_insert_with(|| LineInfo {
            top,
            bottom: top + grid(band.height),
            baseline: grid(it.m.5),
            x,
            end: i64::MIN,
            ..Default::default()
        });
        row.x = row.x.min(x);
        for g in glyphs.iter() {
            row.glyphs.push((x, g.ch));
            x += g.units();
            if g.ch != ' ' {
                row.end = row.end.max(x)
            }
        }
    }
    rows.into_values()
        .map(|mut r| {
            r.glyphs.sort_by_key(|x| x.0);
            r.text = r.glyphs.iter().map(|&(_, c)| c).collect();
            r
        })
        .collect()
}
fn glyph_x(p: &Placed, c: char) -> Vec<i64> {
    p.lines()
        .iter()
        .flat_map(|r| r.glyphs.iter())
        .filter_map(|&(x, ch)| (ch == c).then_some(x))
        .collect()
}
fn ends(p: &Placed) -> Vec<i64> {
    p.lines().iter().map(|r| r.end).collect()
}
fn starts(p: &Placed) -> Vec<i64> {
    p.lines().iter().map(|r| r.x).collect()
}
fn baselines(p: &Placed) -> Vec<i64> {
    p.lines().iter().map(|r| r.baseline).collect()
}
fn pitches(p: &Placed) -> Vec<i64> {
    baselines(p).windows(2).map(|w| w[1] - w[0]).collect()
}
fn word_counts(p: &Placed) -> Vec<usize> {
    p.text()
        .iter()
        .map(|s| s.split_whitespace().count())
        .collect()
}
fn points<const N: usize>(v: [i64; N]) -> [i64; N] {
    v.map(|n| n * POINT)
}
fn lines_and_tabs(t: &mut Checks) {
    let p = one(&doc(vec![txt(words(40))]));
    t.eq(9998, word_counts(&p), [18, 18, 4]);
    t.ok(
        9999,
        p.lines().iter().all(|r| r.x == 72 * POINT)
            && p.text().first().is_some_and(|s| s.ends_with(' ')),
    );
    t.eq(10000, baselines(&p), points([80, 90, 100]));
    t.eq(10001, p.text().concat(), words(40));
    t.ok(
        10002,
        p.lines().iter().all(|r| r.bottom - r.top == 10 * POINT),
    );
    t.eq(
        10003,
        one(&doc(vec![txt("x".repeat(100))]))
            .text()
            .iter()
            .map(String::len)
            .collect::<Vec<_>>(),
        [93, 7],
    );
    let aligned = |align, n| {
        first(&doc(vec![para(
            ParagraphStyle { align, ..style() },
            vec![text(words(n))],
        )]))
    };
    let right = 540 * POINT;
    t.eq(10004, ends(&aligned(Align::Right, 40)), [right; 3]);
    t.ok(
        10005,
        aligned(Align::Center, 40)
            .lines()
            .iter()
            .all(|r| ((r.x - 72 * POINT) - (right - r.end)).abs() <= 1),
    );
    t.ok(
        10006,
        matches!(&ends(&aligned(Align::Justify,40))[..],[a,b,c] if *a==right&&*b==right&&*c<right),
    );
    let j = aligned(Align::Justify, 19);
    t.eq(
        10007,
        (
            word_counts(&j),
            word_counts(&aligned(Align::Left, 19)),
            ends(&j),
        ),
        (vec![19], vec![18, 1], vec![right]),
    );
    t.eq(10008, ends(&aligned(Align::Distribute, 40)), [right; 3]);
    let indent = |left, first| ParagraphStyle {
        indent: [left, 0., first],
        ..style()
    };
    let hanging = || indent(36., -36.);
    let page = |s, content| first(&doc(vec![para(s, content)]));
    t.eq(
        10009,
        starts(&page(indent(72., 36.), vec![text(words(40))])),
        points([180, 144, 144]),
    );
    t.eq(
        10010,
        starts(&page(hanging(), vec![text(words(40))]))
            .into_iter()
            .take(2)
            .collect::<Vec<_>>(),
        points([72, 108]),
    );
    let tab = |a: &str, b: &str, st| page(st, vec![text(a), Inline::Tab(None), text(b)]);
    let stop = |align, leader| ParagraphStyle {
        tabs: vec![Tab {
            x: 216.,
            align,
            leader,
        }],
        ..style()
    };
    t.eq(10011, glyph_x(&tab("ab", "c", style()), 'c'), points([108]));
    t.eq(
        10012,
        glyph_x(&tab("a", "xyz", stop(Align::Right, None)), 'z'),
        points([283]),
    );
    t.eq(
        10013,
        glyph_x(&tab("a", "wxyz", stop(Align::Center, None)), 'w'),
        points([278]),
    );
    t.eq(
        10014,
        glyph_x(&tab("a", "12.50", stop(Align::Decimal, None)), '.'),
        points([288]),
    );
    let dots = tab("a", "9", stop(Align::Right, Some('.')));
    let leaders = dots
        .body()
        .iter()
        .filter_map(|i| match &i.op {
            Op::Text(_, g, TextRole::Leader(_)) => Some(g.len()),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.ok(10015, matches!(leaders.as_slice(),[n] if *n>20));
    t.eq(
        10016,
        glyph_x(&tab("1.", "z", hanging()), 'z'),
        points([108]),
    );
    let listed = tab("1.", "item", hanging());
    t.ok(
        10017,
        glyph_x(&listed, '1') == points([72]) && glyph_x(&listed, 'i') == points([108]),
    );
    t.ok(
        10018,
        listed.text().first().is_some_and(|s| s.starts_with("1.")),
    );
    let sec = Section {
        number: Some(7),
        format: "upperRoman".into(),
        ..Default::default()
    };
    let p = first(&within(
        sec,
        vec![par(vec![
            text("p"),
            field(FieldKind::Page, "1"),
            field(FieldKind::Pages, "12"),
        ])],
    ));
    t.eq(10019, p.text(), ["pVII"]);
    let fields = p
        .body()
        .iter()
        .filter_map(|i| match i.op {
            Op::Field(f, _, _, width) => Some((f.kind, grid(width))),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(10020, fields, [(FieldKind::Pages, 10 * POINT)]);
}

pub(crate) fn run(t: &mut Checks) {
    lines_and_tabs(t);
    spacing(t);
    manual(t);
    keep(t);
    pagination(t);
    stories(t);
    tables(t);
    memory(t);
    notes(t);
    page_sections(t);
    wrapping(t);
    painted(t);
    review(t);
    missing(t);
    fuzz(t);
}

fn spacing(t: &mut Checks) {
    let two = |a, b, same: Option<bool>| {
        let mut before = style();
        before.after = a;
        before.contextual = same.is_some();
        let mut after = style();
        after.before = b;
        after.contextual = same.is_some();
        if same == Some(false) {
            after.key = "3".into();
        }
        pitches(&first(&doc(vec![
            para(before, vec![text("one")]),
            para(after, vec![text("two")]),
        ])))
    };
    t.eq(
        10021,
        [two(6., 4., None), two(2., 9., None)],
        [vec![16 * POINT], vec![19 * POINT]],
    );
    t.eq(10022, two(6., 4., Some(true)), points([10]));
    t.eq(10023, two(6., 4., Some(false)), points([16]));
    let page = |s, txt| first(&doc(vec![para(s, vec![text(txt)])]));
    t.eq(
        10024,
        baselines(&page(
            ParagraphStyle {
                before: 12.,
                ..style()
            },
            "x",
        )),
        points([92]),
    );
    let ruled = |leading| {
        pitches(&first(&doc(vec![para(
            ParagraphStyle { leading, ..style() },
            vec![text(words(40))],
        )])))
    };
    t.eq(10025, ruled(Leading::Auto(480)), points([20, 20]));
    t.eq(10026, ruled(Leading::Exact(14.)), points([14, 14]));
    t.ok(
        10027,
        ruled(Leading::AtLeast(4.)) == points([10, 10])
            && ruled(Leading::AtLeast(13.)) == points([13, 13]),
    );
    t.eq(10028, ruled(Leading::Exact(pt(1))), points([1, 1]));
    let snapped = first(&within(
        Section {
            pitch: 18.,
            ..Default::default()
        },
        vec![txt(words(40))],
    ));
    t.eq(10029, pitches(&snapped), points([18, 18]));
    let mut shaded = style();
    shaded.bg = BLACK;
    shaded.borders[0] = Border {
        width: 1.,
        space: 2.,
        color: BLACK,
        ..Default::default()
    };
    let p = page(shaded, "x");
    t.eq(
        10030,
        (
            baselines(&p),
            p.body()
                .first()
                .is_some_and(|i| matches!(i.op, Op::Fill(..))),
            p.body().iter().any(|i| matches!(i.op, Op::Rule(..))),
        ),
        (vec![83 * POINT], true, true),
    );
    let colors = p
        .body()
        .iter()
        .filter_map(|i| match &i.op {
            Op::Text(f, ..) => Some(f.fmt.color),
            _ => None,
        })
        .collect::<Vec<_>>();
    t.eq(10031, colors, [WHITE]);
}
fn two_cols() -> Section {
    Section {
        cols: vec![(216., 36.), (216., 0.)],
        ..Default::default()
    }
}
fn br() -> Inline {
    Inline::Break(Break::Page)
}
fn manual(t: &mut Checks) {
    let mid = doc(vec![
        par(vec![text("before"), br(), text("after")]),
        txt("next"),
    ]);
    let ps = pages(&mid);
    t.eq(
        10032,
        (
            ps.len(),
            ps.get(1).map(|p| (p.start.block, p.start.consumed)),
        ),
        (2, Some((0, 7))),
    );
    t.eq(
        10033,
        ps.iter().map(Placed::text).collect::<Vec<_>>(),
        [vec!["before"], vec!["after", "next"]],
    );
    let tail = pages(&doc(vec![
        txt("one"),
        par(vec![text("two"), br()]),
        txt("three"),
    ]));
    t.ok(10034,matches!(&tail[..],[p,q] if p.text()==["one","two"] && q.text()==["three"] && q.start.block==2&&q.start.row==0&&q.start.consumed==0));
    let start = pages(&doc(vec![txt("one"), par(vec![br(), text("two")])]));
    t.ok(
        10035,
        matches!(&start[..],[p,q] if p.text()==["one"]&&q.text()==["two"]&&q.start.consumed==1),
    );
    t.eq(
        10036,
        glyph_rows(&doc(vec![par(vec![
            text("a"),
            br(),
            br(),
            br(),
            text("b"),
        ])])),
        [vec!["a"], vec![], vec![], vec!["b"]],
    );
    let before = || {
        para(
            ParagraphStyle {
                new_page: true,
                ..style()
            },
            vec![text("two")],
        )
    };
    t.ok(
        10037,
        glyph_rows(&doc(vec![txt("one"), before()])) == [vec!["one"], vec!["two"]]
            && glyph_rows(&doc(vec![before()])) == [vec!["two"]],
    );
    let col = |a: &str, b: &str| par(vec![text(a), Inline::Break(Break::Column), text(b)]);
    let p = one(&within(two_cols(), vec![col("left", "right")]));
    let mut runs = p
        .body()
        .iter()
        .filter_map(|it| match &it.op {
            Op::Text(_, g, _) => Some((grid(it.m.4), g.iter().map(|g| g.ch).collect::<String>())),
            _ => None,
        })
        .collect::<Vec<_>>();
    runs.sort();
    t.eq(
        10038,
        runs,
        [(72 * POINT, "left".into()), (324 * POINT, "right".into())],
    );
    t.eq(10039, pages(&doc(vec![col("a", "b")])).len(), 2);
    let line = first(&doc(vec![par(vec![
        text("a"),
        Inline::Break(Break::Line),
        text("b"),
    ])]));
    t.ok(10040, line.text().iter().map(|s| s.trim()).eq(["a", "b"]));
}
fn after_filler(n: usize, v: Vec<Block>) -> Model {
    let mut blocks = fill("f", n);
    blocks.extend(v);
    doc(blocks)
}
fn keep(t: &mut Checks) {
    let heading = para(
        ParagraphStyle {
            keep_next: true,
            ..style()
        },
        vec![text("Heading")],
    );
    let rows = glyph_rows(&after_filler(63, vec![heading, txt(words(40))]));
    t.ok(
        10041,
        matches!(&rows[..],[p,q,..] if p.len()==63 && q.first().is_some_and(|line|line=="Heading")),
    );
    let count = |n, w, st| counts(&after_filler(n, vec![para(st, vec![text(words(w))])]));
    t.eq(10042, count(61, 60, style()), [63, 2]);
    t.eq(10043, count(62, 40, style()), [62, 3]);
    t.eq(10044, count(63, 40, style()), [63, 3]);
    t.eq(
        10045,
        count(
            62,
            40,
            ParagraphStyle {
                widow: false,
                ..style()
            },
        ),
        [64, 1],
    );
    let together = || ParagraphStyle {
        keep: true,
        ..style()
    };
    t.eq(10046, count(62, 40, together()), [62, 3]);
    let tall = count(2, 1800, together());
    t.ok(10047, tall.len() >= 2 && tall[0] == 64);
    let chain = counts(&doc((0..200)
        .map(|_| {
            para(
                ParagraphStyle {
                    keep_next: true,
                    ..style()
                },
                vec![text("k")],
            )
        })
        .collect()));
    t.eq(10048, (chain.len(), chain.iter().sum::<usize>()), (4, 200));
}

fn cap(m: Model, n: usize) -> (Result<()>, usize) {
    let mut b = Book::waiting("");
    b.resume = Some(Resume {
        model: Arc::new(m),
        cursor: Default::default(),
        fuel: FUEL,
        remaining: 96 << 20,
    });
    let mut count = 0;
    let r = b.paginate_with(
        std::io::Cursor::new(&[]),
        &|_, _, _| None,
        &|| false,
        n,
        |snap| {
            count = snap.pages.len();
            true
        },
    );
    (r, count)
}
fn pagination(t: &mut Checks) {
    let originals: Vec<_> = (0..=300).map(|k| words(10 + k % 50)).collect();
    let m = doc(originals.iter().map(txt).collect());
    let pages = pages(&m);
    let n = pages.len();
    t.ok(10049, n > 5 && advances(&pages));
    let replay = |p: &Placed| {
        let mut flow = Flow::new(&m, p.start.clone(), FUEL, &|| false);
        let (_, last) = flow.page(p.layers.index).unwrap();
        (!last).then_some(flow.cursor)
    };
    t.ok(10050, pages.last().is_some_and(|p| replay(p).is_none()));
    t.ok(
        10051,
        pages
            .windows(2)
            .all(|w| replay(&w[0]) == Some(w[1].start.clone())),
    );
    let same = |k: usize| {
        let Some(p) = pages.get(k) else { return false };
        let next = typeset(&m, p.start.clone(), k, LINES, PAGES);
        next.iter()
            .map(|p| &p.start)
            .eq(pages[k..].iter().map(|p| &p.start))
    };
    t.ok(10052, [0, 3, n.saturating_sub(1)].into_iter().all(same));
    let joined = pages
        .iter()
        .flat_map(Placed::text)
        .map(|s| s.trim().to_owned())
        .collect::<Vec<_>>()
        .join(" ");
    t.ok(10053, joined == originals.join(" "));
    t.ok(
        10054,
        pages.iter().all(|p| {
            p.lines()
                .iter()
                .all(|r| r.bottom <= grid(p.layers.bottom) + 1)
        }),
    );
    t.ok(
        10055,
        pages.iter().map(|p| p.start.number).eq(1..=n)
            && pages.iter().map(|p| p.page.line).is_sorted(),
    );
    t.ok(
        10056,
        pages
            .iter()
            .enumerate()
            .all(|(i, p)| i == p.layers.index && p.layers.number == p.start.number),
    );
    let small = typeset(&m, Default::default(), 0, 5, PAGES);
    t.ok(
        10058,
        small.len() > n && advances(&small) && small.iter().all(|p| p.lines().len() <= 5),
    );
    let three = doc(vec![par(vec![text("a"), br(), text("b"), br(), text("c")])]);
    let limited = cap(m, 3);
    t.ok(
        10057,
        cap(three, 3) == (Ok(()), 3) && limited.0 == Err("DOCX page limit") && limited.1 <= 3,
    );
    t.eq(10059, counts(&doc(vec![])), [0]);
}
fn headed() -> Section {
    let mut s = Section::default();
    s.header[0] = "1".into();
    s.footer[0] = "2".into();
    s
}
fn stories(t: &mut Checks) {
    let install = |m: &mut Model| {
        let mut head = vec![txt("head")];
        head.extend((2..=8).map(|n| txt(format!("head {n}"))));
        m.stories.insert("1".into(), head);
        m.stories.insert(
            "2".into(),
            vec![par(vec![text("page "), field(FieldKind::Page, "1")])],
        );
    };
    let mut m = within(headed(), fill(&words(20), 100));
    install(&mut m);
    let pages = typeset(&m, Default::default(), 0, LINES, 3);
    let p = &pages[0];
    let heights = |p: &Placed| [p.layers.header_height, p.layers.footer_height].map(grid);
    t.eq(
        10060,
        (heights(p), grid(p.layers.top)),
        (points([80, 10]), 116 * POINT),
    );
    t.eq(
        10061,
        pages
            .iter()
            .map(|p| line_text(&p.page.items[p.layers.footer.clone()]).concat())
            .collect::<Vec<_>>(),
        ["page 1", "page 2", "page 3"],
    );
    t.eq(
        10062,
        rows(&p.page.items[p.layers.header.clone()])
            .first()
            .map(|r| r.top),
        Some(36 * POINT),
    );
    let mut shared = sections((0..300).map(|_| (headed(), vec![txt("x")])).collect());
    install(&mut shared);
    t.ok(
        10063,
        [0, 150, 299].into_iter().all(|i| {
            let pos = Position {
                section: i,
                block: i,
                number: i + 1,
                ..Default::default()
            };
            typeset(&shared, pos, i, LINES, 1)
                .first()
                .is_some_and(|p| heights(p) == points([80, 10]))
        }),
    );
    let mut huge = within(headed(), vec![txt("body")]);
    huge.stories.insert("1".into(), fill("h", 200));
    huge.stories.insert("2".into(), vec![]);
    let p = first(&huge);
    t.ok(
        10064,
        p.layers.bottom - p.layers.top >= 36. && p.text() == ["body"],
    );
}

fn cell(col: usize, span: usize, content: Vec<Block>) -> Cell {
    let b = Border {
        width: 1.,
        color: BLACK,
        ..Default::default()
    };
    Cell {
        col,
        span,
        content,
        row_span: 1,
        width: 0.,
        padding: [0., 5., 0., 5.],
        vertical: Align::Left,
        bg: EMPTY,
        borders: [b; 4],
        diagonals: None,
        rotate: 0,
    }
}
fn plain(col: usize, span: usize, content: Vec<Block>) -> Cell {
    Cell {
        borders: Default::default(),
        ..cell(col, span, content)
    }
}
fn row(cells: Vec<Cell>) -> Row {
    Row {
        cells,
        header: false,
        cant_split: false,
        exact: false,
        height: 0.,
        line: 0,
    }
}
fn table(grid: &[f32], rows: Vec<Row>) -> Block {
    Block::Table(Box::new(Table {
        auto: None,
        grid: grid.to_vec(),
        width: 0.,
        indent: 0.,
        align: Align::Left,
        rows,
    }))
}
fn runs(p: &Placed) -> Vec<(i64, i64, String)> {
    let mut runs = p
        .body()
        .iter()
        .filter_map(|it| match &it.op {
            Op::Text(_, gs, TextRole::Body(b)) => Some((
                grid(it.m.5 - b.baseline),
                grid(it.m.4),
                gs.iter().map(|g| g.ch).collect::<String>(),
            )),
            _ => None,
        })
        .collect::<Vec<_>>();
    runs.sort();
    runs
}
fn tables(t: &mut Checks) {
    let cells = table(
        &[100., 200.],
        vec![
            row(vec![cell(0, 1, vec![txt("a")]), cell(1, 1, vec![txt("b")])]),
            row(vec![cell(0, 2, vec![txt("wide")])]),
        ],
    );
    let p = one(&doc(vec![cells, txt("after")]));
    t.eq(
        10065,
        runs(&p),
        [
            (73, 77, "a"),
            (73, 177, "b"),
            (84, 77, "wide"),
            (95, 72, "after"),
        ]
        .map(|(top, left, s)| (top * POINT, left * POINT, s.to_owned())),
    );
    t.ok(
        10066,
        p.body()
            .iter()
            .filter(|i| matches!(i.op, Op::Rule(..)))
            .count()
            >= 7,
    );
    let border = Border {
        color: BLACK,
        width: 1.,
        ..Default::default()
    };
    t.ok(
        10067,
        border
            .stronger(Border {
                width: 2.,
                style: BorderStyle::Double,
                ..border
            })
            .style
            == BorderStyle::Double,
    );
    let header = Row {
        header: true,
        ..row(vec![
            plain(0, 1, vec![txt("H1")]),
            plain(1, 1, vec![txt("H2")]),
        ])
    };
    let mut rs = vec![header];
    rs.extend((1..=150).map(|k| {
        row(vec![
            plain(0, 1, vec![txt(format!("r{k}"))]),
            plain(1, 1, vec![txt("x")]),
        ])
    }));
    let big = doc(vec![table(&[100., 100.], rs)]);
    let ps = pages(&big);
    t.eq(
        10068,
        (
            ps.len(),
            ps.iter()
                .take(2)
                .map(|p| p.text().len())
                .collect::<Vec<_>>(),
        ),
        (3, vec![64, 64]),
    );
    t.ok(
        10069,
        !ps.is_empty()
            && ps.iter().all(|p| {
                p.text()
                    .first()
                    .is_some_and(|x| x.replace(' ', "") == "H1H2")
            }),
    );
    t.ok(
        10070,
        ps.get(1)
            .is_some_and(|p| p.start.row == 64 && p.start.cells == [0; 63]),
    );
    let tall = row(vec![
        cell(0, 1, (1..=100).map(|k| txt(k.to_string())).collect()),
        cell(1, 1, vec![txt("short")]),
    ]);
    let m = doc(vec![table(&[100., 100.], vec![tall])]);
    let ps = pages(&m);
    t.eq(
        10071,
        (
            ps.len(),
            ps.get(1)
                .map(|p| (p.start.row, p.start.cells[0], p.start.cells[1])),
        ),
        (2, Some((0, 64, 1))),
    );
    let cant = |n| {
        table(
            &[100.],
            vec![Row {
                cant_split: true,
                ..row(vec![cell(0, 1, fill("c", n))])
            }],
        )
    };
    t.eq(10072, counts(&after_filler(60, vec![cant(8)])), [60, 8]);
    t.eq(10073, counts(&doc(vec![cant(100)])), [64, 36]);
    let merged = table(
        &[100., 100.],
        vec![
            row(vec![
                Cell {
                    row_span: 2,
                    ..plain(0, 1, vec![txt("m1"), txt("m2"), txt("m3")])
                },
                plain(1, 1, vec![txt("a")]),
            ]),
            row(vec![
                Cell {
                    row_span: 0,
                    ..plain(0, 1, vec![])
                },
                plain(1, 1, vec![txt("b")]),
            ]),
        ],
    );
    let p = one(&doc(vec![merged, txt("after")]));
    t.eq(
        10074,
        p.lines().iter().find(|r| r.text == "after").map(|r| r.top),
        Some(102 * POINT),
    );
    let mut auto = table(
        &[50., 50.],
        vec![row(vec![
            cell(0, 1, vec![txt("abcdefghijklmnop")]),
            cell(1, 1, vec![txt("b")]),
        ])],
    );
    if let Block::Table(t) = &mut auto {
        t.auto = Some(Default::default());
    }
    let m = doc(vec![auto]);
    let Block::Table(tbl) = &m.blocks[0] else {
        unreachable!()
    };
    let edges = table::columns(tbl, 468.);
    t.eq(10075, grid(edges[1] - edges[0]), 90 * POINT);
    let mut flow = Flow::new(&m, Default::default(), FUEL, &|| false);
    flow.page(0).unwrap();
    // The measurement belongs to the immutable table in the parsed
    // environment and survives dropping the page's shaped rows.
    t.ok(
        10076,
        tbl.auto.as_ref().and_then(|m| m.get()).is_some() && m.blocks.get(1).is_none(),
    );
    let inner = table(&[50.], vec![row(vec![cell(0, 1, vec![txt("deep")])])]);
    let outer = table(
        &[200.],
        vec![row(vec![cell(0, 1, vec![txt("outer"), inner])])],
    );
    let mut text = first(&doc(vec![outer])).text();
    text.sort();
    t.eq(10077, text, ["deep", "outer"]);
    let turn = Row {
        exact: true,
        height: 60.,
        ..row(vec![Cell {
            rotate: -1,
            ..cell(0, 1, vec![txt("up")])
        }])
    };
    let p = one(&doc(vec![table(&[30.], vec![turn])]));
    t.ok(
        10078,
        p.body().iter().any(|i| {
            matches!(i.op, Op::Text(..)) && [i.m.0, i.m.1, i.m.2, i.m.3] == [0., -1., 1., 0.]
        }),
    );
}
fn memory(t: &mut Checks) {
    let s = "lorem ".repeat(40);
    let table = || {
        table(
            &[100.; 4],
            (0..25)
                .map(|_| row((0..4).map(|c| cell(c, 1, vec![txt(&s)])).collect()))
                .collect(),
        )
    };
    let m = doc((0..12).flat_map(|_| [table(), txt("between")]).collect());
    // The original retains the environment and starts, not painted pages.
    // Drop each yielded page here while retaining the real flow and all
    // resumable positions. Keep the model outside the measured interval.
    let ((flow, starts, done), bytes) = crate::original::allocation::measure(|| {
        let mut flow = Flow::new(&m, Default::default(), FUEL, &|| false);
        let mut starts = vec![];
        for i in 0..PAGES {
            starts.push(flow.cursor.clone());
            let (_, last) = flow.page(i).unwrap();
            if last {
                return (flow, starts, true);
            }
        }
        (flow, starts, false)
    });
    let total: f32 = flow
        .doc
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Table(t) => table::columns(t, 468.).last().copied(),
            _ => None,
        })
        .sum();
    t.eq(
        10124,
        (
            done,
            starts.len() > 1,
            total > 0.,
            bytes.net < 4 * 1024 * 1024,
        ),
        (true, true, true, true),
    );
    eprintln!(
        "Word table layout retained {} bytes for {} page starts",
        bytes.net,
        starts.len()
    );
    std::hint::black_box((flow, starts));
}

fn word_doc(body: &str, extras: &[(&str, &str)]) -> Model {
    let body = super::super::original_xml_ns::document(body);
    let styles = "<w:styles><w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val='20'/></w:rPr></w:rPrDefault></w:docDefaults></w:styles>";
    let mut files = vec![
        ("word/document.xml", body.as_str()),
        ("word/styles.xml", styles),
    ];
    files.extend_from_slice(extras);
    let bytes = crate::formats::zip::original_archive::package(&files);
    let pkg = package::Package::read(std::io::Cursor::new(bytes), &|| false).unwrap();
    parse::document(&pkg, &|_, _, _| Some(fixed()), &|| false).unwrap()
}
fn with_notes(body: &str, notes: &str, end: bool, restart: &str) -> Model {
    let name = if end { "endnote" } else { "footnote" };
    let settings = format!(
        "<w:settings><w:{name}Pr><w:numFmt w:val='decimal'/><w:numRestart w:val='{restart}'/></w:{name}Pr></w:settings>"
    );
    let path = format!("word/{name}s.xml");
    let xml = format!("<w:{name}s>{notes}</w:{name}s>");
    let rels = format!(
        "<Relationships><Relationship Id='n' Type='{name}s' Target='{name}s.xml'/></Relationships>"
    );
    word_doc(
        body,
        &[
            ("word/settings.xml", &settings),
            ("word/_rels/document.xml.rels", &rels),
            (&path, &xml),
        ],
    )
}
fn marks(n: usize, each: bool) -> Model {
    let body: String = (1..=n)
        .map(|k| format!("<w:p><w:r><w:t>x</w:t><w:footnoteReference w:id='{k}'/></w:r></w:p>"))
        .collect();
    let notes: String = (1..=n)
        .map(|k| {
            format!("<w:footnote w:id='{k}'><w:p><w:r><w:t>note {k}</w:t></w:r></w:p></w:footnote>")
        })
        .collect();
    with_notes(
        &body,
        &notes,
        false,
        if each { "eachPage" } else { "continuous" },
    )
}
fn notes(t: &mut Checks) {
    let m = with_notes(
        "<w:p><w:r><w:t>ref</w:t><w:footnoteReference w:id='5'/></w:r></w:p><w:p><w:r><w:t>more</w:t></w:r></w:p>",
        "<w:footnote w:id='5'><w:p><w:r><w:footnoteRef/><w:t> the note</w:t></w:r></w:p></w:footnote>",
        false,
        "continuous",
    );
    let p = one(&m);
    let ns = rows(p.notes());
    t.ok(
        10079,
        p.text().first().is_some_and(|s| s == "ref1") && line_text(p.notes()) == ["1 the note"],
    );
    t.eq(
        10080,
        (
            ns.iter().map(|r| r.top).collect::<Vec<_>>(),
            p.notes().iter().any(|x| matches!(x.op, Op::Rule(..))),
        ),
        (vec![710 * POINT], true),
    );
    let many = marks(80, false);
    let ps = pages(&many);
    let labels: Vec<_> = ps.iter().flat_map(Placed::text).collect();
    t.ok(
        10081,
        labels.starts_with(&["x1".into(), "x2".into(), "x3".into()])
            && labels.last().is_some_and(|s| s == "x80"),
    );
    let mut printed = ps
        .iter()
        .flat_map(|p| line_text(p.notes()))
        .collect::<Vec<_>>();
    let mut expected = (1..=80).map(|n| format!("note {n}")).collect::<Vec<_>>();
    printed.sort();
    expected.sort();
    t.eq(10082, printed, expected);
    t.ok(
        10083,
        !ps.is_empty()
            && ps.iter().all(|p| {
                let last = p.lines().iter().map(|r| r.bottom).max().unwrap_or(0);
                let first = rows(p.notes())
                    .iter()
                    .map(|r| r.top)
                    .min()
                    .unwrap_or(i64::MAX);
                last <= first
            }),
    );
    t.ok(
        10084,
        advances(&ps)
            && ps
                .iter()
                .rev()
                .skip(1)
                .map(|p| rows(p.notes()).len())
                .sum::<usize>()
                < 80,
    );
    let mut m = doc(vec![par(vec![text("r"), Inline::Note(1)])]);
    m.notes
        .insert(1, (1..=120).map(|k| txt(format!("line {k}"))).collect());
    let long = pages(&m);
    t.eq(
        10085,
        (
            long.get(1).is_some_and(|p| !p.notes().is_empty()),
            advances(&long),
            long.iter().map(|p| rows(p.notes()).len()).sum::<usize>(),
        ),
        (true, true, 120),
    );
    let ps = pages(&marks(80, true));
    t.eq(
        10086,
        ps.iter()
            .take(2)
            .filter_map(|p| p.text().into_iter().next())
            .collect::<Vec<_>>(),
        ["x1", "x1"],
    );
    let end = |s| {
        with_notes(
            "<w:p><w:r><w:t>e</w:t><w:endnoteReference w:id='9'/></w:r></w:p>",
            &format!("<w:endnote w:id='9'>{s}</w:endnote>"),
            true,
            "continuous",
        )
    };
    let en = end("<w:p><w:r><w:endnoteRef/><w:t> end</w:t></w:r></w:p>");
    t.eq(10087, one(&en).text(), ["e1", "1 end"]);
    let en = end(&"<w:p><w:r><w:t>en</w:t></w:r></w:p>".repeat(100));
    let ps = pages(&en);
    t.ok(
        10088,
        ps.len() == 2
            && en.endnotes.is_some_and(|start| ps[1].start.block > start)
            && ps[1].text().iter().all(|s| s == "en"),
    );
}
fn page_sections(t: &mut Checks) {
    let pair = |s| {
        sections(vec![
            (Section::default(), vec![txt("one")]),
            (s, vec![txt("two")]),
        ])
    };
    let start = |start| Section {
        start,
        ..Default::default()
    };
    let land = pages(&pair(Section {
        w: 792.,
        h: 612.,
        ..Default::default()
    }));
    t.eq(
        10089,
        land.iter()
            .map(|p| (p.start.section, p.page.width, p.page.height, p.start.within))
            .collect::<Vec<_>>(),
        [(0, 612., 792., 0), (1, 792., 612., 0)],
    );
    let odd = pages(&pair(start(Start::Odd)));
    t.eq(
        10090,
        odd.iter()
            .map(|p| {
                (
                    p.start.blank,
                    p.layers.number,
                    p.start.within == 0 && !p.start.blank,
                    p.start.section,
                )
            })
            .collect::<Vec<_>>(),
        [
            (false, 1, true, 0),
            (true, 2, false, 1),
            (false, 3, true, 1),
        ],
    );
    t.ok(10091, odd.get(1).is_some_and(|p| p.page.items.is_empty()));
    t.eq(10092, pages(&pair(start(Start::Even))).len(), 2);
    let wrong = pages(&pair(Section {
        number: Some(4),
        ..start(Start::Odd)
    }));
    t.eq(
        10093,
        wrong.iter().map(|p| p.layers.number).collect::<Vec<_>>(),
        [1, 4],
    );
    let continuous = || start(Start::Continuous);
    let cp = one(&sections(vec![
        (Section::default(), vec![txt("top")]),
        (continuous(), vec![txt("below")]),
    ]));
    t.ok(10094, cp.text() == ["top", "below"] && cp.page.section == 0);
    let cols = Section {
        start: Start::Continuous,
        separator: true,
        ..two_cols()
    };
    let p = one(&sections(vec![
        (Section::default(), vec![txt("top")]),
        (cols, (1..=20).map(|k| txt(k.to_string())).collect()),
        (continuous(), vec![txt("end")]),
    ]));
    let items = runs(&p);
    t.eq(
        10095,
        [72, 324].map(|x| items.iter().filter(|r| r.1 == x * POINT).count()),
        [12, 10],
    );
    t.eq(
        10096,
        items.iter().find(|r| r.2 == "end").map(|r| r.0),
        Some(182 * POINT),
    );
    t.ok(
        10097,
        p.body()
            .iter()
            .any(|i| matches!(i.op,Op::Rule(a,b,_) if a.x==b.x)),
    );
    let m = sections(
        (0..6)
            .map(|_| (start(Start::Odd), vec![txt("s")]))
            .collect(),
    );
    let ps = pages(&m);
    t.ok(
        10098,
        advances(&ps) && ps.iter().all(|p| p.start.blank || p.layers.number % 2 == 1),
    );
}

fn floating(wrap: Wrap) -> Object {
    Object {
        graphic: Graphic::Placeholder,
        w: 100.,
        h: 50.,
        boxes: vec![],
        descent: 0.,
        rotate: 0.,
        float: Some(Float {
            wrap,
            distance: [0., 10., 0., 0.],
            vertical: Anchor {
                paragraph: true,
                ..Default::default()
            },
            ..Default::default()
        }),
    }
}
fn placed(o: Object) -> Inline {
    Inline::Object(Arc::new(o))
}
fn floated(wrap: Wrap) -> Block {
    par(vec![placed(floating(wrap)), text(words(120))])
}
fn boxes(items: &[Item]) -> Vec<[i64; 4]> {
    items
        .iter()
        .filter_map(|i| match &i.op {
            Op::Object(o) => Some([i.m.4, i.m.5, o.w, o.h].map(grid)),
            _ => None,
        })
        .collect()
}
fn wrapping(t: &mut Checks) {
    let sq = one(&doc(vec![floated(Wrap::Square)]));
    t.eq(
        10099,
        starts(&sq).into_iter().take(6).collect::<Vec<_>>(),
        points([182, 182, 182, 182, 182, 72]),
    );
    t.eq(10100, boxes(sq.body()), [points([72, 72, 100, 50])]);
    let tb = one(&doc(vec![floated(Wrap::TopBottom)]));
    t.eq(
        10101,
        tb.lines().first().map(|r| [r.top, r.x]),
        Some(points([122, 72])),
    );
    let nw = one(&doc(vec![floated(Wrap::None)]));
    let mut rear = floating(Wrap::None);
    rear.float.as_mut().unwrap().behind = true;
    let bh = one(&doc(vec![par(vec![placed(rear), text("x")])]));
    t.ok(
        10102,
        starts(&nw).first() == Some(&(72 * POINT))
            && boxes(&nw.page.items[nw.layers.footer.end..]).len() == 1
            && boxes(&bh.page.items[..bh.layers.header.start]).len() == 1,
    );
    let mut high = floating(Wrap::Square);
    high.float.as_mut().unwrap().vertical.paragraph = false;
    let above = one(&doc(vec![
        txt("one"),
        txt("two"),
        par(vec![placed(high), text("three")]),
    ]));
    t.eq(10103, starts(&above), points([182; 3]));
    let m = after_filler(62, vec![floated(Wrap::Square)]);
    let ps = pages(&m);
    t.ok(
        10104,
        ps.iter().map(|p| boxes(&p.page.items).len()).sum::<usize>() == 1
            && ps.last().is_some_and(|p| p.start.consumed > 0),
    );
    let mut far = floating(Wrap::None);
    far.float.as_mut().unwrap().horizontal = Anchor {
        absolute: true,
        offset: 5000.,
        ..Default::default()
    };
    let Block::Para(p) = par(vec![placed(far)]) else {
        unreachable!()
    };
    let items = floats(
        &p,
        &Section {
            w: 600.,
            h: 800.,
            ..Default::default()
        },
        72.,
        456.,
        0.,
        0,
    );
    let items: Vec<_> = items.into_iter().map(|x| x.0).collect();
    t.eq(10105, boxes(&items), [points([500, 0, 100, 50])]);
}
fn paint_page(p: &Placed, total: Option<usize>) -> Scene {
    paint::scene(
        &p.page,
        total.map(|n| (n, n)),
        &|_, _, _| None,
        &|| false,
        None,
    )
    .unwrap()
}
fn paper(scene: &Scene) -> &[crate::vector::Node] {
    if let [n] = scene.nodes.as_ref()
        && let crate::vector::Kind::Group(g) = &n.op
    {
        &g.children
    } else {
        &scene.nodes
    }
}
fn selection(scene: &Scene) -> String {
    scene.glyphs.iter().map(|g| g.text.as_ref()).collect()
}
fn text_box(w: i32, h: i32, inner: &str, wrap: bool) -> Model {
    let w = w * 12700;
    let h = h * 12700;
    let wrapping = if wrap { "square" } else { "none" };
    let body=format!("<w:p><w:r><w:drawing><wp:inline><wp:extent cx='{w}' cy='{h}'/><wpg:wgp>
    <wps:wsp><wps:spPr><a:xfrm><a:off x='127000' y='63500'/><a:ext cx='{}' cy='{}'/></a:xfrm></wps:spPr>
    <wps:txbx><w:txbxContent>{inner}</w:txbxContent></wps:txbx>
    <wps:bodyPr lIns='0' rIns='0' tIns='0' bIns='0' wrap='{wrapping}'/></wps:wsp>
    </wpg:wgp></wp:inline></w:drawing></w:r></w:p>",w-254000,h-127000);
    word_doc(&body, &[])
}
fn painted(t: &mut Checks) {
    let m = doc(vec![
        txt(words(40)),
        par(vec![text("n "), field(FieldKind::Pages, "")]),
    ]);
    let p = first(&m);
    let sc = paint_page(&p, Some(12));
    let glyphs = selection(&sc);
    t.ok(
        10106,
        sc.width == 612.
            && sc.height == 792.
            && paper(&sc)
                .first()
                .is_some_and(|n| matches!(n.op, crate::vector::Kind::Fill(..))),
    );
    t.eq(10107, &glyphs, &(p.text().concat() + "12"));
    t.ok(
        10108,
        sc.glyphs.iter().map(|g| g.baseline).is_sorted()
            && sc
                .glyphs
                .iter()
                .all(|g| g.bounds.w >= 0. && g.bounds.h >= 0.),
    );
    t.ok(
        10109,
        glyphs.ends_with("12") && selection(&paint_page(&p, None)).ends_with('…'),
    );
    let b = text_box(
        200,
        50,
        "<w:p><w:r><w:t>boxed words</w:t></w:r></w:p>",
        true,
    );
    let sc = paint_page(&first(&b), None);
    t.eq(
        10110,
        (
            selection(&sc),
            sc.glyphs.first().map(|g| (grid(g.bounds.x), g.direction())),
        ),
        ("boxed words".into(), Some((82 * POINT, 0))),
    );
    let bytes: Arc<[u8]> = Arc::from(&b"word/media/a.png"[..]);
    let image = Object {
        graphic: Graphic::Image {
            data: bytes.clone(),
            svg: false,
            crop: [0.; 4],
            opacity: 1.,
        },
        float: None,
        w: 50.,
        h: 40.,
        ..floating(Wrap::None)
    };
    let p = first(&doc(vec![par(vec![placed(image)])]));
    let sc = paint_page(&p, None);
    t.eq(
        10111,
        (paper(&sc).len() > 1, !sc.warnings.is_empty()),
        (true, true),
    );
    t.ok(10112,boxes(p.body()) .len()==1&&p.body().iter().any(|i|matches!(&i.op,Op::Object(o)
        if o.w==50.&&o.h==40.&&matches!(&o.graphic,Graphic::Image{data,..} if Arc::ptr_eq(data,&bytes)))));
}

fn review(t: &mut Checks) {
    let mut refs = vec![];
    for k in 1..=2000 {
        refs.extend([text("x"), Inline::Note(k)])
    }
    let tiny = ParagraphStyle {
        run: Format {
            size: 2.,
            ..format()
        },
        ..style()
    };
    let mut queue = doc(vec![para(tiny, refs)]);
    // Negative note tags are inert endnote markers. Include one at the
    // beginning of each note to distinguish the otherwise identical
    // stories after layout, without occupying any extra space.
    for k in 1..=2000 {
        let mut units = if k == 1 {
            fill("first", 200)
        } else {
            vec![txt("n1"), txt("n2"), txt("n3")]
        };
        if let Block::Para(p) = &mut units[0] {
            p.runs.insert(
                0,
                Run {
                    content: Inline::Note(-k),
                    font: p.mark.clone(),
                },
            );
        }
        queue.notes.insert(k, units);
    }
    let ps = typeset(&queue, Default::default(), 0, LINES, 3);
    let mut waiting = vec![];
    let mut pending = vec![];
    let mut warned = false;
    for p in &ps {
        pending.push(waiting.clone());
        for item in p.body() {
            if let Op::Note(id) = item.op {
                waiting.push(id)
            }
        }
        for item in p.notes() {
            if let Op::Note(tag) = item.op {
                waiting.retain(|&k| k != -tag)
            }
        }
        warned |= paint_page(p, None)
            .warnings
            .iter()
            .chain(queue.warnings.iter())
            .any(|s| s.contains("too many footnotes"));
    }
    t.eq(
        10113,
        (
            pending.len(),
            pending.iter().map(Vec::len).max(),
            pending.iter().all(|q| q.is_sorted()),
            warned,
        ),
        (3, Some(1024), true, true),
    );
    t.ok(
        10114,
        match &pending[..] {
            [_, a, b] => b.first().is_none_or(|h| {
                a.iter()
                    .position(|k| k == h)
                    .is_some_and(|i| b.starts_with(&a[i..]))
            }),
            _ => false,
        },
    );

    let mut body = String::new();
    let mut foot = String::new();
    for i in 1..=90 {
        let prop = if i == 2 {
            "<w:pPr><w:sectPr/></w:pPr>"
        } else {
            ""
        };
        body +=
            &format!("<w:p>{prop}<w:r><w:t>r</w:t><w:footnoteReference w:id='{i}'/></w:r></w:p>");
        foot += &format!("<w:footnote w:id='{i}'><w:p><w:r><w:t>n</w:t></w:r></w:p></w:footnote>");
    }
    body += "<w:sectPr><w:type w:val='continuous'/><w:footnotePr><w:numRestart w:val='eachSect'/></w:footnotePr></w:sectPr>";
    let m = with_notes(&body, &foot, false, "continuous");
    let marks: Vec<_> = pages(&m).iter().flat_map(Placed::text).collect();
    t.eq(
        10115,
        (
            marks.len(),
            marks.get(..3),
            marks.get(70).map(String::as_str),
        ),
        (
            90,
            Some(["r1".to_owned(), "r2".into(), "r1".into()].as_slice()),
            Some("r69"),
        ),
    );
    let big = Object {
        w: 300.,
        h: 300.,
        float: Some(Float {
            wrap: Wrap::TopBottom,
            ..Default::default()
        }),
        ..floating(Wrap::None)
    };
    let ps = pages(&after_filler(
        60,
        vec![par(vec![placed(big), text("anchor")])],
    ));
    t.ok(
        10116,
        matches!(&ps[..],[a,b,..] if a.lines().first().is_some_and(|r|r.top==72*POINT)
        &&boxes(&a.page.items).is_empty()&&!boxes(&b.page.items).is_empty()),
    );
    let add = word_doc(
        "<w:p><w:pPr><w:spacing w:after='120'/></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:spacing w:before='80'/></w:pPr><w:r><w:t>two</w:t></w:r></w:p>",
        &[(
            "word/settings.xml",
            "<w:settings><w:compat><w:doNotUseHTMLParagraphAutoSpacing/></w:compat></w:settings>",
        )],
    );
    t.eq(10117, baselines(&one(&add)), points([80, 100]));
    let old = word_doc(
        &format!(
            "<w:p><w:pPr><w:jc w:val='both'/></w:pPr><w:r><w:t>{}</w:t></w:r></w:p>",
            words(19)
        ),
        &[(
            "word/settings.xml",
            "<w:settings><w:compat><w:compatSetting w:name='compatibilityMode' w:val='14'/></w:compat></w:settings>",
        )],
    );
    t.eq(10118, word_counts(&one(&old)), [18, 1]);
    let mut merged = vec![row(vec![Cell {
        row_span: 40,
        ..plain(0, 1, (1..=120).map(|n| txt(n.to_string())).collect())
    }])];
    merged.extend((2..=40).map(|_| {
        row(vec![Cell {
            row_span: 0,
            ..plain(0, 1, vec![])
        }])
    }));
    let m = doc(vec![table(&[100.], merged), txt("after")]);
    let ps = pages(&m);
    t.ok(
        10119,
        !ps.is_empty()
            && ps.iter().map(|p| p.page.line).is_sorted()
            && ps.iter().rev().skip(1).all(|p| p.page.line < 120),
    );
    let long = doc(vec![txt(format!("a{} b", "\u{301}".repeat(9000)))]);
    let pieces = glyph_rows(&long);
    t.ok(
        10120,
        !pieces.is_empty() && pieces.iter().flatten().all(|s| !s.starts_with('\u{301}')),
    );
    let para = |s: &str| format!("<w:p><w:r><w:t>{s}</w:t></w:r></w:p>");
    let box_text = |width, s: &str, wrap| {
        let m = text_box(width + 20, 3168, s, wrap);
        let content = super::super::original_word_model::objects(&m)
            .into_iter()
            .flat_map(|o| line_text(&o.boxes))
            .collect::<Vec<_>>();
        (content, m.warnings)
    };
    let (text, warnings) = box_text(100, &(para(&"abcd ".repeat(3000)) + &para("next")), false);
    t.eq(
        10121,
        (
            text.len(),
            text.first()
                .is_some_and(|s| (901..=1000).contains(&s.len())),
            text.last().is_some_and(|s| s == "next"),
            warnings
                .iter()
                .any(|s| s.contains("a text box line too long to show whole was cut")),
        ),
        (2, true, true, true),
    );
    let (text, warnings) = box_text(400, &para(&words(100)).repeat(200), true);
    let total = text.iter().map(String::len).sum::<usize>();
    t.eq(
        10122,
        (
            (15001..=20000).contains(&total),
            warnings
                .iter()
                .any(|s| s.contains("a text box with too much text was cut")),
        ),
        (true, true),
    );
    let y = |(even, side)| {
        let mut s = String::new();
        if even {
            s += "<w:p><w:r><w:br w:type='page'/></w:r></w:p>";
        }
        s += &format!(
            "<w:p><w:r><w:drawing><wp:anchor><wp:positionV relativeFrom='page'><wp:align>{side}</wp:align></wp:positionV><wp:extent cx='1270000' cy='635000'/></wp:anchor></w:drawing></w:r></w:p><w:sectPr><w:pgSz w:w='12000' w:h='16000'/></w:sectPr>"
        );
        let pages = pages(&word_doc(&s, &[]));
        pages
            .last()
            .and_then(|p| boxes(&p.page.items).first().map(|r| r[1]))
    };
    t.eq(
        10123,
        [
            (false, "outside"),
            (true, "outside"),
            (false, "inside"),
            (true, "inside"),
        ]
        .map(y),
        points([750, 0, 0, 750]).map(Some),
    );
}
fn missing(t: &mut Checks) {
    if super::super::original_word_shape::absent(10125) {
        return;
    }
    let data =
        std::fs::read("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf").unwrap();
    let face = Arc::new(Face::parse(data.into(), 0).unwrap());
    let paint = |s: &str| {
        let f = Arc::new(Font {
            face: face.clone(),
            fmt: format(),
        });
        let p = Block::Para(Box::new(Paragraph {
            style: Arc::new(style()),
            mark: f.clone(),
            line: 0,
            runs: vec![Run {
                font: f,
                content: text(s),
            }],
        }));
        let p = first(&doc(vec![p]));
        (p.text().concat(), paint_page(&p, None))
    };
    let (text, m) = paint("a中 b");
    let (_, ok) = paint("ab");
    let ink = paper(&m)
        .iter()
        .filter(|n| n.glyph.is_some() && n.bounds().is_some())
        .count();
    let note = "some characters have no glyph in an installed font";
    let says = |s: &Scene| s.warnings.iter().any(|n| n == note);
    t.eq(
        10125,
        (
            m.glyphs.len(),
            ink,
            says(&m),
            says(&ok),
            selection(&m),
            text,
        ),
        (4, 3, true, false, "a中 b".into(), "a中 b".into()),
    );
    t.ok(
        10126,
        m.glyphs.len() >= 3 && m.glyphs[2].bounds.x - m.glyphs[1].bounds.x >= 5.49,
    );
}

fn random_doc(seed: u64) -> Model {
    // DocLayoutSpec.randomDoc uses a 31-bit linear congruential sequence.
    let r: Vec<_> = std::iter::successors(Some(seed * 7919 + 1), |&n| {
        Some((n * 1103515245 + 12345) % 2147483648)
    })
    .take(55)
    .map(|v| v as usize)
    .collect();
    let mut section = Section::default();
    if r[2].is_multiple_of(3) {
        section.cols = vec![(220., 28.), (220., 0.)]
    }
    let blocks = (0..5 + r[1] % 40)
        .map(|k| {
            let v = r[10 + k];
            match v % 7 {
                0 => table(
                    &[100., 150.],
                    (0..1 + v % 20)
                        .map(|_| {
                            row(vec![
                                cell(0, 1, vec![txt(words(v % 30))]),
                                cell(1, 1, vec![txt("c")]),
                            ])
                        })
                        .collect(),
                ),
                1 => par(vec![
                    text("br"),
                    Inline::Break(if v.is_multiple_of(2) {
                        Break::Page
                    } else {
                        Break::Column
                    }),
                    text(words(v % 50)),
                ]),
                2 => para(
                    ParagraphStyle {
                        keep_next: true,
                        before: (v % 20) as f32,
                        ..style()
                    },
                    vec![text(words(v % 10))],
                ),
                3 => para(
                    ParagraphStyle {
                        keep: true,
                        leading: Leading::Auto((120 + v % 400) as i32),
                        ..style()
                    },
                    vec![text(words(v % 400))],
                ),
                4 => para(
                    ParagraphStyle {
                        align: Align::Justify,
                        indent: [(v % 100) as f32, 0., 0.],
                        ..style()
                    },
                    vec![text(words(v % 200)), Inline::Tab(None), text("t")],
                ),
                5 => para(
                    ParagraphStyle {
                        new_page: v % 2 == 1,
                        ..style()
                    },
                    vec![text(words(1 + v % 80))],
                ),
                _ => txt(words(v % 120)),
            }
        })
        .collect();
    within(section, blocks)
}
fn equal_pages(a: &Page, b: &Page) -> bool {
    let band = |role: &TextRole| match role {
        TextRole::Body(b) => Some((b.baseline, b.height, b.adjusted)),
        _ => None,
    };
    a.width == b.width
        && a.height == b.height
        && a.line == b.line
        && a.section == b.section
        && a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|(a, b)| {
            a.m == b.m
                && match (&a.op, &b.op) {
                    (Op::Text(f, g, r), Op::Text(h, k, s)) => {
                        Arc::ptr_eq(f, h) && g == k && band(r) == band(s)
                    }
                    (Op::Fill(r, c), Op::Fill(s, d)) => r == s && c == d,
                    (Op::Rule(a, b, c), Op::Rule(x, y, z)) => a == x && b == y && c == z,
                    _ => false,
                }
        })
}
fn progress_probe(m: Model) -> [bool; 3] {
    let ps = typeset(&m, Default::default(), 0, LINES, 400);
    let mut result = [ps.len() < 400 && advances(&ps), true, true];
    // Render from a fresh flow so a hit in the previous page's line
    // cache cannot stand in for the checkpoint's actual resume state.
    for (i, p) in ps.iter().take(30).enumerate() {
        let mut cold = Flow::new(&m, p.start.clone(), FUEL, &|| false);
        let Ok((page, last)) = cold.page(i) else {
            result[2] = false;
            continue;
        };
        if i < 3 {
            let mut repeat = Flow::new(&m, p.start.clone(), FUEL, &|| false);
            result[1] &= repeat.page(i).is_ok_and(|(q, _)| equal_pages(&page, &q));
        }
        if let Some(next) = ps.get(i + 1) {
            result[2] &= !last && cold.cursor == next.start
        }
    }
    result
}
fn fuzz(t: &mut Checks) {
    let bad: Vec<_> = (1..=40)
        .filter_map(|seed| {
            let r = progress_probe(random_doc(seed));
            (r != [true; 3]).then_some((seed, r))
        })
        .collect();
    t.eq(10127, bad, Vec::<(u64, [bool; 3])>::new());
    let exact = || {
        para(
            ParagraphStyle {
                leading: Leading::Exact(pt(1)),
                ..style()
            },
            vec![text("x")],
        )
    };
    let inner = table(&[90.], vec![row(vec![cell(0, 1, fill("n", 200))])]);
    let hostile = [
        doc((0..3000).map(|_| exact()).collect()),
        doc(fill(&"y".repeat(2000), 5)),
        doc(vec![table(
            &[1.],
            (0..50).map(|_| row(vec![cell(0, 1, vec![])])).collect(),
        )]),
        doc(vec![par((0..50).map(|_| br()).collect())]),
        within(
            Section {
                cols: vec![(10., 0.); 45],
                ..Default::default()
            },
            vec![txt(words(300))],
        ),
        doc(vec![table(
            &[100.],
            vec![row(vec![cell(0, 1, vec![inner])])],
        )]),
    ];
    t.eq(10128, hostile.map(progress_probe), [[true; 3]; 6]);
}
