//! Measure with the same quantised advances as the document body. Chart
//! text is drawn at an explicit baseline, never wrapped into a text box.
use super::*;
use std::collections::HashSet;

pub(super) struct Text {
    pub font: Arc<Font>,
    pub glyphs: Vec<lines::Glyph>,
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
}
impl Text {
    pub fn new(font: &Arc<Font>, text: &str) -> Self {
        let s = bounded(text, 256);
        let glyphs = font.shape(&s);
        let width = lines::pt(glyphs.iter().map(lines::Glyph::units).sum());
        let [ascent, descent, _] = font.metrics();
        Self {
            font: font.clone(),
            glyphs,
            width,
            height: ascent + descent,
            ascent,
        }
    }
    pub fn place(self, c: &mut Chart, x: f32, top: f32) {
        let y = top + self.ascent;
        c.put(self, Matrix::translate(lines::quant(x), y))
    }
    pub fn centered(self, c: &mut Chart, at: Point, r: Rect) {
        let pos = self.center(at, r);
        c.put(self, pos);
    }
    fn center(&self, at: Point, r: Rect) -> Matrix {
        let w = self.width.min(r.w);
        let h = self.height.min(r.h);
        let x = (at.x - w * 0.5).clamp(r.x, (r.right() - w).max(r.x));
        let top = (at.y - h * 0.5).clamp(r.y, (r.bottom() - h).max(r.y));
        Matrix::translate(lines::quant(x), top + self.ascent)
    }
}

pub(in crate::formats::docx) fn font(
    base: &Format,
    props: Option<&E<'_>>,
    sheet: &mut Sheet<'_>,
) -> Arc<Font> {
    let mut fmt = base.clone();
    if let Some(pr) = props.and_then(|e| e.find("rPr").or_else(|| e.find("defRPr"))) {
        if let Some(n) = pr.number("sz") {
            fmt.size = (n * 0.02).round().clamp(4., 160.) * 0.5;
        }
        if let Some(f) = pr.child("latin") {
            let family = f.attr("typeface");
            if !family.starts_with('+') && !family.is_empty() && family.len() <= 256 {
                fmt.family = style::key(&family);
            }
        }
        if !pr.attr("b").is_empty() {
            fmt.style.bold = matches!(pr.attr("b").as_ref(), "1" | "true" | "on");
        }
        if !pr.attr("i").is_empty() {
            fmt.style.italic = matches!(pr.attr("i").as_ref(), "1" | "true" | "on");
        }
        fmt.color = draw::solid(pr, &sheet.theme).unwrap_or(fmt.color);
    }
    sheet.font(fmt)
}

pub(super) struct Title {
    lines: Vec<Text>,
    pub height: f32,
}
impl Title {
    pub fn read(
        e: Option<&E<'_>>,
        default: &str,
        base: &Format,
        sheet: &mut Sheet<'_>,
    ) -> Option<Self> {
        if e.is_some_and(|node| node.flag("delete") == Some(true)) {
            return None;
        }
        let mut lines = vec![];
        if let Some(rich) = e.and_then(|t| t.find("rich")) {
            for p in rich.all("p").take(32) {
                let text = p.words();
                if !text.is_empty() {
                    lines.push(Text::new(&font(base, Some(p), sheet), &text));
                }
            }
        }
        if lines.is_empty() {
            let s = e.and_then(|t| t.find("v")).map_or(default, |v| &v.text);
            if s.is_empty() {
                return None;
            }
            lines.push(Text::new(&font(base, e, sheet), s));
        }
        let height = lines.iter().map(|l| l.height * 1.15).sum();
        Some(Self { lines, height })
    }
    pub fn draw(self, c: &mut Chart, m: Matrix) {
        let mut y = 0.;
        for line in self.lines {
            let at = m * Matrix::translate(-line.width * 0.5, y + line.ascent);
            y += line.height * 1.15;
            c.put(line, at);
        }
    }
}

