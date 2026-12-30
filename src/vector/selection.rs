//! Recover lines and columns in a glyph's writing direction. Both text
//! extraction and page selections use this layout. A selection retains
//! the original hard line breaks, while reflow can join wrapped prose.
use super::{PageGlyph, Point, Rect};
use crate::formats::Emphasis;
use std::ops::Range;

#[derive(Clone, Copy)]
struct Item<'a> {
    g: &'a PageGlyph,
}
impl Item<'_> {
    fn rect(self) -> Rect {
        upright(self.g.bounds, self.g.direction())
    }
    fn baseline(self) -> f32 {
        if matches!(self.g.direction(), 1 | 2) {
            -self.g.baseline
        } else {
            self.g.baseline
        }
    }
    fn size(self) -> f32 {
        self.g.axis.length()
    }
    fn space(self) -> bool {
        self.g.text.trim().is_empty()
    }
}
pub(crate) struct Line<'a> {
    items: Vec<Item<'a>>,
    pub bounds: Rect,
    pub baseline: f32,
    pub size: f32,
    pub fixed: bool,
    pub bold: bool,
}
fn upright(r: Rect, d: usize) -> Rect {
    match d {
        1 => Rect::new(r.y, -r.right(), r.h, r.w),
        2 => Rect::new(-r.right(), -r.bottom(), r.w, r.h),
        3 => Rect::new(-r.bottom(), r.x, r.h, r.w),
        _ => r,
    }
}
fn union(mut rs: impl Iterator<Item = Rect>) -> Rect {
    rs.next()
        .map_or_else(Rect::default, |r| rs.fold(r, Rect::union))
}
type Run = (Rect, Range<usize>);

/// Ignore titles spanning both columns while searching for a vertical
/// strip of white space. Depth two is at most four columns.
fn split(runs: &[Run], width: f32) -> Option<f32> {
    if runs.len() < 12 {
        return None;
    }
    let mut narrow = runs
        .iter()
        .filter(|(r, _)| r.w < 0.6 * width)
        .map(|(r, _)| *r);
    if narrow.clone().count() < 10 {
        return None;
    }
    let all = union(narrow.by_ref());
    let mut filled = [false; 100];
    let bin = |x: f32| (((x - all.x) * 100. / all.w.max(1.)) as usize).min(99);
    for (r, _) in runs {
        if r.w < 0.6 * width {
            filled[bin(r.x)..=bin(r.right())].fill(true)
        }
    }
    let mut first = 0;
    let mut best = None;
    for (i, &used) in filled.iter().enumerate() {
        if !used {
            continue;
        }
        if first > 8 && i <= 91 && i - first >= 5 && best.is_none_or(|(n, _)| i - first >= n) {
            best = Some((i - first, all.x + all.w * (first + i - 1) as f32 / 200.))
        }
        first = i + 1
    }
    let (_, cut) = best?;
    let left = runs.iter().filter(|(r, _)| r.x + r.w * 0.5 < cut).count();
    let n = left.min(runs.len() - left);
    (n >= 5 && n * 5 >= runs.len()).then_some(cut)
}
fn columns<'a>(
    items: &mut [Item<'a>],
    runs: Vec<Run>,
    width: f32,
    depth: u8,
    out: &mut Vec<Vec<Line<'a>>>,
) {
    if depth < 2
        && let Some(cut) = split(&runs, width)
    {
        let (a, b) = runs.into_iter().partition(|(r, _)| r.x + r.w * 0.5 < cut);
        columns(items, a, width, depth + 1, out);
        columns(items, b, width, depth + 1, out);
        return;
    }
    // With no split these are already all glyphs in this orientation.
    // Reorder that slice in place. Only a split needs a gathered subset.
    let mut subset;
    let mut rest = if depth == 0 {
        items
    } else {
        subset = Vec::with_capacity(runs.iter().map(|(_, range)| range.len()).sum());
        for (_, range) in runs {
            subset.extend_from_slice(&items[range]);
        }
        &mut subset[..]
    };
    rest.sort_by(|a, b| a.baseline().total_cmp(&b.baseline()));
    let mut lines = vec![];
    while let Some(&head) = rest.first() {
        let base = head.baseline();
        let mut size = head.size();
        let mut n = 1;
        while n < rest.len() && (rest[n].baseline() - base).abs() <= (size * 0.45).max(0.5) {
            size = size.max(rest[n].size());
            n += 1
        }
        let (row, tail) = rest.split_at_mut(n);
        rest = tail;
        row.sort_by(|a, b| a.rect().x.total_cmp(&b.rect().x));
        let mut line = Vec::<Item>::with_capacity(n);
        let mut fixed = false;
        for &x in row.iter() {
            if let Some(&prev) = line.last() {
                let tol = 0.1 * prev.size().max(1.);
                if (x.rect().x - prev.rect().x).abs() < tol
                    && (x.baseline() - prev.baseline()).abs() < tol
                    && x.g.text == prev.g.text
                {
                    continue;
                }
                fixed |= x.rect().x - prev.rect().right() >= size * 1.6;
            }
            if !line.is_empty() || !x.space() {
                line.push(x)
            }
        }
        while line.last().is_some_and(|g| g.space()) {
            line.pop();
        }
        if let Some(first) = line.first() {
            let bold = first.g.style.bold;
            lines.push(Line {
                bounds: union(line.iter().map(|x| x.rect())),
                items: line,
                baseline: base,
                size,
                fixed,
                bold,
            })
        }
    }
    if !lines.is_empty() {
        out.push(lines)
    }
}

