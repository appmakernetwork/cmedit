//! Static DrawingML charts. Values come only from literal data or
//! cached points stored in the package. External workbooks are never read.
use super::{model::*, node::Element as E, style::Sheet, *};
use crate::vector::{Node, Path, Pixel, Point, Rect};
use std::f32::consts::{FRAC_PI_2, TAU};
const PALETTE: [Pixel; 6] = [
    [79, 129, 189, 255],
    [192, 80, 77, 255],
    [155, 187, 89, 255],
    [128, 100, 162, 255],
    [75, 172, 198, 255],
    [247, 150, 70, 255],
];
const AXIS: Pixel = [150, 150, 150, 255];
struct Series {
    name: String,
    color: Pixel,
    values: Vec<Option<f32>>,
    xs: Vec<Option<f32>>,
    special: HashMap<usize, Pixel>,
}
fn values(n: Option<&E<'_>>) -> Vec<String> {
    let Some(n) = n else { return vec![] };
    let src = ["numCache", "strCache", "numLit", "strLit", "lvl"]
        .iter()
        .find_map(|name| n.find(name))
        .unwrap_or(n);
    let mut out = vec![];
    for pt in src.all("pt").take(4096) {
        let i = pt.int("idx").unwrap_or(out.len() as i32);
        if !(0..4096).contains(&i) {
            continue;
        }
        let i = i as usize;
        if out.len() <= i {
            out.resize(i + 1, String::new())
        }
        if let Some(v) = pt.child("v") {
            out[i] = v.text.chars().take(256).collect()
        }
    }
    out
}
fn nums(n: Option<&E<'_>>) -> Vec<Option<f32>> {
    values(n)
        .into_iter()
        .map(|s| {
            s.parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && n.abs() < 1e20)
        })
        .collect()
}
fn series(n: &E<'_>, k: usize, theme: &style::Theme) -> Series {
    let mut special = HashMap::new();
    for pt in n.all("dPt").take(4096) {
        if let Some(i) = pt.num("idx")
            && i >= 0
            && let Some(color) = pt.child("spPr").and_then(|p| draw::solid(p, theme))
        {
            special.insert(i as usize, color);
        }
    }
    let name = n.child("tx").and_then(|t| t.find("v")).map_or_else(
        || format!("Series {}", k + 1),
        |t| t.text.chars().take(128).collect(),
    );
    let color = n
        .child("spPr")
        .and_then(|p| draw::solid(p, theme).or_else(|| draw::solid(p.child("ln")?, theme)))
        .unwrap_or_else(|| accent(theme, k));
    Series {
        name,
        color,
        values: nums(n.child("val").or_else(|| n.child("yVal"))),
        xs: nums(n.child("xVal")),
        special,
    }
}
fn accent(theme: &style::Theme, k: usize) -> Pixel {
    theme
        .get(&format!("accent{}", k % 6 + 1))
        .unwrap_or(PALETTE[k % 6])
}
fn tick(range: f32) -> f32 {
    let target = range.max(1e-12) / 7.;
    let mag = 10f32.powf(target.log10().floor());
    let scale = [1., 2., 2.5, 5., 10.]
        .into_iter()
        .find(|n| n * mag >= target)
        .unwrap_or(10.);
    scale * mag
}
fn title_font(base: &Format, e: &E<'_>, sheet: &mut Sheet<'_>, default: f32) -> Arc<Font> {
    let mut fmt = base.clone();
    fmt.size = default;
    if let Some(pr) = e.find("rPr").or_else(|| e.find("defRPr")) {
        if let Some(n) = pr.number("sz") {
            fmt.size = (n * 0.01).clamp(2., 80.)
        }
        if let Some(f) = pr.child("latin") {
            fmt.family = style::key(&f.attr("typeface"))
        }
        fmt.style.bold = matches!(pr.attr("b").as_ref(), "1" | "true");
        fmt.color = draw::solid(pr, &sheet.theme).unwrap_or(BLACK)
    }
    sheet.font(fmt)
}
fn label(obj: &mut Object, font: &Arc<Font>, x: f32, y: f32, w: f32, text: &str, align: Align) {
    if obj.labels.len() >= 512 || text.is_empty() {
        return;
    }
    let size = font.size();
    obj.labels.push(Label {
        rect: Rect::new(x, y, w.max(1.), size * 1.3),
        align,
        font: font.clone(),
        text: text.chars().take(256).collect::<String>().into(),
    });
}
pub fn render(obj: &mut Object, root: &E<'_>, sheet: &mut Sheet<'_>) -> bool {
    let Some(chart) = root.child("chart") else {
        return false;
    };
    let Some(area) = chart.child("plotArea") else {
        return false;
    };
    let Some(plot) = area.children.iter().find(|c| c.name.ends_with("Chart")) else {
        return false;
    };
    let data: Vec<_> = plot
        .all("ser")
        .take(64)
        .enumerate()
        .map(|(i, v)| series(v, i, &sheet.theme))
        .collect();
    let n = data.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if n == 0 || n * data.len() > 32768 || obj.w < 8. || obj.h < 8. {
        return false;
    }
    let categories = values(plot.child("ser").and_then(|s| s.child("cat")));
    let base = Format {
        family: "Calibri".into(),
        size: 10.,
        ..Default::default()
    };
    let font = title_font(&base, root.child("txPr").unwrap_or(root), sheet, 10.);
    let mut nodes = vec![];
    let (w, h) = (obj.w, obj.h);
    let pad = (0.03 * w.min(h)).min(8.);
    let mut top = pad;
    let mut bottom = h - pad;
    if let Some(title) = chart.child("title") {
        let heading = title_font(&base, title, sheet, 14.);
        let title = title.words();
        label(obj, &heading, pad, pad, w - 2. * pad, &title, Align::Center);
        top += heading.size() * 1.16 + 6.
    }
    let pie = matches!(plot.name, "pieChart" | "pie3DChart" | "doughnutChart");
    if chart.child("legend").is_some() {
        let entries: Vec<_> = if pie {
            categories
                .iter()
                .enumerate()
                .take(64)
                .map(|(i, s)| (s, accent(&sheet.theme, i)))
                .collect()
        } else {
            data.iter().map(|v| (&v.name, v.color)).collect()
        };
        let widths: Vec<_> = entries
            .iter()
            .map(|(s, _)| font.shape(s).iter().map(|g| g.advance).sum::<f32>() + 23.)
            .collect();
        let mut left = ((w - widths.iter().sum::<f32>()) * 0.5 + 5.).max(pad);
        for ((s, c), width) in entries.into_iter().zip(widths) {
            if left + width > w + 8. {
                break;
            }
            nodes.push(Node::fill(
                Path::rect(Rect::new(left, bottom - 9., 7., 7.)),
                c,
            ));
            label(
                obj,
                &font,
                left + 13.,
                bottom - 11.5,
                width - 10.,
                s,
                Align::Left,
            );
            left += width;
        }
        bottom -= 20.;
    }
    if pie {
        let series = &data[0];
        let sum = series.values.iter().flatten().map(|v| v.abs()).sum::<f32>();
        let center = Point::new(w * 0.5, (top + bottom) * 0.5);
        let radius = (((bottom - top).min(w - 2. * pad) - 8.) * 0.44).max(1.);
        let inner = if plot.name == "doughnutChart" {
            radius * plot.num("holeSize").unwrap_or(50).clamp(10, 90) as f32 / 100.
        } else {
            0.
        };
        let mut angle = (plot.num("firstSliceAng").unwrap_or(0) as f32).to_radians() - FRAC_PI_2;
        for (i, v) in series.values.iter().enumerate() {
            let Some(v) = v else { continue };
            if sum <= 0. || *v == 0. {
                continue;
            }
            let sweep = TAU * v.abs() / sum;
            let count = (sweep * radius * 0.15).ceil().clamp(2., 180.) as usize;
            let point = |k: usize, r: f32| {
                let a = angle + sweep * k as f32 / count as f32;
                center + Point::new(a.cos(), a.sin()) * r
            };
            let points: Vec<_> = (0..=count)
                .map(|k| point(k, radius))
                .chain((0..=count).rev().map(|k| point(k, inner)))
                .collect();
            let c = series
                .special
                .get(&i)
                .copied()
                .unwrap_or_else(|| accent(&sheet.theme, i));
            let slice = Path::polygon(&points, true);
            nodes.push(Node::fill(slice.clone(), c));
            nodes.push(Node::stroke(slice, WHITE, 0.75));
            if let Some(options) = plot.child("dLbls")
                && options.flag("showVal") == Some(true)
            {
                let at = point(count / 2, radius * 0.65);
                label(
                    obj,
                    &font,
                    at.x - 22.,
                    at.y - 5.,
                    44.,
                    &v.to_string(),
                    Align::Center,
                )
            }
            angle += sweep;
        }
    } else {
        let horizontal = plot.get("barDir") == "bar";
        let bars = matches!(plot.name, "barChart" | "bar3DChart");
        let stacked = matches!(plot.get("grouping").as_ref(), "stacked" | "percentStacked");
        let normalized = plot.get("grouping") == "percentStacked";
        let mut sums = vec![[0f32, 0f32]; n];
        let (mut lo, mut hi) = (0f32, 0f32);
        for series in &data {
            for (i, v) in series.values.iter().enumerate() {
                let Some(v) = v else { continue };
                sums[i][usize::from(*v < 0.)] += v;
                lo = lo.min(*v);
                hi = hi.max(*v)
            }
        }
        if stacked {
            for [up, down] in &sums {
                hi = hi.max(*up);
                lo = lo.min(*down)
            }
        }
        if normalized {
            hi = 1.;
            lo = if lo < 0. { -1. } else { 0. }
        }
        let axis = area.child("valAx");
        let scaling = axis.and_then(|a| a.child("scaling"));
        let unit = axis
            .map(|a| a.get("majorUnit"))
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|&v| v.is_finite() && v > 0. && (hi - lo) / v <= 100.)
            .unwrap_or_else(|| tick(hi - lo));
        let bound = |k| {
            scaling
                .and_then(|a| a.get(k).parse::<f32>().ok())
                .filter(|v| v.is_finite() && v.abs() < 1e20)
        };
        lo = bound("min").unwrap_or_else(|| (lo / unit).floor() * unit);
        hi = bound("max")
            .unwrap_or_else(|| ((hi * 1.06) / unit).ceil() * unit)
            .max(lo + unit);
        if hi <= lo || !hi.is_finite() {
            return false;
        }
        let left = pad + 21.;
        let r = Rect::new(
            left,
            top + 4.,
            (w - left - pad - 6.).max(1.),
            (bottom - top - 24.).max(1.),
        );
        let coord = |v: f32| ((v - lo) / (hi - lo)).clamp(0., 1.);
        let pos = |x: f32, v: f32| {
            if horizontal {
                Point::new(r.x + r.w * coord(v), r.y + r.h * (1. - x))
            } else {
                Point::new(r.x + r.w * x, r.bottom() - r.h * coord(v))
            }
        };
        for i in 0..=(((hi - lo) / unit).round() as usize).min(100) {
            let v = lo + i as f32 * unit;
            let a = pos(0., v);
            if axis.is_none_or(|ax| ax.child("majorGridlines").is_some()) || v.abs() < 1e-7 {
                nodes.push(Node::stroke(
                    Path::polygon(&[a, pos(1., v)], false),
                    if v == 0. { AXIS } else { [214, 214, 214, 255] },
                    0.7,
                ))
            }
            let value = if normalized {
                format!("{:.0}%", v * 100.)
            } else {
                format!("{}", (v * 1000.).round() / 1000.)
            };
            if horizontal {
                label(obj, &font, a.x - 18., a.y + 4., 36., &value, Align::Center)
            } else {
                label(obj, &font, 0., a.y - 6., left - 5., &value, Align::Right)
            }
        }
        nodes.push(Node::stroke(
            Path::polygon(&[pos(0., lo), pos(0., hi)], false),
            AXIS,
            0.8,
        ));
        let mut stacked_at = vec![[0.; 2]; n];
        let gap = plot.num("gapWidth").unwrap_or(150).clamp(0, 500) as f32 / 100.;
        let group = if stacked { 1. } else { data.len() as f32 };
        let step = 1. / n as f32;
        let thickness = step / (group + gap);
        let skip = ((n as f32 * 23. / r.w) as usize).max(1);
        for i in (0..n).step_by(skip) {
            let a = pos((i as f32 + 0.5) * step, lo);
            let s = categories
                .get(i)
                .cloned()
                .unwrap_or_else(|| (i + 1).to_string());
            if horizontal {
                label(obj, &font, 0., a.y - 6., left - 4., &s, Align::Right)
            } else {
                label(
                    obj,
                    &font,
                    a.x - step * r.w * 0.5,
                    a.y + 4.,
                    step * r.w,
                    &s,
                    Align::Center,
                )
            }
        }
        for (k, ser) in data.iter().enumerate() {
            let mut line = vec![];
            let xs = &ser.xs;
            let min_x = xs.iter().flatten().copied().fold(f32::INFINITY, f32::min);
            let max_x = xs
                .iter()
                .flatten()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            for (i, val) in ser.values.iter().enumerate() {
                let Some(mut v) = *val else { continue };
                let side = usize::from(v < 0.);
                if normalized {
                    v /= sums[i][side].abs().max(1e-10)
                }
                let mut at = (i as f32 + 0.5) * step;
                if let Some(Some(x)) = xs.get(i)
                    && max_x > min_x
                {
                    at = (x - min_x) / (max_x - min_x)
                }
                let from = if stacked { stacked_at[i][side] } else { 0. };
                stacked_at[i][side] += v;
                let color = ser.special.get(&i).copied().unwrap_or(ser.color);
                if bars {
                    let x = at - group * thickness * 0.5
                        + if stacked { 0. } else { k as f32 * thickness };
                    if let Some(rect) = Rect::points([pos(x, from), pos(x + thickness, from + v)]) {
                        nodes.push(Node::fill(Path::rect(rect), color))
                    }
                } else {
                    let pt = pos(at, from + v);
                    line.push(pt);
                    if plot.name != "areaChart" {
                        nodes.push(Node::fill(Path::ellipse(pt, 2.8, 2.8), color))
                    }
                }
            }
            if line.len() >= 2 {
                if plot.name == "areaChart" {
                    line.push(pos(1. - step * 0.5, 0.));
                    line.push(pos(step * 0.5, 0.));
                    nodes.push(Node::fill(Path::polygon(&line, true), ser.color).alpha(0.8))
                } else {
                    nodes.push(Node::stroke(Path::polygon(&line, false), ser.color, 2.))
                }
            }
        }
    }
    obj.graphic = Graphic::Shape(nodes);
    true
}
