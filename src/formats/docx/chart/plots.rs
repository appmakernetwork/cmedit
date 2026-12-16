use super::*;
use axes::Axes;
use labels::{Datum, Position};

pub(super) fn pie(c: &mut Chart, g: &Plot, plot: &E<'_>, r: Rect) {
    let s = &g.data[0];
    let sum = s.values.iter().flatten().map(|v| v.abs()).sum::<f64>();
    let origin = Point::new(r.x + r.w * 0.5, r.y + r.h * 0.5);
    if sum == 0. {
        c.warn("pie chart has all-zero values");
        let radius = r.w.min(r.h) * 0.35;
        let mut ring = Line::new([179, 179, 179, 255], 1.);
        Arc::make_mut(&mut ring.pen).dash = Arc::new([4., 3.]);
        ring.stroke(&mut c.nodes, Path::ellipse(origin, radius, radius));
        return;
    }
    let max_offset = (0..s.values.len()).map(|i| s.offset(i)).fold(0., f32::max);
    let factor = if s.labels.as_ref().is_some_and(DataLabels::outside) {
        0.36
    } else {
        0.44
    };
    let outer = (r.w.min(r.h) * factor / (1. + max_offset)).max(1.);
    let inner = if plot.name == "doughnutChart" {
        outer * plot.num("holeSize").unwrap_or(50).clamp(10, 90) as f32 / 100.
    } else {
        0.
    };
    // Accumulate in the same precision as the data. Round only when
    // handing an individual slice to the f32 path and label builders.
    let mut start = (plot.num("firstSliceAng").unwrap_or(0).rem_euclid(360) as f64).to_radians()
        - std::f64::consts::FRAC_PI_2;
    let default = Line::new(WHITE, 0.75);
    for (i, value) in s.values.iter().enumerate() {
        let Some(v) = value else { continue };
        if *v == 0. {
            continue;
        }
        let fraction = v.abs() / sum;
        let span = std::f64::consts::TAU * fraction;
        let (angle, sweep) = (start as f32, span as f32);
        let mid = angle + sweep * 0.5;
        let direction = Point::new(mid.cos(), mid.sin());
        let center = origin + direction * (outer * s.offset(i));
        #[cfg(test)]
        c.trace.slices.push((outer, inner, start, span));
        let path = marks::slice(center, outer, inner, angle, sweep);
        painted(
            &mut c.nodes,
            path,
            s.point(i, g.vary, &g.palette),
            s.outline(i).or(Some(&default)),
        );
        if let Some(labels) = &s.labels {
            labels.draw(
                c,
                r,
                g,
                Datum {
                    series: s,
                    index: i,
                    fraction: Some(fraction),
                },
                Position::Pie {
                    center,
                    direction,
                    inner,
                    outer,
                    sweep,
                },
            );
        }
        start += span;
    }
}

struct Bars {
    slot: f32,
    width: f32,
    gap: f32,
    overlap: f32,
}
impl Bars {
    fn new(g: &Plot, plot: &E<'_>, axes: &Axes, r: Rect) -> Self {
        let gap = plot.num("gapWidth").unwrap_or(150).clamp(0, 500) as f32 * 0.01;
        let overlap = plot.num("overlap").unwrap_or(0).clamp(-100, 100) as f32 * 0.01;
        let slot = if axes.horizontal { r.h } else { r.w } / axes.count as f32;
        let count = if g.stacked { 1. } else { g.data.len() as f32 };
        let width = slot / (count - (count - 1.) * overlap + gap);
        Self {
            slot,
            width,
            gap,
            overlap,
        }
    }
    fn rect(&self, axes: &Axes, k: usize, x: f32, a: f32, b: f32) -> Option<Rect> {
        let shift = k as f32 * (1. - self.overlap);
        let start = x - self.slot * 0.5 + (self.gap * 0.5 + shift) * self.width;
        Rect::points([axes.point(start, a), axes.point(start + self.width, b)])
    }
}