pub(crate) fn layout(glyphs: &[PageGlyph], area: Option<Rect>) -> Vec<Vec<Line<'_>>> {
    let mut groups: [Vec<Item>; 4] = Default::default();
    let mut order = vec![];
    for g in glyphs {
        let r = g.bounds;
        if let Some(a) = area
            && !a.contains(Point::new(r.x + r.w * 0.5, r.y + r.h * 0.5))
        {
            continue;
        }
        if !r.x.is_finite() || !r.y.is_finite() || !r.right().is_finite() || !r.bottom().is_finite()
        {
            continue;
        }
        let d = g.direction();
        if groups[d].is_empty() {
            order.push(d)
        }
        groups[d].push(Item { g })
    }
    let mut out = vec![];
    for d in order {
        let items = &mut groups[d];
        let mut runs = vec![];
        let mut start = 0;
        for i in 1..=items.len() {
            let prev = items[i - 1];
            let tol = prev.size().max(1.) * 0.01;
            if let Some(&x) = items.get(i)
                && x.size() == prev.size()
                && (x.baseline() - prev.baseline()).abs() <= tol
                && (x.rect().x - prev.rect().right()).abs() <= tol
            {
                continue;
            }
            runs.push((union(items[start..i].iter().map(|x| x.rect())), start..i));
            start = i;
        }
        let width = union(runs.iter().map(|(r, _)| *r)).w;
        columns(items, runs, width, 0, &mut out);
    }
    out
}

pub(crate) fn ligature(c: char) -> Option<&'static str> {
    Some(match c {
        '\u{fb00}' => "ff",
        '\u{fb01}' => "fi",
        '\u{fb02}' => "fl",
        '\u{fb03}' => "ffi",
        '\u{fb04}' => "ffl",
        '\u{fb05}' | '\u{fb06}' => "st",
        _ => return None,
    })
}

impl Line<'_> {
    pub fn first_char(&self) -> Option<char> {
        self.items.first()?.g.text.chars().next()
    }
    pub fn visit(&self, mut emit: impl FnMut(char, Emphasis) -> bool) -> bool {
        let mut end = self.bounds.x;
        let mut space = false;
        let mut style = Emphasis::default();
        for x in &self.items {
            let g = x.g;
            let gap = x.rect().x - end;
            if gap >= self.size * 0.22
                && gap > 0.
                && !space
                && !g.text.starts_with(' ')
                && !emit(' ', style)
            {
                return false;
            }
            end = end.max(x.rect().right());
            style = g.style;
            for c in g.text.chars().filter(|c| !c.is_control()) {
                space = c == ' ';
                let Some(letters) = ligature(c) else {
                    if !emit(c, style) {
                        return false;
                    }
                    continue;
                };
                for ch in letters.chars() {
                    if !emit(ch, style) {
                        return false;
                    }
                }
            }
        }
        true
    }
}
pub fn text_in(glyphs: &[PageGlyph], area: Rect) -> (String, Vec<Rect>) {
    let mut text = String::new();
    let mut boxes = vec![];
    for lines in layout(glyphs, Some(area)) {
        if !text.is_empty() {
            text.push('\n')
        }
        for line in lines {
            if !text.is_empty() {
                text.push('\n')
            }
            boxes.push(union(
                line.items.iter().filter(|x| !x.space()).map(|x| x.g.bounds),
            ));
            if !line.visit(|c, _| {
                text.push(c);
                text.len() < 16 * 1024 * 1024
            }) {
                return (text, boxes);
            }
        }
    }
    (text, boxes)
}
