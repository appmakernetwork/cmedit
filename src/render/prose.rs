//! Proportional text rows, independent of transport and of screen location.
//! The full source is never retained by an uploaded row. A placement moves
//! or crops the same pixels during a fractional scroll.
use super::{Screen, Style, strips::empty, theme::Theme};
use crate::{
    buffer::Pos,
    editor::{Editor, thumb},
    formats::image::Image,
    lint::Severity,
    picture::{Point, font::Font, paint::Canvas},
    prose::{Glyph, Kind, Metrics, SCALE, View, markdown::*},
    vector::font::text::TextFaces,
};
use std::collections::HashMap;

type Color = [u8; 4];
fn mix(a: Color, b: Color, n: u32) -> Color {
    let f = |i: usize| ((a[i] as u32 * n + b[i] as u32 * (100 - n) + 50) / 100) as u8;
    [f(0), f(1), f(2), 255]
}
fn pixel(v: i64) -> i32 {
    (v as f64 / SCALE as f64).round_ties_even() as i32
}
fn rgb([r, g, b]: [u8; 3]) -> Color {
    [r, g, b, 255]
}
fn diagnostic(severity: Severity) -> Color {
    match severity {
        Severity::Error => [240, 75, 82, 255],
        Severity::Warning => [230, 165, 45, 255],
        Severity::Info => [84, 150, 245, 255],
    }
}
pub(super) fn visible(e: &Editor) -> Option<View<'_>> {
    if e.completion.is_some() {
        return None;
    }
    e.prose_view()
}

pub(super) fn guides(e: &Editor, v: View<'_>, s: &mut Screen) {
    let l = e.layout();
    let height = l.terminal_top.saturating_sub(l.top + usize::from(l.hbar));
    if l.vbar {
        let bar = v.track(height);
        if bar.length < height {
            for i in 0..height {
                let c = if (bar.start..bar.start + bar.length).contains(&i) {
                    '█'
                } else {
                    '│'
                };
                s.put(l.top + i, l.cols - 1, c, Style::Scroll)
            }
        }
    }
    if l.hbar {
        let y = l.terminal_top.saturating_sub(1);
        let total = v.widest();
        let width = l.view.width;
        s.fill(y, l.left, l.cols.saturating_sub(l.left), '─', Style::Scroll);
        if total > width {
            let (pos, len) = thumb(width, total, e.doc().left);
            s.fill(y, l.left + pos, len, '━', Style::Scroll)
        }
    }
    // The strip contains the only visible text caret.
    s.cursor = None;
}

