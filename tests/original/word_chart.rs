//! DocxChartSpec. Use original cached XML or encode the hand-built
//! series as literal data. Observe the real plot and axis layout before
//! clipping and command batching discard series and category identities.
use super::super::{
    original_word_art::{finite, inside, xml},
    original_word_model, original_word_parse,
    package::Package,
};
use super::*;
use crate::{
    formats::zip::{Archive, original_archive::package},
    original::Checks,
};
use std::{collections::HashSet, io::Cursor};

pub(super) struct Axis {
    pub(super) lo: f64,
    pub(super) hi: f64,
    pub(super) ticks: Vec<f32>,
    pub(super) minor: usize,
    pub(super) category: [usize; 2],
    pub(super) reversed: bool,
    pub(super) on_ticks: bool,
    pub(super) cross: Option<f64>,
}
impl Axis {
    fn bounded(&self) -> bool {
        self.ticks.len() <= 200 && self.minor <= 200 && self.category.iter().all(|&n| n <= 200)
    }
}
#[derive(Default)]
pub(super) struct Trace {
    plots: usize,
    series: Vec<String>,
    colors: Vec<Pixel>,
    categories: Vec<String>,
    dpt: usize,
    markers: Vec<marks::Symbol>,
    smooth: Vec<bool>,
    labels: Vec<Rect>,
    formats: Vec<(String, String)>,
    axis_ids: HashSet<u32>,
    pub(super) axes: Vec<Axis>,
    pub(super) slices: Vec<(f32, f32, f64, f64)>,
    pub(super) bars: Vec<(usize, Rect)>,
    pub(super) points: Vec<Point>,
    pub(super) radii: Vec<f32>,
    pub(super) plot: Rect,
    pub(super) legend_box: Option<Rect>,
    legend: Vec<String>,
    title: Vec<String>,
}
fn label_text(l: &Label) -> String {
    l.glyphs.iter().map(|g| g.ch).collect()
}
impl Trace {
    pub(super) fn read(&mut self, plots: &[Plot]) {
        self.plots = plots.len();
        for p in plots {
            if let Some(ids) = p.axes {
                self.axis_ids.extend(ids)
            }
            self.categories.extend(p.categories.iter().take(2).cloned());
            for s in &p.data {
                self.dpt += s.special.len();
                self.series.push(s.name.clone());
                self.colors.push(s.color);
                self.markers.push(s.marker.symbol);
                self.smooth.push(s.smooth);
                if let Some(options) = &s.labels {
                    let (code, separator) = options.options();
                    self.formats.push((code.into(), separator.into()));
                }
            }
        }
    }
    pub(super) fn chrome(&mut self, labels: &[Label], title_end: usize) {
        self.title
            .extend(labels[..title_end].iter().map(label_text));
        self.legend
            .extend(labels[title_end..].iter().map(label_text));
    }
    pub(super) fn label(&mut self, l: &Label) {
        let w = l.glyphs.iter().map(lines::Glyph::width).sum();
        let [a, d, _] = l.font.metrics();
        self.labels.push(Rect::new(0., -a, w, a + d).map(l.origin));
    }
    fn inside(&self, n: usize) -> bool {
        self.labels.len() == n && self.labels.iter().all(|&l| inside(l, self.plot))
    }
}
fn valid(c: &Chart) -> bool {
    (!c.nodes.is_empty() || !c.labels.is_empty())
        && finite(&c.nodes)
        && c.labels.iter().all(|l| {
            l.origin.valid()
                && l.font.fmt.size.is_finite()
                && l.glyphs.iter().all(|g| g.width().is_finite())
        })
}
fn object(w: f32, h: f32) -> Object {
    Object {
        w,
        h,
        rotate: 0.,
        descent: 0.,
        float: None,
        boxes: vec![],
        graphic: Graphic::Placeholder,
    }
}
fn draw(raw: &str, w: f32, h: f32) -> Option<Arc<Chart>> {
    let mut sheet = Sheet::new(&Package::default(), None, &|_, _, _| None);
    let root = node::tree(raw)?;
    let mut o = object(w, h);
    if render(&mut o, &root, &mut sheet)
        && let Graphic::Chart(c) = o.graphic
    {
        Some(c)
    } else {
        None
    }
}
fn sample(id: usize, index: usize) -> Arc<Chart> {
    let (w, h) = match id {
        10209..=10217 => (400., 260.),
        10226..=10231 => (300., 200.),
        _ => (360., 240.),
    };
    draw(xml(id, index), w, h).unwrap_or_else(|| panic!("missing chart {id}.{index}"))
}
fn chart(id: usize) -> Arc<Chart> {
    sample(id, 0)
}
// Warnings can come from either the document reader or the final page
// painter. Run a real package and capture both, including placeholders.
struct Display {
    notes: Vec<String>,
    warnings: Vec<String>,
    chart: bool,
    finite: bool,
    ink: bool,
}
impl Display {
    fn says(&self, word: &str) -> bool {
        self.notes
            .iter()
            .chain(&self.warnings)
            .any(|s| s.contains(word))
    }
}
fn page(raw: &str, w: usize, h: usize) -> Display {
    let doc = format!(
        "<w:document><w:body><w:p><w:r><w:drawing><wp:inline><wp:extent cx='{}' cy='{}'/><a:graphic><a:graphicData><c:chart r:id='id'/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>",
        w * 12700,
        h * 12700
    );
    let rel = "<Relationships><Relationship Id='id' Type='chart' Target='charts/chart1.xml'/></Relationships>";
    let zip = package(&[
        ("word/document.xml", &doc),
        ("word/_rels/document.xml.rels", rel),
        ("word/charts/chart1.xml", raw),
    ]);
    let pkg = Package::read(Cursor::new(zip), &|| false).unwrap();
    let m = original_word_model::resolve(&pkg).0;
    let chart = original_word_model::objects(&m)
        .iter()
        .any(|o| matches!(o.graphic, Graphic::Chart(_)));
    let mut flow = layout::Flow::new(&m, Default::default(), 48 << 20, &|| false);
    let p = flow.page(0).unwrap().0;
    let s = paint::scene(&p, None, &|_, _, _| None, &|| false, None).unwrap();
    let ink = s
        .nodes
        .iter()
        .any(|n| matches!(&n.op,Kind::Group(g) if g.children.len()>1));
    Display {
        notes: m.warnings,
        warnings: s.warnings,
        chart,
        finite: finite(&s.nodes),
        ink,
    }
}
pub(crate) fn run(t: &mut Checks) {
    types(t);
    geometry(t);
    formats(t);
    hostile(t);
    review(t);
    corpus(t);
}
fn types(t: &mut Checks) {
    let bar = chart(10192);
    let a = &bar.trace;
    t.ok(
        10192,
        !a.title.is_empty()
            && a.plots == 1
            && a.series.len() == 2
            && a.dpt == 1
            && a.legend_box.is_some()
            && valid(&bar),
    );
    t.eq(10193, &chart(10193).trace.title[..], ["Only Series"]);
    let gaps = [0, 1, 2].map(|i| {
        let g = sample(10194, i);
        (
            g.trace.points.len(),
            valid(&g),
            g.trace.smooth == [true],
            g.trace.markers == [marks::Symbol::Diamond],
        )
    });
    t.eq(10194, gaps, [3, 4, 3].map(|n| (n, true, true, true)));
    t.eq(
        10195,
        [0, 1, 2].map(|i| valid(&sample(10195, i))),
        [true; 3],
    );
    let dough = chart(10196);
    let slices = &dough.trace.slices;
    t.ok(
        10196,
        slices.len() == 3
            && slices
                .iter()
                .all(|(outer, inner, _, _)| *inner > 0. && (inner / outer - 0.6).abs() <= 0.5)
            && (slices[0].2.to_degrees() + 90. - 90.).abs() <= 1e-6
            && valid(&dough),
    );
    let scatter = chart(10197);
    let bubble = sample(10197, 1);
    let r = &bubble.trace.radii;
    t.ok(
        10197,
        scatter.trace.points.len() == 4
            && r.len() == 3
            && r[0] < r[1]
            && r[1] < r[2]
            && (r[1] / r[0] - 2.).abs() <= 0.05
            && (r[2] / r[0] - 3.).abs() <= 0.05
            && valid(&bubble),
    );
    t.eq(
        10198,
        [0, 1, 2].map(|i| {
            let c = sample(10198, i);
            (c.trace.points.len(), valid(&c))
        }),
        [(5, true); 3],
    );
    let combo = chart(10199);
    let p = &combo.trace;
    t.eq(
        10199,
        (
            p.plots,
            p.bars.len(),
            p.points.len(),
            p.axis_ids.len(),
            p.legend.len(),
            valid(&combo),
        ),
        (2, 3, 3, 3, 2, true),
    );
    let variants = [0, 1, 2, 3].map(|i| {
        let v = page(xml(10200, i), 360, 240);
        (
            v.chart,
            v.notes.iter().any(|s| s.contains("3D")),
            v.warnings.iter().any(|s| s.contains("3D")),
        )
    });
    t.eq(10200, variants, [(true, true, true); 4]);
    let unsupported = [(0, "surface"), (1, "stock")].map(|(i, label)| {
        let v = page(xml(10201, i), 360, 240);
        (v.says(label), v.ink, !v.warnings.is_empty())
    });
    t.eq(10201, unsupported, [(true, true, true); 2]);
    let picture = chart(10202);
    let info = page(xml(10202, 0), 200, 120);
    t.ok(
        10202,
        info.chart
            && info.says("picture fill")
            && !picture
                .nodes
                .iter()
                .any(|n| matches!(n.op, Kind::Image(..)))
            && !picture.labels.is_empty()
            && info.finite,
    );
    let many=(0..18).map(|i|format!("<c:ser><c:idx val='{i}'/><c:val><c:numLit><c:pt idx='0'><c:v>1</c:v></c:pt></c:numLit></c:val></c:ser>")).collect::<String>();
    let palette = draw(&wrap("barChart", &many), 360., 240.).unwrap();
    t.eq(
        10203,
        palette.trace.colors.iter().collect::<HashSet<_>>().len(),
        18,
    );
    t.eq(
        10204,
        &chart(10204).trace.categories[..],
        ["2025 Q1", "2025 Q2"],
    );
    let date = chart(10205);
    let a = &date.trace.axes;
    let points = &date.trace.points;
    t.ok(
        10205,
        a.iter()
            .any(|a| a.reversed && a.cross == Some(10.) && a.on_ticks)
            && points.len() == 3
            && points[1].y > points[0].y
            && valid(&date),
    );
    let neg = chart(10206);
    t.ok(
        10206,
        matches!(&neg.trace.bars[..],[(_,a),(_,b)] if (a.bottom()-b.y).abs()<1e-4&&a.h>0.&&b.h>0.),
    );
    let style = chart(10207);
    t.eq(
        10207,
        (
            style.trace.slices.len(),
            style.trace.labels.len(),
            style.trace.inside(3),
            valid(&style),
        ),
        (3, 3, true, true),
    );
    let log = chart(10208);
    t.eq(
        10208,
        (
            log.trace.points.len(),
            page(xml(10208, 1), 360, 240).says("logarithmic"),
            valid(&log),
        ),
        (0, true, true),
    );
}
fn wrap(kind: &str, data: &str) -> String {
    format!(
        "<c:chartSpace xmlns:c='http://schemas.openxmlformats.org/drawingml/2006/chart'><c:chart><c:plotArea><c:{kind}>{data}</c:{kind}></c:plotArea></c:chart></c:chartSpace>"
    )
}

