//! Shape a paragraph and fit the line at the last permitted break.
//! Quantise advances at 1/64 twip, as on the document's page grid.
use super::{model::*, *};
use crate::vector::{Matrix, Pixel, Point, Rect};
use crate::width::char_width;
pub(super) mod breaks;
mod horizontal;
use horizontal::LineWidth;

/// Store one character and its exact advance in eight bytes. Positions
/// accumulate in 64 bits so a very long sequence cannot wrap.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Glyph {
    pub ch: char,
    advance: i32,
}
impl Glyph {
    fn new(ch: char, advance: Twip64) -> Self {
        Self {
            ch,
            advance: advance.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        }
    }
    /// Source spans are computed on demand so paragraph checkpoints still
    /// retain eight bytes per scalar. Marks share their base's label.
    pub fn source_spans(glyphs: &[Self]) -> impl Iterator<Item = (usize, usize)> + '_ {
        let mut start = 0;
        glyphs.iter().enumerate().map(move |(i, g)| {
            if i > 0 && breaks::extends(g.ch) {
                return (start, 0);
            }
            start = i;
            let more = glyphs[i + 1..]
                .iter()
                .take_while(|next| breaks::extends(next.ch))
                .count();
            (i, 1 + more)
        })
    }
    pub fn units(&self) -> Twip64 {
        self.advance.into()
    }
    pub fn width(&self) -> f32 {
        pt(self.units())
    }
}
/// The selectable band is shared by every run on the line. The drawn
/// baseline may additionally move for superscripts, subscripts and fields.
#[derive(Clone, Copy)]
pub struct Band {
    pub baseline: f32,
    pub height: f32,
    pub adjusted: Option<Align>,
}
#[derive(Clone, Copy)]
pub enum TextRole {
    Body(Band),
    Field(Band, f32),
    Leader(Band),
    Drawing,
}
#[derive(Clone)]
pub enum Op {
    Text(Arc<Font>, Arc<[Glyph]>, TextRole),
    Field(Field, Arc<Font>, Band, f32),
    Object(Arc<Object>),
    Fill(Rect, Pixel),
    Rule(Point, Point, Border),
    Note(i32),
}
#[derive(Clone)]
pub struct Item {
    pub m: Matrix,
    pub op: Op,
}
impl Item {
    pub fn new(x: f32, y: f32, op: Op) -> Self {
        Self {
            m: Matrix::translate(x, y),
            op,
        }
    }
    pub fn fill(r: Rect, color: Pixel) -> Self {
        Self::new(0., 0., Op::Fill(r, color))
    }
    pub fn at(&self, m: Matrix) -> Self {
        Self {
            m: m * self.m,
            op: self.op.clone(),
        }
    }
    pub fn cost(&self) -> usize {
        size_of::<Self>()
            + match &self.op {
                Op::Text(_, run, _) => std::mem::size_of_val(&**run),
                _ => 0,
            }
    }
}
#[derive(Clone)]
pub struct Slot {
    pub items: std::ops::Range<usize>,
    pub cuts: std::ops::Range<usize>,
    pub row_span: usize,
    /// Lower edge suppressed at an interior seam, needed when the row splits.
    pub fragment_bottom: (f32, f32, Border),
    pub inset: f32,
    pub height: f32,
}
#[derive(Clone, Default)]
pub struct Line {
    pub height: f32,
    /// Extra leading below the final text baseline, and paragraph space
    /// to restore if this story is followed by another note on this page.
    pub trailing: f32,
    pub after: f32,
    pub ops: Vec<Item>,
    pub end: Option<Break>,
    pub header: bool,
    pub cuts: Vec<(f32, f32)>,
    pub slots: Vec<Slot>,
    pub consumed: usize,
    pub inset: f32,
    pub split: bool,
    pub line: usize,
}
impl Line {
    pub fn cost(&self) -> usize {
        size_of::<Self>() + self.ops.iter().map(Item::cost).sum::<usize>()
    }
}
/// Word layout uses 64 subdivisions of a twip, or 1280 per point.
/// Keep cumulative widths and division remainders on that grid. Rounding
/// halves to even here matters for common 2048-unit TrueType faces.
type Twip64 = i64;
pub(super) fn grid(x: f32) -> Twip64 {
    units::grid(f64::from(x))
}
pub(super) fn pt(x: Twip64) -> f32 {
    units::points(x) as f32
}
pub(super) fn quant(x: f32) -> f32 {
    pt(grid(x))
}