#[derive(PartialEq, Eq)]
pub(super) struct Key {
    pub metrics: Metrics,
    pub height: usize,
    kind: Kind,
    theme: Theme,
    glyphs: Box<[Glyph]>,
    gutter: Option<(usize, bool)>,
    cursor: Option<(i32, i32)>,
    selection: Option<(i32, i32)>,
    issues: Box<[(Severity, i32, i32)]>,
    first: bool,
    last: bool,
    shift: usize,
}
impl Key {
    pub fn bytes(&self) -> usize {
        self.height * self.metrics.width * 4
            + size_of_val(&*self.glyphs)
            + size_of_val(&*self.issues)
    }
}
pub(super) struct Strip {
    pub key: Key,
    pub x: usize,
    pub y: usize,
    pub crop: usize,
    pub visible: usize,
    pub missing: bool,
}
pub(super) fn plan(e: &Editor, v: View<'_>, theme: Theme) -> Vec<Strip> {
    let m = v.metrics;
    let shift = v.scroll_x() as i64 * SCALE;
    let selection = e.doc().selection();
    let mut result = vec![];
    let show = e.focused
        && !e.terminal.focused
        && !e.explorer.focused
        && e.menu.is_none()
        && e.dialog.is_none()
        && e.explorer.modal.is_none()
        && e.picker.is_none()
        && e.settings.is_none();
    for item in v.visible() {
        let r = item.row();
        let line = item.line;
        let current = line == v.cursor.line;
        let first = item.index == 0;
        let last = item.last();
        let x = |col| pixel(r.x(col) - shift);
        let selected = selection.and_then(|(a, b)| {
            let l = Pos::new(line, r.start);
            let hi = Pos::new(line, r.end);
            if b <= l || a > hi || !last && a == hi {
                return None;
            }
            let from = if a <= l { r.start } else { a.col };
            let to = if b.line > line && last {
                m.width as i32
            } else if b >= hi {
                x(r.end)
            } else {
                x(b.col)
            };
            Some((x(from), to))
        });
        let cursor = if show && current && item.layout.row_at(v.cursor.col) == item.index {
            let left = x(v.cursor.col);
            let width = if e.doc().overwrite {
                (x(v.cursor.col + 1) - left).max(m.cell as i32 / 2)
            } else {
                2
            };
            Some((left, width))
        } else {
            None
        };
        let mut issues = vec![];
        for d in e.issues.at_line(line) {
            let (a, b) = d.span;
            if b <= r.start || (a >= r.end && (!last || a > r.end)) {
                continue;
            }
            let from = x(a.max(r.start));
            let to = x(b.min(r.end)).max(from + 2);
            if to > m.gutter as i32 && from < m.width as i32 {
                issues.push((d.severity, from, to));
            }
        }
        issues.sort_unstable_by(|a, b| b.cmp(a));
        let glyphs = r
            .glyphs
            .iter()
            .filter_map(|g| {
                let start = g.x - shift;
                let margin = g.size as i64 * SCALE;
                if start - margin > m.width as i64 * SCALE
                    || start + g.advance + margin < m.gutter as i64 * SCALE
                {
                    return None;
                }
                Some(Glyph { x: start, ..*g })
            })
            .collect();
        let height = item.layout.height;
        let y = item.y.max(0) as usize;
        let crop = (-item.y).max(0) as usize;
        let key = Key {
            metrics: m,
            height,
            kind: item.layout.kind,
            theme,
            glyphs,
            gutter: (first && m.gutter > 0).then_some((line + 1, current)),
            cursor,
            selection: selected,
            issues: issues.into_boxed_slice(),
            first,
            last,
            shift: v.scroll_x(),
        };
        result.push(Strip {
            key,
            x: v.left,
            y: v.y + y,
            crop,
            visible: (height - crop).min(v.height - y),
            missing: item.layout.missing,
        })
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Slot {
    face: u8,
    size: u8,
    slant: bool,
}
struct Mask {
    width: usize,
    left: i32,
    top: i32,
    values: Box<[u8]>,
}
impl Mask {
    fn render(f: &Font, slot: Slot, ch: char, phase: u8) -> Self {
        let size = slot.size as usize;
        let pad = size / 2 + 3;
        let (w, h) = (size * 2 + 6, size * 2 + 6);
        let baseline = size * 4 / 3 + 2;
        let mut image = empty(w, h);
        f.glyph(
            &mut Canvas::new(&mut image),
            Point::new(pad as f32 + phase as f32 * 0.25, baseline as f32),
            ch,
            size as f32,
            slot.slant,
            [255; 4],
        );
        let mut bounds = (w, h, 0, 0);
        for (i, _) in image.pixels.iter().enumerate().filter(|(_, p)| p[3] != 0) {
            let (x, y) = (i % w, i / w);
            bounds = (
                bounds.0.min(x),
                bounds.1.min(y),
                bounds.2.max(x + 1),
                bounds.3.max(y + 1),
            );
        }
        let (x, y, right, bottom) = bounds;
        let width = right.saturating_sub(x).max(1);
        let mut values = Vec::with_capacity(width * bottom.saturating_sub(y));
        for row in y..bottom {
            values.extend(
                image.pixels[row * w + x..row * w + right]
                    .iter()
                    .map(|p| p[3]),
            );
        }
        Self {
            width,
            left: x as i32 - pad as i32,
            top: y as i32 - baseline as i32,
            values: values.into(),
        }
    }
    fn draw(&self, out: &mut Image, at: (i32, i32), color: Color, clip: (i32, i32)) {
        let left = at.0 + self.left;
        let x0 = (clip.0 - left).max(0) as usize;
        let x1 = ((clip.1 - left).max(0) as usize).min(self.width);
        if x0 >= x1 {
            return;
        }
        for (row, alpha) in self.values.chunks_exact(self.width).enumerate() {
            let y = at.1 + self.top + row as i32;
            if y < 0 || y >= out.height as i32 {
                continue;
            }
            let start = y as usize * out.width + (left + x0 as i32) as usize;
            for (p, &a) in out.pixels[start..start + x1 - x0]
                .iter_mut()
                .zip(&alpha[x0..x1])
            {
                if a == 0 {
                    continue;
                }
                if a == 255 {
                    *p = color;
                    continue;
                }
                for i in 0..3 {
                    p[i] = ((u32::from(color[i]) * a as u32
                        + u32::from(p[i]) * (255 - a as u32)
                        + 127)
                        / 255) as u8
                }
            }
        }
    }
}
struct Masks {
    font: Font,
    items: HashMap<(char, u8), Mask>,
    bytes: usize,
}
#[derive(Default)]
pub(super) struct Painter {
    slots: HashMap<Slot, Masks>,
    bytes: usize,
}
impl Painter {
    fn get(&mut self, faces: &TextFaces, slot: Slot, c: char, phase: u8) -> &Mask {
        if self.bytes >= 8 * 1024 * 1024
            || self.slots.len() >= 16 && !self.slots.contains_key(&slot)
        {
            *self = Self::default();
        }
        let bucket = self.slots.entry(slot).or_insert_with(|| Masks {
            font: Font::new(faces.face(slot.face).clone()),
            items: HashMap::new(),
            bytes: 0,
        });
        if bucket.items.len() >= 256 && !bucket.items.contains_key(&(c, phase)) {
            self.bytes -= bucket.bytes;
            bucket.bytes = 0;
            bucket.items.clear();
        }
        bucket.items.entry((c, phase)).or_insert_with(|| {
            let mask = Mask::render(&bucket.font, slot, c, phase);
            bucket.bytes += mask.values.len();
            self.bytes += mask.values.len();
            mask
        })
    }
}

fn fill(out: &mut Image, x: i32, y: i32, w: i32, h: i32, color: Color) {
    let x0 = x.max(0) as usize;
    let x1 = out.width.min((x + w).max(0) as usize);
    if x0 >= x1 {
        return;
    }
    for row in y.max(0) as usize..out.height.min((y + h).max(0) as usize) {
        out.pixels[row * out.width + x0..row * out.width + x1].fill(color)
    }
}
fn pill(out: &mut Image, left: i32, right: i32, top: i32, height: i32, bg: Color) {
    let radius = 4.min(height / 2).min((right - left) / 2).max(0);
    for y in 0..height {
        let dy = (radius - 1 - y.min(height - 1 - y)).max(0);
        let inset = radius - ((radius * radius - dy * dy) as f32).sqrt().round() as i32;
        fill(out, left + inset, top + y, right - left - 2 * inset, 1, bg);
    }
}

impl Painter {
    pub fn raster(&mut self, faces: &TextFaces, k: &Key) -> Image {
        let m = k.metrics;
        let (w, h) = (m.width as i32, k.height as i32);
        let (gut, pad, stroke) = (m.gutter as i32, m.pad as i32, m.stroke as i32);
        let mut out = empty(m.width, k.height);
        let color = |s| rgb(k.theme.rgb(s).0);
        let bg = rgb(k.theme.rgb(Style::Text).1);
        let fg = color(Style::Text);
        let dim = mix(fg, bg, 48);
        let code_bg = mix(fg, bg, 9);
        let rule = mix(fg, bg, 22);
        let heading = color(Style::Keyword);
        let accent = color(Style::Operator);
        let base = m.size(k.kind) as f32;
        let metrics = &faces.face(0).metrics;
        let baseline =
            ((h as f32 + (metrics.ascent + metrics.descent) * base) * 0.5).round_ties_even() as i32;
        out.pixels.fill(bg);
        if matches!(k.kind, Kind::Code | Kind::Fence) {
            fill(&mut out, gut, 0, w - gut, h, code_bg);
        }
        if k.kind == Kind::Quote {
            let left = gut + pad - k.shift as i32;
            let top = if k.first { 2 } else { 0 };
            let bottom = if k.last { h - 2 } else { h };
            fill(
                &mut out,
                left.max(gut),
                top,
                left + stroke + 1 - left.max(gut),
                bottom - top,
                mix(accent, bg, 75),
            );
        }
        if k.kind == Kind::Rule || k.kind == Kind::H1 && k.last {
            let y = if k.kind == Kind::Rule {
                h / 2
            } else {
                h - stroke - 1
            };
            fill(&mut out, gut + pad, y, w - gut - 2 * pad, stroke, rule);
        }
        let mut i = 0;
        while i < k.glyphs.len() {
            let first = k.glyphs[i];
            i += 1;
            if first.style & PILL == 0 {
                continue;
            }
            while i < k.glyphs.len() && k.glyphs[i].style & PILL != 0 {
                i += 1;
            }
            let left = (pixel(first.x) - 2).max(gut);
            let right = (pixel(k.glyphs[i - 1].end()) + 2).min(w);
            if right > left {
                pill(&mut out, left, right, h * 14 / 100, h * 72 / 100, code_bg);
            }
        }
        if let Some((left, right)) = k.selection {
            let left = left.max(gut);
            fill(
                &mut out,
                left,
                0,
                right - left,
                h,
                rgb(k.theme.rgb(Style::Selected).1),
            )
        }
        if let Some((number, active)) = k.gutter {
            let size = m.code.saturating_sub(1).max(9) as u8;
            let slot = Slot {
                face: 4,
                size,
                slant: false,
            };
            let mut x = gut - pad;
            let c = k
                .issues
                .iter()
                .map(|v| v.0)
                .min()
                .map(diagnostic)
                .unwrap_or_else(|| {
                    color(if active {
                        Style::ActiveNumber
                    } else {
                        Style::Gutter
                    })
                });
            for digit in number.to_string().chars().rev() {
                let f = faces.face(4);
                x -= (f.advance(f.glyph(digit).unwrap_or(0)) * size as f32).round() as i32;
                self.get(faces, slot, digit, 0)
                    .draw(&mut out, (x, baseline), c, (0, gut));
            }
        }
        for g in &k.glyphs {
            let st = g.style;
            let ink = if st & DIM != 0 {
                dim
            } else if st & MONO != 0 {
                color(Style::String)
            } else if k.kind.heading() {
                heading
            } else if st & ACCENT != 0 {
                accent
            } else if k.kind == Kind::Quote {
                mix(fg, bg, 78)
            } else {
                fg
            };
            if !g.ch.is_whitespace() {
                let q = (g.x * 4 + SCALE / 2).div_euclid(SCALE);
                let x = q.div_euclid(4) as i32;
                let phase = q.rem_euclid(4) as u8;
                let slot = Slot {
                    face: g.face,
                    size: g.size,
                    slant: g.face >= 8 && st & ITALIC != 0,
                };
                let mask = self.get(faces, slot, g.ch, phase);
                mask.draw(&mut out, (x, baseline), ink, (gut, w));
                if g.face >= 8 && st & BOLD != 0 {
                    mask.draw(&mut out, (x + 1, baseline), ink, (gut, w));
                }
            }
            let x = pixel(g.x).max(gut);
            let len = pixel(g.end()).min(w) - x;
            if st & UNDER != 0 {
                fill(
                    &mut out,
                    x,
                    (baseline + (g.size as i32 / 8).max(2)).min(h - stroke),
                    len,
                    stroke,
                    ink,
                )
            }
            if st & STRIKE != 0 {
                fill(
                    &mut out,
                    x,
                    baseline - g.size as i32 * 3 / 10,
                    len,
                    stroke,
                    ink,
                )
            }
        }
        if !k.issues.is_empty() {
            let mut spans = vec![None; w as usize];
            for &(level, a, b) in &k.issues {
                let (start, end) = (a.max(gut), b.min(w));
                if start < end {
                    spans[start as usize..end as usize].fill(Some(level));
                }
            }
            let y = (baseline + (base as i32 / 7).max(2)).min(h - stroke - 2);
            for (x, severity) in spans.into_iter().enumerate() {
                if let Some(severity) = severity {
                    fill(
                        &mut out,
                        x as i32,
                        y + [0, 1, 2, 1][x % 4],
                        1,
                        stroke,
                        diagnostic(severity),
                    )
                }
            }
        }
        if let Some((x, width)) = k.cursor {
            let x = x.max(gut);
            let y = if width > 2 { h - 3 } else { 2 };
            fill(&mut out, x, y, width, h - y - 1, fg)
        }
        out
    }
}