#[derive(Default)]
struct Run {
    top: Vec<Point>,
    bottom: Vec<Point>,
}
impl Run {
    fn finish(&mut self, out: &mut Vec<Node>, s: &Series, area: bool, line: Option<&Line>) {
        if self.top.is_empty() {
            return;
        }
        if area {
            self.top.extend(self.bottom.drain(..).rev());
            painted(out, Path::polygon(&self.top, true), s.fill, s.line.as_ref());
        } else {
            if self.top.len() > 1
                && let Some(line) = line
            {
                line.stroke(out, marks::curve(&self.top, s.smooth));
            }
            for &pt in &self.top {
                s.marker.draw(out, pt, s.color);
            }
        }
        self.top.clear();
    }
}

pub(super) fn cartesian(
    c: &mut Chart,
    g: &Plot,
    plot: &E<'_>,
    axes: &Axes,
    chart: &E<'_>,
    r: Rect,
) {
    if plot.name == "bubbleChart" {
        bubbles(c, g, plot, axes, r);
        return;
    }
    let blanks = chart.get("dispBlanksAs");
    let scatter = plot.name == "scatterChart";
    let bars = matches!(plot.name, "barChart" | "bar3DChart").then(|| Bars::new(g, plot, axes, r));
    let area = matches!(plot.name, "areaChart" | "area3DChart");
    let connect = !scatter
        || matches!(
            plot.get("scatterStyle").as_ref(),
            "line" | "lineMarker" | "smooth" | "smoothMarker"
        );
    let mut sums = vec![[0f64; 2]; g.n];
    let base = axes.base(r);
    for (k, s) in g.data.iter().enumerate() {
        let default = Line::round(s.color, if scatter { 1.5 } else { 2. });
        let line = connect.then(|| s.line.as_ref().unwrap_or(&default));
        let mut run = Run::default();
        for (i, &value) in s.values.iter().enumerate() {
            let v = match value {
                Some(v) => v,
                None if blanks == "zero" && bars.is_none() && !scatter => 0.,
                None => {
                    if !scatter && blanks != "span" {
                        run.finish(&mut c.nodes, s, area, line);
                    }
                    continue;
                }
            };
            let Some(x) = axes.category(r, s, i) else {
                continue;
            };
            let side = usize::from(v < 0.);
            let fraction = if g.percent {
                let denominator = g.totals[i][side].abs();
                Some(if denominator > 1e-12 {
                    v / denominator
                } else {
                    0.
                })
            } else {
                None
            };
            let from = if g.stacked { sums[i][side] } else { 0. };
            let to = from + fraction.unwrap_or(v);
            sums[i][side] = to;
            let Some(y) = axes.value(r, to) else {
                if !scatter {
                    run.finish(&mut c.nodes, s, area, line);
                }
                continue;
            };
            let baseline = if from == 0. {
                base
            } else {
                axes.value(r, from).unwrap_or(base)
            };
            let at = if let Some(bars) = &bars {
                let Some(rect) = bars.rect(axes, if g.stacked { 0 } else { k }, x, baseline, y)
                else {
                    continue;
                };
                painted(
                    &mut c.nodes,
                    Path::rect(rect),
                    s.point(i, g.vary, &g.palette),
                    s.outline(i),
                );
                #[cfg(test)]
                c.trace.bars.push((i, rect));
                Position::Bar(rect, axes.horizontal)
            } else {
                let p = axes.point(x, y);
                run.top.push(p);
                #[cfg(test)]
                c.trace.points.push(p);
                if area {
                    run.bottom.push(axes.point(x, baseline));
                }
                Position::Point(p)
            };
            if let Some(labels) = &s.labels {
                labels.draw(
                    c,
                    r,
                    g,
                    Datum {
                        series: s,
                        index: i,
                        fraction,
                    },
                    at,
                );
            }
        }
        run.finish(&mut c.nodes, s, area, line);
    }
}