pub(super) fn heading(
    c: &mut Chart,
    graphs: &[Plot],
    chart: &E<'_>,
    sheet: &mut Sheet<'_>,
    base: &Arc<Font>,
    work: &mut Rect,
) {
    let e = chart.child("title");
    if e.is_none() && chart.flag("autoTitleDeleted") != Some(false) {
        return;
    }
    let g = &graphs[0];
    let name = if graphs.len() == 1 && g.data.len() == 1 && !g.data[0].name.is_empty() {
        &g.data[0].name
    } else if e.is_some() {
        "Chart Title"
    } else {
        ""
    };
    let mut fmt = base.fmt.clone();
    fmt.style.bold = true;
    fmt.size = fmt.size.max(14.);
    if let Some(title) = Title::read(e, name, &fmt, sheet) {
        let h = title.height;
        title.draw(c, Matrix::translate(work.x + work.w * 0.5, work.y));
        if e.is_none_or(|t| t.flag("overlay") != Some(true)) {
            *work = inset(*work, 0., h + 6., 0., 0.);
        }
    }
}

struct Key {
    group: usize,
    index: usize,
    text: Text,
}
impl Key {
    fn width(&self) -> f32 {
        14. + self.text.width
    }
    fn height(&self) -> f32 {
        self.text.height.max(9.)
    }
    fn draw(self, c: &mut Chart, graphs: &[Plot], x: f32, cy: f32) {
        let g = &graphs[self.group];
        let i = self.index;
        let s = &g.data[if g.pie { 0 } else { i }];
        if g.line {
            let default = Line::round(s.color, 1.5);
            s.line.as_ref().unwrap_or(&default).segment(
                &mut c.nodes,
                Point::new(x, cy),
                Point::new(x + 10., cy),
            );
            s.marker
                .legend()
                .draw(&mut c.nodes, Point::new(x + 5., cy), s.color);
        } else {
            let size = (self.height() * 0.65).clamp(4., 8.);
            let color = if g.pie {
                s.point(i, g.vary, &g.palette)
            } else {
                s.fill
            };
            painted(
                &mut c.nodes,
                Path::rect(Rect::new(x, cy - size * 0.5, size, size)),
                color,
                if g.pie { None } else { s.line.as_ref() },
            );
        }
        let top = cy - self.text.height * 0.5;
        self.text.place(c, x + 14., top);
    }
}

