//! Resolve an axis once for both data placement and decorations.
//! Count ticks before generating them, including for subnormal units.
use super::*;
use labels::{Title, format_number};

pub(in crate::formats::docx) const TICKS: usize = 200;
const AXIS: Pixel = [140, 140, 140, 255];
const GRID: Pixel = [217, 217, 217, 255];

#[derive(Default)]
struct Range {
    lo: Option<f64>,
    hi: Option<f64>,
    positive: Option<f64>,
}
impl Range {
    fn add(&mut self, v: f64) {
        self.lo = Some(self.lo.map_or(v, |x| x.min(v)));
        self.hi = Some(self.hi.map_or(v, |x| x.max(v)));
        if v > 0. {
            self.positive = Some(self.positive.map_or(v, |x| x.min(v)));
        }
    }
    fn linear(&self, anchor: bool, percent: bool) -> (f64, f64, f64) {
        let (Some(lo), Some(hi)) = (self.lo, self.hi) else {
            return (0., 1., 0.2);
        };
        if percent {
            return (0., 1., 0.2);
        }
        let span = hi - lo;
        if span <= 1e-12 * hi.abs().max(1.) {
            if lo.abs() < 1e-12 {
                return (0., 1., 0.2);
            }
            let limit = lo * 1.2;
            let step = nice(limit.abs() / 5.);
            let end = (limit.abs() / step - 1e-9).ceil() * step;
            return if lo < 0. {
                (-end, 0., step)
            } else {
                (0., end, step)
            };
        }
        // Bars and filled areas start at zero. A narrow range of line
        // values can instead have a nonzero origin on either side.
        let min = if lo < 0. {
            lo
        } else if anchor || lo < hi * (5. / 6.) {
            0.
        } else {
            (lo - span * 0.05).max(0.)
        };
        let max = if hi > 0. {
            hi
        } else if anchor || hi.abs() < lo.abs() * (5. / 6.) {
            0.
        } else {
            (hi + span * 0.05).min(0.)
        };
        let width = (max - min).max(1e-12);
        let step = nice(width / 6.);
        let low = if min < 0. { lo - width * 0.05 } else { min };
        let high = if max > 0. { hi + width * 0.05 } else { max };
        let mut start = (low / step + 1e-9).floor() * step;
        let mut end = (high / step - 1e-9).ceil() * step;
        if start > lo {
            start -= step;
        }
        if end < hi {
            end += step;
        }
        (start, end, step)
    }
}

fn nice(raw: f64) -> f64 {
    if raw <= 0. || !raw.is_finite() {
        return 1.;
    }
    let mag = 10f64.powf(raw.log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|x| x * mag)
        .find(|v| *v >= raw && *v > 0.)
        .unwrap_or(1.)
}