// Both axes are numeric. Scale radii by square root so area represents
// the third dimension, with one scale across all series.
fn bubbles(c: &mut Chart, g: &Plot, plot: &E<'_>, axes: &Axes, r: Rect) {
    let max = g
        .data
        .iter()
        .flat_map(|s| s.sizes.iter().flatten().copied())
        .fold(0., f64::max);
    let max = if max > 0. { max } else { 1. };
    let radius =
        r.w.min(r.h) * 0.12 * plot.num("bubbleScale").unwrap_or(100).clamp(0, 300) as f32 * 0.01;
    for s in &g.data {
        let default = Line::new(s.color, 1.);
        for (i, v) in s.values.iter().enumerate() {
            let Some(size) = s
                .sizes
                .get(i)
                .copied()
                .unwrap_or(Some(1.))
                .filter(|v| *v > 0.)
            else {
                continue;
            };
            let Some(y) = v.and_then(|v| axes.value(r, v)) else {
                continue;
            };
            let Some(x) = axes.category(r, s, i) else {
                continue;
            };
            let at = axes.point(x, y);
            let d = (radius * (size / max).sqrt().min(1.) as f32).max(2.);
            #[cfg(test)]
            {
                c.trace.points.push(at);
                c.trace.radii.push(d);
            }
            let fill = s
                .special
                .get(&i)
                .and_then(|p| p.fill)
                .unwrap_or_else(|| s.shaded(0.70));
            painted(
                &mut c.nodes,
                Path::ellipse(at, d, d),
                fill,
                s.outline(i).or(Some(&default)),
            );
            if let Some(labels) = &s.labels {
                labels.draw(
                    c,
                    r,
                    g,
                    Datum {
                        series: s,
                        index: i,
                        fraction: None,
                    },
                    Position::Point(at),
                );
            }
        }
    }
}

pub(super) fn radar(c: &mut Chart, g: &Plot, plot: &E<'_>, axes: Axes, font: Arc<Font>, r: Rect) {
    let (lo, hi, labels) = axes.radar();
    let n = g.n.max(3);
    let web = n.min(360);
    let center = Point::new(r.x + r.w * 0.5, r.y + r.h * 0.5);
    let radius = (r.w.min(r.h) * 0.36).max(1.);
    let spoke = |i: usize, total: usize, f: f32| {
        let angle = TAU * i as f32 / total as f32 - FRAC_PI_2;
        center + Point::new(angle.cos(), angle.sin()) * (radius * f)
    };
    let grid = Line::new([217, 217, 217, 255], 0.75);
    let ring = |f: f32| {
        Path::polygon(
            &(0..web).map(|i| spoke(i, web, f)).collect::<Vec<_>>(),
            true,
        )
    };
    if labels.is_empty() {
        for k in 1..=4 {
            grid.stroke(&mut c.nodes, ring(k as f32 * 0.25));
        }
    }
    let first = c.labels.len();
    for (v, label) in labels.into_iter().take(12).filter(|(t, _)| *t > 0.) {
        grid.stroke(&mut c.nodes, ring(v));
        let p = spoke(0, n, v);
        let x = p.x - label.width - 3.;
        let y = p.y - label.height * 0.5;
        label.place(c, x, y);
    }
    for i in 0..web {
        grid.segment(&mut c.nodes, center, spoke(i, web, 1.));
    }
    c.layer(first);
    for i in 0..n.min(33).min(if g.categories.is_empty() {
        n
    } else {
        g.categories.len()
    }) {
        Text::new(&font, &g.category(i)).centered(c, spoke(i, n, 1.12), r);
    }
    let filled = plot.get("radarStyle") == "filled";
    for s in &g.data {
        let mut points = vec![];
        for (i, v) in s.values.iter().enumerate() {
            let Some(v) = v else { continue };
            let f = ((v - lo) / (hi - lo).max(1e-12)).clamp(0., 1.);
            let at = spoke(i, n, f as f32);
            points.push(at);
            #[cfg(test)]
            c.trace.points.push(at);
            if let Some(labels) = &s.labels {
                labels.draw(
                    c,
                    r,
                    g,
                    Datum {
                        series: s,
                        index: i,
                        fraction: None,
                    },
                    Position::Point(at),
                );
            }
        }
        if points.is_empty() {
            continue;
        }
        let default = Line::round(s.color, 1.75);
        painted(
            &mut c.nodes,
            Path::polygon(&points, true),
            if filled { s.shaded(0.45) } else { EMPTY },
            s.line.as_ref().or(Some(&default)),
        );
        for p in points {
            s.marker.draw(&mut c.nodes, p, s.color);
        }
    }
}