#[test]
fn truetype_half_units_round_to_the_even_advance() {
    // 11 pt at 2048 units per em makes an advance of four design units
    // land exactly halfway between 27 and 28 subdivisions of a twip.
    assert_eq!(grid(11. * 4. / 2048.), 28);
    assert_eq!(grid(11. * 12. / 2048.), 82);
    assert_eq!(grid(-11. * 12. / 2048.), -82);
}

fn twip(x: f32) -> f32 {
    (x * 20.).round() / 20.
}
impl Font {
    pub fn size(&self) -> f32 {
        if self.fmt.script != 0 {
            quant(self.fmt.size * 0.58)
        } else {
            self.fmt.size
        }
    }
    pub fn shift(&self) -> f32 {
        self.fmt.shift
            + quant(
                self.fmt.size
                    * match self.fmt.script {
                        1 => 0.35,
                        -1 => -0.14,
                        _ => 0.,
                    },
            )
    }
    pub fn metrics(&self) -> [f32; 3] {
        let m = &self.face.metrics;
        let [a, d, g] = if m.use_typo && m.typo[0] >= 0. && m.typo[1] <= 0. && m.typo[0] > m.typo[1]
        {
            [m.typo[0], -m.typo[1], m.typo[2].max(0.)]
        } else {
            let a = m.ascent.max(m.win[0]).max(0.);
            let d = (-m.descent).max(-m.win[1]).max(0.);
            if a + d == 0. {
                // A malformed embedded face must not collapse a line.
                [0.8, 0.2, 0.]
            } else {
                [
                    a,
                    d,
                    (m.line_gap - (a - m.ascent) - (d + m.descent)).max(0.),
                ]
            }
        };
        // Superscripts and subscripts change the glyph origin and em.
        // Keep the paragraph's baseline grid on the surrounding run.
        let size = self.fmt.size.max(0.);
        [quant(a * size), quant(d * size), quant(g * size)]
    }
    /// The line must accommodate the actual raised/lowered ink. Keep
    /// this separate from run metrics and the shared selection baseline.
    pub(super) fn ink_metrics(&self) -> [f32; 3] {
        let mut m = self.metrics();
        let shift = self.shift();
        if shift != 0. && self.fmt.size > 0. {
            let k = self.size() / self.fmt.size;
            m[0] = quant(m[0] * k) + shift;
            m[1] = (quant(m[1] * k) - shift).max(0.);
        }
        m
    }
    pub fn display(&self, c: char) -> (char, f32) {
        if let Some(symbols) = self.fmt.symbols {
            if ('\u{f020}'..='\u{f0ff}').contains(&c) && self.face.glyph(c).is_some() {
                return (c, self.size());
            }
            if let Some(exact) = symbols.mapped(c) {
                let ch = symbols
                    .candidates(c)
                    .find(|&ch| self.face.glyph(ch).is_some())
                    .unwrap_or(exact);
                return (ch, self.size());
            }
        }
        let small = self.fmt.small && c.is_lowercase();
        let ch = if self.fmt.caps || small {
            c.to_uppercase().next().unwrap_or(c)
        } else {
            c
        };
        (
            ch,
            if small {
                quant(self.size() * 0.8)
            } else {
                self.size()
            },
        )
    }
    /// Multiple ink glyphs can belong to one selectable source scalar.
    pub(super) fn letters(&self, c: char) -> impl Iterator<Item = char> {
        let first = self.display(c).0;
        let extra = (self.fmt.symbols.is_none()
            && !c.is_ascii()
            && (self.fmt.caps || self.fmt.small && c.is_lowercase()))
        .then(|| c.to_uppercase().skip(1));
        std::iter::once(first).chain(extra.into_iter().flatten())
    }
    pub(super) fn advance(&self, c: char, next: Option<char>) -> Twip64 {
        if matches!(
            c,
            '\u{2028}' | '\u{2029}' | '\u{ad}' | '\u{200b}' | '\u{2060}' | '\u{feff}'
        ) || char_width(c) == 0
        {
            return 0;
        }
        let (ch, size) = self.display(c);
        if !c.is_ascii()
            && (self.fmt.small || self.fmt.caps)
            && self.fmt.symbols.is_none()
            && c.to_uppercase().nth(1).is_some()
        {
            let mut letters = self.letters(c).peekable();
            let mut total = 0;
            while let Some(letter) = letters.next() {
                let right = letters
                    .peek()
                    .map(|&other| (other, size))
                    .or_else(|| next.map(|r| self.display(r)));
                total += self.letter_advance(letter, size, right);
            }
            return total.min(1 << 31);
        }
        self.letter_advance(ch, size, next.map(|r| self.display(r)))
    }
    pub(super) fn letter_advance(&self, ch: char, size: f32, next: Option<(char, f32)>) -> Twip64 {
        let id = self.face.glyph(ch).unwrap_or(0);
        let width = self.face.advance(id);
        // Face metrics are f32. Scale them onto the layout grid at
        // that precision before resolving half-unit ties. Widening a
        // rounded small-cap size first can move every subsequent glyph.
        let width = if id == 0 { width.clamp(0.5, 1.) } else { width };
        let mut advance = (width * size * 1280.).round_ties_even() as Twip64;
        if self.fmt.kern > 0.
            && self.fmt.size >= self.fmt.kern
            && let Some((right, sz)) = next
            && sz == size
            && let Some(other) = self.face.glyph(right)
        {
            advance += grid(self.face.pair_adjustment(id, other) * size);
        }
        if self.fmt.scale != 1. {
            let scale = (self.fmt.scale * 100.).round() as i64;
            advance = (advance * scale + 50).div_euclid(100);
        }
        (advance + grid(self.fmt.spacing)).clamp(0, 1 << 31)
    }
    pub fn shape(&self, s: &str) -> Vec<Glyph> {
        let mut out = Vec::new();
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            out.push(Glyph::new(ch, self.advance(ch, chars.peek().copied())))
        }
        out
    }
}
#[derive(Clone, Copy)]
enum Unit<'a> {
    Char(char),
    Tab(Option<PositionTab>),
    Break(Break),
    Field(Field),
    Object(&'a Arc<Object>),
    Note(i32),
}
#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: Unit<'a>,
    allowed: bool,
    font: &'a Arc<Font>,
    width: Twip64,
}
impl Atom<'_> {
    fn space(self) -> bool {
        matches!(self.kind, Unit::Char(' '))
    }
}
#[derive(Clone, Copy)]
enum Boundary {
    None,
    Allowed,
    Required(Option<Break>),
}