struct Scale {
    lo: f64,
    hi: f64,
    log: bool,
}
impl Scale {
    fn fraction(&self, v: f64) -> Option<f32> {
        let t = if self.log {
            if v <= 0. {
                return None;
            }
            (v.ln() - self.lo.ln()) / (self.hi.ln() - self.lo.ln())
        } else {
            (v - self.lo) / (self.hi - self.lo)
        };
        t.is_finite().then(|| t.clamp(-8., 9.) as f32)
    }
    fn resolve(
        range: Range,
        e: Option<&E<'_>>,
        anchor: bool,
        percent: bool,
    ) -> (Self, Vec<f64>, Vec<f64>) {
        let attr = |n: Option<&E<'_>>, k| n.and_then(|a| number(&a.get(k)));
        let scaling = e.and_then(|a| a.child("scaling"));
        let min = attr(scaling, "min");
        let max = attr(scaling, "max");
        if let Some(base) = attr(scaling, "logBase").filter(|b| *b >= 2.) {
            let base = base.min(1000.);
            let low = min.filter(|v| *v > 0.).or(range.positive).unwrap_or(1.);
            let high = max
                .filter(|v| *v > 0.)
                .or(range.hi.filter(|v| *v > 0.))
                .unwrap_or(base);
            let cap = (300. / base.log10()).floor() as i32;
            let first = ((low.log(base) + 1e-12).floor() as i32).clamp(-cap, cap - 1);
            let last = ((high.log(base) - 1e-12).ceil() as i32).clamp(first + 1, cap);
            let stride = ((last - first) as usize).div_ceil(TICKS - 1).max(1);
            let ticks = (first..=last)
                .step_by(stride)
                .map(|i| base.powi(i))
                .collect();
            return (
                Self {
                    lo: base.powi(first),
                    hi: base.powi(last),
                    log: true,
                },
                ticks,
                vec![],
            );
        }
        let (begin, end, unit) = range.linear(anchor, percent);
        let lo = min.unwrap_or(begin);
        let mut hi = max.unwrap_or(end);
        if hi <= lo {
            hi = lo + 1f64.max(lo.abs() * 1e-12);
        }
        let span = hi - lo;
        let step = attr(e, "majorUnit").filter(|v| *v > 0.).unwrap_or_else(|| {
            if min.is_some() || max.is_some() {
                nice(span / 6.)
            } else {
                unit
            }
        });
        let step = step.max(span / (TICKS - 1) as f64).max(1e-300);
        let minor = attr(e, "minorUnit")
            .filter(|v| *v > 0.)
            .unwrap_or(step / 5.);
        let ticks = |unit: f64| {
            let n = ((span / unit + 1e-9).floor() as usize).min(TICKS - 1);
            (0..=n).map(|k| lo + k as f64 * unit).collect()
        };
        (
            Self { lo, hi, log: false },
            ticks(step),
            ticks(if span / minor > (TICKS - 1) as f64 {
                step
            } else {
                minor
            }),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tick {
    In,
    Out,
    Cross,
    None,
}
impl Tick {
    fn from(e: Option<&E<'_>>, name: &str, default: Self) -> Self {
        match e.map(|v| v.get(name)).as_deref() {
            Some("none") => Self::None,
            Some("in") => Self::In,
            Some("cross") => Self::Cross,
            Some("out") => Self::Out,
            _ => default,
        }
    }
    fn outside(self) -> bool {
        matches!(self, Self::Out | Self::Cross)
    }
}
#[derive(Clone, Copy, Debug)]
enum Cross {
    Automatic,
    Min,
    Max,
    At(f64),
}
struct Ticks {
    style: Tick,
    points: Vec<f32>,
    grid: Option<Line>,
}
struct Axis {
    horizontal: bool,
    high: bool,
    reversed: bool,
    visible: bool,
    cross: Cross,
    scale: Option<Scale>,
    labels: Vec<(f32, Text)>,
    label_side: Option<bool>,
    title: Option<Title>,
    line: Line,
    major: Ticks,
    minor: Ticks,
}
struct Positions {
    scale: Option<Scale>,
    labels: Vec<(f32, String)>,
    major: Vec<f32>,
    minor: Vec<f32>,
}
impl Positions {
    fn categories(e: Option<&E<'_>>, g: &Plot, n: usize, on_ticks: bool) -> Self {
        let step = e.and_then(|e| e.num("tickLblSkip")).unwrap_or(1).max(1) as usize;
        let labels = (0..n)
            .step_by(step.max(n.div_ceil(TICKS)))
            .map(|i| (position(i, n, on_ticks), g.category(i)))
            .collect();
        Self {
            scale: None,
            labels,
            major: (0..=n.min(TICKS)).map(|i| i as f32 / n as f32).collect(),
            minor: vec![],
        }
    }
    fn numeric(e: Option<&E<'_>>, range: Range, anchor: bool, percent: bool, source: &str) -> Self {
        let (scale, major, minor) = Scale::resolve(range, e, anchor, percent);
        let fmt = e.and_then(|e| e.child("numFmt"));
        let pattern = fmt.map(|node| node.attr("formatCode")).unwrap_or_default();
        let linked = fmt.is_none_or(|f| !matches!(f.attr("sourceLinked").as_ref(), "0" | "false"));
        let mut code = if pattern.is_empty() || linked && pattern.eq_ignore_ascii_case("general") {
            source
        } else {
            &pattern
        };
        if percent && (code.is_empty() || code.eq_ignore_ascii_case("general")) {
            code = "0%";
        }
        let labels = major
            .iter()
            .filter_map(|v| Some((scale.fraction(*v)?, format_number(code, *v))))
            .collect();
        let major = major
            .into_iter()
            .filter_map(|v| scale.fraction(v))
            .collect();
        let minor = minor
            .into_iter()
            .filter_map(|v| scale.fraction(v))
            .collect();
        Self {
            scale: Some(scale),
            labels,
            major,
            minor,
        }
    }
}

fn position(i: usize, n: usize, on_ticks: bool) -> f32 {
    if on_ticks && n > 1 {
        i as f32 / (n - 1) as f32
    } else {
        (i as f32 + 0.5) / n as f32
    }
}

impl Axis {
    fn read(
        e: Option<&E<'_>>,
        p: Positions,
        horizontal: bool,
        font: &Arc<Font>,
        sheet: &mut Sheet<'_>,
    ) -> Self {
        let props = e.and_then(|a| a.child("spPr"));
        let style = labels::font(&font.fmt, e.and_then(|a| a.child("txPr")), sheet);
        let title = Title::read(e.and_then(|a| a.child("title")), "", &font.fmt, sheet);
        let line = Line::read(props, &sheet.theme, AXIS).unwrap_or_else(|| Line::new(AXIS, 0.75));
        let reversed = e
            .and_then(|a| a.child("scaling"))
            .is_some_and(|s| s.get("orientation") == "maxMin");
        let high = e.is_some_and(|a| matches!(a.get("axPos").as_ref(), "t" | "r"));
        let visible = e.is_none_or(|a| a.flag("delete") != Some(true));
        let label_side = match e.map(|a| a.get("tickLblPos")).as_deref() {
            Some("low") => Some(false),
            Some("high") => Some(true),
            _ => None,
        };
        let labels = if !visible || e.is_some_and(|a| a.get("tickLblPos") == "none") {
            vec![]
        } else {
            p.labels
                .into_iter()
                .filter(|(_, s)| !s.is_empty())
                .map(|(v, s)| (v, Text::new(&style, &s)))
                .collect()
        };
        let grid = |name, col, width| {
            let g = e?.child(name)?;
            Some(
                Line::read(g.child("spPr"), &sheet.theme, col)
                    .unwrap_or_else(|| Line::new(col, width)),
            )
        };
        let mut major_grid = grid("majorGridlines", GRID, 0.75);
        if e.is_none() && p.scale.is_some() {
            major_grid = Some(Line::new(GRID, 0.75));
        }
        let major = Ticks {
            style: Tick::from(e, "majorTickMark", Tick::Out),
            points: p.major,
            grid: major_grid,
        };
        let minor = Ticks {
            style: Tick::from(e, "minorTickMark", Tick::None),
            points: p.minor,
            grid: grid("minorGridlines", [237, 237, 237, 255], 0.5),
        };
        let cross = if let Some(v) = e.and_then(|a| number(&a.get("crossesAt"))) {
            Cross::At(v)
        } else {
            match e.map(|a| a.get("crosses")).as_deref() {
                Some("min") => Cross::Min,
                Some("max") => Cross::Max,
                _ => Cross::Automatic,
            }
        };
        Self {
            horizontal,
            high,
            visible,
            cross,
            scale: p.scale,
            reversed,
            line,
            major,
            minor,
            title,
            labels,
            label_side,
        }
    }
    fn extent(&self) -> f32 {
        self.labels
            .iter()
            .take(64)
            .map(|(_, t)| if self.horizontal { t.height } else { t.width })
            .fold(0., f32::max)
    }
    fn need(&self) -> f32 {
        if !self.visible {
            return 0.;
        }
        let extra = if self.major.style.outside() { 4. } else { 0. };
        let labels = if self.labels.is_empty() {
            0.
        } else {
            self.extent() + if self.horizontal { 4. } else { 6. }
        };
        labels + extra + self.title.as_ref().map_or(0., |t| t.height + 5.)
    }
    fn coordinate(&self, r: Rect, t: f32) -> f32 {
        let v = if self.reversed { 1. - t } else { t };
        if self.horizontal {
            r.x + v * r.w
        } else {
            r.bottom() - v * r.h
        }
    }
    fn edge(&self, r: Rect, high: bool) -> f32 {
        if self.horizontal {
            if high { r.y } else { r.bottom() }
        } else if high {
            r.right()
        } else {
            r.x
        }
    }
    fn baseline(&self, r: Rect, partner: &Self) -> f32 {
        let t = match partner.cross {
            Cross::Min => Some(0.),
            Cross::Max => Some(1.),
            Cross::At(v) => partner.scale.as_ref().and_then(|s| s.fraction(v)),
            Cross::Automatic => partner
                .scale
                .as_ref()
                .filter(|s| s.lo < 0. && s.hi > 0.)
                .and_then(|s| s.fraction(0.)),
        };
        t.map_or(self.edge(r, self.high), |t| {
            partner.coordinate(r, t.clamp(0., 1.))
        })
    }
    fn point(&self, v: f32, cross: f32) -> Point {
        if self.horizontal {
            Point::new(v, cross)
        } else {
            Point::new(cross, v)
        }
    }
    fn grid(&self, out: &mut Vec<Node>, r: Rect) {
        if !self.visible {
            return;
        }
        for ticks in [&self.minor, &self.major] {
            if let Some(line) = &ticks.grid {
                for &t in &ticks.points {
                    let v = self.coordinate(r, t);
                    line.segment(
                        out,
                        self.point(v, self.edge(r, false)),
                        self.point(v, self.edge(r, true)),
                    );
                }
            }
        }
    }
    fn draw(&mut self, c: &mut Chart, r: Rect, base: f32) {
        if !self.visible {
            return;
        }
        let extent = self.extent();
        let sign = |high| if high == self.horizontal { -1. } else { 1. };
        let dir = sign(self.high);
        self.line.segment(
            &mut c.nodes,
            self.point(self.coordinate(r, 0.), base),
            self.point(self.coordinate(r, 1.), base),
        );
        for (ticks, len) in [(&self.major, 4.), (&self.minor, 2.5)] {
            let (from, to) = match ticks.style {
                Tick::In => (-dir * len, 0.),
                Tick::Out => (0., dir * len),
                Tick::Cross => (-dir * len * 0.6, dir * len * 0.6),
                Tick::None => continue,
            };
            for &t in &ticks.points {
                let v = self.coordinate(r, t);
                self.line.segment(
                    &mut c.nodes,
                    self.point(v, base + from),
                    self.point(v, base + to),
                );
            }
        }
        let origin = self.label_side.map_or(base, |h| self.edge(r, h));
        let side = sign(self.label_side.unwrap_or(self.high));
        let gap = if self.major.style.outside() { 5. } else { 3. };
        if let Some(title) = self.title.take() {
            let transform = if self.horizontal {
                let top = self.edge(r, self.high) + dir * (extent + 9.)
                    - if self.high { title.height } else { 0. };
                Matrix::translate(r.x + r.w * 0.5, top)
            } else {
                let x = if self.high { r.right() } else { r.x };
                Matrix::translate(
                    x + dir * (extent + 10. + title.height * 0.5),
                    r.y + r.h * 0.5,
                ) * Matrix::rotate(dir * FRAC_PI_2)
                    * Matrix::translate(0., -title.height * 0.5)
            };
            title.draw(c, transform);
        }
        let mut labels = std::mem::take(&mut self.labels);
        if self.horizontal && self.reversed {
            labels.reverse();
        }
        let mut last = f32::NEG_INFINITY;
        for (pos, text) in labels {
            let v = self.coordinate(r, pos);
            if self.horizontal {
                let left = v - text.width * 0.5;
                if left >= last + 3. {
                    last = left + text.width;
                    let top = origin + side * gap - if side < 0. { text.height } else { 0. };
                    text.place(c, left, top)
                }
            } else if (v - last).abs() >= text.height * 0.85 {
                last = v;
                let top = v - text.height * 0.5;
                let left = origin + side * gap - if side < 0. { text.width } else { 0. };
                text.place(c, left, top)
            }
        }
    }
}

pub(super) struct Axes {
    category: Axis,
    value: Axis,
    on_ticks: bool,
    pub horizontal: bool,
    pub count: usize,
}

impl Axes {
    pub fn new(
        g: &Plot,
        plots: &[Plot],
        area: &E<'_>,
        font: &Arc<Font>,
        sheet: &mut Sheet<'_>,
    ) -> Self {
        let plot = g.source;
        let horizontal = plot.get("barDir") == "bar";
        let xy = matches!(plot.name, "scatterChart" | "bubbleChart");
        let mut anchor = false;
        let mut percent = false;
        let mut count = 1;
        let mut range = Range::default();
        let mut xs = Range::default();
        let mut categories = g;
        for part in plots.iter().filter(|p| p.axes == g.axes) {
            if categories.categories.is_empty() && !part.categories.is_empty() {
                categories = part;
            }
            count = count.max(part.n);
            anchor |= matches!(
                part.source.name,
                "barChart" | "bar3DChart" | "areaChart" | "area3DChart" | "radarChart"
            );
            percent |= part.percent;
            if part.stacked {
                for &v in part.totals.iter().flatten() {
                    range.add(v);
                }
            } else {
                for s in &part.data {
                    for v in s.values.iter().flatten() {
                        range.add(*v);
                    }
                    if xy {
                        if s.xs.is_empty() {
                            xs.add(1.);
                            xs.add(s.values.len() as f64);
                        } else {
                            for x in s.xs.iter().flatten() {
                                xs.add(*x);
                            }
                        }
                    }
                }
            }
        }
        let attached = |e: &&E<'_>| {
            g.axes.is_none_or(|ids| {
                e.get("axId")
                    .parse::<u32>()
                    .is_ok_and(|id| ids.contains(&id))
            })
        };
        let val = area
            .all("valAx")
            .take(16)
            .filter(attached)
            .find(|a| !xy || !matches!(a.get("axPos").as_ref(), "b" | "t"))
            .or_else(|| area.child("valAx"));
        let cat = if xy {
            area.all("valAx")
                .take(16)
                .filter(attached)
                .find(|a| matches!(a.get("axPos").as_ref(), "b" | "t"))
        } else {
            area.all("catAx")
                .chain(area.all("dateAx"))
                .take(16)
                .find(attached)
                .or_else(|| area.child("catAx"))
                .or_else(|| area.child("dateAx"))
        };
        let on_ticks = val.is_some_and(|e| e.get("crossBetween") == "midCat");
        let x_pos = if xy {
            Positions::numeric(cat, xs, false, false, "")
        } else {
            Positions::categories(cat, categories, count, on_ticks)
        };
        let source = plot
            .all("ser")
            .take(MAX_SERIES)
            .find_map(|s| {
                s.child("val")
                    .or_else(|| s.child("yVal"))?
                    .find("formatCode")
            })
            .map_or("", |e| e.text.as_ref());
        let y_pos = Positions::numeric(val, range, anchor, percent, source);
        let mut category = Axis::read(cat, x_pos, !horizontal, font, sheet);
        if cat.is_none() {
            category.major.grid = None;
        }
        let value = Axis::read(val, y_pos, horizontal, font, sheet);
        Self {
            category,
            value,
            horizontal,
            count,
            on_ticks,
        }
    }
    pub fn rect(&self, work: Rect) -> Rect {
        let [mut left, mut top, mut right, mut bottom] = [6f32; 4];
        for a in [&self.category, &self.value] {
            let space = match (a.horizontal, a.high) {
                (true, false) => &mut bottom,
                (true, true) => &mut top,
                (false, false) => &mut left,
                (false, true) => &mut right,
            };
            *space = space.max(a.need());
        }
        inset(
            work,
            left.min(work.w * 0.35),
            top.min(work.h * 0.3),
            right.min(work.w * 0.35),
            bottom.min(work.h * 0.3),
        )
    }
    pub fn grid(&self, out: &mut Chart, r: Rect) {
        self.category.grid(&mut out.nodes, r);
        self.value.grid(&mut out.nodes, r);
    }
    pub fn draw(&mut self, out: &mut Chart, r: Rect) {
        let cat = self.category.baseline(r, &self.value);
        let val = self.value.baseline(r, &self.category);
        self.category.draw(out, r, cat);
        self.value.draw(out, r, val);
    }
    pub fn category(&self, r: Rect, s: &Series, i: usize) -> Option<f32> {
        let t = if let Some(scale) = &self.category.scale {
            let x = if s.xs.is_empty() {
                (i + 1) as f64
            } else {
                s.xs.get(i).copied().flatten()?
            };
            scale.fraction(x)?
        } else {
            position(i, self.count, self.on_ticks)
        };
        Some(self.category.coordinate(r, t))
    }
    pub fn value(&self, r: Rect, v: f64) -> Option<f32> {
        Some(
            self.value
                .coordinate(r, self.value.scale.as_ref()?.fraction(v)?),
        )
    }
    pub fn base(&self, r: Rect) -> f32 {
        let scale = self.value.scale.as_ref().expect("numeric value axis");
        let v = 0f64.clamp(scale.lo, scale.hi);
        self.value(r, v)
            .unwrap_or_else(|| self.value.coordinate(r, 0.))
    }
    pub fn point(&self, category: f32, value: f32) -> Point {
        self.category.point(category, value)
    }
    pub fn radar(self) -> (f64, f64, Vec<(f32, Text)>) {
        let scale = self.value.scale.expect("numeric value axis");
        (scale.lo, scale.hi, self.value.labels)
    }
}

#[cfg(test)]
pub(super) fn auto_scale(anchor: bool, percent: bool, lo: f64, hi: f64) -> (f64, f64, f64) {
    let mut range = Range::default();
    range.add(lo);
    range.add(hi);
    range.linear(anchor, percent)
}
#[cfg(test)]
impl Axes {
    pub(super) fn snapshot(&self) -> original_word_chart::Axis {
        let v = &self.value;
        let scale = v.scale.as_ref().unwrap();
        original_word_chart::Axis {
            lo: scale.lo,
            hi: scale.hi,
            ticks: v.major.points.clone(),
            minor: v.minor.points.len(),
            category: [
                self.category.major.points.len(),
                self.category.minor.points.len(),
            ],
            reversed: v.reversed,
            on_ticks: self.on_ticks,
            cross: if let Cross::At(x) = v.cross {
                Some(x)
            } else {
                None
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn scale(xml: &str, values: &[f64], anchor: bool) -> (Scale, Vec<f64>, Vec<f64>) {
        let e = node::tree(xml).unwrap();
        let mut range = Range::default();
        for &v in values {
            range.add(v);
        }
        Scale::resolve(range, Some(&e), anchor, false)
    }
    #[test]
    fn zero_anchor_and_narrow_range_use_different_scales() {
        let (a, t, _) = scale("<valAx/>", &[18., 58.], false);
        assert_eq!((a.lo, a.hi, t.len()), (0., 70., 8));
        let (b, _, _) = scale("<valAx/>", &[93., 96.], false);
        assert!(b.lo > 90. && b.lo <= 93. && b.hi >= 96.);
        let (bar, _, _) = scale("<valAx/>", &[93., 96.], true);
        assert_eq!(bar.lo, 0.);
        let (negative, _, _) = scale("<valAx/>", &[-12., -18.], true);
        assert_eq!(negative.hi, 0.);
        assert!(negative.lo < -18.);
    }
    #[test]
    fn logarithmic_axes_ignore_non_positive_points() {
        let (a, t, minor) = scale(
            r#"<valAx><scaling><logBase val="10"/></scaling></valAx>"#,
            &[-1., 0., 1., 2., 50.],
            false,
        );
        assert_eq!(t, [1., 10., 100.]);
        assert!(minor.is_empty() && a.fraction(-1.).is_none() && a.fraction(0.).is_none());
        assert_eq!(a.fraction(10.), Some(0.5));
    }
    #[test]
    fn hostile_tick_units_and_reversed_limits_stay_finite() {
        for limits in [
            r#"<min val="120"/><max val="-20"/>"#,
            r#"<min val="-1e19"/><max val="-1e19"/>"#,
            r#"<min val="NaN"/><max val="inf"/>"#,
        ] {
            let xml = format!(
                r#"<valAx><scaling>{limits}</scaling><majorUnit val="1e-300"/><minorUnit val="1e-308"/></valAx>"#
            );
            let (a, t, minor) = scale(&xml, &[1., 2., 3.], false);
            assert!(a.hi > a.lo && t.len() <= TICKS && minor.len() <= TICKS);
            assert!(t.iter().all(|v| a.fraction(*v).is_some()));
        }
    }
}