pub(super) fn legend(
    c: &mut Chart,
    graphs: &[Plot],
    lg: &E<'_>,
    sheet: &mut Sheet<'_>,
    base: &Arc<Font>,
    work: &mut Rect,
) {
    let deleted: HashSet<_> = lg
        .all("legendEntry")
        .take(MAX_SERIES)
        .filter(|e| e.flag("delete") == Some(true))
        .filter_map(|e| e.num("idx"))
        .collect();
    let font = font(&base.fmt, lg.child("txPr"), sheet);
    let mut keys = vec![];
    let mut ordinal = 0;
    for (group, g) in graphs.iter().enumerate() {
        let n = if g.pie {
            g.categories.len().max(g.n)
        } else {
            g.data.len()
        };
        for index in 0..n.min(MAX_SERIES) {
            let id = ordinal;
            ordinal += 1;
            if deleted.contains(&id) {
                continue;
            }
            let text = if g.pie {
                g.category(index)
            } else if g.data[index].name.is_empty() {
                format!("Series {}", id + 1)
            } else {
                g.data[index].name.clone()
            };
            keys.push(Key {
                group,
                index,
                text: Text::new(&font, &text),
            });
        }
    }
    if keys.is_empty() {
        return;
    }
    let pos = lg.get("legendPos");
    let overlay = lg.flag("overlay") == Some(true);
    let r = *work;
    if matches!(pos.as_ref(), "b" | "t") {
        let mut rows = vec![];
        let mut row = Vec::new();
        let mut width = 0.;
        let max = (r.w - 6.).max(40.);
        for key in keys {
            if !row.is_empty() && width + 10. + key.width() > max {
                rows.push((width, row));
                row = vec![];
                width = 0.;
            }
            if !row.is_empty() {
                width += 10.;
            }
            width += key.width();
            row.push(key);
        }
        rows.push((width, row));
        let height = |row: &[Key]| row.iter().map(Key::height).fold(10., f32::max);
        let h = (3. + rows.iter().map(|(_, row)| height(row) + 3.).sum::<f32>()).min(0.3 * r.h);
        let top = if pos == "t" { r.y } else { r.bottom() - h };
        c.background(lg, &sheet.theme, Rect::new(r.x, top, r.w, h), EMPTY);
        let mut y = top + 3.;
        for (w, row) in rows {
            let rh = height(&row);
            if y + rh > r.bottom() + 1. {
                break;
            }
            let mut x = r.x + ((r.w - w) * 0.5).max(3.);
            for key in row {
                let advance = key.width() + 10.;
                key.draw(c, graphs, x, y + rh * 0.5);
                x += advance;
            }
            y += rh + 3.;
        }
        if !overlay {
            *work = if pos == "t" {
                inset(r, 0., h + 4., 0., 0.)
            } else {
                inset(r, 0., 0., 0., h + 4.)
            };
        }
    } else {
        let w = (6. + keys.iter().map(Key::width).fold(0., f32::max)).min(r.w * 0.35);
        let h = (3. + keys.iter().map(|k| k.height() + 3.).sum::<f32>()).min(r.h);
        let x = if pos == "l" { r.x } else { r.right() - w };
        let y = if pos == "tr" {
            r.y
        } else {
            r.y + (r.h - h) * 0.5
        };
        c.background(lg, &sheet.theme, Rect::new(x, y, w, h), EMPTY);
        let mut top = y + 3.;
        for key in keys {
            let height = key.height();
            if top + height > y + h + 1. {
                break;
            }
            key.draw(c, graphs, x + 3., top + height * 0.5);
            top += height + 3.;
        }
        if !overlay {
            *work = if pos == "l" {
                inset(r, w + 4., 0., 0., 0.)
            } else {
                inset(r, 0., 0., w + 4., 0.)
            };
        }
    }
}