/// Whether the row may end before atom i. Explicit breaks still belong
/// to the line they terminate, including a final hard break.
fn boundary(atoms: &[Atom<'_>], i: usize) -> Boundary {
    let prev = i.checked_sub(1).and_then(|n| atoms.get(n));
    if let Some(Atom {
        kind: Unit::Break(kind),
        ..
    }) = prev
    {
        Boundary::Required(Some(*kind))
    } else if i == atoms.len() {
        Boundary::Required(None)
    } else if prev.is_some_and(|a| a.allowed) {
        Boundary::Allowed
    } else {
        Boundary::None
    }
}
fn units<'a>(p: &'a Paragraph, page: PageNumber<'_>, limit: &mut usize) -> Result<Vec<Atom<'a>>> {
    let mut all = vec![];
    for run in &p.runs {
        let font = &run.font;
        let single = |kind, width| Atom {
            kind,
            font,
            width,
            allowed: false,
        };
        match &run.content {
            Inline::Text(text) => {
                if text.len() > *limit || all.len().saturating_add(text.len()) > 512000 {
                    return Err("DOCX paragraph limit");
                }
                *limit -= text.len();
                let mut chars = text.chars().peekable();
                while let Some(ch) = chars.next() {
                    let w = font.advance(ch, chars.peek().copied());
                    all.push(single(Unit::Char(ch), w))
                }
            }
            Inline::Tab(t) => all.push(single(Unit::Tab(*t), 0)),
            Inline::Break(b) => all.push(single(Unit::Break(*b), 0)),
            Inline::Field(k, cached) => {
                let number;
                let txt = if k.kind == FieldKind::Page {
                    number = page.label(k.format);
                    number.as_str()
                } else if cached.is_empty() {
                    // Reserve width for uncached page counts in the layout
                    // only. The model must preserve the empty field value.
                    "999"
                } else {
                    cached.as_ref()
                };
                all.push(single(
                    Unit::Field(*k),
                    font.shape(txt).iter().map(Glyph::units).sum(),
                ))
            }
            Inline::Object(o) if o.float.is_none() => all.push(single(Unit::Object(o), grid(o.w))),
            Inline::Note(i) => all.push(single(Unit::Note(*i), 0)),
            _ => (),
        }
    }
    breaks::mark(&mut all, p.style.breaks.as_deref());
    Ok(all)
}
/// DocModel.line240Of rounds at 1/64 twip. The paragraph fitter
/// follows Word in truncating both natural and scaled text to twips.
fn contrast(font: Arc<Font>, bg: Pixel) -> Arc<Font> {
    let [r, g, b, a] = if font.fmt.bg[3] > 0 { font.fmt.bg } else { bg };
    if !font.fmt.explicit_color
        && font.fmt.color == BLACK
        && a >= 128
        && 299 * r as u32 + 587 * g as u32 + 114 * (b as u32) < 128000
    {
        let mut fmt = font.fmt.clone();
        fmt.color = WHITE;
        Arc::new(Font {
            face: font.face.clone(),
            fmt,
        })
    } else {
        font
    }
}
pub(super) fn auto_height(text: f32, k: i32, whole_twips: bool) -> f32 {
    let ratio = i64::from(k.clamp(1, 31680));
    let n = grid(text);
    pt(if whole_twips {
        (n.div_euclid(64) * ratio).div_euclid(240) * 64
    } else {
        (n * ratio + 120).div_euclid(240)
    })
}
fn measure(p: &Paragraph, atoms: &[Atom<'_>], last: bool, pitch: f32) -> (f32, f32, f32) {
    let mut metrics =
        if atoms.is_empty() || (last && atoms.iter().all(|a| matches!(a.kind, Unit::Note(_)))) {
            p.mark.metrics()
        } else {
            [0.; 3]
        };
    let mut obj = [0f32; 2];
    let mut previous = None;
    for a in atoms {
        if let Unit::Object(o) = a.kind {
            obj[0] = obj[0].max(o.h - o.descent);
            obj[1] = obj[1].max(o.descent)
        } else if previous.is_none_or(|font| !Arc::ptr_eq(font, a.font)) {
            // Metrics depend on the run, not its number of characters.
            previous = Some(a.font);
            let m = a.font.ink_metrics();
            for i in 0..3 {
                metrics[i] = metrics[i].max(m[i])
            }
        }
    }
    let [ta, td, gap] = metrics.map(twip);
    let text = if previous.is_none() {
        p.mark.metrics().map(twip).iter().sum::<f32>()
    } else {
        ta + td + gap
    };
    let asc = ta.max(twip(obj[0]));
    let natural = asc + td.max(twip(obj[1])) + gap;
    let (h, base) = match p.style.leading {
        Leading::Exact(x) => (x, asc + gap + (x - natural) * asc / natural.max(0.1)),
        Leading::AtLeast(x) => (x.max(natural), asc + gap + (x - natural).max(0.)),
        Leading::Auto(k) => {
            let t = auto_height(text, k, true);
            (natural + t - text, asc + gap)
        }
    };
    let snap = if pitch > 0. && p.style.snap && !matches!(p.style.leading, Leading::Exact(_)) {
        (h / pitch).ceil() * pitch
    } else {
        h
    };
    let baseline = base + (snap - h) * 0.5;
    (
        snap.max(1.),
        baseline,
        (snap - baseline - td.max(twip(obj[1]))).max(0.),
    )
}
#[derive(Clone, Copy)]
pub struct PageNumber<'a> {
    pub value: usize,
    pub format: &'a str,
}
impl PageNumber<'_> {
    fn label(self, format: FieldFormat) -> String {
        format.display(self.value, self.format)
    }
}
#[derive(Clone, Copy)]
pub struct Area<'a> {
    pub width: f32,
    pub rules: LineRules,
    pub pitch: f32,
    pub page: PageNumber<'a>,
    pub x: f32,
    pub y: f32,
    pub obstacles: &'a [(Rect, Wrap)],
}
impl Area<'_> {
    fn clear_below(self, clear: Break, y: f32) -> f32 {
        let mid = self.x + self.width * 0.5;
        let mut after = y;
        for (r, wrap) in self.obstacles {
            if matches!(wrap, Wrap::None) || r.y > self.y + y {
                continue;
            }
            if match clear {
                Break::ClearLeft => r.x < mid,
                Break::ClearRight => r.right() > mid,
                Break::ClearAll => true,
                _ => false,
            } {
                after = after.max(r.bottom() - self.y);
            }
        }
        after
    }
    fn bounds(self, mut y: f32, size: f32) -> (f32, f32, f32, Option<(f32, f32)>) {
        let mut next = None;
        let mut left: f32 = 0.;
        let mut right = self.width;
        for (r, kind) in self.obstacles {
            if r.y >= self.y + y + size || r.bottom() <= self.y + y {
                continue;
            }
            match kind {
                Wrap::None => (),
                Wrap::TopBottom => y = y.max(r.bottom() - self.y),
                Wrap::Square | Wrap::Tight => {
                    let a = r.x - self.x;
                    let b = r.right() - self.x;
                    if a - left > size * 2. && right - b > size * 2. {
                        next = Some((b, right));
                        right = a;
                    } else if a > self.width - b {
                        right = right.min(a)
                    } else {
                        left = left.max(b)
                    }
                    if right - left < size {
                        left = 0.;
                        right = self.width;
                        y = y.max(r.bottom() - self.y)
                    }
                }
            }
        }
        (y, left, right, next)
    }
}
pub fn rule(out: &mut Vec<Item>, a: Point, b: Point, border: Border) {
    if border.width > 0. {
        out.push(Item::new(0., 0., Op::Rule(a, b, border)));
    }
}
fn paragraph_frame(out: &mut Vec<Item>, r: Rect, b: &Borders, first: bool, last: bool) {
    let [tl, tr, br, bl] = r.corners();
    let [top, right, bottom, left] = b.map(|border| border.span() * 0.5);
    if first {
        let d = Point::new(0., top);
        rule(out, tl + d, tr + d, b[0])
    }
    if last {
        let d = Point::new(0., bottom);
        rule(out, bl - d, br - d, b[2])
    }
    let d = Point::new(left, 0.);
    rule(out, tl + d, bl + d, b[3]);
    let d = Point::new(right, 0.);
    rule(out, tr - d, br - d, b[1])
}
pub fn paragraph(p: &Paragraph, area: Area<'_>, fuel: &mut usize) -> Result<Vec<Line>> {
    continuation(p, area, fuel, 0)
}
pub fn continuation(
    p: &Paragraph,
    area: Area<'_>,
    fuel: &mut usize,
    skip: usize,
) -> Result<Vec<Line>> {
    let st = &p.style;
    let mut wrapped = Vec::new();
    let mut atoms = units(p, area.page, fuel)?;
    let available = (area.width - st.indent[0] - st.indent[1]).max(1.);
    for (i, atom) in atoms.iter().enumerate() {
        if let Unit::Object(o) = atom.kind
            && let Some(fitted) = math::fit_equation(o, available)
        {
            *fuel = fuel
                .checked_sub(fitted.boxes.len())
                .ok_or("DOCX equation work limit")?;
            wrapped.push((i, Arc::new(fitted)));
        }
    }
    for (i, o) in &wrapped {
        atoms[*i].kind = Unit::Object(o);
        atoms[*i].width = grid(o.w);
    }
    let mut rest = &atoms[skip.min(atoms.len())..];
    let mut stretch = None;
    let mut y = 0.;
    let mut lines = vec![];
    loop {
        if lines.len() >= 16384 {
            return Err("DOCX line limit");
        }
        let first = lines.is_empty() && skip == 0;
        let same = stretch.is_some();
        let (top, left, right, next) = if let Some((a, b)) = stretch.take() {
            (y, a, b, None)
        } else {
            area.bounds(y, st.run.size)
        };
        let start = left.max(st.indent[0]) + if first { st.indent[2] } else { 0. };
        let right = right.min(area.width - st.indent[1]).max(start + 1.);
        let measure_x = LineWidth::new(st, area, first, start, right);
        let (n, end) = measure_x.fit(rest);
        let (row, tail) = rest.split_at(n);
        let last = tail.is_empty()
            && match end {
                Some(Break::Line | Break::ClearLeft | Break::ClearRight | Break::ClearAll) => false,
                Some(Break::Column) => p.line == usize::MAX,
                Some(Break::Page) => p.line == usize::MAX || !area.rules.split_page_break,
                None => true,
            };
        let row = &row[..row.len() - usize::from(end.is_some())];
        let (height, baseline, trailing) = measure(p, row, last, area.pitch);
        let border_gap = |b: Border| b.span() + b.space;
        let gap = top - y + if first { border_gap(st.borders[0]) } else { 0. };
        let mut ops = vec![];
        let mut extent = height + gap + if last { border_gap(st.borders[2]) } else { 0. };
        if let Some(clear @ (Break::ClearLeft | Break::ClearRight | Break::ClearAll)) = end {
            extent = area.clear_below(clear, y + extent) - y;
        }
        let left = st.indent[0] - border_gap(st.borders[3]);
        let right = area.width - st.indent[1] + border_gap(st.borders[1]);
        let bounds = Rect::new(left, top - y, (right - left).max(0.), extent - (top - y));
        if st.bg[3] != 0 {
            ops.push(Item::fill(bounds, st.bg))
        }
        let (mut x, mut spacing, jumps) = measure_x.place(row, last, end.is_some());
        let mut tabs = jumps.into_iter();
        let base = baseline + gap;
        let band = Band {
            baseline,
            height,
            adjusted: spacing.adjusted(st.align),
        };
        let mut i = 0;
        while i < row.len() {
            let a = row[i];
            let font = a.font.clone();
            match a.kind {
                Unit::Char(_) => {
                    let begin = pt(x);
                    let mut glyphs = vec![];
                    while i < row.len() && Arc::ptr_eq(row[i].font, &font) {
                        let Unit::Char(mut c) = row[i].kind else {
                            break;
                        };
                        let mut advance = row[i].width;
                        if c == '\u{ad}' && i + 1 == row.len() && !last {
                            c = '-';
                            advance = font.advance(c, None)
                        }
                        advance += spacing.take(row[i], i);
                        glyphs.push(Glyph::new(c, advance));
                        x += advance;
                        i += 1
                    }
                    ops.push(Item::new(
                        begin,
                        base,
                        Op::Text(contrast(font, st.bg), glyphs.into(), TextRole::Body(band)),
                    ));
                    continue;
                }
                Unit::Object(o) => ops.push(Item::new(
                    pt(x),
                    base - o.h + o.descent,
                    Op::Object((*o).clone()),
                )),
                Unit::Field(Field {
                    kind: FieldKind::Page,
                    format,
                }) => ops.push(Item::new(
                    pt(x),
                    base,
                    Op::Text(
                        font.clone(),
                        font.shape(&area.page.label(format)).into(),
                        TextRole::Body(band),
                    ),
                )),
                Unit::Field(k) => ops.push(Item::new(
                    pt(x),
                    base,
                    Op::Field(k, font, band, pt(a.width)),
                )),
                Unit::Note(n) => ops.push(Item::new(pt(x), base, Op::Note(n))),
                Unit::Tab(_) => {
                    let (step, leader) = tabs.next().unwrap_or_default();
                    if let Some(ch) = leader
                        && let width = font.advance(ch, None)
                        && width > 0
                        && let count = (step / width).min(2000) as usize
                        && count > 0
                    {
                        *fuel = fuel.checked_sub(count).ok_or("DOCX tab limit")?;
                        // Fill the gap with whole glyphs, redistributing the
                        // remaining width evenly. Leaders aren't copied as text.
                        let advance = step / count as i64;
                        ops.push(Item::new(
                            pt(x),
                            base,
                            Op::Text(
                                font,
                                vec![Glyph::new(ch, advance); count].into(),
                                TextRole::Leader(band),
                            ),
                        ))
                    }
                    x += step;
                    i += 1;
                    continue;
                }
                Unit::Break(_) => (),
            }
            x += a.width + spacing.take(a, i);
            i += 1
        }
        paragraph_frame(&mut ops, bounds, &st.borders, first, last);
        if same && let Some(previous) = lines.last_mut() {
            let previous: &mut Line = previous;
            previous.height = previous.height.max(extent);
            previous.ops.append(&mut ops);
            previous.end = end;
            previous.consumed += n;
        } else {
            lines.push(Line {
                height: extent,
                trailing,
                ops,
                end,
                consumed: n,
                line: p.line,
                ..Default::default()
            });
        }
        if !last && end.is_none() && next.is_some() {
            stretch = next
        } else {
            y += lines.last().unwrap().height
        }
        rest = tail;
        if last {
            break;
        }
    }
    Ok(lines)
}

#[test]
fn line_clear_uses_the_requested_side_and_current_vertical_band() {
    let area = Area {
        width: 100.,
        x: 20.,
        y: 10.,
        rules: Default::default(),
        pitch: 0.,
        page: PageNumber {
            value: 1,
            format: "decimal",
        },
        obstacles: &[
            (Rect::new(20., 12., 20., 30.), Wrap::Square),
            (Rect::new(76., 12., 40., 50.), Wrap::Square),
            (Rect::new(22., 24., 40., 100.), Wrap::Square),
            (Rect::new(20., 12., 100., 200.), Wrap::None),
        ],
    };
    assert_eq!(area.clear_below(Break::ClearLeft, 10.), 32.);
    assert_eq!(area.clear_below(Break::ClearRight, 10.), 52.);
    assert_eq!(area.clear_below(Break::ClearAll, 10.), 52.);
    assert_eq!(area.clear_below(Break::ClearAll, 120.), 120.);
}

#[cfg(test)]
#[path = "../../../tests/original/word_shape.rs"]
pub(crate) mod original_word_shape;
