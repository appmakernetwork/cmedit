//! DrawingML charts. Only literal data and points cached in the package
//! are eligible. Never resolve a workbook formula or an external link.
use super::{model::*, node::Element as E, style::Sheet, *};
use crate::vector::{Group, Kind, Matrix, Node, Path, Pixel, Point, Rect};
use std::f32::consts::{FRAC_PI_2, TAU};

mod axes;
mod date;
#[cfg(test)]
pub(super) use axes::TICKS;
mod labels;
pub(super) use labels::font as text_font;
mod marks;
mod plots;
use labels::{DataLabels, Text};
use marks::{Line, Marker, painted};

pub(super) const MAX_POINTS: usize = 10000;
const MAX_SERIES: usize = 64;
const MAX_TOTAL: usize = 32768;
const PALETTE: [Pixel; 6] = [
    [68, 114, 196, 255],
    [237, 125, 49, 255],
    [165, 165, 165, 255],
    [255, 192, 0, 255],
    [91, 155, 213, 255],
    [112, 173, 71, 255],
];

pub struct Label {
    pub after: usize,
    pub origin: Matrix,
    pub font: Arc<Font>,
    pub glyphs: Vec<lines::Glyph>,
}

#[derive(Default)]
pub struct Chart {
    #[cfg(test)]
    trace: original_word_chart::Trace,
    pub nodes: Vec<Node>,
    pub labels: Vec<Label>,
    glyph_count: usize,
    data_labels: usize,
    pub(super) warnings: Vec<&'static str>,
    plot_commands: usize,
    pub(super) points: usize,
}

impl Chart {
    pub fn commands(&self) -> usize {
        self.nodes.len() + self.plot_commands
    }

    // Only the data series are clipped here. Axis ticks need to extend
    // beyond the plot, and the page painter clips the complete object.
    fn clip_plot(&mut self, start: usize, r: Rect) {
        let children = self.nodes.split_off(start);
        if children.is_empty() {
            return;
        }
        self.plot_commands += children.len();
        self.nodes.push(Node::new(Kind::Group(Group {
            clip: Some(Arc::new([Node::fill(Path::rect(r), WHITE)])),
            children: children.into(),
            ..Default::default()
        })));
    }

    pub fn cost(&self) -> usize {
        fn paths(nodes: &[Node]) -> usize {
            nodes
                .iter()
                .map(|n| match &n.op {
                    Kind::Fill(p, ..) | Kind::Stroke(p, ..) => {
                        p.0.capacity() * size_of::<crate::vector::Verb>()
                    }
                    Kind::Group(g) => paths(&g.children),
                    _ => 0,
                })
                .sum()
        }
        paths(&self.nodes)
            + self.commands() * 256
            + self.labels.len() * 128
            + self.glyph_count * size_of::<lines::Glyph>()
    }

    fn warn(&mut self, note: &'static str) {
        if self.warnings.len() < 24 && !self.warnings.contains(&note) {
            self.warnings.push(note);
        }
    }
    fn put(&mut self, text: Text, at: Matrix) {
        self.label(text, at, false)
    }
    fn label(&mut self, text: Text, at: Matrix, data: bool) {
        if text.glyphs.is_empty() {
            return;
        }
        if data {
            self.data_labels += 1;
        }
        let label = Label {
            after: usize::MAX,
            font: text.font,
            glyphs: text.glyphs,
            origin: at,
        };
        // Layout has a 500 data-label cap independent of the renderer's
        // glyph ceiling. Keep only labels that actually fit the ink budget.
        #[cfg(test)]
        if data {
            self.trace.label(&label);
        }
        if self.labels.len() >= 512 || self.glyph_count + label.glyphs.len() > 16384 {
            self.warn("chart text budget exceeded");
            return;
        }
        self.glyph_count += label.glyphs.len();
        self.labels.push(label);
    }

    // Reserve the text budget in reading order but preserve the paint
    // order. For example, a radar series can cover part of a grid label.
    fn layer(&mut self, from: usize) {
        for label in &mut self.labels[from..] {
            label.after = label.after.min(self.nodes.len());
        }
    }

    fn background(&mut self, parent: &E<'_>, theme: &style::Theme, r: Rect, default: Pixel) {
        #[cfg(test)]
        match parent.name {
            "legend" => self.trace.legend_box = Some(r),
            "plotArea" => self.trace.plot = r,
            _ => (),
        }
        let props = parent.child("spPr");
        let color = props.and_then(|e| fill(e, theme)).unwrap_or(default);
        let edge = Line::read(props, theme, [191, 191, 191, 255]);
        painted(&mut self.nodes, Path::rect(r), color, edge.as_ref());
    }
}

