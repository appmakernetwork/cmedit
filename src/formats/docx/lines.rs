//! Shape a paragraph and fit the line at the last permitted break.
//! Quantise advances at 1/64 twip, as on the document's page grid.
use super::{model::*, *};
use crate::vector::{Matrix, Pixel, Rect};
use crate::width::char_width;

#[derive(Clone, Copy)]
pub struct Glyph {
    pub ch: char,
    pub advance: f32,
}
#[derive(Clone)]
pub enum Op {
    Text(Arc<Font>, Arc<[Glyph]>, bool),
    Field(Field, Arc<Font>),
    Object(Arc<Object>),
    Fill(Rect, Pixel),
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
                Op::Text(_, run, _) => run.len() * 8,
                _ => 0,
            }
    }
}
#[derive(Clone)]
pub struct Slot {
    pub items: std::ops::Range<usize>,
    pub cuts: std::ops::Range<usize>,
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
pub fn quant(x: f32) -> f32 {
    (x * 1280.).round() / 1280.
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
            + self.fmt.size
                * match self.fmt.script {
                    1 => 0.35,
                    -1 => -0.14,
                    _ => 0.,
                }
    }
    pub fn metrics(&self) -> [f32; 3] {
        let m = &self.face.metrics;
        let [a, d, g] = if m.use_typo && m.typo[0] >= 0. && m.typo[1] <= 0. {
            [m.typo[0], -m.typo[1], m.typo[2].max(0.)]
        } else {
            let a = m.ascent.max(m.win[0]).max(0.);
            let d = (-m.descent).max(-m.win[1]).max(0.);
            [
                a,
                d,
                (m.line_gap - (a - m.ascent) - (d + m.descent)).max(0.),
            ]
        };
        let size = self.size();
        let shift = self.shift();
        [
            quant(a * size) + shift,
            quant(d * size) - shift,
            quant(g * size),
        ]
    }
    pub fn display(&self, c: char) -> (char, f32) {
        let small = self.fmt.small && c.is_lowercase();
        let ch = if self.fmt.caps || small {
            c.to_uppercase().next().unwrap_or(c)
        } else {
            c
        };
        (
            ch,
            if small {
                self.size() * 0.8
            } else {
                self.size()
            },
        )
    }
    pub fn advance(&self, c: char) -> f32 {
        if matches!(c, '\u{ad}' | '\u{200b}' | '\u{2060}' | '\u{feff}') || char_width(c) == 0 {
            return 0.;
        }
        let (ch, size) = self.display(c);
        let a = self.face.glyph(ch).map_or_else(
            || {
                if char_width(ch) == 2 {
                    1.
                } else {
                    self.face.advance(0)
                }
            },
            |id| self.face.advance(id),
        );
        quant((a * size * self.fmt.scale + self.fmt.spacing).max(0.))
    }
    fn kern(&self, left: char, right: char) -> f32 {
        if self.fmt.kern <= 0. || self.fmt.size < self.fmt.kern {
            return 0.;
        }
        let (l, size) = self.display(left);
        let (r, _) = self.display(right);
        if let (Some(a), Some(b)) = (self.face.glyph(l), self.face.glyph(r)) {
            quant(self.face.pair_adjustment(a, b) * size * self.fmt.scale)
        } else {
            0.
        }
    }
    pub fn shape(&self, s: &str) -> Vec<Glyph> {
        let mut out: Vec<Glyph> = vec![];
        for c in s.chars() {
            if let Some(prev) = out.last_mut() {
                prev.advance += self.kern(prev.ch, c)
            }
            out.push(Glyph {
                ch: c,
                advance: self.advance(c),
            })
        }
        out
    }
}
#[derive(Clone, Copy)]
enum Unit<'a> {
    Char(char),
    Tab,
    Break(Break),
    Field(Field),
    Object(&'a Arc<Object>),
    Note(i32),
}
#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: Unit<'a>,
    font: &'a Arc<Font>,
    width: f32,
}
impl Atom<'_> {
    fn space(self) -> bool {
        matches!(self.kind, Unit::Char(' ' | '\u{200b}'))
    }
    fn allowed(self, next: Option<&Self>) -> bool {
        let Unit::Char(c) = self.kind else {
            return true;
        };
        if matches!(c, ' ' | '-' | '\u{2010}' | '\u{ad}' | '\u{200b}') {
            return true;
        }
        if let Some(Atom {
            kind: Unit::Char(other),
            ..
        }) = next
        {
            if char_width(*other) == 0
                || matches!(c, '\u{a0}' | '\u{2011}')
                || matches!(*other, '\u{a0}' | '\u{2011}')
            {
                return false;
            }
            if char_width(c) == 2 || char_width(*other) == 2 {
                return !"（［｛〈《「『【〔〖〘〚‘“".contains(c)
                    && !"、。，．！：；？）］｝〉》」』】〕〗〙〛’”ー".contains(*other);
            }
        }
        false
    }
}
fn units<'a>(p: &'a Paragraph, label: &str, limit: &mut usize) -> Result<Vec<Atom<'a>>> {
    let mut all = vec![];
    for run in &p.runs {
        let font = &run.font;
        let single = |kind, width| Atom { kind, font, width };
        match &run.content {
            Inline::Text(text) => {
                if text.len() > *limit || all.len().saturating_add(text.len()) > 512000 {
                    return Err("DOCX paragraph limit");
                }
                *limit -= text.len();
                let mut chars = text.chars().peekable();
                while let Some(ch) = chars.next() {
                    let w = font.advance(ch) + chars.peek().map_or(0., |&r| font.kern(ch, r));
                    all.push(single(Unit::Char(ch), w))
                }
            }
            Inline::Tab => all.push(single(Unit::Tab, 0.)),
            Inline::Break(b) => all.push(single(Unit::Break(*b), 0.)),
            Inline::Field(k, cached) => {
                let txt = if *k == Field::Page { label } else { cached };
                all.push(single(
                    Unit::Field(*k),
                    font.shape(txt).iter().map(|g| g.advance).sum(),
                ))
            }
            Inline::Object(o) if o.float.is_none() => all.push(single(Unit::Object(o), o.w)),
            Inline::Note(i) => all.push(single(Unit::Note(*i), 0.)),
            _ => (),
        }
    }
    Ok(all)
}
fn next_tab(p: &ParagraphStyle, x: f32, interval: f32, rest: &[Atom<'_>]) -> (f32, Option<char>) {
    let mut tab = p.tabs.iter().find(|t| t.x > x + 0.01).copied();
    if p.indent[2] < 0. && p.indent[0] > x + 0.01 && tab.is_none_or(|t| t.x > p.indent[0]) {
        tab = Some(Tab {
            x: p.indent[0],
            ..Default::default()
        })
    }
    let t = tab.unwrap_or_else(|| Tab {
        x: ((x / interval).floor() + 1.) * interval,
        ..Default::default()
    });
    let mut tail = 0.;
    if t.align != Align::Left {
        for a in rest.iter().take(4096) {
            if matches!(a.kind, Unit::Tab | Unit::Break(_))
                || t.align == Align::Decimal && matches!(a.kind, Unit::Char('.'))
            {
                break;
            }
            tail += a.width
        }
    }
    if t.align == Align::Center {
        tail *= 0.5
    }
    ((t.x - x - tail).max(0.), t.leader)
}
fn measure(p: &Paragraph, atoms: &[Atom<'_>], last: bool, pitch: f32) -> (f32, f32, f32) {
    let mut metrics =
        if atoms.is_empty() || (last && atoms.iter().all(|a| matches!(a.kind, Unit::Note(_)))) {
            p.mark.metrics()
        } else {
            [0.; 3]
        };
    let mut obj = [0f32; 2];
    for a in atoms {
        if let Unit::Object(o) = a.kind {
            obj[0] = obj[0].max(o.h - o.descent);
            obj[1] = obj[1].max(o.descent)
        } else {
            let m = a.font.metrics();
            for i in 0..3 {
                metrics[i] = metrics[i].max(m[i])
            }
        }
    }
    let [ta, td, gap] = metrics.map(twip);
    let text = if atoms.iter().all(|a| matches!(a.kind, Unit::Object(_))) {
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
            let t = ((text * 20.).round() as i64 * k as i64 / 240) as f32 / 20.;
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
pub struct Area<'a> {
    pub width: f32,
    pub tab: f32,
    pub pitch: f32,
    pub label: &'a str,
    pub x: f32,
    pub y: f32,
    pub obstacles: &'a [(Rect, Wrap)],
}
impl Area<'_> {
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
                Wrap::Square => {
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
fn line_end(
    atoms: &[Atom<'_>],
    p: &ParagraphStyle,
    x: f32,
    right: f32,
    tab: f32,
) -> (usize, Option<Break>) {
    let shrink = matches!(p.align, Align::Justify | Align::Distribute);
    let mut end = 0;
    let mut at = x;
    let mut spaces = 0.;
    for (i, &a) in atoms.iter().enumerate() {
        if let Unit::Break(k) = a.kind {
            return (i + 1, Some(k));
        }
        let advance = if matches!(a.kind, Unit::Tab) {
            next_tab(p, at, tab, &atoms[i + 1..]).0
        } else {
            a.width
        };
        if !a.space() && at + advance > right + spaces + 0.001 && i > 0 {
            return (if end > 0 { end } else { i }, None);
        }
        at += advance;
        if shrink && a.space() {
            spaces += a.width * 0.25
        }
        if a.allowed(atoms.get(i + 1)) {
            end = i + 1
        }
    }
    (atoms.len(), None)
}
fn rules(out: &mut Vec<Item>, r: Rect, b: &Borders, first: bool, last: bool) {
    for (i, b) in b.iter().enumerate() {
        if b.width == 0. || i == 0 && !first || i == 2 && !last {
            continue;
        }
        for k in 0..if b.double { 2 } else { 1 } {
            let d = b.space + k as f32 * b.width * 1.5;
            let w = if b.double { b.width * 0.6 } else { b.width };
            let area = match i {
                0 => Rect::new(r.x, r.y - d - w, r.w, w),
                1 => Rect::new(r.right() + d, r.y, w, r.h),
                2 => Rect::new(r.x, r.bottom() + d, r.w, w),
                _ => Rect::new(r.x - d - w, r.y, w, r.h),
            };
            out.push(Item::fill(area, b.color));
        }
    }
}
pub fn frame(out: &mut Vec<Item>, r: Rect, b: &Borders) {
    rules(out, r, b, true, true)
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
    let atoms = units(p, area.label, fuel)?;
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
        let (n, end) = line_end(rest, st, start, right, area.tab);
        let (row, tail) = rest.split_at(n);
        let last = tail.is_empty() && !matches!(end, Some(Break::Line | Break::Column));
        let row = &row[..row.len() - usize::from(end.is_some())];
        let (height, baseline, trailing) = measure(p, row, last, area.pitch);
        let border_gap = |b: Border| if b.width > 0. { b.width + b.space } else { 0. };
        let gap = top - y + if first { border_gap(st.borders[0]) } else { 0. };
        let mut ops = vec![];
        let bounds = Rect::new(
            st.indent[0],
            gap,
            (area.width - st.indent[0] - st.indent[1]).max(0.),
            height,
        );
        if st.bg[3] != 0 {
            ops.push(Item::fill(bounds, st.bg))
        }
        rules(&mut ops, bounds, &st.borders, first, last);
        let mut at = start;
        let mut spaces = 0;
        let mut used = 0.;
        let mut len = 0;
        let mut jumps = Vec::new();
        for (i, &a) in row.iter().enumerate() {
            let advance = if matches!(a.kind, Unit::Tab) {
                let step = next_tab(st, at, area.tab, &row[i + 1..]);
                jumps.push(step);
                step.0
            } else {
                a.width
            };
            at += advance;
            if !a.space() {
                used = at - start;
                len = i + 1
            }
        }
        let extra = right - start - used;
        let mut x = start
            + match st.align {
                Align::Right => extra.max(0.),
                Align::Center => extra.max(0.) * 0.5,
                _ => 0.,
            };
        if st.align == Align::Justify {
            spaces = row[..len].iter().filter(|a| a.space()).count()
        }
        let per_word = if spaces != 0 && (!last && end.is_none() || extra < 0.) {
            extra / spaces as f32
        } else {
            0.
        };
        let per_char = if st.align == Align::Distribute && len > 1 {
            extra / (len - 1) as f32
        } else {
            0.
        };
        let mut tabs = jumps.into_iter();
        let base = baseline + gap;
        let mut i = 0;
        while i < row.len() {
            let a = row[i];
            let font = a.font.clone();
            match a.kind {
                Unit::Char(_) => {
                    let begin = x;
                    let mut glyphs = vec![];
                    while i < row.len() && Arc::ptr_eq(row[i].font, &font) {
                        let Unit::Char(mut c) = row[i].kind else {
                            break;
                        };
                        let mut advance = row[i].width;
                        if c == '\u{ad}' && i + 1 == row.len() && !last {
                            c = '-';
                            advance = font.advance(c)
                        }
                        if row[i].space() && i < len {
                            advance += per_word
                        }
                        if i + 1 < len {
                            advance += per_char
                        }
                        glyphs.push(Glyph { ch: c, advance });
                        x += advance;
                        i += 1
                    }
                    ops.push(Item::new(begin, base, Op::Text(font, glyphs.into(), true)));
                    continue;
                }
                Unit::Object(o) => ops.push(Item::new(
                    x,
                    base - o.h + o.descent,
                    Op::Object((*o).clone()),
                )),
                Unit::Field(Field::Page) => ops.push(Item::new(
                    x,
                    base,
                    Op::Text(font.clone(), font.shape(area.label).into(), true),
                )),
                Unit::Field(k) => ops.push(Item::new(x, base, Op::Field(k, font))),
                Unit::Note(n) => ops.push(Item::new(x, base, Op::Note(n))),
                Unit::Tab => {
                    let (step, leader) = tabs.next().unwrap_or_default();
                    if let Some(ch) = leader {
                        let advance = font.advance(ch).max(0.1);
                        let count = (step / advance).floor().min(1024.) as usize;
                        *fuel = fuel.checked_sub(count).ok_or("DOCX tab limit")?;
                        ops.push(Item::new(
                            x,
                            base,
                            Op::Text(font, vec![Glyph { ch, advance }; count].into(), false),
                        ))
                    }
                    x += step;
                    i += 1;
                    continue;
                }
                Unit::Break(_) => (),
            }
            x += a.width;
            i += 1
        }
        let extent = height + gap + if last { border_gap(st.borders[2]) } else { 0. };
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