fn general(v: f64) -> String {
    if v.abs() < 1e-12 {
        "0".to_owned()
    } else if !(1e-4..1e11).contains(&v.abs()) {
        format!("{v:.2e}")
    } else {
        format!("{v:.6}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    }
}

// Limit both the input pattern and precision. Never use an unbounded
// decimal width from a package. Unsupported codes fall back to General.
pub(super) fn format_number(code: &str, v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let code = code.trim();
    if code.is_empty() || code.chars().nth(255).is_some() || code.eq_ignore_ascii_case("general") {
        return general(v);
    }
    let mut sections = vec![Vec::new()];
    let mut chars = code.chars();
    let mut quoted = false;
    while let Some(ch) = chars.next() {
        let row = sections.last_mut().unwrap();
        match ch {
            '"' => quoted = !quoted,
            '\\' if !quoted => {
                if let Some(c) = chars.next() {
                    row.push((c, false));
                }
            }
            ';' if !quoted => {
                if sections.len() == 3 {
                    break;
                }
                sections.push(vec![]);
            }
            '[' if !quoted => {
                // Locale tags can also supply a literal currency symbol.
                let tag: String = chars.by_ref().take_while(|&c| c != ']').collect();
                if let Some(currency) = tag.strip_prefix('$') {
                    row.extend(
                        currency
                            .chars()
                            .take_while(|&c| c != '-')
                            .map(|c| (c, false)),
                    );
                }
            }
            _ => row.push((ch, !quoted)),
        }
    }
    let index = if v < 0. && sections.len() >= 2 {
        1
    } else if v == 0. && sections.len() >= 3 {
        2
    } else {
        0
    };
    let tokens = &sections[index];
    let digit = |t: &(char, bool)| t.1 && matches!(t.0, '#' | '0' | '?');
    let Some(start) = tokens.iter().position(digit) else {
        if let Some(date) = date::serial(tokens, v) {
            return date;
        }
        if index > 0 && !tokens.is_empty() && tokens.iter().all(|t| !t.1) {
            return tokens.iter().map(|t| t.0).collect();
        }
        return general(v);
    };
    let end = tokens.iter().rposition(digit).unwrap();
    if !tokens[start..=end]
        .iter()
        .all(|t| digit(t) || matches!(t, ('.' | ',', true)))
    {
        return general(v);
    }
    let core: String = tokens[start..=end].iter().map(|t| t.0).collect();
    let (int, frac) = core.split_once('.').unwrap_or((&core, ""));
    let decimals = frac.len().min(30);
    let required = frac.bytes().filter(|c| *c == b'0').count().min(decimals);
    let powers = tokens.iter().filter(|t| **t == ('%', true)).count().min(8);
    // Grouping commas occur inside the digit pattern. Each unquoted
    // comma immediately following it scales by one thousand.
    let scale = tokens[end + 1..]
        .iter()
        .take_while(|t| **t == (',', true))
        .count();
    let val = v.abs() * 100f64.powi(powers as i32) / 1000f64.powi(scale.min(100) as i32);
    let fixed = format!("{val:.decimals$}");
    let (digits, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let width = int.bytes().filter(|&ch| ch == b'0').count().min(30);
    let digits = format!("{digits:0>width$}");
    let mut out = if v < 0. && index == 0 {
        "-".to_owned()
    } else {
        String::new()
    };
    out.extend(tokens[..start].iter().map(|t| t.0));
    for (i, c) in digits.chars().enumerate() {
        if i != 0 && int.contains(',') && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    let keep = required.max(fraction.trim_end_matches('0').len());
    if keep > 0 {
        out.push('.');
        out.push_str(&fraction[..keep]);
    }
    out.extend(tokens[end + 1 + scale..].iter().map(|t| t.0));
    out
}

pub(super) enum Position {
    Point(Point),
    Bar(Rect, bool),
    Pie {
        center: Point,
        direction: Point,
        outer: f32,
        inner: f32,
        sweep: f32,
    },
}

pub(super) struct Datum<'a> {
    pub series: &'a Series,
    pub index: usize,
    pub fraction: Option<f64>,
}

pub(super) struct DataLabels {
    value: bool,
    category: bool,
    series: bool,
    percent: bool,
    code: String,
    separator: String,
    deleted: HashSet<i32>,
    font: Arc<Font>,
    pos: String,
}

impl DataLabels {
    pub fn read(
        e: &E<'_>,
        source: Option<&E<'_>>,
        base: &Arc<Font>,
        sheet: &mut Sheet<'_>,
    ) -> Option<Self> {
        let on = |name| e.flag(name) == Some(true);
        let (value, category, series, percent) = (
            on("showVal"),
            on("showCatName"),
            on("showSerName"),
            on("showPercent"),
        );
        if on("delete") || !(value || category || series || percent) {
            return None;
        }
        let mut fmt = base.fmt.clone();
        if e.child("txPr").is_none() {
            fmt.size = (fmt.size - 1.).max(7.);
        }
        let code = e
            .child("numFmt")
            .map(|f| f.attr("formatCode"))
            .filter(|s| !s.is_empty())
            .or_else(|| source?.find("formatCode").map(|n| n.text.clone()))
            .unwrap_or_default();
        let separator = e
            .child("separator")
            .map(|s| s.text.as_ref())
            .filter(|s| !s.is_empty())
            .unwrap_or(", ");
        let deleted = e
            .all("dLbl")
            .take(MAX_POINTS)
            .filter(|t| t.flag("delete") == Some(true))
            .filter_map(|t| t.num("idx"))
            .collect();
        Some(Self {
            value,
            category,
            series,
            percent,
            deleted,
            font: font(&fmt, e.child("txPr"), sheet),
            code: if code.chars().nth(255).is_some() {
                "General".into()
            } else {
                code.into_owned()
            },
            separator: bounded(separator, 32),
            pos: e.get("dLblPos").chars().take(12).collect(),
        })
    }
    #[cfg(test)]
    pub(super) fn options(&self) -> (&str, &str) {
        (&self.code, &self.separator)
    }
    pub fn outside(&self) -> bool {
        self.pos == "outEnd"
    }
    pub fn draw(&self, c: &mut Chart, plot: Rect, graph: &Plot, datum: Datum<'_>, point: Position) {
        let Datum {
            series,
            index: i,
            fraction,
        } = datum;
        if c.data_labels >= 500 {
            c.warn("chart data labels truncated");
            return;
        }
        if self.deleted.contains(&(i as i32)) {
            return;
        }
        let Some(v) = series.values.get(i).copied().flatten() else {
            return;
        };
        let mut parts = Vec::with_capacity(4);
        if self.series && !series.name.is_empty() {
            parts.push(series.name.clone());
        }
        if self.category {
            let category = graph.category(i);
            if !category.is_empty() {
                parts.push(category);
            }
        }
        if self.value {
            parts.push(format_number(
                &self.code,
                if matches!(point, Position::Pie { .. }) {
                    v.abs()
                } else {
                    v
                },
            ));
        }
        if self.percent
            && let Some(f) = fraction
        {
            parts.push(format_number("0%", f));
        }
        if parts.is_empty() {
            return;
        }
        let label = Text::new(&self.font, &parts.join(&self.separator));
        let (w, h) = (label.width, label.height);
        let pos = self.pos.as_str();
        let at = match point {
            Position::Pie {
                center,
                direction,
                outer,
                inner,
                sweep,
            } => {
                let d = match pos {
                    "ctr" => (outer + inner) * 0.5,
                    "inEnd" => inner + (outer - inner) * 0.72,
                    "outEnd" => outer * 1.12,
                    _ if sweep.to_degrees() >= 25. => (outer + inner) * 0.62,
                    _ => outer * 1.12,
                };
                center + direction * d
            }
            Position::Point(p) => {
                p + match pos {
                    "ctr" => Point::new(0., 0.),
                    "l" => Point::new(-w * 0.5 - 4., 0.),
                    "r" => Point::new(w * 0.5 + 4., 0.),
                    "b" => Point::new(0., h * 0.5 + 4.),
                    _ => Point::new(0., -h * 0.5 - 4.),
                }
            }
            Position::Bar(b, horizontal) => {
                let middle = Point::new(b.x + b.w * 0.5, b.y + b.h * 0.5);
                let (half, offset, dir) = if horizontal {
                    (b.w * 0.5, w * 0.6, Point::new(1., 0.))
                } else {
                    (b.h * 0.5, h * 0.6, Point::new(0., -1.))
                };
                let dist = match pos {
                    "ctr" => 0.,
                    "inEnd" => half - offset,
                    "inBase" => offset - half,
                    _ => half + offset + 2.,
                };
                middle + dir * if v < 0. { -dist } else { dist }
            }
        };
        let matrix = label.center(at, plot);
        c.label(label, matrix, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chart_dates_handle_the_1900_boundary_and_time_tokens() {
        assert_eq!(format_number("yyyy-mm-dd", 1.), "1900-01-01");
        assert_eq!(format_number("yyyy-mm-dd", 59.), "1900-02-28");
        for n in [60., 61.] {
            assert_eq!(format_number("yyyy-mm-dd", n), "1900-03-01");
        }
        assert_eq!(
            format_number("mmm d, yyyy hh:mm:ss", 45292.5),
            "Jan 1, 2024 12:00:00"
        );
    }
    #[test]
    fn chart_numbers_preserve_units_and_bound_precision() {
        assert_eq!(format_number("General", 0.1500000000004), "0.15");
        assert_eq!(format_number("0.0%", 0.375), "37.5%");
        assert_eq!(format_number(r#""$"#, 12.), "12");
        assert_eq!(
            format_number("$#,##0.00;[Red]($#,##0.00)", -1234.567),
            "($1,234.57)"
        );
        assert_eq!(format_number(r#"0.0##" km""#, 3.5), "3.5 km");
        assert_eq!(format_number(&"0".repeat(4096), 1.), "1");
    }
}