fn bounded(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() && limit > 0 {
        result.pop();
        result.push('…');
    }
    result
}
fn accent(palette: &[Pixel; 6], index: usize) -> Pixel {
    let color = palette[index % 6];
    match (index / 6) % 6 {
        0 => color,
        1 => style::lightness(color, 0.6, 0.),
        2 => style::lightness(color, 0.6, 0.4),
        3 => style::lightness(color, 0.75, 0.),
        4 => style::lightness(color, 0.4, 0.6),
        _ => style::lightness(color, 0.5, 0.),
    }
}
fn fill(props: &E<'_>, theme: &style::Theme) -> Option<Pixel> {
    if props.child("noFill").is_some() {
        Some(EMPTY)
    } else {
        draw::solid(props, theme)
    }
}

fn inset(r: Rect, left: f32, top: f32, right: f32, bottom: f32) -> Rect {
    Rect::new(
        r.x + left,
        r.y + top,
        (r.w - left - right).max(1.),
        (r.h - top - bottom).max(1.),
    )
}

fn values(n: Option<&E<'_>>) -> Vec<String> {
    let Some(n) = n else { return vec![] };
    if let Some(cache) = n
        .child("multiLvlStrRef")
        .and_then(|r| r.child("multiLvlStrCache"))
    {
        // Levels are stored innermost first. Combine by point index in
        // display order, keeping only one extra level of strings live.
        let levels = cache.all("lvl").take(16).collect::<Vec<_>>();
        let mut combined = Vec::<String>::new();
        for level in levels.into_iter().rev() {
            let values = cache_points(level);
            combined.resize_with(combined.len().max(values.len()), String::new);
            for (dest, src) in combined.iter_mut().zip(values) {
                if src.is_empty() {
                    continue;
                }
                let room = 256usize.saturating_sub(dest.chars().count());
                if room == 0 {
                    continue;
                }
                let gap = usize::from(!dest.is_empty());
                if gap != 0 {
                    dest.push(' ')
                }
                dest.extend(src.chars().take(room - gap));
            }
        }
        return combined;
    }
    let src = ["numCache", "strCache", "numLit", "strLit", "lvl"]
        .iter()
        .find_map(|name| n.find(name))
        .unwrap_or(n);
    cache_points(src)
}
fn cache_points(src: &E<'_>) -> Vec<String> {
    // A cache may omit empty cells. Keep holes in ordinary sequences,
    // but never allocate by ptCount or by a distant point's index.
    let mut pairs: Vec<_> = src
        .all("pt")
        .take(MAX_POINTS)
        .enumerate()
        .map(|(i, pt)| {
            let idx = pt.int("idx").unwrap_or(i as i32);
            let value = pt
                .child("v")
                .map_or_else(String::new, |v| bounded(&v.text, 256));
            (idx, value)
        })
        .collect();
    let Some(max) = pairs.iter().map(|(i, _)| *i).max() else {
        return vec![];
    };
    if max < MAX_POINTS as i32
        && max <= 2 * pairs.len() as i32 + 64
        && pairs.iter().all(|(i, _)| *i >= 0)
    {
        let mut out = vec![String::new(); max as usize + 1];
        for (i, v) in pairs {
            out[i as usize] = v;
        }
        out
    } else {
        pairs.sort_by_key(|(i, _)| *i);
        pairs.into_iter().map(|(_, s)| s).collect()
    }
}

pub(super) fn number(s: &str) -> Option<f64> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && v.abs() < 1e20)
}
fn nums(n: Option<&E<'_>>) -> Vec<Option<f64>> {
    values(n).into_iter().map(|s| number(&s)).collect()
}

#[derive(Default)]
struct PointStyle {
    fill: Option<Pixel>,
    line: Option<Line>,
    explosion: Option<f32>,
}

struct Series {
    name: String,
    order: i32,
    color: Pixel,
    fill: Pixel,
    line: Option<Line>,
    marker: Marker,
    smooth: bool,
    values: Vec<Option<f64>>,
    xs: Vec<Option<f64>>,
    sizes: Vec<Option<f64>>,
    explicit_fill: bool,
    special: HashMap<usize, PointStyle>,
    explosion: f32,
    labels: Option<DataLabels>,
}