fn geometry(t: &mut Checks) {
    let bar = chart(10209);
    let ratios = |sizes: Vec<f32>, want: &[f32]| {
        sizes.len() == want.len()
            && sizes[0] > 0.
            && sizes
                .iter()
                .zip(want)
                .all(|(s, w)| (s / sizes[0] - w).abs() <= 1e-4)
    };
    t.ok(
        10209,
        ratios(
            bar.trace.bars.iter().map(|(_, r)| r.h).collect(),
            &[1., 2., 4., 8.],
        ),
    );
    let horiz = chart(10210);
    t.ok(
        10210,
        ratios(
            horiz.trace.bars.iter().map(|(_, r)| r.w).collect(),
            &[1., 2., 3.],
        ),
    );
    let stack = chart(10211);
    let columns = |c: &Chart| {
        [0, 1].map(|i| {
            c.trace
                .bars
                .iter()
                .filter_map(|&(k, r)| (k == i).then_some(r))
                .collect::<Vec<_>>()
        })
    };
    let height = |bars: &[Rect]| bars.iter().map(|r| r.h).sum::<f32>();
    let [a, b] = columns(&stack);
    t.ok(
        10211,
        a.len() == 2
            && b.len() == 2
            && (a[0].y - a[1].bottom()).abs() <= 1e-3
            && (height(&a) / height(&b) - 1.5).abs() <= 1e-3,
    );
    let pct = chart(10212);
    let h = pct.trace.plot.h;
    t.ok(
        10212,
        h > 0.
            && columns(&pct)
                .iter()
                .all(|col| (height(col) - h).abs() <= 1e-3),
    );
    let pie = chart(10213);
    let sweeps = angles(&pie);
    let close = sweeps.len() == 4
        && (sweeps.iter().sum::<f64>() - 360.).abs() <= 1e-6
        && sweeps
            .iter()
            .zip([36., 72., 108., 144.])
            .all(|(s, w)| (s - w).abs() <= 1e-6);
    t.eq(10213, (!close).then_some(sweeps), None);
    let neg = chart(10214);
    t.ok(10214,matches!(&neg.trace.axes[..],[a] if a.lo<= -37.5&&a.hi>=142.8&&!a.ticks.is_empty()&&a.ticks.len()<=200&&a.ticks.windows(2).all(|p|p[0]<p[1])));
    let leg = chart(10215);
    t.eq(
        10215,
        (leg.trace.series.len(), &leg.trace.legend[..]),
        (3, &["Alpha".to_owned(), "Gamma".to_owned()][..]),
    );
    t.eq(
        10216,
        (
            leg.trace.labels.len(),
            leg.trace.inside(6),
            pie.trace.labels.len(),
            pie.trace.inside(4),
        ),
        (6, true, 4, true),
    );
    let frame = Rect::new(0., 0., 400., 260.);
    t.eq(
        10217,
        [0, 1, 2, 3, 4].map(|i| {
            let c = sample(10217, i);
            c.trace.legend_box.is_some_and(|r| inside(r, frame)) && inside(c.trace.plot, frame)
        }),
        [true; 5],
    );
}
fn angles(c: &Chart) -> Vec<f64> {
    c.trace.slices.iter().map(|s| s.3.to_degrees()).collect()
}
fn formats(t: &mut Checks) {
    use labels::format_number as f;
    t.eq(
        10218,
        [42., 0., 3.25, -12.5].map(|v| f("General", v)),
        ["42", "0", "3.25", "-12.5"],
    );
    t.eq(
        10219,
        [f("0.00", 3.5), f("0.0", 12.34), f("0.000", 0.)],
        ["3.50", "12.3", "0.000"],
    );
    t.eq(
        10220,
        [f("0%", 0.25), f("0.0%", 0.1234), f("0.00%", 1.)],
        ["25%", "12.3%", "100.00%"],
    );
    t.eq(
        10221,
        [
            f("$#,##0.00", 1234.5),
            f("$#,##0.00", -1234.5),
            f("#,##0", 1234567.),
            f("[$€-407]#,##0.00", 9876.5),
        ],
        ["$1,234.50", "-$1,234.50", "1,234,567", "€9,876.50"],
    );
    t.eq(
        10222,
        [500., -500., 0.].map(|v| f(r##"$#,##0;($#,##0);"-""##, v)),
        ["$500", "($500)", "-"],
    );
    t.eq(10223, f("#,##0,\"K\"", 25000.), "25K");
    t.eq(
        10224,
        ["yyyy-mm-dd", "mmm yyyy", "dd/mm/yy", "mmmm d, yyyy"].map(|s| f(s, 45292.)),
        ["2024-01-01", "Jan 2024", "01/01/24", "January 1, 2024"],
    );
    t.eq(
        10225,
        [
            f("0.00", f64::NAN),
            f("General", f64::INFINITY),
            f("0%", f64::NEG_INFINITY),
        ],
        [""; 3],
    );
}
fn hostile(t: &mut Checks) {
    let sparse = chart(10226);
    t.eq(10226, (sparse.trace.bars.len(), valid(&sparse)), (2, true));
    let tiny = chart(10227);
    t.ok(
        10227,
        !tiny.trace.axes.is_empty() && tiny.trace.axes.iter().all(Axis::bounded) && valid(&tiny),
    );
    let log = chart(10228);
    t.eq(
        10228,
        (
            log.trace.points.len(),
            page(xml(10228, 0), 300, 200).says("logarithmic"),
            valid(&log),
        ),
        (1, true, true),
    );
    let empty = chart(10229);
    t.eq(
        10229,
        (
            empty.trace.slices.len(),
            page(xml(10229, 0), 300, 200).says("all-zero"),
            valid(&empty),
        ),
        (0, true, true),
    );
    let nonfinite = chart(10230);
    t.eq(
        10230,
        (nonfinite.trace.bars.len(), valid(&nonfinite)),
        (1, true),
    );
    let missing = draw(xml(10231, 0), 300., 200.);
    let wrong = page(xml(10231, 1), 300, 200);
    t.eq(
        10231,
        (
            missing.as_deref().is_none_or(valid),
            !wrong.chart,
            !wrong.notes.is_empty(),
            draw(xml(10192, 0), -10., 0.).is_none(),
        ),
        (true, true, true, true),
    );
}

// DocxChartSpec builds its large test plots directly as a ChartIR.
// Supply the same cached values, series names, category names and holes
// to the production plot reader. No live workbook is involved.
fn synthetic(kind: &str, group: &str, n: usize, count: usize, gaps: bool) -> String {
    use std::fmt::Write;
    let mut s = format!("<c:grouping val='{group}'/><c:gapWidth val='150'/><c:overlap val='0'/>");
    let cats = (0..count)
        .map(|i| format!("<c:pt idx='{i}'><c:v>C{i}</c:v></c:pt>"))
        .collect::<String>();
    for k in 0..n {
        write!(s,"<c:ser><c:idx val='{k}'/><c:order val='{k}'/><c:tx><c:v>S{k}</c:v></c:tx><c:marker><c:symbol val='none'/><c:size val='5'/></c:marker><c:cat><c:strLit>{cats}</c:strLit></c:cat><c:val><c:numLit>").unwrap();
        for i in 0..count {
            if gaps && k == 0 && matches!(i, 500 | 501) {
                continue;
            }
            write!(s, "<c:pt idx='{i}'><c:v>{}</c:v></c:pt>", 1 + (i + k) % 50).unwrap()
        }
        s += "</c:numLit></c:val></c:ser>";
    }
    wrap(kind, &s)
}
fn review(t: &mut Checks) {
    use labels::format_number as f;
    let long = chart(10232);
    let info = page(xml(10232, 0), 360, 240);
    t.eq(
        10232,
        (
            long.trace.formats.iter().all(|(fmt, _)| fmt == "General"),
            info.says("chart number format too long; using General"),
            valid(&long),
        ),
        (true, true, true),
    );
    let d = f(&format!("0.{}", "0".repeat(80)), 1.5);
    let sections = [1234., -56., 0.].map(|v| f("#,##0;(#,##0);\"zero\";@", v));
    t.eq(
        10233,
        (
            f(&"0".repeat(300), 42.),
            f(&";".repeat(300), 42.),
            f(&"0".repeat(80), 42.).len(),
            d.starts_with("1.5") && d.len() <= 32,
            sections,
            f(r#""a;b"0;"c\;d"0"#, 7.),
        ),
        (
            "42".into(),
            "42".into(),
            30,
            true,
            ["1,234", "(56)", "zero"].map(str::to_string),
            "a;b7".into(),
        ),
    );
    let moderate = [
        ("barChart", "clustered"),
        ("barChart", "stacked"),
        ("barChart", "percentStacked"),
        ("lineChart", "stacked"),
        ("lineChart", "percentStacked"),
        ("areaChart", "stacked"),
        ("radarChart", "standard"),
    ];
    let sizes = moderate.map(|(kind, group)| {
        draw(&synthetic(kind, group, 4, 150, false), 360., 240.).map(|c| {
            (
                if kind == "barChart" {
                    c.trace.bars.len()
                } else {
                    c.trace.points.len()
                },
                valid(&c),
            )
        })
    });
    t.eq(10234, sizes, [Some((600, true)); 7]);
    let dense = [
        ("lineChart", "standard"),
        ("lineChart", "stacked"),
        ("barChart", "clustered"),
        ("barChart", "stacked"),
        ("areaChart", "standard"),
        ("areaChart", "stacked"),
        ("radarChart", "standard"),
    ];
    t.eq(
        10235,
        dense.map(|(kind, group)| {
            draw(&synthetic(kind, group, 8, 2000, true), 360., 240.).is_some_and(|c| valid(&c))
        }),
        [true; 7],
    );
    let big = chart(10236);
    let a = &big.trace;
    let elt = node::tree(xml(10236, 0)).unwrap();
    let cuts = |v: &str, n| v.chars().count() == n && v.ends_with('…');
    let cats = elt
        .find("barChart")
        .unwrap()
        .all("ser")
        .map(|s| values(s.child("cat")))
        .collect::<Vec<_>>();
    let axis_title = big
        .labels
        .iter()
        .map(label_text)
        .filter(|s| cuts(s, 256))
        .count()
        >= 2;
    let info = page(xml(10236, 0), 360, 240);
    t.eq(
        10236,
        [
            a.title.first().is_some_and(|s| cuts(s, 256)),
            axis_title,
            a.series.len() == 2 && a.series.iter().all(|s| cuts(s, 256)),
            cats.len() == 2 && cats.iter().all(|c| c.first().is_some_and(|s| cuts(s, 256))),
            a.formats.first().is_some_and(|(_, sep)| cuts(sep, 32)),
            info.says("chart text truncated"),
            valid(&big),
        ],
        [true; 7],
    );
    let values = (1..=600)
        .map(|i| format!("<c:pt idx='{}'><c:v>{i}</c:v></c:pt>", i - 1))
        .collect::<String>();
    let labels = wrap(
        "barChart",
        &format!(
            "<c:barDir val='col'/><c:dLbls><c:showSerName/><c:showVal/><c:dLblPos val='outEnd'/><c:separator>, </c:separator></c:dLbls><c:ser><c:idx val='0'/><c:tx><c:v>{}</c:v></c:tx><c:val><c:numLit>{values}</c:numLit></c:val></c:ser>",
            "X".repeat(200)
        ),
    );
    let label = draw(&labels, 360., 240.).unwrap();
    let info = page(&labels, 360, 240);
    t.eq(
        10237,
        (
            label.trace.labels.len(),
            info.says("chart data labels truncated"),
            info.says("chart text budget exceeded"),
            label.glyph_count <= 16384,
            valid(&label),
        ),
        (500, true, true, true, true),
    );
    let info = page(xml(10238, 0), 360, 240);
    let missing = [
        "trendlines",
        "error bars",
        "data table",
        "up/down bars",
        "high-low lines",
        "drop lines",
        "series lines",
    ]
    .map(|word| format!("chart {word} not shown"));
    t.eq(
        10238,
        (
            info.chart,
            missing.iter().filter(|s| info.notes.contains(s)).count(),
            info.notes.iter().collect::<HashSet<_>>().len() == info.notes.len(),
            info.finite,
        ),
        (true, 7, true, true),
    );
    let ranges = [
        (true, false, 18., 58.),
        (false, false, 18., 58.),
        (true, false, -58., -18.),
        (true, false, 0., 100.),
        (false, false, 90., 100.),
        (true, true, 0., 1.),
    ];
    let scales = ranges.map(|(a, p, x, y)| axes::auto_scale(a, p, x, y));
    let expected = [
        (0., 70., 10.),
        (0., 70., 10.),
        (-70., 0., 10.),
        (0., 120., 20.),
        (88., 102., 2.),
        (0., 1., 0.2),
    ];
    t.ok(
        10239,
        scales
            .iter()
            .zip(expected)
            .all(|(&(lo, hi, step), (a, b, c))| {
                (lo - a).abs() <= 1e-6 && (hi - b).abs() <= 1e-6 && (step - c).abs() <= 1e-6
            }),
    );
}

fn corpus(t: &mut Checks) {
    let mut zip = original_word_parse::corpus::inputs();
    let mut load = |folder: &str, name: &str| {
        let bytes = zip.member(&format!("{folder}/{name}.docx")).unwrap();
        let mut doc = Archive::open(Cursor::new(bytes)).unwrap();
        let xml = doc.text("word/charts/chart1.xml").unwrap();
        draw(&xml, 360., 228.)
    };
    let scale = |t: &Trace| matches!(&t.axes[..],[a] if a.lo.abs()<=1e-6&&(a.hi-70.).abs()<=1e-6&&a.ticks.len()>=2&&((a.ticks[1]-a.ticks[0]) as f64*(a.hi-a.lo)-10.).abs()<=1e-6);
    let bar = load("fixtures", "t25_chart_bar").unwrap();
    let b = &bar.trace;
    t.eq(
        10240,
        (
            b.series.len(),
            b.bars.len(),
            b.legend.len(),
            scale(b),
            valid(&bar),
        ),
        (2, 8, 2, true, true),
    );
    let line = load("fixtures", "t25_chart_line").unwrap();
    let l = &line.trace;
    t.eq(
        10241,
        (
            l.series.len(),
            l.points.len(),
            !l.markers.contains(&marks::Symbol::None),
            scale(l),
            valid(&line),
        ),
        (2, 8, true, true, true),
    );
    let pie = load("fixtures", "t25_chart_pie").unwrap();
    let p = &pie.trace;
    t.eq(
        10242,
        (
            p.slices.len(),
            (angles(&pie).iter().sum::<f64>() - 360.).abs() <= 1e-6,
            p.inside(4),
            valid(&pie),
        ),
        (4, true, true, true),
    );
    for (id, name) in [
        (10243, "h_chart_log_nonpos"),
        (10244, "h_chart_majorunit_tiny"),
        (10245, "h_chart_pie_allzero"),
        (10246, "h_chart_ptcount_billion"),
    ] {
        let r = load("hostile", name);
        t.ok(
            id,
            r.is_some_and(|c| c.trace.axes.iter().all(Axis::bounded) && valid(&c)),
        );
    }
}