impl Series {
    fn shaded(&self, opacity: f32) -> Pixel {
        if self.explicit_fill {
            return self.fill;
        }
        let mut color = self.color;
        color[3] = (color[3] as f32 * opacity).round() as u8;
        color
    }
    fn point(&self, i: usize, vary: bool, palette: &[Pixel; 6]) -> Pixel {
        self.special
            .get(&i)
            .and_then(|p| p.fill)
            .unwrap_or(if vary { accent(palette, i) } else { self.fill })
    }
    fn outline(&self, i: usize) -> Option<&Line> {
        self.special
            .get(&i)
            .and_then(|p| p.line.as_ref())
            .or(self.line.as_ref())
    }
    fn offset(&self, i: usize) -> f32 {
        self.special
            .get(&i)
            .and_then(|p| p.explosion)
            .unwrap_or(self.explosion)
    }
}

fn series(
    n: &E<'_>,
    k: usize,
    plot: &E<'_>,
    sheet: &mut Sheet<'_>,
    font: &Arc<Font>,
    palette: &[Pixel; 6],
) -> Series {
    let idx = n.num("idx").unwrap_or(k as i32).unsigned_abs() as usize;
    let auto = accent(palette, idx);
    let theme = &sheet.theme;
    let mut special = HashMap::new();
    let explosion = |e: &E<'_>| e.num("explosion").map(|v| v.clamp(0, 400) as f32 * 0.01);
    for pt in n.all("dPt").take(MAX_POINTS) {
        if let Some(i) = pt.num("idx")
            && (0..MAX_POINTS as i32).contains(&i)
        {
            let props = pt.child("spPr");
            special.insert(
                i as usize,
                PointStyle {
                    fill: props.and_then(|p| fill(p, theme)),
                    line: Line::read(props, theme, auto),
                    explosion: explosion(pt),
                },
            );
        }
    }
    let name = n
        .child("tx")
        .and_then(|t| t.find("v"))
        .map_or_else(String::new, |t| bounded(&t.text, 256));
    let props = n.child("spPr");
    let line = Line::read(props, theme, auto);
    let pigment = props.and_then(|p| fill(p, theme));
    let color = pigment
        .filter(|c| c[3] != 0)
        .or_else(|| line.as_ref().map(|l| l.color).filter(|c| c[3] != 0))
        .unwrap_or(auto);
    let scatter = plot.get("scatterStyle");
    let auto_marker = plot.name == "scatterChart" && !matches!(scatter.as_ref(), "line" | "smooth")
        || plot.name == "radarChart" && plot.get("radarStyle") == "marker";
    let val = n.child("val").or_else(|| n.child("yVal"));
    Series {
        name,
        color,
        line,
        special,
        order: n.num("order").unwrap_or(k as i32),
        fill: pigment.unwrap_or(auto),
        explicit_fill: pigment.is_some(),
        explosion: explosion(n).unwrap_or(0.),
        marker: Marker::read(n, idx, auto_marker, theme, color),
        smooth: n
            .flag("smooth")
            .unwrap_or(matches!(scatter.as_ref(), "smooth" | "smoothMarker")),
        values: nums(val),
        xs: nums(n.child("xVal")),
        sizes: nums(n.child("bubbleSize")),
        labels: n
            .child("dLbls")
            .or_else(|| plot.child("dLbls"))
            .and_then(|e| DataLabels::read(e, val, font, sheet)),
    }
}

struct Plot<'a> {
    source: &'a E<'a>,
    axes: Option<[u32; 2]>,
    stacked: bool,
    percent: bool,
    totals: Vec<[f64; 2]>,
    data: Vec<Series>,
    categories: Vec<String>,
    palette: [Pixel; 6],
    n: usize,
    vary: bool,
    pie: bool,
    line: bool,
}
impl<'a> Plot<'a> {
    fn read(
        source: &'a E<'a>,
        sheet: &mut Sheet<'_>,
        font: &Arc<Font>,
        palette: [Pixel; 6],
        remaining_series: usize,
        remaining_points: usize,
    ) -> Option<Self> {
        let pie = matches!(
            source.name,
            "pieChart" | "pie3DChart" | "ofPieChart" | "doughnutChart"
        );
        let line = matches!(source.name, "lineChart" | "line3DChart" | "scatterChart");
        if !pie
            && !line
            && !matches!(
                source.name,
                "barChart"
                    | "bar3DChart"
                    | "areaChart"
                    | "area3DChart"
                    | "bubbleChart"
                    | "radarChart"
            )
        {
            return None;
        }
        let mut data = Vec::new();
        let categories = values(
            source
                .all("ser")
                .take(remaining_series)
                .find_map(|s| s.child("cat")),
        );
        let mut n = 0;
        for (k, s) in source.all("ser").take(remaining_series + 1).enumerate() {
            if k >= remaining_series {
                return None;
            }
            let item = series(s, k, source, sheet, font, &palette);
            n = n.max(item.values.len());
            if n * (k + 1) > remaining_points {
                return None;
            }
            data.push(item);
        }
        if n == 0 {
            return None;
        }
        data.sort_by_key(|s| s.order);
        if !pie && source.name != "radarChart" {
            n = n.max(categories.len());
            if n * data.len() > remaining_points {
                return None;
            }
        }
        let percent = source.get("grouping") == "percentStacked";
        let stacked = percent || source.get("grouping") == "stacked";
        let mut totals = vec![];
        if stacked {
            totals.resize(n, [0., 0.]);
            for s in &data {
                for (i, v) in s.values.iter().enumerate() {
                    if let Some(v) = v {
                        totals[i][usize::from(*v < 0.)] += v;
                    }
                }
            }
        }
        // Axis IDs are references, not lengths. Producers may use the
        // full unsigned range, including IDs beyond the geometry cap.
        let mut ids = source
            .all("axId")
            .take(8)
            .filter_map(|v| v.val().parse::<u32>().ok());
        let axes = ids
            .next()
            .zip(ids.next())
            .map(|(a, b)| [a.min(b), a.max(b)]);
        Some(Self {
            source,
            axes,
            data,
            categories,
            n,
            palette,
            pie,
            line,
            stacked,
            percent,
            totals,
            vary: source.flag("varyColors").unwrap_or(pie),
        })
    }

    fn category(&self, i: usize) -> String {
        self.categories
            .get(i)
            .cloned()
            .unwrap_or_else(|| (i + 1).to_string())
    }
}

pub fn render(obj: &mut Object, root: &E<'_>, sheet: &mut Sheet<'_>) -> bool {
    let Some(chart) = root.child("chart") else {
        return false;
    };
    let Some(area) = chart.child("plotArea") else {
        return false;
    };
    if obj.w < 8. || obj.h < 8. {
        return false;
    }
    let base = Format {
        family: "Calibri".into(),
        size: 10.,
        ..Default::default()
    };
    let font = labels::font(&base, root.child("txPr"), sheet);
    let palette = std::array::from_fn(|k| {
        sheet
            .theme
            .get(&format!("accent{}", k + 1))
            .unwrap_or(PALETTE[k])
    });
    let mut output = Chart::default();
    root.visit(&mut |n| {
        let note = match n.name {
            "trendline" => Some("chart trendlines not shown"),
            "errBars" => Some("chart error bars not shown"),
            "dTable" => Some("chart data table not shown"),
            "upDownBars" => Some("chart up/down bars not shown"),
            "hiLowLines" => Some("chart high-low lines not shown"),
            "dropLines" => Some("chart drop lines not shown"),
            "serLines" => Some("chart series lines not shown"),
            "blipFill" => Some("chart picture fill not shown"),
            "separator" if n.text.chars().nth(32).is_some() => Some("chart text truncated"),
            "t" | "v" if n.text.chars().nth(256).is_some() => Some("chart text truncated"),
            "formatCode" if n.text.chars().nth(255).is_some() => {
                Some("chart number format too long; using General")
            }
            "numFmt" if n.attr("formatCode").chars().nth(255).is_some() => {
                Some("chart number format too long; using General")
            }
            name if name.ends_with("3DChart") => Some("3D chart shown flat"),
            _ => None,
        };
        if let Some(note) = note {
            output.warn(note);
        }
        true
    });
    let mut graphs = vec![];
    let (mut series_left, mut points_left) = (MAX_SERIES, MAX_TOTAL);
    for element in area
        .children
        .iter()
        .filter(|e| e.name.ends_with("Chart"))
        .take(17)
    {
        if graphs.len() == 16 {
            return false;
        }
        let Some(g) = Plot::read(element, sheet, &font, palette, series_left, points_left) else {
            let message = match element.name {
                "surfaceChart" | "surface3DChart" => "Unsupported surface chart",
                "stockChart" => "Unsupported stock chart",
                _ => return false,
            };
            let r = Rect::new(0., 0., obj.w, obj.h);
            output.background(root, &sheet.theme, r, [238, 241, 244, 255]);
            Text::new(&font, message).centered(&mut output, Point::new(r.w / 2., r.h / 2.), r);
            output.layer(0);
            sheet.warn(message);
            output.warn(message);
            obj.graphic = Graphic::Chart(Arc::new(output));
            return true;
        };
        for (series, item) in element.all("ser").zip(&g.data) {
            output.points += 1
                + item.values.len()
                + item.xs.len()
                + item.sizes.len()
                + series.child("cat").map_or(0, |c| values(Some(c)).len());
        }
        series_left -= g.data.len();
        points_left -= g.n * g.data.len();
        graphs.push(g);
    }
    let Some(graph) = graphs.first() else {
        return false;
    };
    if graphs.len() > 1
        && graphs
            .iter()
            .any(|g| g.pie || g.source.name == "radarChart")
    {
        return false;
    }
    if area.find("logBase").is_some()
        && graphs
            .iter()
            .flat_map(|g| &g.data)
            .any(|s| s.values.iter().chain(&s.xs).flatten().any(|&v| v <= 0.))
    {
        output.warn("non-positive values omitted on logarithmic axis");
    }
    #[cfg(test)]
    output.trace.read(&graphs);
    let frame = Rect::new(0., 0., obj.w, obj.h);
    output.background(root, &sheet.theme, frame, WHITE);
    let pad = (obj.w.min(obj.h) * 0.03).min(8.);
    let mut work = inset(frame, pad, pad, pad, pad);
    labels::heading(&mut output, &graphs, chart, sheet, &font, &mut work);
    // Reserve title and legend glyphs before allocating data labels.
    let legend_start = output.nodes.len();
    let title_end = output.labels.len();
    if let Some(lg) = chart.child("legend") {
        labels::legend(&mut output, &graphs, lg, sheet, &font, &mut work);
    }
    let legend = output.nodes.split_off(legend_start);
    let headings = output.labels.len();
    #[cfg(test)]
    output.trace.chrome(&output.labels, title_end);
    if graph.pie {
        let r = inset(work, 4., 4., 4., 4.);
        output.background(area, &sheet.theme, r, EMPTY);
        plots::pie(&mut output, graph, graph.source, r);
    } else if graph.source.name == "radarChart" {
        let r = inset(work, 4., 4., 4., 4.);
        output.background(area, &sheet.theme, r, EMPTY);
        let axes = axes::Axes::new(graph, &graphs, area, &font, sheet);
        let mut fmt = font.fmt.clone();
        fmt.size = (fmt.size - 1.).max(7.);
        plots::radar(&mut output, graph, graph.source, axes, sheet.font(fmt), r);
    } else {
        // Resolve shared axes once across all attached plots. A secondary
        // pair still uses the same physical plot rectangle.
        let mut pairs = Vec::new();
        let mut attached = Vec::new();
        let mut r = work;
        for g in &graphs {
            let index = pairs
                .iter()
                .position(|(id, _)| *id == g.axes)
                .unwrap_or_else(|| {
                    let axes = axes::Axes::new(g, &graphs, area, &font, sheet);
                    r = r.intersection(axes.rect(work));
                    pairs.push((g.axes, axes));
                    pairs.len() - 1
                });
            attached.push(index);
        }
        output.background(area, &sheet.theme, r, EMPTY);
        for (_, axes) in &pairs {
            #[cfg(test)]
            output.trace.axes.push(axes.snapshot());
            axes.grid(&mut output, r);
        }
        let start = output.nodes.len();
        for (_, axes) in &mut pairs {
            axes.draw(&mut output, r);
        }
        let axes_ink = output.nodes.split_off(start);
        for (g, idx) in graphs.iter().zip(attached) {
            let start = output.nodes.len();
            plots::cartesian(&mut output, g, g.source, &pairs[idx].1, chart, r);
            output.clip_plot(start, r);
        }
        output.nodes.extend(axes_ink);
    }
    output.labels.rotate_left(headings);
    let legend_labels = headings - title_end;
    let text_end = output.labels.len() - legend_labels;
    for label in &mut output.labels[..text_end] {
        label.after = label.after.min(output.nodes.len());
    }
    output.nodes.extend(legend);
    output.layer(text_end);
    output.labels.sort_by_key(|l| l.after);
    for &note in &output.warnings {
        sheet.warn(note);
    }
    obj.graphic = Graphic::Chart(Arc::new(output));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_chart_caches_keep_gaps_but_do_not_allocate_by_untrusted_indices() {
        let ordinary =
            node::tree(r#"<numLit><pt idx="2"><v>7</v></pt><pt idx="0"><v>4</v></pt></numLit>"#)
                .unwrap();
        assert_eq!(nums(Some(&ordinary)), [Some(4.), None, Some(7.)]);
        let hostile=node::tree(r#"<numLit><ptCount val="4294967295"/><pt idx="2147483647"><v>1</v></pt><pt idx="4"><v>NaN</v></pt><pt idx="2"><v>3</v></pt></numLit>"#).unwrap();
        assert_eq!(nums(Some(&hostile)), [Some(3.), None, Some(1.)]);
    }
}

#[cfg(test)]
#[path = "../../../tests/original/word_chart.rs"]
pub(crate) mod original_word_chart;
